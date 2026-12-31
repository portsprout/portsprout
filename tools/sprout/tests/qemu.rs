//! Tests with real builds of the firmware in the ESP32-C3 emulator of Espressif.
//! `AIR_BUILD` is the build folder of either service. The download mode is the ROM
//! code of the chip:
//!
//!     QEMU=qemu-system-riscv32 AIR_BUILD=../../firmware/air/build \
//!         cargo test --test qemu installs -- --ignored
//!
//! The conversation needs a build with `-D AIR_EMULATED=ON`, whose network is the
//! emulated Ethernet. It reaches nothing outside of the emulator:
//!
//!     QEMU=qemu-system-riscv32 AIR_BUILD=/tmp/air-emulated \
//!         cargo test --test qemu gets -- --ignored
mod board;

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use board::*;
use sprout::device::{Device, Port};
use sprout::files;
use sprout::flash::{Plan, Program, Settings};
use sprout::link::{Network, Report};
use sprout::reset;
use sprout::secret::Secret;
use sprout::service::{Access, SERVICES, Service};
use sprout::store::Store;
use sprout::usb::Usb;
use sprout::work::{News, Task, examine, install, run};

/// The strapping pins select download mode.
const DOWNLOAD: [&str; 2] = [
    "-global",
    "driver=esp32c3.gpio,property=strap_mode,value=0x02",
];

struct Emulator {
    process: Child,
    port: Port,
}

impl Emulator {
    fn start(flash: &Path, options: &[&str]) -> Self {
        let qemu = std::env::var("QEMU").expect("QEMU");
        let mut process = Command::new(qemu)
            .args(["-nographic", "-machine", "esp32c3", "-monitor", "none"])
            .args(options)
            .arg("-drive")
            .arg(format!("file={},if=mtd,format=raw", flash.display()))
            .args(["-serial", "pty"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut output = BufReader::new(process.stdout.take().unwrap());
        while !line.contains("/dev/") {
            line.clear();
            assert!(output.read_line(&mut line).unwrap() > 0, "no port");
        }
        let path = line.split(' ').find(|w| w.starts_with("/dev/")).unwrap();
        let port = Port {
            path: path.trim().into(),
            serial: None,
        };
        Self { process, port }
    }
}

impl Drop for Emulator {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}

struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        let name = format!("sprout-qemu-{}", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn build() -> PathBuf {
    PathBuf::from(std::env::var("AIR_BUILD").expect("AIR_BUILD"))
}

/// The service whose application is in the build folder, and its image.
fn application(build: &Path, suffix: &str) -> (&'static Service, PathBuf) {
    SERVICES
        .iter()
        .map(|s| (s, build.join(format!("{}{suffix}.bin", s.project))))
        .find(|(_, p)| p.exists())
        .expect("an application in AIR_BUILD")
}

#[test]
#[ignore = "needs QEMU and a build of the firmware"]
fn installs_updates_and_saves_in_the_emulator() {
    let (service, path) = application(&build(), "");
    let release = files::load(&path).unwrap();
    assert_eq!(release.service, service);
    let folder = Folder::new();
    let flash = folder.0.join("flash.img");
    std::fs::write(&flash, vec![0xff; 4 << 20]).unwrap();
    let emulator = Emulator::start(&flash, &DOWNLOAD);
    let mut usb = Usb::new(Some(emulator.port.path.clone()), true);
    let (news, heard) = channel();
    let stop = AtomicBool::new(false);
    let check = |board: Result<_, _>| board.map_err(|e| format!("{e:?}"));

    let board = check(examine(&mut usb, emulator.port.clone())).unwrap();
    assert!(board.is_blank());
    assert_eq!(board.program, Program::Nothing);
    let first = Plan::new(&board, &release, false).unwrap();
    assert_eq!(first.target, 0);
    install(&mut usb, &first, &news, &stop).unwrap();

    // The next version goes to the other slot and leaves the rest alone.
    let board = check(examine(&mut usb, emulator.port.clone())).unwrap();
    assert!(matches!(
        &board.program,
        Program::Portsprout { service: s, build } if *s == service && *build == release.build
    ));
    let second = Plan::new(&board, &release, true).unwrap();
    assert_eq!((second.target, second.keeps_previous), (1, true));
    assert_eq!(second.steps.len(), first.steps.len() - 9 + 2);
    install(&mut usb, &second, &news, &stop).unwrap();
    drop(heard);

    // The backup is what the emulator holds.
    let copy = folder.0.join("backup.bin");
    let (tasks, list) = channel();
    let (news, _heard) = channel();
    tasks
        .send(Task::Backup {
            path: copy.clone(),
            size: 4 << 20,
        })
        .unwrap();
    drop(tasks);
    run(&mut usb, &list, &news, &stop);
    let _ = usb.restart();
    drop(emulator);
    let (copy, real) = (std::fs::read(copy).unwrap(), std::fs::read(flash).unwrap());
    assert!(copy == real);
    let image = std::fs::read(path).unwrap();
    assert!(real[0x20000..].starts_with(&image));
    assert!(real[0x200000..].starts_with(&image));
}

/// The board with this flash runs, and the worker of the tool talks to it.
struct Conversation {
    emulator: Emulator,
    tasks: Sender<Task>,
    news: std::sync::mpsc::Receiver<News>,
    worker: JoinHandle<()>,
    service: &'static Service,
}

impl Conversation {
    fn start(flash: &Path, service: &'static Service) -> Self {
        let network = ["-nic", "user,model=open_eth,restrict=on"];
        let emulator = Emulator::start(flash, &network);
        let mut usb = Usb::new(Some(emulator.port.path.clone()), true);
        let (tasks, list) = channel();
        let (sender, news) = channel();
        let worker = thread::spawn(move || {
            run(&mut usb, &list, &sender, &AtomicBool::new(false));
        });
        Self {
            emulator,
            tasks,
            news,
            worker,
            service,
        }
    }

    fn give(&self, network: Option<Network>) {
        let task = Task::Start {
            port: self.emulator.port.clone(),
            greeting: self.service.greeting,
            network,
        };
        self.tasks.send(task).unwrap();
    }

    /// The first report for which `wanted` holds.
    fn until(&self, wanted: impl Fn(&Report) -> bool) -> Report {
        let end = Instant::now() + Duration::from_secs(60);
        let mut last = None;
        while Instant::now() < end {
            match self.news.recv_timeout(Duration::from_secs(1)) {
                Ok(News::Heard(r)) if wanted(&r) => return r,
                Ok(news) => last = Some(news),
                Err(_) => {}
            }
        }
        panic!("the last news was {last:?}");
    }

    /// The board asks for its network and joins it.
    fn joins(&self) {
        let ready = self.until(|r| matches!(r, Report::Ready { .. }));
        let greeting = self.service.greeting.into();
        assert_eq!(ready, Report::Ready { greeting });
        self.until(|r| *r == Report::Connecting);
    }

    fn key(&self) -> Report {
        self.until(|r| matches!(r, Report::PublicKey(_)))
    }

    fn end(self) {
        drop(self.tasks);
        self.worker.join().unwrap();
    }
}

#[test]
#[ignore = "needs QEMU and an emulated build of the firmware"]
fn gets_its_settings_in_the_emulator() {
    let build = build();
    let (service, path) = application(&build, "_qemu");
    let peer = service.access == Access::Peer;
    let network = || Network {
        ssid: "example-wifi".into(),
        passphrase: Secret::new(b"not a secret".to_vec()),
        managers: vec![[198, 51, 100, 1].into()],
        config: peer.then(|| Secret::new(tunnel_config())),
    };
    let read = |p: &str| std::fs::read(build.join(p)).unwrap();
    let mut contents = blank_flash();
    put(&mut contents, 0, &read("bootloader/bootloader.bin"));
    let table = read("partition_table/partition-table.bin");
    put(&mut contents, 0x8000, &table);
    put(&mut contents, 0x20000, &std::fs::read(path).unwrap());
    let folder = Folder::new();
    let flash = folder.0.join("flash.img");
    std::fs::write(&flash, &contents).unwrap();

    // A new board
    let board = Conversation::start(&flash, service);
    board.give(Some(network()));
    board.joins();
    let first = peer.then(|| board.key());

    // The same board gets its network again: it forgets, restarts and asks.
    board.give(Some(network()));
    board.joins();
    let key = peer.then(|| board.key());
    assert!(!peer || key != first);
    // Time to store the identity
    thread::sleep(Duration::from_secs(5));
    board.end();

    // What this tool reads from the settings that the firmware wrote
    let contents = std::fs::read(&flash).unwrap();
    let found = examined(&contents);
    let (login, tunnel) = (release([0; 4]), wireguard_release([0; 4]));
    let (own, other) = if peer {
        (tunnel, login)
    } else {
        (login, tunnel)
    };
    let layout = own.layout(&found).unwrap();
    let name = Settings::Portsprout(Some("example-wifi".into()));
    assert_eq!(found.settings(&layout), name);
    assert!(found.holds_keys(&layout));
    assert_eq!(found.other_service(&layout, own.service), None);
    assert_eq!(
        found.other_service(&layout, other.service),
        Some(own.service)
    );
    assert_eq!(stored(&contents, "wg", "config"), peer.then(tunnel_config));

    // After an update the board uses what it has.
    let board = Conversation::start(&flash, service);
    board.give(None);
    let greets = |r: &Report| matches!(r, Report::Ready { .. });
    let report = board.until(|r| greets(r) || *r == Report::Connecting);
    assert_eq!(report, Report::Connecting);
    assert_eq!(peer.then(|| board.key()), key);
    board.end();

    // A factory reset by the ROM code. The board starts as a new one, with a new key.
    let before = std::fs::read(&flash).unwrap();
    let mut contents = before.clone();
    // The name of the emulated image is not one that the tool knows.
    put(
        &mut contents,
        0x20000,
        &image(service.project, [0; 4], 4096),
    );
    std::fs::write(&flash, &contents).unwrap();
    let emulator = Emulator::start(&flash, &DOWNLOAD);
    let mut usb = Usb::new(Some(emulator.port.path.clone()), true);
    let list = Store::at(folder.0.join("devices"));
    let mut text = Vec::new();
    reset::run(&mut usb, &list, None, &mut text).unwrap();
    drop(emulator);
    let mut contents = std::fs::read(&flash).unwrap();
    assert!(contents[NVS..NVS + 0x6000].iter().all(|&b| b == 0xff));
    put(&mut contents, 0x20000, &before[0x20000..0x21000]);
    assert!(contents[..NVS] == before[..NVS]);
    assert!(contents[NVS + 0x6000..] == before[NVS + 0x6000..]);
    std::fs::write(&flash, &contents).unwrap();
    let board = Conversation::start(&flash, service);
    board.give(Some(network()));
    board.joins();
    assert!(!peer || Some(board.key()) != key);
    board.end();
}
