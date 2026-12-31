use wg_proto::Tai64n;

/// Seconds reserved in flash at a time. A running node writes once per step, and
/// every start skips to the next step.
pub const STEP_SECONDS: u64 = 86_400;

/// Handshake timestamps for a device without a clock.
///
/// A WireGuard peer accepts an initiation only when its timestamp is greater than
/// every earlier one from the same key, also after a restart of the sender. The
/// protocol compares timestamps and does not relate them to the time of day. So
/// this clock starts at the first second that no earlier run can have used, and
/// that limit is stored before the first timestamp below it is used.
pub struct Clock {
    /// Added to the uptime. Every earlier run stayed below it.
    start_ms: u64,
    /// Timestamps from here on are not covered by the stored value.
    limit_ms: u64,
    next_ms: u64,
}

impl Clock {
    /// `stored` is the last limit given to flash, 0 for a new key.
    pub fn new(stored: u64) -> Self {
        let start_ms = stored.saturating_mul(1000);
        Self {
            start_ms,
            limit_ms: start_ms,
            next_ms: start_ms,
        }
    }

    fn value(&self, uptime_ms: u64) -> u64 {
        self.next_ms.max(self.start_ms.saturating_add(uptime_ms))
    }

    /// The limit to store before the next timestamp, if one is needed now.
    pub fn reservation(&self, uptime_ms: u64) -> Option<u64> {
        let value = self.value(uptime_ms);
        (value >= self.limit_ms).then_some((value / 1000).saturating_add(STEP_SECONDS))
    }

    /// Confirms that `limit` is stored.
    pub fn reserved(&mut self, limit: u64) {
        self.limit_ms = self.limit_ms.max(limit.saturating_mul(1000));
    }

    /// The next timestamp. `None` when it is not covered by the stored limit.
    pub fn next(&mut self, uptime_ms: u64) -> Option<Tai64n> {
        let value = self.value(uptime_ms);
        if value >= self.limit_ms {
            return None;
        }
        self.next_ms = value + 1;
        Some(Tai64n::from_unix(
            value / 1000,
            (value % 1000) as u32 * 1_000_000,
        ))
    }
}
