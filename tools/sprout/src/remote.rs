//! A board that is reached through its tunnel. The other side is
//! `firmware/air/src/serve.rs`.
use std::io::{self, ErrorKind, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs, UdpSocket};
use std::thread::sleep;
use std::time::{Duration, Instant};

use rustix::net::sockopt::set_socket_send_buffer_size;

use crate::flash::printable;
use crate::link::{Report, network_body};
use crate::secret::Secret;

pub const PORT: u16 = 7777;
/// How many computers can manage a board.
pub const MANAGERS: usize = 4;
const PIECE: usize = 4096;
/// Bytes that this computer holds for a slow board. The system would take the whole
/// image at once, and the progress would only show that.
const WAITING: usize = 16 * 1024;
/// The board returns to its previous version after ten minutes.
const PATIENCE: Duration = Duration::from_secs(11 * 60);
/// For a whole answer
const ANSWER: Duration = Duration::from_secs(15);

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// No board of this name.
    UnknownName,
    NoAnswer(ErrorKind),
    /// The board closed the connection instead of an answer.
    NotAllowed,
    /// The answer is not one of a Portsprout board.
    Strange,
    /// The board stopped after this many bytes of the image.
    Stopped(usize),
    Refused,
    /// The board restarted with its previous version.
    Returned,
    /// The new version did not answer in time.
    Silent,
}

/// How the two ends of a tunnel agree on its keys
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum KeyExchange {
    /// Tailscale with X25519 and ML-KEM-768
    Hybrid,
    /// Standard WireGuard
    PresharedKey,
}

impl KeyExchange {
    /// The number that a board sends, see `firmware/air/src/serve.rs`.
    fn of(number: u8) -> Option<Self> {
        match number {
            1 => Some(Self::Hybrid),
            2 => Some(Self::PresharedKey),
            _ => None,
        }
    }
}

/// What a board says about the tunnel to this computer, or to its only peer. An earlier
/// version says nothing, and nothing is concluded from that.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tunnel {
    /// The session that the question came through
    pub session: Option<KeyExchange>,
    /// The only one that the board accepts
    pub policy: Option<KeyExchange>,
}

impl Tunnel {
    pub fn session(&self) -> &'static str {
        match self.session {
            Some(KeyExchange::Hybrid) => "Hybrid (X25519 and ML-KEM-768)",
            Some(KeyExchange::PresharedKey) => "X25519 with a preshared key",
            None => "Key exchange not known",
        }
    }
    pub fn policy(&self) -> Option<&'static str> {
        self.policy.map(|p| match p {
            KeyExchange::Hybrid => "Only hybrid key exchange",
            KeyExchange::PresharedKey => "Only with the preshared key",
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Info {
    pub report: Report,
    pub free: u32,
    pub lowest: u32,
    pub signal: i8,
    pub uptime: Duration,
    pub build: String,
    /// Empty if an early version does not say it
    pub version: String,
    pub security: Option<u32>,
    pub options: Option<u32>,
    pub tunnel: Tunnel,
}

/// The tailnet address of this computer. No packet is sent: the system only looks up
/// which address it would use towards a service address of Tailscale.
pub fn own_tailnet_address() -> Option<Ipv4Addr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket
        .connect((Ipv4Addr::new(100, 100, 100, 100), 53))
        .ok()?;
    match socket.local_addr().ok()? {
        SocketAddr::V4(a) => Some(*a.ip()).filter(|a| in_tailnet(*a)),
        SocketAddr::V6(_) => None,
    }
}

/// 100.64.0.0/10
pub fn in_tailnet(a: Ipv4Addr) -> bool {
    a.octets()[0] == 100 && a.octets()[1] & 0xc0 == 64
}

/// Addresses that commas or spaces separate.
pub fn addresses(text: &str) -> Option<Vec<Ipv4Addr>> {
    let mut list = Vec::new();
    for part in text.split([',', ' ']).filter(|p| !p.is_empty()) {
        let a: Ipv4Addr = part.parse().ok()?;
        if a.is_unspecified() {
            return None;
        }
        if !list.contains(&a) {
            list.push(a);
        }
    }
    (list.len() <= MANAGERS).then_some(list)
}

pub struct Remote {
    address: SocketAddr,
    /// Between two questions whether the new version runs.
    pub pause: Duration,
}

impl Remote {
    /// `name`: an address or a host name, with another port if one follows.
    pub fn new(name: &str) -> Result<Self, Trouble> {
        let found = if name.contains(':') {
            name.to_socket_addrs()
        } else {
            (name, PORT).to_socket_addrs()
        };
        found
            .ok()
            .and_then(|mut list| list.find(SocketAddr::is_ipv4))
            .map(|address| Self {
                address,
                pause: Duration::from_secs(2),
            })
            .ok_or(Trouble::UnknownName)
    }

    fn connect(&self) -> Result<TcpStream, Trouble> {
        let failed = |e: io::Error| Trouble::NoAnswer(e.kind());
        let c =
            TcpStream::connect_timeout(&self.address, Duration::from_secs(8)).map_err(failed)?;
        for set in [TcpStream::set_read_timeout, TcpStream::set_write_timeout] {
            set(&c, Some(Duration::from_secs(60))).map_err(failed)?;
        }
        Ok(c)
    }

    fn request<const N: usize>(&self, operation: u8, body: &[u8]) -> Result<[u8; N], Trouble> {
        let mut c = self.connect()?;
        let mut message = Secret::with_capacity(5 + body.len());
        message.extend(&head(operation, body.len()));
        message.extend(body);
        let mut answer = [0; N];
        c.write_all(message.bytes())
            .and_then(|()| receive(&mut c, &mut answer, Instant::now() + ANSWER))
            .map_err(unanswered)?;
        Ok(answer)
    }

    /// Reads or replaces the route of the board. The answer starts with its own length.
    pub fn route(&self, body: &[u8]) -> Result<Vec<u8>, Trouble> {
        let mut c = self.connect()?;
        let message = [&head(b'R', body.len()), body].concat();
        let mut len = [0; 2];
        c.write_all(&message).map_err(unanswered)?;
        let until = Instant::now() + ANSWER;
        receive(&mut c, &mut len, until).map_err(unanswered)?;
        let mut answer = vec![0; u16::from_be_bytes(len).into()];
        receive(&mut c, &mut answer, until).map_err(unanswered)?;
        Ok(answer)
    }

    /// Connects to a host behind the board. Whether this took the same way as a connection to
    /// the board: a computer on the LAN of the host uses another address of its own.
    pub fn reach(&self, to: SocketAddrV4) -> io::Result<bool> {
        let c = TcpStream::connect_timeout(&to.into(), Duration::from_secs(5))?;
        // This sends nothing. The system only chooses the address.
        let board = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
        board.connect(self.address)?;
        Ok(c.local_addr()?.ip() == board.local_addr()?.ip())
    }

    /// If this computer manages the board, this also keeps a new version.
    pub fn info(&self) -> Result<Info, Trouble> {
        let b: [u8; 26] = self.request(b'I', &[])?;
        let number = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
        let report = [&b"S"[..], &b[..18]].concat();
        Ok(Info {
            report: Report::parse(&report).ok_or(Trouble::Strange)?,
            free: number(5),
            lowest: number(9),
            signal: b[17] as i8,
            uptime: Duration::from_secs(number(18).into()),
            build: b[22..].iter().map(|b| format!("{b:02x}")).collect(),
            version: String::new(),
            security: None,
            options: None,
            tunnel: Tunnel::default(),
        })
    }

    /// The project name of the image, which identifies its service.
    pub fn project(&self) -> Result<String, Trouble> {
        let b: [u8; 32] = self.request(b'N', &[])?;
        Ok(text(&b))
    }

    /// What this sprout knows of the answer, which starts with its own length.
    fn version(&self) -> Result<[u8; 40], Trouble> {
        let b: [u8; 41] = self.request(b'V', &[])?;
        match b.split_first() {
            Some((&n, known)) if usize::from(n) >= known.len() => Ok(known.try_into().unwrap()),
            _ => Err(Trouble::Strange),
        }
    }

    fn tunnel(&self) -> Result<Tunnel, Trouble> {
        match self.request(b'T', &[]) {
            Ok([n, session, policy]) if n >= 2 => Ok(Tunnel {
                session: KeyExchange::of(session),
                policy: KeyExchange::of(policy),
            }),
            Ok(_) => Err(Trouble::Strange),
            Err(Trouble::NotAllowed) => Ok(Tunnel::default()),
            Err(e) => Err(e),
        }
    }

    /// The project name of the image and everything that the board says about itself.
    pub fn look(&self) -> Result<(String, Info), Trouble> {
        let mut info = self.info()?;
        // An early version closes the connection at a question that it does not know. Any
        // other failure says nothing about the board.
        let project = match self.project() {
            Err(Trouble::NotAllowed) => "portsprout_air".into(),
            other => other?,
        };
        match self.version() {
            Err(Trouble::NotAllowed) => {}
            answer => {
                let b = answer?;
                let number = |at: usize| u32::from_be_bytes(b[at..at + 4].try_into().unwrap());
                info.version = text(&b[..32]);
                info.security = Some(number(32));
                info.options = Some(number(36));
                info.tunnel = self.tunnel()?;
            }
        }
        Ok((project, info))
    }

    /// Without the port if it is the usual one.
    pub fn address(&self) -> String {
        match self.address.port() {
            PORT => self.address.ip().to_string(),
            _ => self.address.to_string(),
        }
    }

    /// Stores one more Wi-Fi network. The board uses it from its next start on.
    pub fn add_network(&self, name: &str, passphrase: &Secret) -> Result<(), Trouble> {
        match self.request(b'W', network_body(name, passphrase).bytes())? {
            [1] => Ok(()),
            _ => Err(Trouble::Refused),
        }
    }

    /// Replaces the list of managers unless `list` is empty, and returns it.
    pub fn managers(&self, list: &[Ipv4Addr]) -> Result<Vec<Ipv4Addr>, Trouble> {
        let body: Vec<u8> = list.iter().flat_map(Ipv4Addr::octets).collect();
        let answer: [u8; 1 + 4 * MANAGERS] = self.request(b'P', &body)?;
        if answer[0] != 1 {
            return Err(Trouble::Refused);
        }
        let (all, _) = answer[1..].as_chunks::<4>();
        let all = all.iter().map(|a| Ipv4Addr::from(*a));
        Ok(all.filter(|a| !a.is_unspecified()).collect())
    }

    /// Sends an image and waits until the board has started it and keeps it.
    /// `build`: what the board reports for the image.
    pub fn update(
        &self,
        image: &[u8],
        build: &str,
        mut progress: impl FnMut(usize),
    ) -> Result<(), Trouble> {
        let mut c = self.connect()?;
        set_socket_send_buffer_size(&c, WAITING).map_err(|e| Trouble::NoAnswer(e.kind()))?;
        c.write_all(&head(b'U', image.len())).map_err(unanswered)?;
        let mut sent = 0;
        while sent < image.len() {
            let piece = &image[sent..image.len().min(sent + PIECE)];
            c.write_all(piece).map_err(|_| Trouble::Stopped(sent))?;
            sent += piece.len();
            progress(sent);
        }
        let mut ok = [0];
        c.read_exact(&mut ok).map_err(|_| Trouble::Stopped(sent))?;
        if ok != [1] {
            return Err(Trouble::Refused);
        }
        drop(c);
        let accepted = Instant::now();
        while accepted.elapsed() < PATIENCE {
            sleep(self.pause);
            match self.info() {
                Ok(i) if i.build == build => return Ok(()),
                // Otherwise it has not restarted yet.
                Ok(i) if i.uptime < accepted.elapsed() => return Err(Trouble::Returned),
                _ => {}
            }
        }
        Err(Trouble::Silent)
    }
}

pub fn explain(t: Trouble) -> String {
    match t {
        Trouble::UnknownName => {
            "No board of this name was found. Give its tunnel address instead.".into()
        }
        Trouble::NoAnswer(ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
            "The board does not answer in time. Is it powered, and is the VPN of this computer \
             on? It serves one computer at a time and may be busy."
                .into()
        }
        Trouble::NoAnswer(kind) => format!(
            "The board does not answer ({kind}). Is it powered, and is the VPN of this computer on?"
        ),
        Trouble::NotAllowed => "The board closed the connection. This computer may not be one of \
             its managers, or the version on the board does not know the request."
            .into(),
        Trouble::Strange => "The answer is not one of a Portsprout board.".into(),
        Trouble::Stopped(sent) => format!(
            "The transfer stopped after {} KB. The board keeps its version.",
            sent / 1024
        ),
        Trouble::Refused => "The board refused the image and keeps its version. It may be older, \
             or the board may require a signature."
            .into(),
        Trouble::Returned => "The board has restarted with its previous version.".into(),
        Trouble::Silent => {
            "The new version does not answer. The board returns to the previous one by itself."
                .into()
        }
    }
}

/// Up to the first zero
fn text(b: &[u8]) -> String {
    printable(b.split(|&b| b == 0).next().unwrap_or_default())
}

fn head(operation: u8, len: usize) -> [u8; 5] {
    let mut out = [operation; 5];
    out[1..].copy_from_slice(&(len as u32).to_be_bytes());
    out
}

/// Like `read_exact`, but not longer than `until`, also if one byte comes at a time.
fn receive(c: &mut TcpStream, out: &mut [u8], until: Instant) -> io::Result<()> {
    let mut n = 0;
    while n < out.len() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        c.set_read_timeout(Some(left))?;
        match c.read(&mut out[n..]) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(got) => n += got,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

fn unanswered(e: io::Error) -> Trouble {
    match e.kind() {
        ErrorKind::UnexpectedEof | ErrorKind::ConnectionReset | ErrorKind::BrokenPipe => {
            Trouble::NotAllowed
        }
        kind => Trouble::NoAnswer(kind),
    }
}
