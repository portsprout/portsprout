//! A board that is reached through its tunnel, played by a thread.
use std::io::{ErrorKind, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use sprout::link::Report;
use sprout::remote::{Remote, Trouble, addresses, in_tailnet};
use sprout::secret::Secret;

/// Answers one request per connection, in the format of `firmware/air/src/serve.rs`.
struct Board {
    build: [u8; 4],
    /// The build after a restart, and how long the restart takes
    next: [u8; 4],
    restart: Duration,
    /// `None`: nobody manages it.
    managed: bool,
    started: Instant,
    image: Vec<u8>,
    accepts: bool,
    /// Closes the connection after so many bytes of an image.
    breaks: Option<usize>,
    network: Vec<u8>,
    managers: Vec<u8>,
}

impl Board {
    fn new() -> Self {
        Self {
            build: [1; 4],
            next: [2; 4],
            restart: Duration::ZERO,
            managed: true,
            started: Instant::now() - Duration::from_secs(300),
            image: Vec::new(),
            accepts: true,
            breaks: None,
            network: Vec::new(),
            managers: vec![100, 64, 0, 1],
        }
    }

    fn serve(&mut self, c: &mut TcpStream) -> std::io::Result<()> {
        let mut head = [0; 5];
        c.read_exact(&mut head)?;
        let n = u32::from_be_bytes(head[1..].try_into().unwrap()) as usize;
        let mut body = vec![0; if head[0] == b'U' { 0 } else { n }];
        c.read_exact(&mut body)?;
        match head[0] {
            b'I' => {
                let mut b = [0; 26];
                b[0] = 4;
                b[1..5].copy_from_slice(&[100, 64, 0, 2]);
                b[5..9].copy_from_slice(&150_000u32.to_be_bytes());
                b[9..13].copy_from_slice(&70_000u32.to_be_bytes());
                b[17] = -74i8 as u8;
                let up = self.started.elapsed().as_secs() as u32;
                b[18..22].copy_from_slice(&up.to_be_bytes());
                b[22..].copy_from_slice(&self.build);
                c.write_all(&b)
            }
            b'N' => {
                let mut b = [0; 32];
                b[..14].copy_from_slice(b"portsprout_air");
                c.write_all(&b)
            }
            _ if !self.managed => Ok(()),
            b'W' => {
                self.network = body;
                c.write_all(&[self.accepts as u8])
            }
            b'P' => {
                if self.accepts && !body.is_empty() {
                    self.managers = body;
                }
                let mut b = [0; 17];
                b[0] = self.accepts as u8;
                b[1..1 + self.managers.len()].copy_from_slice(&self.managers);
                c.write_all(&b)
            }
            b'U' => {
                self.image = vec![0; self.breaks.unwrap_or(n)];
                c.read_exact(&mut self.image)?;
                if self.breaks.is_some() {
                    return Ok(());
                }
                c.write_all(&[self.accepts as u8])?;
                if self.accepts {
                    thread::sleep(self.restart);
                    self.build = self.next;
                    self.started = Instant::now();
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

fn play(board: Board) -> (Remote, Arc<Mutex<Board>>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let address = listener.local_addr().unwrap().to_string();
    let board = Arc::new(Mutex::new(board));
    thread::spawn({
        let board = board.clone();
        move || {
            for c in listener.incoming() {
                let _ = board.lock().unwrap().serve(&mut c.unwrap());
            }
        }
    });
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
    let (_, board) = play(Board::new());
    let port = {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        thread::spawn(move || {
            for c in listener.incoming() {
                let _ = board.lock().unwrap().serve(&mut c.unwrap());
            }
        });
        port
    };
    let address = format!("127.0.0.1:{port}");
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
    assert!(run(&["status", "cabin"]).1.contains("build 01010101"));
    let line = format!("Cabin\t{address}\tTailscale\t01010101\tanswers\n");
    assert_eq!(run(&["devices"]), (true, line));
    assert!(run(&["forget", "Cabin"]).0);
    assert!(!run(&["forget", "Cabin"]).0);
    assert_eq!(run(&["devices"]), (true, String::new()));
    std::fs::remove_dir_all(folder).unwrap();
}
