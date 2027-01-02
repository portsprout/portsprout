mod background;
mod command;
mod devices;
mod guide;
mod input;
mod web;

use std::ffi::OsStr;
use std::io::{self, BufRead, IsTerminal, Write, stderr, stdin, stdout};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use command::Command as Remote;
use guide::Guide;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use ratatui::crossterm::execute;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use sprout::app::Key;
use sprout::github::{ONLINE, Releases};
use sprout::reset;
use sprout::secret::Secret;
use sprout::store::Store;
use sprout::ui::{self, Palette, Theme};
use sprout::usb::Usb;
use sprout::wireguard::base64;

const HELP: &str = "\
Sets up Portsprout boards over USB and manages them over the network.

Usage: sprout [--port PATH [--no-reset]] [--private] [--light | --dark]
       sprout devices [--private] [--light | --dark]
       sprout web [--port PATH [--no-reset]] [--no-browser]
       sprout reset [--port PATH [--no-reset]] [--yes]
       sprout COMMAND [BOARD] ...

Without a command sprout guides through the installation over USB:

  --port PATH  Use this serial port and look for no other
  --no-reset   The port has no reset lines, as with an emulator. The board is in
               download mode, and starts its program when the port is closed
  --private    Start with names, addresses and links hidden
  --light      The terminal has a light background. By default sprout asks it
  --dark       The terminal has a dark background
  --help       Show this text
  --version    Show the version

sprout devices shows the boards that this computer knows, their state and whether an
update is ready, and updates them. If the output is not a terminal it prints them.

sprout web shows the guide and the list as a page in the browser of this computer. No
other computer can open the page. --no-browser only prints where it is.

sprout reset erases the Wi-Fi networks, the managers, the tunnel settings and the keys of
the VPN from a board on USB. The installed program stays. It asks before it erases,
unless --yes is given. It does not remove the board from the VPN or from the list.

Commands for a board that runs. BOARD is its name in this list, its tunnel address or
its name in the tailnet, by default portsprout-air. update, access, add-wifi and
managers need a computer that may manage the board:

  status [BOARD]                   Show state, signal, version and memory
  versions [BOARD]                 Show the published versions, and what they are to the
                                   one on the board
  update [BOARD [IMAGE]]           Install a newer version. IMAGE is the number of another
                                   one, local for the last build on this computer or a path
     --downgrade                   Agree to an older version
     --remove-options              Agree to lose an option of the board, such as a route
  access [BOARD [CHANGE]]          Show or change what the board shares of its LAN. One
                                   device, and up to eight of its ports. CHANGE is
     allow ADDRESS PORT[=NAME]...  Share ports of a device, such as 443=Web or udp:53
     disable | enable NAME...      Turn services off and on, by name or port
     remove NAME...                Remove services
     off | on                      Turn all of them off and on
     clear                         Forget the device and the network
     verify                        Try the services and one port that is not shared
     --yes                         Do not ask
     --new-network                 With --yes: agree to share on another Wi-Fi network
                                   than before
     --router                      Agree to share the router of the network
  add-wifi [BOARD]                 Store one more Wi-Fi network. Asks for its name and
                                   passphrase, or reads them as two lines from a file
  managers [BOARD [ADDRESS...]]    Show or replace the list of computers that may
                                   manage the board
  rename BOARD NAME                Give a board in the list another name
  forget BOARD                     Remove a board from this list only. The board
                                   keeps running and keeps its access to the VPN

sprout asks GitHub for the published versions with versions, update, devices and web. With
--offline, anywhere on the command line, it uses what is on this computer. A sprout that was
built without the feature online always does.";

struct Options {
    port: Option<String>,
    no_reset: bool,
    private: bool,
    light: Option<bool>,
    devices: bool,
    web: bool,
    no_browser: bool,
    reset: bool,
    yes: bool,
    command: Option<Remote>,
    offline: bool,
}

/// `Err` holds the text to print and whether it is an error.
fn options(args: impl Iterator<Item = String>) -> Result<Options, (String, bool)> {
    // It can stand anywhere, so that an alias of the shell can hold it.
    let (offline, args): (Vec<_>, Vec<_>) = args.partition(|a| a == "--offline");
    let mut args = args.into_iter().peekable();
    let mut o = Options {
        port: None,
        no_reset: false,
        private: false,
        light: None,
        devices: false,
        web: false,
        no_browser: false,
        reset: false,
        yes: false,
        command: None,
        offline: !offline.is_empty(),
    };
    if args.next_if(|a| a == "devices").is_some() {
        o.devices = true;
    } else if args.next_if(|a| a == "web").is_some() {
        o.web = true;
    } else if args.next_if(|a| a == "reset").is_some() {
        o.reset = true;
    } else if let Some(name) = args.next_if(|a| !a.starts_with('-')) {
        let unknown = || (format!("Unknown command {name}. See sprout --help."), true);
        let command = Remote::parse(&name, args).ok_or_else(unknown)?;
        o.command = Some(command.map_err(|text| (text, true))?);
        return Ok(o);
    }
    while let Some(arg) = args.next() {
        match &arg[..] {
            "--port" if !o.devices => {
                let missing = || ("--port needs a path.".to_owned(), true);
                o.port = Some(args.next().ok_or_else(missing)?);
            }
            "--no-reset" if !o.devices => o.no_reset = true,
            "--no-browser" if o.web => o.no_browser = true,
            "--yes" if o.reset => o.yes = true,
            "--private" if !o.web && !o.reset => o.private = true,
            "--light" if !o.web && !o.reset => o.light = Some(true),
            "--dark" if !o.web && !o.reset => o.light = Some(false),
            "--help" | "-h" => return Err((HELP.into(), false)),
            "--version" => {
                let more = if ONLINE {
                    ""
                } else {
                    ", without access to GitHub"
                };
                let text = format!("sprout {}{more}", env!("CARGO_PKG_VERSION"));
                return Err((text, false));
            }
            _ => return Err((format!("Unknown option {arg}. See sprout --help."), true)),
        }
    }
    if o.no_reset && o.port.is_none() {
        return Err(("--no-reset needs --port.".into(), true));
    }
    Ok(o)
}

fn main() -> ExitCode {
    let options = match options(std::env::args().skip(1)) {
        Ok(o) => o,
        Err((text, false)) => {
            println!("{text}");
            return ExitCode::SUCCESS;
        }
        Err((text, true)) => {
            eprintln!("{text}");
            return ExitCode::FAILURE;
        }
    };
    let starts: Vec<PathBuf> = [std::env::current_dir(), std::env::current_exe()]
        .into_iter()
        .flatten()
        .collect();
    let releases = match Releases::of_user(options.offline) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("sprout cannot keep versions: {e}.");
            return ExitCode::FAILURE;
        }
    };
    if let Some(command) = options.command {
        return match command.run(&starts, &releases) {
            Ok(()) => ExitCode::SUCCESS,
            Err(text) => {
                eprintln!("{text}");
                ExitCode::FAILURE
            }
        };
    }
    let store = match Store::of_user() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("sprout cannot keep a list of boards: {e}.");
            return ExitCode::FAILURE;
        }
    };
    if options.reset {
        return match factory_reset(options, &store) {
            Ok(()) => ExitCode::SUCCESS,
            Err(text) => {
                eprintln!("{text}");
                ExitCode::FAILURE
            }
        };
    }
    if !stdout().is_terminal() && options.devices {
        return match devices::print(&store, &releases) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("The list of boards cannot be used: {e}.");
                ExitCode::FAILURE
            }
        };
    }
    if !stdout().is_terminal() && !options.web {
        eprintln!("sprout needs a terminal.");
        return ExitCode::FAILURE;
    }
    // A signal ends the loop below, which restores the terminal or deletes a file.
    let ended = Arc::new(AtomicBool::new(false));
    for signal in [SIGHUP, SIGINT, SIGTERM] {
        if let Err(e) = signal_hook::flag::register(signal, ended.clone()) {
            eprintln!("sprout cannot handle signals: {e}");
            return ExitCode::FAILURE;
        }
    }
    if options.web {
        return end(web::run(options, &store, &releases, &starts, &ended));
    }
    let mut terminal = match input::watch().and_then(|()| ratatui::try_init()) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("sprout cannot use this terminal: {e}");
            return ExitCode::FAILURE;
        }
    };
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = execute!(stdout(), DisableBracketedPaste);
        hook(info);
    }));
    let _ = execute!(stdout(), EnableBracketedPaste);
    let theme = theme(options.light);
    let result = if options.devices {
        devices::run(
            &mut terminal,
            theme,
            options.private,
            &store,
            &releases,
            &starts,
            &ended,
        )
    } else {
        run(&mut terminal, options, theme, &store, &starts, &ended)
    };
    let _ = execute!(stdout(), DisableBracketedPaste);
    if ratatui::try_restore().is_err() {
        // It would print an error, which is a panic if the terminal is gone.
        std::mem::forget(terminal);
    }
    end(result)
}

fn factory_reset(options: Options, store: &Store) -> Result<(), String> {
    let mut input = stdin().lock();
    if !options.yes && !input.is_terminal() {
        return Err("Without a terminal, sprout reset needs --yes.".into());
    }
    let mut usb = Usb::new(options.port, options.no_reset);
    let answers = (!options.yes).then_some(&mut input as &mut dyn BufRead);
    reset::run(&mut usb, store, answers, &mut stdout())
}

fn end(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            // The terminal may be gone.
            let _ = writeln!(stderr(), "sprout stopped: {e}");
            ExitCode::FAILURE
        }
    }
}

fn theme(light: Option<bool>) -> Theme {
    let palette = Palette::detect(|name| std::env::var(name).ok());
    let light = match light {
        Some(light) => light,
        None => palette != Palette::None && background::is_light().unwrap_or(false),
    };
    Theme { palette, light }
}

fn run(
    terminal: &mut DefaultTerminal,
    options: Options,
    theme: Theme,
    store: &Store,
    starts: &[PathBuf],
    ended: &AtomicBool,
) -> io::Result<()> {
    let mut guide = Guide::start(options.port, options.no_reset, starts);
    if options.private {
        guide.app.hide();
    }
    let result = turns(terminal, &mut guide, theme, store, ended);
    // Also without a terminal, so that a write to the board ends after a whole block
    guide.end();
    result
}

fn turns(
    terminal: &mut DefaultTerminal,
    guide: &mut Guide,
    theme: Theme,
    store: &Store,
    ended: &AtomicBool,
) -> io::Result<()> {
    let mut drawn = None;
    while !guide.quit && !ended.load(Ordering::Relaxed) {
        if guide.turn(store)? {
            drawn = None;
        }
        let state = (guide.app.view(), guide.seconds());
        if drawn.as_ref() != Some(&state) {
            terminal.draw(|f| ui::draw(f, &state.0, theme))?;
            drawn = Some(state);
        }
        if let Some(event) = input::next(Duration::from_millis(50))? {
            if let Some(key) = key(event) {
                let effects = guide.app.key(key);
                guide.carry_out(effects);
            }
            drawn = None;
        }
    }
    Ok(())
}

fn key(event: Event) -> Option<Key> {
    let key = match event {
        Event::Paste(text) => return Some(Key::Paste(Secret::new(text.into_bytes()))),
        Event::Key(k) if k.kind != KeyEventKind::Release => k,
        _ => return None,
    };
    let control = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Char('c') if control => Key::Interrupt,
        KeyCode::Char('u') if control => Key::Clear,
        KeyCode::Char(_) if control => return None,
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Up | KeyCode::BackTab => Key::Up,
        KeyCode::Down | KeyCode::Tab => Key::Down,
        KeyCode::Backspace => Key::Backspace,
        _ => return None,
    })
}

/// `target`: a link or a file
fn browse(target: impl AsRef<OsStr>) -> io::Result<Child> {
    let program = if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    Command::new(program)
        .arg(target)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
}

fn copy(text: &str) -> io::Result<&'static str> {
    if cfg!(target_os = "macos") {
        let mut child = Command::new("pbcopy").stdin(Stdio::piped()).spawn()?;
        if let Some(mut input) = child.stdin.take() {
            input.write_all(text.as_bytes())?;
        }
        child.wait()?;
        return Ok("Copied.");
    }
    // The terminal puts it on the clipboard (OSC 52), also over SSH.
    write!(stdout(), "\x1b]52;c;{}\x07", base64(text.as_bytes()))?;
    stdout().flush()?;
    Ok("Sent to the clipboard of the terminal.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arguments() {
        let parse = |a: &[&str]| options(a.iter().map(|s| s.to_string()));
        assert!(parse(&["--port"]).is_err_and(|e| e.1));
        assert!(parse(&["--no-reset"]).is_err_and(|e| e.1));
        assert!(parse(&["--help"]).is_err_and(|e| !e.1));
        assert!(parse(&["--yes"]).is_err_and(|e| e.1));
        assert!(parse(&["reset", "cabin"]).is_err_and(|e| e.1));
        assert!(parse(&["reset"]).is_ok_and(|o| o.reset && !o.yes));
        assert!(parse(&["reset", "--yes"]).is_ok_and(|o| o.reset && o.yes));
        let o = parse(&["--port", "/dev/example", "--no-reset"])
            .ok()
            .unwrap();
        assert_eq!(
            (o.port.as_deref(), o.no_reset),
            (Some("/dev/example"), true)
        );
        assert!(!o.offline);
        for args in [
            &["--offline", "devices"][..],
            &["web", "--offline"],
            &["update", "--offline", "cabin"],
        ] {
            assert!(parse(args).is_ok_and(|o| o.offline), "{args:?}");
        }
    }
}
