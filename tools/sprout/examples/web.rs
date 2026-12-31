//! Simulated boards to try `sprout web` without hardware: one on USB and five that are
//! reached through a tunnel. It prints the command that uses them and nothing else:
//!
//!     cargo build
//!     cargo run --example web -- blank
//!
//! The arguments are those of the example `board`. With `silent`, the board on USB does not
//! answer through its tunnel after the installation. The passphrase of the network is
//! `not a secret`.
#[path = "../tests/board/mod.rs"]
mod board;
#[path = "../tests/network/mod.rs"]
mod network;

use std::time::Duration;

use sprout::flash::Program;
use sprout::remote;
use sprout::store::{self, Store};
use sprout::version::Build;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let folder = std::env::temp_dir().join(format!("sprout-example-{}", std::process::id()));
    let new = [0x2c, 0x91, 0x5f, 0x7d];
    board::build_images(&folder, new, "0.2.0");
    let store = Store::at(folder.join("portsprout/devices"));
    let note = |name: &str, signal, old: [u8; 4], version: Option<(&str, u32)>| {
        let (address, _) = network::Board {
            build: old,
            version: version.map(|(v, options)| (v.to_owned(), 1, options)),
            next: new,
            restart: Duration::from_secs(5),
            signal,
            block: Duration::from_millis(400),
            ..network::Board::new()
        }
        .play();
        let change = store.change(|all| {
            store::remember(all, &address, &Build::default());
            store::add_network(all, &address, &format!("Example {name}"));
            store::rename(all, &address, name).unwrap();
        });
        change.unwrap();
    };
    let old = [0x01, 0x23, 0x45, 0x67];
    note("Home", -52, new, Some(("0.2.0", 0)));
    note("Garage", -74, old, Some(("0.1.0", 0)));
    // One from before versions, and one with a route to a LAN host
    note("Office", -61, old, None);
    note("Cabin", -58, old, Some(("0.1.0", 1)));
    let usb = board::example(&args);
    // The board on USB says that this is its address.
    usb.behaviour.lock().unwrap().address = Some([127, 0, 0, 1]);
    let air = network::Board {
        build: new,
        ..network::Board::new()
    };
    let silent = args.iter().any(|a| a == "silent");
    let air = (!silent).then(|| air.play_at(remote::PORT)).flatten();
    let program = std::env::current_exe().unwrap();
    println!(
        "cd {0} && XDG_CONFIG_HOME={0} {1}/sprout web --port {2} --no-reset",
        folder.display(),
        program.ancestors().nth(2).unwrap().display(),
        usb.path
    );
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let program = board::examined(&usb.flash.lock().unwrap()).program;
        if let (Program::Portsprout { service, .. }, Some((_, air))) = (program, &air) {
            air.lock().unwrap().project = service.project;
        }
    }
}
