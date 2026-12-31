//! Images and backups on this computer.
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use crate::flash::{Boot, ImageError, Release};
use crate::secret::Secret;
use crate::wireguard::{self, Problem, Tunnel};

/// No image for a 4 MB flash is larger.
const LARGEST: u64 = 4 << 20;
/// Far more than a WireGuard configuration has.
const LARGEST_TEXT: u64 = 64 << 10;

#[derive(Debug, PartialEq)]
pub enum LoadError {
    Io(io::ErrorKind),
    Image(ImageError),
}

fn read(path: &Path) -> Result<Vec<u8>, LoadError> {
    let size = fs::metadata(path).map_err(|e| LoadError::Io(e.kind()))?;
    if !size.is_file() || size.len() > LARGEST {
        return Err(LoadError::Image(ImageError::NotAnImage));
    }
    fs::read(path).map_err(|e| LoadError::Io(e.kind()))
}

/// Loads an application image, with bootloader and partition table if it lies in
/// a build folder.
pub fn load(path: &Path) -> Result<Release, LoadError> {
    let image = read(path)?;
    let folder = path.parent().unwrap_or(Path::new(""));
    let boot = match (
        read(&folder.join("bootloader/bootloader.bin")),
        read(&folder.join("partition_table/partition-table.bin")),
    ) {
        (Ok(b), Ok(t)) => Some(Boot::new(&b, &t).map_err(LoadError::Image)?),
        _ => None,
    };
    Release::new(&image, boot).map_err(LoadError::Image)
}

#[derive(Debug, PartialEq)]
pub enum TunnelError {
    Io(io::ErrorKind),
    TooLarge,
    Problem(Problem),
}

/// Loads a WireGuard configuration. The text is wiped, because it holds a key.
pub fn load_tunnel(path: &Path) -> Result<(Secret, Tunnel), TunnelError> {
    let failed = |e: io::Error| TunnelError::Io(e.kind());
    let size = fs::metadata(path).map_err(failed)?;
    if !size.is_file() || size.len() > LARGEST_TEXT {
        return Err(TunnelError::TooLarge);
    }
    // A buffer that grows while it is filled would leave copies behind.
    let mut text = Secret::new(vec![0; size.len() as usize]);
    let mut file = File::open(path).map_err(failed)?;
    file.read_exact(text.bytes_mut()).map_err(failed)?;
    wireguard::parse(text.bytes()).map_err(TunnelError::Problem)
}

/// The newest image of every service in the build folders of the repository
/// around one of the `starts`.
pub fn built(starts: &[PathBuf]) -> Vec<Release> {
    let Some(firmware) = starts
        .iter()
        .flat_map(|s| s.ancestors())
        .map(|a| a.join("firmware"))
        .find(|f| f.is_dir())
    else {
        return Vec::new();
    };
    let list = |dir: &Path| -> Vec<PathBuf> {
        let entries = fs::read_dir(dir).into_iter().flatten().flatten();
        entries.map(|e| e.path()).collect()
    };
    let mut images: Vec<_> = list(&firmware)
        .iter()
        .flat_map(|project| list(project))
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| n.as_encoded_bytes().starts_with(b"build"))
        })
        .flat_map(|build| list(&build))
        .filter(|p| p.extension().is_some_and(|e| e == "bin"))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    images.sort_by(|a, b| b.cmp(a));
    let mut found: Vec<Release> = Vec::new();
    for (_, path) in images {
        if let Ok(r) = load(&path)
            && found.iter().all(|f| f.service != r.service)
        {
            found.push(r);
        }
    }
    found.sort_by_key(|r| r.service.name);
    found
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

/// Replaces a leading `~/`, as a shell does.
pub fn expand(text: &str) -> PathBuf {
    match (text.strip_prefix("~/"), home()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(text),
    }
}

/// A file name in the home folder that is not taken.
pub fn free_backup() -> String {
    (1..)
        .map(|n| match n {
            1 => "~/portsprout-backup.bin".to_owned(),
            n => format!("~/portsprout-backup-{n}.bin"),
        })
        .find(|p| fs::symlink_metadata(expand(p)).is_err())
        .unwrap()
}

/// Creates a new file that only this user can read.
pub fn create_private(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}
