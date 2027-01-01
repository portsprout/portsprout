//! A simulated board: flash contents to test with, and a board on a
//! pseudo-terminal that speaks the download protocol of the ESP32-C3 and the
//! frames of the firmware.
#![allow(dead_code)]
use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, BorrowedFd};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use flate2::write::ZlibDecoder;
use md5::Md5;
use rustix::io::{FdFlags, fcntl_setfd};
use serialport::{SerialPort, TTYPort};
use sha2::{Digest, Sha256};
use sprout::device::{Fault, Port};
use sprout::flash::{BLOCK, Board, Boot, Chip, HEAD, Program, Release, crc32};
use sprout::secret::Secret;
use sprout::wireguard::base64;

pub const FLASH: usize = 4 << 20;
pub const NVS: usize = 0x9000;
pub const CHOICE: usize = 0x10000;
pub const SLOTS: [usize; 2] = [0x20000, 0x200000];
/// A size that takes 17 blocks of 64 KB.
pub const IMAGE: usize = 1_091_296;

/// The same image with a version, a security version and options of the build.
pub fn versioned(mut b: Vec<u8>, version: &str, security: u32, options: u32) -> Vec<u8> {
    b[48..80].fill(0);
    b[48..48 + version.len()].copy_from_slice(version.as_bytes());
    b[288..292].copy_from_slice(b"PSPR");
    b[292..296].copy_from_slice(&security.to_le_bytes());
    b[296..300].copy_from_slice(b"PSPO");
    b[300..304].copy_from_slice(&options.to_le_bytes());
    let end = b.len() - 32;
    let hash = Sha256::digest(&b[..end]);
    b[end..].copy_from_slice(&hash);
    b
}

/// A sound image of `size` bytes with this project name and start of the hash.
pub fn image(project: &str, build: [u8; 4], size: usize) -> Vec<u8> {
    let data = size - 24 - 8 - 32 - 16;
    let mut b = vec![0xe9, 1, 2, 0x20];
    b.resize(24, 0);
    b[12] = 5; // ESP32-C3
    b[23] = 1; // a hash follows
    b.extend(0x3c00_0020u32.to_le_bytes());
    b.extend((data as u32).to_le_bytes());
    // Compresses about as well as a program.
    let mut noise = 1u32;
    b.extend((0..data).map(|i| {
        noise = noise.wrapping_mul(1_103_515_245).wrapping_add(12345);
        if i % 3 == 0 {
            (noise >> 16) as u8
        } else {
            0x13
        }
    }));
    let d = 32;
    b[d..d + 256].fill(0);
    b[d..d + 4].copy_from_slice(&0xabcd_5432u32.to_le_bytes());
    b[d + 48..d + 48 + project.len()].copy_from_slice(project.as_bytes());
    b[d + 144..d + 148].copy_from_slice(&build);
    b.resize((b.len() + 16) / 16 * 16, 0);
    let hash = Sha256::digest(&b);
    b.extend(&hash[..]);
    b
}

/// Kind, subtype, offset and size of the partitions in partitions.csv.
pub const PARTITIONS: [(u8, u8, u32, u32); 5] = [
    (1, 2, 0x9000, 0x6000),
    (1, 1, 0xf000, 0x1000),
    (1, 0, 0x10000, 0x2000),
    (0, 0x10, 0x20000, 0x1e_0000),
    (0, 0x11, 0x20_0000, 0x1e_0000),
];

pub fn table(partitions: &[(u8, u8, u32, u32)]) -> Vec<u8> {
    let mut b = Vec::new();
    for (kind, subtype, offset, size) in partitions {
        b.extend([0xaa, 0x50, *kind, *subtype]);
        b.extend(offset.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend([0; 20]);
    }
    let hash = Md5::digest(&b);
    b.extend([0xeb, 0xeb]);
    b.extend([0xff; 14]);
    b.extend(&hash[..]);
    b.resize(0xc00, 0xff);
    b
}

pub fn boot() -> Boot {
    Boot::new(&image("bootloader", [0; 4], 20832), &table(&PARTITIONS)).unwrap()
}

pub fn release(build: [u8; 4]) -> Release {
    Release::new(&image("portsprout_air", build, IMAGE), Some(boot())).unwrap()
}

/// The image of a version, from a build folder.
pub fn release_of(project: &str, version: &str, build: [u8; 4]) -> Release {
    let image = versioned(image(project, build, 80_000), version, 1, 0);
    Release::new(&image, None).unwrap()
}

pub const WIREGUARD: &str = "portsprout_air_wireguard";
/// A size that takes 13 blocks of 64 KB.
pub const WIREGUARD_IMAGE: usize = 814_160;

pub fn wireguard_release(build: [u8; 4]) -> Release {
    Release::new(&image(WIREGUARD, build, WIREGUARD_IMAGE), Some(boot())).unwrap()
}

/// A configuration in the format of wg-quick, with invented keys.
pub fn tunnel_file() -> String {
    format!(
        "[Interface]\nAddress = 198.51.100.2/32\n\n[Peer] # the gateway\npublickey={}\n\
         PresharedKey = {}\nEndpoint = vpn.example.com:51820\n\
         AllowedIPs = 198.51.100.1/32, 203.0.113.0/24\n",
        base64(&[7; 32]),
        base64(&PRESHARED)
    )
}
pub const PRESHARED: [u8; 32] = [9; 32];

/// A file with this text that is deleted afterwards.
pub struct TextFile(pub std::path::PathBuf);

impl TextFile {
    pub fn new(text: &str) -> Self {
        static COUNT: AtomicUsize = AtomicUsize::new(0);
        let n = COUNT.fetch_add(1, Ordering::Relaxed);
        let name = format!("sprout-test-{}-{n}.conf", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, text).unwrap();
        Self(path)
    }
}

impl Drop for TextFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// The same as the board stores it.
pub fn tunnel_config() -> Vec<u8> {
    let mut b = vec![1, 198, 51, 100, 2];
    b.extend([7; 32]);
    b.extend(PRESHARED);
    b.extend([0, 25, 0xca, 0x6c, 2]);
    b.extend([198, 51, 100, 1, 32, 203, 0, 113, 0, 24]);
    b.extend(b"vpn.example.com");
    b
}

pub enum Value<'a> {
    Blob(&'a [u8]),
    Number(u32),
}

/// A settings area with these values, as ESP-IDF writes it.
pub fn store(values: &[(&str, &str, Value)]) -> Vec<u8> {
    let mut entries: Vec<[u8; 32]> = Vec::new();
    let mut spaces: Vec<&str> = Vec::new();
    let f = 0xff;
    let item = |space: usize, kind, span, chunk, key: &str, data: [u8; 8]| {
        let mut e = [0u8; 32];
        e[..4].copy_from_slice(&[space as u8, kind, span, chunk]);
        e[8..8 + key.len()].copy_from_slice(key.as_bytes());
        e[24..].copy_from_slice(&data);
        let crc = crc32(&[&e[..4], &e[8..]]);
        e[4..8].copy_from_slice(&crc.to_le_bytes());
        e
    };
    for (space, key, value) in values {
        let index = match spaces.iter().position(|s| s == space) {
            Some(i) => i + 1,
            None => {
                spaces.push(space);
                let n = spaces.len();
                entries.push(item(0, 0x01, 1, f, space, [n as u8, f, f, f, f, f, f, f]));
                n
            }
        };
        match value {
            Value::Number(n) => {
                let n = n.to_le_bytes();
                let data = [n[0], n[1], n[2], n[3], f, f, f, f];
                entries.push(item(index, 0x04, 1, f, key, data));
            }
            Value::Blob(blob) => {
                let [low, high] = (blob.len() as u16).to_le_bytes();
                let c = crc32(&[blob]).to_le_bytes();
                let span = 1 + blob.len().div_ceil(32);
                let data = [low, high, f, f, c[0], c[1], c[2], c[3]];
                entries.push(item(index, 0x42, span as u8, 0, key, data));
                for part in blob.chunks(32) {
                    let mut e = [f; 32];
                    e[..part.len()].copy_from_slice(part);
                    entries.push(e);
                }
                entries.push(item(index, 0x48, 1, f, key, [low, high, 0, 0, 1, 0, f, f]));
            }
        }
    }
    let mut page = vec![0xff; 0x6000];
    page[..4].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
    page[4..8].copy_from_slice(&0u32.to_le_bytes());
    page[8] = 0xfe;
    let crc = crc32(&[&page[4..28]]);
    page[28..32].copy_from_slice(&crc.to_le_bytes());
    for (i, e) in entries.iter().enumerate() {
        page[32 + i / 4] &= !(1 << (i % 4 * 2));
        page[64 + i * 32..][..32].copy_from_slice(e);
    }
    page
}

/// Reads a value that `store` or a simulated board wrote.
pub fn stored(flash: &[u8], space: &str, key: &str) -> Option<Vec<u8>> {
    let entries: Vec<_> = flash[NVS + 64..NVS + 0x1000].chunks(32).collect();
    let named = |e: &[u8], n: &str| e[8..].starts_with(n.as_bytes()) && e[8 + n.len()] == 0;
    let index = entries
        .iter()
        .find(|e| e[..2] == [0, 1] && named(e, space))?[24];
    let at = entries
        .iter()
        .position(|e| e[..2] == [index, 0x42] && named(e, key))?;
    let len = u16::from_le_bytes([entries[at][24], entries[at][25]]);
    Some(entries[at + 1..].concat()[..len.into()].to_vec())
}

fn network(ssid: &[u8], passphrase: &[u8]) -> Vec<u8> {
    [&[ssid.len() as u8], ssid, passphrase].concat()
}

/// The settings area of a board that stores a network and has no identity yet.
pub fn settings(ssid: &[u8], passphrase: &[u8], peer: u32) -> Vec<u8> {
    store(&[
        ("air", "wifi", Value::Blob(&network(ssid, passphrase))),
        ("air", "peer", Value::Number(peer)),
    ])
}

/// The same after the login to a tailnet.
pub fn tailscale_settings() -> Vec<u8> {
    store(&[
        (
            "air",
            "wifi",
            Value::Blob(&network(b"example-wifi", b"not a secret")),
        ),
        ("air", "peer", Value::Number(0)),
        ("microlink", "machine_pri", Value::Blob(&[3; 32])),
    ])
}

/// The settings of the WireGuard service in the order in which it writes them.
pub fn wireguard_settings(network: &[u8], peer: u32, config: &[u8], key: &[u8]) -> Vec<u8> {
    store(&[
        ("wg", "config", Value::Blob(config)),
        ("air", "wifi", Value::Blob(network)),
        ("air", "peer", Value::Number(peer)),
        ("wg", "limit", Value::Blob(&[0; 8])),
        ("wg", "key", Value::Blob(key)),
    ])
}

/// One entry of the choice of the slot.
pub fn choice(seq: u32, state: u32) -> Vec<u8> {
    let mut b = vec![0xff; 0x1000];
    b[..4].copy_from_slice(&seq.to_le_bytes());
    b[24..28].copy_from_slice(&state.to_le_bytes());
    let crc = crc32(&[&b[..4]]);
    b[28..32].copy_from_slice(&crc.to_le_bytes());
    b
}

pub fn put(flash: &mut [u8], at: usize, data: &[u8]) {
    flash[at..at + data.len()].copy_from_slice(data);
}

pub fn blank_flash() -> Vec<u8> {
    vec![0xff; FLASH]
}

/// A board that runs Portsprout in `slot` and has a network.
pub fn installed_flash(slot: usize, build: [u8; 4]) -> Vec<u8> {
    let mut f = blank_flash();
    put(&mut f, 0, &image("bootloader", [0; 4], 20832));
    put(&mut f, 0x8000, &table(&PARTITIONS));
    put(&mut f, NVS, &settings(b"example-wifi", b"not a secret", 0));
    put(&mut f, CHOICE, &choice(slot as u32 + 1, u32::MAX));
    put(&mut f, SLOTS[slot], &image("portsprout_air", build, IMAGE));
    f
}

/// A board that runs the WireGuard service in slot A and has a network and a key.
pub fn wireguard_flash(build: [u8; 4]) -> Vec<u8> {
    let mut f = installed_flash(0, build);
    f[SLOTS[0]..SLOTS[1]].fill(0xff);
    let network = network(b"example-wifi", b"not a secret");
    let settings = wireguard_settings(&network, 0, &tunnel_config(), &[5; 32]);
    put(&mut f, NVS, &settings);
    put(&mut f, SLOTS[0], &image(WIREGUARD, build, WIREGUARD_IMAGE));
    f
}

/// A board with the single-application layout of many examples.
pub fn foreign_flash() -> Vec<u8> {
    let mut f = blank_flash();
    put(&mut f, 0, &image("bootloader", [9; 4], 19000));
    let parts = [
        (1, 2, 0x9000, 0x6000),
        (1, 1, 0xf000, 0x1000),
        (0, 0, 0x10000, 0x10_0000),
    ];
    put(&mut f, 0x8000, &table(&parts));
    put(&mut f, 0x10000, &image("blink", [7; 4], 300_000));
    f
}

/// What the tool learns from a board with this flash.
pub fn examined(flash: &[u8]) -> Board {
    let port = Port {
        path: "/dev/example".into(),
        serial: None,
    };
    let chip = Chip {
        mac: "00:00:5e:00:53:01".into(),
        revision: (0, 4),
        flash: flash.len() as u32,
    };
    let head = Secret::new(flash[..HEAD as usize].to_vec());
    let used = flash
        .chunks(BLOCK as usize)
        .map(|b| b.iter().any(|&b| b != 0xff))
        .collect();
    let app = |at| Ok::<_, Fault>(flash[at as usize..][..512].to_vec());
    Board::new(port, chip, head, used, app).unwrap()
}

pub struct Behaviour {
    /// How long a block of 64 KB takes to write.
    pub block: Duration,
    /// Stop answering after this many write commands.
    pub dies_after: Option<usize>,
    /// Stop answering once after this many bytes of an erase command.
    pub dies_erasing: Option<usize>,
    /// Stop answering once when a block at this address is read.
    pub dies_reading: Option<usize>,
    /// The board belongs to a tailnet already, or the peer knows its key.
    pub registered: bool,
    /// Between two reports.
    pub pace: Duration,
    /// Until someone opens the login link or adds the key to the peer.
    pub login: Duration,
    pub passphrase: &'static [u8],
    pub signal: i8,
    pub chip: u32,
    /// Instead of the address in the tunnel
    pub address: Option<[u8; 4]>,
    /// The flags of the security state. Bit 0 is secure boot.
    pub security: u32,
}

impl Default for Behaviour {
    fn default() -> Self {
        Self {
            block: Duration::ZERO,
            dies_after: None,
            dies_erasing: None,
            dies_reading: None,
            registered: false,
            pace: Duration::from_millis(30),
            login: Duration::from_millis(200),
            passphrase: b"not a secret",
            signal: -63,
            chip: 5,
            address: None,
            security: 0,
        }
    }
}

/// A program that starts between the two steps below keeps a port open.
pub static SPAWN: Mutex<()> = Mutex::new(());

pub struct SimulatedBoard {
    pub path: String,
    pub flash: Arc<Mutex<Vec<u8>>>,
    pub behaviour: Arc<Mutex<Behaviour>>,
}

impl SimulatedBoard {
    pub fn start(flash: Vec<u8>, behaviour: Behaviour) -> Self {
        let _alone = SPAWN.lock().unwrap();
        let (mut port, other) = TTYPort::pair().unwrap();
        for p in [&port, &other] {
            let fd = unsafe { BorrowedFd::borrow_raw(p.as_raw_fd()) };
            fcntl_setfd(fd, FdFlags::CLOEXEC).unwrap();
        }
        port.set_timeout(Duration::from_millis(5)).unwrap();
        let path = other.name().unwrap();
        let flash = Arc::new(Mutex::new(flash));
        let behaviour = Arc::new(Mutex::new(behaviour));
        let mut board = Machine {
            port,
            input: Vec::new(),
            flash: flash.clone(),
            behaviour: behaviour.clone(),
            network: None,
            keys: 0,
        };
        thread::spawn(move || board.power(Some(other)));
        Self {
            path,
            flash,
            behaviour,
        }
    }
}

/// A board to try the tool with: `blank`, `tailscale`, `wireguard` or `other`. With
/// `fails` it falls silent once while it is written.
pub fn example(args: &[String]) -> SimulatedBoard {
    let has = |name: &str| args.iter().any(|a| a == name);
    let build = [0x01, 0x23, 0x45, 0x67];
    let flash = if has("tailscale") {
        let mut flash = installed_flash(0, build);
        put(&mut flash, NVS, &tailscale_settings());
        flash
    } else if has("wireguard") {
        wireguard_flash(build)
    } else if has("other") {
        foreign_flash()
    } else {
        blank_flash()
    };
    let behaviour = Behaviour {
        block: Duration::from_millis(600),
        dies_after: has("fails").then_some(10),
        pace: Duration::from_millis(500),
        login: Duration::from_secs(8),
        ..Behaviour::default()
    };
    SimulatedBoard::start(flash, behaviour)
}

/// Writes images of both services to the build folders of `folder/firmware`.
/// `version`: empty for early images
pub fn build_images(folder: &std::path::Path, build: [u8; 4], version: &str) {
    for (name, size) in [("portsprout_air", IMAGE), (WIREGUARD, WIREGUARD_IMAGE)] {
        let at = folder.join("firmware/air").join(format!("build-{name}"));
        let write = |path: &str, data: &[u8]| {
            let path = at.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, data).unwrap();
        };
        let mut data = image(name, build, size);
        if !version.is_empty() {
            data = versioned(data, version, 1, 0);
        }
        write(&format!("{name}.bin"), &data);
        write(
            "bootloader/bootloader.bin",
            &image("bootloader", [0; 4], 20832),
        );
        write("partition_table/partition-table.bin", &table(&PARTITIONS));
    }
}

struct Machine {
    port: TTYPort,
    input: Vec<u8>,
    flash: Arc<Mutex<Vec<u8>>>,
    behaviour: Arc<Mutex<Behaviour>>,
    /// SSID and passphrase that the program uses.
    network: Option<(Vec<u8>, Vec<u8>)>,
    /// How many private keys the board has made.
    keys: u8,
}

enum Next {
    /// The other side closed the port.
    Reset,
    Download(Vec<u8>),
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

impl Machine {
    /// `first` keeps the port open until a tool uses it.
    fn power(&mut self, mut first: Option<TTYPort>) {
        let mut next = Next::Reset;
        loop {
            next = match next {
                Next::Download(frame) => self.download(frame),
                Next::Reset => self.program(&mut first),
            };
        }
    }

    /// The next frame, or `None` after `wait` or when the port was closed.
    fn frame(&mut self, wait: Duration) -> io::Result<Option<Vec<u8>>> {
        let end = Instant::now() + wait;
        let mut buf = [0; 4096];
        loop {
            while let Some(at) = self.input.iter().position(|&b| b == 0xc0) {
                let raw: Vec<u8> = self.input.drain(..=at).collect();
                if raw.len() > 1 {
                    return Ok(Some(unescape(&raw[..raw.len() - 1])));
                }
            }
            if Instant::now() >= end {
                return Ok(None);
            }
            match self.port.read(&mut buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.input.extend(&buf[..n]),
                Err(e) if e.kind() == io::ErrorKind::TimedOut => {}
                Err(e) => return Err(e),
            }
        }
    }

    fn send(&mut self, body: &[u8]) {
        let mut out = vec![0xc0];
        for &b in body {
            match b {
                0xc0 => out.extend([0xdb, 0xdc]),
                0xdb => out.extend([0xdb, 0xdd]),
                _ => out.push(b),
            }
        }
        out.push(0xc0);
        let _ = self.port.write_all(&out);
    }

    // Download mode: the ROM loader, then the flasher stub.

    fn download(&mut self, first: Vec<u8>) -> Next {
        let mut stub = false;
        let mut registers = HashMap::new();
        // Block 1 of the fuses: address and revision 0.4.
        registers.insert(0x6000_8844, 0x5e00_5301);
        registers.insert(0x6000_8850, 4 << 18);
        let mut inflate = ZlibDecoder::new(Vec::new());
        let (mut begin, mut packed) = (0usize, false);
        let mut writes = 0;
        let mut pending = Some(first);
        loop {
            let frame = match pending.take() {
                Some(f) => f,
                None => match self.frame(Duration::from_secs(1)) {
                    Ok(Some(f)) => f,
                    Ok(None) => continue,
                    Err(_) => return Next::Reset,
                },
            };
            if frame.len() < 8 || frame[0] != 0 {
                continue;
            }
            let (op, d) = (frame[1], &frame[8..]);
            let (mut value, mut data) = (0u32, Vec::new());
            let mut read = None;
            match op {
                // SPI command: the size identifier of the flash is 4 MB.
                0x0a => {
                    value = match u32_at(d, 0) {
                        0x6000_2058 => 0x0016_40ef,
                        0x6000_2000 => 0,
                        a => registers.get(&a).copied().unwrap_or(0),
                    }
                }
                0x09 => {
                    registers.insert(u32_at(d, 0), u32_at(d, 4));
                }
                // Only the stub answers a synchronisation with zero.
                0x08 => value = u32::from(!stub),
                0x14 => {
                    let b = self.behaviour.lock().unwrap();
                    data = vec![0; 20];
                    data[..4].copy_from_slice(&b.security.to_le_bytes());
                    data[12..16].copy_from_slice(&b.chip.to_le_bytes());
                }
                0x02 | 0x10 => {
                    writes += 1;
                    let dies = self.behaviour.lock().unwrap().dies_after;
                    if dies.is_some_and(|n| writes > n) {
                        // Silent until the user holds BOOT and presses RESET.
                        self.behaviour.lock().unwrap().dies_after = None;
                        while self.frame(Duration::from_secs(1)).is_ok() {}
                        return Next::Reset;
                    }
                    (begin, packed) = (u32_at(d, 12) as usize, op == 0x10);
                    inflate = ZlibDecoder::new(Vec::new());
                    let size = (u32_at(d, 0) as usize).next_multiple_of(0x1000);
                    self.flash.lock().unwrap()[begin..begin + size].fill(0xff);
                    let block = self.behaviour.lock().unwrap().block;
                    thread::sleep(block * size as u32 / 0x10000);
                }
                0x11 if packed => {
                    inflate.write_all(&d[16..]).unwrap();
                    inflate.flush().unwrap();
                    put(&mut self.flash.lock().unwrap(), begin, inflate.get_ref());
                }
                0x03 if !packed => {
                    let at = begin + u32_at(d, 4) as usize * (d.len() - 16);
                    put(&mut self.flash.lock().unwrap(), at, &d[16..]);
                }
                0x13 => {
                    let (at, n) = (u32_at(d, 0) as usize, u32_at(d, 4) as usize);
                    data = Md5::digest(&self.flash.lock().unwrap()[at..at + n]).to_vec();
                }
                0xd1 => {
                    let (at, n) = (u32_at(d, 0) as usize, u32_at(d, 4) as usize);
                    let dies = self.behaviour.lock().unwrap().dies_erasing.take();
                    let erased = dies.map_or(n, |most| most.min(n));
                    self.flash.lock().unwrap()[at..at + erased].fill(0xff);
                    if dies.is_some() {
                        while self.frame(Duration::from_secs(1)).is_ok() {}
                        return Next::Reset;
                    }
                }
                0xd2 => {
                    let (at, n) = (u32_at(d, 0) as usize, u32_at(d, 4) as usize);
                    let block = u32_at(d, 8) as usize;
                    let mut behaviour = self.behaviour.lock().unwrap();
                    if behaviour.dies_reading.take_if(|a| *a == at).is_some() {
                        drop(behaviour);
                        while self.frame(Duration::from_secs(1)).is_ok() {}
                        return Next::Reset;
                    }
                    read = Some((self.flash.lock().unwrap()[at..at + n].to_vec(), block));
                }
                _ => {}
            }
            let mut answer = vec![1, op];
            let status = if stub { 2 } else { 4 };
            answer.extend(((data.len() + status) as u16).to_le_bytes());
            answer.extend(value.to_le_bytes());
            answer.extend(data);
            answer.resize(answer.len() + status, 0);
            // The ROM loader answers a synchronisation eight times.
            for _ in 0..if op == 0x08 { 8 } else { 1 } {
                self.send(&answer);
            }
            if op == 0x06 {
                stub = true;
                self.send(b"OHAI");
            }
            if let Some((data, block)) = read {
                for part in data.chunks(block) {
                    self.send(part);
                    if self.frame(Duration::from_secs(3)).is_err() {
                        return Next::Reset;
                    }
                }
                self.send(&Md5::digest(&data));
            }
        }
    }

    // The firmware.

    fn program(&mut self, first: &mut Option<TTYPort>) -> Next {
        let (runs, wireguard) = {
            let flash = self.flash.lock().unwrap();
            let service = match examined(&flash).program {
                Program::Portsprout { service, .. } => Some(service),
                _ => None,
            };
            let network = stored(&flash, "air", "wifi");
            self.network = network.map(|b| {
                let (ssid, pass) = b[1..].split_at(b[0].into());
                (ssid.to_vec(), pass.to_vec())
            });
            (
                service.is_some(),
                service.is_some_and(|s| s.project == WIREGUARD),
            )
        };
        let key = |flash: &[u8]| stored(flash, "wg", "key").filter(|_| wireguard);
        // An identity from before is known on the other side.
        let mut known = {
            let flash = self.flash.lock().unwrap();
            key(&flash).is_some() || stored(&flash, "microlink", "machine_pri").is_some()
        };
        let started = Instant::now();
        let (mut joined, mut state) = (None, 0);
        let (mut peer, mut config) = (0, None);
        let mut last = Instant::now() - Duration::from_secs(9);
        loop {
            let pace = self.behaviour.lock().unwrap().pace;
            let frame = match self.frame(Duration::from_millis(5)) {
                Ok(f) => f,
                Err(_) => {
                    // Nobody has the port open.
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }
            };
            match frame.as_deref() {
                Some(f) if f.len() > 8 && f[..2] == [0, 8] => {
                    first.take();
                    return Next::Download(f.to_vec());
                }
                Some([b'n', body @ ..]) => {
                    peer = body.try_into().map_or(0, u32::from_be_bytes);
                }
                Some([b'c', body @ ..]) if self.network.is_none() && wireguard => {
                    config = Some(body.to_vec());
                }
                Some([b's', body @ ..]) if self.network.is_none() && runs => {
                    let n = usize::from(body[0]);
                    let (ssid, pass) = (&body[1..1 + n], &body[1 + n..]);
                    let settings = if wireguard {
                        // Without a configuration the board would report a failure.
                        let config = config.take().expect("a configuration");
                        self.keys += 1;
                        wireguard_settings(body, peer, &config, &[self.keys; 32])
                    } else {
                        settings(ssid, pass, peer)
                    };
                    put(&mut self.flash.lock().unwrap(), NVS, &settings);
                    self.network = Some((ssid.to_vec(), pass.to_vec()));
                    (joined, state) = (Some(Instant::now()), 254);
                }
                Some([b'f']) if runs => {
                    self.flash.lock().unwrap()[NVS..NVS + 0x6000].fill(0xff);
                    self.network = None;
                    joined = None;
                    known = false;
                }
                _ => {}
            }
            if !runs || last.elapsed() < pace {
                continue;
            }
            last = Instant::now();
            let Some((_, pass)) = &self.network else {
                self.send(if wireguard {
                    b"Rportsprout-air wireguard 1"
                } else {
                    b"Rportsprout-air 1"
                });
                continue;
            };
            let (right, registered, login, signal) = {
                let b = self.behaviour.lock().unwrap();
                (
                    b.passphrase == pass,
                    b.registered || known,
                    b.login,
                    b.signal,
                )
            };
            let since = joined.unwrap_or(started).elapsed();
            let mut link = false;
            if !right {
                let _ = self
                    .port
                    .write_all(b"W (4210) air: Wi-Fi down: reason 15, -60 dBm\r\n");
                state = 254;
            } else if since < pace * 4 {
                state = 254;
            } else if since < pace * 8 {
                state = 2;
            } else if !registered && since < pace * 8 + login {
                link = state != 8 && !wireguard;
                state = if wireguard { 2 } else { 8 };
            } else {
                state = 4;
            }
            let (key, address) = {
                let flash = self.flash.lock().unwrap();
                let config = stored(&flash, "wg", "config").filter(|_| wireguard);
                let address = config.map(|c| c[1..5].try_into().unwrap());
                (key(&flash), address.unwrap_or([192, 0, 2, 17]))
            };
            let other = self.behaviour.lock().unwrap().address;
            self.status(state, signal, other.unwrap_or(address));
            if let Some(key) = key {
                self.send(&[&b"K"[..], &public_key(&key)].concat());
            }
            if link {
                self.send(b"Ahttps://login.example.com/a/1f2e3d4c5b6a");
            }
        }
    }

    fn status(&mut self, state: u8, signal: i8, address: [u8; 4]) {
        let mut body = [0; 19];
        body[..2].copy_from_slice(&[b'S', state]);
        if state == 4 {
            body[2..6].copy_from_slice(&address);
        }
        body[18] = signal as u8;
        self.send(&body);
    }
}

/// Not the real function, which the tool does not need to know.
pub fn public_key(key: &[u8]) -> Vec<u8> {
    Sha256::digest(key).to_vec()
}

fn unescape(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut bytes = raw.iter();
    while let Some(&b) = bytes.next() {
        out.push(match b {
            0xdb => match bytes.next() {
                Some(0xdc) => 0xc0,
                Some(0xdd) => 0xdb,
                _ => 0,
            },
            b => b,
        });
    }
    out
}
