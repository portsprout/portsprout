//! A board that is reached through its tunnel, played by a thread.
mod board;
mod network;

use std::io::ErrorKind;
use std::net::{Ipv4Addr, TcpListener};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use network::Board;
use sprout::link::Report;
use sprout::remote::{Remote, Trouble, addresses, in_tailnet};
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
fn an_update_ends_when_the_new_version_answers() {
    let (r, board) = play(Board {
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
        next: [1; 4],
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
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(args)
            .env("XDG_CONFIG_HOME", &folder)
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
    let line = format!("Cabin\t{address}\tTailscale\t01010101\tanswers\t\n");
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
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_sprout"))
            .args(["update", address])
            .args(args)
            .current_dir(&folder)
            .env("XDG_CONFIG_HOME", &folder)
            .output()
            .unwrap();
        let text = [out.stdout, out.stderr].concat();
        (out.status.success(), String::from_utf8(text).unwrap())
    };
    let play = |version: Option<(&str, u32, u32)>| {
        let version = version.map(|(v, s, o)| (v.to_owned(), s, o));
        Board {
            version,
            next: new,
            ..Board::new()
        }
        .play()
    };
    // The board, the image, what is written after the board, and what the program says
    #[rustfmt::skip]
    let cases = [
        (Some(("0.1.0", 1, 0)), "0.2.0", &[][..], true, "The board runs version 0.2.0 and keeps it."),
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
        (Some(("0.1.0", 1, 1)), "0.2.0", &[], false, "add --remove-options."),
        (Some(("0.1.0", 1, 1)), "0.2.0", &["--remove-options"], true, "takes away the route"),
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
