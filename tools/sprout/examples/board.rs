//! A simulated board to try the tool without hardware. It prints the port:
//!
//!     cargo run --example board -- blank
//!     cargo run -- --port PORT --no-reset
//!
//! The first argument is `blank`, `tailscale`, `wireguard` or `other`. A second argument
//! `fails` makes the board fall silent once while it is written.
#[path = "../tests/board/mod.rs"]
mod board;

use board::example;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    println!("{}", example(&args).path);
    loop {
        std::thread::park();
    }
}
