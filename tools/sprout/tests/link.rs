//! The frames and the conversation with a running program.
#[allow(dead_code)]
#[path = "../../../firmware/air/src/slip.rs"]
mod firmware;

use sprout::link::{Decoder, Link, Network, Provisioning, Report, encode};
use sprout::secret::Secret;

fn chunks(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut d = Decoder::default();
    bytes.iter().filter_map(|&b| d.push(b)).collect()
}

fn network() -> Network {
    Network {
        ssid: "example-wifi".into(),
        passphrase: Secret::new(b"not a secret".to_vec()),
        managers: vec![[100, 64, 0, 15].into(), [100, 64, 0, 16].into()],
        config: None,
    }
}

fn ready(greeting: &str) -> Report {
    Report::Ready {
        greeting: greeting.into(),
    }
}

#[test]
fn the_firmware_reads_what_this_tool_sends_and_the_other_way_round() {
    let body: Vec<u8> = (0..=255).collect();
    let sent = encode(b's', &body);
    let mut d = firmware::Decoder::<300>::new();
    let mut got = Vec::new();
    for &b in sent.bytes() {
        got.extend(d.push(b).map(|f| f.to_vec()));
    }
    let want = [&b"s"[..], &body].concat();
    assert_eq!(got, std::slice::from_ref(&want));

    let mut out = [0; 600];
    let n = firmware::encode(b's', &body, &mut out).unwrap();
    assert_eq!(&out[..n], sent.bytes());
    assert_eq!(chunks(&out[..n]), [want]);
}

/// The decoder agrees with that of the firmware on malformed input as well.
#[test]
fn malformed_frames_are_dropped_as_in_the_firmware() {
    let mut random = 7u32;
    let mut next = || {
        random = random.wrapping_mul(1_103_515_245).wrapping_add(12345);
        random >> 16
    };
    let alphabet = [0xc0, 0xdb, 0xdc, 0xdd, b'S', 1];
    let mut ours = Decoder::default();
    let mut theirs = firmware::Decoder::<8192>::new();
    let mut frames = 0;
    for _ in 0..200_000 {
        let b = alphabet[next() as usize % alphabet.len()];
        let got = ours.push(b);
        assert_eq!(got, theirs.push(b).map(|f| f.to_vec()));
        frames += usize::from(got.is_some());
    }
    assert!(frames > 1000);
}

#[test]
fn endless_text_does_not_fill_the_memory() {
    let mut long = vec![b'x'; 10_000_000];
    long.push(0xc0);
    long.extend(b"R\xc0");
    assert_eq!(chunks(&long), [b"R"]);
}

#[test]
fn reports() {
    let status = |state: u8, signal: i8| {
        let mut b = vec![b'S', state, 192, 0, 2, 17];
        b.resize(18, 0);
        b.push(signal as u8);
        Report::parse(&b)
    };
    let online = |signal| {
        Some(Report::Online {
            address: [192, 0, 2, 17],
            signal,
        })
    };
    assert_eq!(status(4, -63), online(Some(-63)));
    assert_eq!(status(4, 0), online(None));
    for (state, report) in [
        (2, Report::Connecting),
        (3, Report::Connecting),
        (5, Report::Reconnecting),
        (6, Report::Error),
        (7, Report::Refused),
        (8, Report::NeedsLogin),
        (9, Report::NeedsConfiguration),
        (254, Report::Waiting),
        (255, Report::Failed),
    ] {
        assert_eq!(status(state, 0), Some(report));
    }
    assert_eq!(Report::parse(b"S\x04"), None);
    assert_eq!(
        Report::parse(b"Rportsprout-air 1"),
        Some(ready("portsprout-air 1"))
    );
    let key = [&b"K"[..], &[7; 32]].concat();
    assert_eq!(Report::parse(&key), Some(Report::PublicKey([7; 32])));
    assert_eq!(Report::parse(&key[1..]), None);
    let url = "https://login.example.com/a/1";
    assert_eq!(
        Report::parse(format!("A{url}").as_bytes()),
        Some(Report::Login(Link(url.into())))
    );
    // A link reaches a browser and the terminal.
    for bad in [
        "file:///etc/passwd",
        "https://a b",
        "https://a\x1b[2J",
        "-x",
    ] {
        assert_eq!(Report::parse(format!("A{bad}").as_bytes()), None);
    }
}

#[test]
fn the_reason_of_a_failed_connection_is_found_in_the_log() {
    let log = b"\r\nI (1) boot\r\nW (9) air: Wi-Fi down: reason 201, -60 dBm\r\n\
                W (12) air: Wi-Fi down: reason 15, -61 dBm\r\n";
    let stream = [&log[..], b"\xc0Rportsprout-air 1\xc0"].concat();
    let got: Vec<_> = chunks(&stream)
        .iter()
        .filter_map(|c| Report::parse(c))
        .collect();
    assert_eq!(got, [Report::WifiDown(15), ready("portsprout-air 1")]);
    assert_eq!(Report::parse(b"Something else"), None);
}

#[test]
fn a_new_board_gets_managers_and_network() {
    let mut p = Provisioning::new("portsprout-air 1", Some(network()));
    let frames = p.answer(&ready("portsprout-air 1"));
    let sent: Vec<_> = frames.iter().flat_map(|f| chunks(f.bytes())).collect();
    assert_eq!(
        sent,
        [
            &[b'n', 100, 64, 0, 15, 100, 64, 0, 16][..],
            b"s\x0cexample-wifinot a secret"
        ]
    );
    // It repeats its greeting if it missed the answer.
    assert_eq!(p.answer(&ready("portsprout-air 1")).len(), 2);
    assert!(p.answer(&Report::Waiting).is_empty());
    assert!(p.answer(&ready("portsprout-air 1")).is_empty());
}

const WIREGUARD: &str = "portsprout-air wireguard 1";

#[test]
fn a_wireguard_board_gets_its_configuration_before_the_network() {
    // The longest frames that a file and a network can cause, all escaped
    let mut long = network();
    long.ssid = "\u{fb}".repeat(16);
    long.passphrase = Secret::new(vec![0xc0; 63]);
    long.config = Some(Secret::new(vec![0xdb; 367]));
    long.managers = vec![[0xc0; 4].into(); 4];
    let mut p = Provisioning::new(WIREGUARD, Some(long));
    let frames = p.answer(&ready(WIREGUARD));
    // The decoder and the receive buffer of a board without credentials
    let mut d = firmware::Decoder::<1504>::new();
    let bytes: Vec<u8> = frames.iter().flat_map(|f| f.bytes().to_vec()).collect();
    assert!(bytes.len() < 4096);
    let mut got = Vec::new();
    for b in bytes {
        got.extend(d.push(b).map(|f| (f[0], f.len())));
    }
    assert_eq!(got, [(b'n', 17), (b'c', 368), (b's', 1 + 1 + 32 + 63)]);
}

#[test]
fn reports_from_before_the_restart_are_outdated() {
    let mut p = Provisioning::new(WIREGUARD, Some(network()));
    let key = Report::PublicKey([1; 32]);
    assert!(p.is_outdated(&Report::Connecting) && p.is_outdated(&key));
    assert_eq!(p.answer(&key).len(), 0);
    assert_eq!(p.answer(&Report::Connecting).len(), 1);
    assert!(p.is_outdated(&key));
    assert!(!p.is_outdated(&ready(WIREGUARD)));
    p.answer(&ready(WIREGUARD));
    assert!(!p.is_outdated(&Report::Waiting));
    p.answer(&Report::Waiting);
    assert!(!p.is_outdated(&key));
    // A board that keeps its settings
    let p = Provisioning::new(WIREGUARD, None);
    assert!(!p.is_outdated(&key));
}

#[test]
fn a_board_with_a_network_forgets_it_first() {
    let mut p = Provisioning::new("portsprout-air 1", Some(network()));
    let forget = p.answer(&Report::Connecting);
    assert_eq!(forget[0].bytes(), b"\xc0f\xc0");
    assert!(p.answer(&Report::Waiting).is_empty());
    assert_eq!(p.answer(&ready("portsprout-air 1")).len(), 2);
}

#[test]
fn credentials_go_only_to_the_program_that_was_written() {
    let mut p = Provisioning::new("portsprout-air 1", Some(network()));
    assert!(p.answer(&ready("portsprout-air 2")).is_empty());
    let mut p = Provisioning::new("portsprout-air 1", None);
    assert!(p.answer(&ready("portsprout-air 1")).is_empty());
    assert!(p.answer(&Report::Connecting).is_empty());
}

#[test]
fn debug_output_holds_no_secret() {
    let mut network = network();
    network.config = Some(Secret::new(b"not a secret".to_vec()));
    let p = Provisioning::new("portsprout-air 1", Some(network));
    let link = Report::Login(Link("https://login.example.com/a/1".into()));
    let text = format!("{p:?} {link:?} {:?}", encode(b's', b"not a secret"));
    assert!(!text.contains("not a") && !text.contains("https"), "{text}");
    assert!(!text.contains("110, 111, 116"), "{text}");
}
