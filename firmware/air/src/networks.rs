//! The Wi-Fi networks of the board, for one that moves between places. The first one
//! comes from the provisioning, and the reserved peer can add others over the tunnel.
use super::change::Store;
use super::{parse_wifi, wipe};
use core::ffi::CStr;

pub const MAX: usize = 4;
/// Length of the SSID, SSID and passphrase
pub const MAX_LEN: usize = 1 + 32 + 63;
/// Attempts in a row before the next network has its turn. One can fail by chance.
const ATTEMPTS: u8 = 2;

const AREA: &CStr = c"air";
/// Versions that knew one network read the first entry only. They still work after
/// the return from an update.
const NAMES: [&CStr; MAX] = [c"wifi", c"wifi1", c"wifi2", c"wifi3"];

pub struct Networks {
    entries: [[u8; MAX_LEN]; MAX],
    lens: [usize; MAX],
    count: usize,
    current: usize,
    failures: u8,
}

impl Networks {
    pub const fn new() -> Self {
        Self {
            entries: [[0; MAX_LEN]; MAX],
            lens: [0; MAX],
            count: 0,
            current: 0,
            failures: 0,
        }
    }

    pub fn add(&mut self, credentials: &[u8]) -> bool {
        if self.count == MAX || parse_wifi(credentials).is_none() {
            return false;
        }
        self.entries[self.count][..credentials.len()].copy_from_slice(credentials);
        self.lens[self.count] = credentials.len();
        self.count += 1;
        true
    }

    /// Adds the networks that the reserved peer has stored.
    pub fn add_stored(&mut self, store: &impl Store) {
        let mut buf = [0; MAX_LEN];
        for name in &NAMES[1..] {
            if let Some(n) = store.get(AREA, name, &mut buf) {
                self.add(&buf[..n]);
            }
        }
        wipe(&mut buf);
    }

    /// SSID and passphrase of the network to join.
    pub fn current(&self) -> Option<(&[u8], &[u8])> {
        parse_wifi(&self.entries[self.current][..self.lens[self.current]])
    }

    /// Called when a connection has ended or was not possible. Returns whether the
    /// board should join another network now.
    pub fn failed(&mut self, worked: bool) -> bool {
        self.failures = if worked { 0 } else { self.failures + 1 };
        if self.failures < ATTEMPTS {
            return false;
        }
        self.failures = 0;
        self.current = (self.current + 1) % self.count.max(1);
        self.count > 1
    }
}

/// Stores a network for the next start, or a new passphrase for a known one.
pub fn store(credentials: &[u8], store: &mut impl Store) -> bool {
    let Some((ssid, _)) = parse_wifi(credentials) else {
        return false;
    };
    let mut buf = [0; MAX_LEN];
    let mut free = None;
    let mut known = None;
    for name in NAMES {
        // An entry that cannot be read is neither free nor known.
        match store.get(AREA, name, &mut buf) {
            Some(0) => free = free.or(Some(name)),
            Some(n) if parse_wifi(&buf[..n]).is_some_and(|(s, _)| s == ssid) => known = Some(name),
            _ => {}
        }
    }
    wipe(&mut buf);
    known
        .or(free)
        .is_some_and(|name| store.put(AREA, name, credentials))
}
