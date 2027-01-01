//! Waits for the person at the terminal.
use std::io::{self, ErrorKind, IsTerminal, stdin};
use std::sync::LazyLock;
use std::time::Duration;

use ratatui::crossterm::event::{self, Event};
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::Errno;

/// Whether the keys come from the standard input. Linux does not call a terminal one any
/// more when it is gone, so this has to be asked before.
pub static FROM_STDIN: LazyLock<bool> = LazyLock::new(|| stdin().is_terminal());

/// `None` if nothing happens for so long. An error says that the terminal is gone, for
/// example because its window was closed.
///
/// crossterm reads without an end from a terminal that is gone, so it is asked only after
/// the terminal was found to be there, and never to wait.
pub fn next(patience: Duration) -> io::Result<Option<Event>> {
    // crossterm opens the terminal itself if the standard input is something else.
    if !*FROM_STDIN {
        return event::poll(patience)?.then(event::read).transpose();
    }
    // It may hold events that it has read before, and a change of the size is no input.
    for patience in [Duration::ZERO, patience] {
        if !present(patience)? {
            return Err(io::Error::new(
                ErrorKind::UnexpectedEof,
                "the terminal is gone",
            ));
        }
        if event::poll(Duration::ZERO)? {
            return event::read().map(Some);
        }
    }
    Ok(None)
}

/// Waits for input, and says whether there still is a terminal.
fn present(patience: Duration) -> io::Result<bool> {
    let input = stdin();
    let left = Timespec::try_from(patience).map_err(io::Error::other)?;
    let mut asked = [PollFd::new(&input, PollFlags::IN)];
    match poll(&mut asked, Some(&left)) {
        // The caller looks at signals.
        Ok(_) | Err(Errno::INTR) => {}
        Err(e) => return Err(e.into()),
    }
    let gone = PollFlags::HUP | PollFlags::ERR;
    Ok(!asked[0].revents().intersects(gone))
}
