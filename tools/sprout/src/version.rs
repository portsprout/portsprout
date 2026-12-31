//! Whether an image may replace the program on a board, and what that changes.
use semver::Version;

use crate::flash::Release;
use crate::remote::Info;
use crate::service;

/// What a program says about itself, on a board or in an image.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Build {
    pub project: String,
    /// Empty if there is none that can be compared
    pub version: String,
    /// The start of the hash of the program. It tells two programs apart, not their age.
    pub id: String,
    /// An early version does not say these.
    pub security: Option<u32>,
    pub options: Option<u32>,
}

impl Build {
    pub fn on_board(project: &str, info: &Info) -> Self {
        Self {
            project: project.to_owned(),
            version: comparable(&info.version),
            id: info.build.clone(),
            security: info.security,
            options: info.options,
        }
    }

    pub fn name(&self) -> String {
        name(&self.version, &self.id)
    }

    /// The name inside a sentence
    pub fn phrase(&self) -> String {
        let name = self.name();
        name[..1].to_lowercase() + &name[1..]
    }
}

impl From<&Release> for Build {
    fn from(r: &Release) -> Self {
        Self {
            project: r.service.project.to_owned(),
            version: comparable(&r.version),
            id: r.build.clone(),
            security: r.security,
            options: r.options,
        }
    }
}

<<<<<<< ours
/// A build that is not a release says so with `-dev`.
pub fn is_local(version: &Version) -> bool {
    version.pre.split('.').any(|p| p == "dev")
=======
/// A build that is not a release says so with `-dev`, also after another suffix.
pub fn is_local(version: &Version) -> bool {
    version.pre.split(['.', '-']).any(|p| p == "dev")
>>>>>>> theirs
}

/// The version if it is a semantic one, or nothing. ESP-IDF puts the state of the
/// repository there if a project gives none.
pub fn comparable(text: &str) -> String {
    match Version::parse(text) {
        Ok(_) => text.to_owned(),
        Err(_) => String::new(),
    }
}

/// How a person tells versions apart. Local builds share their number.
pub fn name(version: &str, build: &str) -> String {
    match Version::parse(version) {
        Ok(v) if is_local(&v) => format!("Local build {version}, {build}"),
        Ok(_) => format!("Version {version}"),
        Err(_) => format!("Build {build}"),
    }
}

/// What a build can have that an ordinary one lacks. See `firmware/air/main/update.c`.
const OPTIONS: [(u32, &str); 4] = [
    (1, "the route to a LAN host"),
    (2, "the subnet router"),
    (4, "the rule that updates need a signature"),
    // Reserved. No image has it yet.
    (8, "the ability to store a route"),
];
/// These say that an image has a route, but not to where. Two images with the same bit
/// can open different ones.
const BUILT_IN: u32 = 1 | 2;

/// What an image is to the program on a board.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Relation {
    Same,
    Newer,
    Older,
    /// Another build of the same version
    OtherBuild,
    /// One of the two has no version.
    Unknown,
    OtherService,
    /// Its security version is lower.
    Withdrawn,
}

/// Why the options of two builds do not show what an update changes
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Doubt {
    /// The board does not say its options.
    Board,
    /// One of the two has an option that this version does not know.
    Option,
    /// Both have a route that was built in.
    Route,
    /// Only the image has one.
    NewRoute,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub relation: Relation,
    /// What the board loses
    pub lost: Vec<&'static str>,
    /// What nobody can tell from the two builds
    pub doubt: Option<Doubt>,
    release: bool,
    /// Names of the two services if they differ
    services: Option<[String; 2]>,
}

/// What a person has agreed to
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Agreed {
    pub older: bool,
    /// The board loses something, or may lose it.
    pub loss: bool,
}

impl Change {
    pub fn new(board: &Build, image: &Build) -> Self {
        let versions = (
            Version::parse(&board.version),
            Version::parse(&image.version),
        );
        let release = versions.1.as_ref().is_ok_and(|v| v.pre.is_empty());
        let relation = if board.project != image.project {
            Relation::OtherService
        } else if board.id == image.id {
            Relation::Same
        } else if image.security.unwrap_or(0) < board.security.unwrap_or(0) {
            Relation::Withdrawn
        } else if let (Ok(old), Ok(new)) = versions {
            match new.cmp_precedence(&old) {
                std::cmp::Ordering::Greater => Relation::Newer,
                std::cmp::Ordering::Equal => Relation::OtherBuild,
                std::cmp::Ordering::Less => Relation::Older,
            }
        } else {
            Relation::Unknown
        };
        let [has, gets] = [board, image].map(|b| b.options.unwrap_or(0));
        let missing = has & !gets;
        let named = OPTIONS.iter().filter(|(bit, _)| missing & bit != 0);
        let mut lost: Vec<_> = named.map(|(_, name)| *name).collect();
        let unknown = |bits| OPTIONS.iter().fold(bits, |m, (bit, _)| m & !bit) != 0;
        if unknown(missing) {
            lost.push("an option that this version of sprout does not know");
        }
        let mut doubt = if board.options.is_none() {
            Some(Doubt::Board)
        } else if unknown(has | gets) {
            Some(Doubt::Option)
        } else if gets & BUILT_IN == 0 {
            None
        } else if has & BUILT_IN == 0 {
            Some(Doubt::NewRoute)
        } else {
            Some(Doubt::Route)
        };
        if relation == Relation::Same {
            lost.clear();
            doubt = None;
        }
        Self {
            relation,
            lost,
<<<<<<< ours
            unsure: board.options.is_none() && relation != Relation::Same,
=======
            doubt,
>>>>>>> theirs
            release,
            services: (relation == Relation::OtherService).then(|| {
                [board, image].map(|b| {
                    let known = service::by_project(&b.project);
                    known.map_or(b.project.clone(), |s| s.name.into())
                })
            }),
        }
    }

    /// Only these are offered without a question from the user.
    pub fn is_update(&self) -> bool {
        self.relation == Relation::Newer && self.release
    }

    pub fn possible(&self) -> bool {
        let never = [Relation::Same, Relation::OtherService, Relation::Withdrawn];
        !never.contains(&self.relation)
    }

    /// What a person has to agree to first
    pub fn asks(&self) -> Agreed {
        Agreed {
            older: self.relation == Relation::Older,
            loss: !self.lost.is_empty() || self.doubt.is_some(),
        }
    }

    pub fn permit(&self, agreed: Agreed) -> Result<(), String> {
        let asks = self.asks();
        let open = (asks.older && !agreed.older) || (asks.loss && !agreed.loss);
        if self.possible() && !open {
            return Ok(());
        }
        Err(self.notes().join(" "))
    }

    /// Why a board does not get a release together with others, although it may be newer
    pub fn left_out(&self) -> Option<String> {
        let release = self.release && matches!(self.relation, Relation::Newer | Relation::Unknown);
        let plain = self.is_update() && self.asks() == Agreed::default();
        let known = usize::from(self.relation == Relation::Newer);
        (release && !plain).then(|| self.notes()[known..].join(" "))
    }

    pub fn word(&self) -> &'static str {
        match self.relation {
            Relation::Same => "On the board",
            Relation::Newer => "Newer",
            Relation::Older => "Older",
            Relation::OtherBuild => "Different build",
            Relation::Unknown => "Age unknown",
            Relation::OtherService => "Another service",
            Relation::Withdrawn => "Not possible",
        }
    }

    /// What a person should know before the installation
    pub fn notes(&self) -> Vec<String> {
        if let Some([board, image]) = &self.services {
            return vec![format!(
                "The board runs {board} and the image is {image}. sprout changes the service \
                 over USB only."
            )];
        }
        let relation = match self.relation {
            Relation::Same => "The board already runs it.",
            Relation::Newer => "It is newer than the version on the board.",
            Relation::Older => {
                "It is older than the version on the board. It lacks later corrections, also of \
                 security problems, and may not know every setting."
            }
            Relation::OtherBuild => {
                "It is another build of the same version. sprout cannot tell which one is newer."
            }
            Relation::Unknown => {
                "The board or the image has no version, so sprout cannot tell which one is newer."
            }
            Relation::OtherService => "It is for another service.",
            Relation::Withdrawn => {
                "It is from before a security correction that the board has. The board refuses it, \
                 and only USB can install it."
            }
        };
        let mut notes = vec![relation.to_owned()];
        if !self.possible() {
            return notes;
        }
        if !self.lost.is_empty() {
            notes.push(format!(
                "It takes away {}, which this image does not have.",
                self.lost.join(" and ")
            ));
        }
        let doubt = self.doubt.map(|d| match d {
            Doubt::Board => {
                "The board does not say with which options it was built. If it has a route to a \
                 LAN host, only an image with the same route keeps it."
            }
            Doubt::Option => {
                "One of the two has an option that this version of sprout does not know. A newer \
                 sprout may know what changes."
            }
            Doubt::Route => {
                "Both have a route that was built in, and it can be another one in the image. Only \
                 whoever built the image knows."
            }
            Doubt::NewRoute => {
                "The image has a route to the LAN built in, which the board does not have now."
            }
        });
        notes.extend(doubt.map(str::to_owned));
        notes
    }
}
