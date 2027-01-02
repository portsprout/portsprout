//! The real program on a pseudo-terminal.
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::{Duration, Instant};

use rustix::io::{Errno, FdFlags, fcntl_setfd};
use serialport::{SerialPort, TTYPort};

static STARTING: Mutex<()> = Mutex::new(());

fn start(arguments: &[&str]) -> (Child, TTYPort) {
    // Otherwise a program inherits the terminals of other tests, which then stay open.
    let _alone = STARTING.lock();
    let (mut ours, theirs) = TTYPort::pair().unwrap();
    for port in [&ours, &theirs] {
        // The port stays open in this function while the descriptor is used.
        let fd = unsafe { BorrowedFd::borrow_raw(port.as_raw_fd()) };
        fcntl_setfd(fd, FdFlags::CLOEXEC).unwrap();
    }
    let size = rustix::termios::Winsize {
        ws_row: 24,
        ws_col: 80,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    ours.set_timeout(Duration::from_millis(50)).unwrap();
    // The port stays open in this function while the descriptor is copied.
    let fd = unsafe { BorrowedFd::borrow_raw(theirs.as_raw_fd()) };
    rustix::termios::tcsetwinsize(fd, size).unwrap();
    let side = || Stdio::from(File::from(fd.try_clone_to_owned().unwrap()));
    let child = Command::new(env!("CARGO_BIN_EXE_sprout"))
        .args(arguments)
        .env("XDG_CONFIG_HOME", env!("CARGO_TARGET_TMPDIR"))
        .env("TERM", "xterm-256color")
        .env("COLORTERM", "truecolor")
        .env_remove("NO_COLOR")
        .stdin(side())
        .stdout(side())
        .stderr(side())
        .spawn()
        .unwrap();
    (child, ours)
}

// A port that does not exist, so that no real board is looked for.
const GUIDE: [&str; 2] = ["--port", "/nonexistent/port"];

/// Reads until `done` or for ten seconds.
fn read(port: &mut TTYPort, mut done: impl FnMut(&[u8]) -> bool) -> Vec<u8> {
    let (mut all, mut buf) = (Vec::new(), [0; 4096]);
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end && !done(&all) {
        match port.read(&mut buf) {
            Ok(n) => all.extend(&buf[..n]),
            // The program has closed its side, and is about to end.
            Err(_) => sleep(Duration::from_millis(10)),
        }
    }
    all
}

/// Reads what a program that has ended left in the terminal, for two seconds at most. Not
/// through the port: on Linux it reports that the other side is closed although there is
/// still something to read.
fn unread(port: &TTYPort) -> Vec<u8> {
    // The port stays open in this function while the descriptor is used.
    let fd = unsafe { BorrowedFd::borrow_raw(port.as_raw_fd()) };
    rustix::io::ioctl_fionbio(fd, true).unwrap();
    let (mut all, mut buf) = (Vec::new(), [0; 4096]);
    let end = Instant::now() + Duration::from_secs(2);
    while Instant::now() < end {
        match rustix::io::read(fd, &mut buf) {
            Ok(0) | Err(Errno::IO) => break, // closed and empty, on macOS and on Linux
            Ok(n) => all.extend(&buf[..n]),
            Err(_) => sleep(Duration::from_millis(10)),
        }
    }
    all
}

fn holds(all: &[u8], text: &[u8]) -> bool {
    all.windows(text.len()).any(|w| w == text)
}

// macOS drops what nobody has read when the program ends.
#[cfg(target_os = "linux")]
#[test]
fn the_last_output_can_be_read_after_the_end() {
    let (mut child, port) = start(&["--version"]);
    assert!(child.wait().unwrap().success());
    assert!(holds(&unread(&port), b"sprout "));
}

#[test]
fn it_fits_the_background_and_a_signal_restores_the_terminal() {
    let (mut child, mut port) = start(&GUIDE);
    let first = read(&mut port, |all| holds(all, b"\x1b[c"));
    assert!(holds(&first, b"\x1b[?1049h"), "no alternate screen");
    assert!(holds(&first, b"\x1b]11;?\x07"), "no question");
    let white = b"\x1b]11;rgb:ffff/ffff/ffff\x07\x1b[?1;2c";
    port.write_all(white).unwrap();
    // The orange for a light background
    let orange = b"48;2;179;56;15";
    let drawn = read(&mut port, |all| holds(all, orange));
    assert!(holds(&drawn, orange), "not drawn for a light background");
    let pid = child.id().to_string();
    assert!(Command::new("kill").arg(pid).status().unwrap().success());
    let mut status = None;
    let mut rest = read(&mut port, |_| {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    rest.extend(unread(&port));
    let _ = child.kill();
    assert!(status.is_some_and(|s| s.success()), "{status:?}");
    // Paste mode off, normal screen, visible cursor
    for text in [&b"\x1b[?2004l"[..], b"\x1b[?1049l", b"\x1b[?25h"] {
        assert!(holds(&rest, text), "{text:?}");
    }
}

/// The exit code, or `None` if the program does not end by itself
fn code(mut child: Child, patience: Duration) -> Option<i32> {
    let end = Instant::now() + patience;
    let mut status = None;
    while status.is_none() && Instant::now() < end {
        sleep(Duration::from_millis(20));
        status = child.try_wait().unwrap();
    }
    let _ = child.kill();
    let _ = child.wait();
    status.and_then(|s| s.code())
}

/// Waits until the program has drawn something.
fn drawn(port: &mut TTYPort) {
    read(port, |all| holds(all, b"\x1b[c"));
    port.write_all(b"\x1b[?1;2c").unwrap();
    // The product's name on every screen
    assert!(holds(
        &read(port, |all| holds(all, b"Portsprout")),
        b"Portsprout"
    ));
}

#[test]
fn it_ends_when_the_terminal_is_gone() {
    for arguments in [&GUIDE[..], &["devices", "--offline"]] {
        // It can go at any moment, also while the program reads from it.
        for round in 0..12 {
            let (child, mut port) = start(arguments);
            drawn(&mut port);
            sleep(Duration::from_micros(round * 90));
            drop(port);
            // Not the code of a panic
            let code = code(child, Duration::from_secs(10));
            assert_eq!(code, Some(1), "{arguments:?}, round {round}");
        }
    }
}

#[test]
fn many_keys_at_once_are_all_read_without_a_wait() {
    let (child, mut port) = start(&["devices", "--offline"]);
    drawn(&mut port);
    let mut keys = b"\x1b[B".repeat(200);
    keys.push(3); // Ctrl-C
    port.write_all(&keys).unwrap();
    let ended = std::thread::spawn(move || code(child, Duration::from_secs(5)));
    read(&mut port, |_| ended.is_finished());
    assert_eq!(ended.join().unwrap(), Some(0));
}
