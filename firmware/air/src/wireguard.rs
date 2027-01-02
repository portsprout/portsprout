//! The WireGuard service: one peer, end node only. The protocol and its timers are
//! in `wg-node`, the network interface and the storage in `main/wireguard.c`.
use super::change::{self, CONFIG, KEY, LIMIT, Store, WIREGUARD};
use super::device::{Flash, PORT};
use super::serve::Protocol;
use super::wipe;
use core::ffi::{CStr, c_int};
use core::net::{Ipv4Addr, SocketAddrV4};
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed};
use wg_node::{
    Clock, Config, HEADROOM, MAX_CONFIG_LEN, MAX_HOST_LEN, Node, Port, State, Storage, TAILROOM,
};

/// A packet that the network task works on. The memory belongs to `wireguard.c`.
#[repr(C)]
struct Item {
    data: *mut u8,
    len: usize,
    /// Address and port of the sender of a datagram
    from: u32,
    port: u16,
    /// From the local IP stack, to be encrypted. Nothing that arrives from the
    /// network can set this.
    outgoing: bool,
}

unsafe extern "C" {
    fn air_wg_open(ip: u32) -> bool;
    fn air_wg_next(item: &mut Item, ms: u32) -> bool;
    fn air_wg_done();
    fn air_wg_send(ip: u32, port: u16, data: *const u8, len: usize);
    fn air_wg_deliver(data: *const u8, len: usize);
    fn air_wg_resolve(name: *const u8) -> u32;
    fn air_wg_uptime_ms() -> u64;
}

pub const READY: &[u8] = b"portsprout-air wireguard 1";

// States, in the numbering of airctl
const CONNECTING: u8 = 2;
const CONNECTED: u8 = 4;
const RECONNECTING: u8 = 5;
const ERROR: u8 = 6;
const NEEDS_CONFIG: u8 = 9;

static STATE: AtomicU8 = AtomicU8::new(CONNECTING);
static ADDRESS: AtomicU32 = AtomicU32::new(0);
static HAS_KEY: AtomicBool = AtomicBool::new(false);

/// Used by the main task until the network task starts, which then owns the node
/// and the name of the endpoint.
struct Memory {
    config: [u8; MAX_CONFIG_LEN],
    config_len: usize,
    public: [u8; 32],
    storage: Storage<'static>,
    node: Option<Node<'static>>,
    /// Ends with a zero.
    host: [u8; MAX_HOST_LEN + 1],
}
static mut MEMORY: Memory = Memory {
    config: [0; MAX_CONFIG_LEN],
    config_len: 0,
    public: [0; 32],
    storage: Storage::new(),
    node: None,
    host: [0; MAX_HOST_LEN + 1],
};

fn get(name: &CStr, buf: &mut [u8]) -> Option<usize> {
    Flash.get(WIREGUARD, name, buf)
}
fn put(name: &CStr, value: &[u8]) -> bool {
    Flash.put(WIREGUARD, name, value)
}

pub fn configure(body: &[u8]) -> bool {
    let m = unsafe { &mut *addr_of_mut!(MEMORY) };
    let ok = Config::parse(body).is_some();
    if ok {
        m.config[..body.len()].copy_from_slice(body);
        m.config_len = body.len();
    }
    ok
}

pub fn save() -> bool {
    let m = unsafe { &*addr_of_mut!(MEMORY) };
    m.config_len > 0 && put(CONFIG, &m.config[..m.config_len])
}

/// Erases the private key and the preshared key from flash. Returns whether they are gone.
pub fn forget() -> bool {
    Flash.erase(WIREGUARD)
}

/// Creates the private key on the first start. The radio has to run, because the
/// hardware generator is only random then.
pub fn prepare() -> bool {
    let m = unsafe { &mut *addr_of_mut!(MEMORY) };
    let mut key = [0; 32];
    let public = match get(KEY, &mut key) {
        Some(32) => Some(wg_node::public_key(&key)),
        // Only if there is none. A key that cannot be read is not replaced.
        Some(0) => change::create_key(&mut Flash),
        _ => None,
    };
    wipe(&mut key);
    if let Some(public) = public {
        m.public = public;
        HAS_KEY.store(true, Relaxed);
    }
    public.is_some()
}

pub fn public_key() -> Option<[u8; 32]> {
    HAS_KEY
        .load(Relaxed)
        .then(|| unsafe { *addr_of_mut!(MEMORY.public) })
}

pub fn start(_: u32) -> bool {
    let m = unsafe { &mut *addr_of_mut!(MEMORY) };
    if m.config_len == 0 {
        m.config_len = match get(CONFIG, &mut m.config) {
            Some(len) => len,
            None => return false,
        };
    }
    if m.config_len == 0 {
        STATE.store(NEEDS_CONFIG, Relaxed);
        return true;
    }
    let (mut key, mut limit) = ([0; 32], [0; 8]);
    let ok = get(KEY, &mut key) == Some(32) && get(LIMIT, &mut limit) == Some(8);
    if ok && let Some(config) = Config::parse(&m.config[..m.config_len]) {
        let clock = Clock::new(u64::from_be_bytes(limit));
        m.node = Node::new(&mut m.storage, &config, &key, clock, PORT);
        m.host[..config.host.len()].copy_from_slice(config.host.as_bytes());
        ADDRESS.store(config.address.to_bits(), Relaxed);
    }
    wipe(&mut key);
    wipe(&mut m.config);
    m.node.is_some() && unsafe { air_wg_open(ip()) }
}

pub fn state() -> c_int {
    STATE.load(Relaxed).into()
}
pub fn ip() -> u32 {
    ADDRESS.load(Relaxed)
}
/// The board has one peer, and no configuration without a preshared key.
pub fn tunnel(_: u32) -> [Protocol; 2] {
    let session = match STATE.load(Relaxed) {
        CONNECTED => Protocol::PresharedKey,
        _ => Protocol::None,
    };
    [session, Protocol::PresharedKey]
}
pub fn login_url(_: &mut [u8]) -> usize {
    0
}
/// This service has no route that depends on the Wi-Fi network.
pub fn network_left() {}
pub fn check_network() {}
pub fn route(request: &[u8], _confirmed: bool, out: &mut [u8]) -> usize {
    super::route::unsupported(request, out)
}

struct Board;

impl Port for Board {
    fn send(&mut self, to: SocketAddrV4, datagram: &[u8]) {
        unsafe {
            air_wg_send(
                to.ip().to_bits(),
                to.port(),
                datagram.as_ptr(),
                datagram.len(),
            )
        }
    }
    fn deliver(&mut self, packet: &[u8]) {
        unsafe { air_wg_deliver(packet.as_ptr(), packet.len()) }
    }
    fn random(&mut self, out: &mut [u8]) {
        Flash.random(out)
    }
    fn reserve(&mut self, limit: u64) -> bool {
        put(LIMIT, &limit.to_be_bytes())
    }
    fn resolve(&mut self) -> Option<Ipv4Addr> {
        match unsafe { air_wg_resolve(addr_of_mut!(MEMORY.host).cast()) } {
            0 => None,
            ip => Some(Ipv4Addr::from_bits(ip)),
        }
    }
}

/// The only task that touches the node.
#[unsafe(no_mangle)]
extern "C" fn air_wg_task() -> ! {
    let node = unsafe { &mut *addr_of_mut!(MEMORY.node) }.as_mut().unwrap();
    let mut polled = 0;
    loop {
        let mut item = Item {
            data: core::ptr::null_mut(),
            len: 0,
            from: 0,
            port: 0,
            outgoing: false,
        };
        let received = unsafe { air_wg_next(&mut item, 100) };
        let now = unsafe { air_wg_uptime_ms() };
        if received {
            let slice = |len| unsafe { core::slice::from_raw_parts_mut(item.data, len) };
            if item.outgoing {
                let buffer = slice(HEADROOM + item.len + TAILROOM);
                node.outgoing(buffer, item.len, now, &mut Board);
            } else {
                let from = SocketAddrV4::new(Ipv4Addr::from_bits(item.from), item.port);
                node.incoming(slice(item.len), from, now, &mut Board);
            }
            unsafe { air_wg_done() };
        }
        if now - polled >= 100 {
            polled = now;
            node.poll(now, &mut Board);
        }
        let state = match node.state(now) {
            State::Connecting => CONNECTING,
            State::Connected => CONNECTED,
            State::Reconnecting => RECONNECTING,
            State::StorageFailed => ERROR,
        };
        STATE.store(state, Relaxed);
    }
}
