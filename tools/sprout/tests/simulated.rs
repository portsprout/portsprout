//! The whole tool except the terminal, against a simulated board on a
//! pseudo-terminal: espflash, the frames, the worker and the state machine.
mod board;

use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle, sleep};
use std::time::{Duration, Instant};

use board::*;
use sprout::app::{App, Block, Effect, Key};
use sprout::flash::Program;
use sprout::usb::Usb;
use sprout::work::{self, News, Task};

struct Tool {
    app: App,
    tasks: Sender<Task>,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    clock: Instant,
    links: Vec<String>,
}

impl Tool {
    fn start(board: &SimulatedBoard) -> Self {
        let (tasks, list) = channel();
        let (sender, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let path = board.path.clone();
        let worker = thread::spawn({
            let stop = stop.clone();
            move || {
                let mut usb = Usb::new(Some(path), true);
                work::run(&mut usb, &list, &sender, &stop);
            }
        });
        let (app, effects) = App::new(
            vec![
                release([0x2c, 0x91, 0x5f, 0x7d]),
                wireguard_release([0x8e, 0x40, 0xb3, 0x16]),
            ],
            None,
        );
        let mut tool = Self {
            app,
            tasks,
            news,
            stop,
            worker: Some(worker),
            clock: Instant::now(),
            links: Vec::new(),
        };
        tool.carry_out(effects);
        tool
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Do(task) => {
                    self.stop.store(false, Ordering::Relaxed);
                    self.tasks.send(task).unwrap();
                }
                Effect::Stop => self.stop.store(true, Ordering::Relaxed),
                Effect::Browse(l) | Effect::Copy(l) => self.links.push(l.0),
                Effect::CopyKey(key) => self.links.push(key),
                Effect::Quit => {}
            }
        }
    }

    /// Handles news until the title is this one.
    fn until(&mut self, title: &str) -> &mut Self {
        let end = Instant::now() + Duration::from_secs(60);
        while self.app.view().title != title {
            let now = self.app.view().title;
            assert!(Instant::now() < end, "still at {now:?}, not {title:?}");
            if let Ok(n) = self.news.recv_timeout(Duration::from_millis(20)) {
                self.app.tick(self.clock.elapsed());
                let effects = self.app.news(n);
                self.carry_out(effects);
            }
        }
        self
    }

    fn key(&mut self, key: Key) -> &mut Self {
        let effects = self.app.key(key);
        self.carry_out(effects);
        self
    }

    fn enter(&mut self) -> &mut Self {
        self.key(Key::Enter)
    }

    fn text(&mut self, text: &str) -> &mut Self {
        for c in text.chars() {
            self.key(Key::Char(c));
        }
        self
    }

    fn body(&self) -> String {
        format!("{:?}", self.app.view().body)
    }

    fn words(&self) -> Vec<&'static str> {
        let map = self.app.view().map.unwrap();
        map.iter().map(|r| r.word).collect()
    }
}

impl Drop for Tool {
    fn drop(&mut self) {
        let _ = self.tasks.send(Task::Leave);
        if let Some(w) = self.worker.take() {
            assert!(w.join().is_ok() || thread::panicking());
        }
    }
}

const FIRMWARE: &str = "How do you want to reach the board?";
const REVIEW: &str = "Write Tailscale to slot A?";

#[test]
fn a_blank_board_gets_online() {
    let board = SimulatedBoard::start(blank_flash(), Behaviour::default());
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter();
    t.text("example-wifi").enter().text("not a secret").enter();
    t.enter().until(REVIEW).enter();
    t.until("Add the board to your Tailscale network.");
    t.key(Key::Char('o')).until("The board is online.");
    assert_eq!(t.links, ["https://login.example.com/a/1f2e3d4c5b6a"]);
    assert!(t.body().contains("192.0.2.17") && t.body().contains("−63 dBm, good"));
    assert_eq!(t.words(), ["done", "new", "done", "empty"]);
    drop(t);
    let flash = board.flash.lock().unwrap();
    let board = examined(&flash);
    assert!(matches!(&board.program, Program::Portsprout { build, .. } if build == "2c915f7d"));
    // What was written, and nothing else.
    let mut want = installed_flash(0, [0x2c, 0x91, 0x5f, 0x7d]);
    want[CHOICE..CHOICE + 0x1000].fill(0xff);
    want[CHOICE + 0x1000..CHOICE + 0x2000].fill(0xff);
    assert!(*flash == want);
}

#[test]
fn an_update_keeps_network_and_previous_version() {
    let start = installed_flash(0, [1; 4]);
    let behaviour = Behaviour {
        registered: true,
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(start.clone(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter().enter().enter();
    t.until("Write Tailscale to slot B?").enter();
    t.until("The board is online.");
    assert_eq!(t.words(), ["done", "keep", "old", "done"]);
    drop(t);
    let flash = board.flash.lock().unwrap();
    let kept = CHOICE + 0x1000;
    assert!(flash[..kept] == start[..kept]);
    assert!(flash[SLOTS[0]..SLOTS[1]] == start[SLOTS[0]..SLOTS[1]]);
    assert!(
        matches!(&examined(&flash).program, Program::Portsprout { build, .. } if build == "2c915f7d")
    );
}

#[test]
fn an_interrupted_write_can_be_repeated() {
    let start = installed_flash(0, [1; 4]);
    let behaviour = Behaviour {
        registered: true,
        dies_after: Some(5),
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(start.clone(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter().enter().enter();
    t.until("Write Tailscale to slot B?").enter();
    t.until("The board stopped answering at 320 KB.");
    assert!(
        t.body()
            .contains("The previous version still starts. Settings are intact.")
    );
    assert_eq!(t.words(), ["write", "keep", "old", "failed"]);
    {
        let flash = board.flash.lock().unwrap();
        assert!(flash[..SLOTS[1]] == start[..SLOTS[1]]);
    }
    t.enter().until("The board is online.");
}

#[test]
fn a_wrong_passphrase_is_replaced() {
    let behaviour = Behaviour {
        registered: true,
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(blank_flash(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter();
    t.text("example-wifi").enter().text("wrong guess").enter();
    t.enter().until(REVIEW).enter();
    t.until("The board cannot join example-wifi.");
    t.key(Key::Char('w')).text("not a secret").enter().enter();
    t.until("The board is online.");
}

#[test]
fn a_backup_is_complete_and_private() {
    let folder = std::env::temp_dir().join(format!("sprout-test-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("board.bin");
    let start = foreign_flash();
    let board = SimulatedBoard::start(start.clone(), Behaviour::default());
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter();
    t.text("example-wifi").enter().text("not a secret").enter();
    t.enter().until("Save a backup of the flash first?").enter();
    t.key(Key::Clear).text(path.to_str().unwrap()).enter();
    // A stopped backup leaves no file behind.
    sleep(Duration::from_millis(50));
    t.key(Key::Esc).until("Save a backup of the flash first?");
    assert!(!path.exists());
    t.enter().key(Key::Clear).text(path.to_str().unwrap());
    t.enter().until(REVIEW);
    let mode = std::fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert!(std::fs::read(&path).unwrap() == start);
    // Nothing was written.
    assert!(*board.flash.lock().unwrap() == start);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn a_backup_from_a_board_that_is_lost_leaves_no_file() {
    let folder = std::env::temp_dir().join(format!("sprout-lost-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("board.bin");
    let start = foreign_flash();
    let behaviour = Behaviour {
        dies_reading: Some(0x21_0000),
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(start.clone(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter();
    t.text("example-wifi").enter().text("not a secret").enter();
    t.enter().until("Save a backup of the flash first?").enter();
    t.key(Key::Clear).text(path.to_str().unwrap()).enter();
    t.until("The board stopped answering.");
    assert!(!path.exists());
    // What was typed is still there.
    t.enter().until(FIRMWARE).enter().enter().enter().enter();
    t.until("Save a backup of the flash first?").enter();
    t.key(Key::Clear).text(path.to_str().unwrap()).enter();
    t.until(REVIEW);
    assert!(std::fs::read(&path).unwrap() == start);
    assert!(*board.flash.lock().unwrap() == start);
    std::fs::remove_dir_all(folder).unwrap();
}

#[test]
fn stopping_ends_after_the_block() {
    let behaviour = Behaviour {
        block: Duration::from_millis(60),
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(blank_flash(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).enter();
    t.text("example-wifi").enter().text("not a secret").enter();
    t.enter().until(REVIEW).enter();
    t.key(Key::Esc);
    assert_eq!(t.app.view().title, "Stop writing?");
    t.key(Key::Char('s'));
    let end = Instant::now() + Duration::from_secs(20);
    while !t.app.view().title.starts_with("Writing stopped at") {
        assert!(Instant::now() < end);
        if let Ok(n) = t.news.recv_timeout(Duration::from_millis(20)) {
            let effects = t.app.news(n);
            t.carry_out(effects);
        }
    }
    drop(t);
    let flash = board.flash.lock().unwrap();
    assert!(flash[..SLOTS[0]].iter().all(|&b| b == 0xff));
}

#[test]
fn another_chip_is_refused() {
    let behaviour = Behaviour {
        chip: 9,
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(blank_flash(), behaviour);
    let mut t = Tool::start(&board);
    t.until("This is an ESP32-S3.");
    assert!(matches!(t.app.view().body[0], Block::Steps(_)));
    drop(t);
    assert!(board.flash.lock().unwrap().iter().all(|&b| b == 0xff));
}

/// Tailscale runs, WireGuard replaces it, and the passphrase is wrong at first.
#[test]
fn a_board_changes_to_wireguard() {
    let mut start = installed_flash(0, [1; 4]);
    put(&mut start, NVS, &tailscale_settings());
    let board = SimulatedBoard::start(start, Behaviour::default());
    let mut t = Tool::start(&board);
    let file = TextFile::new(&tunnel_file());
    let path = file.0.to_str().unwrap();
    t.until(FIRMWARE).key(Key::Down).enter();
    t.until("The board is set up for Tailscale.");
    t.key(Key::Down).enter().text(path).enter();
    t.text("example-wifi").enter().text("wrong guess").enter();
    t.text("203.0.113.9").enter();
    t.until("Save a backup of the flash first?");
    t.key(Key::Down).enter().until("Write WireGuard to slot B?");
    t.enter().until("The board cannot join example-wifi.");
    let first = stored(&board.flash.lock().unwrap(), "wg", "key").unwrap();
    t.key(Key::Char('w'))
        .until("Which tunnel should the board use?");
    // The path is still there.
    t.enter().text("not a secret").enter().enter();
    t.until("Add the board to its peer.").key(Key::Char('c'));
    let key = stored(&board.flash.lock().unwrap(), "wg", "key").unwrap();
    assert_ne!(key, first);
    assert_eq!(t.links, [sprout::wireguard::base64(&public_key(&key))]);
    t.until("The board is online.");
    assert!(t.body().contains("198.51.100.2"));
    assert_eq!(t.words(), ["done", "new", "old", "done"]);
    drop(t);
    let flash = board.flash.lock().unwrap();
    assert_eq!(stored(&flash, "wg", "config").unwrap(), tunnel_config());
    assert_eq!(stored(&flash, "microlink", "machine_pri"), None);
    let network = b"\x0cexample-wifinot a secret";
    let manager = u32::from_be_bytes([203, 0, 113, 9]);
    let want = wireguard_settings(network, manager, &tunnel_config(), &key);
    assert!(flash[NVS..NVS + 0x6000] == want);
}

#[test]
fn a_wireguard_update_keeps_the_settings() {
    let start = wireguard_flash([1; 4]);
    let behaviour = Behaviour {
        registered: true,
        ..Behaviour::default()
    };
    let board = SimulatedBoard::start(start.clone(), behaviour);
    let mut t = Tool::start(&board);
    t.until(FIRMWARE).key(Key::Down).enter().enter().enter();
    t.until("Write WireGuard to slot B?").enter();
    t.until("The board is online.");
    drop(t);
    let flash = board.flash.lock().unwrap();
    assert!(flash[NVS..NVS + 0x6000] == start[NVS..NVS + 0x6000]);
}
