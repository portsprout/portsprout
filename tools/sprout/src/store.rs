//! The boards that this computer knows, in a file of the user. It holds no
//! passphrase and no key.
use std::fmt::Write as _;
use std::fs::{self, File, OpenOptions};
use std::io::{self, ErrorKind, Write as _};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::flash::printable;
use crate::version::{Build, comparable};

const TITLE: &str = "# Portsprout boards. Tabs separate name, address, program, version \
                     and build, time of the last answer and Wi-Fi networks.";
pub const LONGEST_NAME: usize = 24;
/// Of a board that nobody has named
pub const NAME: &str = "Portsprout Air";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    /// The tunnel address, with a port if it is not the usual one. It identifies the board.
    pub address: String,
    /// The project name of the image
    pub project: String,
    /// Empty if the board has not said it
    pub version: String,
    pub build: String,
    /// Seconds since 1970, or 0
    pub seen: u64,
    /// Names of the networks that this computer gave the board
    pub networks: Vec<String>,
}

impl Device {
    /// What it ran when it answered last
    pub fn runs(&self) -> Build {
        Build {
            project: self.project.clone(),
            version: self.version.clone(),
            id: self.build.clone(),
            ..Build::default()
        }
    }
}

pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |d| d.as_secs())
}

fn parse(text: &str) -> Option<Vec<Device>> {
    let lines = text
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'));
    let device = |line: &str| {
        let mut parts = line.split('\t').map(str::to_owned);
        let name = parts.next().filter(|n| !n.is_empty())?;
        let address = parts.next().filter(|a| !a.is_empty())?;
        let project = parts.next()?;
        // One column for both, because an earlier sprout counts the columns.
        let runs = parts.next()?;
        let (version, build) = runs.rsplit_once(' ').unwrap_or(("", &runs));
        Some(Device {
            name,
            address,
            project,
            version: comparable(version),
            build: build.to_owned(),
            seen: parts.next()?.parse().ok()?,
            networks: parts.collect(),
        })
    };
    lines.map(device).collect()
}

fn text(list: &[Device]) -> String {
    let mut out = format!("{TITLE}\n");
    for d in list {
        let seen = d.seen.to_string();
        let build = format!("{} {}", d.version, d.build);
        let build = build.trim_start().to_owned();
        let fixed = [&d.name, &d.address, &d.project, &build, &seen];
        let all: Vec<_> = fixed
            .into_iter()
            .chain(&d.networks)
            .map(|p| printable(p.as_bytes()))
            .collect();
        let _ = writeln!(out, "{}", all.join("\t"));
    }
    out
}

/// By name, in any case, or by address.
pub fn find<'a>(list: &'a [Device], text: &str) -> Option<&'a Device> {
    let same = |d: &&Device| d.address == text || d.name.to_lowercase() == text.to_lowercase();
    list.iter().find(same)
}

/// This name, or the first one with a number that no other board has
fn free(list: &[Device], address: &str, name: &str) -> String {
    let other = |n: &String| find(list, n).is_some_and(|d| d.address != address);
    let numbered = |n: u32| match n {
        1 => name.to_owned(),
        n => {
            let end = format!(" {n}");
            let start: String = name.chars().take(LONGEST_NAME - end.len()).collect();
            format!("{}{end}", start.trim_end())
        }
    };
    (1..).map(numbered).find(|n| !other(n)).unwrap()
}

/// Notes what a board has answered. A new board gets a name.
pub fn remember(list: &mut Vec<Device>, address: &str, runs: &Build) {
    let at = list.iter().position(|d| d.address == address);
    let at = at.unwrap_or_else(|| {
        list.push(Device {
            name: free(list, address, NAME),
            address: address.to_owned(),
            ..Device::default()
        });
        list.len() - 1
    });
    list[at].project.clone_from(&runs.project);
    list[at].version.clone_from(&runs.version);
    list[at].build.clone_from(&runs.id);
    list[at].seen = now();
}

pub fn add_network(list: &mut [Device], address: &str, network: &str) {
    let network = printable(network.as_bytes());
    if let Some(d) = list.iter_mut().find(|d| d.address == address)
        && !network.is_empty()
        && !d.networks.contains(&network)
    {
        d.networks.push(network);
    }
}

/// Why this cannot be the name of a board
pub fn name_problem(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name.starts_with(['-', '#']) || name.chars().any(char::is_control) {
        return Some("A name starts with a letter or a digit.".into());
    }
    let long = name.chars().count() > LONGEST_NAME;
    long.then(|| format!("A name has up to {LONGEST_NAME} characters."))
}

/// Gives a board this name, with a number if another board has it.
pub fn call(list: &mut [Device], address: &str, name: &str) {
    let name = free(list, address, name.trim());
    if let Some(d) = list.iter_mut().find(|d| d.address == address) {
        d.name = name;
    }
}

pub fn rename(list: &mut [Device], address: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if let Some(problem) = name_problem(name) {
        return Err(problem);
    }
    if find(list, name).is_some_and(|d| d.address != address) {
        return Err("Another board has this name.".into());
    }
    let device = list.iter_mut().find(|d| d.address == address);
    device.ok_or("The board is not in the list.")?.name = name.to_owned();
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Store(PathBuf);

impl Store {
    /// In `$XDG_CONFIG_HOME` or `~/.config`.
    pub fn of_user() -> io::Result<Self> {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        let config = var("XDG_CONFIG_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| Some(var("HOME")?.join(".config")));
        let config = config.ok_or_else(|| io::Error::other("there is no home folder"))?;
        Ok(Self(config.join("portsprout/devices")))
    }

    pub fn at(path: PathBuf) -> Self {
        Self(path)
    }

    pub fn list(&self) -> io::Result<Vec<Device>> {
        let text = match fs::read_to_string(&self.0) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            other => other?,
        };
        // A file that is not understood is not overwritten either.
        let strange = || io::Error::other(format!("{} is damaged", self.0.display()));
        parse(&text).ok_or_else(strange)
    }

    /// Changes the list. Another sprout waits until it is written.
    pub fn change<T>(&self, edit: impl FnOnce(&mut Vec<Device>) -> T) -> io::Result<T> {
        if let Some(folder) = self.0.parent() {
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true).mode(0o700).create(folder)?;
        }
        let open = |path: PathBuf| {
            let mut options = OpenOptions::new();
            options.write(true).create(true).truncate(true).mode(0o600);
            options.open(path)
        };
        let lock: File = open(self.0.with_extension("lock"))?;
        lock.lock()?;
        let before = self.list()?;
        let mut list = before.clone();
        let result = edit(&mut list);
        if list != before {
            let new = self.0.with_extension("new");
            let mut file = open(new.clone())?;
            file.write_all(text(&list).as_bytes())?;
            file.sync_all()?;
            fs::rename(new, &self.0)?;
        }
        Ok(result)
    }
}
