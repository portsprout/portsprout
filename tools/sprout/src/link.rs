//! The conversation with a running Portsprout program. Frames follow RFC 1055
//! (SLIP) with a type byte first, and share the port with plain log text. The
//! other side is `firmware/air/src/slip.rs` and `device.rs`.
use std::fmt;
use std::net::Ipv4Addr;

use crate::flash::printable;
use crate::secret::Secret;

const END: u8 = 0xc0;
const ESC: u8 = 0xdb;
const ESC_END: u8 = 0xdc;
const ESC_ESC: u8 = 0xdd;
/// Longer frames and log passages are dropped.
const LONGEST: usize = 8192;

const PEER: u8 = b'n';
const CONFIG: u8 = b'c';
const WIFI_SAVE: u8 = b's';
const FORGET: u8 = b'f';
const READY: u8 = b'R';
const STATUS: u8 = b'S';
const LOGIN: u8 = b'A';
const PUBLIC_KEY: u8 = b'K';

pub fn encode(kind: u8, body: &[u8]) -> Secret {
    let mut out = Secret::with_capacity(2 * body.len() + 4);
    out.extend(&[END]);
    for &b in std::iter::once(&kind).chain(body) {
        match b {
            END => out.extend(&[ESC, ESC_END]),
            ESC => out.extend(&[ESC, ESC_ESC]),
            _ => out.extend(&[b]),
        };
    }
    out.extend(&[END]);
    out
}

/// Collects what stands between two ends of frames: a frame or log text.
#[derive(Default)]
pub struct Decoder {
    buf: Vec<u8>,
    escaped: bool,
    bad: bool,
}

impl Decoder {
    pub fn push(&mut self, b: u8) -> Option<Vec<u8>> {
        let b = match (std::mem::take(&mut self.escaped), b) {
            (escaped, END) => {
                let frame = std::mem::take(&mut self.buf);
                let bad = std::mem::take(&mut self.bad) || escaped;
                return (!bad && !frame.is_empty()).then_some(frame);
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
        if self.buf.len() < LONGEST {
            self.buf.push(b);
        } else {
            self.bad = true;
        }
        None
    }
}

/// A login link. Whoever has it can decide which network the board joins, so
/// debug output does not show it.
#[derive(Clone, PartialEq)]
pub struct Link(pub String);

impl fmt::Debug for Link {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Link")
    }
}

/// What the board reports.
#[derive(Clone, Debug, PartialEq)]
pub enum Report {
    /// The program runs and has no network.
    Ready {
        greeting: String,
    },
    /// Waiting for Wi-Fi.
    Waiting,
    /// On the network, on its way to the service.
    Connecting,
    /// The login link follows.
    NeedsLogin,
    Login(Link),
    /// The key that the peer of the board needs. It follows every status.
    PublicKey([u8; 32]),
    /// The board has a network, but no configuration of its service.
    NeedsConfiguration,
    Online {
        address: [u8; 4],
        signal: Option<i8>,
    },
    /// Was online and tries again.
    Reconnecting,
    /// The service refused the board.
    Refused,
    /// The service has stopped with an error.
    Error,
    /// The board cannot start its network or store the settings.
    Failed,
    /// The access point is out of reach or refused the board, with the reason
    /// code of the Wi-Fi driver.
    WifiDown(u16),
}

impl Report {
    /// A frame or log text, as [`Decoder::push`] returns it.
    pub fn parse(chunk: &[u8]) -> Option<Self> {
        let (&kind, body) = chunk.split_first()?;
        match (kind, body) {
            (READY, greeting) if greeting.starts_with(b"portsprout-") => Some(Self::Ready {
                greeting: printable(greeting),
            }),
            (STATUS, body) if body.len() == 18 => {
                let signal = body[17] as i8;
                Some(match body[0] {
                    254 => Self::Waiting,
                    255 => Self::Failed,
                    4 => Self::Online {
                        address: body[1..5].try_into().unwrap(),
                        signal: (signal != 0).then_some(signal),
                    },
                    5 => Self::Reconnecting,
                    6 => Self::Error,
                    7 => Self::Refused,
                    8 => Self::NeedsLogin,
                    9 => Self::NeedsConfiguration,
                    _ => Self::Connecting,
                })
            }
            // The link goes to a browser and to the terminal.
            (LOGIN, url)
                if url.starts_with(b"https://") && url.iter().all(|b| b.is_ascii_graphic()) =>
            {
                Some(Self::Login(Link(String::from_utf8_lossy(url).into_owned())))
            }
            (PUBLIC_KEY, key) if key.len() == 32 => Some(Self::PublicKey(key.try_into().unwrap())),
            _ => {
                let text = String::from_utf8_lossy(chunk);
                let after = text.rsplit_once("Wi-Fi down: reason ")?.1;
                let digits = after.split(|c: char| !c.is_ascii_digit()).next()?;
                digits.parse().ok().map(Self::WifiDown)
            }
        }
    }
}

/// The network, the peers that may manage the board and the configuration of the
/// service, if it has one.
#[derive(Debug)]
pub struct Network {
    pub ssid: String,
    pub passphrase: Secret,
    pub managers: Vec<Ipv4Addr>,
    pub config: Option<Secret>,
}

/// A network as the board stores it.
pub fn network_body(name: &str, passphrase: &Secret) -> Secret {
    let mut body = Secret::with_capacity(1 + 32 + 63);
    body.extend(&[name.len() as u8]);
    body.extend(name.as_bytes());
    body.extend(passphrase.bytes());
    body
}

/// Gives a board its network. The secrets are wiped once the board uses them.
#[derive(Debug)]
pub struct Provisioning {
    /// The program that may receive the network.
    greeting: &'static str,
    network: Option<Network>,
    sent: bool,
    forgot: bool,
}

impl Provisioning {
    pub fn new(greeting: &'static str, network: Option<Network>) -> Self {
        Self {
            greeting,
            network,
            sent: false,
            forgot: false,
        }
    }

    /// The report is about the settings that the board will forget.
    pub fn is_outdated(&self, report: &Report) -> bool {
        self.network.is_some() && !self.sent && !matches!(report, Report::Ready { .. })
    }

    /// The frames that answer a report.
    pub fn answer(&mut self, report: &Report) -> Vec<Secret> {
        let Some(network) = &self.network else {
            return Vec::new();
        };
        match report {
            Report::Ready { greeting } if greeting != self.greeting => Vec::new(),
            Report::Ready { .. } => {
                self.sent = true;
                let body = network_body(&network.ssid, &network.passphrase);
                let managers: Vec<u8> = network.managers.iter().flat_map(|a| a.octets()).collect();
                let mut frames = vec![encode(PEER, &managers)];
                // Before the network, with which the board starts.
                frames.extend(network.config.iter().map(|c| encode(CONFIG, c.bytes())));
                frames.push(encode(WIFI_SAVE, body.bytes()));
                frames
            }
            Report::WifiDown(_) | Report::Login(_) | Report::PublicKey(_) => Vec::new(),
            _ if self.sent => {
                self.network = None;
                Vec::new()
            }
            // The board uses a stored network. It restarts without it.
            _ if !self.forgot => {
                self.forgot = true;
                vec![encode(FORGET, &[])]
            }
            _ => Vec::new(),
        }
    }
}
