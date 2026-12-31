use core::net::Ipv4Addr;
use wg_proto::{AllowedIp, SecretKey};

/// Allowed networks per configuration.
pub const MAX_ALLOWED: usize = 8;
pub const MAX_HOST_LEN: usize = 253;
const FIXED: usize = 1 + 4 + 32 + 32 + 2 + 2 + 1;
pub const MAX_CONFIG_LEN: usize = FIXED + 5 * MAX_ALLOWED + MAX_HOST_LEN;
const VERSION: u8 = 1;
/// A larger network would in effect be a default route.
const MIN_PREFIX: u8 = 8;

/// A checked configuration. The encoded form, all numbers big-endian:
///
/// | Bytes | Field |
/// | --- | --- |
/// | 1 | Version, 1 |
/// | 4 | Tunnel address of the node |
/// | 32 | Public key of the peer |
/// | 32 | Preshared key, not zero |
/// | 2 | Persistent keepalive in seconds, 1 to 120 |
/// | 2 | Port of the endpoint |
/// | 1 | Number of allowed networks, 1 to 8 |
/// | 5 each | Network address and prefix length, 8 to 32 |
/// | rest | Name or IPv4 address of the endpoint |
pub struct Config<'a> {
    pub address: Ipv4Addr,
    pub peer: [u8; 32],
    pub(crate) preshared_key: SecretKey,
    pub keepalive_s: u16,
    pub port: u16,
    pub host: &'a str,
    allowed: [AllowedIp; MAX_ALLOWED],
    count: usize,
}

fn host_address(a: Ipv4Addr) -> bool {
    !(a.is_unspecified() || a.is_loopback() || a.is_multicast() || a.is_broadcast())
}

impl<'a> Config<'a> {
    pub fn parse(mut b: &'a [u8]) -> Option<Self> {
        let mut take = |n: usize| {
            let (head, rest) = b.split_at_checked(n)?;
            b = rest;
            Some(head)
        };
        let word = |b: &[u8]| u16::from_be_bytes([b[0], b[1]]);
        let ip = |b: &[u8]| Ipv4Addr::new(b[0], b[1], b[2], b[3]);

        if take(1)? != [VERSION] {
            return None;
        }
        let address = ip(take(4)?);
        let peer: [u8; 32] = take(32)?.try_into().ok()?;
        let preshared_key = SecretKey::from_bytes(take(32)?.try_into().ok()?);
        let keepalive_s = word(take(2)?);
        let port = word(take(2)?);
        let count = take(1)?[0] as usize;
        if !host_address(address)
            || peer == [0; 32]
            || preshared_key.as_bytes() == &[0; 32]
            || !(1..=120).contains(&keepalive_s)
            || port == 0
            || !(1..=MAX_ALLOWED).contains(&count)
        {
            return None;
        }
        let mut allowed = [AllowedIp::v4(Ipv4Addr::BROADCAST, 32); MAX_ALLOWED];
        for slot in &mut allowed[..count] {
            let net = take(5)?;
            let (net, prefix) = (ip(net), net[4]);
            if !(MIN_PREFIX..=32).contains(&prefix)
                || !host_address(net)
                || net.to_bits() & u32::MAX.checked_shr(prefix.into()).unwrap_or(0) != 0
            {
                return None;
            }
            *slot = AllowedIp::v4(net, prefix);
        }
        let name = |b: &u8| b.is_ascii_alphanumeric() || *b == b'.' || *b == b'-';
        if b.is_empty() || b.len() > MAX_HOST_LEN || !b.iter().all(name) {
            return None;
        }
        Some(Self {
            address,
            peer,
            preshared_key,
            keepalive_s,
            port,
            host: core::str::from_utf8(b).ok()?,
            allowed,
            count,
        })
    }

    pub fn allowed(&self) -> &[AllowedIp] {
        &self.allowed[..self.count]
    }

    pub fn allows(&self, address: Ipv4Addr) -> bool {
        self.allowed().iter().any(|a| a.matches(address.into()))
    }
}
