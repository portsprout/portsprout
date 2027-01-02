//! Checks the files of one image by the rules of the page:
//!
//!     cargo run --example check -- BOOTLOADER PARTITION_TABLE IMAGE
use std::process::ExitCode;

use installer_rules::Installer;

fn main() -> ExitCode {
    let files: Vec<_> = std::env::args().skip(1).collect();
    let [bootloader, table, image] = &files[..] else {
        eprintln!("Give a bootloader, a partition table and an image.");
        return ExitCode::FAILURE;
    };
    let read = |path| std::fs::read(path).unwrap_or_default();
    let answer = Installer::default().release(&read(bootloader), &read(table), &read(image));
    print!("{answer}");
    if answer.starts_with("error") {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
