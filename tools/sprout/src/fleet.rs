//! The list of known boards, their state and their updates.
use std::collections::VecDeque;
use std::time::Duration;

use crate::app::{Block, Key, Sign, WEAK, shorten};
use crate::flash::Release;
use crate::link::Report;
use crate::releases::{Catalog, Published};
use crate::remote::{Info, Trouble};
use crate::service;
use crate::store::{self, Device};
use crate::version::{Agreed, Build, Change, Relation};

/// Between two questions to a board
const EVERY: Duration = Duration::from_secs(30);
/// In seconds. An answer that is older does not show how a board is now.
const CURRENT: u64 = 60;
/// Between two looks at the published versions. `github` asks less often than that.
const LOOK: Duration = Duration::from_secs(60);

/// Where an image comes from
pub enum Source {
    Here(Release),
    /// It has to be loaded and checked first.
    Published(Published),
}

impl Source {
    pub fn about(&self) -> Build {
        match self {
            Self::Here(r) => r.into(),
            Self::Published(p) => p.about(),
        }
    }
}

pub enum Effect {
    Ask(String),
    Update(String, Source),
    /// Looks for published versions, at once if a person asks.
    Look(bool),
    /// Looks for a board of this name or address, and notes it.
    Add(String),
    Rename(String, String),
    Forget(String),
    Quit,
}

pub enum News {
    /// What a board answered. It is in the list already.
    Answer(String, Result<(String, Info), Trouble>),
    /// The address of the new board, which is in the stored list, or why there is none
    Added(Result<String, String>),
    Sent {
        address: String,
        sent: usize,
        total: usize,
    },
    Updated(String, Result<(), String>),
    Releases(Catalog),
}

enum State {
    Asking,
    Known(Info),
    Silent,
    Loading,
    Waiting,
    Sending(usize),
    Restarting,
    Failed,
}

struct Row {
    device: Device,
    state: State,
    /// `None`: it is to be asked at once.
    asked: Option<Duration>,
    /// The time of day of the last answer
    heard: u64,
}

impl Row {
    fn new(device: Device) -> Self {
        Self {
            device,
            state: State::Asking,
            asked: Some(Duration::ZERO),
            heard: 0,
        }
    }

    fn updating(&self) -> bool {
        matches!(
            self.state,
            State::Loading | State::Waiting | State::Sending(_) | State::Restarting
        )
    }
}

enum Screen {
    List,
    /// The images for the selected board
    Versions(usize),
    /// Asks before this image is installed.
    Install(String),
    UpdateAll,
    Rename(String),
    Add(String),
    Forget,
}

/// What a row of the list shows. The sign is not the only difference.
pub struct Line {
    pub name: String,
    pub service: String,
    pub signal: Option<(usize, String)>,
    /// Short, what the board runs
    pub version: String,
    pub sign: Mark,
    pub state: String,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Quiet,
    Ready,
    Of(Sign),
}

/// A board and its state, for a page that lays them out itself.
pub struct Card<'a> {
    pub device: &'a Device,
    pub line: Line,
    /// What the board answered last, unless it is silent or gets an update
    pub info: Option<&'a Info>,
    /// How the tunnel to the board gets its keys, unless that is being asked
    pub tunnel: Option<&'static str>,
    /// What the board runs, as a person tells it apart
    pub version: String,
    /// The newer release, if there is one
    pub update: Option<Choice>,
    /// The newest version that is published for its service
    pub newest: Option<String>,
    /// Why it does not get a release when all boards are updated
    pub left_out: Option<String>,
    pub choices: Vec<Choice>,
    /// How much of an update it has, in percent
    pub sent: Option<usize>,
    pub updating: bool,
}

/// An image that a board could get. `id` names it in a request.
#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub name: String,
    /// The date of a release, or where the image is
    pub place: String,
    pub change: Change,
    /// It is one of the releases. A build on this computer can only say so about itself.
    pub published: bool,
    /// What is new in it, on GitHub
    pub page: Option<String>,
}

impl Choice {
    /// Why a board does not get this release together with others
    fn left_out(&self) -> Option<String> {
        let own = self.change.is_update() && !self.published;
        let unknown = "The newer version on this computer is not among the releases that sprout \
                       knows. Update this board by itself if you know where it comes from.";
        self.change
            .left_out()
            .or_else(|| own.then(|| unknown.into()))
    }
}

/// The newest image that was built on this computer
pub const LOCAL: &str = "local";
/// The file that the user has chosen last
pub const FILE: &str = "file";

pub struct View {
    pub title: String,
    pub lines: Vec<Line>,
    pub at: usize,
    /// About the selected board, or a question
    pub heading: String,
    pub body: Vec<Block>,
    pub keys: Vec<(&'static str, &'static str)>,
    pub private: bool,
}

pub struct Fleet {
    rows: Vec<Row>,
    at: usize,
    built: Vec<Release>,
    catalog: Catalog,
    looked: Option<Duration>,
    /// GitHub is being asked.
    pub looking: bool,
    /// A file, and the board that it is for
    file: Option<(String, Release)>,
    screen: Screen,
    /// Boards that are updated one after the other
    queue: VecDeque<String>,
    notice: Option<String>,
    private: bool,
    now: Duration,
}

impl Fleet {
    pub fn new(devices: Vec<Device>, built: Vec<Release>, private: bool) -> (Self, Vec<Effect>) {
        let fleet = Self {
            rows: devices.into_iter().map(Row::new).collect(),
            at: 0,
            built,
            catalog: Catalog::default(),
            looked: None,
            looking: false,
            file: None,
            screen: Screen::List,
            queue: VecDeque::new(),
            notice: None,
            private,
            now: Duration::ZERO,
        };
        let ask = |r: &Row| Effect::Ask(r.device.address.clone());
        let effects = fleet.rows.iter().map(ask).collect();
        (fleet, effects)
    }

    /// The list as it is stored now.
    pub fn stored(&mut self, devices: Vec<Device>) {
        let chosen = self.selected().map(|r| r.device.address.clone());
        let mut old = std::mem::take(&mut self.rows);
        for device in devices {
            let known = old
                .iter()
                .position(|r| r.device.address == device.address)
                .map(|i| old.swap_remove(i));
            self.rows.push(match known {
                Some(row) => Row { device, ..row },
                None => Row {
                    asked: Some(self.now),
                    ..Row::new(device)
                },
            });
        }
        let at = |r: &Row| Some(&r.device.address) == chosen.as_ref();
        let last = self.rows.len().saturating_sub(1);
        let found = self.rows.iter().position(at);
        if found.is_none() {
            // A question about this board must not be answered for the next one.
            self.screen = Screen::List;
        }
        self.at = found.unwrap_or(self.at.min(last));
    }

    pub fn tick(&mut self, now: Duration) -> Vec<Effect> {
        self.now = now;
        let mut effects = Vec::new();
        for r in &mut self.rows {
            let due = r.asked.is_none_or(|a| now.saturating_sub(a) >= EVERY);
            if !r.updating() && due {
                r.asked = Some(now);
                effects.push(Effect::Ask(r.device.address.clone()));
            }
        }
        let due = self.looked.is_none_or(|l| now.saturating_sub(l) >= LOOK);
        if due && !self.rows.is_empty() {
            effects.extend(self.look(false));
        }
        effects
    }

    /// Asks a board and forgets its last answer, which came before something changed.
    pub fn ask_anew(&mut self, address: &str) -> Vec<Effect> {
        let now = self.now;
        let Some(r) = self.row(address).filter(|r| !r.updating()) else {
            return Vec::new();
        };
        (r.state, r.asked) = (State::Asking, Some(now));
        vec![Effect::Ask(address.into())]
    }

    /// Forgets answers that are too old to show, and asks these boards at the next tick. `tick`
    /// cannot notice it: it is not called while no page is open, and its clock stands still
    /// while the computer sleeps. `time`: of day, in seconds.
    pub fn expire(&mut self, time: u64) {
        for r in &mut self.rows {
            if matches!(r.state, State::Known(_)) && time.abs_diff(r.heard) > CURRENT {
                (r.state, r.asked) = (State::Asking, None);
            }
        }
    }

    /// Looks for published versions. `now`: a person asks.
    pub fn look(&mut self, now: bool) -> Option<Effect> {
        if self.looking {
            return None;
        }
        self.looking = true;
        self.looked = Some(self.now);
        Some(Effect::Look(now))
    }

    pub fn catalog(&self) -> &Catalog {
        &self.catalog
    }

    pub fn say(&mut self, text: String) {
        self.notice = Some(text);
    }

    /// The user has gone on, and the last notice with it.
    pub fn seen(&mut self) {
        self.notice = None;
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.at)
    }

    fn row(&mut self, address: &str) -> Option<&mut Row> {
        self.rows.iter_mut().find(|r| r.device.address == address)
    }

    fn name(&self, address: &str) -> String {
        let at = self.rows.iter().position(|r| r.device.address == address);
        at.map_or_else(String::new, |i| self.shown_name(i))
    }

    fn shown_name(&self, at: usize) -> String {
        if self.private {
            format!("Board {}", at + 1)
        } else {
            self.rows[at].device.name.clone()
        }
    }

    pub fn busy(&self) -> bool {
        self.rows.iter().any(Row::updating)
    }

    /// What the board has said that it runs
    fn runs(row: &Row) -> Option<Build> {
        match &row.state {
            State::Known(info) => Some(Build::on_board(&row.device.project, info)),
            _ => None,
        }
    }

    fn image(&self, row: &Row, id: &str) -> Option<Source> {
        let is = |r: &&Release| r.service.project == row.device.project;
        let here = |r: &Release| Source::Here(r.clone());
        match id {
            LOCAL => self.built.iter().find(is).map(here),
            FILE => {
                let file = self.file.as_ref().filter(|(a, _)| *a == row.device.address);
                file.map(|(_, r)| here(r))
            }
            _ => {
                let mut all = self.published(row);
                all.find(|p| p.version == id)
                    .cloned()
                    .map(Source::Published)
            }
        }
    }

    fn published<'a>(&'a self, row: &'a Row) -> impl Iterator<Item = &'a Published> {
        let all = self.catalog.images.iter();
        all.filter(|p| p.service.project == row.device.project)
    }

    /// The images for a board that answers: the published ones, the newest first, and those
    /// on this computer
    fn choices(&self, row: &Row) -> Vec<Choice> {
        let Some(board) = Self::runs(row) else {
            return Vec::new();
        };
        let published = self.published(row).map(|p| {
            let trial = if p.is_trial() { ", pre-release" } else { "" };
            let place = format!("{}{trial}", p.date);
            (p.version.clone(), place, p.about(), Some(p.page()))
        });
        let here = [(LOCAL, "This computer"), (FILE, "Your file")];
        let here = here.into_iter().filter_map(|(id, place)| {
            let Source::Here(image) = self.image(row, id)? else {
                return None;
            };
            Some((id.to_owned(), place.to_owned(), Build::from(&image), None))
        });
        published
            .chain(here)
            .map(|(id, place, image, page)| Choice {
                id,
                place,
                name: image.name(),
                change: Change::new(&board, &image),
                published: self.catalog.has(&image),
                page,
            })
            .collect()
    }

    /// The newest release, if it is newer than the version on the board. Another build is not.
    fn ready(&self, row: &Row) -> Option<Choice> {
        let mut all = self.choices(row).into_iter();
        all.find(|c| c.change.is_update() && c.id != FILE)
    }

    /// The newest published version, unless the board runs it or would get it as an update
    fn newest_other(&self, row: &Row) -> Option<&str> {
        let newest = self.catalog.newest(&row.device.project)?;
        (newest != row.device.version).then_some(newest)
    }

    /// The boards that get an update without a further question
    pub fn all_ready(&self) -> Vec<String> {
        let plain = |r: &&Row| {
            let ready = self.ready(r);
            ready.is_some_and(|c| c.left_out().is_none())
        };
        let ready = self.rows.iter().filter(plain);
        ready.map(|r| r.device.address.clone()).collect()
    }

    /// Why this board keeps its version when all are updated, if there is a release for it
    fn left_out(&self, row: &Row) -> Option<String> {
        if self.ready(row).is_some_and(|c| c.left_out().is_none()) {
            return None;
        }
        let mut choices = self.choices(row).into_iter().filter(|c| c.id != FILE);
        let first = choices.find(|c| c.change.is_update() || c.left_out().is_some())?;
        first.left_out()
    }

    pub fn key(&mut self, key: Key) -> Vec<Effect> {
        if matches!(key, Key::Interrupt) {
            return vec![Effect::Quit];
        }
        self.notice = None;
        let versions = self.selected().map_or(0, |r| self.choices(r).len());
        match &mut self.screen {
            Screen::Rename(text) | Screen::Add(text) => match key {
                Key::Char(c) if text.chars().count() < 64 => text.push(c),
                Key::Paste(p) => {
                    let pasted = String::from_utf8_lossy(p.bytes());
                    let line = pasted.lines().next().unwrap_or_default();
                    text.extend(line.chars().filter(|c| !c.is_control()).take(64));
                }
                Key::Backspace => {
                    text.pop();
                }
                Key::Clear => text.clear(),
                Key::Esc => self.screen = Screen::List,
                Key::Enter => return self.entered(),
                _ => {}
            },
            Screen::Versions(at) => match key {
                Key::Up => *at = at.saturating_sub(1),
                Key::Down => *at = (*at + 1).min(versions.saturating_sub(1)),
                Key::Char('r') => return self.look(true).into_iter().collect(),
                Key::Esc => self.screen = Screen::List,
                Key::Enter => return self.entered(),
                Key::Char('p') => self.private = !self.private,
                _ => {}
            },
            Screen::Install(id) => {
                let id = id.clone();
                let asks = self.selected().and_then(|r| self.asks(r, &id));
                match key {
                    Key::Esc => self.screen = Screen::List,
                    // Not the key that leads here
                    Key::Char('y') if asks.is_some_and(|a| a != Agreed::default()) => {
                        return self.install_selected(&id, asks.unwrap_or_default());
                    }
                    Key::Enter if asks == Some(Agreed::default()) => return self.entered(),
                    Key::Char('p') => self.private = !self.private,
                    _ => {}
                }
            }
            Screen::UpdateAll | Screen::Forget => match key {
                Key::Esc => self.screen = Screen::List,
                Key::Enter => return self.entered(),
                Key::Char('p') => self.private = !self.private,
                _ => {}
            },
            Screen::List => match key {
                Key::Up => self.at = self.at.saturating_sub(1),
                Key::Down => self.at = (self.at + 1).min(self.rows.len().saturating_sub(1)),
                Key::Char('p') => self.private = !self.private,
                Key::Char('q') if self.busy() => {
                    self.say("Wait until the update has ended.".into());
                }
                Key::Char('q') => return vec![Effect::Quit],
                Key::Char('+') => self.screen = Screen::Add(String::new()),
                Key::Char('u') if !self.busy() => {
                    if let Some(c) = self.selected().and_then(|r| self.ready(r)) {
                        self.screen = Screen::Install(c.id);
                    }
                }
                Key::Char('v') if !self.busy() => {
                    if self.selected().and_then(Self::runs).is_some() {
                        self.screen = Screen::Versions(0);
                        return self.look(false).into_iter().collect();
                    }
                }
                Key::Char('a') if !self.busy() && self.all_ready().len() > 1 => {
                    self.screen = Screen::UpdateAll;
                }
                Key::Char('n') => {
                    if let Some(r) = self.selected() {
                        self.screen = Screen::Rename(r.device.name.clone());
                    }
                }
                Key::Char('f') if self.selected().is_some_and(|r| !r.updating()) => {
                    self.screen = Screen::Forget;
                }
                _ => {}
            },
        }
        Vec::new()
    }

    fn entered(&mut self) -> Vec<Effect> {
        let address = self.selected().map(|r| r.device.address.clone());
        match std::mem::replace(&mut self.screen, Screen::List) {
            Screen::Add(text) if text.trim().is_empty() => self.screen = Screen::Add(text),
            Screen::Add(text) => {
                let text = text.trim().to_owned();
                self.say("Looking for the board.".into());
                return vec![Effect::Add(text)];
            }
            Screen::Rename(text) => {
                let Some(address) = address else {
                    return Vec::new();
                };
                match self.rename(&address, &text) {
                    Ok(effect) => return vec![effect],
                    Err(why) => self.say(why),
                }
                self.screen = Screen::Rename(text);
            }
            Screen::Forget => return address.map(Effect::Forget).into_iter().collect(),
            Screen::Versions(at) => {
                let all = self.selected().map(|r| self.choices(r)).unwrap_or_default();
                let at = at.min(all.len().saturating_sub(1));
                self.screen = match all.get(at).filter(|c| c.change.possible()) {
                    Some(c) => Screen::Install(c.id.clone()),
                    None => Screen::Versions(at),
                };
            }
            Screen::Install(id) => return self.install_selected(&id, Agreed::default()),
            Screen::UpdateAll => return self.update_all(),
            Screen::List => {}
        }
        Vec::new()
    }

    pub fn rename(&self, address: &str, name: &str) -> Result<Effect, String> {
        let mut copy: Vec<_> = self.rows.iter().map(|r| r.device.clone()).collect();
        store::rename(&mut copy, address, name)?;
        Ok(Effect::Rename(address.into(), name.into()))
    }

    /// Updates all boards that have an update, one after the other.
    pub fn update_all(&mut self) -> Vec<Effect> {
        if self.busy() {
            return Vec::new();
        }
        self.notice = None;
        self.queue = self.all_ready().into();
        self.next()
    }

    /// Takes a file for a board. Nothing is installed yet.
    pub fn offer(&mut self, address: &str, image: Release) -> Result<(), String> {
        let gone = "The board does not answer.";
        let row = self.row(address).ok_or(gone)?;
        let board = Self::runs(row).ok_or(gone)?;
        service::known(&board.project)?;
        let change = Change::new(&board, &Build::from(&image));
        if !change.possible() {
            return Err(change.notes().join(" "));
        }
        self.file = Some((address.to_owned(), image));
        Ok(())
    }

    /// Gives a board this image, if the user has agreed to what that means.
    pub fn install(
        &mut self,
        address: &str,
        id: &str,
        agreed: Agreed,
    ) -> Result<Vec<Effect>, String> {
        if self.busy() {
            return Err("Wait until the update has ended.".into());
        }
        let row = self.rows.iter().find(|r| r.device.address == address);
        let row = row.ok_or("The board is not in the list.")?;
        let board = Self::runs(row).ok_or("The board does not answer.")?;
        let image = self.image(row, id).ok_or("This version is gone.")?;
        Change::new(&board, &image.about()).permit(agreed)?;
        self.notice = None;
        Ok(self.start(address.to_owned(), image))
    }

    fn asks(&self, row: &Row, id: &str) -> Option<Agreed> {
        let choice = self.choices(row).into_iter().find(|c| c.id == id)?;
        choice.change.possible().then(|| choice.change.asks())
    }

    fn install_selected(&mut self, id: &str, agreed: Agreed) -> Vec<Effect> {
        self.screen = Screen::List;
        let Some(address) = self.selected().map(|r| r.device.address.clone()) else {
            return Vec::new();
        };
        self.install(&address, id, agreed).unwrap_or_else(|why| {
            self.say(why);
            Vec::new()
        })
    }

    fn start(&mut self, address: String, image: Source) -> Vec<Effect> {
        if let Some(r) = self.row(&address) {
            r.state = match image {
                Source::Here(_) => State::Waiting,
                Source::Published(_) => State::Loading,
            };
        }
        vec![Effect::Update(address, image)]
    }

    /// Starts the next update of the queue.
    fn next(&mut self) -> Vec<Effect> {
        while let Some(address) = self.queue.pop_front() {
            // The board may run something else by now.
            let row = self.rows.iter().find(|r| r.device.address == address);
            let image = row.and_then(|r| {
                let choice = self.ready(r)?;
                choice.left_out().is_none().then_some(())?;
                self.image(r, &choice.id)
            });
            if let Some(image) = image {
                return self.start(address, image);
            }
        }
        Vec::new()
    }

    pub fn news(&mut self, news: News) -> Vec<Effect> {
        let now = self.now;
        match news {
            News::Answer(address, answer) => {
                if let Some(r) = self.row(&address).filter(|r| !r.updating()) {
                    r.asked = Some(now);
                    r.state = match answer {
                        Ok((project, info)) => {
                            let runs = Build::on_board(&project, &info);
                            r.device.project = project;
                            r.device.version = runs.version;
                            r.device.build = runs.id;
                            r.device.seen = store::now();
                            r.heard = r.device.seen;
                            State::Known(info)
                        }
                        // The reason of a failed update stays until the board answers.
                        Err(_) if matches!(r.state, State::Failed) => State::Failed,
                        Err(_) => State::Silent,
                    };
                }
            }
            News::Added(Ok(address)) => {
                self.notice = None;
                let at = self.rows.iter().position(|r| r.device.address == address);
                self.at = at.unwrap_or(self.at);
                return vec![Effect::Ask(address)];
            }
            News::Added(Err(why)) => self.say(why),
            News::Sent {
                address,
                sent,
                total,
            } => {
                if let Some(r) = self.row(&address) {
                    r.state = match sent {
                        n if n >= total => State::Restarting,
                        n => State::Sending(n * 100 / total),
                    };
                }
            }
            News::Releases(catalog) => {
                self.catalog = catalog;
                self.looking = false;
            }
            News::Updated(address, result) => {
                let failed = result.is_err();
                if let Some(r) = self.row(&address) {
                    r.asked = Some(now);
                    r.state = if failed { State::Failed } else { State::Asking };
                }
                if let Err(why) = result {
                    let mut text = format!("{}: {why}", self.name(&address));
                    if !self.queue.is_empty() {
                        text += " The other boards were not updated.";
                    }
                    self.queue.clear();
                    self.say(text);
                    return vec![Effect::Ask(address)];
                }
                let mut effects = vec![Effect::Ask(address)];
                effects.extend(self.next());
                return effects;
            }
        }
        Vec::new()
    }

    pub fn notice(&self) -> Option<&str> {
        self.notice.as_deref()
    }

    pub fn cards(&self) -> impl Iterator<Item = Card<'_>> {
        self.rows.iter().enumerate().map(|(i, r)| Card {
            device: &r.device,
            line: self.line(i),
            info: match &r.state {
                State::Known(info) => Some(info),
                _ => None,
            },
            tunnel: match &r.state {
                State::Known(info) => Some(info.tunnel.session()),
                State::Silent => Some(DISCONNECTED),
                _ => None,
            },
            version: match &r.device.build[..] {
                "" => String::new(),
                _ => r.device.runs().name(),
            },
            update: self.ready(r),
            newest: self.catalog.newest(&r.device.project).map(str::to_owned),
            left_out: self.left_out(r),
            choices: self.choices(r),
            sent: match r.state {
                State::Sending(percent) => Some(percent),
                _ => None,
            },
            updating: r.updating(),
        })
    }

    pub fn view(&self) -> View {
        let ready = self.rows.iter().filter(|r| self.ready(r).is_some()).count();
        let title = match (self.rows.len(), ready) {
            (0, _) => "No boards yet.".to_owned(),
            (1, 0) => "1 board".to_owned(),
            (n, 0) => format!("{n} boards"),
            (1, _) => "1 board, an update is ready".to_owned(),
            (n, 1) => format!("{n} boards, 1 update is ready"),
            (n, r) => format!("{n} boards, {r} updates are ready"),
        };
        let mut v = View {
            title,
            lines: (0..self.rows.len()).map(|i| self.line(i)).collect(),
            at: self.at,
            heading: String::new(),
            body: Vec::new(),
            keys: Vec::new(),
            private: self.private,
        };
        self.describe(&mut v);
        if let Some(notice) = &self.notice {
            v.body.push(Block::Gap);
            v.body.push(Block::Text(notice.clone()));
        }
        v
    }

    fn line(&self, at: usize) -> Line {
        let r = &self.rows[at];
        let service = service::by_project(&r.device.project).map_or("", |s| s.name);
        let signal = match &r.state {
            State::Known(i) => Some(signal(i.signal)),
            _ => None,
        };
        let (sign, state) = match &r.state {
            State::Asking => (Mark::Quiet, "Asking".to_owned()),
            State::Known(_) if self.ready(r).is_some() => (Mark::Ready, "Update ready".to_owned()),
            State::Known(i) if matches!(i.report, Report::Online { .. }) => {
                (Mark::Of(Sign::Works), "Online".to_owned())
            }
            State::Known(_) => (Mark::Of(Sign::Attention), "Not connected".to_owned()),
            State::Silent => (Mark::Of(Sign::Failed), "No answer".to_owned()),
            State::Loading => (Mark::Quiet, "Downloading".to_owned()),
            State::Waiting => (Mark::Quiet, "Starting".to_owned()),
            State::Sending(percent) => (Mark::Ready, format!("Sending {percent} %")),
            State::Restarting => (Mark::Quiet, "Restarting".to_owned()),
            State::Failed => (Mark::Of(Sign::Failed), "Update failed".to_owned()),
        };
        Line {
            name: self.shown_name(at),
            service: service.to_owned(),
            signal,
            version: match (&r.device.build[..], &r.device.version[..]) {
                ("", _) => String::new(),
                (_, "") => "no version".into(),
                (_, version) => version.chars().take(10).collect(),
            },
            sign,
            state,
        }
    }

    /// How old the list of versions is, and what is wrong with it
    fn look_state(&self) -> Vec<Block> {
        let c = &self.catalog;
        let text = match c.checked {
            _ if self.looking => "Asking GitHub".to_owned(),
            Some(t) => {
                let ago = Duration::from_secs(store::now().saturating_sub(t));
                format!(
                    "{} ago{}",
                    span(ago),
                    if c.offline { ", now offline" } else { "" }
                )
            }
            None => (if c.offline {
                "Never, now offline"
            } else {
                "Never"
            })
            .to_owned(),
        };
        let mut out = vec![Block::Fact("Checked", text)];
        out.extend(c.problem.clone().map(Block::Muted));
        out
    }

    fn shown(&self, text: &str) -> String {
        if self.private && !text.is_empty() {
            "•".repeat(8)
        } else {
            text.to_owned()
        }
    }

    fn describe(&self, v: &mut View) {
        let name = match self.rows.is_empty() {
            true => String::new(),
            false => self.shown_name(self.at),
        };
        match &self.screen {
            Screen::List => {
                v.keys = vec![("+", "add"), ("p", "privacy"), ("q", "quit")];
                let Some(r) = self.selected() else {
                    v.body = vec![Block::Text(
                        "A board that you set up over USB appears here by itself. Press + to add \
                         one that already runs."
                            .into(),
                    )];
                    return;
                };
                let mut keys = Vec::new();
                if !self.busy() && self.ready(r).is_some() {
                    keys.push(("u", "update"));
                }
                if !self.busy() && Self::runs(r).is_some() {
                    keys.push(("v", "versions"));
                }
                if !self.busy() && self.all_ready().len() > 1 {
                    keys.push(("a", "all"));
                }
                keys.extend([("n", "name"), ("+", "add"), ("f", "forget")]);
                keys.extend([("p", "privacy"), ("q", "quit")]);
                v.keys = keys;
                v.heading = name;
                v.body = self.details(r);
            }
            Screen::Versions(at) => {
                v.keys = vec![
                    ("↑↓", "move"),
                    ("r", "check again"),
                    ("Esc", "back"),
                    ("p", "privacy"),
                ];
                v.title = format!("Versions for {name}");
                let Some(r) = self.selected() else { return };
                let all = self.choices(r);
                v.at = (*at).min(all.len().saturating_sub(1));
                v.lines = all.iter().map(version_line).collect();
                let Some(c) = all.get(v.at) else {
                    let text = match r.state {
                        State::Known(_) => "There is no version for it.",
                        _ => "The board does not answer any more.",
                    };
                    v.body = vec![Block::Text(text.into())];
                    v.body.extend(self.look_state());
                    return;
                };
                if c.change.possible() {
                    v.keys.insert(1, ("Enter", "choose"));
                }
                v.heading = c.name.clone();
                v.body = vec![Block::Text(c.change.notes().join(" "))];
                let runs = r.device.runs().name();
                v.body
                    .extend([Block::Gap, Block::Fact("On the board", runs)]);
                v.body.extend(self.look_state());
            }
            Screen::Install(id) => {
                v.keys = vec![("Esc", "back"), ("p", "privacy")];
                v.heading = format!("Install it on {name}?");
                let row = self.selected();
                let choice = row.and_then(|r| self.choices(r).into_iter().find(|c| c.id == *id));
                let (Some(r), Some(c)) = (row, choice.filter(|c| c.change.possible())) else {
                    v.body = vec![Block::Text("The board does not answer any more.".into())];
                    return;
                };
                let text = format!("{} replaces {}.", c.name, r.device.runs().phrase());
                v.body = vec![Block::Text(text), Block::Text(c.change.notes().join(" "))];
                v.keys.insert(
                    0,
                    match c.change.asks() {
                        Agreed { older: true, .. } => ("y", "install the older version"),
                        Agreed { loss: true, .. } => ("y", "install it anyway"),
                        _ => ("Enter", "install"),
                    },
                );
                v.body.push(Block::Muted(RETURNS.into()));
            }
            Screen::UpdateAll => {
                v.keys = vec![("Enter", "update"), ("Esc", "back"), ("p", "privacy")];
                v.heading = format!("Update {} boards?", self.all_ready().len());
                v.body = vec![
                    Block::Text(
                        "One after the other. If one fails, the rest keep their version.".into(),
                    ),
                    Block::Muted(RETURNS.into()),
                ];
                let all = self.rows.iter().enumerate();
                let out = all.filter_map(|(i, r)| Some((i, self.left_out(r)?)));
                for (i, why) in out {
                    let name = self.shown_name(i);
                    v.body.extend([
                        Block::Gap,
                        Block::Text(format!("{name} is left out. {why}")),
                    ]);
                }
            }
            Screen::Rename(text) => {
                v.keys = vec![("Enter", "save"), ("Esc", "back")];
                v.heading = format!("A name for {name}");
                let list = vec![("Name", text.clone())];
                v.body = vec![Block::Fields { list, at: 0 }];
            }
            Screen::Add(text) => {
                v.keys = vec![("Enter", "add"), ("Esc", "back")];
                v.heading = "Which board?".into();
                let list = vec![("Address", text.clone())];
                v.body = vec![
                    Block::Fields { list, at: 0 },
                    Block::Gap,
                    Block::Muted("Its tunnel address, or its name in the tailnet.".into()),
                ];
            }
            Screen::Forget => {
                v.keys = vec![("Enter", "forget"), ("Esc", "back"), ("p", "privacy")];
                v.heading = format!("Forget {name}?");
                v.body = vec![Block::Text(
                    "Only this list changes. The board keeps running with its settings.".into(),
                )];
            }
        }
    }

    fn details(&self, r: &Row) -> Vec<Block> {
        let mut body = vec![Block::Fact("Address", self.shown(&r.device.address))];
        if !r.device.networks.is_empty() {
            let all = shorten(&r.device.networks.join(", "), 60);
            body.push(Block::Fact("Networks", self.shown(&all)));
        }
        if !r.device.build.is_empty() {
            let software = r.device.runs().name();
            body.push(Block::Fact("Software", software));
        }
        if let Some(c) = self.ready(r) {
            body.push(Block::Fact("Update", format!("{} ({})", c.name, c.place)));
        } else if let Some(newest) = self.newest_other(r) {
            body.push(Block::Fact("Newest", format!("Version {newest}")));
        }
        match &r.state {
            State::Known(i) => {
                let (_, signal) = signal(i.signal);
                let text = format!("{}, signal {signal}", span(i.uptime));
                body.push(Block::Fact("Running for", text));
                body.push(Block::Fact("Tunnel", i.tunnel.session().into()));
                if let Some(policy) = i.tunnel.policy() {
                    body.push(Block::Fact("Accepts", policy.into()));
                }
                let (free, lowest) = (i.free / 1024, i.lowest / 1024);
                body.push(Block::Fact(
                    "Memory",
                    format!("{free} KB free, {lowest} KB at the lowest"),
                ));
            }
            State::Silent => {
                if r.device.seen > 0 {
                    let ago = store::now().saturating_sub(r.device.seen);
                    let ago = span(Duration::from_secs(ago));
                    body.push(Block::Fact("Last answer", format!("{ago} ago")));
                }
                body.push(Block::Fact("Tunnel", DISCONNECTED.into()));
            }
            _ => {}
        }
        body
    }
}

const DISCONNECTED: &str = "Not connected";

const RETURNS: &str = "Networks, computers and the identity of a board stay. It is offline for \
                       about half a minute. If its new version cannot be reached, it returns to \
                       the previous one after ten minutes.";

fn version_line(c: &Choice) -> Line {
    let sign = match c.change.relation {
        Relation::Same => Mark::Of(Sign::Works),
        _ if c.change.is_update() => Mark::Ready,
        Relation::OtherService | Relation::Withdrawn => Mark::Of(Sign::Failed),
        _ => Mark::Quiet,
    };
    Line {
        // The build is in the text about it.
        name: c
            .name
            .split(',')
            .next()
            .unwrap_or_default()
            .chars()
            .take(24)
            .collect(),
        service: c.place.clone(),
        signal: None,
        version: String::new(),
        sign,
        state: c.change.word().into(),
    }
}

/// Bars and words for a signal strength.
fn signal(dbm: i8) -> (usize, String) {
    let bars = 1 + [-80, WEAK, -60].iter().filter(|&&l| dbm >= l).count();
    (bars, format!("−{} dBm", dbm.unsigned_abs()))
}

pub fn span(d: Duration) -> String {
    let minutes = d.as_secs() / 60;
    match (minutes / (24 * 60), minutes / 60 % 24, minutes % 60) {
        (0, 0, 0) => format!("{} s", d.as_secs()),
        (0, 0, m) => format!("{m} min"),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}
