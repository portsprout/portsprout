//! The Tailscale service, implemented by MicroLink behind `main/tailscale.c`.
use super::change::{AUTH_KEY, MAX_AUTH_KEY, Store, TAILSCALE};
use super::device::Flash;
use core::ffi::{CStr, c_int};
use core::net::Ipv4Addr;
use core::ptr::addr_of_mut;
// Exports the C interface that MicroLink calls.
use pq_handshake as _;

unsafe extern "C" {
    fn air_ts_start(priority_peer: u32, auth_key: *const u8) -> bool;
    fn air_ts_state() -> c_int;
    fn air_ts_ip() -> u32;
    fn air_ts_url(buf: *mut u8, len: usize) -> usize;
}

/// The settings of the board for this service. A change of the service erases them.
pub const AREA: &CStr = TAILSCALE;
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
    Flash.erase(AREA);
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
/// Never for an address that a route can have: the tailnet has no private ones.
pub fn reaches(_: Ipv4Addr) -> bool {
    false
}
pub fn login_url(buf: &mut [u8]) -> usize {
    unsafe { air_ts_url(buf.as_mut_ptr(), buf.len()) }
}
