use super::serve::{Client, serve};
use super::{Request, parse_wifi, priority_peer, slip, usb_buffers};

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
fn a_frame_after_a_wiped_one_survives_in_parts() {
    let mut d = slip::Decoder::<8>::new();
    for b in *b"\xc0c12" {
        assert_eq!(d.push(b), None);
    }
    assert_eq!(d.push(slip::END), Some(&mut b"c12".to_owned()[..]));
    d.wipe();
    for b in *b"\xc0s34" {
        assert_eq!(d.push(b), None);
    }
    assert_eq!(d.push(slip::END), Some(&mut b"s34".to_owned()[..]));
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
fn usb_buffers_hold_the_largest_frame() {
    // Every byte escaped, two delimiters and the kind
    let frame = |body: u32| 2 * body + 3;
    let (rx, tx) = usb_buffers(true);
    assert!(rx > frame(1 + 32 + 63) && tx > frame(256)); // credentials, login link
    let (rx, tx) = usb_buffers(false);
    assert!(rx > frame(1500) && tx > frame(1500));
}

#[test]
fn requests_are_checked() {
    assert_eq!(Request::parse(b"S\0\0\x01\0"), Some(Request::Source(256)));
    assert_eq!(Request::parse(b"D\0\0\0\0"), Some(Request::Sink(0)));
    assert_eq!(Request::parse(b"D\x04\0\0\x01"), None);
    assert_eq!(Request::parse(b"I\0\0\0\0"), Some(Request::Info));
    assert_eq!(Request::parse(b"M\0\0\0\0"), Some(Request::Memory));
    assert_eq!(Request::parse(b"N\0\0\0\0"), Some(Request::Name));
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

/// A scripted client. `input` holds what it sends before it disconnects.
#[derive(Default)]
struct Script {
    input: std::collections::VecDeque<u8>,
    reserved: bool,
    slot: usize,
    write_fails: bool,
    bad_image: bool,
    output: Vec<u8>,
    image: Vec<u8>,
    log: Vec<&'static str>,
}

impl Client for Script {
    fn recv(&mut self, buf: &mut [u8]) -> isize {
        // Small and uneven pieces, as from a network
        let n = buf.len().min(self.input.len()).min(7);
        for b in &mut buf[..n] {
            *b = self.input.pop_front().unwrap();
        }
        n as isize
    }
    fn send(&mut self, buf: &[u8]) -> isize {
        self.output.extend(buf);
        buf.len() as isize
    }
    fn reserved(&self) -> bool {
        self.reserved
    }
    fn info(&self) -> [u8; 26] {
        [7; 26]
    }
    fn memory(&self, out: &mut [u8]) -> usize {
        out[..3].fill(9);
        3
    }
    fn name(&self) -> [u8; 32] {
        [8; 32]
    }
    fn confirm(&mut self) {
        self.log.push("confirm");
    }
    fn ota_begin(&mut self, size: u32) -> bool {
        self.log.push("begin");
        size > 0 && size as usize <= self.slot
    }
    fn ota_write(&mut self, data: &[u8]) -> bool {
        self.image.extend(data);
        !self.write_fails
    }
    fn ota_finish(&mut self, complete: bool) -> bool {
        self.log.push(if complete { "verify" } else { "discard" });
        complete && !self.bad_image
    }
    fn restart(&mut self) {
        self.log.push("restart");
    }
}

fn run(mut client: Script, input: &[u8]) -> Script {
    client.input.extend(input);
    client.slot = 100;
    serve(&mut client, &mut [0; 16]);
    client
}
fn reserved() -> Script {
    Script {
        reserved: true,
        ..Default::default()
    }
}
fn upload(size: u32, sent: usize) -> Vec<u8> {
    let mut out = vec![b'U'];
    out.extend(size.to_be_bytes());
    out.extend((0..sent).map(|i| i as u8));
    out
}

#[test]
fn everyone_can_ask_for_the_name() {
    let c = run(Script::default(), b"N\0\0\0\0");
    assert_eq!(c.output, [8; 32]);
    assert!(c.log.is_empty());
}

#[test]
fn only_the_reserved_peer_can_update() {
    let c = run(Script::default(), &upload(40, 40));
    assert_eq!(c.output, [0]);
    assert!(c.log.is_empty() && c.image.is_empty());
    assert_eq!(c.input.len(), 40, "the image is not even read");

    let c = run(reserved(), &upload(40, 40));
    assert_eq!(c.output, [1]);
    assert_eq!(c.log, ["begin", "verify", "restart"]);
    assert_eq!(c.image, upload(40, 40)[5..]);
}

#[test]
fn a_failed_update_is_discarded_without_a_restart() {
    let c = run(reserved(), &upload(40, 39)); // interrupted
    assert_eq!((c.output, c.log), (vec![0], vec!["begin", "discard"]));
    let c = run(reserved(), &upload(40, 0));
    assert_eq!((c.output, c.log), (vec![0], vec!["begin", "discard"]));

    let failing = Script {
        write_fails: true,
        ..reserved()
    };
    let c = run(failing, &upload(40, 40));
    assert_eq!((c.output, c.log), (vec![0], vec!["begin", "discard"]));
    assert_eq!(c.image.len(), 7, "nothing is written after an error");

    let bad = Script {
        bad_image: true,
        ..reserved()
    };
    let c = run(bad, &upload(40, 40));
    assert_eq!((c.output, c.log), (vec![0], vec!["begin", "verify"]));

    for size in [0, 101] {
        let c = run(reserved(), &upload(size, 40));
        assert_eq!((c.output, c.log), (vec![0], vec!["begin"]));
        assert!(c.image.is_empty());
    }
    // More than any slot: not a request
    let c = run(reserved(), &upload(u32::MAX, 40));
    assert!(c.output.is_empty() && c.log.is_empty());
}

#[test]
fn bytes_after_an_image_are_not_written_or_executed() {
    let mut input = upload(40, 40);
    input.extend(upload(8, 8));
    let c = run(reserved(), &input);
    assert_eq!(c.image.len(), 40);
    assert_eq!(c.log, ["begin", "verify", "restart"]);
}

#[test]
fn only_the_reserved_peer_confirms_a_new_application() {
    let c = run(Script::default(), b"I\0\0\0\0");
    assert_eq!(c.output, [7; 26]);
    assert!(c.log.is_empty());
    let c = run(reserved(), b"I\0\0\0\0");
    assert_eq!(c.output, [7; 26]);
    assert_eq!(c.log, ["confirm"]);
    // Other requests do not
    let c = run(reserved(), b"S\0\0\0\x02D\0\0\0\x02xx");
    assert_eq!(c.output, [0x5a, 0x5a, 0, 0, 0, 2]);
    assert!(c.log.is_empty());
}

#[test]
fn only_the_reserved_peer_reads_the_memory_report() {
    assert!(run(Script::default(), b"M\0\0\0\0").output.is_empty());
    assert_eq!(run(reserved(), b"M\0\0\0\0").output, [9; 3]);
}

#[test]
fn unknown_and_unfinished_requests_end_the_connection() {
    for input in [
        &b"X\0\0\0\0I\0\0\0\0"[..],
        b"I\0\0\0",
        b"",
        b"D\0\0\0\x09abc",
    ] {
        let c = run(reserved(), input);
        assert!(c.output.is_empty() && c.log.is_empty());
    }
}
