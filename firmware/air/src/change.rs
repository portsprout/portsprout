//! A change of the VPN service over the network, without USB.
//!
//! The reserved peer first sends the settings of the next service. They are stored
//! beside the current ones, and only then is an image of that service accepted. The
//! previous service keeps its settings until the reserved peer of the next one has
//! reached the board. If that does not happen, the previous image returns.
//!
//! The record of the change is written first and erased last. Whatever a loss of power
//! leaves behind is completed or removed by [`settle`] at the next start.
use core::ffi::CStr;
use core::net::Ipv4Addr;
use wg_node::Config;

pub const NAME_LEN: usize = 32;
const RECORD_LEN: usize = NAME_LEN + 4;
pub const MAX_AUTH_KEY: usize = 128;
/// Name of the next image, its reserved peer, and the settings of its service.
pub const MAX_LEN: usize = RECORD_LEN + wg_node::MAX_CONFIG_LEN;

/// Areas of the flash storage and names of values
const CHANGE: &CStr = c"change";
const NEXT: &CStr = c"next";
pub const WIREGUARD: &CStr = c"wg";
pub const KEY: &CStr = c"key";
pub const CONFIG: &CStr = c"config";
pub const LIMIT: &CStr = c"limit";
pub const TAILSCALE: &CStr = c"tailscale";
pub const AUTH_KEY: &CStr = c"auth";

pub type Name = [u8; NAME_LEN];

/// The storage of the board.
pub trait Store {
    /// `Some(0)` if there is no such value, `None` if it cannot be read.
    fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize>;
    fn put(&mut self, area: &CStr, name: &CStr, value: &[u8]) -> bool;
    fn erase(&mut self, area: &CStr) -> bool;
    /// Stores the first manager by itself, for versions that know only one.
    fn reserve(&mut self, peer: u32) -> bool;
    fn random(&mut self, out: &mut [u8]);
}

struct Service {
    /// The name of its image
    image: &'static str,
    areas: &'static [&'static CStr],
}
const SERVICES: [Service; 2] = [
    Service {
        image: "portsprout_air",
        // The last three belong to MicroLink.
        areas: &[TAILSCALE, c"microlink", c"ml_peers", c"ml_config"],
    },
    Service {
        image: "portsprout_air_wireguard",
        areas: &[WIREGUARD],
    },
];
/// At the end of the name of an image for the emulator, and of one with the hardened profile
const SUFFIXES: [&str; 2] = ["_qemu", "_hard"];

/// The service of an image, and its suffix. Images with different ones do not replace each
/// other.
fn service(name: &Name) -> Option<(&'static Service, &'static str)> {
    let len = name.iter().position(|&b| b == 0)?;
    let text = core::str::from_utf8(&name[..len]).ok()?;
    if name[len..].iter().any(|&b| b != 0) {
        return None;
    }
    let suffix = SUFFIXES.iter().find(|s| text.ends_with(**s)).unwrap_or(&"");
    let image = text.strip_suffix(suffix)?;
    let service = SERVICES.iter().find(|s| s.image == image)?;
    Some((service, suffix))
}

/// Erases all that these services stored, also after a failure.
fn erase<'a>(services: impl Iterator<Item = &'a Service>, store: &mut impl Store) -> bool {
    let mut ok = true;
    for area in services.flat_map(|s| s.areas) {
        ok &= store.erase(area);
    }
    ok
}

/// The image that a stored change leads to, and its reserved peer.
fn next(store: &impl Store) -> Option<(Name, u32)> {
    let mut record = [0; RECORD_LEN];
    if store.get(CHANGE, NEXT, &mut record)? != RECORD_LEN {
        return None;
    }
    let (name, peer) = record.split_at(NAME_LEN);
    Some((
        name.try_into().ok()?,
        u32::from_be_bytes(peer.try_into().ok()?),
    ))
}

/// Settings of a service that the board can store.
enum Settings<'a> {
    /// Without a key nobody would see the login link.
    AuthKey(&'a [u8]),
    WireGuard(&'a [u8]),
}

impl<'a> Settings<'a> {
    fn parse(service: &Service, peer: Ipv4Addr, body: &'a [u8]) -> Option<Self> {
        if service.areas[0] == WIREGUARD {
            let config = Config::parse(body)?;
            // Otherwise the peer could not confirm the new image.
            return (config.allows(peer) && peer != config.address)
                .then_some(Self::WireGuard(body));
        }
        let tailnet = peer.octets()[0] == 100 && peer.octets()[1] & 0xc0 == 64;
        let text = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
        (tailnet && (1..=MAX_AUTH_KEY).contains(&body.len()) && body.iter().all(text))
            .then_some(Self::AuthKey(body))
    }

    /// Returns the public key that the peer of the board needs, or zeros.
    fn store(&self, store: &mut impl Store) -> Option<[u8; 32]> {
        match self {
            Self::AuthKey(key) => store.put(TAILSCALE, AUTH_KEY, key).then_some([0; 32]),
            Self::WireGuard(config) => {
                let public = create_key(store)?;
                store.put(WIREGUARD, CONFIG, config).then_some(public)
            }
        }
    }
}

/// Stores a new private key for WireGuard and returns its public key. The radio has
/// to run, because the hardware generator is only random then.
pub fn create_key(store: &mut impl Store) -> Option<[u8; 32]> {
    let mut random = [0; 32];
    store.random(&mut random);
    let mut key = wg_node::private_key(random)?;
    super::wipe(&mut random);
    // The key comes last, so that a key always has a limit.
    let stored =
        store.put(WIREGUARD, LIMIT, &0u64.to_be_bytes()) && store.put(WIREGUARD, KEY, &key);
    let public = wg_node::public_key(&key);
    super::wipe(&mut key);
    stored.then_some(public)
}

/// Stores the settings for another service. Returns the name of its image and the
/// public key of the board, which is zero if the service creates its own.
pub fn prepare(own: &Name, body: &[u8], store: &mut impl Store) -> Option<(Name, [u8; 32])> {
    let (record, settings) = body.split_at_checked(RECORD_LEN)?;
    let name: Name = record[..NAME_LEN].try_into().ok()?;
    let peer = u32::from_be_bytes(record[NAME_LEN..].try_into().ok()?);
    let ((next, suffix), (current, same)) = (service(&name)?, service(own)?);
    if next.image == current.image || suffix != same {
        return None;
    }
    let settings = Settings::parse(next, Ipv4Addr::from_bits(peer), settings)?;
    let public = (store.put(CHANGE, NEXT, record) && erase([next].into_iter(), store))
        .then(|| settings.store(store))
        .flatten();
    if public.is_none() {
        discard(next, store);
    }
    Some((name, public?))
}

fn discard(next: &Service, store: &mut impl Store) -> bool {
    erase([next].into_iter(), store) && store.erase(CHANGE)
}

/// The address that may update this image, if it runs because of a change.
pub fn reserved(own: &Name, store: &impl Store) -> Option<u32> {
    next(store).filter(|(name, _)| name == own).map(|(_, p)| p)
}

/// Completes a change to this image, or removes one that did not happen. Only for an
/// image that stays: until then the previous one needs its settings.
pub fn settle(own: &Name, store: &mut impl Store) -> bool {
    let Some((name, peer)) = next(store) else {
        return true;
    };
    if name != *own {
        return match service(&name) {
            Some((next, _)) => discard(next, store),
            None => store.erase(CHANGE),
        };
    }
    let Some((current, _)) = service(own) else {
        return false;
    };
    let others = SERVICES.iter().filter(|s| s.image != current.image);
    super::managers::store(&[peer, 0, 0, 0], store)
        && erase(others, store)
        // The key has served its purpose. The node has an identity now.
        && (current.areas[0] != TAILSCALE || store.erase(TAILSCALE))
        && store.erase(CHANGE)
}
