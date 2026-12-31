//! Portsprout Air: provisioning, uplink selection and the test service.
//! The Tailscale protocol itself lives in MicroLink behind `bridge.c`.
#![cfg_attr(not(test), no_std)]

#[cfg(not(test))]
mod device;
// Exports the C interface that MicroLink calls.
use pq_handshake as _;

mod serve;
mod slip;
#[cfg(test)]
mod tests;

/// Frame types on the USB port. Lower case is host to device.
#[cfg_attr(test, allow(dead_code))]
mod kind {
    pub const PEER: u8 = b'n';
    pub const WIFI: u8 = b'w';
    pub const WIFI_SAVE: u8 = b's';
    pub const FORGET: u8 = b'f';
    pub const USB_UPLINK: u8 = b'u';
    pub const PACKET_IN: u8 = b'p';
    pub const PACKET_OUT: u8 = b'P';
    pub const LOGIN_URL: u8 = b'A';
    pub const STATUS: u8 = b'S';
    pub const READY: u8 = b'R';
}

/// Receive and transmit buffers of the USB port. A board with stored
/// credentials never carries packets there, only commands, status and logs.
fn usb_buffers(credentials_stored: bool) -> (u32, u32) {
    if credentials_stored {
        (1024, 2048)
    } else {
        (4096, 8192)
    }
}

/// Wi-Fi credentials: SSID length, SSID, then the passphrase.
fn parse_wifi(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&n, rest) = body.split_first()?;
    let (ssid, pass) = rest.split_at_checked(n.into())?;
    ((1..=32).contains(&ssid.len()) && (8..=63).contains(&pass.len())).then_some((ssid, pass))
}

/// A tailnet address that always gets one of the few peer slots. 0 for none.
fn priority_peer(body: &[u8]) -> u32 {
    body.try_into().map_or(0, u32::from_be_bytes)
}

/// One request on the test service: an operation and a byte count.
#[derive(Debug, PartialEq)]
enum Request {
    /// Send this many bytes.
    Source(u32),
    /// Receive this many bytes, then answer with the count.
    Sink(u32),
    /// Report the state of the board.
    Info,
    /// Report heap and stack margins, reserved peer only.
    Memory,
    /// Receive a new application of this many bytes, reserved peer only.
    Update(u32),
}

impl Request {
    const LEN: usize = 5;
    const MAX: u32 = 64 << 20;

    fn parse(b: &[u8; Self::LEN]) -> Option<Self> {
        let n = u32::from_be_bytes([b[1], b[2], b[3], b[4]]);
        if n > Self::MAX {
            return None;
        }
        match b[0] {
            b'S' => Some(Self::Source(n)),
            b'D' => Some(Self::Sink(n)),
            b'I' => Some(Self::Info),
            b'M' => Some(Self::Memory),
            b'U' => Some(Self::Update(n)),
            _ => None,
        }
    }
}
