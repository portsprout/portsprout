//! The rules for a WireGuard configuration. The cases are those of
//! `tools/airctl/wireguard_test.go`, which has the same rules.
mod board;

use std::net::Ipv4Addr;

use board::{PRESHARED, tunnel_config, tunnel_file};
use sprout::files::{TunnelError, load_tunnel};
use sprout::wireguard::{Problem, base64, parse};

fn refused(text: &str) -> Problem {
    match parse(text.as_bytes()) {
        Ok(_) => panic!("accepted:\n{text}"),
        Err(p) => p,
    }
}

#[test]
fn a_file_becomes_what_the_board_stores() {
    let (config, tunnel) = parse(tunnel_file().as_bytes()).unwrap();
    assert_eq!(config.bytes(), tunnel_config());
    assert_eq!(tunnel.address, Ipv4Addr::new(198, 51, 100, 2));
    assert_eq!(tunnel.host, "vpn.example.com");
    for (address, allowed) in [
        ([198, 51, 100, 1], true),
        ([203, 0, 113, 9], true),
        ([198, 51, 100, 3], false),
        ([198, 51, 100, 2], false),
    ] {
        assert_eq!(tunnel.allows(address.into()), allowed, "{address:?}");
    }
    // Line ends of Windows, other capitals and a keepalive
    let text = tunnel_file()
        .replace("[Peer]", "[PEER]\nPERSISTENTKEEPALIVE = 120")
        .replace('\n', "\r\n");
    let (config, _) = parse(text.as_bytes()).unwrap();
    assert_eq!(config.bytes()[69..71], [0, 120]);
}

#[test]
fn what_the_board_would_not_follow_is_refused() {
    let file = tunnel_file();
    let public = base64(&[7; 32]);
    let secret = base64(&PRESHARED);
    let zero = base64(&[0; 32]);
    let long = base64(&[9; 33]);
    let preshared = format!("PresharedKey = {secret}");
    let private = format!("PrivateKey = {secret}\nAddress");
    let two = "Address = 198.51.100.2/32\nAddress = 198.51.100.4/32";
    let cases: [(&str, &str, &str, Option<usize>); 35] = [
        ("private key", "Address", &private, Some(2)),
        ("no preshared key", &preshared, "", None),
        ("zero preshared key", &secret, &zero, Some(6)),
        ("short preshared key", &secret, &secret[4..], Some(6)),
        ("long preshared key", &secret, &long, Some(6)),
        ("not base64", &secret[40..], "CQk!", Some(6)),
        ("preshared key alone", &preshared, &secret[..43], Some(6)),
        ("no public key", &format!("publickey={public}"), "", None),
        ("zero public key", &public, &zero, Some(5)),
        ("no address", "Address = 198.51.100.2/32", "", None),
        ("two addresses", "Address = 198.51.100.2/32", two, Some(3)),
        (
            "IPv6 address",
            "198.51.100.2/32",
            "2001:db8::2/128",
            Some(2),
        ),
        ("loopback address", "198.51.100.2/32", "127.0.0.1", Some(2)),
        ("link-local", "198.51.100.2/32", "169.254.0.1", Some(2)),
        ("prefix", "198.51.100.2/32", "198.51.100.2/33", Some(2)),
        (
            "prefix, zeros",
            "198.51.100.2/32",
            "198.51.100.2/032",
            Some(2),
        ),
        ("prefix, sign", "203.0.113.0/24", "203.0.113.0/+24", Some(8)),
        ("default route", "203.0.113.0/24", "0.0.0.0/0", Some(8)),
        ("larger than a /8", "203.0.113.0/24", "10.0.0.0/7", Some(8)),
        ("IPv6 network", "203.0.113.0/24", "2001:db8::/32", Some(8)),
        (
            "address in network",
            "203.0.113.0/24",
            "203.0.113.1/24",
            Some(8),
        ),
        ("empty item", "203.0.113.0/24", "", Some(8)),
        (
            "no allowed addresses",
            "AllowedIPs = 198.51.100.1/32, 203.0.113.0/24",
            "",
            None,
        ),
        (
            "nine networks",
            "203.0.113.0/24",
            "203.0.113.1, 203.0.113.2, 203.0.113.3, 203.0.113.4, 203.0.113.5, 203.0.113.6, \
             203.0.113.7, 203.0.113.8",
            None,
        ),
        ("no endpoint", "Endpoint = vpn.example.com:51820", "", None),
        ("no port", ":51820", "", Some(7)),
        ("port zero", ":51820", ":0", Some(7)),
        ("port with a sign", ":51820", ":+51820", Some(7)),
        ("IPv6 endpoint", "vpn.example.com", "[2001:db8::1]", Some(7)),
        (
            "no keepalive",
            "Endpoint",
            "PersistentKeepalive = 0\nEndpoint",
            Some(7),
        ),
        ("command", "Address", "PostUp = true\nAddress", Some(2)),
        ("second peer", "AllowedIPs", "[Peer]\nAllowedIPs", Some(8)),
        ("unknown section", "[Interface]", "[Network]", Some(1)),
        ("no section", "[Interface]", "", Some(2)),
        ("not a setting", "Address = ", "Address ", Some(2)),
    ];
    for (name, from, to, line) in cases {
        let text = file.replacen(from, to, 1);
        assert_ne!(text, file, "{name}: the case changes nothing");
        let problem = refused(&text);
        assert_eq!(problem.line, line, "{name}: {problem}");
        let shown = format!("{problem} {problem:?}");
        assert!(!shown.contains(&secret[4..20]), "{name}: {shown}");
    }
    assert_eq!(parse(b"\xff\xfe").unwrap_err().line, Some(1));
    // A comment can have any encoding.
    let comment = [b"# caf\xe9\n", file.as_bytes()].concat();
    assert!(parse(&comment).is_ok());
}

#[test]
fn the_messages_say_what_to_do() {
    let secret = format!("PresharedKey = {}\n", base64(&PRESHARED));
    let problem = refused(&tunnel_file().replace(&secret, ""));
    assert_eq!(
        problem.to_string(),
        "PresharedKey is missing. The board requires one. `wg genpsk` creates it."
    );
    let problem = refused("[Interface]\nPrivateKey = x\n");
    assert_eq!(
        problem.to_string(),
        "Line 2: Remove PrivateKey. The board creates its own and never reveals it."
    );
}

#[test]
fn only_small_regular_files_are_read() {
    let folder = env!("CARGO_MANIFEST_DIR");
    let load = |path: &str| load_tunnel(path.as_ref()).unwrap_err();
    assert_eq!(load(folder), TunnelError::TooLarge);
    assert_eq!(load("/dev/zero"), TunnelError::TooLarge);
    let missing = load(&format!("{folder}/missing"));
    assert_eq!(missing, TunnelError::Io(std::io::ErrorKind::NotFound));
}

#[test]
fn debug_output_holds_no_key() {
    let shown = format!("{:?}", parse(tunnel_file().as_bytes()).unwrap());
    assert!(shown.starts_with("(Secret, Tunnel"), "{shown}");
    assert!(!shown.contains("9, 9") && !shown.contains(&base64(&PRESHARED)));
}
