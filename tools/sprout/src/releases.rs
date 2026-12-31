//! What GitHub and `release.json` say about published firmware. Nothing here is trusted:
//! names become paths and addresses, and the image itself has the last word.
//! `tools/release` writes these files.
use std::cmp::Reverse;

use semver::Version;
use serde_json::Value;

use crate::flash::Release;
use crate::service::{self, Service};
use crate::signature::ENDINGS;
use crate::version::{Build, is_local};

pub const REPOSITORY: &str = "portsprout/portsprout";
pub const MAIN: &str = "release.json";
/// Nothing else that the same keys sign can stand in for a release of the firmware.
const PRODUCT: &str = "portsprout-air";
/// More are not shown.
const MOST: usize = 20;
/// No image for a 4 MB flash is larger.
const LARGEST_IMAGE: u64 = 4 << 20;

/// A release in the list of GitHub
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub version: String,
    /// The SHA-256 of `release.json`, if GitHub gives it
    pub digest: Option<String>,
    /// Whether the signatures of `release.json` are there. Whether they are right is another
    /// question.
    pub signed: bool,
}

/// The image of one service in a release
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    pub version: String,
    /// Year, month and day
    pub date: String,
    pub service: &'static Service,
    pub build: String,
    pub security: u32,
    pub options: u32,
    pub file: String,
    pub size: usize,
    pub sha256: String,
}

/// Everything that is known about releases at the moment
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Catalog {
    /// The newest version comes first.
    pub images: Vec<Published>,
    /// Seconds since 1970 of the last answer of GitHub
    pub checked: Option<u64>,
    /// Why there may be more, or a version that cannot be used
    pub problem: Option<String>,
    pub offline: bool,
}

impl Catalog {
    /// The newest version for a service that is not a pre-release
    pub fn newest(&self, project: &str) -> Option<&str> {
        let mut all = self.images.iter();
        let found = all.find(|p| p.service.project == project && !p.is_trial())?;
        Some(&found.version)
    }

    /// Whether an image is one of the releases, whatever it says about itself
    pub fn has(&self, image: &Build) -> bool {
        self.images.iter().any(|p| p.about() == *image)
    }
}

/// The releases with a `release.json` in the answer of GitHub, the newest first. `None` if
/// this is not such an answer.
pub fn listed(bytes: &[u8]) -> Option<Vec<Listed>> {
    let all: Value = serde_json::from_slice(bytes).ok()?;
    let mut found = Vec::new();
    for release in all.as_array()? {
        let asset = |name: &str| {
            let mut all = release["assets"].as_array()?.iter();
            all.find(|a| a["name"] == name)
        };
        let main = asset(MAIN);
        let signed = ENDINGS
            .iter()
            .all(|e| asset(&format!("{MAIN}{e}")).is_some());
        let version = release["tag_name"]
            .as_str()
            .and_then(|t| t.strip_prefix('v'));
        let version = version.and_then(number);
        if let (Some(version), Some(main), Some(false)) =
            (version, main, release["draft"].as_bool())
        {
            let digest = main["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"));
            found.push((
                version,
                digest.filter(|d| is_hash(d)).map(str::to_owned),
                signed,
            ));
        }
    }
    found.sort_by_key(|(version, ..)| Reverse(version.clone()));
    found.dedup_by(|a, b| a.0 == b.0);
    found.truncate(MOST);
    let listed = found.into_iter().map(|(version, digest, signed)| Listed {
        version: version.to_string(),
        digest,
        signed,
    });
    Some(listed.collect())
}

/// A version that also names a folder and a tag
fn number(text: &str) -> Option<Version> {
    let version = Version::parse(text).ok()?;
    let release = version.build.is_empty() && !is_local(&version);
    (release && text.len() < 32).then_some(version)
}

fn is_hash(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_date(text: &str) -> bool {
    let shape = text
        .bytes()
        .map(|b| if b.is_ascii_digit() { b'0' } else { b });
    shape.eq(*b"0000-00-00")
}

/// The images in `release.json`, or what is wrong with it. Members and services that this
/// sprout does not know are left out.
pub fn images(bytes: &[u8], version: &str) -> Result<Vec<Published>, String> {
    let damaged = || format!("The description of version {version} is damaged.");
    let all: Value = serde_json::from_slice(bytes).map_err(|_| damaged())?;
    match all["format"].as_u64() {
        Some(1) => {}
        Some(_) => return Err(format!("Version {version} needs a newer sprout.")),
        None => return Err(damaged()),
    }
    let text = |v: &Value| v.as_str().map(str::to_owned);
    let date = text(&all["date"])
        .filter(|d| is_date(d))
        .ok_or_else(damaged)?;
    if all["version"] != version || all["product"] != PRODUCT {
        return Err(damaged());
    }
    let mut found = Vec::new();
    for entry in all["images"].as_array().ok_or_else(damaged)? {
        let project = entry["service"].as_str().ok_or_else(damaged)?;
        let Some(service) = service::by_project(project) else {
            continue;
        };
        let read = || {
            let image = &entry["image"];
            let plain = |c: u8| c.is_ascii_alphanumeric() || b"._-".contains(&c);
            Some(Published {
                version: version.to_owned(),
                date: date.clone(),
                service,
                build: text(&entry["build"])
                    .filter(|b| b.len() == 8 && b.bytes().all(|c| c.is_ascii_hexdigit()))?,
                security: entry["security"].as_u64()?.try_into().ok()?,
                options: entry["options"].as_u64()?.try_into().ok()?,
                file: text(&image["file"])
                    .filter(|f| f.bytes().all(plain) && !f.starts_with('.') && !f.is_empty())
                    .filter(|f| f != MAIN)?,
                size: image["size"]
                    .as_u64()
                    .filter(|s| (1..=LARGEST_IMAGE).contains(s))? as usize,
                sha256: text(&image["sha256"]).filter(|h| is_hash(h))?,
            })
        };
        found.push(read().ok_or_else(damaged)?);
    }
    Ok(found)
}

impl Published {
    pub fn about(&self) -> Build {
        Build {
            project: self.service.project.to_owned(),
            version: self.version.clone(),
            id: self.build.clone(),
            security: Some(self.security),
            options: Some(self.options),
        }
    }

    /// The image if it is the one that the release describes
    pub fn check(&self, image: &[u8]) -> Result<Release, String> {
        let release = Release::new(image, None).map_err(crate::app::image_error)?;
        if Build::from(&release) == self.about() {
            return Ok(release);
        }
        Err(format!(
            "The image of version {} is not the one that the release describes. It was not \
             installed.",
            self.version
        ))
    }

    /// Where people read what is new
    pub fn page(&self) -> String {
        format!(
            "https://github.com/{REPOSITORY}/releases/tag/v{}",
            self.version
        )
    }

    pub fn is_trial(&self) -> bool {
        Version::parse(&self.version).is_ok_and(|v| !v.pre.is_empty())
    }
}
