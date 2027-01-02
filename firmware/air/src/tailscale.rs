//! The Tailscale service, implemented by MicroLink behind `main/tailscale.c`.
use super::change::{AUTH_KEY, MAX_AUTH_KEY, Store, TAILSCALE};
use super::device::Flash;
use super::route;
use super::serve::Protocol;
use core::ffi::c_int;
use core::ptr::addr_of_mut;
use core::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
// Exports the C interface that MicroLink calls.
use pq_handshake as _;

unsafe extern "C" {
    fn air_ts_start(priority_peer: u32, auth_key: *const u8, host_route: u32) -> bool;
    fn air_ts_state() -> c_int;
    fn air_ts_ip() -> u32;
    fn air_ts_session(peer: u32) -> bool;
    fn air_ts_url(buf: *mut u8, len: usize) -> usize;
    fn air_network_changes() -> u32;
    fn air_ts_lock();
    fn air_ts_unlock();
    fn air_ts_route_host() -> u32;
    fn air_ts_route_allow(ports: *const route::Port, n: c_int, gateway: &[u8; 6]);
    fn air_ts_route_pause();
    fn air_ts_route_close();
    fn air_ts_route_report(out: &mut [u32; 5 + route::COUNTERS]);
    fn air_ts_network(address: &mut [u32; 3], router: &mut [u8; 6], name: &mut [u8; 32]) -> usize;
}

pub const READY: &[u8] = b"portsprout-air 1";

/// There is nothing to configure before the login.
pub fn configure(_: &[u8]) -> bool {
    false
}
pub fn save() -> bool {
    true
}
/// The node identity is kept. Returns whether the rest is gone. The board restarts then, and
/// until that nobody can store a route.
pub fn forget() -> bool {
    unsafe { air_ts_lock() };
    unsafe { air_ts_route_close() };
    let gone = Flash.erase(TAILSCALE);
    if !gone {
        unsafe { air_ts_unlock() };
    }
    gone
}

/// Called when the radio runs, before there is a network.
pub fn prepare() -> bool {
    true
}
pub fn public_key() -> Option<[u8; 32]> {
    None
}

/// `peer` always gets one of the few peer slots.
pub fn start(peer: u32) -> bool {
    // MicroLink keeps the pointer. Ends with a zero, and is empty without a key.
    static mut KEY: [u8; MAX_AUTH_KEY + 1] = [0; MAX_AUTH_KEY + 1];
    let key = unsafe { &mut *addr_of_mut!(KEY) };
    // A key that cannot be read leaves the login link.
    let _ = Flash.get(TAILSCALE, AUTH_KEY, &mut key[..MAX_AUTH_KEY]);
    unsafe { air_ts_start(peer, key.as_ptr(), route::host(&Flash)) }
}
pub fn state() -> c_int {
    unsafe { air_ts_state() }
}
pub fn ip() -> u32 {
    unsafe { air_ts_ip() }
}
/// MicroLink has no other handshake, so every session is a hybrid one.
pub fn tunnel(peer: u32) -> [Protocol; 2] {
    let session = match unsafe { air_ts_session(peer) } {
        true => Protocol::Hybrid,
        false => Protocol::None,
    };
    [session, Protocol::Hybrid]
}
pub fn login_url(buf: &mut [u8]) -> usize {
    unsafe { air_ts_url(buf.as_mut_ptr(), buf.len()) }
}

fn network() -> Option<route::Network> {
    let (mut address, mut router, mut name) = ([0; 3], [0; 6], [0; 32]);
    let name_len = unsafe { air_ts_network(&mut address, &mut router, &mut name) };
    let [address, mask, gateway] = address;
    (name_len > 0).then_some(route::Network {
        address,
        mask,
        gateway,
        router,
        name,
        name_len,
    })
}

struct MicroLink;

impl route::Router for MicroLink {
    fn host(&self) -> u32 {
        unsafe { air_ts_route_host() }
    }
    fn allow(&mut self, ports: &[route::Port], gateway: &[u8; 6]) {
        unsafe { air_ts_route_allow(ports.as_ptr(), ports.len() as c_int, gateway) }
    }
    fn pause(&mut self) {
        unsafe { air_ts_route_pause() }
    }
    fn close(&mut self) {
        unsafe { air_ts_route_close() }
    }
    fn report(&self) -> route::Report {
        let mut out = [0; 5 + route::COUNTERS];
        unsafe { air_ts_route_report(&mut out) };
        let [
            approved,
            control_alive,
            control_age,
            host_age,
            connections,
            ..,
        ] = out;
        route::Report {
            approved: approved != 0,
            control_alive: control_alive != 0,
            control_age,
            host_age,
            connections: connections as u16,
            counters: *out.last_chunk().unwrap(),
        }
    }
}

/// The record and the router change together, and one task at a time changes them. The
/// connection can end at any moment. What was found out before that must not open the
/// route on the next network, so the changes are counted.
fn with_network<T>(f: impl FnOnce(Option<route::Network>) -> T) -> T {
    unsafe { air_ts_lock() };
    let before = unsafe { air_network_changes() };
    let out = f(network());
    if unsafe { air_network_changes() } != before {
        unsafe { air_ts_route_pause() };
    }
    unsafe { air_ts_unlock() };
    out
}

/// Called on the task that handles the events of the radio, before it joins a network again.
pub fn network_left() {
    unsafe { air_ts_route_pause() }
}

/// The record has to be read again although the network is the same.
static UNREAD: AtomicBool = AtomicBool::new(false);

/// Called by the main task all the time.
pub fn check_network() {
    static SEEN: AtomicU32 = AtomicU32::new(0);
    static CALLS: AtomicU32 = AtomicU32::new(0);
    let now = unsafe { air_network_changes() };
    let calls = CALLS.load(Relaxed).wrapping_add(1);
    CALLS.store(calls, Relaxed);
    // Again about once a second
    let again = calls % 50 == 0 && UNREAD.load(Relaxed);
    if again || now != SEEN.load(Relaxed) {
        let read = with_network(|n| route::network_changed(n.as_ref(), &Flash, &mut MicroLink));
        UNREAD.store(!read, Relaxed);
        SEEN.store(now, Relaxed);
    }
}

/// Answers a manager. An image that is not confirmed only reads.
pub fn route(request: &[u8], confirmed: bool, out: &mut [u8]) -> usize {
    with_network(|network| {
        let board = route::Board { confirmed, network };
        let n = route::answer(request, &board, &mut Flash, &mut MicroLink, out);
        if route::unreadable(out) {
            UNREAD.store(true, Relaxed);
        }
        n
    })
}
