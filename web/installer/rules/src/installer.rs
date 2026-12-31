//! One installation. Answers are lines of a name and a value. The values cannot contain
//! a line break, because texts from boards and files pass `printable`.
use std::fmt::Write;

use crate::device::Port;
use crate::flash::{
    Area, Board, Boot, Chip, DESCRIPTOR_END, HEAD, ImageError, Plan, Program, Release, Settings,
    printable,
};
use crate::link::{Decoder, Network, Provisioning, Report};
use crate::secret::Secret;
use crate::service::{Access, SERVICES, Service};
use crate::wireguard::{self, base64};

macro_rules! line {
    ($out:expr, $($text:tt)*) => { writeln!($out, $($text)*).unwrap() };
}

/// Bytes of an application that say what it is.
const START: usize = DESCRIPTOR_END.next_multiple_of(512);

/// What an image says about its age.
#[derive(Clone, Default)]
struct Age {
    version: String,
    /// Images from before the security version was introduced have none.
    security: Option<u32>,
    /// With which options the image was built. They came later.
    options: Option<u32>,
}

impl Age {
    /// `start`: at least [`START`] bytes of an application. The security version and the
    /// options follow the descriptor, see `firmware/air/main/update.c`.
    fn read(start: &[u8]) -> Self {
        let version = start[48..80].split(|&b| b == 0).next().unwrap_or_default();
        let after = |magic: &[u8], at: usize| {
            let (mark, number) = start[at..at + 8].split_at(4);
            (mark == magic).then(|| u32::from_le_bytes(number.try_into().unwrap()))
        };
        let security = after(b"PSPR", DESCRIPTOR_END);
        Self {
            version: printable(version),
            security,
            options: security.and(after(b"PSPO", DESCRIPTOR_END + 8)),
        }
    }

    fn tell(&self, out: &mut String) {
        line!(out, "version {}", self.version);
        if let Some(security) = self.security {
            line!(out, "security {security}");
        }
    }
}

#[derive(Default)]
pub struct Installer {
    releases: Vec<(Release, Age)>,
    contents: Option<Contents>,
    board: Option<Board>,
    /// The Portsprout version on the board
    installed: Age,
    plan: Option<Plan>,
    /// The tunnel for the board, with the preshared key.
    config: Option<Secret>,
    talk: Option<Talk>,
}

/// What was read from the board so far.
struct Contents {
    flash: u32,
    head: Secret,
    used: Vec<bool>,
    applications: Vec<(u32, Vec<u8>)>,
}

struct Talk {
    greeting: &'static str,
    provisioning: Provisioning,
    decoder: Decoder,
}

fn copy(secret: &Secret) -> Secret {
    let mut copy = Secret::with_capacity(secret.len());
    copy.extend(secret.bytes());
    copy
}

fn refused(e: ImageError) -> String {
    let text = match e {
        ImageError::NotAnImage | ImageError::Damaged => "damaged".to_owned(),
        ImageError::OtherChip => "other-chip".into(),
        ImageError::UnknownProgram => "unknown-program".into(),
        ImageError::NoBootFiles => "no-boot-files".into(),
        ImageError::OtherLayout => "other-layout".into(),
        ImageError::TooLarge { size, slot } => format!("too-large {size} {slot}"),
        ImageError::FlashTooSmall { has, needs } => format!("flash-too-small {has} {needs}"),
        ImageError::OtherSettings(s) => format!("other-settings {}", s.name),
    };
    format!("error {text}\n")
}

fn access(service: &Service) -> &'static str {
    match service.access {
        Access::Login => "login",
        Access::Peer => "peer",
    }
}

impl Installer {
    /// The services that a board can run, in the order in which they are offered.
    pub fn services(&self) -> String {
        let mut out = String::new();
        for service in &SERVICES {
            line!(out, "project {}", service.project);
            line!(out, "name {}", service.name);
            line!(out, "access {}", access(service));
        }
        out
    }

    /// Checks the files of one service and keeps them.
    pub fn release(&mut self, bootloader: &[u8], table: &[u8], image: &[u8]) -> String {
        let release = Boot::new(bootloader, table).and_then(|b| Release::new(image, Some(b)));
        let release = match release {
            Ok(r) => r,
            Err(e) => return refused(e),
        };
        let age = image.get(..START).map(Age::read).unwrap_or_default();
        let mut out = String::new();
        line!(out, "number {}", self.releases.len());
        line!(out, "project {}", release.service.project);
        line!(out, "name {}", release.service.name);
        line!(out, "access {}", access(release.service));
        line!(out, "build {}", release.build);
        line!(out, "size {}", release.size());
        age.tell(&mut out);
        if let Some(options) = age.options {
            line!(out, "options {options}");
        }
        self.releases.push((release, age));
        out
    }

    /// Starts over with a board. `used`: which blocks of 64 KB hold data.
    pub fn examine(&mut self, flash: u32, head: Secret, used: Vec<bool>) -> String {
        *self = Self {
            releases: std::mem::take(&mut self.releases),
            ..Self::default()
        };
        if head.len() != HEAD as usize {
            return "error head\n".into();
        }
        self.contents = Some(Contents {
            flash,
            head,
            used,
            applications: Vec::new(),
        });
        self.describe()
    }

    /// The start of the application at an offset that [`Self::examine`] asked for.
    pub fn application(&mut self, offset: u32, start: &[u8]) -> String {
        match &mut self.contents {
            Some(c) if start.len() == START => c.applications.push((offset, start.to_vec())),
            _ => return "error application\n".into(),
        }
        self.describe()
    }

    /// What the board holds, or which application has to be read first.
    fn describe(&mut self) -> String {
        let Some(c) = &self.contents else {
            return "error board\n".into();
        };
        let port = Port {
            path: String::new(),
            serial: None,
        };
        let chip = Chip {
            mac: String::new(),
            revision: (0, 0),
            flash: c.flash,
        };
        let known = |at| {
            let found = c.applications.iter().find(|(offset, _)| *offset == at);
            found.map(|(_, start)| start.clone()).ok_or(at)
        };
        let board = match Board::new(port, chip, copy(&c.head), c.used.clone(), known) {
            Ok(board) => board,
            Err(at) => return format!("read {at} {START}\n"),
        };
        // The rules ask for applications until they find one that starts.
        let running = c.applications.last().map(|(_, start)| Age::read(start));
        self.contents = None;
        let mut out = String::new();
        line!(out, "blank {}", u8::from(board.is_blank()));
        match &board.program {
            Program::Nothing => line!(out, "program nothing"),
            Program::Portsprout { service, build } => {
                line!(out, "program portsprout");
                line!(out, "service {}", service.name);
                line!(out, "build {build}");
                self.installed = running.unwrap_or_default();
                self.installed.tell(&mut out);
            }
            Program::Other(name) => {
                line!(out, "program other");
                line!(out, "name {}", name.as_deref().unwrap_or_default());
            }
        }
        self.board = Some(board);
        out
    }

    /// What the settings on the board mean for a release.
    pub fn settings(&self, release: usize) -> String {
        let (Some(board), Some((release, _))) = (&self.board, self.releases.get(release)) else {
            return "error board\n".into();
        };
        let Some(layout) = release.layout(board) else {
            return refused(ImageError::NoBootFiles);
        };
        let replaced = board.other_service(&layout, release.service);
        let keys = board.holds_keys(&layout);
        let mut out = String::new();
        let (kind, network) = match board.settings(&layout) {
            Settings::Empty => ("empty", None),
            Settings::Portsprout(name) => ("portsprout", name),
            Settings::Other => ("other", None),
            Settings::Unreadable => ("unreadable", None),
        };
        line!(out, "settings {kind}");
        line!(out, "keys {}", u8::from(keys));
        if let Some(service) = replaced {
            line!(out, "replaced {}", service.name);
        }
        // A tunnel without its key and configuration is not worth keeping.
        let complete = release.service.access != Access::Peer || keys;
        if let Some(name) = network.filter(|_| complete && replaced.is_none()) {
            line!(out, "network {name}");
        }
        out
    }

    /// Decides what is written, in which order.
    pub fn plan(&mut self, release: usize, erase: bool) -> String {
        let (Some(board), Some((release, age))) = (&self.board, self.releases.get(release)) else {
            return "error board\n".into();
        };
        // The program on the board would refuse it as an update.
        if age.security < self.installed.security {
            return "error lower-security\n".into();
        }
        let plan = match Plan::new(board, release, erase) {
            Ok(plan) => plan,
            Err(e) => return refused(e),
        };
        let mut out = String::new();
        line!(out, "steps {}", plan.steps.len());
        line!(out, "slot {}", ["A", "B"][plan.target]);
        line!(out, "size {}", plan.image);
        line!(out, "previous {}", u8::from(plan.keeps_previous));
        self.plan = Some(plan);
        out
    }

    /// Area, offset and size of a step. [`Self::data`] has the bytes to write.
    pub fn step(&self, number: usize) -> String {
        let step = self.plan.as_ref().and_then(|p| p.steps.get(number));
        let Some(step) = step else {
            return "error step\n".into();
        };
        let area = match step.area {
            Area::Slot(_) => "slot",
            Area::Settings => "settings",
            Area::Startup => "startup",
        };
        let what = if step.data.is_some() {
            "write"
        } else {
            "erase"
        };
        format!(
            "area {area}\ndo {what}\noffset {}\nsize {}\n",
            step.offset, step.size
        )
    }

    pub fn data(&self, number: usize) -> &[u8] {
        let step = self.plan.as_ref().and_then(|p| p.steps.get(number));
        step.and_then(|s| s.data.as_deref()).unwrap_or_default()
    }

    /// What the board does if the installation ends after `done` steps.
    pub fn after(&self, done: usize) -> String {
        let Some(plan) = self.plan.as_ref().filter(|p| done <= p.steps.len()) else {
            return "error plan\n".into();
        };
        format!(
            "written {}\nprevious {}\nsettings {}\n",
            plan.written(done),
            u8::from(plan.previous_starts(done)),
            u8::from(plan.settings_intact(done))
        )
    }

    /// Checks a WireGuard file and keeps what the board needs of it.
    pub fn tunnel(&mut self, text: &[u8]) -> String {
        self.config = None;
        let (config, tunnel) = match wireguard::parse(text) {
            Ok(parsed) => parsed,
            Err(p) => {
                let line = p.line.map_or(String::new(), |n| format!("line {n}\n"));
                return format!("error {}\n{line}", p.reason);
            }
        };
        // Version, address, two keys and the keepalive stand before the port.
        let b = config.bytes();
        let port = u16::from_be_bytes([b[71], b[72]]);
        let networks: Vec<_> = b[74..74 + 5 * usize::from(b[73])]
            .as_chunks::<5>()
            .0
            .iter()
            .map(|[a, b, c, d, bits]| match bits {
                32 => format!("{a}.{b}.{c}.{d}"),
                _ => format!("{a}.{b}.{c}.{d}/{bits}"),
            })
            .collect();
        let out = format!(
            "address {}\nserver {}:{port}\nreaches {}\n",
            tunnel.address,
            tunnel.host,
            networks.join(", ")
        );
        self.config = Some(config);
        out
    }

    pub fn forget_tunnel(&mut self) {
        self.config = None;
    }

    /// Prepares the conversation with the program of a release. Without a name the board
    /// keeps its network. Otherwise it also gets the tunnel, which is forgotten here.
    pub fn talk(&mut self, release: usize, name: &[u8], passphrase: &[u8]) -> String {
        let Some(service) = self.releases.get(release).map(|(r, _)| r.service) else {
            return "error release\n".into();
        };
        let network = if name.is_empty() {
            None
        } else {
            let config = self.config.take();
            let peer = service.access == Access::Peer;
            let Ok(ssid) = std::str::from_utf8(name) else {
                return "error network\n".into();
            };
            let fits = name.len() <= 32
                && !ssid.contains(char::is_control)
                && (8..=63).contains(&passphrase.len());
            if !fits || peer != config.is_some() {
                return "error network\n".into();
            }
            let mut secret = Secret::with_capacity(passphrase.len());
            secret.extend(passphrase);
            Some(Network {
                ssid: ssid.into(),
                passphrase: secret,
                managers: Vec::new(),
                config,
            })
        };
        self.start(service, network);
        String::new()
    }

    fn start(&mut self, service: &'static Service, network: Option<Network>) {
        self.talk = Some(Talk {
            greeting: service.greeting,
            provisioning: Provisioning::new(service.greeting, network),
            decoder: Decoder::default(),
        });
    }

    /// The port was opened again. What stood before belongs to no frame.
    pub fn reopened(&mut self) {
        if let Some(talk) = &mut self.talk {
            talk.decoder = Decoder::default();
        }
    }

    /// Reads what the board said. Returns its reports and the frames that answer them.
    pub fn heard(&mut self, bytes: &[u8]) -> (String, Secret) {
        let (mut out, mut frames) = (String::new(), Vec::new());
        let Some(talk) = &mut self.talk else {
            return (out, Secret::new(Vec::new()));
        };
        for &b in bytes {
            let chunk = talk.decoder.push(b);
            let Some(report) = chunk.and_then(|c| Report::parse(&c)) else {
                continue;
            };
            let outdated = talk.provisioning.is_outdated(&report);
            frames.extend(talk.provisioning.answer(&report));
            if !outdated {
                tell(&mut out, &report, talk.greeting);
            }
        }
        let mut answer = Secret::with_capacity(frames.iter().map(Secret::len).sum());
        for frame in &frames {
            answer.extend(frame.bytes());
        }
        (out, answer)
    }
}

fn tell(out: &mut String, report: &Report, greeting: &str) {
    match report {
        Report::Ready { greeting: g } if g == greeting => line!(out, "ready"),
        Report::Ready { greeting } => {
            let known = SERVICES.iter().find(|s| s.greeting == greeting);
            line!(out, "stranger {}", known.map_or("", |s| s.name));
        }
        Report::Waiting => line!(out, "waiting"),
        Report::Connecting => line!(out, "connecting"),
        Report::NeedsLogin => line!(out, "needs-login"),
        Report::Login(link) => line!(out, "login {}", link.0),
        Report::PublicKey(key) => line!(out, "key {}", base64(key)),
        Report::NeedsConfiguration => line!(out, "needs-configuration"),
        Report::Online {
            address: [a, b, c, d],
            signal,
        } => {
            let signal = signal.map_or(String::new(), |s| s.to_string());
            line!(out, "online {a}.{b}.{c}.{d} {signal}");
        }
        Report::Reconnecting => line!(out, "reconnecting"),
        Report::Refused => line!(out, "refused"),
        Report::Error => line!(out, "error"),
        Report::Failed => line!(out, "failed"),
        Report::WifiDown(reason) => line!(out, "wifi-down {reason}"),
    }
}
