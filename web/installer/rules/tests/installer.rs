//! What the page gets from the rules. The rules themselves are tested in `tools/sprout`,
//! and the whole page in `web/installer/test`.
use installer_rules::Installer;
use installer_rules::flash::{HEAD, SECTOR, crc32};
use installer_rules::secret::Secret;
use installer_rules::wireguard::base64;
use sha2::{Digest, Sha256};

/// A sound image of this program.
fn image(project: &str) -> Vec<u8> {
    versioned(project, "0.2.0", Some(1))
}

fn versioned(project: &str, version: &str, security: Option<u8>) -> Vec<u8> {
    let mut b = vec![0; 24 + 8 + 1000];
    b[..2].copy_from_slice(&[0xe9, 1]);
    b[12] = 5; // ESP32-C3
    b[23] = 1; // a hash follows
    b[28..32].copy_from_slice(&1000u32.to_le_bytes());
    b[32..36].copy_from_slice(&0xabcd_5432u32.to_le_bytes());
    b[48..48 + version.len()].copy_from_slice(version.as_bytes());
    if let Some(security) = security {
        b[288..296].copy_from_slice(&[b'P', b'S', b'P', b'R', security, 0, 0, 0]);
    }
    b[80..80 + project.len()].copy_from_slice(project.as_bytes());
    b[176..180].copy_from_slice(&[0x2c, 0x91, 0x5f, 0x7d]);
    b.resize((b.len() + 16) / 16 * 16, 0);
    b.extend(&Sha256::digest(&b)[..]);
    b
}

/// The partitions of the firmware.
fn table() -> Vec<u8> {
    let parts: [(u8, u8, u32, u32); 4] = [
        (1, 2, 0x9000, 0x6000),
        (1, 0, 0x10000, 0x2000),
        (0, 0x10, 0x20000, 0x1e_0000),
        (0, 0x11, 0x20_0000, 0x1e_0000),
    ];
    let mut b = Vec::new();
    for (kind, subtype, offset, size) in parts {
        b.extend([0xaa, 0x50, kind, subtype]);
        b.extend(offset.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend([0; 20]);
    }
    b.resize(0xc00, 0xff);
    b
}

fn with_releases() -> Installer {
    let mut i = Installer::default();
    for (project, name) in [
        ("portsprout_air", "Tailscale"),
        ("portsprout_air_wireguard", "WireGuard"),
    ] {
        let said = i.release(&image("bootloader"), &table(), &image(project));
        assert!(said.contains(&format!("name {name}\n")), "{said}");
        assert!(said.contains("build 2c915f7d\n"), "{said}");
        assert!(said.ends_with("version 0.2.0\nsecurity 1\n"), "{said}");
    }
    i
}

fn blank() -> Secret {
    Secret::new(vec![0xff; HEAD as usize])
}

const FILE: &str = "[Interface]\nAddress = 198.51.100.2/32\n[Peer]\nEndpoint = vpn.example.com:51820\n\
                    AllowedIPs = 198.51.100.1/32, 203.0.113.0/24\n";

fn file() -> String {
    let (public, preshared) = (base64(&[7; 32]), base64(&[9; 32]));
    format!("{FILE}PublicKey = {public}\nPresharedKey = {preshared}\n")
}

fn frame(body: &[u8]) -> Vec<u8> {
    [&[0xc0], body, &[0xc0]].concat()
}

fn status(state: u8) -> Vec<u8> {
    let mut body = [0; 19];
    body[..2].copy_from_slice(&[b'S', state]);
    frame(&body)
}

#[test]
fn the_services_are_those_of_sprout() {
    assert_eq!(
        Installer::default().services(),
        "project portsprout_air\nname Tailscale\naccess login\n\
         project portsprout_air_wireguard\nname WireGuard\naccess peer\n"
    );
}

#[test]
fn an_image_says_its_options() {
    let mut b = image("portsprout_air");
    b[296..304].copy_from_slice(b"PSPO\x09\0\0\0");
    let end = b.len() - 32;
    let hash = Sha256::digest(&b[..end]);
    b[end..].copy_from_slice(&hash);
    let said = Installer::default().release(&image("bootloader"), &table(), &b);
    assert!(said.ends_with("security 1\noptions 9\n"), "{said}");
}

#[test]
fn files_that_must_not_be_written_are_refused() {
    let mut i = Installer::default();
    let (boot, table) = (image("bootloader"), table());
    let mut damaged = image("portsprout_air");
    damaged[500] ^= 1;
    assert_eq!(i.release(&boot, &table, &damaged), "error damaged\n");
    let mut other = image("portsprout_air");
    other[12] = 9;
    assert_eq!(i.release(&boot, &table, &other), "error other-chip\n");
    assert_eq!(i.release(&boot, &table, b""), "error damaged\n");
    assert_eq!(
        i.release(&boot, &table, &image("blink")),
        "error unknown-program\n"
    );
    assert_eq!(
        i.release(&boot, b"", &image("portsprout_air")),
        "error other-layout\n"
    );
}

#[test]
fn a_blank_board_gets_the_slot_first_and_the_choice_last() {
    let mut i = with_releases();
    let said = i.examine(4 << 20, blank(), vec![false; 64]);
    assert_eq!(said, "blank 1\nprogram nothing\n");
    assert_eq!(i.settings(0), "settings empty\nkeys 0\n");
    let said = i.plan(0, false);
    assert!(
        said.starts_with("steps 5\nslot A\n") && said.ends_with("previous 0\n"),
        "{said}"
    );
    assert!(
        i.step(0)
            .starts_with("area slot\ndo write\noffset 131072\n")
    );
    assert_eq!(i.data(0), image("portsprout_air"));
    assert!(i.step(4).contains("area startup\ndo write\noffset 69632\n"));
    assert_eq!(i.step(5), "error step\n");
    assert!(i.after(0).ends_with("previous 0\nsettings 1\n"));
    assert_eq!(i.after(6), "error plan\n");
}

#[test]
fn an_unfinished_examination_allows_nothing() {
    let mut i = with_releases();
    let mut head = blank();
    head.bytes_mut()[0x8000..0x8c00].copy_from_slice(&table());
    assert_eq!(
        i.examine(4 << 20, head, vec![true; 64]),
        "read 131072 512\n"
    );
    assert_eq!(i.plan(0, false), "error board\n");
    assert_eq!(i.application(0x20000, &[0; 511]), "error application\n");
    let start = &image("portsprout_air")[..512];
    let said = i.application(0x20000, start);
    assert_eq!(
        said,
        "blank 0\nprogram portsprout\nservice Tailscale\nbuild 2c915f7d\nversion 0.2.0\nsecurity 1\n"
    );
    assert!(i.plan(0, false).contains("slot B\n"));
    assert_eq!(
        i.examine(4 << 20, Secret::new(vec![0; 9]), vec![]),
        "error head\n"
    );
    assert_eq!(i.plan(0, false), "error board\n");
}

#[test]
fn a_lower_security_version_is_refused() {
    let mut i = Installer::default();
    for security in [None, Some(1), Some(2), Some(3)] {
        let old = versioned("portsprout_air", "0.1.0", security);
        let said = i.release(&image("bootloader"), &table(), &old);
        assert_eq!(said.contains("security"), security.is_some(), "{said}");
    }
    let mut head = blank();
    head.bytes_mut()[0x8000..0x8c00].copy_from_slice(&table());
    let _ = i.examine(4 << 20, head, vec![true; 64]);
    let start = &versioned("portsprout_air", "0.2.0", Some(2))[..512];
    assert!(i.application(0x20000, start).ends_with("security 2\n"));
    for (release, allowed) in [(0, false), (1, false), (2, true), (3, true)] {
        for erase in [false, true] {
            let refused = i.plan(release, erase) == "error lower-security\n";
            assert_eq!(refused, !allowed, "{release}");
        }
    }
    // The next board has no program.
    let _ = i.examine(4 << 20, blank(), vec![false; 64]);
    assert!(i.plan(0, false).starts_with("steps "));
}

#[test]
fn settings_of_another_service_need_consent() {
    let mut i = with_releases();
    let mut head = blank();
    head.bytes_mut()[0x8000..0x8c00].copy_from_slice(&table());
    // Not a store that can be read
    head.bytes_mut()[0x9000] = 0;
    let _ = i.examine(4 << 20, head, vec![true; 64]);
    let _ = i.application(0x20000, &image("portsprout_air")[..512]);
    assert_eq!(
        i.settings(1),
        "settings unreadable\nkeys 0\nreplaced Tailscale\n"
    );
    assert_eq!(i.plan(1, false), "error other-settings Tailscale\n");
    assert!(i.plan(1, true).starts_with("steps "));
}

#[test]
fn a_stored_network_is_named() {
    let entry = |space: u8, kind: u8, span: u8, key: &str, data: &[u8]| {
        let mut e = [0xff; 32];
        e[..4].copy_from_slice(&[space, kind, span, 0xff]);
        e[8..24].fill(0);
        e[8..8 + key.len()].copy_from_slice(key.as_bytes());
        e[24..24 + data.len()].copy_from_slice(data);
        let crc = crc32(&[&e[..4], &e[8..]]);
        e[4..8].copy_from_slice(&crc.to_le_bytes());
        e
    };
    let mut network = [0xff; 32];
    network[..13].copy_from_slice(b"\x0cExample Home");
    let entries = [
        entry(0, 0x01, 1, "air", &[1]),
        entry(1, 0x42, 2, "wifi", &[13, 0]),
        network,
    ];
    let mut page = vec![0xff; SECTOR as usize];
    page[..4].copy_from_slice(&0xffff_fffeu32.to_le_bytes());
    page[4..9].copy_from_slice(&[0, 0, 0, 0, 0xfe]);
    let crc = crc32(&[&page[4..28]]);
    page[28..32].copy_from_slice(&crc.to_le_bytes());
    page[32] = 0b1110_1010;
    page[64..160].copy_from_slice(&entries.concat());
    let mut head = blank();
    head.bytes_mut()[0x9000..0xa000].copy_from_slice(&page);
    let mut i = with_releases();
    let _ = i.examine(4 << 20, head, vec![true; 64]);
    assert_eq!(
        i.settings(0),
        "settings portsprout\nkeys 0\nnetwork Example Home\n"
    );
    // A tunnel without its key and configuration is not worth keeping.
    assert_eq!(i.settings(1), "settings portsprout\nkeys 0\n");
}

#[test]
fn a_tunnel_is_described_without_its_keys() {
    let mut i = with_releases();
    let said = i.tunnel(file().as_bytes());
    assert_eq!(
        said,
        "address 198.51.100.2\nserver vpn.example.com:51820\nreaches 198.51.100.1, 203.0.113.0/24\n"
    );
    let wrong = i.tunnel(b"[Interface]\nPrivateKey = x\n");
    assert!(
        wrong.starts_with("error Remove PrivateKey.") && wrong.ends_with("line 2\n"),
        "{wrong}"
    );
    // Nothing of the first file is left.
    assert_eq!(
        i.talk(1, b"Example Home", b"not a secret"),
        "error network\n"
    );
}

#[test]
fn a_tunnel_needs_a_preshared_key() {
    let mut i = with_releases();
    let (good, key) = (file(), base64(&[9; 32]));
    for (bad, reason) in [
        (
            good.replace("PresharedKey", "# PresharedKey"),
            "PresharedKey is missing.",
        ),
        (good.replace(&key, ""), "PresharedKey is not"),
        (good.replace(&key, &base64(&[0; 32])), "PresharedKey is not"),
        (good.replace(&key, &key[4..]), "PresharedKey is not"),
        (good.replace(&key, &base64(&[9; 33])), "PresharedKey is not"),
        (
            good.replace(&key, &key.replace('=', "!")),
            "PresharedKey is not",
        ),
    ] {
        let said = i.tunnel(bad.as_bytes());
        assert!(said.starts_with(&format!("error {reason}")), "{said}");
        assert!(!said.contains(&key[4..20]), "{said}");
        let said = i.talk(1, b"Example Home", b"not a secret");
        assert_eq!(said, "error network\n");
    }
}

#[test]
fn a_network_that_no_board_accepts_is_not_sent() {
    let mut i = with_releases();
    for (name, passphrase) in [
        (&b"Example Home"[..], &b"1234567"[..]),
        (b"Example Home", &[b'x'; 64]),
        (&[b'x'; 33], b"not a secret"),
        (b"\xff", b"not a secret"),
        (b"Example\tHome", b"not a secret"),
    ] {
        assert_eq!(i.talk(0, name, passphrase), "error network\n");
    }
    // Without a tunnel the service has nothing to connect to.
    assert_eq!(
        i.talk(1, b"Example Home", b"not a secret"),
        "error network\n"
    );
}

#[test]
fn a_board_with_a_network_forgets_it_and_gets_the_new_one_once() {
    let mut i = with_releases();
    let _ = i.tunnel(file().as_bytes());
    assert_eq!(i.talk(1, b"Example Home", b"not a secret"), "");
    let (said, answer) = i.heard(&status(4));
    assert_eq!((said.as_str(), answer.bytes()), ("", &frame(b"f")[..]));
    i.reopened();
    // Another program gets no secret.
    let (said, answer) = i.heard(&frame(b"Rportsprout-air 1"));
    assert_eq!((said.as_str(), answer.len()), ("stranger Tailscale\n", 0));
    let greeting = frame(b"Rportsprout-air wireguard 1");
    let (said, answer) = i.heard(&greeting);
    assert_eq!(said, "ready\n");
    let sent = answer.bytes();
    assert!(sent.starts_with(&frame(b"n")));
    assert!(sent.windows(32).any(|w| w == [9; 32]));
    assert!(sent.ends_with(&frame(b"s\x0cExample Homenot a secret")));
    let (said, answer) = i.heard(&status(254));
    assert_eq!((said.as_str(), answer.len()), ("waiting\n", 0));
    assert_eq!(i.heard(&greeting).1.len(), 0);
}

#[test]
fn reports_are_lines() {
    let mut i = with_releases();
    assert_eq!(i.talk(0, b"", b""), "");
    let mut online = status(4);
    online[3..7].copy_from_slice(&[100, 64, 0, 15]);
    online[19] = -63i8 as u8;
    let bytes = [
        &b"W (4210) air: Wi-Fi down: reason 15, -60 dBm\r\n"[..],
        &status(2),
        &frame(b"Ahttps://login.example.com/a/1f2e3d4c5b6a"),
        &frame(b"Ajavascript:alert(1)"),
        &frame(b"Ahttps://login.example.com/\nonline 192.0.2.1"),
        &online,
    ];
    let mut said = String::new();
    // However the bytes are cut into pieces
    for piece in bytes.concat().chunks(7) {
        said += &i.heard(piece).0;
    }
    assert_eq!(
        said,
        "wifi-down 15\nconnecting\nlogin https://login.example.com/a/1f2e3d4c5b6a\nonline 100.64.0.15 -63\n"
    );
}
