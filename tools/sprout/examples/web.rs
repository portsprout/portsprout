//! Simulated boards to try `sprout web` without hardware: one on USB and six that are
//! reached through a tunnel, with a server that plays GitHub. It prints the command that
//! uses them and nothing else:
//!
//!     cargo build
//!     cargo run --example web -- blank
//!
//! The arguments are those of the example `board`. With `silent`, the board on USB does not
//! answer through its tunnel after the installation. The passphrase of the network is
//! `not a secret`.
#[path = "../tests/board/mod.rs"]
mod board;
#[path = "../tests/github/mod.rs"]
mod github;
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
    let old = [0x01, 0x23, 0x45, 0x67];
    board::build_images(&folder, new, "0.3.0-dev");
    let github = github::GitHub::start();
    let releases = [
        ("0.3.0-rc.1", "2027-03-01", [0x9d, 0x1f, 0x02, 0x6e]),
        ("0.2.0", "2027-02-20", [0x6b, 0x3e, 0x91, 0x5c]),
        ("0.1.0", "2027-01-15", old),
    ];
    for (version, date, build) in releases {
        github.publish(version, date, build, 1);
    }
    github.list(&releases.map(|r| r.0));
    let store = Store::at(folder.join("portsprout/devices"));
    let note = |name: &str, signal, old: [u8; 4], version: Option<(&str, u32)>, route| {
        let (address, _) = network::Board {
            build: old,
            version: version.map(|(v, options)| (v.to_owned(), 1, options)),
            // An earlier one does not say how its tunnel is protected.
            tunnel: version.filter(|(v, _)| *v == "0.2.0").map(|_| [1, 1]),
            restart: Duration::from_secs(5),
            signal,
            block: Duration::from_millis(400),
            route,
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
    note("Home", -52, releases[1].2, Some(("0.2.0", 0)), None);
    note("Garage", -74, old, Some(("0.1.0", 0)), None);
    // One from before versions, and one with a route to a LAN host
    note("Office", -61, old, None, None);
    note("Cabin", -58, old, Some(("0.1.0", 1)), None);
    // One that can store a route, and has none yet
    let route = Some(network::Route::new());
    note("Workshop", -57, releases[1].2, Some(("0.2.0", 8)), route);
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
        "cd {0} && XDG_CONFIG_HOME={0} XDG_CACHE_HOME={0}/cache SPROUT_GITHUB={3} \
         {1}/sprout web --port {2} --no-reset",
        folder.display(),
        program.ancestors().nth(2).unwrap().display(),
        usb.path,
        github.url
    );
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let program = board::examined(&usb.flash.lock().unwrap()).program;
        if let (Program::Portsprout { service, .. }, Some((_, air))) = (program, &air) {
            air.lock().unwrap().project = service.project;
        }
    }
}
