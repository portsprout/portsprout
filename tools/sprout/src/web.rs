//! The page in the browser. This computer serves it to itself: the list of boards and
//! their updates.
mod http;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use http::{Guard, Request, Response, refusal};
use sprout::app::{Sign, WEAK};
use sprout::files;
use sprout::fleet::{Card, Effect, Fleet, Mark, News, span};
use sprout::json::{Fields, Json};
use sprout::store::{self, Store};

use crate::devices;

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
const FILES: [(&str, &str, &[u8]); 15] = [
    ("/", HTML, include_bytes!("../web/index.html")),
    ("/style.css", CSS, include_bytes!("../web/style.css")),
    ("/app.js", SCRIPT, include_bytes!("../web/app.js")),
    ("/api.js", SCRIPT, include_bytes!("../web/api.js")),
    ("/boards.js", SCRIPT, include_bytes!("../web/boards.js")),
    ("/view.js", SCRIPT, include_bytes!("../web/view.js")),
    ("/way.js", SCRIPT, include_bytes!("../web/way.js")),
    ("/mark.svg", SVG, design!("mark.svg")),
    ("/logo.svg", SVG, design!("logo.svg")),
    ("/logo-inverse.svg", SVG, design!("logo-inverse.svg")),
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

struct State {
    fleet: Fleet,
    store: Store,
    sender: Sender<News>,
    news: Receiver<News>,
    clock: Instant,
    visited: Instant,
}

/// `browser`: whether to open the page.
pub fn run(store: &Store, starts: &[PathBuf], browser: bool, ended: &AtomicBool) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    let guard = Guard {
        host: listener.local_addr()?.to_string(),
        key: random(32)?,
    };
    let entry = Entry::new(&format!("http://{}/#{}", guard.host, guard.key))?;
    let path = entry.0.display();
    println!("Portsprout runs until you press Control-C.");
    if browser && crate::browse(&entry.0).is_ok() {
        println!("If no page appears, open this file in a browser:\n{path}");
    } else {
        println!("Open this file in a browser:\n{path}");
    }

    let (sender, news) = channel();
    let (fleet, effects) = Fleet::new(store.list()?, files::built(starts), false);
    let mut state = State {
        fleet,
        store: store.clone(),
        sender,
        news,
        clock: Instant::now(),
        visited: Instant::now(),
    };
    state.carry_out(effects);
    let state = Arc::new(Mutex::new(state));
    thread::spawn({
        let state = state.clone();
        move || http::serve(&listener, guard, move |r| answer(&state, r))
    });
    while !ended.load(Ordering::Relaxed) {
        let mut state = state
            .lock()
            .map_err(|_| io::Error::other("the part that answers the page failed"))?;
        state.turn()?;
        drop(state);
        thread::sleep(Duration::from_millis(50));
    }
    Ok(())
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
            json(200, state.json())
        }
        (Some(action), Some(body)) => {
            let Some(fields) = Fields::parse(body.bytes()) else {
                return refusal(400);
            };
            match act(state, action, &fields) {
                Ok(()) => json(200, Json::Object(Vec::new())),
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
fn act(state: &Mutex<State>, action: &str, fields: &Fields) -> Result<(), String> {
    let field = |name| {
        let missing = || format!("The field {name} is missing.");
        fields.text(name).ok_or_else(missing)
    };
    let mut state = state.lock().unwrap();
    let fleet = &mut state.fleet;
    let effects = match action {
        "add" => match field("name")?.trim() {
            "" => return Err("Enter an address or a name.".into()),
            name => {
                fleet.say("Looking for the board.".into());
                vec![Effect::Add(name.into())]
            }
        },
        "rename" => vec![fleet.rename(field("address")?, field("name")?)?],
        "forget" => {
            let address = field("address")?;
            let updating = |c: Card| c.device.address == address && c.updating;
            if fleet.cards().any(updating) {
                return Err("Wait until the update has ended.".into());
            }
            vec![Effect::Forget(address.into())]
        }
        "update" => {
            let list = match fields.text("address") {
                Some(one) => vec![one.to_owned()],
                None => fleet.all_ready(),
            };
            fleet.update(list)
        }
        _ => return Err("The page and sprout do not fit together.".into()),
    };
    state.carry_out(effects);
    Ok(())
}

impl State {
    fn turn(&mut self) -> io::Result<()> {
        let mut effects = devices::receive(&self.news, &mut self.fleet, &self.store)?;
        if self.visited.elapsed() < VISITED {
            effects.extend(self.fleet.tick(self.clock.elapsed()));
        }
        self.carry_out(effects);
        Ok(())
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        devices::carry_out(effects, &mut self.fleet, &self.store, &self.sender);
    }

    fn json(&self) -> Json {
        Json::Object(vec![
            (
                "boards",
                self.fleet.cards().map(card).collect::<Vec<_>>().into(),
            ),
            ("notice", self.fleet.notice().into()),
            ("busy", self.fleet.busy().into()),
        ])
    }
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
        ("ready", c.ready.into()),
        ("networks", d.networks.clone().into()),
        ("sign", sign.into()),
        ("state", c.line.state.into()),
        ("signal", c.line.signal.map(|s| s.1).into()),
        ("weak", c.info.is_some_and(|i| i.signal < WEAK).into()),
        ("uptime", c.info.map(|i| span(i.uptime)).into()),
        ("free", c.info.map(|i| kilobytes(i.free)).into()),
        ("lowest", c.info.map(|i| kilobytes(i.lowest)).into()),
        ("answered", answered.into()),
        ("sent", c.sent.into()),
        ("updating", c.updating.into()),
    ])
}
