//! The real program on a pseudo-terminal.
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::process::{Child, Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};

use serialport::{SerialPort, TTYPort};

fn start() -> (Child, TTYPort) {
    let (mut ours, theirs) = TTYPort::pair().unwrap();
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
        // A port that does not exist, so that no real board is looked for.
        .args(["--port", "/nonexistent/port"])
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

fn holds(all: &[u8], text: &[u8]) -> bool {
    all.windows(text.len()).any(|w| w == text)
}

#[test]
fn it_fits_the_background_and_a_signal_restores_the_terminal() {
    let (mut child, mut port) = start();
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
    let rest = read(&mut port, |_| {
        status = child.try_wait().unwrap();
        status.is_some()
    });
    let _ = child.kill();
    assert!(status.is_some_and(|s| s.success()), "{status:?}");
    // Paste mode off, normal screen, visible cursor
    for text in [&b"\x1b[?2004l"[..], b"\x1b[?1049l", b"\x1b[?25h"] {
        assert!(holds(&rest, text), "{text:?}");
    }
}
