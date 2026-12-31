//! Asks GitHub for the published versions and keeps what it answers in the cache folder of
//! the user. The requests hold nothing about this computer or its boards.
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::files;
use crate::flash::Release;
use crate::releases::{Catalog, Listed, MAIN, Published, REPOSITORY, images, listed};
use crate::signature::{self, ENDINGS, Fault, Pair};

const LIST: &str = "list.json";
/// The time of the last attempt, and in it why it failed
const TRIED: &str = "tried";
/// How often GitHub is asked while the list of boards is open, also by several sprouts
const EVERY: Duration = Duration::from_secs(60 * 60);
const AFTER_A_FAILURE: Duration = Duration::from_secs(10 * 60);
/// For a person who asks again and again
const AT_MOST: Duration = Duration::from_secs(60);
const LONGEST_TEXT: usize = 1 << 20;
const LONGEST_SIGNATURE: usize = 16 << 10;
/// Without it this program cannot open a connection to GitHub.
pub const ONLINE: bool = cfg!(feature = "online");

#[cfg(feature = "online")]
mod net;
#[cfg(not(feature = "online"))]
impl Releases {
    fn get(&self, _: &str, _: usize) -> Result<Vec<u8>, String> {
        Err("This sprout sends no requests.".into())
    }
}

#[derive(Clone)]
pub struct Releases {
    folder: PathBuf,
    pub offline: bool,
    #[cfg_attr(not(feature = "online"), allow(dead_code))]
    instead: Option<String>,
    trusted: Vec<Pair>,
}

impl Releases {
    /// In `$XDG_CACHE_HOME` or `~/.cache`.
    pub fn of_user(offline: bool) -> io::Result<Self> {
        let var = |name| std::env::var_os(name).map(PathBuf::from);
        let cache = var("XDG_CACHE_HOME")
            .filter(|p| p.is_absolute())
            .or_else(|| Some(var("HOME")?.join(".cache")));
        let cache = cache.ok_or_else(|| io::Error::other("there is no home folder"))?;
        let instead = std::env::var("SPROUT_GITHUB").ok();
        Ok(Self::at(cache.join("portsprout"), offline, instead))
    }

    /// `instead`: for tests a server on this computer, which a release build ignores
    pub fn at(folder: PathBuf, offline: bool, instead: Option<String>) -> Self {
        let here = |url: &String| url.starts_with("http://127.0.0.1:");
        Self {
            folder,
            offline: offline || !ONLINE,
            instead: instead.filter(|url| cfg!(debug_assertions) && here(url)),
            trusted: signature::trusted(),
        }
    }

    /// For tests: other keys than those of the project
    pub fn trusting(self, trusted: Vec<Pair>) -> Self {
        Self { trusted, ..self }
    }

    /// What this computer has, without a request
    pub fn known(&self) -> Catalog {
        let path = self.folder.join(LIST);
        let mut catalog = Catalog {
            offline: self.offline,
            checked: seconds(&path),
            ..Catalog::default()
        };
        let list = read(&path, LONGEST_TEXT).and_then(|b| self.releases(&b));
        let mut problem = None;
        for l in list.unwrap_or_default() {
            match self.kept(&l).and_then(|b| images(&b, &l.version)) {
                Ok(all) => catalog.images.extend(all),
                Err(why) => problem = problem.or(Some(why)),
            }
        }
        catalog.problem = self.failure().or(problem);
        catalog
    }

    /// Why the last attempt failed
    fn failure(&self) -> Option<String> {
        let why = String::from_utf8(read(&self.folder.join(TRIED), 1024)?).ok()?;
        (!why.is_empty() && !self.offline).then_some(why)
    }

    /// Asks GitHub unless that happened a short time ago. `now`: a person wants it.
    pub fn look(&self, now: bool) -> Catalog {
        let pause = match self.failure() {
            _ if now => AT_MOST,
            Some(_) => AFTER_A_FAILURE,
            None => EVERY,
        };
        let recent = age(&self.folder.join(TRIED)).is_some_and(|a| a < pause);
        if !self.offline && !recent {
            let why = self.fetch().err().unwrap_or_default();
            if let Err(e) = write(&self.folder.join(TRIED), why.as_bytes()) {
                let mut catalog = self.known();
                catalog.problem = Some(format!("Versions cannot be kept on this computer: {e}."));
                return catalog;
            }
        }
        self.known()
    }

    /// The releases in this list that can be right. Those from before the first signed one never
    /// get signatures. An unsigned one that is newer than every signed one is a mistake or worse,
    /// and stays, so that a person learns of it.
    fn releases(&self, list: &[u8]) -> Option<Vec<Listed>> {
        let mut all = listed(list)?;
        if !self.trusted.is_empty() {
            let mut newer = true;
            all.retain(|l| {
                newer &= !l.signed;
                l.signed || newer
            });
        }
        Some(all)
    }

    fn fetch(&self) -> Result<(), String> {
        let list = self.get(
            &format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=50"),
            LONGEST_TEXT,
        )?;
        let strange = "GitHub gave an answer that sprout does not understand.";
        let all = self.releases(&list).ok_or(strange)?;
        // One release that cannot be read does not hide the others.
        let described: Vec<_> = all.iter().map(|l| self.describe(l)).collect();
        write(&self.folder.join(LIST), &list).map_err(unwritten)?;
        described.into_iter().collect()
    }

    /// `release.json` of this release, if it is here and right
    fn kept(&self, l: &Listed) -> Result<Vec<u8>, String> {
        let folder = self.folder.join(&l.version);
        let missing = || format!("Version {} could not be read.", l.version);
        let main = read(&folder.join(MAIN), LONGEST_TEXT)
            .filter(|b| l.is(b))
            .ok_or_else(missing)?;
        self.signed(l, &main, |name| {
            read(&folder.join(name), LONGEST_SIGNATURE).ok_or_else(missing)
        })?;
        Ok(main)
    }

    /// Gets `release.json` of this release unless it is here.
    fn describe(&self, l: &Listed) -> Result<(), String> {
        if self.kept(l).is_ok() {
            return Ok(());
        }
        let folder = self.folder.join(&l.version);
        let new = self.get(&asset(&l.version, MAIN), LONGEST_TEXT)?;
        if !l.is(&new) {
            return Err(format!(
                "The description of version {} is damaged.",
                l.version
            ));
        }
        let signatures = self.signed(l, &new, |name| {
            self.get(&asset(&l.version, name), LONGEST_SIGNATURE)
        })?;
        for (name, b) in signatures {
            write(&folder.join(name), &b).map_err(unwritten)?;
        }
        write(&folder.join(MAIN), &new).map_err(unwritten)
    }

    /// The signatures of `release.json`, if they are right. Without keys of the project there is
    /// nothing to check them with.
    fn signed(
        &self,
        l: &Listed,
        main: &[u8],
        file: impl Fn(&str) -> Result<Vec<u8>, String>,
    ) -> Result<Vec<(String, Vec<u8>)>, String> {
        if self.trusted.is_empty() {
            return Ok(Vec::new());
        }
        let version = &l.version;
        if !l.signed {
            return Err(format!("Version {version} is not signed. It is left out."));
        }
        let [first, second] = ENDINGS.map(|e| format!("{MAIN}{e}"));
        let (a, b) = (file(&first)?, file(&second)?);
        match signature::check(main, [&a, &b], &self.trusted) {
            Ok(()) => Ok(vec![(first, a), (second, b)]),
            Err(Fault::Unknown) => Err(format!(
                "Version {version} is signed with keys that this sprout does not know. Update sprout."
            )),
            Err(Fault::Wrong) => Err(format!(
                "Version {version} does not match its signature. Somebody may have changed it. It is \
                 left out."
            )),
        }
    }

    /// The checked image, from the cache if it is there
    pub fn image(&self, p: &Published) -> Result<Release, String> {
        let path = self.folder.join(&p.version).join(&p.file);
        let right = |b: &Vec<u8>| b.len() == p.size && hash(b) == p.sha256;
        if let Some(b) = read(&path, p.size).filter(right) {
            return p.check(&b);
        }
        if self.offline {
            return Err(format!(
                "Version {} is not on this computer yet, and sprout {}.",
                p.version,
                match ONLINE {
                    true => "runs with --offline",
                    false => "was built without access to GitHub",
                }
            ));
        }
        let new = self.get(&asset(&p.version, &p.file), p.size)?;
        if !right(&new) {
            return Err(format!(
                "The image of version {} arrived damaged. It was not installed.",
                p.version
            ));
        }
        let release = p.check(&new)?;
        write(&path, &new).map_err(unwritten)?;
        Ok(release)
    }
}

impl Listed {
    /// Whether this is the `release.json` that GitHub lists
    fn is(&self, main: &[u8]) -> bool {
        self.digest.as_ref().is_none_or(|d| hash(main) == *d)
    }
}

fn asset(version: &str, file: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{file}")
}

fn unwritten(e: io::Error) -> String {
    format!("Versions cannot be kept on this computer: {e}.")
}

fn hash(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// `None` if there is no such file or it is longer.
fn read(path: &Path, most: usize) -> Option<Vec<u8>> {
    let mut b = Vec::new();
    let file = fs::File::open(path).ok()?;
    file.take(most as u64 + 1).read_to_end(&mut b).ok()?;
    (b.len() <= most).then_some(b)
}

/// Another sprout never sees a part of the file.
fn write(path: &Path, b: &[u8]) -> io::Result<()> {
    let folder = path.parent().unwrap_or(Path::new(""));
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(folder)?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = folder.join(format!(".{name}.{}", std::process::id()));
    let _ = fs::remove_file(&new);
    let written = files::create_private(&new)
        .and_then(|mut f| io::Write::write_all(&mut f, b))
        .and_then(|()| fs::rename(&new, path));
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

fn age(path: &Path) -> Option<Duration> {
    // A time in the future is no time.
    let time = fs::metadata(path).ok()?.modified().ok()?;
    SystemTime::now().duration_since(time).ok()
}

fn seconds(path: &Path) -> Option<u64> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    time.duration_since(UNIX_EPOCH).ok().map(|d| d.as_secs())
}
