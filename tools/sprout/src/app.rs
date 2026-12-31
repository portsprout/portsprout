//! The questions, what follows from the answers, and the sentences. It knows
//! neither the terminal nor the device.
mod page;

pub use page::Listed;

use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::time::Duration;

use crate::device::{Fault, Port};
use crate::files::{self, LoadError, TunnelError};
use crate::flash::{self, Board, ImageError, Plan, Program, Progress, Release, Row, Settings};
use crate::link::{Link, Network, Report};
use crate::remote;
use crate::secret::Secret;
use crate::service::{Access, SERVICES, Service};
use crate::wireguard::{Tunnel, base64};
use crate::work::{News, Task};

/// Below this signal strength large packets are lost, see
/// docs/benchmarks/air-tailscale.md.
pub const WEAK: i8 = -70;
const HELP_AFTER: Duration = Duration::from_secs(5);
const SILENT_AFTER: Duration = Duration::from_secs(10);
const LOG_LINES: usize = 200;

pub enum Key {
    Enter,
    Esc,
    Up,
    Down,
    Backspace,
    /// Empties the field.
    Clear,
    Char(char),
    Paste(Secret),
    /// Control-C or a request of the system to end.
    Interrupt,
}

/// What the outside has to do.
#[derive(Debug)]
pub enum Effect {
    Do(Task),
    /// End the backup or the writing where it does no harm.
    Stop,
    Browse(Link),
    Copy(Link),
    /// The public key of the board.
    CopyKey(String),
    Quit,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Question {
    Firmware,
    OtherService,
    Network,
    Tunnel,
    WiFi,
    OldSettings,
    Backup,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum NetworkChoice {
    Keep,
    New,
    StartOver,
}

#[derive(Clone, Debug, PartialEq)]
enum BackupState {
    Open,
    Skipped,
    /// The name as the user wrote it.
    Saved(String),
}

/// Why a screen with steps is shown, and what Enter does there.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Again {
    Search,
    Open,
    Write,
    BackupFile,
    WiFi,
}

#[derive(Debug)]
struct Trouble {
    title: String,
    steps: Vec<String>,
    note: String,
    again: Again,
}

#[derive(Debug)]
enum Screen {
    Search {
        finished: bool,
    },
    Ports {
        list: Vec<Port>,
        at: usize,
    },
    Reading,
    Firmware {
        at: usize,
    },
    ImageFile {
        /// The service that the user chose, if it is not built.
        service: Option<&'static Service>,
    },
    OtherService {
        at: usize,
    },
    Network {
        at: usize,
    },
    /// The WireGuard configuration. `installed` as below.
    TunnelFile {
        installed: bool,
    },
    /// Name, passphrase, manager. `installed`: the firmware runs already.
    WiFi {
        at: usize,
        installed: bool,
    },
    OldSettings {
        at: usize,
    },
    Backup {
        at: usize,
    },
    BackupFile,
    Saving {
        bytes: u32,
    },
    Review,
    Writing {
        asking: bool,
    },
    Starting {
        report: Option<Report>,
    },
    Login {
        url: Link,
    },
    PublicKey {
        key: [u8; 32],
    },
    Online {
        address: [u8; 4],
        signal: Option<i8>,
        unplugged: bool,
    },
    Trouble(Trouble),
}

/// Whether something works. The sign and the title say the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sign {
    Works,
    Attention,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    Done,
    Now,
    Later,
}

/// One entry of the way from the board to the end.
#[derive(Clone, Debug, PartialEq)]
pub struct Step {
    pub name: &'static str,
    pub answer: String,
    pub stage: Stage,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub name: String,
    pub lines: [String; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Text(String),
    Muted(String),
    Choices {
        list: Vec<Choice>,
        at: usize,
    },
    /// Label and value. The cursor stands in the field `at`.
    Fields {
        list: Vec<(&'static str, String)>,
        at: usize,
    },
    Steps(Vec<String>),
    Link(String),
    /// Label and a value to copy.
    Key(&'static str, String),
    Fact(&'static str, String),
    /// How much is done.
    Meter {
        done: u32,
        total: u32,
    },
    Signal {
        bars: usize,
        text: String,
    },
    Gap,
}

/// Everything that is on the screen, without colours and positions.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub steps: Vec<Step>,
    pub sign: Option<Sign>,
    pub title: String,
    pub body: Vec<Block>,
    pub keys: Vec<(&'static str, &'static str)>,
    pub map: Option<Vec<Row>>,
    /// Names, addresses and links are hidden.
    pub private: bool,
}

pub struct App {
    /// Images from the build folders.
    built: Vec<Release>,
    own: Option<Ipv4Addr>,
    screen: Screen,
    now: Duration,
    /// When the screen appeared.
    since: Duration,
    /// Why the last input was not accepted, or what just happened.
    notice: Option<String>,
    log: Vec<String>,
    show_log: bool,
    private: bool,
    board: Option<Board>,
    release: Option<Release>,
    network: NetworkChoice,
    ssid: String,
    passphrase: Secret,
    /// Addresses as they were typed
    managers: String,
    /// What the user calls the board on this computer
    label: String,
    tunnel_path: String,
    tunnel: Option<Tunnel>,
    /// The tunnel as the board needs it, with the preshared key.
    config: Option<Secret>,
    /// The user agreed to erase the settings of another service.
    erase_other: bool,
    /// The user chose to erase the settings of another program.
    erase: bool,
    backup: BackupState,
    path: String,
    plan: Option<Plan>,
    progress: Progress,
}

const PASSPHRASE: usize = 63;

impl App {
    /// The state after the start, and what to do first.
    ///
    /// `own`: the tailnet address of this computer, which is proposed as a manager.
    pub fn new(built: Vec<Release>, own: Option<Ipv4Addr>) -> (Self, Vec<Effect>) {
        let app = Self {
            built,
            own,
            screen: Screen::Search { finished: false },
            now: Duration::ZERO,
            since: Duration::ZERO,
            notice: None,
            log: Vec::new(),
            show_log: false,
            private: false,
            board: None,
            release: None,
            network: NetworkChoice::Keep,
            ssid: String::new(),
            passphrase: Secret::with_capacity(PASSPHRASE),
            managers: String::new(),
            label: String::new(),
            tunnel_path: String::new(),
            tunnel: None,
            config: None,
            erase_other: false,
            erase: false,
            backup: BackupState::Open,
            path: String::new(),
            plan: None,
            progress: Progress::default(),
        };
        (app, vec![Effect::Do(Task::Wait { finished: None })])
    }

    /// Hides what identifies the user or the board.
    pub fn hide(&mut self) {
        self.private = true;
    }

    /// `text`, or dots that do not tell its length.
    fn shown(&self, text: &str) -> String {
        if self.private && !text.is_empty() {
            "•".repeat(8)
        } else {
            text.to_owned()
        }
    }

    /// Tunnel address, project name, build and network of a board that is online.
    pub fn installed(&self) -> Option<(Ipv4Addr, &'static str, &str, String)> {
        let Screen::Online { address, .. } = self.screen else {
            return None;
        };
        let release = self.release.as_ref()?;
        let network = self.network_name();
        Some((
            address.into(),
            release.service.project,
            &release.build,
            network,
        ))
    }

    /// The name that the user has given the board for the list of this computer
    pub fn label(&self) -> Option<&str> {
        Some(self.label.trim()).filter(|l| !l.is_empty())
    }

    /// Whether the cable was removed from a board that is set up.
    pub fn unplugged(&self) -> Option<bool> {
        match self.screen {
            Screen::Online { unplugged, .. } => Some(unplugged),
            _ => None,
        }
    }

    pub fn tick(&mut self, now: Duration) {
        self.now = now;
    }

    fn show(&mut self, screen: Screen) {
        self.screen = screen;
        self.since = self.now;
        self.notice = None;
        self.show_log = false;
    }

    fn note(&mut self, line: String) {
        let seconds = self.now.as_secs_f32();
        self.log.push(format!("{seconds:7.1}  {line}"));
        if self.log.len() > LOG_LINES {
            self.log.remove(0);
        }
    }

    // What the board and the answers mean.

    fn settings(&self) -> Settings {
        let (Some(board), Some(release)) = (&self.board, &self.release) else {
            return Settings::Empty;
        };
        release
            .layout(board)
            .map_or(Settings::Empty, |l| board.settings(&l))
    }

    /// The service that has to give up its settings for `release`.
    fn other_service(&self, release: &Release) -> Option<&'static Service> {
        let board = self.board.as_ref()?;
        board.other_service(&release.layout(board)?, release.service)
    }

    fn replaced(&self) -> Option<&'static Service> {
        self.other_service(self.release.as_ref()?)
    }

    /// The network that the chosen service can keep.
    fn stored_network(&self) -> Option<String> {
        // A tunnel without its key and configuration is not worth keeping.
        let complete = !self.has_peer() || self.holds_keys();
        match self.settings() {
            Settings::Portsprout(name) if complete && self.replaced().is_none() => name,
            _ => None,
        }
    }

    fn holds_keys(&self) -> bool {
        let layout = |b: &Board| self.release.as_ref()?.layout(b);
        let board = self.board.as_ref();
        board.is_some_and(|b| layout(b).is_some_and(|l| b.holds_keys(&l)))
    }

    /// The board gets a tunnel instead of a login.
    fn has_peer(&self) -> bool {
        let service = self.release.as_ref().map(|r| r.service.access);
        service == Some(Access::Peer)
    }

    fn erases(&self) -> bool {
        self.erase
            || self.erase_other && self.replaced().is_some()
            || self.network == NetworkChoice::StartOver && self.stored_network().is_some()
    }

    /// The plan that follows from the answers and the current selection.
    fn preview(&self) -> Option<Plan> {
        let (release, erase) = match self.screen {
            Screen::Firmware { at } => {
                let release = self.built(at);
                let other = release.and_then(|r| self.other_service(r));
                (release, other.is_some())
            }
            Screen::OtherService { at } => (self.release.as_ref(), at == 1),
            Screen::Network { at } => {
                let choice = self.network_choices()[at].0;
                (self.release.as_ref(), choice == NetworkChoice::StartOver)
            }
            Screen::OldSettings { at } => (self.release.as_ref(), at == 1),
            _ => (self.release.as_ref(), self.erases()),
        };
        Plan::new(self.board.as_ref()?, release?, erase).ok()
    }

    /// The image for an entry of the list of services.
    fn built(&self, at: usize) -> Option<&Release> {
        let service = SERVICES.get(at)?;
        self.built.iter().find(|r| r.service == service)
    }

    /// A WireGuard board only forgets its network together with its key.
    fn network_choices(&self) -> Vec<(NetworkChoice, [&'static str; 3])> {
        if self.has_peer() {
            return vec![
                (
                    NetworkChoice::Keep,
                    ["Keep", "", "It keeps its key and its tunnel."],
                ),
                (
                    NetworkChoice::StartOver,
                    [
                        "Start over",
                        "Erases all settings on the board.",
                        "The peer needs its new public key.",
                    ],
                ),
            ];
        }
        vec![
            (
                NetworkChoice::Keep,
                ["Keep", "", "The tailnet sees the same device."],
            ),
            (
                NetworkChoice::New,
                [
                    "Change",
                    "Replaces the stored network.",
                    "The tailnet sees the same device.",
                ],
            ),
            (
                NetworkChoice::StartOver,
                [
                    "Start over",
                    "Erases all settings on the board.",
                    "The board joins the tailnet as a new device.",
                ],
            ),
        ]
    }

    fn keeps_network(&self) -> bool {
        self.network == NetworkChoice::Keep && self.stored_network().is_some()
    }

    fn network_name(&self) -> String {
        if self.keeps_network() {
            self.stored_network().unwrap_or_default()
        } else {
            self.ssid.clone()
        }
    }

    // The order of the questions. Esc goes the same way back.

    fn questions(&self) -> Vec<Question> {
        let mut q = vec![Question::Firmware];
        let replaced = self.replaced().is_some();
        if replaced {
            q.push(Question::OtherService);
        }
        if self.stored_network().is_some() {
            q.push(Question::Network);
        }
        if !self.keeps_network() {
            if self.has_peer() {
                q.push(Question::Tunnel);
            }
            q.push(Question::WiFi);
        }
        if !replaced && matches!(self.settings(), Settings::Other | Settings::Unreadable) {
            q.push(Question::OldSettings);
        }
        let blank = self.board.as_ref().is_none_or(Board::is_blank);
        if !matches!(self.backup, BackupState::Saved(_)) && !blank {
            q.push(Question::Backup);
        }
        q
    }

    fn after(&mut self, question: Question) {
        let list = self.questions();
        let next = list.iter().position(|q| *q == question).map(|i| i + 1);
        match next.and_then(|i| list.get(i)) {
            Some(q) => self.ask(*q),
            None => self.review(),
        }
    }

    fn before(&mut self, question: Option<Question>) {
        let list = self.questions();
        let at = question
            .and_then(|q| list.iter().position(|p| *p == q))
            .unwrap_or(list.len());
        self.ask(list[at.saturating_sub(1)]);
    }

    fn ask(&mut self, question: Question) {
        let screen = match question {
            Question::Firmware => {
                let chosen = |r: &Release| {
                    let at = SERVICES.iter().position(|s| s == r.service);
                    at.filter(|&i| self.built(i).is_some_and(|b| b.build == r.build))
                        .unwrap_or(SERVICES.len())
                };
                Screen::Firmware {
                    at: self.release.as_ref().map_or(0, chosen),
                }
            }
            Question::OtherService => Screen::OtherService {
                at: usize::from(self.erase_other),
            },
            Question::Network => {
                let list = self.network_choices();
                let at = list.iter().position(|c| c.0 == self.network);
                Screen::Network {
                    at: at.unwrap_or(0),
                }
            }
            Question::Tunnel => Screen::TunnelFile { installed: false },
            Question::WiFi => Screen::WiFi {
                at: 0,
                installed: false,
            },
            Question::OldSettings => Screen::OldSettings {
                at: usize::from(self.erase),
            },
            Question::Backup => {
                let ours = matches!(
                    self.board.as_ref().map(|b| &b.program),
                    Some(Program::Portsprout { .. })
                );
                let ours = ours && self.replaced().is_none();
                let skip = ours || self.backup == BackupState::Skipped;
                Screen::Backup {
                    at: usize::from(skip),
                }
            }
        };
        self.show(screen);
    }

    fn review(&mut self) {
        let (Some(board), Some(release)) = (&self.board, &self.release) else {
            return;
        };
        match Plan::new(board, release, self.erases()) {
            Ok(plan) => {
                self.plan = Some(plan);
                self.progress = Progress::default();
                self.show(Screen::Review);
            }
            Err(e) => self.notice = Some(image_error(e)),
        }
    }

    fn search(&mut self, finished: bool) -> Vec<Effect> {
        let done = self.board.take().filter(|_| finished).map(|b| b.port);
        self.plan = None;
        self.progress = Progress::default();
        self.network = NetworkChoice::Keep;
        self.ssid.clear();
        self.passphrase = Secret::with_capacity(PASSPHRASE);
        self.managers.clear();
        self.label.clear();
        self.tunnel_path.clear();
        self.tunnel = None;
        self.config = None;
        self.erase_other = false;
        self.erase = false;
        self.backup = BackupState::Open;
        self.show(Screen::Search { finished });
        vec![Effect::Do(Task::Wait { finished: done })]
    }

    fn open(&mut self, port: Port) -> Vec<Effect> {
        self.note("Connecting to the board".into());
        self.show(Screen::Reading);
        vec![Effect::Do(Task::Open(port))]
    }

    fn write(&mut self, again: bool) -> Vec<Effect> {
        let (Some(plan), Some(board)) = (self.plan.clone(), &self.board) else {
            return Vec::new();
        };
        let task = if again {
            Task::Rewrite {
                plan,
                port: board.port.clone(),
                mac: board.chip.mac.clone(),
            }
        } else {
            Task::Write(plan)
        };
        self.note("Writing".into());
        self.progress = Progress::default();
        self.show(Screen::Writing { asking: false });
        vec![Effect::Do(task)]
    }

    fn start(&mut self) -> Vec<Effect> {
        let Some(port) = self.board.as_ref().map(|b| b.port.clone()) else {
            return Vec::new();
        };
        let installed = matches!(self.screen, Screen::WiFi { .. });
        let new = installed || !self.keeps_network();
        let network = new.then(|| Network {
            ssid: self.ssid.clone(),
            passphrase: std::mem::replace(&mut self.passphrase, Secret::with_capacity(PASSPHRASE)),
            managers: self.managers().unwrap_or_default(),
            config: self.config.take(),
        });
        let greeting = self.plan.as_ref().map_or("", |p| p.service.greeting);
        if installed {
            self.network = NetworkChoice::New;
        }
        self.note("Starting the board".into());
        self.show(Screen::Starting { report: None });
        vec![Effect::Do(Task::Start {
            port,
            greeting,
            network,
        })]
    }

    // Input.

    pub fn key(&mut self, key: Key) -> Vec<Effect> {
        let key = match key {
            Key::Interrupt if !matches!(self.screen, Screen::Writing { .. }) => {
                return vec![Effect::Quit];
            }
            Key::Interrupt => match self.screen {
                Screen::Writing { asking: true } => Key::Char('s'),
                _ => Key::Esc,
            },
            key => key,
        };
        if self.show_log {
            if matches!(key, Key::Esc | Key::Char('l')) {
                self.show_log = false;
            }
            return Vec::new();
        }
        self.notice = None;
        if let Some(text) = self.typing() {
            match key {
                Key::Char(c) => {
                    if !self.type_in(text, c.encode_utf8(&mut [0; 4]).as_bytes()) {
                        self.notice = Some("The field is full.".into());
                    }
                    return Vec::new();
                }
                Key::Paste(s) => {
                    let line = s.bytes().split(|b| b"\r\n".contains(b)).next();
                    if !self.type_in(text, line.unwrap_or_default()) {
                        self.notice = Some("The pasted text does not fit.".into());
                    }
                    return Vec::new();
                }
                Key::Backspace | Key::Clear => {
                    self.erase_in(text, matches!(key, Key::Clear));
                    return Vec::new();
                }
                _ => {}
            }
        }
        match key {
            Key::Enter => self.enter(),
            Key::Esc => self.back(),
            Key::Up => self.step(-1),
            Key::Down => self.step(1),
            Key::Char(c) => self.letter(c),
            _ => Vec::new(),
        }
    }

    fn typing(&self) -> Option<Field> {
        match self.screen {
            Screen::ImageFile { .. } | Screen::BackupFile => Some(Field::Path),
            Screen::TunnelFile { .. } => Some(Field::Tunnel),
            Screen::WiFi { at: 0, .. } => Some(Field::Name),
            Screen::WiFi { at: 1, .. } => Some(Field::Passphrase),
            Screen::WiFi { .. } => Some(Field::Managers),
            _ => None,
        }
    }

    fn type_in(&mut self, field: Field, bytes: &[u8]) -> bool {
        let Ok(text) = std::str::from_utf8(bytes) else {
            return false;
        };
        let (value, room) = match field {
            Field::Passphrase => return self.passphrase.extend(bytes),
            Field::Name => (&mut self.ssid, 32),
            Field::Managers => (&mut self.managers, 80),
            Field::Path => (&mut self.path, 1024),
            Field::Tunnel => (&mut self.tunnel_path, 1024),
        };
        let fits = value.len() + text.len() <= room && !text.contains(char::is_control);
        if fits {
            value.push_str(text);
        }
        fits
    }

    fn erase_in(&mut self, field: Field, all: bool) {
        if field == Field::Passphrase {
            let kept = std::str::from_utf8(self.passphrase.bytes())
                .ok()
                .and_then(|s| s.char_indices().next_back())
                .map_or(0, |(i, _)| i);
            self.passphrase.truncate(if all { 0 } else { kept });
            return;
        }
        let value = match field {
            Field::Name => &mut self.ssid,
            Field::Managers => &mut self.managers,
            Field::Tunnel => &mut self.tunnel_path,
            _ => &mut self.path,
        };
        if all {
            value.clear();
        } else {
            value.pop();
        }
    }

    /// The selected entry of a list or field, and how many there are
    fn place(&mut self) -> Option<(&mut usize, usize)> {
        let networks = self.network_choices().len();
        Some(match &mut self.screen {
            Screen::Ports { list, at } => (at, list.len()),
            Screen::Firmware { at } => (at, SERVICES.len() + 1),
            Screen::Network { at } => (at, networks),
            Screen::WiFi { at, .. } => (at, 3),
            Screen::OtherService { at } | Screen::OldSettings { at } | Screen::Backup { at } => {
                (at, 2)
            }
            _ => return None,
        })
    }

    fn step(&mut self, by: isize) -> Vec<Effect> {
        if let Some((at, count)) = self.place() {
            *at = at.saturating_add_signed(by).min(count - 1);
        }
        Vec::new()
    }

    fn letter(&mut self, c: char) -> Vec<Effect> {
        match (&mut self.screen, c) {
            (_, 'p') => {
                self.private = !self.private;
                Vec::new()
            }
            // The board is busy. Escape asks or stops.
            (Screen::Writing { .. } | Screen::Saving { .. }, 'q') => Vec::new(),
            (_, 'q') => vec![Effect::Quit],
            (
                Screen::Writing {
                    asking: asking @ true,
                },
                's',
            ) => {
                *asking = false;
                self.notice = Some("Stopping after this block.".into());
                vec![Effect::Stop]
            }
            (Screen::Login { url }, 'o') => vec![Effect::Browse(url.clone())],
            (Screen::Login { url }, 'c') => vec![Effect::Copy(url.clone())],
            (Screen::PublicKey { key }, 'c') => vec![Effect::CopyKey(base64(key))],
            (Screen::Online { .. }, 'n') => self.search(true),
            (
                Screen::Starting {
                    report: Some(Report::WifiDown(_)),
                },
                'w',
            ) => {
                self.enter_again(1);
                Vec::new()
            }
            (Screen::Trouble(_), 'l') => {
                self.show_log = true;
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    /// Asks a board that runs already for its network, from the field `at`.
    fn enter_again(&mut self, at: usize) {
        let installed = true;
        self.show(if self.has_peer() {
            Screen::TunnelFile { installed }
        } else {
            Screen::WiFi { at, installed }
        });
    }

    fn back(&mut self) -> Vec<Effect> {
        match self.screen {
            Screen::Search { .. }
            | Screen::Ports { .. }
            | Screen::Reading
            | Screen::Firmware { .. }
            | Screen::Starting { .. }
            | Screen::Login { .. }
            | Screen::PublicKey { .. }
            | Screen::Online { .. }
            | Screen::Trouble(_) => {}
            Screen::TunnelFile { installed: true }
            | Screen::WiFi {
                installed: true, ..
            } => return vec![Effect::Quit],
            Screen::ImageFile { service } => {
                let at = SERVICES.iter().position(|s| Some(s) == service);
                self.show(Screen::Firmware {
                    at: at.unwrap_or(SERVICES.len()),
                });
            }
            Screen::OtherService { .. } => self.before(Some(Question::OtherService)),
            Screen::TunnelFile { .. } => self.before(Some(Question::Tunnel)),
            Screen::Network { .. } => self.before(Some(Question::Network)),
            Screen::WiFi { .. } => self.before(Some(Question::WiFi)),
            Screen::OldSettings { .. } => self.before(Some(Question::OldSettings)),
            Screen::Backup { .. } => self.before(Some(Question::Backup)),
            Screen::BackupFile => self.ask(Question::Backup),
            Screen::Review => self.before(None),
            Screen::Saving { .. } => return vec![Effect::Stop],
            Screen::Writing { asking } => {
                let asking = !asking && self.can_stop();
                self.screen = Screen::Writing { asking };
            }
        }
        Vec::new()
    }

    fn enter(&mut self) -> Vec<Effect> {
        match &self.screen {
            Screen::Ports { list, at } => {
                let port = list[*at].clone();
                return self.open(port);
            }
            Screen::Firmware { at } => match self.built(*at).cloned() {
                Some(release) => self.choose_image(release),
                None => {
                    let service = SERVICES.get(*at);
                    self.path.clear();
                    self.show(Screen::ImageFile { service });
                }
            },
            Screen::ImageFile { service } => match files::load(&files::expand(&self.path)) {
                Ok(release) => match service {
                    Some(wanted) if *wanted != release.service => {
                        let (is, not) = (release.service.name, wanted.name);
                        self.notice = Some(format!("This image is for {is}, not for {not}."));
                    }
                    _ => self.choose_image(release),
                },
                Err(e) => self.notice = Some(load_error(e)),
            },
            Screen::OtherService { at: 0 } => self.ask(Question::Firmware),
            Screen::OtherService { .. } => {
                self.erase_other = true;
                self.after(Question::OtherService);
            }
            Screen::TunnelFile { installed } => {
                let installed = *installed;
                let read = files::load_tunnel(&files::expand(&self.tunnel_path));
                self.tunnel_read(read, installed);
            }
            Screen::Network { at } => {
                self.network = self.network_choices()[*at].0;
                self.after(Question::Network);
            }
            Screen::WiFi { at, installed } => return self.wifi_entered(*at, *installed),
            Screen::OldSettings { at } => {
                self.erase = *at == 1;
                self.after(Question::OldSettings);
            }
            Screen::Backup { at: 0 } => {
                self.path = files::free_backup();
                self.show(Screen::BackupFile);
            }
            Screen::Backup { .. } => {
                self.backup = BackupState::Skipped;
                self.after(Question::Backup);
            }
            Screen::BackupFile => {
                let path = files::expand(&self.path);
                if let Some(problem) = backup_problem(&path) {
                    self.notice = Some(problem);
                } else if let Some(board) = &self.board {
                    let size = board.chip.flash;
                    self.note("Saving a backup".into());
                    self.show(Screen::Saving { bytes: 0 });
                    return vec![Effect::Do(Task::Backup { path, size })];
                }
            }
            Screen::Review => return self.write(false),
            Screen::Trouble(t) => {
                return match t.again {
                    Again::Search => self.search(true),
                    Again::Write => self.write(true),
                    Again::Open => match self.board.take().map(|b| b.port) {
                        Some(port) => self.open(port),
                        None => self.search(false),
                    },
                    Again::BackupFile => {
                        self.show(Screen::BackupFile);
                        Vec::new()
                    }
                    Again::WiFi => {
                        self.enter_again(0);
                        Vec::new()
                    }
                };
            }
            _ => {}
        }
        Vec::new()
    }

    fn tunnel_read(&mut self, read: Result<(Secret, Tunnel), TunnelError>, installed: bool) {
        match read {
            Ok((config, tunnel)) => {
                (self.config, self.tunnel) = (Some(config), Some(tunnel));
                if installed {
                    let at = usize::from(!self.ssid.is_empty());
                    self.show(Screen::WiFi { at, installed });
                } else {
                    self.after(Question::Tunnel);
                }
            }
            Err(e) => self.notice = Some(tunnel_error(e)),
        }
    }

    fn choose_image(&mut self, release: Release) {
        let Some(board) = &self.board else { return };
        let erase = self.other_service(&release).is_some();
        match Plan::new(board, &release, erase) {
            Ok(_) => {
                if self.release.as_ref().map(|r| r.service) != Some(release.service) {
                    self.erase_other = false;
                    (self.config, self.tunnel) = (None, None);
                    // Its addresses belong to the network of one service.
                    self.managers.clear();
                }
                self.release = Some(release);
                self.after(Question::Firmware);
            }
            Err(e) => self.notice = Some(image_error(e)),
        }
    }

    fn wifi_entered(&mut self, at: usize, installed: bool) -> Vec<Effect> {
        let problem = |at| match at {
            0 if self.ssid.is_empty() => Some("Enter the name of the network."),
            1 if self.passphrase.len() < 8 => Some("The passphrase has at least 8 characters."),
            2 => self.managers().err(),
            _ => None,
        };
        // Report the first problem up to this field, wherever it is.
        let wrong = (0..=at).find_map(|i| problem(i).map(|p| (i, p)));
        if let Some((i, problem)) = wrong {
            self.show(Screen::WiFi { at: i, installed });
            self.notice = Some(problem.into());
        } else if at < 2 {
            if at == 1 && self.managers.is_empty() && !self.has_peer() {
                self.managers = self.own.map_or_else(String::new, |a| a.to_string());
            }
            self.show(Screen::WiFi {
                at: at + 1,
                installed,
            });
        } else if installed {
            return self.start();
        } else {
            self.after(Question::WiFi);
        }
        Vec::new()
    }

    /// Who may manage the board, or nobody.
    fn managers(&self) -> Result<Vec<Ipv4Addr>, &'static str> {
        let list = remote::addresses(&self.managers)
            .ok_or("Enter up to four IPv4 addresses with commas between them.")?;
        let (valid, problem) = match &self.tunnel {
            Some(t) => (
                list.iter().all(|a| t.allows(*a)),
                "An address is not in AllowedIPs of the file.",
            ),
            None => (
                list.iter().all(|a| remote::in_tailnet(*a)),
                "This is not a tailnet address. `tailscale ip -4` prints it.",
            ),
        };
        valid.then_some(list).ok_or(problem)
    }

    /// What came of [`Effect::Browse`], [`Effect::Copy`] or [`Effect::CopyKey`].
    pub fn outcome(&mut self, text: &str) {
        if matches!(self.screen, Screen::Login { .. } | Screen::PublicKey { .. }) {
            self.notice = Some(text.into());
        }
    }

    // News from the board.

    pub fn news(&mut self, news: News) -> Vec<Effect> {
        match (news, &mut self.screen) {
            (News::Log(line), _) => self.note(line),
            (News::Ports(list), Screen::Search { .. } | Screen::Ports { .. }) => match &list[..] {
                [] => {
                    if matches!(self.screen, Screen::Ports { .. }) {
                        self.show(Screen::Search { finished: false });
                    }
                }
                [one] => return self.open(one.clone()),
                _ => self.show(Screen::Ports { list, at: 0 }),
            },
            (News::Opened(Ok(board)), Screen::Reading) => {
                self.note(format!(
                    "Found an ESP32-C3 with {} MB flash",
                    board.chip.flash >> 20
                ));
                self.board = Some(board);
                self.ask(Question::Firmware);
            }
            (News::Opened(Err(fault)), Screen::Reading) => {
                self.trouble(&fault, Again::Search);
            }
            (News::Saved(n), Screen::Saving { bytes }) => *bytes = n,
            (News::BackedUp(Ok(())), Screen::Saving { .. }) => {
                self.backup = BackupState::Saved(self.path.clone());
                self.review();
            }
            (News::BackedUp(Err(Fault::Stopped)), Screen::Saving { .. }) => {
                self.ask(Question::Backup);
            }
            (News::BackedUp(Err(fault)), Screen::Saving { .. }) => {
                let again = match fault {
                    Fault::File(_) => Again::BackupFile,
                    _ => Again::Open,
                };
                self.trouble(&fault, again);
            }
            (News::Written(n), Screen::Writing { .. }) => {
                self.progress.done = n;
                if !self.can_stop() {
                    self.notice = None;
                    self.screen = Screen::Writing { asking: false };
                }
            }
            (News::Finished(Ok(())), Screen::Writing { .. }) => return self.start(),
            (News::Finished(Err(fault)), Screen::Writing { .. }) => {
                self.progress.failed = fault != Fault::Stopped;
                self.trouble(&fault, Again::Write);
            }
            (News::Heard(report), _) => return self.heard(report),
            (News::Unplugged, Screen::Online { unplugged, .. }) => *unplugged = true,
            _ => {}
        }
        Vec::new()
    }

    fn heard(&mut self, report: Report) -> Vec<Effect> {
        if !matches!(
            self.screen,
            Screen::Starting { .. }
                | Screen::Login { .. }
                | Screen::PublicKey { .. }
                | Screen::Online { .. }
        ) {
            return Vec::new();
        }
        let greeting = self.plan.as_ref().map_or("", |p| p.service.greeting);
        match report {
            Report::Ready { greeting: g } if g != greeting => {
                self.show(Screen::Trouble(Trouble {
                    title: "The board runs a version that this tool does not know.".into(),
                    steps: Vec::new(),
                    note: "Build the firmware and this tool from the same revision.".into(),
                    again: Again::Search,
                }));
            }
            Report::Ready { .. } if self.keeps_network() => {
                self.enter_again(0);
                self.notice = Some("The board has no stored network after all.".into());
            }
            Report::NeedsConfiguration if self.has_peer() => {
                self.enter_again(0);
                self.notice = Some("The board has no tunnel yet.".into());
            }
            Report::PublicKey(key) => {
                // The peer of a board that keeps its key probably answers at once.
                let patient = self.keeps_network() && self.now - self.since < SILENT_AFTER;
                let connecting = matches!(
                    self.screen,
                    Screen::Starting {
                        report: Some(Report::Connecting)
                    }
                );
                let other = matches!(self.screen, Screen::PublicKey { key: k } if k != key);
                if connecting && !patient || other {
                    self.show(Screen::PublicKey { key });
                }
            }
            Report::Failed => {
                // The board reports this until it restarts for a new network.
                if !matches!(self.screen, Screen::Starting { report: None })
                    || self.now - self.since > Duration::from_secs(3)
                {
                    let (title, step) = if self.has_peer() {
                        (
                            "The board could not store or use its settings.",
                            "Press Enter to give it the tunnel and the network again.",
                        )
                    } else {
                        (
                            "The board could not start its network.",
                            "Press Enter to give it the network again.",
                        )
                    };
                    self.show(Screen::Trouble(Trouble {
                        title: title.into(),
                        steps: vec![step.into()],
                        note: "The firmware is installed.".into(),
                        again: Again::WiFi,
                    }));
                }
            }
            Report::Login(url) => self.show(Screen::Login { url }),
            Report::Online { address, signal } if address != [0; 4] => {
                self.progress.started = true;
                let unplugged = false;
                let screen = Screen::Online {
                    address,
                    signal,
                    unplugged,
                };
                match self.screen {
                    Screen::Online { .. } => self.screen = screen,
                    _ => self.show(screen),
                }
            }
            // The board sends the link once. It stays valid while the board waits.
            Report::NeedsLogin | Report::Waiting | Report::WifiDown(_)
                if matches!(self.screen, Screen::Login { .. }) => {}
            // The key has to stay readable until the peer has it.
            Report::Connecting | Report::Waiting | Report::WifiDown(_)
                if matches!(self.screen, Screen::PublicKey { .. }) => {}
            report => {
                self.progress.started |= !matches!(report, Report::Ready { .. });
                let known = match &self.screen {
                    Screen::Starting { report } => report.as_ref(),
                    _ => None,
                };
                // The reason is more useful than "waiting", which follows it.
                let reason = matches!(known, Some(Report::WifiDown(_)));
                if reason && report == Report::Waiting || known == Some(&report) {
                    return Vec::new();
                }
                self.note(match &report {
                    Report::WifiDown(reason) => format!("Wi-Fi down, reason {reason}"),
                    other => format!("The board reports {other:?}"),
                });
                self.show(Screen::Starting {
                    report: Some(report),
                });
            }
        }
        Vec::new()
    }

    fn trouble(&mut self, fault: &Fault, again: Again) {
        self.note(format!("Stopped: {fault:?}"));
        let slot = self.plan.as_ref().map_or(0, |p| p.target);
        let retry = match again {
            Again::Write => format!("Press Enter to write slot {} again.", ["A", "B"][slot]),
            _ => "Press Enter to try again.".to_owned(),
        };
        let at = self.written() / 1024;
        let cable = || {
            vec![
                "Check that the cable sits firmly.".to_owned(),
                "Hold BOOT, press RESET, release BOOT.".to_owned(),
                retry.clone(),
            ]
        };
        let (title, steps) = match fault {
            Fault::NoAnswer => ("The board does not answer.".into(), cable()),
            Fault::Lost if again == Again::Write && at > 0 => {
                (format!("The board stopped answering at {at} KB."), cable())
            }
            Fault::Lost => ("The board stopped answering.".into(), cable()),
            Fault::Stopped => (format!("Writing stopped at {at} KB."), vec![retry]),
            Fault::Busy => (
                "Another program uses the port.".into(),
                vec!["Close the serial monitor that uses it.".into(), retry],
            ),
            Fault::Denied => (
                "This user may not open the port.".into(),
                vec![
                    "Join the group that owns it, often dialout or uucp.".into(),
                    "Log in again and start this tool.".into(),
                ],
            ),
            Fault::OtherChip(name) => (
                format!("This is an {name}."),
                vec!["Connect a board with an ESP32-C3.".into(), retry],
            ),
            Fault::Locked => (
                "This board accepts only signed or encrypted programs.".into(),
                vec!["Connect another board.".into(), retry],
            ),
            Fault::Mismatch => (
                "The flash does not hold what was written.".into(),
                vec![retry, "If this repeats, use another board.".into()],
            ),
            Fault::OtherBoard => (
                "This is a different board.".into(),
                vec!["Connect the first board again.".into(), retry],
            ),
            Fault::File(_) => (
                "The backup could not be saved.".into(),
                vec!["Press Enter to choose another place.".into()],
            ),
        };
        let note = match (again, fault) {
            (_, Fault::File(reason)) => sentence(reason),
            (Again::Write, _) => self.consequence(),
            _ => "Nothing on the board was changed.".into(),
        };
        self.show(Screen::Trouble(Trouble {
            title,
            steps,
            note,
            again,
        }));
    }

    /// What the board does if it is left like this.
    fn consequence(&self) -> String {
        let Some(plan) = &self.plan else {
            return String::new();
        };
        let done = self.progress.done;
        let start = if plan.previous_starts(done) {
            "The previous version still starts."
        } else {
            "It may not start until this is done."
        };
        let settings = if plan.settings_intact(done) {
            "Settings are intact."
        } else {
            "The settings are erased."
        };
        format!("{start} {settings}")
    }

    /// The slot is not complete yet. See `work::install`.
    fn can_stop(&self) -> bool {
        let steps = self.plan.as_ref().map(|p| &p.steps[self.progress.done..]);
        let next = steps.and_then(|s| s.first());
        next.is_some_and(|s| matches!(s.area, flash::Area::Slot(_)))
    }

    fn written(&self) -> u32 {
        self.plan
            .as_ref()
            .map_or(0, |p| p.written(self.progress.done))
    }

    // Output.

    pub fn view(&self) -> View {
        let mut view = View {
            steps: self.steps(),
            sign: None,
            title: String::new(),
            body: Vec::new(),
            keys: vec![("q", "quit")],
            map: self.map(),
            private: self.private,
        };
        if self.show_log {
            view.title = "Log".into();
            view.body = self
                .log
                .iter()
                .rev()
                .take(6)
                .rev()
                .map(|l| Block::Muted(l.clone()))
                .collect();
            view.keys = vec![("Esc", "back")];
            return view;
        }
        self.describe(&mut view);
        if self.typing().is_none() {
            // The way out stays last.
            let at = view.keys.len() - usize::from(view.keys.last().is_some_and(|k| k.0 == "q"));
            view.keys.insert(at, ("p", "privacy"));
        }
        view
    }

    fn describe(&self, v: &mut View) {
        let text = |s: &str| Block::Text(s.into());
        let muted = |s: &str| Block::Muted(s.into());
        let choice = |name: &str, a: &str, b: &str| Choice {
            name: name.into(),
            lines: [a.into(), b.into()],
        };
        let choose = [("Enter", "choose"), ("↑↓", "move")];
        let notice = |default: &str| match &self.notice {
            Some(n) => Block::Text(n.clone()),
            None => Block::Muted(default.into()),
        };
        match &self.screen {
            Screen::Search { finished } => {
                if *finished {
                    v.title = "Connect the next board.".into();
                    v.body = vec![text("You can remove this one.")];
                } else {
                    v.title = "Connect a board.".into();
                    v.body = vec![text("Use a USB cable that carries data.")];
                }
                if self.now - self.since >= HELP_AFTER {
                    let help = "Not found? Hold BOOT, press RESET, release BOOT.";
                    v.body.extend([Block::Gap, muted(help)]);
                }
            }
            Screen::Ports { list, at } => {
                v.title = "Which board?".into();
                let list = list.iter().enumerate().map(|(i, p)| Choice {
                    name: format!("Board {}", i + 1),
                    lines: [
                        self.shown(&p.path),
                        self.shown(p.serial.as_deref().unwrap_or_default()),
                    ],
                });
                v.body = vec![Block::Choices {
                    list: list.collect(),
                    at: *at,
                }];
                v.keys.splice(0..0, choose);
            }
            Screen::Reading => {
                v.title = "Reading the board.".into();
                v.body = vec![muted(
                    "Its program pauses until you quit or write a new one.",
                )];
            }
            Screen::Firmware { at } => {
                v.title = "How do you want to reach the board?".into();
                let mut list: Vec<_> = SERVICES
                    .iter()
                    .enumerate()
                    .map(|(i, s)| match self.built(i) {
                        Some(_) => choice(s.name, s.summary[0], s.summary[1]),
                        None => choice(s.name, "Not built here.", "You can choose an image file."),
                    })
                    .collect();
                list.push(choice("Image file", "Any image on this computer.", ""));
                v.body = vec![Block::Choices { list, at: *at }, Block::Gap];
                let board = self.board.as_ref().map_or(String::new(), describe);
                v.body.push(notice(&board));
                v.keys.splice(0..0, choose);
            }
            Screen::ImageFile { service } => {
                v.title = match service {
                    Some(s) => format!("Which {} image should the board run?", s.name),
                    None => "Which image should the board run?".into(),
                };
                v.body = vec![
                    Block::Fields {
                        list: vec![("File", self.path.clone())],
                        at: 0,
                    },
                    Block::Gap,
                    notice("The application image in a build folder of the firmware."),
                ];
                v.keys = vec![("Enter", "check"), ("Esc", "back")];
            }
            Screen::OtherService { at } => {
                let other = self.replaced().map_or("", |s| s.name);
                let new = self.release.as_ref().map_or("", |r| r.service.name);
                v.title = format!("The board is set up for {other}.");
                let keep = format!("Go back and choose {other} to update it.");
                v.body = vec![
                    Block::Choices {
                        list: vec![
                            choice("Keep", "Nothing is erased.", &keep),
                            choice(
                                "Erase",
                                "Deletes its network, keys and identity.",
                                "Only a backup can bring them back.",
                            ),
                        ],
                        at: *at,
                    },
                    Block::Gap,
                    Block::Muted(format!(
                        "{new} cannot use these settings. Before anything is erased you can save a backup."
                    )),
                ];
                v.keys = vec![choose[0], choose[1], ("Esc", "back")];
            }
            Screen::Network { at } => {
                let keep = format!(
                    "Stays on {}.",
                    self.shown(&self.stored_network().unwrap_or_default())
                );
                v.title = "Which network should the board use?".into();
                let list = self
                    .network_choices()
                    .into_iter()
                    .map(|(what, [name, a, b])| {
                        let kept = what == NetworkChoice::Keep;
                        choice(name, if kept { &keep } else { a }, b)
                    });
                v.body = vec![Block::Choices {
                    list: list.collect(),
                    at: *at,
                }];
                v.keys = vec![choose[0], choose[1], ("Esc", "back")];
            }
            Screen::TunnelFile { installed } => {
                v.title = "Which tunnel should the board use?".into();
                let help = if *installed {
                    "The board starts over for this and gets a new public key."
                } else {
                    "A wg-quick file with PresharedKey and without PrivateKey."
                };
                v.body = vec![
                    Block::Fields {
                        list: vec![("File", self.tunnel_path.clone())],
                        at: 0,
                    },
                    Block::Gap,
                    notice(help),
                ];
                let out = if *installed { "quit" } else { "back" };
                v.keys = vec![("Enter", "check"), ("Esc", out)];
            }
            Screen::WiFi { at, installed } => {
                v.title = "Which Wi-Fi should the board use?".into();
                let help = [
                    "2.4 GHz with WPA2. Capital letters matter.",
                    "The board stores it unencrypted in its flash.",
                    if self.has_peer() {
                        "Optional. Tunnel addresses of up to four computers that may manage the board over the network. Put commas between them."
                    } else {
                        "Optional. Tailnet addresses of up to four computers that may manage the board over the network. Put commas between them."
                    },
                ];
                v.body = vec![
                    Block::Fields {
                        list: vec![
                            ("Name", self.shown(&self.ssid)),
                            ("Passphrase", "•".repeat(self.passphrase_length())),
                            ("Managed by", self.shown(&self.managers)),
                        ],
                        at: *at,
                    },
                    Block::Gap,
                    notice(help[*at]),
                ];
                let out = if *installed { "quit" } else { "back" };
                v.keys = vec![("Enter", "next"), ("↑↓", "move"), ("Esc", out)];
            }
            Screen::OldSettings { at } => {
                let readable = self.settings() == Settings::Other;
                let (title, keep) = if readable {
                    (
                        "Another program left settings on the board.",
                        "They stay next to the new ones.",
                    )
                } else {
                    (
                        "The settings on the board are not readable.",
                        "The new program may not start with them.",
                    )
                };
                v.title = title.into();
                v.body = vec![Block::Choices {
                    list: vec![
                        choice("Keep", "Nothing is erased.", keep),
                        choice(
                            "Erase",
                            "Clears the settings area.",
                            "Portsprout starts with a clean one.",
                        ),
                    ],
                    at: *at,
                }];
                v.keys = vec![choose[0], choose[1], ("Esc", "back")];
            }
            Screen::Backup { at } => {
                let stays = self.preview().is_some_and(|p| p.keeps_previous);
                let replaced = self.replaced();
                let lost = replaced.map(|s| format!("The identity of {} is lost.", s.name));
                let skip = match &lost {
                    Some(lost) => lost,
                    None if stays => "The previous version stays in its slot.",
                    None => "Its program cannot be restored later.",
                };
                let content = if self.holds_keys() {
                    "It contains keys. Only you can read it."
                } else {
                    "Only you can read it. It can hold secrets."
                };
                v.title = "Save a backup of the flash first?".into();
                v.body = vec![Block::Choices {
                    list: vec![
                        choice("Save", "Copies the whole flash to a file.", content),
                        choice("Skip", skip, ""),
                    ],
                    at: *at,
                }];
                v.keys = vec![choose[0], choose[1], ("Esc", "back")];
            }
            Screen::BackupFile => {
                v.title = "Where should the backup go?".into();
                v.body = vec![
                    Block::Fields {
                        list: vec![("File", self.path.clone())],
                        at: 0,
                    },
                    Block::Gap,
                    notice(if self.holds_keys() {
                        "It contains keys. Do not share it."
                    } else {
                        "It can hold passwords and keys. Do not share it."
                    }),
                ];
                v.keys = vec![("Enter", "save"), ("Esc", "back")];
            }
            Screen::Saving { bytes } => {
                let total = self.board.as_ref().map_or(0, |b| b.chip.flash);
                v.title = "Saving the backup.".into();
                v.body = vec![
                    text("Keep the cable connected."),
                    Block::Gap,
                    Block::Meter {
                        done: *bytes,
                        total,
                    },
                    Block::Muted(self.pace(*bytes, total)),
                ];
                v.keys = vec![("Esc", "stop")];
            }
            Screen::Review => self.describe_review(v),
            Screen::Writing { asking } => self.describe_writing(v, *asking),
            Screen::Starting { report } => self.describe_start(v, report.as_ref()),
            Screen::Login { url } => {
                v.title = "Add the board to your Tailscale network.".into();
                let who = "Whoever opens this link decides which network the board joins.";
                v.body = vec![Block::Link(self.shown(&url.0)), Block::Gap, notice(who)];
                v.keys = vec![("o", "open in the browser"), ("c", "copy"), ("q", "quit")];
            }
            Screen::PublicKey { key } => {
                v.body = vec![Block::Key("PublicKey", self.shown(&base64(key)))];
                let help = if let Some(t) = &self.tunnel {
                    v.title = "Add the board to its peer.".into();
                    let same = "the same as in your file".into();
                    v.body.push(Block::Fact("PresharedKey", same));
                    let address = self.shown(&format!("{}/32", t.address));
                    v.body.push(Block::Fact("AllowedIPs", address));
                    "The board connects by itself once the peer knows it."
                } else {
                    v.title = "The peer does not answer yet.".into();
                    "Check that the peer is reachable and knows this key."
                };
                v.body.extend([Block::Gap, notice(help)]);
                v.keys = vec![("c", "copy the key"), ("q", "quit")];
            }
            Screen::Online {
                address: [a, b, c, d],
                signal,
                unplugged,
            } => {
                v.title = "The board is online.".into();
                v.body = vec![Block::Fact(
                    "Address",
                    self.shown(&format!("{a}.{b}.{c}.{d}")),
                )];
                if let Some(dbm) = *signal {
                    let word = if dbm < WEAK { "weak" } else { "good" };
                    v.body.push(Block::Signal {
                        bars: 1 + [-80, WEAK, -60].iter().filter(|&&l| dbm >= l).count(),
                        text: format!("−{} dBm, {word}", dbm.unsigned_abs()),
                    });
                }
                v.body.push(Block::Gap);
                let weak = signal.is_some_and(|s| s < WEAK);
                let note = match (unplugged, weak) {
                    (true, _) => {
                        v.title = "The board was online when the cable was removed.".into();
                        "It starts by itself wherever it has power and this network."
                    }
                    (_, true) => {
                        "Below −70 dBm large packets get lost. Move the board closer to the access point."
                    }
                    _ => "It starts by itself wherever it has power and this network.",
                };
                v.body.push(muted(note));
                if self.tunnel.is_some() && !weak {
                    v.body
                        .push(muted("You can delete the file with the preshared key."));
                }
                v.sign = Some(if *unplugged {
                    Sign::Attention
                } else {
                    Sign::Works
                });
                v.keys = vec![("n", "set up another"), ("q", "quit")];
            }
            Screen::Trouble(t) => {
                v.sign = Some(Sign::Failed);
                v.title.clone_from(&t.title);
                if !t.steps.is_empty() {
                    v.body.extend([Block::Steps(t.steps.clone()), Block::Gap]);
                }
                v.body.push(Block::Muted(t.note.clone()));
                let again = match t.again {
                    Again::Write => "write again",
                    Again::BackupFile | Again::WiFi => "continue",
                    _ => "try again",
                };
                v.keys = vec![("Enter", again), ("l", "log"), ("q", "quit")];
            }
        }
    }

    fn describe_review(&self, v: &mut View) {
        let Some(plan) = &self.plan else { return };
        let slots = ["A", "B"];
        let slot = slots[plan.target];
        v.title = format!("Write {} to slot {slot}?", plan.service.name);
        let program = self.board.as_ref().map(|b| &b.program);
        let first = match program {
            _ if let Some(s) = self.replaced().filter(|_| plan.keeps_previous) => format!(
                "The program of {} stays in slot {}.",
                s.name,
                slots[1 - plan.target]
            ),
            _ if plan.keeps_previous => {
                format!(
                    "The previous version stays in slot {}.",
                    slots[1 - plan.target]
                )
            }
            Some(Program::Nothing) | None => "The board holds no program.".into(),
            Some(_) => "This replaces the program on the board.".into(),
        };
        let stored = self.settings() != Settings::Empty;
        let replaced = self
            .replaced()
            .map(|s| format!("The settings of {} are erased, also its keys.", s.name));
        let second = match () {
            () if let Some(text) = &replaced => text,
            () if self.erases() => "All settings on the board are erased.",
            () if self.keeps_network() => "The settings stay as they are.",
            () if matches!(self.settings(), Settings::Portsprout(Some(_))) => {
                "The settings stay. The board replaces its network when it starts."
            }
            () if stored => "The settings stay. The board adds its network when it starts.",
            () if self.has_peer() => "The board stores its network and its tunnel when it starts.",
            () => "The board stores its network when it starts.",
        };
        v.body = self.answers();
        v.body.push(Block::Gap);
        match &self.notice {
            Some(n) => v.body.push(Block::Text(n.clone())),
            None => v
                .body
                .extend([Block::Text(first), Block::Text(second.into())]),
        }
        v.keys = vec![("Enter", "write"), ("Esc", "back")];
    }

    fn describe_writing(&self, v: &mut View, asking: bool) {
        let Some(plan) = &self.plan else { return };
        let done = self.progress.done;
        v.title = match plan.steps.get(done).map(|s| s.area) {
            Some(flash::Area::Settings) => "Erasing the settings.".into(),
            Some(flash::Area::Slot(i)) => {
                format!("Writing {} to slot {}.", plan.service.name, ["A", "B"][i])
            }
            _ => "Writing the startup area.".to_owned(),
        };
        if asking {
            v.title = "Stop writing?".into();
            let start = if plan.previous_starts(done) {
                "The previous version stays on the board."
            } else {
                "The board may not start until it is written again."
            };
            v.body = vec![Block::Text(start.into())];
            v.keys = vec![("s", "stop"), ("Esc", "keep writing")];
            return;
        }
        v.body = vec![
            Block::Text("Keep the cable connected.".into()),
            Block::Gap,
            Block::Meter {
                done: self.written(),
                total: plan.image,
            },
            Block::Muted(match &self.notice {
                Some(n) => n.clone(),
                None if self.can_stop() => self.pace(self.written(), plan.image),
                None => "This takes some seconds and cannot be stopped.".into(),
            }),
        ];
        v.keys = Vec::new();
        if self.can_stop() {
            v.keys.push(("Esc", "stop"));
        }
    }

    fn describe_start(&self, v: &mut View, report: Option<&Report>) {
        let name = self.shown(&self.network_name());
        let waited = self.now - self.since;
        let (title, text) = match report {
            None | Some(Report::Ready { .. }) => (
                "The board is starting.".into(),
                "This takes some seconds.".into(),
            ),
            Some(Report::WifiDown(reason)) => {
                let why = match reason {
                    201 | 210..=212 => {
                        "It finds no such network with WPA2 on 2.4 GHz. Check the name and the distance."
                    }
                    2 | 14 | 15 | 202 | 204 => {
                        "The network refused it. The passphrase is probably wrong."
                    }
                    _ => "It keeps trying.",
                };
                v.keys = vec![("w", "enter it again"), ("q", "quit")];
                (format!("The board cannot join {name}."), why.to_owned())
            }
            Some(Report::Waiting) => (format!("Joining {name}."), "This can take a minute.".into()),
            Some(Report::Reconnecting) => (
                "The board lost its connection.".into(),
                "It tries again.".into(),
            ),
            Some(Report::Error) if self.has_peer() => (
                "The board cannot write to its flash.".into(),
                "It connects only when this works. If it does not, use another board.".into(),
            ),
            Some(Report::Error) => (
                format!("{} stopped with an error.", self.service()),
                "Press RESET on the board.".into(),
            ),
            Some(_) if self.has_peer() => (
                "Connecting to the peer.".into(),
                "This can take a minute.".into(),
            ),
            Some(Report::Refused) => (
                format!("{} refused the board.", self.service()),
                "Check in the admin console that it is approved and not expired.".into(),
            ),
            Some(_) => (
                format!("Connecting to {}.", self.service()),
                "This can take a minute.".into(),
            ),
        };
        v.title = title;
        v.body = vec![Block::Text(text)];
        if report.is_none() && waited >= SILENT_AFTER {
            let help = "Nothing heard yet. Press RESET on the board.";
            v.body.extend([Block::Gap, Block::Muted(help.into())]);
        }
    }

    fn service(&self) -> &'static str {
        self.plan.as_ref().map_or("", |p| p.service.name)
    }

    fn passphrase_length(&self) -> usize {
        String::from_utf8_lossy(self.passphrase.bytes())
            .chars()
            .count()
    }

    fn pace(&self, done: u32, total: u32) -> String {
        let mut text = format!(
            "{} of {} KB",
            thousands(done / 1024),
            thousands(total / 1024)
        );
        let spent = (self.now - self.since).as_secs_f32();
        // One block says little about the speed.
        if done > flash::BLOCK && done < total && spent > 1.0 {
            let left = (spent * (total - done) as f32 / done as f32).ceil() as u32;
            let unit = if left == 1 { "second" } else { "seconds" };
            text += &format!(", about {left} {unit} left");
        }
        text
    }

    /// The way to a board that is online. An answer appears once its question has
    /// been left behind.
    fn steps(&self) -> Vec<Step> {
        let peer = self.has_peer();
        let (now, installed) = match &self.screen {
            Screen::Search { .. } | Screen::Ports { .. } | Screen::Reading => (0, false),
            Screen::Firmware { .. }
            | Screen::ImageFile { .. }
            | Screen::OtherService { .. }
            | Screen::TunnelFile { installed: false } => (1, false),
            Screen::TunnelFile { installed: true } => (1, true),
            // A WireGuard board keeps its tunnel together with its network.
            Screen::Network { .. } => (if peer { 1 } else { 2 }, false),
            Screen::WiFi { installed, .. } => (2, *installed),
            Screen::OldSettings { .. }
            | Screen::Backup { .. }
            | Screen::BackupFile
            | Screen::Saving { .. }
            | Screen::Review
            | Screen::Writing { .. } => (3, false),
            Screen::Starting { .. } | Screen::Login { .. } | Screen::PublicKey { .. } => (4, true),
            Screen::Online { .. } => (5, true),
            Screen::Trouble(t) => match t.again {
                Again::WiFi => (4, true),
                Again::Search if self.plan.is_some() => (4, true),
                _ if self.board.is_some() => (3, false),
                _ => (0, false),
            },
        };
        let answer = |i: usize| {
            let release = self.release.as_ref();
            match i {
                0 => "ESP32-C3".to_owned(),
                1 => release.map_or("", |r| r.service.name).to_owned(),
                2 => shorten(&self.shown(&self.network_name()), 21),
                3 => release.map_or(String::new(), |r| format!("Build {}", r.build)),
                4 if peer => "Peer answers".into(),
                4 => "Signed in".into(),
                _ => String::new(),
            }
        };
        ["Board", "VPN", "Wi-Fi", "Install", "Connect", "Done"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let stage = if i == now {
                    Stage::Now
                } else if i < now || i == 3 && installed {
                    Stage::Done
                } else {
                    Stage::Later
                };
                let answer = if stage == Stage::Done {
                    answer(i)
                } else {
                    String::new()
                };
                Step {
                    name,
                    answer,
                    stage,
                }
            })
            .collect()
    }

    /// What was chosen, for the last look before the writing.
    fn answers(&self) -> Vec<Block> {
        let mut list = Vec::new();
        if let Some(r) = &self.release {
            let text = format!("{}, build {}", r.service.name, r.build);
            list.push(Block::Fact("Firmware", text));
        }
        if let Some(t) = self.tunnel.as_ref().filter(|_| !self.keeps_network()) {
            let address = self.shown(&t.address.to_string());
            let host = shorten(&self.shown(&t.host), 26);
            list.push(Block::Fact("Tunnel", format!("{address} to {host}")));
        }
        let how = if self.keeps_network() {
            "already on the board"
        } else {
            "new"
        };
        let name = self.shown(&self.network_name());
        if !name.is_empty() {
            list.push(Block::Fact("Wi-Fi", format!("{name}, {how}")));
        }
        if !self.keeps_network() {
            let who = match &self.managers().unwrap_or_default()[..] {
                [] => "Only over USB".into(),
                [a] => format!("From {} and over USB", self.shown(&a.to_string())),
                list => format!("From {} computers and over USB", list.len()),
            };
            list.push(Block::Fact("Updates", who));
        }
        match &self.backup {
            BackupState::Saved(p) => list.push(Block::Fact("Backup", shorten(p, 44))),
            BackupState::Skipped => list.push(Block::Fact("Backup", "None".into())),
            BackupState::Open => {}
        }
        list
    }

    fn map(&self) -> Option<Vec<Row>> {
        let any = self.release.as_ref().or(self.built.first());
        let Some(board) = &self.board else {
            return any?.outline();
        };
        match &self.plan {
            Some(plan) if !self.answering() => {
                flash::map(board, self.release.as_ref(), Some(plan), self.progress)
            }
            _ => {
                let plan = self.preview();
                flash::map(board, any, plan.as_ref(), Progress::default())
            }
        }
    }

    /// The questions before the review can still change the plan.
    fn answering(&self) -> bool {
        matches!(
            self.screen,
            Screen::Firmware { .. }
                | Screen::ImageFile { .. }
                | Screen::OtherService { .. }
                | Screen::Network { .. }
                | Screen::TunnelFile { installed: false }
                | Screen::WiFi {
                    installed: false,
                    ..
                }
                | Screen::OldSettings { .. }
                | Screen::Backup { .. }
                | Screen::BackupFile
                | Screen::Saving { .. }
        )
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Field {
    Name,
    Passphrase,
    Managers,
    Path,
    Tunnel,
}

fn describe(board: &Board) -> String {
    let (major, minor) = board.chip.revision;
    let mb = board.chip.flash >> 20;
    let program = match &board.program {
        Program::Nothing => "It holds no program.".into(),
        Program::Portsprout { service, build } => {
            format!("It runs {}, build {build}.", service.name)
        }
        Program::Other(Some(name)) => format!("It runs another program, {name}."),
        Program::Other(None) => "It runs another program.".into(),
    };
    format!("ESP32-C3 revision {major}.{minor} with {mb} MB of flash. {program}")
}

pub fn load_error(e: LoadError) -> String {
    match e {
        LoadError::Io(std::io::ErrorKind::NotFound) => "There is no such file.".into(),
        LoadError::Io(kind) => sentence(&kind.to_string()),
        LoadError::Image(e) => image_error(e),
    }
}

fn tunnel_error(e: TunnelError) -> String {
    match e {
        TunnelError::Io(kind) => load_error(LoadError::Io(kind)),
        TunnelError::TooLarge => "This is not a WireGuard configuration.".into(),
        TunnelError::Problem(p) => p.to_string(),
    }
}

pub fn image_error(e: ImageError) -> String {
    match e {
        ImageError::NotAnImage => "This is not an application image for an ESP chip.".into(),
        ImageError::OtherChip => "This image is for another chip, not the ESP32-C3.".into(),
        ImageError::Damaged => "The image is damaged or incomplete. Build it again.".into(),
        ImageError::UnknownProgram => "This image is not a Portsprout service.".into(),
        ImageError::NoBootFiles => {
            "This board also needs the bootloader. Choose the image in its build folder.".into()
        }
        ImageError::OtherLayout => {
            "The partition table next to the image is not one that this tool writes.".into()
        }
        ImageError::TooLarge { size, slot } => format!(
            "The image has {} KB, but the slot only {} KB.",
            thousands(size.div_ceil(1024)),
            thousands(slot / 1024)
        ),
        ImageError::FlashTooSmall { has, needs } => format!(
            "The board has {} MB of flash. This firmware needs {} MB.",
            has >> 20,
            needs >> 20
        ),
        ImageError::OtherSettings(s) => {
            format!("The settings on the board belong to {}.", s.name)
        }
    }
}

fn backup_problem(path: &std::path::Path) -> Option<String> {
    let folder: PathBuf = match path.parent() {
        Some(p) if p.as_os_str().is_empty() => ".".into(),
        Some(p) => p.into(),
        None => return Some("Enter a file name.".into()),
    };
    if std::fs::symlink_metadata(path).is_ok() {
        Some("This file exists. Choose another name.".into())
    } else if !folder.is_dir() {
        Some("There is no such folder.".into())
    } else {
        None
    }
}

fn sentence(text: &str) -> String {
    let mut c = text.chars();
    let first = c.next().map(|c| c.to_uppercase().to_string());
    format!("{}{}.", first.unwrap_or_default(), c.as_str())
}

fn thousands(n: u32) -> String {
    if n < 1000 {
        n.to_string()
    } else {
        format!("{},{:03}", n / 1000, n % 1000)
    }
}

/// Keeps the end of a long path.
pub fn shorten(text: &str, width: usize) -> String {
    let count = text.chars().count();
    if count <= width {
        return text.to_owned();
    }
    let end: String = text.chars().skip(count + 1 - width).collect();
    format!("…{end}")
}
