//! Asks GitHub for the published versions and keeps what it answers in the cache folder of
//! the user. The requests hold nothing about this computer or its boards.
use std::fs;
use std::io::{self, Read};
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};
use ureq::Agent;
use ureq::http::Uri;

use crate::files;
use crate::flash::Release;
use crate::releases::{Catalog, Listed, MAIN, Published, REPOSITORY, images, listed};

const LIST: &str = "list.json";
/// The time of the last attempt, and in it why it failed
const TRIED: &str = "tried";
/// How often GitHub is asked while the list of boards is open, also by several sprouts
const EVERY: Duration = Duration::from_secs(60 * 60);
const AFTER_A_FAILURE: Duration = Duration::from_secs(10 * 60);
/// For a person who asks again and again
const AT_MOST: Duration = Duration::from_secs(60);
const LONGEST_TEXT: usize = 1 << 20;
const REDIRECTS: usize = 4;

#[derive(Clone)]
pub struct Releases {
    folder: PathBuf,
    pub offline: bool,
    instead: Option<String>,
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
            offline,
            instead: instead.filter(|url| cfg!(debug_assertions) && here(url)),
        }
    }

    /// What this computer has, without a request
    pub fn known(&self) -> Catalog {
        let path = self.folder.join(LIST);
        let mut catalog = Catalog {
            offline: self.offline,
            checked: seconds(&path),
            ..Catalog::default()
        };
        let list = read(&path, LONGEST_TEXT).and_then(|b| listed(&b));
        let mut problem = None;
        for l in list.unwrap_or_default() {
            let bytes = read(&self.folder.join(&l.version).join(MAIN), LONGEST_TEXT)
                .filter(|b| l.digest.as_ref().is_none_or(|d| hash(b) == *d));
            let found = match bytes {
                Some(b) => images(&b, &l.version),
                None => Err(format!("Version {} could not be read.", l.version)),
            };
            match found {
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

    fn fetch(&self) -> Result<(), String> {
        let list = self.get(
            &format!("https://api.github.com/repos/{REPOSITORY}/releases?per_page=50"),
            LONGEST_TEXT,
        )?;
        let strange = "GitHub gave an answer that sprout does not understand.";
        let all = listed(&list).ok_or(strange)?;
        // One release that cannot be read does not hide the others.
        let described: Vec<_> = all.iter().map(|l| self.describe(l)).collect();
        write(&self.folder.join(LIST), &list).map_err(unwritten)?;
        described.into_iter().collect()
    }

    /// Gets `release.json` of this release unless it is here.
    fn describe(&self, l: &Listed) -> Result<(), String> {
        let path = self.folder.join(&l.version).join(MAIN);
        let same = |b: &Vec<u8>| l.digest.as_ref().is_none_or(|d| hash(b) == *d);
        if read(&path, LONGEST_TEXT).filter(same).is_some() {
            return Ok(());
        }
        let new = self.get(&asset(&l.version, MAIN), LONGEST_TEXT)?;
        if !same(&new) {
            return Err(format!(
                "The description of version {} is damaged.",
                l.version
            ));
        }
        write(&path, &new).map_err(unwritten)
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
                "Version {} is not on this computer yet, and sprout runs with --offline.",
                p.version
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

    /// The bytes at an address of GitHub, `most` at the most
    fn get(&self, url: &str, most: usize) -> Result<Vec<u8>, String> {
        let agent: Agent = Agent::config_builder()
            .user_agent("sprout")
            .http_status_as_error(false)
            // Every address is looked at first, see `allowed`.
            .max_redirects(0)
            .max_redirects_will_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .timeout_global(Some(Duration::from_secs(180)))
            .build()
            .into();
        let mut url = match &self.instead {
            Some(server) => format!("{server}/{}", url.trim_start_matches("https://")),
            None => url.to_owned(),
        };
        for _ in 0..=REDIRECTS {
            if !self.allowed(&url) {
                return Err(
                    "GitHub led to an address of somebody else. Nothing was loaded.".into(),
                );
            }
            let mut answer = agent.get(&url).call().map_err(unreachable)?;
            let status = answer.status().as_u16();
            let head = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok());
            match status {
                200 => {}
                301 | 302 | 303 | 307 | 308 => {
                    url = head("location").unwrap_or_default().to_owned();
                    continue;
                }
                403 | 429 => {
                    return Err(
                        "GitHub answers no more requests from here for the moment. It \
                                counts them by network address. Try again in an hour."
                            .into(),
                    );
                }
                n => return Err(format!("GitHub answered with the error {n}.")),
            }
            let mut body = Vec::new();
            let mut reader = answer.body_mut().as_reader().take(most as u64 + 1);
            reader
                .read_to_end(&mut body)
                .map_err(|_| "The connection to GitHub broke off.")?;
            if body.len() > most {
                return Err("GitHub sent more than the release describes.".into());
            }
            return Ok(body);
        }
        Err("GitHub led from one address to the next.".into())
    }

    /// Encrypted, and a host of GitHub
    fn allowed(&self, url: &str) -> bool {
        if self
            .instead
            .as_ref()
            .is_some_and(|i| url.starts_with(&format!("{i}/")))
        {
            return true;
        }
        let Ok(uri) = url.parse::<Uri>() else {
            return false;
        };
        let host = uri.host().unwrap_or_default();
        let own = ["github.com", "api.github.com"].contains(&host)
            || host.ends_with(".githubusercontent.com");
        // Without a port and a user name
        own && uri.scheme_str() == Some("https") && uri.authority().is_some_and(|a| a == host)
    }
}

fn asset(version: &str, file: &str) -> String {
    format!("https://github.com/{REPOSITORY}/releases/download/v{version}/{file}")
}

fn unreachable(e: ureq::Error) -> String {
    let why = match e {
        ureq::Error::Timeout(_) => "it did not answer in time",
        ureq::Error::HostNotFound => "its name was not found",
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => "the connection is not secure",
        _ => "there is no connection",
    };
    format!("GitHub was not reached, because {why}.")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hosts_of_github() {
        let releases = Releases::at(PathBuf::new(), false, None);
        for good in [
            "https://api.github.com/repos/x",
            "https://github.com/x",
            "https://release-assets.githubusercontent.com/x?y=z",
        ] {
            assert!(releases.allowed(good), "{good}");
        }
        for bad in [
            "http://github.com/x",
            "https://example.github.com/x",
            "https://githubusercontent.com.example.com/x",
            "https://examplegithubusercontent.com/x",
            "https://github.com@example.com/x",
            "https://github.com:443/x",
            "http://127.0.0.1:1/x",
            "file:///x",
            "",
        ] {
            assert!(!releases.allowed(bad), "{bad}");
        }
    }
}
