//! The page in the browser. This computer serves it to itself: the list of boards,
//! their updates and settings, and the guide through an installation.
mod http;
mod share;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use http::{Guard, Request, Response, refusal};
use sprout::app::{Listed, Sign, image_error};
use sprout::files;
use sprout::flash::Release;
use sprout::fleet::{Card, Choice, Effect, Fleet, Mark, News, span};
use sprout::github::Releases;
use sprout::json::{Fields, Json};
use sprout::remote::{self, Remote, explain};
use sprout::secret::Secret;
use sprout::store::{self, Store};
use sprout::version::{Agreed, Relation};
use sprout::wireguard::unbase64;

use crate::command::{STORED, manage, store_network};
use crate::guide::Guide;
use crate::{Options, devices};

/// Without a page that asks, the boards are not asked either.
const VISITED: Duration = Duration::from_secs(60);

const HTML: &str = "text/html; charset=utf-8";
const CSS: &str = "text/css; charset=utf-8";
const SCRIPT: &str = "text/javascript; charset=utf-8";
const SVG: &str = "image/svg+xml";
const FONT: &str = "font/ttf";
const TEXT: &str = "text/plain; charset=utf-8";

macro_rules! design {
    ($name:literal) => {
        include_bytes!(concat!("../../../design/", $name))
    };
}
const FILES: [(&str, &str, &[u8]); 19] = [
    ("/", HTML, include_bytes!("../web/index.html")),
    ("/style.css", CSS, include_bytes!("../web/style.css")),
    ("/app.js", SCRIPT, include_bytes!("../web/app.js")),
    ("/api.js", SCRIPT, include_bytes!("../web/api.js")),
    ("/board.js", SCRIPT, include_bytes!("../web/board.js")),
    ("/boards.js", SCRIPT, include_bytes!("../web/boards.js")),
    ("/setup.js", SCRIPT, include_bytes!("../web/setup.js")),
    ("/move.js", SCRIPT, include_bytes!("../web/move.js")),
    ("/share.js", SCRIPT, include_bytes!("../web/share.js")),
    ("/versions.js", SCRIPT, include_bytes!("../web/versions.js")),
    ("/view.js", SCRIPT, include_bytes!("../web/view.js")),
    ("/way.js", SCRIPT, include_bytes!("../web/way.js")),
    ("/words.js", SCRIPT, include_bytes!("../web/words.js")),
    ("/mark.svg", SVG, design!("mark.svg")),
    ("/sans.ttf", FONT, design!("SpaceGrotesk_400Regular.ttf")),
    ("/sans-bold.ttf", FONT, design!("SpaceGrotesk_700Bold.ttf")),
    ("/mono.ttf", FONT, design!("DMMono_400Regular.ttf")),
    (
        "/OFL-SpaceGrotesk.txt",
        TEXT,
        design!("OFL-SpaceGrotesk.txt"),
    ),
    ("/OFL-DMMono.txt", TEXT, design!("OFL-DMMono.txt")),
];

type Answer = Vec<(&'static str, Json)>;

struct State {
    fleet: Fleet,
    store: Store,
    releases: Releases,
    sender: Sender<News>,
    news: Receiver<News>,
    clock: Instant,
    visited: Instant,
    options: Options,
    starts: Vec<PathBuf>,
    guide: Option<Guide>,
    /// The last guide still has the port open.
    leaving: bool,
    /// The change of shared services that waits for an answer
    question: Option<share::Question>,
}

pub fn run(
    options: Options,
    store: &Store,
    releases: &Releases,
    starts: &[PathBuf],
    ended: &AtomicBool,
) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let guard = Guard {
        host: listener.local_addr()?.to_string(),
        key: random(32)?,
    };
    let entry = Entry::new(&format!("http://{}/#{}", guard.host, guard.key))?;
    let path = entry.0.display();
    println!("Portsprout runs until you press Control-C.");
    if !options.no_browser && crate::browse(&entry.0).is_ok() {
        println!("If no page appears, open this file in a browser:\n{path}");
    } else {
        println!("Open this file in a browser:\n{path}");
    }

    let (sender, news) = channel();
    let (mut fleet, effects) = Fleet::new(store.list()?, files::built(starts), false);
    fleet.news(News::Releases(releases.known()));
    let mut state = State {
        fleet,
        store: store.clone(),
        releases: releases.clone(),
        sender,
        news,
        clock: Instant::now(),
        visited: Instant::now(),
        options,
        starts: starts.to_vec(),
        guide: None,
        leaving: false,
        question: None,
    };
    state.carry_out(effects);
    let state = Arc::new(Mutex::new(state));
    thread::spawn({
        let state = state.clone();
        move || http::serve(&listener, guard, move |r| answer(&state, r))
    });
    let result = loop {
        let Ok(mut state) = state.lock() else {
            break Err(io::Error::other("the part that answers the page failed"));
        };
        if ended.load(Ordering::Relaxed) {
            break Ok(());
        }
        if let Err(e) = state.turn() {
            break Err(e);
        }
        drop(state);
        thread::sleep(Duration::from_millis(50));
    };
    // The board gets its program back, whatever has happened here.
    let lock = || state.lock().unwrap_or_else(PoisonError::into_inner);
    let guide = lock().guide.take();
    if let Some(guide) = guide {
        guide.end();
    }
    while lock().leaving {
        thread::sleep(Duration::from_millis(20));
    }
    result
}

/// Bytes from the system as hexadecimal digits
fn random(bytes: usize) -> io::Result<String> {
    let mut b = vec![0; bytes];
    File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(b.iter().map(|b| format!("{b:02x}")).collect())
}

/// A file that leads the browser to the page. The arguments of a program are visible to
/// the other users of a computer, and only this user can read the file.
struct Entry(PathBuf);

impl Entry {
    fn new(url: &str) -> io::Result<Self> {
        let name = format!("portsprout-{}.html", random(8)?);
        let entry = Self(std::env::temp_dir().join(name));
        let text = format!(
            "<!doctype html>\n<meta charset=\"utf-8\">\n<title>Portsprout</title>\n\
             <meta name=\"referrer\" content=\"no-referrer\">\n\
             <meta http-equiv=\"refresh\" content=\"0;url={url}\">\n\
             <a href=\"{url}\">Open Portsprout</a>\n"
        );
        files::create_private(&entry.0)?.write_all(text.as_bytes())?;
        Ok(entry)
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn answer(state: &Mutex<State>, request: Request) -> Response {
    let json = |status, json: Json| Response {
        status,
        kind: "application/json",
        body: json.to_string().into_bytes().into(),
    };
    match (request.path.strip_prefix("/api/"), request.body) {
        (Some("state"), None) => {
            let mut state = state.lock().unwrap();
            state.visited = Instant::now();
            // The page may be the first one in hours.
            state.fleet.expire(store::now());
            json(200, state.json())
        }
        (Some(action), Some(body)) => {
            let Some(fields) = Fields::parse(body.bytes()) else {
                return refusal(400);
            };
            match act(state, action, &fields) {
                Ok(answer) => json(200, Json::Object(answer)),
                Err(why) => json(400, Json::Object(vec![("error", why.into())])),
            }
        }
        (None, None) => match FILES.iter().find(|f| f.0 == request.path) {
            Some((_, kind, body)) => Response {
                status: 200,
                kind,
                body: (*body).into(),
            },
            None => refusal(404),
        },
        _ => refusal(405),
    }
}

/// Does what the page asks for, or says why not.
fn act(state: &Mutex<State>, action: &str, fields: &Fields) -> Result<Answer, String> {
    let field = |name| {
        let missing = || format!("The field {name} is missing.");
        fields.text(name).ok_or_else(missing)
    };
    // The page asks for services on its own, and a notice stays meanwhile.
    if !matches!(action, "setup" | "answer" | "leave" | "access" | "plan") {
        state.lock().unwrap().fleet.seen();
    }
    match action {
        "leave" => return leave(state),
        "add-wifi" | "managers" | "access" | "share" | "plan" | "agree" | "verify" => {
            return ask_board(state, action, field("address")?, fields);
        }
        _ => {}
    }
    let mut state = state.lock().unwrap();
    let state = &mut *state;
    let fleet = &mut state.fleet;
    let effects = match action {
        "setup" => {
            if state.leaving {
                return Err("The last setup has not ended yet. Try again.".into());
            }
            if state.guide.is_none() {
                let port = state.options.port.clone();
                let guide = Guide::start(port, state.options.no_reset, &state.starts);
                state.guide = Some(guide);
            }
            return Ok(Vec::new());
        }
        "answer" => {
            let guide = state.guide.as_mut().ok_or("The setup has ended.")?;
            let effects = guide.app.answer(field("page")?, field("answer")?, fields);
            guide.carry_out(effects);
            return Ok(Vec::new());
        }
        "add" => match field("name")?.trim() {
            "" => return Err("Enter an address or a name.".into()),
            name => {
                fleet.say("Looking for the board.".into());
                vec![Effect::Add(name.into())]
            }
        },
        "rename" => vec![fleet.rename(field("address")?, field("name")?)?],
        "install" => {
            let file = fields.secret("file").and_then(|f| unbase64(f.bytes()));
            let file = file.ok_or("The file did not arrive.")?;
            let image = Release::new(file.bytes(), None).map_err(image_error)?;
            fleet.offer(field("address")?, image)?;
            return Ok(Vec::new());
        }
        "forget" => {
            let address = field("address")?;
            let updating = |c: Card| c.device.address == address && c.updating;
            if fleet.cards().any(updating) {
                return Err("Wait until the update has ended.".into());
            }
            vec![Effect::Forget(address.into())]
        }
        "versions" => {
            let look = fleet.look(fields.text("now").is_some());
            look.into_iter().collect()
        }
        "update" => match fields.text("address") {
            Some(address) => {
                let agreed = fields.text("agreed").unwrap_or_default();
                let agreed = Agreed {
                    older: agreed.contains(OLDER),
                    loss: agreed.contains(LOSS),
                };
                fleet.install(address, field("version")?, agreed)?
            }
            None => fleet.update_all(),
        },
        _ => return Err("The page and sprout do not fit together.".into()),
    };
    state.carry_out(effects);
    Ok(Vec::new())
}

/// The requests that wait for the answer of a board. Meanwhile the page goes on.
fn ask_board(
    state: &Mutex<State>,
    action: &str,
    address: &str,
    fields: &Fields,
) -> Result<Answer, String> {
    let known = |c: &Card| c.device.address == address;
    let name = {
        let state = state.lock().unwrap();
        let card = state.fleet.cards().find(known);
        card.ok_or("The board is not in the list.")?.line.name
    };
    let board = Remote::new(address).map_err(explain)?;
    if let Some(answer) = share::act(state, action, address, &board, fields) {
        return answer;
    }
    if action == "managers" {
        let list = remote::addresses(fields.text("list").unwrap_or_default());
        let list = list.ok_or("Enter up to four IPv4 addresses with commas between them.")?;
        if list.is_empty() && fields.text("list").is_some() {
            return Err("The list must contain this computer.".into());
        }
        let all = manage(&board, &list)?;
        if !list.is_empty() {
            let text = format!("{name}: The board has its new list of computers.");
            state.lock().unwrap().fleet.say(text);
        }
        let all: Vec<_> = all.iter().map(ToString::to_string).collect();
        return Ok(vec![("managers", all.into())]);
    }
    let network = fields.text("name").unwrap_or_default();
    let none = Secret::with_capacity(0);
    let passphrase = fields.secret("passphrase").unwrap_or(&none);
    // The page and the box of the router call it a password.
    let plain = |why: String| why.replace("passphrase", "password");
    store_network(&board, network, passphrase).map_err(plain)?;
    let mut state = state.lock().unwrap();
    let change = state
        .store
        .change(|all| store::add_network(all, address, network));
    match change.and_then(|()| state.store.list()) {
        Ok(list) => state.fleet.stored(list),
        // The board has it, and the list only helps to remember.
        Err(e) => eprintln!("The list was not changed: {e}."),
    }
    state.fleet.say(format!("{name}: {STORED}"));
    Ok(Vec::new())
}

/// Ends the guide. The answer comes when the port is free again.
fn leave(state: &Mutex<State>) -> Result<Answer, String> {
    let mut locked = state.lock().unwrap();
    if locked.guide.as_ref().is_some_and(|g| g.app.is_busy()) {
        return Err("Wait until the board has everything, or stop first.".into());
    }
    if let Some(guide) = locked.guide.take() {
        locked.leaving = true;
        drop(locked);
        guide.end();
        state.lock().unwrap().leaving = false;
    }
    Ok(Vec::new())
}

impl State {
    fn turn(&mut self) -> io::Result<()> {
        let mut effects = devices::receive(&self.news, &mut self.fleet, &self.store)?;
        if let Some(guide) = &mut self.guide {
            let end = |g: &Guide| (g.noted.clone(), g.app.unplugged());
            let before = end(guide);
            guide.turn(&self.store)?;
            let now = end(guide);
            if now.0 != before.0 {
                self.fleet.stored(self.store.list()?);
            }
            // An answer from before this does not show that the board is reached now.
            if let (Some(address), Some(_)) = &now
                && now != before
            {
                effects.extend(self.fleet.ask_anew(address));
            }
        }
        if self.visited.elapsed() < VISITED {
            effects.extend(self.fleet.tick(self.clock.elapsed()));
        }
        self.carry_out(effects);
        Ok(())
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        devices::carry_out(
            effects,
            &mut self.fleet,
            &self.store,
            &self.releases,
            &self.sender,
        );
    }

    /// What the list knows about the board that the guide has set up
    fn listed(&self) -> Option<Listed> {
        let address = self.guide.as_ref()?.noted.as_ref()?;
        let card = self.fleet.cards().find(|c| c.device.address == *address)?;
        Some(Listed {
            name: card.device.name.clone(),
            address: address.clone(),
            reached: match card.line.sign {
                Mark::Quiet => None,
                Mark::Of(Sign::Failed) => Some(false),
                _ => Some(true),
            },
        })
    }

    fn json(&self) -> Json {
        let setup = self.guide.as_ref().map(|guide| {
            Json::Object(vec![
                ("page", guide.app.page(self.listed().as_ref()).into()),
                ("busy", guide.app.is_busy().into()),
            ])
        });
        Json::Object(vec![
            (
                "boards",
                self.fleet.cards().map(card).collect::<Vec<_>>().into(),
            ),
            ("notice", self.fleet.notice().into()),
            ("busy", self.fleet.busy().into()),
            ("versions", versions(&self.fleet)),
            ("setup", setup.into()),
        ])
    }
}

/// What a page sends when the user has agreed to it
const OLDER: &str = "older";
const LOSS: &str = "loss";

/// The published versions, whatever boards there are
fn versions(fleet: &Fleet) -> Json {
    let catalog = fleet.catalog();
    let mut list: Vec<Json> = Vec::new();
    for all in catalog.images.chunk_by(|a, b| a.version == b.version) {
        let services: Vec<_> = all.iter().map(|p| p.service.name).collect();
        list.push(Json::Object(vec![
            ("name", all[0].about().name().into()),
            ("date", all[0].date[..].into()),
            ("trial", all[0].is_trial().into()),
            ("services", services.join(", ").into()),
            ("page", all[0].page().into()),
        ]));
    }
    let ago = |t| span(Duration::from_secs(store::now().saturating_sub(t)));
    Json::Object(vec![
        ("list", list.into()),
        ("checked", catalog.checked.map(ago).into()),
        ("problem", catalog.problem.clone().into()),
        ("offline", catalog.offline.into()),
        ("looking", fleet.looking.into()),
    ])
}

fn choice(c: Choice) -> Json {
    let sign = match c.change.relation {
        Relation::Same => Some("ok"),
        _ if c.change.is_update() => Some("ready"),
        Relation::Older => Some("warn"),
        _ if !c.change.possible() => Some("bad"),
        _ => None,
    };
    let asks = c.change.asks();
    let asks = [(asks.older, OLDER), (asks.loss, LOSS)];
    let asks: Vec<_> = asks.iter().filter(|a| a.0).map(|a| a.1).collect();
    Json::Object(vec![
        ("id", c.id.into()),
        ("name", c.name.into()),
        ("place", c.place.into()),
        ("page", c.page.into()),
        ("word", c.change.word().into()),
        ("sign", sign.into()),
        ("notes", c.change.notes().join(" ").into()),
        ("possible", c.change.possible().into()),
        ("asks", asks.join(" ").into()),
    ])
}

fn card(c: Card) -> Json {
    let d = c.device;
    let sign = match c.line.sign {
        Mark::Quiet => "wait",
        Mark::Ready if c.updating => "wait",
        Mark::Ready => "ready",
        Mark::Of(Sign::Works) => "ok",
        Mark::Of(Sign::Attention) => "warn",
        Mark::Of(Sign::Failed) => "bad",
    };
    let ago = store::now().saturating_sub(d.seen);
    let answered = (d.seen > 0).then(|| span(Duration::from_secs(ago)));
    let kilobytes = |n: u32| n / 1024;
    Json::Object(vec![
        ("address", d.address[..].into()),
        ("name", c.line.name.into()),
        ("service", c.line.service.into()),
        ("build", d.build[..].into()),
        ("version", c.version.into()),
        ("ready", c.update.map(choice).into()),
        ("newest", c.newest.into()),
        (
            "choices",
            c.choices.into_iter().map(choice).collect::<Vec<_>>().into(),
        ),
        ("left_out", c.left_out.into()),
        ("networks", d.networks.clone().into()),
        ("sign", sign.into()),
        ("state", c.line.state.into()),
        ("signal", c.line.signal.clone().map(|s| s.1).into()),
        (
            "shares",
            c.info
                .is_some_and(|i| sprout::access::able(i.options))
                .into(),
        ),
        // Of four. Less than three is weak.
        ("bars", c.line.signal.map(|s| s.0).into()),
        ("uptime", c.info.map(|i| span(i.uptime)).into()),
        ("tunnel", c.tunnel.map(str::to_owned).into()),
        (
            "accepts",
            c.info
                .and_then(|i| i.tunnel.policy())
                .map(str::to_owned)
                .into(),
        ),
        ("free", c.info.map(|i| kilobytes(i.free)).into()),
        ("lowest", c.info.map(|i| kilobytes(i.lowest)).into()),
        ("answered", answered.into()),
        ("sent", c.sent.into()),
        ("updating", c.updating.into()),
    ])
}
