//! The Tailscale service, implemented by MicroLink behind `main/tailscale.c`.
use super::change::{AUTH_KEY, MAX_AUTH_KEY, Store, TAILSCALE};
use super::device::Flash;
use super::route;
use core::ffi::c_int;
use core::ptr::addr_of_mut;
// Exports the C interface that MicroLink calls.
use pq_handshake as _;

unsafe extern "C" {
    fn air_ts_start(priority_peer: u32, auth_key: *const u8) -> bool;
    fn air_ts_state() -> c_int;
    fn air_ts_ip() -> u32;
    fn air_ts_url(buf: *mut u8, len: usize) -> usize;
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
/// The node identity is kept.
pub fn forget() {
    Flash.erase(TAILSCALE);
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
    unsafe { air_ts_start(peer, key.as_ptr()) }
}
pub fn state() -> c_int {
    unsafe { air_ts_state() }
}
pub fn ip() -> u32 {
    unsafe { air_ts_ip() }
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
/// Answers a manager. An image that is not confirmed only reads.
pub fn route(request: &[u8], confirmed: bool, out: &mut [u8]) -> usize {
    let board = route::Board {
        confirmed,
        network: network(),
    };
    route::answer(request, &board, &mut Flash, out)
}
