//! Portsprout Air: provisioning, uplink selection and the test service.
//! One VPN service is compiled in. Each one has a module with the same functions.
#![cfg_attr(not(test), no_std)]

#[cfg(not(test))]
mod device;

#[cfg(all(not(test), feature = "tailscale"))]
#[path = "tailscale.rs"]
mod service;
#[cfg(all(not(test), feature = "wireguard"))]
#[path = "wireguard.rs"]
mod service;
#[cfg(all(feature = "tailscale", feature = "wireguard"))]
compile_error!("an image contains one service");

mod change;
mod managers;
mod networks;
// The WireGuard image only answers that it has no routes.
#[cfg_attr(feature = "wireguard", allow(dead_code))]
mod route;
mod serve;
mod slip;
#[cfg(test)]
mod tests;

fn wipe(secret: &mut [u8]) {
    for b in secret {
        unsafe { core::ptr::write_volatile(b, 0) };
    }
}

/// Frame types on the USB port. Lower case is host to device.
#[cfg_attr(test, allow(dead_code))]
mod kind {
    pub const PEER: u8 = b'n';
    /// The configuration of the service, if it has one.
    pub const CONFIG: u8 = b'c';
    pub const WIFI: u8 = b'w';
    pub const WIFI_SAVE: u8 = b's';
    pub const FORGET: u8 = b'f';
    pub const USB_UPLINK: u8 = b'u';
    /// The body of request `R` of the test service, and its answer.
    pub const ROUTE: u8 = b'l';
    pub const ROUTE_ANSWER: u8 = b'L';
    pub const PACKET_IN: u8 = b'p';
    pub const PACKET_OUT: u8 = b'P';
    pub const LOGIN_URL: u8 = b'A';
    pub const STATUS: u8 = b'S';
    pub const READY: u8 = b'R';
    /// The public key that the peer of the board needs.
    pub const PUBLIC_KEY: u8 = b'K';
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

/// One request on the test service: an operation and a byte count.
#[derive(Debug, PartialEq)]
enum Request {
    /// Send this many bytes.
    Source(u32),
    /// Receive this many bytes, then answer with the count.
    Sink(u32),
    /// Report the state of the board.
    Info,
    /// Report heap and stack margins, managers only.
    Memory,
    /// Report the name of the image, which identifies its service.
    Name,
    /// Report the version, the security version and the options of the image.
    Version,
    /// Report how the tunnel to this client is protected. See `tunnel`.
    Tunnel,
    /// Receive a new application of this many bytes, managers only.
    Update(u32),
    /// Receive the settings of another service, managers only. The board
    /// then accepts an image of that service. See `change`.
    Change(u32),
    /// Receive a Wi-Fi network to use from the next start on, managers only.
    Network(u32),
    /// Receive a new list of managers, or nothing, and report the list. For
    /// managers only.
    Managers(u32),
    /// Receive a new record of the route, or nothing, and report it. For managers
    /// only. See `route`.
    Route(u32),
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
            b'N' => Some(Self::Name),
            b'V' => Some(Self::Version),
            b'T' => Some(Self::Tunnel),
            b'U' => Some(Self::Update(n)),
            b'C' => Some(Self::Change(n)),
            b'W' => Some(Self::Network(n)),
            b'P' => Some(Self::Managers(n)),
            b'R' => Some(Self::Route(n)),
            _ => None,
        }
    }
}
