//! The commands for a board that is reached over the network.
use std::io::{self, ErrorKind, IsTerminal, Read, Write, stdin, stdout};
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::terminal::{disable_raw_mode, enable_raw_mode};
use sprout::files;
use sprout::flash::Release;
use sprout::link::Report;
use sprout::remote::{self, Info, Remote, Trouble};
use sprout::secret::Secret;
use sprout::service;

/// The name that a board has in a tailnet
const BOARD: &str = "portsprout-air";
const LONGEST_PASSPHRASE: usize = 63;

#[derive(Debug, PartialEq)]
pub enum Action {
    Status,
    Update(Option<PathBuf>),
    AddWiFi,
    /// Shows the list if this one is empty.
    Managers(Vec<Ipv4Addr>),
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
        if !["status", "update", "add-wifi", "managers"].contains(&name) {
            return None;
        }
        let board = args.next().unwrap_or_else(|| BOARD.into());
        if board.starts_with('-') {
            return Some(Err(format!("Unknown option {board}. See sprout --help.")));
        }
        let action = match name {
            "status" => Action::Status,
            "update" => Action::Update(args.next().map(|p| files::expand(&p))),
            "add-wifi" => Action::AddWiFi,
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
        let board = Remote::new(&self.board).map_err(explain)?;
        match self.action {
            Action::Status => status(&board),
            Action::Update(path) => update(&board, path, starts),
            Action::AddWiFi => add_wifi(&board),
            Action::Managers(list) => managers(&board, &list),
        }
    }
}

fn status(board: &Remote) -> Result<(), String> {
    let info = board.info().map_err(explain)?;
    // Early versions do not know the question.
    let name = match board.project() {
        Ok(p) => service::by_project(&p).map_or(p, |s| s.name.to_owned()),
        Err(Trouble::NotAllowed) => "Tailscale".to_owned(),
        Err(e) => return Err(explain(e)),
    };
    println!("{}", describe(&name, &info));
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

fn span(d: Duration) -> String {
    let minutes = d.as_secs() / 60;
    match (minutes / (24 * 60), minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => format!("{} s", d.as_secs()),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

fn update(board: &Remote, path: Option<PathBuf>, starts: &[PathBuf]) -> Result<(), String> {
    let project = match board.project() {
        Err(Trouble::NotAllowed) => "portsprout_air".to_owned(),
        other => other.map_err(explain)?,
    };
    let running = service::by_project(&project)
        .ok_or_else(|| format!("The board runs {project}, which sprout does not know."))?;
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
    if release.service != running {
        return Err(format!(
            "The board runs {} and the image is {}. sprout changes the service over USB only.",
            running.name, release.service.name
        ));
    }
    let info = board.info().map_err(explain)?;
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

fn add_wifi(board: &Remote) -> Result<(), String> {
    let (name, passphrase) = network().map_err(|e| format!("No network was read: {e}."))?;
    if name.is_empty() || name.len() > 32 {
        return Err("The name of a network has 1 to 32 bytes.".into());
    }
    if passphrase.len() < 8 {
        return Err("The passphrase has 8 to 63 characters.".into());
    }
    match board.add_network(&name, &passphrase) {
        Err(Trouble::Refused) => {
            Err("The board did not store the network. It keeps four at most.".into())
        }
        other => other.map_err(explain),
    }?;
    println!("Stored. The board also looks for this network from its next start on.");
    Ok(())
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
        let Event::Key(key) = event::read()? else {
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
    match board.managers(list) {
        Ok(all) => {
            for a in all {
                println!("{a}");
            }
            Ok(())
        }
        Err(Trouble::Refused) => {
            Err("The board kept its list. The new one must contain this computer.".into())
        }
        Err(e) => Err(explain(e)),
    }
}

fn explain(t: Trouble) -> String {
    match t {
        Trouble::UnknownName => {
            "No board of this name was found. Give its tunnel address instead.".into()
        }
        Trouble::NoAnswer(ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            "The board does not answer in time. Is it powered, and is the VPN of this computer \
             on? It serves one computer at a time and may be busy."
                .into()
        }
        Trouble::NoAnswer(kind) => format!(
            "The board does not answer ({kind}). Is it powered, and is the VPN of this computer on?"
        ),
        Trouble::NotAllowed => "The board closed the connection. This computer may not be one of \
             its managers, or the version on the board does not know the request."
            .into(),
        Trouble::Strange => "The answer is not one of a Portsprout board.".into(),
        Trouble::Stopped(sent) => format!(
            "The transfer stopped after {} KB. The board keeps its version.",
            sent / 1024
        ),
        Trouble::Refused => "The board refused the image and keeps its version. It may be older, \
             or the board may require a signature."
            .into(),
        Trouble::Returned => "The board has restarted with its previous version.".into(),
        Trouble::Silent => {
            "The new version does not answer. The board returns to the previous one by itself."
                .into()
        }
    }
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
        assert_eq!(parse("--port"), None);
        for bad in [
            "status --all",
            "status a b",
            "update a b c",
            "managers a b",
            "managers a 0.0.0.0",
        ] {
            assert!(parse(bad).unwrap().is_err(), "{bad}");
        }
    }

    #[test]
    fn durations() {
        for (seconds, text) in [
            (59, "59 s"),
            (60, "1 min"),
            (3 * 3600 + 120, "3 h 2 min"),
            (90_000, "1 d 1 h"),
        ] {
            assert_eq!(span(Duration::from_secs(seconds)), text);
        }
    }
}
