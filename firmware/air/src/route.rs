//! The route to one host on the LAN: its record in flash, and the request that reads and
//! replaces it. This version only stores the record. It cannot open the route.
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 4 | Generation, which changes with each write. 0: never written |
//! | 1 | Format, 1 |
//! | 1 | Flags: 1 on, 2 the host may be the gateway of the LAN |
//! | 4 | Address of the host |
//! | 33 | Length and name of its Wi-Fi network, padded with zeros |
//! | 1 | Number of services, 1 to 8 |
//! | 20 each | Protocol (6 or 17), flags (1 on), port, name in printable ASCII, padded with zeros |
//!
//! All numbers are big-endian. A record that ends after the generation is empty.
use super::change::Store;
use core::ffi::CStr;
use core::net::Ipv4Addr;

const HEAD: usize = 44;
const SERVICE: usize = 20;
/// Longest record, and longest request
pub const MAX_LEN: usize = HEAD + 8 * SERVICE;
/// Length of the rest, result and its rule, state and its rule, then the record
const ANSWER_HEAD: usize = 6;
pub const MAX_ANSWER: usize = ANSWER_HEAD + MAX_LEN;

const FORMAT: u8 = 1;
const ON: u8 = 1;
const GATEWAY: u8 = 2;
const NAME: &CStr = c"route";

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
    /// Behind the tunnel, or the tunnel address of the board
    Tunnel,
    /// The address of the board on the LAN
    Own,
    /// Not on the LAN
    Outside,
    /// The first or the last address of the LAN
    Edge,
    /// The gateway of the LAN, without the flag for it
    Gateway,
}

#[derive(Clone, Copy)]
enum Outcome {
    Done = 0,
    // 1 is reserved: done, and the board restarts
    Refused = 2,
    /// The record is not the one that the client has read.
    Changed = 3,
    /// This image may still be replaced by the previous one.
    Unconfirmed = 4,
    /// The answer has what is stored now.
    NotStored = 5,
}

/// Only [`State::Closed`] fulfils all conditions that this version can check.
#[derive(Clone, Copy)]
enum State {
    Empty = 0,
    Off = 1,
    Unreadable = 2,
    /// The board is not on the Wi-Fi network of the record.
    OtherNetwork = 3,
    /// The address breaks a rule here.
    Unsuitable = 4,
    /// This version cannot open a route.
    Closed = 5,
}

/// The Wi-Fi network that the board is on.
pub struct Lan {
    pub address: u32,
    pub mask: u32,
    pub gateway: u32,
    pub name: [u8; 32],
    pub name_len: usize,
}

/// What the board knows, apart from the record.
pub struct Board {
    pub confirmed: bool,
    pub lan: Option<Lan>,
    /// Whether an address is behind the tunnel, or that of the board in it.
    pub tunnel: fn(Ipv4Addr) -> bool,
}

/// A text at the start, and zeros after it.
fn padded(field: &[u8], len: usize) -> bool {
    field[len..].iter().all(|&b| b == 0)
}

struct Record<'a> {
    flags: u8,
    host: Ipv4Addr,
    network: &'a [u8],
}

impl<'a> Record<'a> {
    fn parse(record: &'a [u8]) -> Result<Self, Rule> {
        // Another format can have another length.
        if record.get(4).is_some_and(|&f| f != FORMAT) {
            return Err(Rule::Format);
        }
        let (head, services) = record.split_at_checked(HEAD).ok_or(Rule::Length)?;
        let (flags, count) = (head[5], head[43]);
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
        })
    }

    fn is_on(&self) -> bool {
        self.flags & ON != 0
    }

    /// `None` if the board is not on the network of the record.
    fn suits(&self, board: &Board) -> Option<Result<(), Rule>> {
        if (board.tunnel)(self.host) {
            return Some(Err(Rule::Tunnel));
        }
        let lan = board.lan.as_ref()?;
        if &lan.name[..lan.name_len] != self.network {
            return None;
        }
        let host = self.host.to_bits();
        Some(if host == lan.address {
            Err(Rule::Own)
        } else if (host ^ lan.address) & lan.mask != 0 {
            Err(Rule::Outside)
        } else if host & !lan.mask == 0 || host | lan.mask == u32::MAX {
            Err(Rule::Edge)
        } else if host == lan.gateway && self.flags & GATEWAY == 0 {
            Err(Rule::Gateway)
        } else {
            Ok(())
        })
    }
}

fn generation(record: &[u8]) -> u32 {
    record.first_chunk().map_or(0, |g| u32::from_be_bytes(*g))
}

/// Replaces the record if it still is the one that the client has read.
fn replace(
    request: &[u8],
    board: &Board,
    area: &CStr,
    store: &mut impl Store,
) -> (Outcome, Option<Rule>) {
    if !board.confirmed {
        return (Outcome::Unconfirmed, None);
    }
    let rule = match Record::parse(request) {
        _ if request.len() == 4 => None,
        // One that is off can be stored anywhere.
        Ok(record) if record.is_on() => record.suits(board).and_then(Result::err),
        Ok(_) => None,
        Err(rule) => Some(rule),
    };
    if rule.is_some() {
        return (Outcome::Refused, rule);
    }
    let mut buf = [0; MAX_LEN];
    let n = store.get(area, NAME, &mut buf).unwrap_or(0);
    let expected = generation(request);
    if generation(&buf[..n]) != expected {
        return (Outcome::Changed, None);
    }
    let next = expected.wrapping_add(1).max(1).to_be_bytes();
    let record = &mut buf[..request.len()];
    record.copy_from_slice(request);
    record[..4].copy_from_slice(&next);
    let stored = store.put(area, NAME, record)
        && store.get(area, NAME, &mut buf) == Some(request.len())
        && buf[..4] == next
        && buf[4..request.len()] == request[4..];
    let outcome = if stored {
        Outcome::Done
    } else {
        Outcome::NotStored
    };
    (outcome, None)
}

fn state(record: &[u8], board: &Board) -> (State, Option<Rule>) {
    match Record::parse(record) {
        _ if record.len() == 4 => (State::Empty, None),
        Err(rule) => (State::Unreadable, Some(rule)),
        Ok(record) if !record.is_on() => (State::Off, None),
        Ok(record) => match record.suits(board) {
            None => (State::OtherNetwork, None),
            Some(Err(rule)) => (State::Unsuitable, Some(rule)),
            Some(Ok(())) => (State::Closed, None),
        },
    }
}

/// Answers an empty request with what is stored in the area of the service, and any other
/// one after replacing it. The generation in such a request is that of the record that it
/// replaces. Returns the length of the answer.
pub fn answer(
    request: &[u8],
    board: &Board,
    area: &CStr,
    store: &mut impl Store,
    out: &mut [u8],
) -> usize {
    let (outcome, refused) = if request.is_empty() {
        (Outcome::Done, None)
    } else {
        replace(request, board, area, store)
    };
    let (head, record) = out[..MAX_ANSWER].split_at_mut(ANSWER_HEAD);
    let (n, state, closed) = match store.get(area, NAME, record) {
        Some(n @ 4..) => {
            let (state, rule) = state(&record[..n], board);
            // Of a record that is not understood only the generation is passed on.
            let n = match state {
                State::Unreadable => 4,
                _ => n,
            };
            (n, state, rule)
        }
        // Nothing, or without a generation, or longer than any record
        short => {
            record[..4].fill(0);
            match short {
                Some(0) => (4, State::Empty, None),
                _ => (4, State::Unreadable, Some(Rule::Length)),
            }
        }
    };
    head[..2].copy_from_slice(&((ANSWER_HEAD - 2 + n) as u16).to_be_bytes());
    let number = |rule: Option<Rule>| rule.map_or(0, |r| r as u8);
    head[2..].copy_from_slice(&[outcome as u8, number(refused), state as u8, number(closed)]);
    ANSWER_HEAD + n
}
