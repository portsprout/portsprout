//! A WireGuard end node that connects out to one peer.
//!
//! [wg-proto](https://crates.io/crates/wg-proto) provides the handshake, the
//! cookies, the transport encryption and the replay filter. This crate adds what
//! an unattended device needs around it:
//!
//! - [`Config`]: a bounded binary configuration with a mandatory preshared key.
//! - [`Clock`]: handshake timestamps that increase across restarts without a clock.
//! - [`Guard`]: limits for incoming handshakes.
//! - [`filter`]: what may enter and leave through the tunnel.
//! - [`Node`]: timers, roaming and reconnection. It replaces the timers of
//!   wg-proto 0.1.0, which start a new handshake 15 seconds after every keepalive
//!   that has no answer, although WireGuard never answers keepalives.
//!
//! Nothing here allocates, blocks or knows a socket. See [`Port`].
#![no_std]
#![forbid(unsafe_code)]

mod clock;
mod config;
pub mod filter;
mod guard;
mod node;

pub use clock::{Clock, STEP_SECONDS};
pub use config::{Config, MAX_ALLOWED, MAX_CONFIG_LEN, MAX_HOST_LEN};
pub use guard::Guard;
pub use node::{HEADROOM, MTU, Node, Port, State, Storage, TAILROOM};

use wg_proto::{Crypto, SoftwareCrypto};
use zeroize::Zeroize;

/// The public key of a private key.
pub fn public_key(private: &[u8; 32]) -> [u8; 32] {
    SoftwareCrypto.public_key(private)
}

/// Turns 32 random bytes into an X25519 private key in the usual clamped form.
/// Refuses the output of a random generator that is stuck.
pub fn private_key(mut random: [u8; 32]) -> Option<[u8; 32]> {
    if random.iter().all(|&b| b == random[0]) {
        random.zeroize();
        return None;
    }
    random[0] &= 0xf8;
    random[31] = random[31] & 0x7f | 0x40;
    Some(random)
}
