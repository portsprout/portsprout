/// Limits the public key operations that a flood of handshake messages can cause.
///
/// One response takes the ESP32-C3 several X25519 operations. A node with one peer
/// needs very few, so cookies are demanded much earlier than on a server. A sender
/// that has proven its address with a cookie is still limited.
#[derive(Default)]
pub struct Guard {
    window: Option<u64>,
    count: u32,
    loaded_until: u64,
}

#[derive(Debug, PartialEq)]
pub enum Verdict {
    /// Process the message.
    Normal,
    /// Process it only with a valid cookie, and answer with one otherwise.
    DemandCookie,
    /// Ignore it.
    Drop,
}

impl Guard {
    /// Messages per second before a cookie is demanded.
    pub const FREE: u32 = 2;
    /// Messages per second from other addresses than the peer's.
    pub const OTHERS: u32 = 8;
    /// How long cookies are demanded after the last excess.
    pub const HOLD_MS: u64 = 10_000;

    pub fn admit(&mut self, now: u64, from_peer_address: bool) -> Verdict {
        if self.window.is_none_or(|w| now.saturating_sub(w) >= 1000) {
            (self.window, self.count) = (Some(now), 0);
        }
        self.count = self.count.saturating_add(1);
        if self.count > Self::FREE {
            self.loaded_until = now + Self::HOLD_MS;
        }
        if now >= self.loaded_until {
            Verdict::Normal
        } else if from_peer_address || self.count <= Self::OTHERS {
            Verdict::DemandCookie
        } else {
            Verdict::Drop
        }
    }
}
