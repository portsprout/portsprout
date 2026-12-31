//! What a board lets others reach on its LAN: one host, and up to eight of its ports.
//! `firmware/air/README.md` describes the request, and `src/route.rs` there decides. The
//! checks here only explain a mistake before it is sent.
use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::time::{Duration, Instant};

use crate::flash::printable;
use crate::remote::{Remote, Trouble, explain};

pub const SERVICES: usize = 8;
pub const LONGEST_NAME: usize = 16;
const HEAD: usize = 50;
const SERVICE: usize = 4 + LONGEST_NAME;
const FORMAT: u8 = 1;
const ON: u8 = 1;
const ROUTER: u8 = 2;
/// The option of an image that can store a route
const ABLE: u32 = 8;
const RESTART: Duration = Duration::from_secs(120);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Protocol {
    Tcp = 6,
    Udp = 17,
}

impl Protocol {
    pub fn name(self) -> &'static str {
        match self {
            Self::Tcp => "tcp",
            Self::Udp => "udp",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    pub protocol: Protocol,
    pub port: u16,
    pub on: bool,
    /// Can be empty
    pub name: String,
}

impl Service {
    /// `443`, `tcp:443` or `udp:53=DNS`
    pub fn parse(text: &str) -> Result<Self, String> {
        let (what, name) = text.split_once('=').unwrap_or((text, ""));
        let (protocol, port) = port(what)
            .ok_or_else(|| format!("{what} is not a port, such as 443, tcp:443 or udp:53."))?;
        let name = name.trim();
        if name.len() > LONGEST_NAME || !name.bytes().all(|b| (b' '..=b'~').contains(&b)) {
            return Err(format!(
                "The name of a service has at most {LONGEST_NAME} letters, digits and signs of ASCII."
            ));
        }
        Ok(Self {
            protocol: protocol.unwrap_or(Protocol::Tcp),
            port,
            on: true,
            name: name.into(),
        })
    }

    pub fn place(&self) -> String {
        format!("{} {}", self.protocol.name(), self.port)
    }

    fn same(&self, other: &Self) -> bool {
        (self.protocol, self.port) == (other.protocol, other.port)
    }
}

fn port(text: &str) -> Option<(Option<Protocol>, u16)> {
    let (protocol, port) = match text.split_once(':') {
        Some(("tcp", p)) => (Some(Protocol::Tcp), p),
        Some(("udp", p)) => (Some(Protocol::Udp), p),
        Some(_) => return None,
        None => (None, text),
    };
    let digits = port.bytes().all(|b| b.is_ascii_digit());
    let port = port.parse().ok().filter(|p| digits && *p != 0)?;
    Some((protocol, port))
}

/// A Wi-Fi network. Two of them can have the same name, but not the same router.
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub name: Vec<u8>,
    /// Its hardware address. Zeros: not known
    router: [u8; 6],
}

impl Network {
    fn is_known(&self) -> bool {
        !self.name.is_empty() && self.router != [0; 6]
    }

    pub fn title(&self) -> String {
        printable(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Route {
    pub on: bool,
    /// The host may be the router of the LAN.
    pub router: bool,
    pub host: Ipv4Addr,
    pub network: Network,
    pub services: Vec<Service>,
}

impl Route {
    /// `None` if this sprout does not understand it.
    fn read(b: &[u8]) -> Option<Self> {
        let (head, services) = b.split_at_checked(HEAD)?;
        let (all, rest) = services.as_chunks::<SERVICE>();
        if head[4] != FORMAT || all.len() != head[49] as usize || !rest.is_empty() {
            return None;
        }
        let services = all.iter().map(|s| {
            let name = s[4..].split(|b| *b == 0).next().unwrap_or_default();
            Some(Service {
                protocol: match s[0] {
                    6 => Protocol::Tcp,
                    17 => Protocol::Udp,
                    _ => return None,
                },
                on: s[1] & ON != 0,
                port: u16::from_be_bytes([s[2], s[3]]),
                name: printable(name),
            })
        });
        Some(Self {
            on: head[5] & ON != 0,
            router: head[5] & ROUTER != 0,
            host: Ipv4Addr::new(head[6], head[7], head[8], head[9]),
            network: Network {
                name: head[11..43].get(..head[10] as usize)?.to_vec(),
                router: *head[43..].first_chunk()?,
            },
            services: services.collect::<Option<_>>()?,
        })
    }

    fn write(&self, out: &mut Vec<u8>) {
        let flag = |on: bool, flag: u8| if on { flag } else { 0 };
        out.extend([FORMAT, flag(self.on, ON) | flag(self.router, ROUTER)]);
        out.extend(self.host.octets());
        let mut name = self.network.name.clone();
        out.push(name.len() as u8);
        name.resize(32, 0);
        out.extend(name);
        out.extend(self.network.router);
        out.push(self.services.len() as u8);
        for s in &self.services {
            out.extend([s.protocol as u8, flag(s.on, ON)]);
            out.extend(s.port.to_be_bytes());
            let mut name = s.name.clone().into_bytes();
            name.resize(LONGEST_NAME, 0);
            out.extend(name);
        }
    }

    pub fn is_on(&self) -> bool {
        self.on && self.services.iter().any(|s| s.on)
    }

    /// The service with this name or port
    fn find(&self, text: &str) -> Result<usize, String> {
        let port = port(text);
        let fits = |s: &&Service| match port {
            Some((protocol, port)) => port == s.port && protocol.is_none_or(|p| p == s.protocol),
            None => !s.name.is_empty() && s.name.eq_ignore_ascii_case(text),
        };
        let mut all = self
            .services
            .iter()
            .enumerate()
            .filter(|(_, s)| fits(s))
            .map(|(i, _)| i);
        match (all.next(), all.next()) {
            (Some(i), None) => Ok(i),
            (Some(_), Some(_)) => Err(format!(
                "{text} fits more than one service. Give its port, such as tcp:443."
            )),
            _ => Err(format!("The board shares no service {text}.")),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    Empty,
    Off,
    Unreadable,
    OtherNetwork,
    NeedsConfirmation,
    Unsuitable,
    Unsupported,
    NeedsRestart,
    ControlSilent,
    NeedsApproval,
    /// Nothing on the board stops the ports. Whether the host answers is another question.
    Open,
    /// Of a later version of the firmware
    Unknown,
}

impl State {
    fn read(b: u8) -> Self {
        use State::*;
        let all = [
            Empty,
            Off,
            Unreadable,
            OtherNetwork,
            NeedsConfirmation,
            Unsuitable,
            Unsupported,
            NeedsRestart,
            ControlSilent,
            NeedsApproval,
            Open,
        ];
        all.get(b as usize).copied().unwrap_or(Unknown)
    }
}

/// Whether a board with these options can store a route
pub fn able(options: Option<u32>) -> bool {
    options.is_some_and(|o| o & ABLE != 0)
}

/// What a board says about its route
#[derive(Clone, Debug, PartialEq)]
pub struct Access {
    result: u8,
    refused: u8,
    pub state: State,
    rule: u8,
    /// The network that the board is on
    pub here: Option<Network>,
    /// How long ago the board heard from the VPN
    heard: Option<Duration>,
    /// How long ago the host answered through the board
    pub answered: Option<Duration>,
    pub connections: u16,
    counters: Vec<u32>,
    generation: u32,
    /// `None` if there is none, or this sprout does not understand it
    pub route: Option<Route>,
}

/// Places of the counters in the answer
mod counter {
    pub const TO_HOST: usize = 0;
    pub const FROM_HOST: usize = 1;
    pub const POLICY: [usize; 2] = [2, 9];
    pub const NOT_LISTED: usize = 7;
}

impl Access {
    /// The answer without the length at its start
    fn parse(b: &[u8]) -> Option<Self> {
        let (head, rest) = b.split_at_checked(54)?;
        let (counters, rest) = rest.split_at_checked(4 * usize::from(head[53]))?;
        let (len, rest) = rest.split_first_chunk::<2>()?;
        let record = rest.get(..u16::from_be_bytes(*len).into())?;
        let number = |b: &[u8]| Some(u32::from_be_bytes(*b.first_chunk()?));
        let ago = |s: u32| (s != u32::MAX).then(|| Duration::from_secs(s.into()));
        let network = Network {
            name: head[5..37].get(..head[4].into())?.to_vec(),
            router: *head[37..].first_chunk()?,
        };
        Some(Self {
            result: head[0],
            refused: head[1],
            state: State::read(head[2]),
            rule: head[3],
            here: (!network.name.is_empty()).then_some(network),
            heard: number(&head[43..]).and_then(ago),
            answered: number(&head[47..]).and_then(ago),
            connections: u16::from_be_bytes([head[51], head[52]]),
            counters: counters
                .as_chunks()
                .0
                .iter()
                .map(|c| u32::from_be_bytes(*c))
                .collect(),
            generation: number(record)?,
            route: Route::read(record),
        })
    }

    /// Whether the route was made for the network that the board is on
    fn at_home(&self) -> bool {
        let network = self.route.as_ref().map(|r| &r.network);
        network.is_some_and(|n| n.is_known() && self.here.as_ref() == Some(n))
    }

    /// What others can reach now, in one or two sentences
    pub fn summary(&self) -> String {
        let name = self.route.as_ref().map(|r| r.network.title());
        let name = name.unwrap_or_default();
        match self.state {
            State::Empty => "Nothing on the network of the board is shared.".into(),
            State::Off => "Turned off. Nothing can be reached.".into(),
            State::Unreadable => {
                "Closed. The board does not understand what it has stored. Set it up again.".into()
            }
            State::OtherNetwork => match &self.here {
                Some(n) => format!(
                    "Closed. The services belong to the Wi-Fi network {name}, and the board is on {}.",
                    n.title()
                ),
                None => format!(
                    "Closed. The services belong to the Wi-Fi network {name}, and the board is on none."
                ),
            },
            State::NeedsConfirmation => format!(
                "Closed. The board is on a network called {name}, but its router is another one, or is \
                 not known yet."
            ),
            State::Unsuitable => format!("Closed. {}", rule(self.rule)),
            State::Unsupported => UNSUPPORTED.into(),
            State::NeedsRestart => "Closed until the board has restarted.".into(),
            State::ControlSilent => match self.heard {
                Some(t) => format!(
                    "Closed. The board has not heard from the VPN for {}.",
                    crate::fleet::span(t)
                ),
                None => "Closed until the VPN has answered the board after its start.".into(),
            },
            State::NeedsApproval => {
                "Waiting for approval. Approve the route of the board in the admin console of the VPN."
                    .into()
            }
            State::Open => "Open to everybody whom the rules of the VPN admit.".into(),
            State::Unknown => "The board has a state that this sprout does not know.".into(),
        }
    }

    /// What is known about the host itself
    pub fn evidence(&self) -> Option<String> {
        let route = self.route.as_ref().filter(|r| r.is_on())?;
        (self.state == State::Open).then(|| match self.answered {
            Some(t) => format!("{} last answered {} ago.", route.host, crate::fleet::span(t)),
            None => format!(
                "Nothing has come from {} since the board started. That is normal until somebody uses it.",
                route.host
            ),
        })
    }

    fn count(&self, at: usize) -> u32 {
        self.counters.get(at).copied().unwrap_or(0)
    }
}

const UNSUPPORTED: &str = "The program on this board cannot share services.";

/// What the numbers of the rules in the firmware mean
fn rule(n: u8) -> &'static str {
    match n {
        4 => {
            "The address is not one of a private network. Those start with 192.168, with 10, or with 172.16 to 172.31."
        }
        9 => "The board does not accept the name of a service.",
        11 => "This is the address of the board itself.",
        12 => "The address is not on the network of the board.",
        13 => "No device can have this address.",
        14 => {
            "This is the address of the router. Its settings would be within reach. To allow it, add \
               --router."
        }
        15 => "The board is on another Wi-Fi network by now. Look at it again.",
        16 => "The board does not know its router yet, or it is another one by now. Try again.",
        _ => {
            "The board does not accept these settings. It may have another version than sprout expects."
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Edit {
    /// Adds services of a host, or renames them. Another host takes the place of the old one.
    Allow {
        host: Ipv4Addr,
        services: Vec<Service>,
        router: bool,
    },
    Remove(Vec<String>),
    Enable(Vec<String>),
    Disable(Vec<String>),
    On,
    Off,
    Clear,
}

/// A change that was not sent yet
#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    generation: u32,
    /// `None`: nothing is left.
    pub route: Option<Route>,
    /// More can be reached than before.
    pub opens: bool,
    /// A person has to agree, because the plan opens something or forgets everything.
    pub asks: bool,
    /// The network that the services belonged to, if the board is on another one now
    pub moved: Option<Network>,
    /// The device whose services this removes, because a board shares one device only
    pub replaced: Option<Ipv4Addr>,
}

impl Plan {
    pub fn new(edit: Edit, now: &Access) -> Result<Self, String> {
        if now.state == State::Unsupported {
            return Err(UNSUPPORTED.into());
        }
        let opens = matches!(edit, Edit::Allow { .. } | Edit::Enable(_) | Edit::On);
        let clears = edit == Edit::Clear;
        let router = matches!(edit, Edit::Allow { router: true, .. });
        let mut route = Self::edited(edit, now)?.filter(|r| !r.services.is_empty());
        let mut moved = None;
        if let Some(r) = &mut route {
            if opens && r.is_on() {
                let here = now.here.as_ref().filter(|n| n.is_known()).ok_or(
                    "The board is on no Wi-Fi network, or does not know its router yet. Try again in \
                     a minute.",
                )?;
                if !now.at_home() {
                    moved = now.route.as_ref().map(|r| r.network.clone());
                    // The permission was for the router of the other network.
                    r.router = router;
                }
                r.network = here.clone();
            } else if r.is_on() && !now.at_home() {
                return Err(
                    "The board is not on the network of these services now, and nothing can be \
                     reached. Until it is back you can turn all of them off."
                        .into(),
                );
            }
        } else if now.route.is_none() && !clears {
            return Err("The board shares nothing.".into());
        }
        let old = now.route.as_ref().filter(|r| !r.services.is_empty());
        let host = route.as_ref().map(|r| r.host);
        let replaced = old
            .map(|r| r.host)
            .filter(|h| host.is_some_and(|n| n != *h));
        Ok(Self {
            generation: now.generation,
            route,
            opens,
            asks: opens || clears,
            moved,
            replaced,
        })
    }

    fn edited(edit: Edit, now: &Access) -> Result<Option<Route>, String> {
        let old = || {
            let route = now.route.clone();
            route.ok_or_else(|| match now.state {
                State::Empty => "The board shares nothing yet.".to_owned(),
                _ => now.summary(),
            })
        };
        // What is off stays off, except the services that are named now.
        let wake = |route: &mut Route| {
            if !route.on {
                route.services.iter_mut().for_each(|s| s.on = false);
                route.on = true;
            }
        };
        let switch = |names: &[String], on| {
            let mut route = old()?;
            if on {
                wake(&mut route);
            }
            for name in names {
                let i = route.find(name)?;
                route.services[i].on = on;
            }
            Ok(Some(route))
        };
        match edit {
            Edit::Allow {
                host,
                services,
                router,
            } => {
                if !host.is_private() {
                    return Err(format!("{host}: {}", rule(4)));
                }
                let mut route = now.route.clone().filter(|r| r.host == host);
                let route = route.get_or_insert_with(|| Route {
                    on: true,
                    router: false,
                    host,
                    network: Network {
                        name: Vec::new(),
                        router: [0; 6],
                    },
                    services: Vec::new(),
                });
                route.router |= router;
                wake(route);
                for new in services {
                    match route.services.iter_mut().find(|s| s.same(&new)) {
                        Some(s) if new.name.is_empty() => s.on = true,
                        Some(s) => *s = new,
                        None => route.services.push(new),
                    }
                }
                if route.services.len() > SERVICES {
                    return Err(format!("A board shares at most {SERVICES} services."));
                }
                Ok(Some(route.clone()))
            }
            Edit::Remove(names) => {
                let mut route = old()?;
                for name in names {
                    let i = route.find(&name)?;
                    route.services.remove(i);
                }
                Ok(Some(route))
            }
            Edit::Enable(names) => switch(&names, true),
            Edit::Disable(names) => switch(&names, false),
            Edit::On => {
                let mut route = old()?;
                route.on = true;
                if !route.is_on() {
                    route.services.iter_mut().for_each(|s| s.on = true);
                }
                Ok(Some(route))
            }
            Edit::Off => {
                let mut route = old()?;
                route.on = false;
                Ok(Some(route))
            }
            Edit::Clear => Ok(None),
        }
    }

    /// What a person agrees to, line by line
    pub fn question(&self, board: &str) -> Vec<String> {
        let Some(route) = &self.route else {
            return vec![format!("{board} forgets the services and the network.")];
        };
        let mut out = vec![format!(
            "Through {board} others in your VPN can then reach on {}:",
            route.host
        )];
        out.extend(
            services(route)
                .into_iter()
                .filter(|(_, on)| *on)
                .map(|l| l.0),
        );
        out.extend(self.conditions());
        out.extend(self.warnings());
        out
    }

    /// Where the services can be reached, and by whom
    pub fn conditions(&self) -> Option<String> {
        let route = self.route.as_ref()?;
        Some(format!(
            "This holds while the board is on the Wi-Fi network {}. Nothing else there can be \
             reached. The rules of the VPN decide who is admitted.",
            route.network.title()
        ))
    }

    /// What a person has to know before agreeing
    pub fn warnings(&self) -> Vec<String> {
        let mut out = Vec::new();
        let Some(route) = &self.route else {
            return out;
        };
        if route.router {
            out.push(format!(
                "The router of the network may be shared. If {} is the router, others reach its \
                 settings.",
                route.host
            ));
        }
        if let Some(old) = self.replaced {
            out.push(format!(
                "A board shares one device. {} takes the place of {old}, whose services are removed.",
                route.host
            ));
        }
        if let Some(old) = &self.moved {
            let what = if old.name == route.network.name {
                "a network with the same name and another router".into()
            } else {
                format!("the network {}", old.title())
            };
            out.push(format!(
                "Until now the services belonged to {what}. The same address can be another device \
                 here. Continue only if you know that {} is the right one.",
                route.host
            ));
        }
        out
    }

    fn request(&self) -> Vec<u8> {
        let mut out = self.generation.to_be_bytes().to_vec();
        if let Some(route) = &self.route {
            route.write(&mut out);
        }
        out
    }
}

/// A line for each service, and whether it is on. None is while the route is off.
pub fn services(route: &Route) -> Vec<(String, bool)> {
    let line = |s: &Service| {
        let text = format!("  {:<10} {}", s.place(), s.name);
        (text.trim_end().to_owned(), route.on && s.on)
    };
    route.services.iter().map(line).collect()
}

fn ask(board: &Remote, request: &[u8]) -> Result<Access, Trouble> {
    Access::parse(&board.route(request)?).ok_or(Trouble::Strange)
}

pub fn look(board: &Remote) -> Result<Access, String> {
    ask(board, &[]).map_err(|e| {
        // An earlier version closes the connection, as it does for a computer that may not ask.
        let info = (e == Trouble::NotAllowed)
            .then(|| board.look().ok())
            .flatten();
        match info {
            Some((_, i)) if !able(i.options) => {
                format!("{UNSUPPORTED} It needs a newer version.")
            }
            _ => explain(e),
        }
    })
}

/// What became of a change
#[derive(Debug, PartialEq)]
pub enum Sent {
    Done(Access),
    /// It holds after the restart, which has begun.
    Restarts,
}

pub fn send(board: &Remote, plan: &Plan) -> Result<Sent, String> {
    let answer = ask(board, &plan.request()).map_err(explain)?;
    match answer.result {
        0 => Ok(Sent::Done(answer)),
        1 => Ok(Sent::Restarts),
        2 => Err(rule(answer.refused).into()),
        3 => Err(
            "The settings were changed from another place meanwhile. Look at them again.".into(),
        ),
        4 => Err(
            "The version on the board is new and was not kept yet. Try again in a minute.".into(),
        ),
        5 if plan.opens => {
            Err("The board could not store the change. Nothing more is open.".into())
        }
        5 => Err(
            "The board has closed the route but could not store the change. After a restart the \
             earlier settings hold again."
                .into(),
        ),
        6 => Err(UNSUPPORTED.into()),
        _ => Err("The board gave an answer that this sprout does not know.".into()),
    }
}

/// Waits until the board has restarted with this plan.
pub fn wait(board: &Remote) -> Result<Access, String> {
    let start = Instant::now();
    while start.elapsed() < RESTART {
        std::thread::sleep(board.pause);
        if let Ok(now) = ask(board, &[])
            && now.state != State::NeedsRestart
        {
            return Ok(now);
        }
    }
    Err("The board has stored the change but does not answer after its restart.".into())
}

/// One result of `verify`
#[derive(Debug, PartialEq)]
pub struct Finding {
    /// `None`: nothing was shown.
    pub good: Option<bool>,
    pub text: String,
}

/// Tries every shared TCP port from this computer and one that is not shared. The counters of
/// the board tell what it did with the attempt. `reach`: whether a connection was made, and
/// whether it took the same way as one to the board. See `Remote::reach`.
pub fn verify(
    board: &Remote,
    reach: impl Fn(SocketAddrV4) -> io::Result<bool>,
) -> Result<Vec<Finding>, String> {
    let mut before = look(board)?;
    let route = match &before.route {
        Some(r) if before.state == State::Open => r.clone(),
        _ => return Err(before.summary()),
    };
    let mut attempt = |port| -> Result<_, String> {
        let way = reach(SocketAddrV4::new(route.host, port));
        let after = look(board)?;
        let rose = |at: usize| after.count(at) > before.count(at);
        let passed = rose(counter::TO_HOST);
        // Somebody else can use the service at the same time.
        let answered = rose(counter::FROM_HOST) && matches!(way, Ok(true));
        let policy = counter::POLICY.iter().any(|&at| rose(at));
        let unlisted = rose(counter::NOT_LISTED);
        before = after;
        Ok((way.is_ok(), passed, answered, policy, unlisted))
    };
    let finding = |good, text: String| Finding { good, text };
    const BESIDE: &str =
        "but not through the board. This computer is probably on the same network as the host.";
    let mut out = Vec::new();
    for s in route.services.iter().filter(|s| s.on) {
        let place = s.place();
        if s.protocol == Protocol::Udp {
            out.push(finding(
                None,
                format!("{place} was not tested. UDP gives no sign of a connection."),
            ));
            continue;
        }
        let (connected, passed, answered, policy, _) = attempt(s.port)?;
        out.push(match (connected, passed) {
            (true, true) if answered => {
                finding(Some(true), format!("{place} answers through the board."))
            }
            (true, _) => finding(None, format!("{place} answers, {BESIDE}")),
            (false, true) => finding(
                Some(false),
                format!(
                    "{place} does not accept connections, or the host does not answer the board."
                ),
            ),
            (false, false) if policy => finding(
                Some(false),
                format!("{place} was refused by the rules of the VPN for this computer."),
            ),
            (false, false) => finding(
                Some(false),
                format!(
                    "{place} was not reached, and nothing came to the board. This computer may not \
                     accept routes of the VPN."
                ),
            ),
        });
    }
    let shared = |port: &u16| {
        let mut all = route.services.iter();
        all.any(|s| s.protocol == Protocol::Tcp && s.port == *port)
    };
    let other = (9..).find(|p| !shared(p)).unwrap_or(9);
    let (connected, passed, _, policy, unlisted) = attempt(other)?;
    out.push(match (connected, passed) {
        (_, true) => finding(
            None,
            format!(
                "tcp {other} is not shared. The board passed something on at that time, which may \
                 come from somebody else. Try again."
            ),
        ),
        (true, false) => finding(
            None,
            format!("tcp {other} is not shared. It answers, {BESIDE}"),
        ),
        (false, false) if unlisted || policy => finding(
            Some(true),
            format!("tcp {other} is not shared, and the board refused it."),
        ),
        (false, false) => finding(
            None,
            format!("tcp {other} is not shared. The attempt did not come to the board."),
        ),
    });
    Ok(out)
}
