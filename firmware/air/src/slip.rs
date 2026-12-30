//! SLIP framing (RFC 1055). Frames share the USB port with plain log text, so
//! every frame starts and ends with END and carries a type byte first.
pub const END: u8 = 0xc0;
const ESC: u8 = 0xdb;
const ESC_END: u8 = 0xdc;
const ESC_ESC: u8 = 0xdd;

/// Encodes one frame. `None` if `out` is too small.
pub fn encode(kind: u8, body: &[u8], out: &mut [u8]) -> Option<usize> {
    let mut n = 0;
    let mut put = |b: u8| {
        *out.get_mut(n)? = b;
        n += 1;
        Some(())
    };
    put(END)?;
    for &b in core::iter::once(&kind).chain(body) {
        match b {
            END => {
                put(ESC)?;
                put(ESC_END)?;
            }
            ESC => {
                put(ESC)?;
                put(ESC_ESC)?;
            }
            _ => put(b)?,
        }
    }
    put(END)?;
    Some(n)
}

/// Collects one frame at a time. Oversized or malformed frames are dropped.
pub struct Decoder<const N: usize> {
    buf: [u8; N],
    len: usize,
    escaped: bool,
    bad: bool,
}

impl<const N: usize> Decoder<N> {
    pub const fn new() -> Self {
        Self {
            buf: [0; N],
            len: 0,
            escaped: false,
            bad: false,
        }
    }

    /// Returns the frame that `b` completes, type byte first.
    pub fn push(&mut self, b: u8) -> Option<&mut [u8]> {
        let b = match (self.escaped, b) {
            (_, END) => {
                let len = if self.bad || self.escaped {
                    0
                } else {
                    self.len
                };
                (self.len, self.escaped, self.bad) = (0, false, false);
                return (len > 0).then(|| &mut self.buf[..len]);
            }
            (false, ESC) => {
                self.escaped = true;
                return None;
            }
            (true, ESC_END) => END,
            (true, ESC_ESC) => ESC,
            (true, _) => {
                self.bad = true;
                b
            }
            (false, _) => b,
        };
        self.escaped = false;
        if let Some(slot) = self.buf.get_mut(self.len) {
            *slot = b;
            self.len += 1;
        } else {
            self.bad = true;
        }
        None
    }

    /// Clears the buffer, which may have held credentials.
    #[cfg_attr(test, allow(dead_code))]
    pub fn wipe(&mut self) {
        for b in &mut self.buf {
            unsafe { core::ptr::write_volatile(b, 0) }
        }
        (self.len, self.escaped, self.bad) = (0, false, false);
    }
}
