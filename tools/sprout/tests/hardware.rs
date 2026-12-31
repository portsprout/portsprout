//! The whole tool except the terminal, on a real board. **It erases the settings
//! of the board and writes both services.** Save the flash first.
//!
//!     AIR_BUILD=/tmp/air AIR_WIREGUARD_BUILD=/tmp/air-wireguard SPROUT_WIFI=wifi.txt \
//!         cargo test --release --test hardware -- --ignored --nocapture
//!
//! The first line of the file is the name of a Wi-Fi network, the second its
//! passphrase. The test ends when the board waits for its login or its peer, and
//! prints neither the network, a link nor a key.
mod board;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use board::{TextFile, tunnel_file};
use sprout::app::{App, Effect, Key};
use sprout::device::{Device, Fault, Port, Stream};
use sprout::files;
use sprout::flash::{Chip, Release};
use sprout::usb::Usb;
use sprout::work::{self, News, Task};

const FIRMWARE: &str = "Which service should the board run?";
const LOGIN: &str = "Open this link to add the board to your tailnet.";
const NEVER: usize = usize::MAX;

/// Stops answering after some blocks, as if the cable was removed.
struct Cut {
    usb: Usb,
    left: Arc<AtomicUsize>,
}

impl Device for Cut {
    fn ports(&mut self) -> Vec<Port> {
        self.usb.ports()
    }
    fn connect(&mut self, port: &Port) -> Result<Chip, Fault> {
        self.usb.connect(port)
    }
    fn read(&mut self, offset: u32, len: u32) -> Result<Vec<u8>, Fault> {
        self.usb.read(offset, len)
    }
    fn is_blank(&mut self, offset: u32, len: u32) -> Result<bool, Fault> {
        self.usb.is_blank(offset, len)
    }
    fn write(&mut self, offset: u32, data: &[u8]) -> Result<(), Fault> {
        let left = self.left.load(Ordering::Relaxed);
        if left == 0 {
            self.left.store(NEVER, Ordering::Relaxed);
            return Err(Fault::Lost);
        }
        if left != NEVER {
            self.left.store(left - 1, Ordering::Relaxed);
        }
        self.usb.write(offset, data)
    }
    fn matches(&mut self, offset: u32, data: &[u8]) -> Result<bool, Fault> {
        self.usb.matches(offset, data)
    }
    fn erase(&mut self, offset: u32, len: u32) -> Result<(), Fault> {
        self.usb.erase(offset, len)
    }
    fn restart(&mut self) -> Result<(), Fault> {
        self.usb.restart()
    }
    fn listen(&mut self, port: &Port) -> Result<Box<dyn Stream>, Fault> {
        self.usb.listen(port)
    }
    fn detail(&mut self) -> Option<String> {
        self.usb.detail()
    }
}

struct Tool {
    app: App,
    tasks: Sender<Task>,
    news: Receiver<News>,
    stop: Arc<AtomicBool>,
    left: Arc<AtomicUsize>,
    worker: Option<JoinHandle<()>>,
    clock: Instant,
    ssid: String,
}

impl Tool {
    fn start(built: &[Release], ssid: &str) -> Self {
        let (tasks, list) = channel();
        let (sender, news) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let left = Arc::new(AtomicUsize::new(NEVER));
        let worker = thread::spawn({
            let (stop, left) = (stop.clone(), left.clone());
            move || {
                let usb = Usb::new(None, false);
                work::run(&mut Cut { usb, left }, &list, &sender, &stop);
            }
        });
        let (app, effects) = App::new(built.to_vec());
        let mut tool = Self {
            app,
            tasks,
            news,
            stop,
            left,
            worker: Some(worker),
            clock: Instant::now(),
            ssid: ssid.into(),
        };
        tool.carry_out(effects);
        tool
    }

    fn title(&self) -> String {
        self.app.view().title.replace(&self.ssid, "<network>")
    }

    fn carry_out(&mut self, effects: Vec<Effect>) {
        for e in effects {
            match e {
                Effect::Do(task) => {
                    self.stop.store(false, Ordering::Relaxed);
                    self.tasks.send(task).unwrap();
                }
                Effect::Stop => self.stop.store(true, Ordering::Relaxed),
                _ => {}
            }
        }
    }

    /// Handles news until the title starts like this, and says how long it took.
    fn until(&mut self, wanted: &str) -> &mut Self {
        let start = Instant::now();
        let mut last = String::new();
        while !self.title().starts_with(wanted) {
            if self.title() != last {
                last = self.title();
                println!("{:6.1} s  {last}", self.clock.elapsed().as_secs_f32());
            }
            let waited = start.elapsed();
            assert!(waited < Duration::from_secs(180), "not {wanted:?}");
            if let Ok(n) = self.news.recv_timeout(Duration::from_millis(20)) {
                if let News::Log(line) = &n {
                    println!("          {line}");
                }
                self.app.tick(self.clock.elapsed());
                let effects = self.app.news(n);
                self.carry_out(effects);
            }
        }
        let now = self.clock.elapsed().as_secs_f32();
        println!("{now:6.1} s  {}", self.title());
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

    fn wifi(&mut self, passphrase: &str) -> &mut Self {
        let ssid = self.ssid.clone();
        self.text(&ssid).enter().text(passphrase).enter().enter()
    }

    fn body(&self) -> String {
        format!("{:?}", self.app.view().body)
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

fn image(variable: &str, name: &str) -> PathBuf {
    let folder = std::env::var(variable).unwrap_or_else(|_| panic!("{variable}"));
    Path::new(&folder).join(name)
}

#[test]
#[ignore = "writes to a real board"]
fn installs_on_a_board() {
    let wifi = std::fs::read_to_string(std::env::var("SPROUT_WIFI").expect("SPROUT_WIFI")).unwrap();
    let (ssid, passphrase) = wifi.trim_end().split_once('\n').expect("two lines");
    let login = image("AIR_BUILD", "portsprout_air.bin");
    let peer = image("AIR_WIREGUARD_BUILD", "portsprout_air_wireguard.bin");
    let built = [files::load(&login).unwrap(), files::load(&peer).unwrap()];
    let tunnel = TextFile::new(&tunnel_file());
    let copy = std::env::temp_dir().join(format!("sprout-hardware-{}.bin", std::process::id()));

    println!("A board with WireGuard gets Tailscale. The cable fails once.");
    let mut t = Tool::start(&built, ssid);
    t.until(FIRMWARE).enter();
    if t.title().starts_with("The board is set up for") {
        t.key(Key::Down).enter();
    }
    if t.title().starts_with("Which network") {
        t.key(Key::Down).key(Key::Down).enter();
    }
    t.wifi(passphrase).until("Save a backup").key(Key::Up);
    t.enter().key(Key::Clear).text(copy.to_str().unwrap());
    t.enter().until("Write Tailscale to slot");
    let saved = std::fs::read(&copy).unwrap();
    let _ = std::fs::remove_file(&copy);
    assert_eq!(saved.len(), 4 << 20);
    t.left.store(5, Ordering::Relaxed);
    t.enter().until("The board stopped answering at 320 KB.");
    assert!(t.body().contains("Settings are intact."));
    t.enter().until(LOGIN);
    drop(t);

    println!("An update fails, and the previous version still starts.");
    let mut t = Tool::start(&built, ssid);
    t.until(FIRMWARE).enter().enter();
    t.until("Save a backup").key(Key::Down).enter();
    t.until("Write Tailscale to slot")
        .left
        .store(5, Ordering::Relaxed);
    t.enter().until("The board stopped answering at 320 KB.");
    assert!(t.body().contains("The previous version still starts."));
    drop(t);
    let mut usb = Usb::new(None, false);
    thread::sleep(Duration::from_secs(2));
    let port = usb.ports().pop().expect("a port");
    let (tasks, list) = channel();
    let (sender, news) = channel();
    let greeting = built[0].service.greeting;
    let task = Task::Start {
        port,
        greeting,
        network: None,
    };
    tasks.send(task).unwrap();
    let worker =
        thread::spawn(move || work::run(&mut usb, &list, &sender, &AtomicBool::new(false)));
    let end = Instant::now() + Duration::from_secs(60);
    let heard = loop {
        assert!(Instant::now() < end, "the previous version is silent");
        if let Ok(News::Heard(r)) = news.recv_timeout(Duration::from_secs(1)) {
            break !matches!(r, sprout::link::Report::Ready { .. });
        }
    };
    assert!(heard, "the previous version lost its network");
    drop(tasks);
    worker.join().unwrap();

    println!("The update is complete.");
    let mut t = Tool::start(&built, ssid);
    t.until(FIRMWARE).enter().enter();
    t.until("Save a backup").key(Key::Down).enter();
    t.until("Write Tailscale to slot").enter().until(LOGIN);
    drop(t);

    println!("The board changes to WireGuard.");
    let mut t = Tool::start(&built, ssid);
    t.until(FIRMWARE).key(Key::Down).enter();
    t.until("The board is set up for Tailscale.")
        .key(Key::Down)
        .enter();
    t.text(tunnel.0.to_str().unwrap()).enter().wifi(passphrase);
    t.until("Save a backup").key(Key::Down).enter();
    t.until("Write WireGuard to slot").enter();
    t.until("Add the board to its peer.");
}
