//! The rules for the USB port of a hardened board. On any other board whoever has it can
//! replace the program, so there are none. See `docs/architecture/hardened-profile.md`.
use super::kind;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    /// Without settings. Whoever has the board sets it up.
    Empty,
    /// Received its settings since it started.
    Setup,
    /// Started with settings, or cannot use the ones it has.
    Closed,
}

/// Whether a board accepts a frame. The reset needs a finger on the button: no computer can
/// do that alone.
pub fn accepts(kind: u8, stage: Stage, button: impl FnOnce() -> bool) -> bool {
    match kind {
        kind::FORGET => button(),
        // Settings without a network do not survive a start, and this one restarts the board.
        kind::ROUTE => false,
        // The uplink through USB is never stored, so a closed board has none.
        kind::PACKET_IN => stage != Stage::Closed,
        _ => stage == Stage::Empty,
    }
}

/// The state alone. The address, the memory and the signal become zeros.
pub fn state_only(status: &[u8; 18]) -> [u8; 18] {
    let mut out = [0; 18];
    out[0] = status[0];
    out
}
