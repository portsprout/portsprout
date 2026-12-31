//! A simulated board that another program controls, for the tests of web/installer:
//!
//!     cargo run --example bench -- images FOLDER [NAME=VALUE ...]
//!     cargo run --example bench -- blank|tailscale|wireguard|other [NAME=VALUE ...]
//!
//! The first form writes an invented image of each service as a build folder. The second
//! one prints the port of a board. `version`, `age` (the security version), `options` and
//! `build` describe the program. `chip`, `security`, `signal` and `block`, the milliseconds that a
//! block takes, change the behaviour of the board. Each line on the standard input names a
//! file that gets a copy of the flash. An empty line on the output says that it is written.
#[path = "../tests/board/mod.rs"]
mod board;

use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use board::*;
use sha2::{Digest, Sha256};

struct Arguments(Vec<String>);

impl Arguments {
    fn get<T: FromStr>(&self, name: &str, default: T) -> T {
        let value = |a: &String| a.strip_prefix(name)?.strip_prefix('=')?.parse().ok();
        self.0.iter().find_map(value).unwrap_or(default)
    }

    /// An image with the version, the security version and the options of the arguments.
    fn image(&self, project: &str, size: usize) -> Vec<u8> {
        let build: u32 = self.get("build", 0x0123_4567);
        let version: String = self.get("version", "0.1.0".into());
        let mut b = image(project, build.to_be_bytes(), size);
        let end = b.len() - 32;
        put(&mut b, 48, version.as_bytes());
        put(&mut b, 288, b"PSPR");
        put(&mut b, 292, &self.get("age", 1u32).to_le_bytes());
        put(&mut b, 296, b"PSPO");
        put(&mut b, 300, &self.get("options", 0u32).to_le_bytes());
        let hash = Sha256::digest(&b[..end]);
        put(&mut b, end, &hash);
        b
    }

    fn images(&self, folder: &Path) -> std::io::Result<()> {
        for (name, size) in [("portsprout_air", IMAGE), (WIREGUARD, WIREGUARD_IMAGE)] {
            let folder = folder.join(name);
            let files = [
                (
                    "bootloader/bootloader.bin",
                    image("bootloader", [0; 4], 20832),
                ),
                ("partition_table/partition-table.bin", table(&PARTITIONS)),
                (&format!("{name}.bin"), self.image(name, size)),
            ];
            for (path, data) in files {
                let path = folder.join(path);
                std::fs::create_dir_all(path.parent().unwrap())?;
                std::fs::write(path, data)?;
            }
        }
        Ok(())
    }
}

fn main() -> std::io::Result<()> {
    let args = Arguments(std::env::args().skip(1).collect());
    let flash = match args.0.first().map(String::as_str) {
        Some("images") => return args.images(Path::new(&args.0[1])),
        Some("tailscale") => {
            let mut flash = installed_flash(0, [0; 4]);
            put(&mut flash, NVS, &tailscale_settings());
            put(&mut flash, SLOTS[0], &args.image("portsprout_air", IMAGE));
            flash
        }
        Some("wireguard") => {
            let mut flash = wireguard_flash([0; 4]);
            put(
                &mut flash,
                SLOTS[0],
                &args.image(WIREGUARD, WIREGUARD_IMAGE),
            );
            flash
        }
        Some("other") => foreign_flash(),
        _ => blank_flash(),
    };
    let board = SimulatedBoard::start(
        flash,
        Behaviour {
            block: Duration::from_millis(args.get("block", 0)),
            login: Duration::from_millis(1500),
            chip: args.get("chip", 5),
            security: args.get("security", 0),
            signal: args.get("signal", -63),
            ..Behaviour::default()
        },
    );
    println!("{}", board.path);
    for path in std::io::stdin().lines() {
        std::fs::write(path?, &*board.flash.lock().unwrap())?;
        println!();
    }
    Ok(())
}
