//! A simulated board to try the tool without hardware. It prints the port:
//!
//!     cargo run --example board -- blank
//!     cargo run -- --port PORT --no-reset
//!
//! The first argument is `blank`, `tailscale`, `wireguard` or `other`. A second argument
//! `fails` makes the board fall silent once while it is written.
#[path = "../tests/board/mod.rs"]
mod board;

use std::time::Duration;

use board::*;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let has = |name: &str| args.iter().any(|a| a == name);
    let build = [0x01, 0x23, 0x45, 0x67];
    let flash = if has("tailscale") {
        let mut flash = installed_flash(0, build);
        put(&mut flash, NVS, &tailscale_settings());
        flash
    } else if has("wireguard") {
        wireguard_flash(build)
    } else if has("other") {
        foreign_flash()
    } else {
        blank_flash()
    };
    let behaviour = Behaviour {
        block: Duration::from_millis(600),
        dies_after: has("fails").then_some(10),
        pace: Duration::from_millis(500),
        login: Duration::from_secs(8),
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(flash, behaviour);
    println!("{}", board.path);
    loop {
        std::thread::park();
    }
}
