mod background;
mod command;
mod devices;
mod web;

use std::ffi::OsStr;
use std::io::{self, IsTerminal, Write, stdout};
use std::path::PathBuf;
use std::process::{Child, Command, ExitCode, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, TryRecvError, channel};
use std::thread;
use std::time::{Duration, Instant};

use command::Command as Remote;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEventKind, KeyModifiers,
};
use ratatui::crossterm::execute;
use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
use sprout::app::{App, Effect, Key};
use sprout::files;
use sprout::remote;
use sprout::secret::Secret;
use sprout::store::{self, Store};
use sprout::ui::{self, Palette, Theme};
use sprout::usb::Usb;
use sprout::wireguard::base64;
use sprout::work::{self, Task};

const HELP: &str = "\
Sets up Portsprout boards over USB and manages them over the network.

Usage: sprout [--port PATH [--no-reset]] [--private] [--light | --dark]
       sprout devices [--private] [--light | --dark]
       sprout web [--no-browser]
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

sprout web shows the same list as a page in the browser of this computer. No other
computer can open the page. --no-browser only prints where it is.

Commands for a board that runs. BOARD is its name in this list, its tunnel address or
its name in the tailnet, by default portsprout-air. update, add-wifi and managers need
a computer that may manage the board:

  status [BOARD]                   Show state, signal, version and memory
  update [BOARD [IMAGE]]           Install the newest image that was built, or IMAGE
  add-wifi [BOARD]                 Store one more Wi-Fi network. Asks for its name and
                                   passphrase, or reads them as two lines from a file
  managers [BOARD [ADDRESS...]]    Show or replace the list of computers that may
                                   manage the board
  rename BOARD NAME                Give a board in the list another name
  forget BOARD                     Remove a board from the list";

struct Options {
    port: Option<String>,
    no_reset: bool,
    private: bool,
    light: Option<bool>,
    devices: bool,
    web: bool,
    no_browser: bool,
    command: Option<Remote>,
}

/// `Err` holds the text to print and whether it is an error.
fn options(args: impl Iterator<Item = String>) -> Result<Options, (String, bool)> {
    let mut args = args.peekable();
    let mut o = Options {
        port: None,
        no_reset: false,
        private: false,
        light: None,
        devices: false,
        web: false,
        no_browser: false,
        command: None,
    };
    if args.next_if(|a| a == "devices").is_some() {
        o.devices = true;
    } else if args.next_if(|a| a == "web").is_some() {
        o.web = true;
    } else if let Some(name) = args.next_if(|a| !a.starts_with('-')) {
        let unknown = || (format!("Unknown command {name}. See sprout --help."), true);
        let command = Remote::parse(&name, args).ok_or_else(unknown)?;
        o.command = Some(command.map_err(|text| (text, true))?);
        return Ok(o);
    }
    let guide = !o.devices && !o.web;
    while let Some(arg) = args.next() {
        match &arg[..] {
            "--port" if guide => {
                let missing = || ("--port needs a path.".to_owned(), true);
                o.port = Some(args.next().ok_or_else(missing)?);
            }
            "--no-reset" if guide => o.no_reset = true,
            "--no-browser" if o.web => o.no_browser = true,
            "--private" if !o.web => o.private = true,
            "--light" if !o.web => o.light = Some(true),
            "--dark" if !o.web => o.light = Some(false),
            "--help" | "-h" => return Err((HELP.into(), false)),
            "--version" => return Err((format!("sprout {}", env!("CARGO_PKG_VERSION")), false)),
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
    if let Some(command) = options.command {
        return match command.run(&starts) {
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
    if !stdout().is_terminal() && options.devices {
        return match devices::print(&store) {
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
        return end(web::run(&store, &starts, !options.no_browser, &ended));
    }
    let mut terminal = match ratatui::try_init() {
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
            &starts,
            &ended,
        )
    } else {
        run(&mut terminal, options, theme, &store, &starts, &ended)
    };
    let _ = execute!(stdout(), DisableBracketedPaste);
    ratatui::restore();
    end(result)
}

fn end(result: io::Result<()>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("sprout stopped: {e}");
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
    let (tasks, task_list) = channel();
    let (news_sender, news) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker = thread::spawn({
        let stop = stop.clone();
        move || {
            let mut device = Usb::new(options.port, options.no_reset);
            work::run(&mut device, &task_list, &news_sender, &stop);
        }
    });

    let clock = Instant::now();
    let (mut app, effects) = App::new(files::built(starts), remote::own_tailnet_address());
    if options.private {
        app.hide();
    }
    let mut quit = carry_out(effects, &mut app, &tasks, &stop);
    let mut drawn = None;
    let mut noted = None;
    while !quit {
        let now = clock.elapsed();
        app.tick(now);
        loop {
            let effects = match news.try_recv() {
                Ok(n) => app.news(n),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    return Err(io::Error::other("the part that talks to the board failed"));
                }
            };
            drawn = None;
            quit |= carry_out(effects, &mut app, &tasks, &stop);
        }
        let installed = app.installed();
        if let Some((address, project, build, network)) = &installed
            && noted.as_ref() != Some(address)
        {
            noted = Some(*address);
            let address = address.to_string();
            let change = store.change(|all| {
                store::remember(all, &address, project, build);
                store::add_network(all, &address, network);
            });
            if change.is_err() {
                app.outcome("The list of boards on this computer was not changed.");
            }
        }
        if ended.load(Ordering::Relaxed) {
            stop.store(true, Ordering::Relaxed);
            break;
        }
        let view = app.view();
        let state = (view, now.as_secs());
        if drawn.as_ref() != Some(&state) {
            terminal.draw(|f| ui::draw(f, &state.0, theme))?;
            drawn = Some(state);
        }
        if event::poll(Duration::from_millis(50))? {
            if let Some(key) = key(event::read()?) {
                let effects = app.key(key);
                quit |= carry_out(effects, &mut app, &tasks, &stop);
            }
            drawn = None;
        }
    }
    // The worker ends its step and starts the program on the board.
    let _ = tasks.send(Task::Leave);
    let patience = Instant::now();
    while !worker.is_finished() && patience.elapsed() < Duration::from_secs(5) {
        thread::sleep(Duration::from_millis(20));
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

/// Returns whether the program ends.
fn carry_out(effects: Vec<Effect>, app: &mut App, tasks: &Sender<Task>, stop: &AtomicBool) -> bool {
    let mut quit = false;
    for effect in effects {
        match effect {
            Effect::Do(task) => {
                stop.store(false, Ordering::Relaxed);
                // Without a worker the news channel reports it.
                let _ = tasks.send(task);
            }
            Effect::Stop => stop.store(true, Ordering::Relaxed),
            Effect::Quit => quit = true,
            Effect::Browse(url) => app.outcome(match browse(&url.0) {
                Ok(_) => "The link opens in your browser.",
                Err(_) => "No browser was found. Copy the link instead.",
            }),
            Effect::Copy(url) => app.outcome(match copy(&url.0) {
                Ok(text) => text,
                Err(_) => "Copying failed. Select the link instead.",
            }),
            Effect::CopyKey(key) => app.outcome(match copy(&key) {
                Ok(text) => text,
                Err(_) => "Copying failed. Select the key instead.",
            }),
        }
    }
    quit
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
        let o = parse(&["--port", "/dev/example", "--no-reset"])
            .ok()
            .unwrap();
        assert_eq!(
            (o.port.as_deref(), o.no_reset),
            (Some("/dev/example"), true)
        );
    }
}
