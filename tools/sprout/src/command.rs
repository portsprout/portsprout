//! The commands for a board that is reached over the network.
use std::io::{self, IsTerminal, Read, Write, stdin, stdout};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use ratatui::crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use sprout::files;
use sprout::flash::Release;
use sprout::fleet::{span, suits};
use sprout::link::Report;
use sprout::remote::{self, Info, Remote, Trouble, explain};
use sprout::reset;
use sprout::secret::Secret;
use sprout::service;
use sprout::store::{self, Store};

/// The name that a board has in a tailnet
const BOARD: &str = "portsprout-air";
const LONGEST_PASSPHRASE: usize = 63;
const COMMANDS: [&str; 6] = [
    "status", "update", "add-wifi", "managers", "rename", "forget",
];

#[derive(Debug, PartialEq)]
pub enum Action {
    Status,
    Update(Option<PathBuf>),
    AddWiFi,
    /// Shows the list if this one is empty.
    Managers(Vec<Ipv4Addr>),
    Rename(String),
    Forget,
}

#[derive(Debug, PartialEq)]
pub struct Command {
    board: String,
    action: Action,
}

impl Command {
    /// `None` if `name` is not a command.
    pub fn parse(
        name: &str,
        mut args: impl Iterator<Item = String>,
    ) -> Option<Result<Self, String>> {
        if !COMMANDS.contains(&name) {
            return None;
        }
        let board = match args.next() {
            Some(b) => b,
            None if matches!(name, "rename" | "forget") => {
                return Some(Err("Which board? See sprout devices.".into()));
            }
            None => BOARD.into(),
        };
        if board.starts_with('-') {
            return Some(Err(format!("Unknown option {board}. See sprout --help.")));
        }
        let action = match name {
            "status" => Action::Status,
            "update" => Action::Update(args.next().map(|p| files::expand(&p))),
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
    pub fn run(self, starts: &[PathBuf]) -> Result<(), String> {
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
            Action::Update(path) => update(&board, path, starts).map(|()| None),
            Action::AddWiFi => add_wifi(&board).map(Some),
            Action::Managers(list) => managers(&board, &list).map(|()| None),
            _ => return status(&board, &store),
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
        store::remember(all, &address, project, &info.build);
        store::add_network(all, &address, network.unwrap_or_default());
    });
    if let Err(e) = change {
        eprintln!("{}", unusable(e));
    }
}

fn status(board: &Remote, store: &Store) -> Result<(), String> {
    let (project, info) = board.look().map_err(explain)?;
    let name = service::by_project(&project).map_or(&project[..], |s| s.name);
    println!("{}", describe(name, &info));
    note(store, board, &project, &info, None);
    Ok(())
}

fn describe(service: &str, i: &Info) -> String {
    let state = match i.report {
        Report::Online { .. } => "Online",
        Report::Reconnecting => "Reconnecting",
        _ => "Not connected",
    };
    format!(
        "{state}, {} dBm, running for {}\n\
         {service}, build {}\n\
         Free memory {} KB, {} KB at the lowest",
        i.signal,
        span(i.uptime),
        i.build,
        i.free / 1024,
        i.lowest / 1024
    )
}

fn update(board: &Remote, path: Option<PathBuf>, starts: &[PathBuf]) -> Result<(), String> {
    let (project, info) = board.look().map_err(explain)?;
    let running = service::known(&project)?;
    let release: Release = match path {
        Some(p) => files::load(&p).map_err(sprout::app::load_error)?,
        None => files::built(starts)
            .into_iter()
            .find(|r| r.service == running)
            .ok_or_else(|| {
                format!(
                    "No image of {} was found. Give its path after the board.",
                    running.name
                )
            })?,
    };
    suits(running, &release)?;
    if info.build == release.build {
        println!("The board already runs build {}.", info.build);
        return Ok(());
    }
    println!(
        "{}: build {} replaces {}.",
        running.name, release.build, info.build
    );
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
    println!("The board runs build {} and keeps it.", release.build);
    Ok(())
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
        is("update", BOARD, Action::Update(None));
        is(
            "update cabin air.bin",
            "cabin",
            Action::Update(Some("air.bin".into())),
        );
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
        assert_eq!(parse("--port"), None);
        for bad in [
            "status --all",
            "status a b",
            "update a b c",
            "managers a b",
            "managers a 0.0.0.0",
            "rename",
            "rename a",
            "forget",
        ] {
            assert!(parse(bad).unwrap().is_err(), "{bad}");
        }
    }
}
