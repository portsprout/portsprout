//! The configuration of the WireGuard service: a file in the format of `wg-quick`
//! without a private key. The rules are those of `tools/airctl/wireguard.go`, and
//! the result has the form that `Config` in `crates/wg-node` reads.
use std::fmt;
use std::net::Ipv4Addr;

use crate::secret::Secret;

const MAX_ALLOWED: usize = 8;
const MAX_HOST: usize = 253;
const MAX_CONFIG: usize = 1 + 4 + 32 + 32 + 2 + 2 + 1 + 5 * MAX_ALLOWED + MAX_HOST;
const VERSION: u8 = 1;
const KEEPALIVE: u16 = 25;

/// Why a file is refused. It never repeats a value, which could be a secret.
#[derive(Debug, PartialEq)]
pub struct Problem {
    /// Counted from 1. `None` if something is missing.
    pub line: Option<usize>,
    pub reason: &'static str,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(n) => write!(f, "Line {n}: {}", self.reason),
            None => f.write_str(self.reason),
        }
    }
}

/// What the file says besides the keys.
#[derive(Clone, Debug, PartialEq)]
pub struct Tunnel {
    pub address: Ipv4Addr,
    pub host: String,
    allowed: Vec<(Ipv4Addr, u8)>,
}

impl Tunnel {
    /// The board accepts packets from this address.
    pub fn allows(&self, address: Ipv4Addr) -> bool {
        let network = |bits| address.to_bits() & mask(bits);
        self.allowed.iter().any(|(n, b)| network(*b) == n.to_bits())
    }
}

const SETTINGS: [(&str, &str); 7] = [
    ("[interface]", "PrivateKey"),
    ("[interface]", "Address"),
    ("[peer]", "PublicKey"),
    ("[peer]", "PresharedKey"),
    ("[peer]", "Endpoint"),
    ("[peer]", "AllowedIPs"),
    ("[peer]", "PersistentKeepalive"),
];

/// Returns the configuration for the board, which contains the preshared key, and
/// the rest of the file.
pub fn parse(text: &[u8]) -> Result<(Secret, Tunnel), Problem> {
    let (mut address, mut endpoint) = (None, None);
    let (mut public, mut preshared) = (None, None);
    let mut allowed = Vec::new();
    let mut keepalive = KEEPALIVE;
    let mut section = "";
    let mut seen = Vec::new();
    for (i, line) in text.split(|&b| b == b'\n').enumerate() {
        let fail = |reason| Problem {
            line: Some(i + 1),
            reason,
        };
        let line = line.split(|&b| b == b'#').next().unwrap_or_default();
        let line = std::str::from_utf8(line).map_err(|_| fail("This is not text."))?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') {
            section = ["[interface]", "[peer]"]
                .into_iter()
                .find(|s| line.eq_ignore_ascii_case(s))
                .ok_or_else(|| fail("Unknown section."))?;
            if seen.contains(&(section, "")) {
                return Err(fail("The board has one interface and one peer."));
            }
            seen.push((section, ""));
            continue;
        }
        let (name, value) = line
            .split_once('=')
            .ok_or_else(|| fail("Expected a name and a value."))?;
        let (name, value) = (name.trim(), value.trim());
        let setting = SETTINGS
            .into_iter()
            .find(|(s, n)| *s == section && name.eq_ignore_ascii_case(n))
            .ok_or_else(|| fail("The board has no use for this setting. Remove it."))?;
        if seen.contains(&setting) && setting.1 != "AllowedIPs" {
            return Err(fail("Repeated setting."));
        }
        seen.push(setting);
        match setting.1 {
            "PrivateKey" => {
                return Err(fail(
                    "Remove PrivateKey. The board creates its own and never reveals it.",
                ));
            }
            "Address" => {
                let (a, _) = network(value)
                    .filter(|(a, _)| usable(*a))
                    .ok_or_else(|| fail("Address has to be one IPv4 address."))?;
                address = Some(a);
            }
            "PublicKey" => {
                let key = key(value).ok_or_else(|| fail("PublicKey is not a WireGuard key."))?;
                public = Some(key);
            }
            "PresharedKey" => {
                let key = key(value)
                    .ok_or_else(|| fail("PresharedKey is not a WireGuard key, or is zero."))?;
                preshared = Some(key);
            }
            "Endpoint" => {
                let parts = value.split_once(':').and_then(|(host, port)| {
                    let port = number(port).filter(|&p| p > 0)?;
                    valid_host(host).then(|| (host.to_owned(), port))
                });
                endpoint = Some(parts.ok_or_else(|| {
                    fail("Endpoint has to be a name or an IPv4 address, and a port.")
                })?);
            }
            "AllowedIPs" => {
                for item in value.split(',') {
                    let (a, bits) = network(item.trim())
                        .filter(|(a, b)| usable(*a) && a.to_bits() & !mask(*b) == 0)
                        .ok_or_else(|| fail("AllowedIPs has to be a list of IPv4 networks."))?;
                    if bits < 8 {
                        return Err(fail(
                            "The board is an end node. AllowedIPs cannot be larger than a /8.",
                        ));
                    }
                    allowed.push((a, bits));
                }
            }
            _ => {
                keepalive = number(value)
                    .filter(|n| (1..=120).contains(n))
                    .ok_or_else(|| fail("PersistentKeepalive has to be 1 to 120 seconds."))?;
            }
        }
    }

    let missing = |reason| Problem { line: None, reason };
    let address = address.ok_or_else(|| missing("Address is missing."))?;
    let public = public.ok_or_else(|| missing("PublicKey is missing."))?;
    let preshared = preshared.ok_or_else(|| {
        missing("PresharedKey is missing. The board requires one. `wg genpsk` creates it.")
    })?;
    let (host, port) = endpoint.ok_or_else(|| missing("Endpoint is missing."))?;
    if !(1..=MAX_ALLOWED).contains(&allowed.len()) {
        return Err(missing("AllowedIPs has to have one to eight networks."));
    }
    let mut config = Secret::with_capacity(MAX_CONFIG);
    config.extend(&[VERSION]);
    config.extend(&address.octets());
    config.extend(public.bytes());
    config.extend(preshared.bytes());
    config.extend(&keepalive.to_be_bytes());
    config.extend(&port.to_be_bytes());
    config.extend(&[allowed.len() as u8]);
    for (a, bits) in &allowed {
        config.extend(&a.octets());
        config.extend(&[*bits]);
    }
    config.extend(host.as_bytes());
    let tunnel = Tunnel {
        address,
        host,
        allowed,
    };
    Ok((config, tunnel))
}

fn mask(bits: u8) -> u32 {
    u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0)
}

/// A decimal number without a sign, which `parse` alone would accept.
fn number(text: &str) -> Option<u16> {
    let digits = text.bytes().all(|b| b.is_ascii_digit());
    digits.then(|| text.parse().ok())?
}

/// An address with or without a prefix length.
fn network(text: &str) -> Option<(Ipv4Addr, u8)> {
    let Some((address, bits)) = text.split_once('/') else {
        return Some((text.parse().ok()?, 32));
    };
    let bits = Some(bits).filter(|b| b.len() == 1 || !b.starts_with('0'));
    let bits = number(bits?).filter(|&b| b <= 32)?;
    Some((address.parse().ok()?, bits as u8))
}

/// The address of a host or of a network with hosts.
fn usable(a: Ipv4Addr) -> bool {
    !(a.is_unspecified()
        || a.is_loopback()
        || a.is_multicast()
        || a.is_link_local()
        || a.is_broadcast())
}

fn valid_host(host: &str) -> bool {
    let valid = |b: u8| b.is_ascii_alphanumeric() || b == b'.' || b == b'-';
    (1..=MAX_HOST).contains(&host.len()) && host.bytes().all(valid)
}

const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// A key of 32 bytes that is not zero.
fn key(text: &str) -> Option<Secret> {
    let key = unbase64(text.as_bytes())?;
    (key.len() == 32 && key.bytes().iter().any(|&b| b != 0)).then_some(key)
}

/// The bytes of a text in the only valid notation (RFC 4648).
pub fn unbase64(text: &[u8]) -> Option<Secret> {
    let digits = text.strip_suffix(b"=").unwrap_or(text);
    let digits = digits.strip_suffix(b"=").unwrap_or(digits);
    if text.len() % 4 != 0 {
        return None;
    }
    let mut out = Secret::with_capacity(digits.len() * 3 / 4);
    let (mut bits, mut count) = (0u32, 0);
    for d in digits {
        let value = match d {
            b'A'..=b'Z' => d - b'A',
            b'a'..=b'z' => d - b'a' + 26,
            b'0'..=b'9' => d - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        };
        bits = bits << 6 | u32::from(value);
        count += 6;
        if count >= 8 {
            count -= 8;
            out.extend(&[(bits >> count) as u8]);
            bits &= (1 << count) - 1;
        }
    }
    (bits == 0).then_some(out)
}

pub fn base64(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk
            .iter()
            .chain(&[0, 0])
            .take(3)
            .fold(0, |n, &b| n << 8 | usize::from(b));
        for i in 0..4 {
            let digit = DIGITS[n >> (18 - 6 * i) & 63] as char;
            out.push(if i <= chunk.len() { digit } else { '=' });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_matches_rfc_4648() {
        for (text, want) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(base64(text.as_bytes()), want);
            assert_eq!(unbase64(want.as_bytes()).unwrap().bytes(), text.as_bytes());
        }
        for wrong in ["Zg", "Zg=", "Zh==", "Z===", "====", "Zm9v\n", "Zm-v"] {
            assert!(unbase64(wrong.as_bytes()).is_none(), "{wrong}");
        }
    }

    #[test]
    fn keys_have_one_notation() {
        let bytes: Vec<u8> = (0..32).map(|i| i * 7 + 3).collect();
        let text = base64(&bytes);
        assert_eq!(key(&text).unwrap().bytes(), bytes);
        // Bits after the end of the key
        let last = DIGITS.iter().position(|&d| d == text.as_bytes()[42]);
        let mut other = text[..42].to_owned();
        other.push(DIGITS[last.unwrap() + 1] as char);
        assert!(key(&format!("{other}=")).is_none());
        for wrong in [&text[1..], &text[..43], &text.replace('=', "A"), ""] {
            assert!(key(wrong).is_none());
        }
        assert!(key(&base64(&[0; 32])).is_none());
    }
}
