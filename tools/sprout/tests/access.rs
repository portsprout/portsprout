//! What a simulated board shares of its LAN, through the functions and the command.
mod board;
mod network;

use std::net::{Ipv4Addr, SocketAddrV4};
use std::process::{Command, Output};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use network::{Board, Route};
use sprout::access::{self, Access, Edit, Plan, Sent, Service, State};
use sprout::remote::Remote;

/// A private address, as every host has to have
const HOST: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 20);
const OTHER: Ipv4Addr = Ipv4Addr::new(10, 0, 0, 21);
/// Another router, with the same name of the network
const ELSEWHERE: [u8; 6] = [2, 0, 0, 0, 0, 2];

fn play(route: Route) -> (Remote, Arc<Mutex<Board>>, String) {
    let (address, board) = Board {
        version: Some(("0.2.0".into(), 1, 8)),
        route: Some(route),
        ..Board::new()
    }
    .play();
    let mut remote = Remote::new(&address).unwrap();
    remote.pause = Duration::from_millis(20);
    (remote, board, address)
}

fn allow(host: Ipv4Addr, services: &[&str]) -> Edit {
    let services = services.iter().map(|s| Service::parse(s).unwrap());
    Edit::Allow {
        host,
        services: services.collect(),
        router: false,
    }
}

fn names(all: &[&str]) -> Vec<String> {
    all.iter().map(|s| s.to_string()).collect()
}

/// Carries out one change, as the command does.
fn change(board: &Remote, edit: Edit) -> Result<Access, String> {
    let plan = Plan::new(edit, &access::look(board)?)?;
    match access::send(board, &plan)? {
        Sent::Done(after) => Ok(after),
        Sent::Restarts => access::wait(board),
    }
}

fn lines(access: &Access) -> Vec<(String, bool)> {
    access::services(access.route.as_ref().unwrap())
}

#[test]
fn services_are_added_changed_and_removed() {
    let (r, board, _) = play(Route::new());
    let now = access::look(&r).unwrap();
    assert_eq!((now.state, &now.route), (State::Empty, &None));
    assert!(change(&r, Edit::Off).is_err());

    let now = change(&r, allow(HOST, &["443=Web", "udp:53"])).unwrap();
    assert_eq!(now.state, State::Open);
    let route = now.route.clone().unwrap();
    assert_eq!(
        (route.host, route.network.title()),
        (HOST, "example-wifi".into())
    );
    let web = ("  tcp 443    Web".to_owned(), true);
    let dns = ("  udp 53".to_owned(), true);
    assert_eq!(lines(&now), [web.clone(), dns.clone()]);

    // Another port of the same host, and a new name. The board does not restart.
    let started = board.lock().unwrap().started;
    let now = change(&r, allow(HOST, &["8080", "53=x", "443=Wiki"])).unwrap();
    let all: Vec<_> = lines(&now).into_iter().map(|l| l.0).collect();
    assert_eq!(
        all,
        [
            "  tcp 443    Wiki",
            "  udp 53",
            "  tcp 8080",
            "  tcp 53     x"
        ]
    );
    let now = change(&r, Edit::Disable(names(&["wiki", "udp:53"]))).unwrap();
    let on: Vec<_> = lines(&now).into_iter().map(|l| l.1).collect();
    assert_eq!(on, [false, false, true, true]);
    let refused = change(&r, Edit::Enable(names(&["53"]))).unwrap_err();
    assert!(refused.contains("more than one"), "{refused}");
    assert!(change(&r, Edit::Remove(names(&["21"]))).is_err());
    change(&r, Edit::Remove(names(&["tcp:53", "8080"]))).unwrap();
    assert_eq!(board.lock().unwrap().started, started);
    // None is on, so the route is off. Turning it on turns all of them on.
    let now = access::look(&r).unwrap();
    assert_eq!(now.state, State::Off);
    let now = change(&r, Edit::On).unwrap();
    assert!(lines(&now).iter().all(|l| l.1));

    let now = change(&r, Edit::Off).unwrap();
    assert_eq!(now.state, State::Off);
    // What was off does not come back unnoticed with another service.
    let now = change(&r, allow(HOST, &["22"])).unwrap();
    let on: Vec<_> = lines(&now).into_iter().map(|l| l.1).collect();
    assert_eq!(on, [false, false, true]);

    change(&r, Edit::On).unwrap();
    change(&r, Edit::Enable(names(&["wiki"]))).unwrap();
    let now = change(&r, Edit::Off).unwrap();
    assert!(lines(&now).iter().all(|l| !l.1));
    let now = change(&r, Edit::Enable(names(&["22"]))).unwrap();
    let on: Vec<_> = lines(&now).into_iter().map(|l| l.1).collect();
    assert_eq!(on, [false, false, true]);

    // One host only, so another one takes its place.
    let plan = Plan::new(allow(OTHER, &["80"]), &now).unwrap();
    assert_eq!(plan.replaced, Some(HOST));
    assert!(plan.question("cabin").join("\n").contains("are removed"));
    let now = change(&r, allow(OTHER, &["80"])).unwrap();
    assert_eq!(now.route.as_ref().unwrap().host, OTHER);
    assert_eq!(lines(&now), [("  tcp 80".to_owned(), true)]);
    // Without its last service nothing is left to keep.
    let now = change(&r, Edit::Remove(names(&["80"]))).unwrap();
    assert_eq!((now.state, now.route), (State::Empty, None));
}

#[test]
fn only_what_a_board_can_share() {
    let (r, board, _) = play(Route::new());
    for public in [
        Ipv4Addr::new(192, 0, 2, 10),
        Ipv4Addr::new(100, 64, 0, 15),
        Ipv4Addr::LOCALHOST,
    ] {
        assert!(change(&r, allow(public, &["80"])).is_err());
    }
    let nine: Vec<_> = (1..=9).map(|n| n.to_string()).collect();
    let nine: Vec<_> = nine.iter().map(|s| &s[..]).collect();
    change(&r, allow(HOST, &nine[..8])).unwrap();
    let refused = change(&r, allow(HOST, &["9"])).unwrap_err();
    assert!(refused.contains("at most 8"), "{refused}");
    for bad in [
        "",
        "0",
        "65536",
        "+80",
        "80-90",
        "icmp:1",
        "tcp:",
        "80=a name that is long",
        "80=\u{e5}",
        "80=\u{7}",
    ] {
        assert!(Service::parse(bad).is_err(), "{bad}");
    }
    // The board has the last word.
    for (rule, why) in [(14, "--router"), (12, "not on the network"), (99, "")] {
        board.lock().unwrap().route.as_mut().unwrap().refuses = rule;
        let refused = change(&r, Edit::Disable(names(&["1"]))).unwrap_err();
        assert!(refused.contains(why), "{refused}");
    }
}

/// The same name of a network, and the same address of another device
#[test]
fn another_network_needs_a_decision() {
    let (r, board, _) = play(Route::new());
    change(&r, allow(HOST, &["443=Web"])).unwrap();
    let here = |name: &str, router| {
        board.lock().unwrap().route.as_mut().unwrap().here = (name.into(), router);
        access::look(&r).unwrap()
    };
    let home = here("example-wifi", [2, 0, 0, 0, 0, 1]);
    assert_eq!(Plan::new(Edit::On, &home).unwrap().moved, None);

    let now = here("example-wifi", ELSEWHERE);
    assert_eq!(now.state, State::NeedsConfirmation);
    let plan = Plan::new(Edit::On, &now).unwrap();
    let text = plan.question("cabin").join("\n");
    assert!(text.contains("the same name and another router"), "{text}");
    // Nothing that takes away confirms the network.
    let two = Plan::new(allow(HOST, &["22"]), &now).unwrap();
    assert!(two.moved.is_some());
    assert!(change(&r, Edit::Remove(names(&["22"]))).is_err());
    let off = change(&r, Edit::Off).unwrap();
    assert_eq!(off.state, State::Off);

    // Back at home it is still off, and the network is known.
    let now = here("example-wifi", [2, 0, 0, 0, 0, 1]);
    assert_eq!(now.state, State::Off);
    assert_eq!(Plan::new(Edit::On, &now).unwrap().moved, None);
    change(&r, Edit::On).unwrap();

    let now = here("other-wifi", ELSEWHERE);
    assert_eq!(now.state, State::OtherNetwork);
    assert!(now.summary().contains("example-wifi") && now.summary().contains("other-wifi"));
    let plan = Plan::new(Edit::On, &now).unwrap();
    assert!(
        plan.question("cabin")
            .join("\n")
            .contains("the network example-wifi.")
    );
    // The permission to share a router does not move to another network.
    let mut router = now.clone();
    router.route.as_mut().unwrap().router = true;
    let on = Plan::new(Edit::On, &router).unwrap();
    assert!(!on.route.unwrap().router);
    let again = Edit::Allow {
        host: HOST,
        services: Vec::new(),
        router: true,
    };
    let again = Plan::new(again, &router).unwrap();
    assert!(again.warnings()[0].contains("others reach its settings"));
    // The board moved between the question and the answer.
    here("example-wifi", ELSEWHERE);
    assert!(access::send(&r, &plan).is_err());
    // A name cannot turn the direction of the text around it.
    let now = here("cabin\u{202e}", ELSEWHERE);
    assert!(now.summary().contains("cabin?"), "{}", now.summary());
    // No network, or a router that is not known yet
    for (name, router) in [("", [0; 6]), ("example-wifi", [0; 6])] {
        let now = here(name, router);
        assert!(Plan::new(Edit::On, &now).is_err());
    }
}

#[test]
fn a_change_from_two_places() {
    let (r, board, _) = play(Route::new());
    change(&r, allow(HOST, &["443=Web"])).unwrap();
    let old = access::look(&r).unwrap();
    change(&r, allow(HOST, &["22"])).unwrap();
    let late = Plan::new(Edit::Disable(names(&["web"])), &old).unwrap();
    let refused = access::send(&r, &late).unwrap_err();
    assert!(refused.contains("another place"), "{refused}");
    board.lock().unwrap().route.as_mut().unwrap().stores = false;
    let refused = change(&r, Edit::Off).unwrap_err();
    assert!(refused.contains("earlier settings hold again"), "{refused}");
    let refused = change(&r, allow(HOST, &["23"])).unwrap_err();
    assert!(refused.contains("Nothing more is open"), "{refused}");
}

#[test]
fn states_say_what_is_known() {
    let (r, board, _) = play(Route::new());
    change(&r, allow(HOST, &["443=Web"])).unwrap();
    let with = |set: &dyn Fn(&mut Route)| {
        set(board.lock().unwrap().route.as_mut().unwrap());
        access::look(&r).unwrap()
    };
    // Open is not the same as reachable.
    let now = with(&|_| {});
    assert!(now.evidence().unwrap().contains("Nothing has come from"));
    let now = with(&|r| r.answered = 70);
    assert!(now.evidence().unwrap().contains("last answered 1 min ago"));
    let now = with(&|r| r.open = 9);
    assert!(now.summary().contains("admin console") && now.evidence().is_none());
    let now = with(&|r| (r.open, r.heard) = (8, 360));
    assert!(now.summary().contains("not heard from the VPN for 6 min"));
    let now = with(&|r| r.heard = u32::MAX);
    assert!(now.summary().contains("after its start"));
    let now = with(&|r| r.open = 77);
    assert_eq!(now.state, State::Unknown);
    // A record of a later version is shown as it is: unknown. It can be replaced.
    let now = with(&|r| r.record[4] = 2);
    assert_eq!(now.route, None);
}

#[test]
fn boards_without_the_ability() {
    let look = |board: Board| {
        let (address, _board) = board.play();
        access::look(&Remote::new(&address).unwrap()).unwrap_err()
    };
    let version = |options| Some(("0.2.0".into(), 1, options));
    for version in [None, version(0)] {
        let why = look(Board {
            version,
            ..Board::new()
        });
        assert!(why.contains("needs a newer version"), "{why}");
    }
    let stranger = look(Board {
        version: version(8),
        managed: false,
        ..Board::new()
    });
    assert!(stranger.contains("may not be one of"), "{stranger}");
    for bytes in [&b""[..], &[0; 53], &[0; 60]] {
        // Nothing of a short answer is guessed.
        let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let bytes = [&(bytes.len() as u16).to_be_bytes(), bytes].concat();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let mut c = listener.accept().unwrap().0;
            c.read_exact(&mut [0; 5]).unwrap();
            c.write_all(&bytes).unwrap();
        });
        assert!(access::look(&Remote::new(&address).unwrap()).is_err());
    }
}

/// The counters of the board tell a refusal from an attempt that never came.
#[test]
fn verifying_needs_evidence() {
    let (r, board, _) = play(Route::new());
    change(&r, allow(HOST, &["443=Web", "udp:53"])).unwrap();
    // What happens to an attempt on the shared port and on the other one: whether it is
    // connected, and which counters rise.
    let tunnel = std::cell::Cell::new(true);
    let verify = |shared: (bool, &[usize]), other: (bool, &[usize])| {
        let reach = |a: SocketAddrV4| {
            assert_eq!(*a.ip(), HOST);
            let (connected, rise) = if a.port() == 443 { shared } else { other };
            let mut board = board.lock().unwrap();
            for &at in rise {
                board.route.as_mut().unwrap().counters[at] += 1;
            }
            match connected {
                true => Ok(tunnel.get()),
                false => Err(std::io::ErrorKind::TimedOut.into()),
            }
        };
        let found = access::verify(&r, reach).unwrap();
        assert_eq!((found.len(), found[1].good), (3, None));
        assert!(found[1].text.contains("UDP"));
        (found[0].good, found[2].good)
    };
    let (yes, no) = (Some(true), Some(false));
    assert_eq!(verify((true, &[0, 1]), (false, &[7])), (yes, yes));
    // The filter of the tailnet can refuse it first.
    assert_eq!(verify((true, &[0, 1]), (false, &[2])), (yes, yes));
    assert_eq!(verify((false, &[0]), (false, &[7])), (no, yes));
    assert_eq!(verify((false, &[9]), (false, &[7])), (no, yes));
    // On the same LAN both ports are reached without the board.
    assert_eq!(verify((true, &[]), (true, &[])), (None, None));
    // Somebody else uses the port through the board meanwhile.
    tunnel.set(false);
    assert_eq!(verify((true, &[0, 1]), (true, &[])), (None, None));
    tunnel.set(true);
    // Nothing arrives.
    assert_eq!(verify((false, &[]), (false, &[])), (no, None));
    // Somebody else uses the board at the same time.
    assert_eq!(verify((true, &[0, 1]), (false, &[0, 7])), (yes, None));

    change(&r, Edit::Off).unwrap();
    let refused = access::verify(&r, |_| panic!("nothing is open")).unwrap_err();
    assert!(refused.contains("Turned off"));
}

#[test]
fn the_command() {
    let (_, board, address) = play(Route::new());
    let folder = std::env::temp_dir().join(format!("sprout-access-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let sprout = |words: &[&str]| -> (bool, String) {
        let out: Output = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(["--offline", "access", &address])
            .args(words)
            .env("HOME", &folder)
            .env_remove("XDG_CONFIG_HOME")
            .env_remove("XDG_CACHE_HOME")
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.success(), String::from_utf8(text).unwrap())
    };
    let host = HOST.to_string();
    let (ok, text) = sprout(&[]);
    assert!(ok && text.contains("Nothing on the network"), "{text}");
    // Nobody can be asked here.
    let (ok, text) = sprout(&["allow", &host, "443=Web"]);
    assert!(!ok && text.contains("needs --yes"), "{text}");
    assert_eq!(
        board.lock().unwrap().route.as_ref().unwrap().record.len(),
        4
    );
    let (ok, text) = sprout(&["allow", &host, "443=Web", "--yes"]);
    assert!(ok && text.contains("tcp 443    Web"), "{text}");
    assert!(text.contains("The board restarts.") && text.contains("Open to everybody"));

    // Scripts agree to another network separately.
    board.lock().unwrap().route.as_mut().unwrap().here.1 = ELSEWHERE;
    let (ok, text) = sprout(&["on", "--yes"]);
    assert!(!ok && text.contains("--new-network"), "{text}");
    let (ok, _) = sprout(&["on", "--yes", "--new-network"]);
    assert!(ok);
    // Taking away needs no question.
    let (ok, text) = sprout(&["disable", "web"]);
    assert!(ok && text.contains("(turned off)"), "{text}");
    let (ok, text) = sprout(&["clear"]);
    assert!(!ok && text.contains("needs --yes"), "{text}");
    let (ok, _) = sprout(&["clear", "--yes"]);
    assert!(ok);
    let (ok, _) = sprout(&["allow", &host, "443=Web", "--yes"]);
    assert!(ok);
    let (ok, text) = sprout(&["remove", "web"]);
    assert!(ok && text.contains("Nothing on the network"), "{text}");
    assert_eq!(
        board.lock().unwrap().route.as_ref().unwrap().record.len(),
        4
    );
    std::fs::remove_dir_all(folder).unwrap();
}
