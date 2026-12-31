//! A simulated board that another program controls, for the tests of web/installer:
//!
//!     cargo run --example bench -- images FOLDER
//!     cargo run --example bench -- blank|tailscale|wireguard|other [NAME=NUMBER ...]
//!
//! The first form writes two invented images as build folders. The second one prints the
//! port of a board. `chip`, `security`, `signal` and `block`, the milliseconds that a
//! block takes, change its behaviour. Each line on the standard input names a file that gets
//! a copy of the flash. An empty line on the output says that it is written.
#[path = "../tests/board/mod.rs"]
mod board;

use std::path::Path;
use std::time::Duration;

use board::*;

fn images(folder: &Path) -> std::io::Result<()> {
    let build = [0xab, 0xcd, 0xef, 0x01];
    for (name, size) in [("portsprout_air", IMAGE), (WIREGUARD, WIREGUARD_IMAGE)] {
        let folder = folder.join(name);
        let files = [
            (
                "bootloader/bootloader.bin",
                image("bootloader", [0; 4], 20832),
            ),
            ("partition_table/partition-table.bin", table(&PARTITIONS)),
            (&format!("{name}.bin"), image(name, build, size)),
        ];
        for (path, data) in files {
            let path = folder.join(path);
            std::fs::create_dir_all(path.parent().unwrap())?;
            std::fs::write(path, data)?;
        }
    }
    Ok(())
}

fn main() -> std::io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let number = |name: &str| {
        let value = |a: &String| a.strip_prefix(name)?.strip_prefix('=')?.parse::<i64>().ok();
        args.iter().find_map(value)
    };
    let build = [0x01, 0x23, 0x45, 0x67];
    let flash = match args.first().map(String::as_str) {
        Some("images") => return images(Path::new(&args[1])),
        Some("tailscale") => {
            let mut flash = installed_flash(0, build);
            put(&mut flash, NVS, &tailscale_settings());
            flash
        }
        Some("wireguard") => wireguard_flash(build),
        Some("other") => foreign_flash(),
        _ => blank_flash(),
    };
    let board = SimulatedBoard::start(
        flash,
        Behaviour {
            block: Duration::from_millis(number("block").unwrap_or(0) as u64),
            login: Duration::from_millis(1500),
            chip: number("chip").unwrap_or(5) as u32,
            security: number("security").unwrap_or(0) as u32,
            signal: number("signal").unwrap_or(-63) as i8,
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
