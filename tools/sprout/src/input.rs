//! Waits for the person at the terminal.
use std::io::{self, ErrorKind, IsTerminal, stdin};
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::stdio::dup2_stdin;

static GONE: AtomicBool = AtomicBool::new(false);

/// Looks from now on whether the terminal is still there. It goes when its window is closed.
///
/// crossterm reads without an end from a terminal that is gone, and it can go during such a
/// read. So the standard input is replaced then, by one that has nothing to read.
pub fn watch() -> io::Result<()> {
    // crossterm opens the terminal itself if the standard input is something else.
    if !stdin().is_terminal() {
        return Ok(());
    }
    let (silence, other_end) = UnixStream::pair()?;
    silence.set_nonblocking(true)?;
    thread::spawn(move || {
        while present() {
            thread::sleep(Duration::from_millis(100));
        }
        GONE.store(true, Ordering::Relaxed);
        let _ = dup2_stdin(&silence);
        // Otherwise the input has an end, and crossterm reads that without an end too.
        std::mem::forget(other_end);
    });
    Ok(())
}

/// `None` if nothing happens for so long. An error says that the terminal is gone.
pub fn next(patience: Duration) -> io::Result<Option<Event>> {
    let event = event::poll(patience)?.then(event::read).transpose();
    if GONE.load(Ordering::Relaxed) {
        return Err(io::Error::new(
            ErrorKind::UnexpectedEof,
            "the terminal is gone",
        ));
    }
    event
}

fn present() -> bool {
    let input = stdin();
    let mut asked = [PollFd::new(&input, PollFlags::IN)];
    // A signal can interrupt it. The next question follows soon.
    poll(&mut asked, Some(&Timespec::default())).is_err()
        || !asked[0]
            .revents()
            .intersects(PollFlags::HUP | PollFlags::ERR)
}
