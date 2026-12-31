//! The Tailscale service, implemented by MicroLink behind `main/tailscale.c`.
use core::ffi::c_int;
// Exports the C interface that MicroLink calls.
use pq_handshake as _;

unsafe extern "C" {
    fn air_ts_start(priority_peer: u32) -> bool;
    fn air_ts_state() -> c_int;
    fn air_ts_ip() -> u32;
    fn air_ts_url(buf: *mut u8, len: usize) -> usize;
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
pub fn forget() {}

/// Called when the radio runs, before there is a network.
pub fn prepare() -> bool {
    true
}
pub fn public_key() -> Option<[u8; 32]> {
    None
}

/// `peer` always gets one of the few peer slots.
pub fn start(peer: u32) -> bool {
    unsafe { air_ts_start(peer) }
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
