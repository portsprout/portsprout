//! A board that is reached through its tunnel, played by a thread.
mod board;
mod github;
mod network;

use std::io::{ErrorKind, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use network::Board;
use sprout::link::Report;
use sprout::remote::{KeyExchange, Remote, Trouble, Tunnel, addresses, in_tailnet};
use sprout::secret::Secret;

fn play(board: Board) -> (Remote, Arc<Mutex<Board>>) {
    let (address, board) = board.play();
    let mut remote = Remote::new(&address).unwrap();
    remote.pause = Duration::from_millis(20);
    (remote, board)
}

#[test]
fn a_board_reports_its_state() {
    let (r, _) = play(Board::new());
    let i = r.info().unwrap();
    let online = Report::Online {
        address: [100, 64, 0, 2],
        signal: Some(-74),
    };
    assert_eq!(i.report, online);
    assert_eq!((i.free, i.lowest, i.signal), (150_000, 70_000, -74));
    assert_eq!(i.build, "01010101");
    assert!(i.uptime >= Duration::from_secs(300));
    assert_eq!(r.project().unwrap(), "portsprout_air");
    // An early board closes the connection at the question for its version.
    let (project, i) = r.look().unwrap();
    assert_eq!(
        (&project[..], &i.version[..], i.security, i.options),
        ("portsprout_air", "", None, None)
    );

    let (r, _) = play(Board {
        version: Some(("0.2.0".into(), 3, 1 << 31)),
        ..Board::new()
    });
    let (_, i) = r.look().unwrap();
    assert_eq!(
        (&i.version[..], i.security, i.options),
        ("0.2.0", Some(3), Some(1 << 31))
    );
}

#[test]
fn a_board_says_how_its_tunnel_is_protected() {
    let tunnel = |answer| {
        let (r, _) = play(Board {
            version: Some(("0.2.0".into(), 1, 0)),
            tunnel: answer,
            ..Board::new()
        });
        r.look().unwrap().1.tunnel
    };
    let (hybrid, preshared) = (Some(KeyExchange::Hybrid), Some(KeyExchange::PresharedKey));
    for (answer, session, policy) in [
        (Some([1, 1]), hybrid, hybrid),
        (Some([2, 2]), preshared, preshared),
        // No session with this computer: the policy does not stand for it.
        (Some([0, 1]), None, hybrid),
        // From a later version
        (Some([7, 8]), None, None),
        // An earlier version. Its service does not tell what it accepts.
        (None, None, None),
    ] {
        assert_eq!(tunnel(answer), Tunnel { session, policy }, "{answer:?}");
    }
}

#[test]
fn an_update_ends_when_the_new_version_answers() {
    let (r, board) = play(Board {
        next: Some([2; 4]),
        restart: Duration::from_millis(300),
        ..Board::new()
    });
    let image: Vec<u8> = (0..100_000u32).map(|i| i as u8).collect();
    let mut progress = Vec::new();
    r.update(&image, "02020202", |n| progress.push(n)).unwrap();
    assert_eq!(board.lock().unwrap().image, image);
    assert!(progress.is_sorted() && progress.last() == Some(&image.len()));
}

#[test]
fn a_failed_update_has_a_reason() {
    let image = vec![7; 4 << 20];
    let update = |board| play(board).0.update(&image, "02020202", |_| {});
    let refusing = Board {
        accepts: false,
        ..Board::new()
    };
    assert_eq!(update(refusing), Err(Trouble::Refused));
    let returning = Board {
        next: Some([1; 4]),
        ..Board::new()
    };
    // The start has to be less than a second ago, in whole seconds.
    assert_eq!(update(returning), Err(Trouble::Returned));
    let breaking = Board {
        breaks: Some(100_000),
        ..Board::new()
    };
    assert!(matches!(update(breaking), Err(Trouble::Stopped(n)) if n < image.len()));
}

#[test]
fn settings_are_sent_and_answered() {
    let (r, board) = play(Board::new());
    let passphrase = Secret::new(b"not a secret".to_vec());
    r.add_network("example-wifi", &passphrase).unwrap();
    assert_eq!(
        board.lock().unwrap().network,
        b"\x0cexample-wifinot a secret"
    );
    let one = Ipv4Addr::new(100, 64, 0, 1);
    let two = Ipv4Addr::new(100, 64, 0, 3);
    assert_eq!(r.managers(&[]), Ok(vec![one]));
    assert_eq!(r.managers(&[two, one]), Ok(vec![two, one]));

    board.lock().unwrap().accepts = false;
    assert_eq!(r.managers(&[two]), Err(Trouble::Refused));
    assert_eq!(
        r.add_network("example-wifi", &passphrase),
        Err(Trouble::Refused)
    );
    board.lock().unwrap().managed = false;
    assert_eq!(r.managers(&[]), Err(Trouble::NotAllowed));
}

#[test]
fn nobody_answers() {
    let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let r = Remote::new(&format!("127.0.0.1:{port}")).unwrap();
    assert_eq!(
        r.info(),
        Err(Trouble::NoAnswer(ErrorKind::ConnectionRefused))
    );
    assert!(matches!(
        Remote::new("no such name"),
        Err(Trouble::UnknownName)
    ));
}

#[test]
fn lists_of_addresses() {
    let a = Ipv4Addr::new(100, 64, 0, 15);
    let b = Ipv4Addr::new(192, 0, 2, 1);
    assert_eq!(addresses(""), Some(vec![]));
    assert_eq!(addresses(" 100.64.0.15,"), Some(vec![a]));
    assert_eq!(
        addresses("100.64.0.15, 192.0.2.1 100.64.0.15"),
        Some(vec![a, b])
    );
    for bad in [
        "100.64.0",
        "0.0.0.0",
        "board",
        "192.0.2.1 192.0.2.2 192.0.2.3 192.0.2.4 192.0.2.5",
    ] {
        assert_eq!(addresses(bad), None, "{bad}");
    }
    assert!(in_tailnet(a) && in_tailnet([100, 127, 255, 254].into()));
    assert!(!in_tailnet([100, 128, 0, 1].into()) && !in_tailnet(b));
}

/// The program itself: what a board answers is in the list afterwards.
#[test]
fn commands_note_the_board() {
    let folder = std::env::temp_dir().join(format!("sprout-list-{}", std::process::id()));
    let (address, _) = Board::new().play();
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(args)
            .arg("--offline")
            .env("XDG_CONFIG_HOME", &folder)
            .env("XDG_CACHE_HOME", &folder)
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8(out.stdout).unwrap())
    };
    assert_eq!(run(&["devices"]), (true, String::new()));
    assert!(run(&["status", &address]).0);
    assert!(run(&["rename", &address, "Cabin"]).0);
    assert!(
        run(&["status", "cabin"])
            .1
            .contains("build 01010101, without a version")
    );
    assert!(
        run(&["status", "cabin"])
            .1
            .contains("\nTunnel: Key exchange not known\nFree")
    );
    let line = format!("Cabin\t{address}\tTailscale\t01010101\tanswers\t\t\n");
    assert_eq!(run(&["devices"]), (true, line));
    let (forgotten, text) = run(&["forget", "Cabin"]);
    assert!(forgotten && text.contains("keeps its\naccess to the VPN"));
    assert!(text.contains("Tailscale: remove") && !text.contains("WireGuard"));
    assert!(!run(&["forget", "Cabin"]).0);
    assert_eq!(run(&["devices"]), (true, String::new()));
    std::fs::remove_dir_all(folder).unwrap();
}

/// `sprout update` with an image that was built on this computer, and with files
#[test]
fn the_command_updates_only_as_asked() {
    let folder = std::env::temp_dir().join(format!("sprout-update-{}", std::process::id()));
    let new = [0x2c, 0x91, 0x5f, 0x7d];
    let run = |version: &str, address: &str, args: &[&str]| {
        board::build_images(&folder, new, version);
        let out = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(["update", address])
            .args(args)
            .arg("--offline")
            .current_dir(&folder)
            .env("XDG_CONFIG_HOME", &folder)
            .env("XDG_CACHE_HOME", &folder)
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.success(), String::from_utf8(text).unwrap())
    };
    let play = |version: Option<(&str, u32, u32)>| {
        let version = version.map(|(v, s, o)| (v.to_owned(), s, o));
        Board {
            version,
            next: Some(new),
            ..Board::new()
        }
        .play()
    };
    // The board, the image, what is written after the board, and what the program says
    #[rustfmt::skip]
    let cases = [
        (Some(("0.1.0", 1, 0)), "0.2.0", &["local"][..], true, "The board runs version 0.2.0 and keeps it."),
        // The image says that it is a release, but nobody has published it.
        (Some(("0.1.0", 1, 0)), "0.2.0", &[], false, "is not among the releases"),
        // Not newer, or nobody can tell: nothing happens by itself.
        (None, "0.2.0", &[], false, "There is no newer release"),
        (None, "", &[], false, "sprout cannot tell which one is newer"),
        (Some(("0.1.0", 1, 0)), "0.2.0-dev", &[], false, "write local after the board"),
        (Some(("0.3.0", 1, 0)), "0.2.0", &[], false, "It is older"),
        // A board that does not say what it can do needs a confirmation.
        (None, "0.2.0", &["local"], false, "add --remove-options."),
        (None, "0.2.0", &["local", "--remove-options"], true, "does not say with which options"),
        (Some(("0.1.0-dev", 1, 0)), "0.1.0-dev", &["local"], true, "another build of the same version"),
        // An older version and lost options need their word.
        (Some(("0.3.0", 1, 0)), "0.2.0", &["local"], false, "add --downgrade."),
        (Some(("0.3.0", 1, 0)), "0.2.0", &["local", "--downgrade"], true, "version 0.2.0"),
        (Some(("0.1.0", 1, 1)), "0.2.0", &["local"], false, "add --remove-options."),
        (Some(("0.1.0", 1, 1)), "0.2.0", &["local", "--remove-options"], true, "takes away the route"),
        (Some(("0.3.0", 1, 1)), "0.2.0", &["local", "--downgrade"], false, "add --downgrade --remove-options."),
        // Nothing gets around the security version.
        (Some(("0.1.0", 2, 0)), "0.2.0", &["local", "--downgrade", "--remove-options"], false, "The board refuses it"),
    ];
    for (board, version, args, done, says) in cases {
        let (address, board) = play(board);
        let (ok, text) = run(version, &address, args);
        assert!(
            ok == done && text.contains(says),
            "{version} {args:?}: {text}"
        );
        assert_eq!(
            board.lock().unwrap().image.is_empty(),
            !done,
            "{version} {args:?}"
        );
    }
    let file =
        folder.join("firmware/air/build-portsprout_air_wireguard/portsprout_air_wireguard.bin");
    let (address, board) = play(None);
    let (ok, text) = run("0.2.0", &address, &[file.to_str().unwrap()]);
    assert!(!ok && text.contains("the image is WireGuard"), "{text}");
    assert!(board.lock().unwrap().image.is_empty());
    std::fs::remove_dir_all(folder).unwrap();
}

#[cfg(feature = "online")]
#[test]
fn the_commands_know_the_published_versions() {
    let folder = std::env::temp_dir().join(format!("sprout-published-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let github = github::GitHub::start();
    let none = Command::new(env!("CARGO_BIN_EXE_sprout"))
        .arg("versions")
        .env("XDG_CONFIG_HOME", &folder)
        .env("XDG_CACHE_HOME", folder.join("none"))
        .env("SPROUT_GITHUB", &github.url)
        .output()
        .unwrap();
    assert_eq!(none.stdout, b"No version is published yet.\n");
    let asked = github.count();
    github.publish("0.1.0", "2027-01-15", [1; 4], 1);
    github.publish("0.2.0", "2027-02-20", [2; 4], 1);
    github.publish("0.3.0-rc.1", "2027-03-01", [3; 4], 1);
    github.list(&["0.1.0", "0.2.0", "0.3.0-rc.1"]);
    let run = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(args)
            .current_dir(&folder)
            .env("XDG_CONFIG_HOME", &folder)
            .env("XDG_CACHE_HOME", folder.join("cache"))
            .env("SPROUT_GITHUB", &github.url)
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.success(), String::from_utf8(text).unwrap())
    };
    let (address, board) = Board {
        version: Some(("0.1.0".into(), 1, 0)),
        ..Board::new()
    }
    .play();
    let lines = |text: &str| -> Vec<Vec<String>> {
        let words = |l: &str| {
            l.split("  ")
                .filter(|w| !w.is_empty())
                .map(|w| w.trim().into())
                .collect()
        };
        text.lines().map(words).collect()
    };
    // Status shows what is known already and asks nobody.
    assert!(!run(&["status", &address]).1.contains("ready") && github.count() == asked);
    let (_, text) = run(&["versions"]);
    assert_eq!(
        lines(&text),
        [
            [
                "Version 0.3.0-rc.1",
                "2027-03-01, pre-release",
                "Tailscale, WireGuard"
            ],
            ["Version 0.2.0", "2027-02-20", "Tailscale, WireGuard"],
            ["Version 0.1.0", "2027-01-15", "Tailscale, WireGuard"],
        ]
    );
    let (_, text) = run(&["versions", &address]);
    assert_eq!(lines(&text)[2], ["Version 0.2.0", "2027-02-20", "Newer"]);
    assert_eq!(
        lines(&text)[3],
        ["Version 0.1.0", "2027-01-15", "On the board"]
    );
    board.lock().unwrap().tunnel = Some([1, 1]);
    let (_, text) = run(&["status", &address]);
    assert!(text.contains("Version 0.2.0 is ready to install"));
    assert!(
        text.contains(
            "\nTunnel: Hybrid (X25519 and ML-KEM-768)\nAccepts: Only hybrid key exchange\n"
        )
    );
    let line = format!("\t{address}\tTailscale\t01010101\tanswers\t0.1.0\t0.2.0\n");
    assert!(run(&["devices"]).1.ends_with(&line));

    assert!(
        run(&["update", &address, "0.9.0"])
            .1
            .contains("Version 0.9.0 is not published")
    );
    let (ok, text) = run(&["update", &address]);
    assert!(
        ok && text.contains("The board runs version 0.2.0 and keeps it."),
        "{text}"
    );
    assert!(
        run(&["update", &address])
            .1
            .contains("already runs version 0.2.0")
    );
    let (ok, text) = run(&["update", &address, "v0.1.0"]);
    assert!(!ok && text.contains("add --downgrade."), "{text}");
    assert!(run(&["update", &address, "0.1.0", "--downgrade"]).0);
    assert_eq!(board.lock().unwrap().version, Some(("0.1.0".into(), 1, 0)));
    // The list was asked for once in a minute, and each file once.
    assert_eq!(github.count(), asked + 1 + 3 + 2);
    std::fs::remove_dir_all(folder).unwrap();
}

#[cfg(not(feature = "online"))]
#[test]
fn a_build_without_network_access_asks_nobody() {
    let folder = std::env::temp_dir().join(format!("sprout-offline-{}", std::process::id()));
    let github = github::GitHub::start();
    let run = |argument: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_sprout"))
            .arg(argument)
            .env("XDG_CONFIG_HOME", &folder)
            .env("XDG_CACHE_HOME", &folder)
            .env("SPROUT_GITHUB", &github.url)
            .output()
            .unwrap();
        String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
    };
    assert!(run("--version").contains("without access to GitHub"));
    assert_eq!(run("versions"), "No version is known.\n");
    assert_eq!(github.count(), 0);
}

/// A board that sends one byte at a time does not hold a request open.
#[test]
fn a_slow_answer_ends() {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    std::thread::spawn(move || {
        let mut c = listener.accept().unwrap().0;
        while c.write_all(&[1]).is_ok() {
            std::thread::sleep(Duration::from_millis(500));
        }
    });
    let start = std::time::Instant::now();
    let answer = Remote::new(&address).unwrap().route(&[]);
    assert!(matches!(answer, Err(Trouble::NoAnswer(_))), "{answer:?}");
    assert!(start.elapsed() < Duration::from_secs(20));
}
