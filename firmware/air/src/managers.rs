//! The tunnel addresses that may inspect and update the board.
use super::change::Store;
use core::ffi::CStr;

pub const MAX: usize = 4;
/// Longest list on the wire: IPv4 addresses, big endian
pub const MAX_LEN: usize = 4 * MAX;

const AREA: &CStr = c"air";
/// The whole list in one value, so that a loss of power leaves the old or the new one.
const LIST: &CStr = c"managers";
/// Comes before the addresses. Earlier versions stored all but the first one here,
/// without this byte.
const WHOLE: u8 = 1;

/// The first one is the reserved peer. 0 marks an empty place.
pub type Managers = [u32; MAX];

/// `None` for an address that is not one, or a list that is too long. An empty list
/// is valid: nobody may manage the board over the network.
pub fn parse(body: &[u8]) -> Option<Managers> {
    let (addresses, rest) = body.as_chunks::<4>();
    let mut out = [0; MAX];
    if !rest.is_empty() || addresses.len() > MAX {
        return None;
    }
    for (slot, a) in out.iter_mut().zip(addresses) {
        *slot = u32::from_be_bytes(*a);
        if *slot == 0 {
            return None;
        }
    }
    Some(out)
}

pub fn to_bytes(list: &Managers) -> [u8; MAX_LEN] {
    let mut out = [0; MAX_LEN];
    for (to, a) in out.as_chunks_mut::<4>().0.iter_mut().zip(list) {
        *to = a.to_be_bytes();
    }
    out
}

/// The stored list. `first` is its first address, which is also stored by itself.
pub fn stored(first: u32, store: &impl Store) -> Managers {
    let mut buf = [0; 4 + 1 + MAX_LEN];
    buf[..4].copy_from_slice(&first.to_be_bytes());
    let n = store.get(AREA, LIST, &mut buf[4..]).unwrap_or(0);
    match buf[4..4 + n].split_first() {
        Some((&WHOLE, list)) if list.len() % 4 == 0 => parse(list),
        _ => parse(&buf[..4 + n]),
    }
    .unwrap_or([first, 0, 0, 0])
}

pub fn store(list: &Managers, store: &mut impl Store) -> bool {
    let count = list.iter().take_while(|&&a| a != 0).count();
    let mut value = [WHOLE; 1 + MAX_LEN];
    value[1..].copy_from_slice(&to_bytes(list));
    let ok = store.put(AREA, LIST, &value[..1 + 4 * count]);
    if ok {
        store.reserve(list[0]);
    }
    ok
}
