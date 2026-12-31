//! Asks the terminal for the colour of its background.
use std::io::{self, Write, stdout};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use rustix::io::read;
use rustix::stdio::stdin;

const PATIENCE: Duration = Duration::from_millis(500);

/// `None` if the terminal does not tell. It must be in raw mode, and nothing else
/// may read from it meanwhile.
pub fn is_light() -> Option<bool> {
    // Every terminal answers the second question, so that there is no need to
    // wait for one that ignores the first.
    write!(stdout(), "\x1b]11;?\x07\x1b[c").ok()?;
    stdout().flush().ok()?;
    parse(&answer().ok()?)
}

fn answer() -> io::Result<Vec<u8>> {
    let end = Instant::now() + PATIENCE;
    let (mut all, mut buf) = (Vec::new(), [0; 64]);
    while !complete(&all) {
        let left = end.saturating_duration_since(Instant::now());
        let left = Timespec::try_from(left).map_err(io::Error::other)?;
        let input = stdin();
        if poll(&mut [PollFd::new(&input, PollFlags::IN)], Some(&left))? == 0 {
            break;
        }
        match read(stdin(), &mut buf)? {
            0 => break,
            n => all.extend(&buf[..n]),
        }
    }
    Ok(all)
}

/// The answer to the second question has the form `ESC [ ? ... c`.
fn complete(all: &[u8]) -> bool {
    let start = all.windows(3).position(|w| w == b"\x1b[?");
    start.is_some_and(|i| all[i..].contains(&b'c'))
}

/// The colour has the form `rgb:RRRR/GGGG/BBBB`, with one to four digits each.
fn parse(all: &[u8]) -> Option<bool> {
    let text = String::from_utf8_lossy(all);
    let (_, colour) = text.split_once("]11;rgb:")?;
    let mut parts = colour.split(|c: char| !c.is_ascii_hexdigit());
    let mut part = || {
        let digits = parts.next().filter(|d| (1..=4).contains(&d.len()))?;
        let most = (1u32 << (4 * digits.len())) - 1;
        Some(u32::from_str_radix(digits, 16).ok()? as f32 / most as f32)
    };
    let (r, g, b) = (part()?, part()?, part()?);
    Some(0.299 * r + 0.587 * g + 0.114 * b > 0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers() {
        let answer = |colour: &str| format!("\x1b]11;rgb:{colour}\x07\x1b[?62;22c").into_bytes();
        assert_eq!(parse(&answer("1919/1515/2929")), Some(false));
        assert_eq!(parse(&answer("f6/f5/fb")), Some(true));
        assert_eq!(parse(&answer("fffff/0/0")), None);
        assert_eq!(parse(&answer("ff/ff")), None);
        assert_eq!(parse(b"\x1b[?1;2c"), None);
        assert!(complete(&answer("0/0/0")));
        // The digits of the colour end no answer.
        assert!(!complete(b"\x1b]11;rgb:cccc/cccc/cccc\x07"));
    }
}
