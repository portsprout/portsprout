//! Whether the holder of the project's keys signed a release. GitHub and everybody who can
//! publish there have no part in this: the keys are in this program, and signing happens
//! elsewhere.
use minisign_verify::{Error, PublicKey, Signature};
use serde_json::Value;

/// What follows `release.json` in the names of its signatures: Ed25519, and SLH-DSA, which
/// also withstands quantum computers
pub const ENDINGS: [&str; 2] = [".minisig", ".minisig2"];
/// Of an Ed25519 and of an SLH-DSA key. A pair of two keys of one kind would be half a check.
const KINDS: [&str; 2] = ["RW", "U0"];

/// Two keys that sign together. A flaw in one algorithm is then not enough.
#[derive(Clone, Debug)]
pub struct Pair([PublicKey; 2]);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// By none of the keys. The project may have new ones.
    Unknown,
    Wrong,
}

/// The keys that this sprout trusts. None: releases are not signed yet.
pub fn trusted() -> Vec<Pair> {
    pairs(include_str!("../../release/keys.json")).expect("keys.json is checked by a test")
}

pub fn pairs(text: &str) -> Option<Vec<Pair>> {
    let all: Value = serde_json::from_str(text).ok()?;
    let key = |v: &Value, kind| {
        let text = v.as_str().filter(|t| t.starts_with(kind))?;
        PublicKey::from_base64(text).ok()
    };
    let pair = |v: &Value| {
        Some(Pair([
            key(&v["ed25519"], KINDS[0])?,
            key(&v["slh_dsa"], KINDS[1])?,
        ]))
    };
    all.as_array()?.iter().map(pair).collect()
}

/// Both signatures have to come from the same pair. They cover the bytes as they arrived, so
/// this comes before anything is read from them.
pub fn check(bytes: &[u8], signatures: [&[u8]; 2], trusted: &[Pair]) -> Result<(), Fault> {
    let read = |b| Signature::decode(std::str::from_utf8(b).ok()?).ok();
    let [Some(first), Some(second)] = signatures.map(read) else {
        return Err(Fault::Wrong);
    };
    let mut fault = Fault::Unknown;
    for Pair([ed25519, slh_dsa]) in trusted {
        match (
            ed25519.verify(bytes, &first, false),
            slh_dsa.verify(bytes, &second, false),
        ) {
            (Ok(()), Ok(())) => return Ok(()),
            (Err(Error::UnexpectedKeyId), Err(Error::UnexpectedKeyId)) => {}
            _ => fault = Fault::Wrong,
        }
    }
    Err(fault)
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &[u8] = include_bytes!("../../release/examples/release.json");
    const KEYS: &str = include_str!("../../release/examples/signatures/keys.json");
    const FIRST: [&[u8]; 2] = [
        include_bytes!("../../release/examples/signatures/first.minisig"),
        include_bytes!("../../release/examples/signatures/first.minisig2"),
    ];
    const SECOND: [&[u8]; 2] = [
        include_bytes!("../../release/examples/signatures/second.minisig"),
        include_bytes!("../../release/examples/signatures/second.minisig2"),
    ];

    #[test]
    fn both_keys_of_one_pair_sign() {
        let both = pairs(KEYS).unwrap();
        let (first, second) = both.split_at(1);
        assert_eq!(check(TEXT, FIRST, first), Ok(()));
        // The spare pair, and a sprout that has it only
        assert_eq!(check(TEXT, SECOND, &both), Ok(()));
        assert_eq!(check(TEXT, SECOND, second), Ok(()));
        assert_eq!(check(TEXT, SECOND, first), Err(Fault::Unknown));
        assert_eq!(check(TEXT, FIRST, &[]), Err(Fault::Unknown));
        for mixed in [
            [FIRST[0], SECOND[1]],
            [SECOND[0], FIRST[1]],
            [FIRST[0], FIRST[0]],
            [FIRST[1], FIRST[0]],
            [FIRST[0], b""],
            [b"", FIRST[1]],
            [FIRST[0], &[0xff; 200]],
        ] {
            for trusted in [first, second, &both] {
                assert_eq!(check(TEXT, mixed, trusted), Err(Fault::Wrong));
            }
        }
    }

    #[test]
    fn every_byte_counts() {
        let trusted = pairs(KEYS).unwrap();
        for at in [0, TEXT.len() / 2, TEXT.len() - 1] {
            let mut text = TEXT.to_vec();
            text[at] ^= 1;
            assert_eq!(check(&text, FIRST, &trusted), Err(Fault::Wrong));
        }
        let longer = [TEXT, b"\n"].concat();
        assert_eq!(check(&longer, FIRST, &trusted), Err(Fault::Wrong));
        // One of the two is damaged: in the signature, and in the signed comment
        for n in 0..2 {
            let line = FIRST[n].iter().position(|b| *b == b'\n').unwrap();
            let comment = FIRST[n].windows(7).position(|w| w == b"example").unwrap();
            for at in [line + 60, comment] {
                let mut damaged = FIRST[n].to_vec();
                damaged[at] = if damaged[at] == b'A' { b'B' } else { b'A' };
                let mut signatures = FIRST;
                signatures[n] = &damaged;
                assert_eq!(check(TEXT, signatures, &trusted), Err(Fault::Wrong));
            }
        }
    }

    #[test]
    fn keys_are_complete_pairs() {
        trusted();
        assert!(pairs("[]").unwrap().is_empty());
        assert_eq!(pairs(KEYS).unwrap().len(), 2);
        for bad in [
            "",
            "{}",
            "[{}]",
            &KEYS.replacen("slh_dsa", "other", 1),
            &KEYS.replacen("RW", "Rx", 1),
            &KEYS.replacen("Tr\"", "\"", 1),
            // Two keys of one kind
            &KEYS
                .replacen("slh_dsa", "x", 1)
                .replacen("ed25519", "slh_dsa", 1),
        ] {
            assert!(pairs(bad).is_none(), "{bad}");
        }
    }
}
