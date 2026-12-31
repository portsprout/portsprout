//! The tunnel addresses that may inspect and update the board.
use super::change::Store;
use core::ffi::CStr;

pub const MAX: usize = 4;
/// Longest list on the wire: IPv4 addresses, big endian
pub const MAX_LEN: usize = 4 * MAX;

const AREA: &CStr = c"air";
/// Without the first one, which versions that knew only one store by itself.
const OTHERS: &CStr = c"managers";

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

/// The stored list, from its first address and what is stored beside it.
pub fn stored(first: u32, store: &impl Store) -> Managers {
    let mut buf = [0; MAX_LEN];
    buf[..4].copy_from_slice(&first.to_be_bytes());
    let n = store.get(AREA, OTHERS, &mut buf[4..]).unwrap_or(0);
    match parse(&buf[..4 + n]) {
        Some(list) if n <= MAX_LEN - 4 => list,
        _ => [first, 0, 0, 0],
    }
}

pub fn store(list: &Managers, store: &mut impl Store) -> bool {
    let count = list.iter().take_while(|&&a| a != 0).count();
    // This also removes the others.
    store.reserve(list[0]) && (count < 2 || store.put(AREA, OTHERS, &to_bytes(list)[4..4 * count]))
}
