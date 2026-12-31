//! The route to one host on the LAN: its record in flash, the request that reads and
//! replaces it, and what the router may let through because of it.
//!
//! The router announces the address at the start and keeps it. A record with another
//! address, or one that turns the route on, therefore needs a restart. The ports change at
//! once. What a new record takes away ends before the record is written.
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | Generation, which changes with each write. 0: never written |
//! | 1 | Format, 1 |
//! | 1 | Flags: 1 on, 2 the host may be the gateway of the LAN |
//! | 4 | Address of the host |
//! | 33 | Length and name of its Wi-Fi network, padded with zeros |
//! | 6 | Hardware address of the gateway of that network. Zeros: not confirmed |
//! | 1 | Number of services, 1 to 8 |
//! | 20 each | Protocol (6 or 17), flags (1 on), port, name in printable ASCII, padded with zeros |
//!
//! All numbers are big-endian. A record that ends after the generation is empty. One that
//! has no service that is on is off.
//!
//! Two places can use the same name, passphrase and addresses. The gateway tells them
//! apart, and it is the same at all access points of one network. This is against
//! accidents: a hardware address can be copied. It is not logged.
use super::change::{Store, TAILSCALE};
use core::ffi::CStr;
use core::net::Ipv4Addr;

const HEAD: usize = 50;
const SERVICE: usize = 20;
/// Longest record, and longest request
pub const MAX_LEN: usize = HEAD + 8 * SERVICE;
/// Packets to the host, packets from it, those that the filter of the network refused, and
/// those that the router refused for each of its 11 reasons. See README.md.
pub const COUNTERS: usize = 14;
/// What the answer has before the record
const fn answer_head(counters: usize) -> usize {
    56 + 4 * counters + 2
}
const ANSWER_HEAD: usize = answer_head(COUNTERS);
pub const MAX_ANSWER: usize = ANSWER_HEAD + MAX_LEN;

const FORMAT: u8 = 1;
const ON: u8 = 1;
const GATEWAY: u8 = 2;
const NAME: &CStr = c"route";
/// Not observed, or not confirmed
const NO_ROUTER: [u8; 6] = [0; 6];

/// Why a record is refused, or the route closed. These numbers and those below are part
/// of the answer and never change their meaning.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    Format = 1,
    Length,
    Flags,
    /// Not in 10/8, 172.16/12 or 192.168/16
    Address,
    Network,
    Count,
    Protocol,
    Port,
    Name,
    /// The same protocol and port twice
    Duplicate,
    /// The address of the board on the LAN
    Own,
    /// Not on the LAN
    Outside,
    /// The first or the last address of the LAN
    Edge,
    /// The gateway of the LAN, without the flag for it
    Gateway,
    /// The board is not on the Wi-Fi network of the record.
    Elsewhere,
    /// The gateway is another one, or none is confirmed, or the board does not know it yet.
    Router,
}

#[derive(Clone, Copy)]
enum Outcome {
    Done = 0,
    /// Done, and the board restarts.
    Restarts = 1,
    Refused = 2,
    /// The record is not the one that the client has read.
    Changed = 3,
    /// This image may still be replaced by the previous one.
    Unconfirmed = 4,
    /// The answer has what is stored now.
    NotStored = 5,
    /// This image has no routes.
    Unsupported = 6,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Empty = 0,
    Off = 1,
    Unreadable = 2,
    OtherNetwork = 3,
    /// The network has the name, but it is not known to be the same one.
    NeedsConfirmation = 4,
    /// The address breaks a rule here.
    Unsuitable = 5,
    /// This image cannot open a route.
    Unsupported = 6,
    /// The record applies after a restart. Until then nothing is open.
    NeedsRestart = 7,
    /// The control server of the VPN was not heard from for too long, or not yet.
    ControlSilent = 8,
    /// The control server has not approved the route.
    NeedsApproval = 9,
    /// Nothing on the board stops the listed ports. This says nothing about the host, or
    /// about the peers that the rules of the network admit.
    Open = 10,
}

/// The Wi-Fi network that the board is on.
pub struct Network {
    pub address: u32,
    pub mask: u32,
    pub gateway: u32,
    /// Hardware address of the gateway, zeros until it is known
    pub router: [u8; 6],
    pub name: [u8; 32],
    pub name_len: usize,
}

/// One service, as MicroLink expects it.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Port {
    pub number: u16,
    pub protocol: u8,
}

pub struct Report {
    pub approved: bool,
    pub control_alive: bool,
    /// Seconds since the control server was heard from, and since a packet of the host was
    /// passed on. `u32::MAX`: never
    pub control_age: u32,
    pub host_age: u32,
    pub connections: u16,
    pub counters: [u32; COUNTERS],
}

/// The router of the VPN service.
pub trait Router {
    /// The address that it was started with. 0: none, or closed since then
    fn host(&self) -> u32;
    /// Lets these services through while the gateway has this hardware address, which it
    /// checks for each packet. Ends the connections to all others.
    fn allow(&mut self, ports: &[Port], gateway: &[u8; 6]);
    /// Lets nothing through until the next `allow`. Connections wait.
    fn pause(&mut self);
    /// Ends all connections. It stays closed until the board restarts.
    fn close(&mut self);
    fn report(&self) -> Report;
}

/// What the board knows, apart from the record.
pub struct Board {
    pub confirmed: bool,
    pub network: Option<Network>,
}

/// A text at the start, and zeros after it.
fn padded(field: &[u8], len: usize) -> bool {
    field[len..].iter().all(|&b| b == 0)
}

struct Record<'a> {
    flags: u8,
    host: Ipv4Addr,
    network: &'a [u8],
    router: [u8; 6],
    services: &'a [[u8; SERVICE]],
}

impl<'a> Record<'a> {
    fn parse(record: &'a [u8]) -> Result<Self, Rule> {
        // Another format can have another length.
        if record.get(4).is_some_and(|&f| f != FORMAT) {
            return Err(Rule::Format);
        }
        let (head, services) = record.split_at_checked(HEAD).ok_or(Rule::Length)?;
        let (flags, count) = (head[5], head[49]);
        if flags & !(ON | GATEWAY) != 0 {
            return Err(Rule::Flags);
        }
        let host = Ipv4Addr::new(head[6], head[7], head[8], head[9]);
        if !host.is_private() {
            return Err(Rule::Address);
        }
        let (len, network) = (head[10] as usize, &head[11..43]);
        if !(1..=32).contains(&len) || !padded(network, len) {
            return Err(Rule::Network);
        }
        if !(1..=8).contains(&count) {
            return Err(Rule::Count);
        }
        let (services, rest) = services.as_chunks::<SERVICE>();
        if services.len() != count as usize || !rest.is_empty() {
            return Err(Rule::Length);
        }
        for (i, s) in services.iter().enumerate() {
            let (port, name) = (&s[2..4], &s[4..]);
            let text = name.iter().take_while(|b| (b' '..=b'~').contains(b));
            let same = |o: &[u8; SERVICE]| o[0] == s[0] && &o[2..4] == port;
            if !matches!(s[0], 6 | 17) {
                return Err(Rule::Protocol);
            } else if s[1] & !ON != 0 {
                return Err(Rule::Flags);
            } else if port == [0, 0] {
                return Err(Rule::Port);
            } else if !padded(name, text.count()) {
                return Err(Rule::Name);
            } else if services[..i].iter().any(same) {
                return Err(Rule::Duplicate);
            }
        }
        Ok(Self {
            flags,
            host,
            network: &network[..len],
            router: *head[43..].first_chunk().unwrap(),
            services,
        })
    }

    /// `None` if it allows nothing: empty, off, or not understood.
    fn on(record: &'a [u8]) -> Option<Self> {
        Self::parse(record).ok().filter(Self::is_on)
    }

    fn is_on(&self) -> bool {
        self.flags & ON != 0 && self.services.iter().any(|s| s[1] & ON != 0)
    }

    fn ports(&self) -> ([Port; 8], usize) {
        let mut out = [Port {
            number: 0,
            protocol: 0,
        }; 8];
        let mut n = 0;
        for s in self.services.iter().filter(|s| s[1] & ON != 0) {
            out[n] = Port {
                number: u16::from_be_bytes([s[2], s[3]]),
                protocol: s[0],
            };
            n += 1;
        }
        (out, n)
    }

    /// Whether this record allows all that the other one does.
    fn includes(&self, other: &Record) -> bool {
        let ((all, n), (some, m)) = (self.ports(), other.ports());
        self.host == other.host
            && self.network == other.network
            && self.router == other.router
            && self.flags & GATEWAY >= other.flags & GATEWAY
            && some[..m].iter().all(|port| all[..n].contains(port))
    }

    /// Whether the board is on the network of the record, and the host can be there.
    fn suits(&self, network: Option<&Network>) -> Result<(), Rule> {
        let here = network
            .filter(|n| &n.name[..n.name_len] == self.network)
            .ok_or(Rule::Elsewhere)?;
        if self.router == NO_ROUTER || self.router != here.router {
            return Err(Rule::Router);
        }
        self.address_suits(here)
    }

    fn address_suits(&self, here: &Network) -> Result<(), Rule> {
        let host = self.host.to_bits();
        if host == here.address {
            Err(Rule::Own)
        } else if (host ^ here.address) & here.mask != 0 {
            Err(Rule::Outside)
        } else if host & !here.mask == 0 || host | here.mask == u32::MAX {
            Err(Rule::Edge)
        } else if host == here.gateway && self.flags & GATEWAY == 0 {
            Err(Rule::Gateway)
        } else {
            Ok(())
        }
    }
}

fn generation(record: &[u8]) -> u32 {
    record.first_chunk().map_or(0, |g| u32::from_be_bytes(*g))
}

/// Reads the record and returns its length. A missing one is empty. `None`: it cannot be
/// read now, for example without memory, but it may be right.
fn load(store: &impl Store, out: &mut [u8]) -> Option<usize> {
    let n = store.get(TAILSCALE, NAME, out);
    if n.is_none_or(|n| n < 4) {
        out[..4].fill(0);
    }
    n.map(|n| if n == 0 { 4 } else { n })
}

/// The address that the router announces from the start on. 0: none
pub fn host(store: &impl Store) -> u32 {
    let mut buf = [0; MAX_LEN];
    let n = load(store, &mut buf).unwrap_or(0);
    Record::on(&buf[..n]).map_or(0, |r| r.host.to_bits())
}

/// Replaces the record if it still is the one that the client has read.
fn replace(
    request: &[u8],
    board: &Board,
    store: &mut impl Store,
    router: &mut impl Router,
) -> (Outcome, Option<Rule>) {
    if !board.confirmed {
        return (Outcome::Unconfirmed, None);
    }
    let rule = match Record::parse(request) {
        _ if request.len() == 4 => None,
        // One that is off can be stored anywhere.
        Ok(record) if record.is_on() => record.suits(board.network.as_ref()).err(),
        Ok(_) => None,
        Err(rule) => Some(rule),
    };
    if rule.is_some() {
        return (Outcome::Refused, rule);
    }
    let mut buf = [0; MAX_LEN];
    let n = load(store, &mut buf).unwrap_or(0);
    let expected = generation(request);
    if generation(&buf[..n]) != expected {
        return (Outcome::Changed, None);
    }

    let (old, new) = (Record::on(&buf[..n]), Record::on(request));
    let only_adds = matches!((&old, &new), (Some(old), Some(new)) if new.includes(old));
    let host = new.map_or(0, |r| r.host.to_bits());
    if host == 0 || host != router.host() {
        router.close();
    } else if !only_adds {
        router.pause();
    }

    let next = expected.wrapping_add(1).max(1).to_be_bytes();
    let record = &mut buf[..request.len()];
    record.copy_from_slice(request);
    record[..4].copy_from_slice(&next);
    let stored = store.put(TAILSCALE, NAME, record)
        && store.get(TAILSCALE, NAME, &mut buf) == Some(request.len())
        && buf[..4] == next
        && buf[4..request.len()] == request[4..];
    let outcome = if !stored {
        // The record in flash may still allow what the client has just taken away.
        if !only_adds {
            router.close();
        }
        Outcome::NotStored
    } else if host != 0 && host != router.host() {
        Outcome::Restarts
    } else {
        Outcome::Done
    };
    (outcome, None)
}

/// Lets the router pass what the record allows here, or nothing.
fn apply(
    record: Option<&[u8]>,
    network: Option<&Network>,
    router: &mut impl Router,
) -> (State, Option<Rule>) {
    let Some(record) = record else {
        // Closed, the route would need a restart although the record can be right.
        router.pause();
        return (State::Unreadable, Some(Rule::Length));
    };
    let Some(on) = Record::on(record) else {
        router.close();
        return match Record::parse(record) {
            _ if record.len() == 4 => (State::Empty, None),
            Err(rule) => (State::Unreadable, Some(rule)),
            Ok(_) => (State::Off, None),
        };
    };
    if on.host.to_bits() != router.host() {
        router.close();
        return (State::NeedsRestart, None);
    }
    let fit = on.suits(network);
    // The gateway can become known at any time. The router compares it for each packet.
    let waits = fit == Err(Rule::Router)
        && on.router != NO_ROUTER
        && network.is_some_and(|n| on.address_suits(n).is_ok());
    if fit.is_ok() || waits {
        let (ports, n) = on.ports();
        router.allow(&ports[..n], &on.router);
    } else {
        router.pause();
    }
    match fit {
        Err(Rule::Elsewhere) => (State::OtherNetwork, None),
        Err(Rule::Router) => (State::NeedsConfirmation, None),
        Err(rule) => (State::Unsuitable, Some(rule)),
        Ok(()) => (State::Open, None),
    }
}

/// Called when the board has joined or left a network, or has another address there. Returns
/// `false` if the record could not be read. Nothing passes then until a later call.
pub fn network_changed(
    network: Option<&Network>,
    store: &impl Store,
    router: &mut impl Router,
) -> bool {
    let mut buf = [0; MAX_LEN];
    let n = load(store, &mut buf);
    apply(n.map(|n| &buf[..n]), network, router);
    n.is_some()
}

/// Writes all that comes before a record of this length. Returns the length of both.
fn head(
    out: &mut [u8],
    (outcome, refused): (Outcome, Option<Rule>),
    (state, closed): (State, Option<Rule>),
    network: Option<&Network>,
    report: Option<&Report>,
    record: usize,
) -> usize {
    let number = |rule: Option<Rule>| rule.map_or(0, |r| r as u8);
    let short = |n: usize| (n as u16).to_be_bytes();
    let counters = report.map_or(&[][..], |r| &r.counters);
    let len = answer_head(counters.len());
    let head = &mut out[..len];
    head.fill(0);
    head[..2].copy_from_slice(&short(len - 2 + record));
    head[2..6].copy_from_slice(&[outcome as u8, number(refused), state as u8, number(closed)]);
    if let Some(n) = network {
        head[6] = n.name_len as u8;
        head[7..][..n.name_len].copy_from_slice(&n.name[..n.name_len]);
        head[39..45].copy_from_slice(&n.router);
    }
    let (control, host, connections) = report.map_or((u32::MAX, u32::MAX, 0), |r| {
        (r.control_age, r.host_age, r.connections)
    });
    head[45..49].copy_from_slice(&control.to_be_bytes());
    head[49..53].copy_from_slice(&host.to_be_bytes());
    head[53..55].copy_from_slice(&connections.to_be_bytes());
    head[55] = counters.len() as u8;
    for (to, count) in head[56..].as_chunks_mut().0.iter_mut().zip(counters) {
        *to = count.to_be_bytes();
    }
    head[len - 2..].copy_from_slice(&short(record));
    len + record
}

/// Answers an empty request with what is stored, and any other one after replacing it. The
/// generation in such a request is that of the record that it replaces. Returns the length
/// of the answer.
pub fn answer(
    request: &[u8],
    board: &Board,
    store: &mut impl Store,
    router: &mut impl Router,
    out: &mut [u8],
) -> usize {
    let result = if request.is_empty() {
        (Outcome::Done, None)
    } else {
        replace(request, board, store, router)
    };
    let network = board.network.as_ref();
    let (start, record) = out[..MAX_ANSWER].split_at_mut(ANSWER_HEAD);
    let n = load(store, record);
    let mut now = apply(n.map(|n| &record[..n]), network, router);
    let report = router.report();
    if now.0 == State::Open && !report.control_alive {
        now.0 = State::ControlSilent;
    } else if now.0 == State::Open && !report.approved {
        now.0 = State::NeedsApproval;
    }
    // Of a record that is not understood only the generation is passed on.
    let n = n.filter(|_| now.0 != State::Unreadable).unwrap_or(4);
    head(start, result, now, network, Some(&report), n)
}

/// Whether the record behind this answer could not be read or not be understood.
#[cfg_attr(any(test, feature = "wireguard"), allow(dead_code))]
pub fn unreadable(answer: &[u8]) -> bool {
    answer[4] == State::Unreadable as u8
}

/// Whether the board restarts after this answer.
pub fn restarts(answer: &[u8]) -> bool {
    answer[2] == Outcome::Restarts as u8
}

/// The answer of an image that has no routes. It stores nothing.
#[cfg_attr(not(any(test, feature = "wireguard")), allow(dead_code))]
pub fn unsupported(request: &[u8], out: &mut [u8]) -> usize {
    let outcome = if request.is_empty() {
        Outcome::Done
    } else {
        Outcome::Unsupported
    };
    out[answer_head(0)..][..4].fill(0);
    let now = (State::Unsupported, None);
    head(out, (outcome, None), now, None, None, 4)
}
