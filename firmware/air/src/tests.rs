use super::{Request, parse_wifi, priority_peer, slip};

fn decode<const N: usize>(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut d = slip::Decoder::<N>::new();
    bytes
        .iter()
        .filter_map(|&b| d.push(b).map(|f| f.to_vec()))
        .collect()
}

#[test]
fn frames_round_trip_with_every_byte_value() {
    let body: Vec<u8> = (0..=255).collect();
    let mut out = [0; 600];
    let n = slip::encode(b'p', &body, &mut out).unwrap();
    let mut want = vec![b'p'];
    want.extend(&body);
    assert_eq!(decode::<300>(&out[..n]), [want]);
}

#[test]
fn text_between_frames_is_a_separate_frame() {
    let mut out = [0; 16];
    let n = slip::encode(b'S', b"x", &mut out).unwrap();
    let mut stream = b"log\n".to_vec();
    stream.extend(&out[..n]);
    stream.extend(b"more\n");
    stream.extend(&out[..n]);
    assert_eq!(
        decode::<16>(&stream),
        [&b"log\n"[..], b"Sx", b"more\n", b"Sx"]
    );
}

#[test]
fn bad_frames_are_dropped_and_the_next_one_survives() {
    let good = [slip::END, b'S', 1, slip::END];
    for bad in [
        &[b'p', 1, 2, 3, 4, 5, 6, 7, 8][..], // longer than the buffer
        &[b'p', 0xdb, 0x01],                 // unknown escape
        &[b'p', 0xdb],                       // unfinished escape
    ] {
        let stream = [bad, &good].concat();
        assert_eq!(decode::<8>(&stream), [[b'S', 1]]);
    }
}

#[test]
fn encode_reports_a_full_buffer() {
    let mut out = [0; 5];
    assert_eq!(slip::encode(b'p', &[1, 2], &mut out), Some(5));
    assert_eq!(slip::encode(b'p', &[1, slip::END], &mut out), None);
}

#[test]
fn wifi_credentials_are_bounded() {
    assert_eq!(
        parse_wifi(b"\x03abcpassword"),
        Some((&b"abc"[..], &b"password"[..]))
    );
    assert_eq!(parse_wifi(b""), None);
    assert_eq!(parse_wifi(b"\x00password"), None);
    assert_eq!(parse_wifi(b"\x09abc"), None);
    assert_eq!(parse_wifi(b"\x03abcshort"), None);
    let mut long = vec![33];
    long.extend([b'a'; 33 + 8]);
    assert_eq!(parse_wifi(&long), None);
    let mut long = vec![1, b'a'];
    long.extend([b'p'; 64]);
    assert_eq!(parse_wifi(&long), None);
}

#[test]
fn requests_are_checked() {
    assert_eq!(Request::parse(b"S\0\0\x01\0"), Some(Request::Source(256)));
    assert_eq!(Request::parse(b"D\0\0\0\0"), Some(Request::Sink(0)));
    assert_eq!(Request::parse(b"D\x04\0\0\x01"), None);
    assert_eq!(Request::parse(b"I\0\0\0\0"), Some(Request::Info));
    assert_eq!(
        Request::parse(b"U\0\x10\0\0"),
        Some(Request::Update(1 << 20))
    );
    assert_eq!(Request::parse(b"X\0\0\0\0"), None);
}

#[test]
fn priority_peer_is_optional() {
    assert_eq!(priority_peer(&[]), 0);
    assert_eq!(priority_peer(&[100, 64, 0, 1]), 0x6440_0001);
    assert_eq!(priority_peer(&[100, 64, 0]), 0);
}
