//! The commands for a board that is reached over the network.
use std::io::{self, IsTerminal, Read, Write, stdin, stdout};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use sprout::access::{self, Access, Edit, Plan, Sent};
use sprout::files;
use sprout::fleet::{LOCAL, Source, span};
use sprout::github::Releases;
use sprout::link::Report;
use sprout::releases::Catalog;
use sprout::remote::{self, Info, Remote, Trouble, explain};
use sprout::reset;
use sprout::secret::Secret;
use sprout::service;
use sprout::store::{self, Store};
use sprout::version::{Agreed, Build, Change, Relation, comparable};

/// The name that a board has in a tailnet
const BOARD: &str = "portsprout-air";
const LONGEST_PASSPHRASE: usize = 63;
const COMMANDS: [&str; 8] = [
    "status", "versions", "update", "access", "add-wifi", "managers", "rename", "forget",
];

/// Which image a board gets
#[derive(Debug, PartialEq)]
pub enum Wanted {
    /// A release that is newer than the version on the board
    Newer,
    /// This published version
    Version(String),
    /// The image that was built last on this computer
    Local,
    File(PathBuf),
}

#[derive(Debug, PartialEq)]
pub enum Action {
    Status,
    /// For a board, or all of them if none is given
    Versions,
    Update(Wanted, Agreed),
    /// Shows what the board shares if there is nothing to change.
    Access(Option<Edit>, Consent),
    /// Tries what the board shares.
    Verify,
    AddWiFi,
    /// Shows the list if this one is empty.
    Managers(Vec<Ipv4Addr>),
    Rename(String),
    Forget,
}

/// What was agreed to on the command line
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Consent {
    yes: bool,
    /// The services move to the network that the board is on now.
    network: bool,
}

#[derive(Debug, PartialEq)]
pub struct Command {
    board: String,
    action: Action,
}

impl Command {
    /// `None` if `name` is not a command.
    pub fn parse(name: &str, args: impl Iterator<Item = String>) -> Option<Result<Self, String>> {
        if !COMMANDS.contains(&name) {
            return None;
        }
        let mut agreed = Agreed::default();
        let mut consent = Consent::default();
        let mut router = false;
        let mut args = args.filter(|a| match &a[..] {
            "--downgrade" if name == "update" => {
                agreed.older = true;
                false
            }
            "--remove-options" if name == "update" => {
                agreed.loss = true;
                false
            }
            "--yes" if name == "access" => {
                consent.yes = true;
                false
            }
            "--new-network" if name == "access" => {
                consent.network = true;
                false
            }
            "--router" if name == "access" => {
                router = true;
                false
            }
            _ => true,
        });
        // The options can stand anywhere.
        let mut args = args.by_ref().collect::<Vec<_>>().into_iter();
        let board = match args.next() {
            Some(b) => b,
            None if matches!(name, "rename" | "forget") => {
                return Some(Err("Which board? See sprout devices.".into()));
            }
            None if name == "versions" => String::new(),
            None => BOARD.into(),
        };
        if board.starts_with('-') {
            return Some(Err(format!("Unknown option {board}. See sprout --help.")));
        }
        let action = match name {
            "status" => Action::Status,
            "versions" => Action::Versions,
            "update" => {
                let wanted = match args.next() {
                    None => Wanted::Newer,
                    Some(w) if w == LOCAL => Wanted::Local,
                    Some(w) if w.starts_with('-') => {
                        return Some(Err(format!("Unknown option {w}. See sprout --help.")));
                    }
                    Some(w) if !comparable(w.trim_start_matches('v')).is_empty() => {
                        Wanted::Version(w.trim_start_matches('v').to_owned())
                    }
                    Some(path) => Wanted::File(files::expand(&path)),
                };
                Action::Update(wanted, agreed)
            }
            "access" => match access_action(&mut args, router, consent) {
                Ok(action) => action,
                Err(why) => return Some(Err(why)),
            },
            "add-wifi" => Action::AddWiFi,
            "rename" => match args.next() {
                Some(new) => Action::Rename(new),
                None => return Some(Err("Give the new name after the board.".into())),
            },
            "forget" => Action::Forget,
            _ => {
                let text = args.by_ref().collect::<Vec<_>>().join(" ");
                match remote::addresses(&text) {
                    Some(list) => Action::Managers(list),
                    None => return Some(Err("Give up to four IPv4 addresses.".into())),
                }
            }
        };
        if args.next().is_some() {
            return Some(Err("Too many arguments. See sprout --help.".into()));
        }
        Some(Ok(Self { board, action }))
    }

    /// `starts`: where to look for built images.
    pub fn run(self, starts: &[PathBuf], releases: &Releases) -> Result<(), String> {
        if self.action == Action::Versions && self.board.is_empty() {
            all_versions(&releases.look(true));
            return Ok(());
        }
        let store = Store::of_user().map_err(unusable)?;
        let list = store.list().map_err(unusable)?;
        let known = store::find(&list, &self.board).map(|d| d.address.clone());
        let missing = || format!("No board in the list is called {}.", self.board);
        match self.action {
            Action::Rename(new) => {
                let address = known.ok_or_else(missing)?;
                let change = store.change(|all| store::rename(all, &address, &new));
                return change.map_err(unusable)?;
            }
            Action::Forget => {
                let address = known.ok_or_else(missing)?;
                let service = store::find(&list, &address).map(|d| service::by_project(&d.project));
                let change = store.change(|all| all.retain(|d| d.address != address));
                change.map_err(unusable)?;
                println!("{}", reset::forgotten(service.flatten()));
                return Ok(());
            }
            _ => {}
        }
        let board = Remote::new(known.as_ref().unwrap_or(&self.board)).map_err(explain)?;
        let network = match self.action {
            Action::Update(w, agreed) => update(&board, w, agreed, starts, releases).map(|()| None),
            Action::Versions => versions(&board, starts, releases).map(|()| None),
            Action::Access(edit, consent) => {
                share(&board, &self.board, edit, consent).map(|()| None)
            }
            Action::Verify => verify(&board).map(|()| None),
            Action::AddWiFi => add_wifi(&board).map(Some),
            Action::Managers(list) => managers(&board, &list).map(|()| None),
            _ => return status(&board, &store, &releases.known()),
        }?;
        // The command has done its work, whether or not this succeeds.
        if let Ok((project, info)) = board.look() {
            note(&store, &board, &project, &info, network.as_deref());
        }
        Ok(())
    }
}

fn unusable(e: io::Error) -> String {
    format!("The list of boards cannot be used: {e}.")
}

/// Keeps what a board has answered in the list of boards.
fn note(store: &Store, board: &Remote, project: &str, info: &Info, network: Option<&str>) {
    let address = board.address();
    let change = store.change(|all| {
        store::remember(all, &address, &Build::on_board(project, info));
        store::add_network(all, &address, network.unwrap_or_default());
    });
    if let Err(e) = change {
        eprintln!("{}", unusable(e));
    }
}

fn status(board: &Remote, store: &Store, catalog: &Catalog) -> Result<(), String> {
    let (project, info) = board.look().map_err(explain)?;
    let name = service::by_project(&project).map_or(&project[..], |s| s.name);
    println!("{}", describe(name, &project, &info));
    let runs = Build::on_board(&project, &info);
    let published = catalog.images.iter();
    let newer = published.map(|p| (p, Change::new(&runs, &p.about())));
    if let Some((p, _)) = newer.into_iter().find(|(_, c)| c.is_update()) {
        println!("Version {} is ready to install", p.version);
    }
    note(store, board, &project, &info, None);
    Ok(())
}

fn describe(service: &str, project: &str, i: &Info) -> String {
    let state = match i.report {
        Report::Online { .. } => "Online",
        Report::Reconnecting => "Reconnecting",
        _ => "Not connected",
    };
    let software = match &Build::on_board(project, i).version[..] {
        "" => format!("build {}, without a version", i.build),
        version => format!("version {version}, build {}", i.build),
    };
    let accepts = i.tunnel.policy();
    let accepts = accepts.map_or(String::new(), |p| format!("\nAccepts: {p}"));
    format!(
        "{state}, {} dBm, running for {}\n\
         {service}, {software}\n\
         Tunnel: {}{accepts}\n\
         Free memory {} KB, {} KB at the lowest",
        i.signal,
        span(i.uptime),
        i.tunnel.session(),
        i.free / 1024,
        i.lowest / 1024
    )
}

/// The versions for a board, or for a service if nothing is known about one
fn sources(project: &str, catalog: &Catalog, starts: &[PathBuf]) -> Vec<Source> {
    let published = catalog.images.iter().cloned().map(Source::Published);
    let built = files::built(starts).into_iter().map(Source::Here);
    published
        .chain(built)
        .filter(|s| s.about().project == project)
        .collect()
}

fn place(source: &Source) -> String {
    match source {
        Source::Here(_) => "this computer".into(),
        Source::Published(p) if p.is_trial() => format!("{}, pre-release", p.date),
        Source::Published(p) => p.date.clone(),
    }
}

fn all_versions(catalog: &Catalog) {
    let mut last = "";
    for p in &catalog.images {
        if p.version == last {
            continue;
        }
        last = &p.version;
        let all = catalog.images.iter().filter(|o| o.version == p.version);
        let services: Vec<_> = all.map(|o| o.service.name).collect();
        let place = place(&Source::Published(p.clone()));
        println!(
            "{:<28}  {place:<23}  {}",
            p.about().name(),
            services.join(", ")
        );
    }
    if catalog.images.is_empty() && catalog.problem.is_none() {
        let none = catalog.checked.map_or("known", |_| "published yet");
        println!("No version is {none}.");
    }
    warn(catalog);
}

fn warn(catalog: &Catalog) {
    if let Some(problem) = &catalog.problem {
        eprintln!("{problem}");
    }
}

fn versions(board: &Remote, starts: &[PathBuf], releases: &Releases) -> Result<(), String> {
    let (project, info) = board.look().map_err(explain)?;
    let runs = Build::on_board(&project, &info);
    println!("The board runs {}.", runs.phrase());
    let catalog = releases.look(true);
    for s in sources(&project, &catalog, starts) {
        let about = s.about();
        let word = Change::new(&runs, &about).word();
        println!("{:<32}  {:<23}  {word}", about.name(), place(&s));
    }
    warn(&catalog);
    Ok(())
}

/// The image that was asked for, if the board may get it.
fn choose(
    board: &Build,
    wanted: Wanted,
    agreed: Agreed,
    starts: &[PathBuf],
    releases: &Releases,
) -> Result<Option<(Source, Change)>, String> {
    let service = service::known(&board.project)?;
    let by_itself = wanted == Wanted::Newer;
    let all = |catalog: &Catalog| sources(&board.project, catalog, starts);
    let look = || {
        let catalog = releases.look(true);
        warn(&catalog);
        catalog
    };
    let missing = |what: String| format!("{what} for {}. See sprout versions.", service.name);
    let source = match wanted {
        Wanted::File(path) => Source::Here(files::load(&path).map_err(sprout::app::load_error)?),
        Wanted::Local => all(&Catalog::default())
            .into_iter()
            .next()
            .ok_or_else(|| missing("No build was found on this computer".into()))?,
        Wanted::Version(v) => all(&look())
            .into_iter()
            .find(|s| matches!(s, Source::Published(p) if p.version == v))
            .ok_or_else(|| missing(format!("Version {v} is not published")))?,
        Wanted::Newer => {
            // The newest one explains why there is no update.
            let trial = |s: &Source| matches!(s, Source::Published(p) if p.is_trial());
            let mut all = all(&look());
            all.retain(|s| !trial(s));
            let update = |s: &Source| Change::new(board, &s.about()).is_update();
            let at = all.iter().position(update).unwrap_or(0);
            let found = all.into_iter().nth(at);
            found.ok_or_else(|| missing("No version was found".into()))?
        }
    };
    let name = match &source {
        Source::Here(_) => LOCAL,
        Source::Published(p) => &p.version,
    }
    .to_owned();
    let image = source.about();
    let change = Change::new(board, &image);
    if change.relation == Relation::Same {
        println!("The board already runs {}.", board.phrase());
        return Ok(None);
    }
    if by_itself && !change.is_update() {
        return Err(format!(
            "There is no newer release for the board. It runs {}, and the newest for it is {}. {} To \
             install it anyway, write {name} after the board.",
            board.phrase(),
            image.phrase(),
            change.notes().join(" ")
        ));
    }
    if by_itself && !releases.known().has(&image) {
        return Err(format!(
            "The newer version on this computer is not among the releases that sprout knows. To \
             install it, write {name} after the board."
        ));
    }
    if let Err(mut why) = change.permit(agreed) {
        let asks = change.asks();
        let mut options = Vec::new();
        if change.possible() && asks.older {
            options.push("--downgrade");
        }
        if change.possible() && asks.loss {
            options.push("--remove-options");
        }
        if !options.is_empty() {
            why += &format!(" To install it, add {}.", options.join(" "));
        }
        return Err(why);
    }
    Ok(Some((source, change)))
}

fn update(
    board: &Remote,
    wanted: Wanted,
    agreed: Agreed,
    starts: &[PathBuf],
    releases: &Releases,
) -> Result<(), String> {
    let (project, info) = board.look().map_err(explain)?;
    let runs = Build::on_board(&project, &info);
    let Some((source, change)) = choose(&runs, wanted, agreed, starts, releases)? else {
        return Ok(());
    };
    let new = source.about().phrase();
    println!("The image is {new}. The board runs {}.", runs.phrase());
    println!("{}", change.notes().join(" "));
    let release = match source {
        Source::Here(release) => release,
        Source::Published(p) => releases.image(&p)?,
    };
    let image = release.file();
    let live = stdout().is_terminal();
    let mut shown = 0;
    board
        .update(image, &release.build, |sent| {
            let percent = sent * 100 / image.len();
            if percent != shown && live {
                print!("\rSending {percent} %");
                let _ = stdout().flush();
                shown = percent;
            }
            if sent == image.len() {
                let start = if live { "\r" } else { "" };
                println!("{start}Sent. Waiting until the board has restarted.");
            }
        })
        .map_err(|e| {
            if live && matches!(e, Trouble::Stopped(_)) {
                println!();
            }
            explain(e)
        })?;
    println!("The board runs {new} and keeps it.");
    Ok(())
}

/// The words after the board in `sprout access`
fn access_action(
    args: &mut impl Iterator<Item = String>,
    router: bool,
    consent: Consent,
) -> Result<Action, String> {
    let Some(what) = args.next() else {
        return Ok(Action::Access(None, consent));
    };
    let rest: Vec<String> = args.collect();
    if let Some(option) = rest.iter().find(|a| a.starts_with('-')) {
        return Err(format!("Unknown option {option}. See sprout --help."));
    }
    let some = |make: fn(Vec<String>) -> Edit| match rest.is_empty() {
        true => Err("Give the name or the port of a service.".to_owned()),
        false => Ok(make(rest.clone())),
    };
    let alone = |edit| match rest.is_empty() {
        true => Ok(edit),
        false => Err("Too many arguments. See sprout --help.".to_owned()),
    };
    let edit = match &what[..] {
        "allow" => {
            let mut all = rest.iter();
            let host = all.next().and_then(|h| h.parse().ok());
            let host = host.ok_or("Give the IPv4 address of a device after allow.")?;
            let services = all.map(|s| access::Service::parse(s));
            let services = services.collect::<Result<Vec<_>, _>>()?;
            if services.is_empty() {
                return Err("Give a port after the address, such as 443 or udp:53=DNS.".into());
            }
            Edit::Allow {
                host,
                services,
                router,
            }
        }
        "remove" => some(Edit::Remove)?,
        "enable" => some(Edit::Enable)?,
        "disable" => some(Edit::Disable)?,
        "on" => alone(Edit::On)?,
        "off" => alone(Edit::Off)?,
        "clear" => alone(Edit::Clear)?,
        "verify" => return alone(Edit::Clear).map(|_| Action::Verify),
        _ => return Err(format!("Unknown word {what}. See sprout --help.")),
    };
    Ok(Action::Access(Some(edit), consent))
}

fn show(access: &Access) {
    println!("{}", access.summary());
    if let Some(route) = &access.route {
        println!(
            "{}, on the Wi-Fi network {}",
            route.host,
            route.network.title()
        );
        for (line, on) in access::services(route) {
            println!("{line}{}", if on { "" } else { "  (turned off)" });
        }
    }
    if let Some(evidence) = access.evidence() {
        println!("{evidence}");
    }
}

/// `name`: what the user called the board
fn share(board: &Remote, name: &str, edit: Option<Edit>, consent: Consent) -> Result<(), String> {
    let now = access::look(board)?;
    let Some(edit) = edit else {
        show(&now);
        return Ok(());
    };
    let plan = Plan::new(edit, &now)?;
    if plan.asks {
        for line in plan.question(name) {
            println!("{line}");
        }
        if plan.moved.is_some() && consent.yes && !consent.network {
            return Err("--yes does not cover another network. Add --new-network to agree.".into());
        }
        if !consent.yes && !agrees()? {
            return Err("Nothing was changed.".into());
        }
    }
    let after = match access::send(board, &plan)? {
        Sent::Done(after) => after,
        Sent::Restarts => {
            println!("Stored. The board restarts.");
            access::wait(board)?
        }
    };
    show(&after);
    Ok(())
}

fn agrees() -> Result<bool, String> {
    if !stdin().is_terminal() {
        return Err("Without a terminal this needs --yes.".into());
    }
    print!("Continue? [y/N] ");
    let _ = stdout().flush();
    let mut line = String::new();
    stdin()
        .read_line(&mut line)
        .map_err(|e| format!("No answer was read: {e}."))?;
    Ok(matches!(&line.trim().to_lowercase()[..], "y" | "yes"))
}

fn verify(board: &Remote) -> Result<(), String> {
    let found = access::verify(board, |a| board.reach(a))?;
    for f in &found {
        let word = match f.good {
            Some(true) => "as expected",
            Some(false) => "not as expected",
            None => "not shown",
        };
        println!("{word:<16} {}", f.text);
    }
    println!(
        "Other devices on that network cannot be tried from here. The board offers one address only."
    );
    match found.iter().any(|f| f.good == Some(false)) {
        true => Err("Not everything works as set.".into()),
        false => Ok(()),
    }
}

/// Returns the name of the network.
fn add_wifi(board: &Remote) -> Result<String, String> {
    let (name, passphrase) = network().map_err(|e| format!("No network was read: {e}."))?;
    store_network(board, &name, &passphrase)?;
    println!("{STORED}");
    Ok(name)
}

pub const STORED: &str = "Stored. The board also looks for this network from its next start on.";

pub fn store_network(board: &Remote, name: &str, passphrase: &Secret) -> Result<(), String> {
    if name.is_empty() || name.len() > 32 {
        return Err("The name of a network has 1 to 32 bytes.".into());
    }
    if !(8..=LONGEST_PASSPHRASE).contains(&passphrase.len()) {
        return Err("The passphrase has 8 to 63 characters.".into());
    }
    board.add_network(name, passphrase).map_err(|e| match e {
        Trouble::Refused => "The board did not store the network. It keeps four at most.".into(),
        e => explain(e),
    })
}

/// Name and passphrase, from the user or from two lines of a file.
fn network() -> io::Result<(String, Secret)> {
    let too_long = || io::Error::other("the passphrase is too long");
    if !stdin().is_terminal() {
        let mut text = Secret::new(vec![0; 256]);
        let mut n = 0;
        while n < text.len() {
            match stdin().read(&mut text.bytes_mut()[n..])? {
                0 => break,
                got => n += got,
            }
        }
        let mut lines = text.bytes()[..n]
            .split(|b| b"\r\n".contains(b))
            .filter(|l| !l.is_empty());
        let name = String::from_utf8(lines.next().unwrap_or_default().to_vec())
            .map_err(|_| io::Error::other("the name is not UTF-8"))?;
        let mut passphrase = Secret::with_capacity(LONGEST_PASSPHRASE);
        if !passphrase.extend(lines.next().unwrap_or_default()) {
            return Err(too_long());
        }
        return Ok((name, passphrase));
    }
    print!("Name of the network: ");
    stdout().flush()?;
    let mut name = String::new();
    stdin().read_line(&mut name)?;
    print!("Passphrase (not shown): ");
    stdout().flush()?;
    crate::input::watch()?;
    enable_raw_mode()?;
    let passphrase = hidden();
    disable_raw_mode()?;
    println!();
    let name = name.trim_end_matches(['\r', '\n']).to_owned();
    Ok((name, passphrase?.ok_or_else(too_long)?))
}

/// Reads a line without showing it. `None` if it is too long.
fn hidden() -> io::Result<Option<Secret>> {
    let mut text = Secret::with_capacity(LONGEST_PASSPHRASE);
    let mut fits = true;
    loop {
        let Some(Event::Key(key)) = crate::input::next(Duration::from_secs(60))? else {
            continue;
        };
        if key.kind == KeyEventKind::Release {
            continue;
        }
        match key.code {
            KeyCode::Enter => return Ok(fits.then_some(text)),
            KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                return Err(io::Error::other("stopped"));
            }
            KeyCode::Char('u') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                text.truncate(0);
                fits = true;
            }
            KeyCode::Char(c) => fits &= text.extend(c.encode_utf8(&mut [0; 4]).as_bytes()),
            KeyCode::Backspace => {
                let kept = std::str::from_utf8(text.bytes())
                    .ok()
                    .and_then(|s| s.char_indices().next_back())
                    .map_or(0, |(i, _)| i);
                text.truncate(kept);
            }
            _ => {}
        }
    }
}

fn managers(board: &Remote, list: &[Ipv4Addr]) -> Result<(), String> {
    for a in manage(board, list)? {
        println!("{a}");
    }
    Ok(())
}

/// Replaces the list of managers unless `list` is empty, and returns it.
pub fn manage(board: &Remote, list: &[Ipv4Addr]) -> Result<Vec<Ipv4Addr>, String> {
    board.managers(list).map_err(|e| match e {
        Trouble::Refused => {
            "The board kept its list. The new one must contain this computer.".into()
        }
        e => explain(e),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Option<Result<Command, String>> {
        let mut words = text.split(' ').map(str::to_owned);
        Command::parse(&words.next().unwrap(), words)
    }

    #[test]
    fn commands() {
        let is = |text, board: &str, action| {
            let board = board.to_owned();
            assert_eq!(parse(text), Some(Ok(Command { board, action })));
        };
        is("status", BOARD, Action::Status);
        is("status 192.0.2.17", "192.0.2.17", Action::Status);
        let none = Agreed::default();
        let update = |wanted, agreed| Action::Update(wanted, agreed);
        is("update", BOARD, update(Wanted::Newer, none));
        for text in ["update cabin 0.2.0-rc.1", "update cabin v0.2.0-rc.1"] {
            is(
                text,
                "cabin",
                update(Wanted::Version("0.2.0-rc.1".into()), none),
            );
        }
        is("versions", "", Action::Versions);
        is("versions cabin", "cabin", Action::Versions);
        is("update cabin local", "cabin", update(Wanted::Local, none));
        let file = || Wanted::File("air.bin".into());
        is("update cabin air.bin", "cabin", update(file(), none));
        let older = Agreed {
            older: true,
            ..none
        };
        is(
            "update cabin --downgrade air.bin",
            "cabin",
            update(file(), older),
        );
        let both = Agreed {
            loss: true,
            ..older
        };
        let text = "update cabin local --remove-options --downgrade";
        is(text, "cabin", update(Wanted::Local, both));
        is("add-wifi cabin", "cabin", Action::AddWiFi);
        is("managers cabin", "cabin", Action::Managers(Vec::new()));
        let list = [[192, 0, 2, 1], [192, 0, 2, 3]].map(Ipv4Addr::from);
        for text in [
            "managers cabin 192.0.2.1 192.0.2.3",
            "managers cabin 192.0.2.1,192.0.2.3",
        ] {
            is(text, "cabin", Action::Managers(list.to_vec()));
        }
        let new = Action::Rename("Cabin".into());
        is("rename 192.0.2.17 Cabin", "192.0.2.17", new);
        is("forget cabin", "cabin", Action::Forget);
        let access = |edit, yes, network| Action::Access(edit, Consent { yes, network });
        is("access", BOARD, access(None, false, false));
        is("access cabin", "cabin", access(None, false, false));
        is("access cabin verify", "cabin", Action::Verify);
        is(
            "access cabin off",
            "cabin",
            access(Some(Edit::Off), false, false),
        );
        let services = ["443=Web", "udp:53"].map(|s| access::Service::parse(s).unwrap());
        let allow = Edit::Allow {
            host: Ipv4Addr::new(192, 0, 2, 10),
            services: services.to_vec(),
            router: true,
        };
        is(
            "access cabin allow 192.0.2.10 443=Web udp:53 --yes --new-network --router",
            "cabin",
            access(Some(allow), true, true),
        );
        let two = Edit::Disable(vec!["web".into(), "udp:53".into()]);
        is(
            "access cabin disable web udp:53",
            "cabin",
            access(Some(two), false, false),
        );
        assert_eq!(parse("--port"), None);
        for bad in [
            "status --all",
            "status a b",
            "update a b c",
            "update a --all",
            "status --downgrade",
            "managers a b",
            "managers a 0.0.0.0",
            "rename",
            "rename a",
            "forget",
            "access a allow",
            "access a allow 443",
            "access a allow 192.0.2.10",
            "access a allow 192.0.2.10 0",
            "access a allow 192.0.2.10 1-65535",
            "access a allow 192.0.2.10 443 --all",
            "access a allow 192.0.2.0/24 443",
            "access a remove",
            "access a off web",
            "access a open",
            "status --yes",
        ] {
            assert!(parse(bad).unwrap().is_err(), "{bad}");
        }
    }
}
