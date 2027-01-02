use super::change::{self, Name, Store};
use super::managers::{self, Managers};
use super::networks::{self, Networks};
use super::route::{self, Rule};
use super::serve::{Client, serve};
use super::usb::{self, Stage};
use super::{Request, kind, parse_wifi, slip, usb_buffers};
use core::ffi::CStr;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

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
    assert!(rx > frame(route::MAX_LEN as u32) && tx > frame(route::MAX_ANSWER as u32));
    let (rx, tx) = usb_buffers(false);
    assert!(rx > frame(1500) && tx > frame(1500));
}

#[test]
fn a_closed_board_accepts_only_the_reset_and_only_with_the_button() {
    for kind in 0..=u8::MAX {
        for button in [false, true] {
            let accepts = |stage| usb::accepts(kind, stage, || button);
            let reset = kind == kind::FORGET && button;
            assert_eq!(accepts(Stage::Closed), reset);
            assert_eq!(accepts(Stage::Setup), reset || kind == kind::PACKET_IN);
            let setup = ![kind::FORGET, kind::ROUTE].contains(&kind);
            assert_eq!(accepts(Stage::Empty), reset || setup);
        }
    }
}

#[test]
fn a_closed_board_shows_only_its_state() {
    let mut expected = [0; 18];
    expected[0] = 4;
    assert_eq!(usb::state_only(&[4; 18]), expected);
}

#[test]
fn requests_are_checked() {
    assert_eq!(Request::parse(b"S\0\0\x01\0"), Some(Request::Source(256)));
    assert_eq!(Request::parse(b"D\0\0\0\0"), Some(Request::Sink(0)));
    assert_eq!(Request::parse(b"D\x04\0\0\x01"), None);
    assert_eq!(Request::parse(b"I\0\0\0\0"), Some(Request::Info));
    assert_eq!(Request::parse(b"M\0\0\0\0"), Some(Request::Memory));
    assert_eq!(Request::parse(b"N\0\0\0\0"), Some(Request::Name));
    assert_eq!(Request::parse(b"V\0\0\0\0"), Some(Request::Version));
    assert_eq!(
        Request::parse(b"U\0\x10\0\0"),
        Some(Request::Update(1 << 20))
    );
    assert_eq!(Request::parse(b"C\0\0\x01\0"), Some(Request::Change(256)));
    assert_eq!(Request::parse(b"W\0\0\0\x20"), Some(Request::Network(32)));
    assert_eq!(Request::parse(b"R\0\0\0\x04"), Some(Request::Route(4)));
    assert_eq!(Request::parse(b"X\0\0\0\0"), None);
}

/// A scripted client. `input` holds what it sends before it disconnects.
#[derive(Default)]
struct Script {
    input: std::collections::VecDeque<u8>,
    address: u32,
    managers: Managers,
    slot: usize,
    write_fails: bool,
    bad_image: bool,
    /// It is gone when the answer is sent.
    gone: bool,
    output: Vec<u8>,
    image: Vec<u8>,
    settings: Vec<u8>,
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
        if self.gone { -1 } else { buf.len() as isize }
    }
    fn address(&self) -> u32 {
        self.address
    }
    fn managers(&self) -> Managers {
        self.managers
    }
    fn set_managers(&mut self, list: &Managers) -> bool {
        self.log.push("managers");
        self.managers = *list;
        true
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
    fn version(&self) -> [u8; 41] {
        [5; 41]
    }
    fn confirm(&mut self) {
        self.log.push("confirm");
    }
    fn change(&mut self, settings: &[u8]) -> Option<[u8; 32]> {
        self.log.push("change");
        self.settings = settings.to_vec();
        (settings[0] != b'!').then_some([6; 32])
    }
    fn network(&mut self, credentials: &[u8]) -> bool {
        self.log.push("network");
        self.settings = credentials.to_vec();
        true
    }
    fn route(&mut self, request: &[u8], out: &mut [u8]) -> usize {
        self.log.push("route");
        self.settings = request.to_vec();
        // The third byte is the result. 1: the board restarts
        out[..3].fill(if request == b"new!" { 1 } else { 4 });
        3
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
        address: 2,
        managers: [1, 2, 0, 0],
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
fn everyone_can_ask_for_the_name_and_the_version() {
    let c = run(Script::default(), b"N\0\0\0\0V\0\0\0\0");
    assert_eq!(c.output, [&[8; 32][..], &[5; 41]].concat());
    assert!(c.log.is_empty());
}

#[test]
fn only_managers_can_update() {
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
fn only_managers_confirm_a_new_application() {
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
fn only_managers_read_the_memory_report() {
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

#[test]
fn only_managers_send_settings() {
    let request = |body: &[u8]| {
        let mut out = vec![b'C'];
        out.extend((body.len() as u32).to_be_bytes());
        out.extend(body);
        out
    };
    let c = run(Script::default(), &request(b"settings"));
    assert!(c.output.is_empty() && c.log.is_empty());
    assert_eq!(c.input.len(), 8, "the settings are not even read");

    // The connection stays open for the image.
    let c = run(reserved(), &[request(b"settings"), upload(40, 40)].concat());
    assert_eq!(c.output, [&[1][..], &[6; 32], &[1]].concat());
    assert_eq!(c.log, ["change", "begin", "verify", "restart"]);
    assert_eq!(c.settings, b"settings");

    let c = run(reserved(), &request(b"!"));
    assert_eq!(c.output, [0; 33]);
    // Unfinished, and more than the buffer holds
    let c = run(reserved(), &request(b"settings")[..9]);
    assert_eq!((c.output, c.log.len()), (vec![0; 33], 0));
    let c = run(reserved(), &request(&[b'a'; 17]));
    assert!(c.output.is_empty() && c.log.is_empty());
}

#[test]
fn the_service_can_hold_the_largest_settings() {
    const { assert!(change::MAX_LEN >= 36 + change::MAX_AUTH_KEY) };
    const { assert!(change::MAX_LEN <= 1400) }; // BUF in device.rs
}

/// Flash storage. `power` is the number of writes until it is lost.
#[derive(Clone, Default)]
struct Memory {
    values: BTreeMap<(String, String), Vec<u8>>,
    peer: u32,
    power: usize,
    unreadable: bool,
}

impl Memory {
    fn on(&mut self) -> bool {
        let on = self.power > 0;
        self.power = self.power.saturating_sub(1);
        on
    }
    fn has(&self, area: &str) -> bool {
        self.values.keys().any(|k| k.0 == area)
    }
    fn value(&self, area: &str, name: &str) -> &[u8] {
        &self.values[&(area.to_string(), name.to_string())]
    }
    fn contents(&self) -> (&BTreeMap<(String, String), Vec<u8>>, u32) {
        (&self.values, self.peer)
    }
    fn powered(mut self) -> Self {
        self.power = usize::MAX;
        self
    }
}

fn text(s: &CStr) -> String {
    s.to_str().unwrap().into()
}

impl Store for Memory {
    fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize> {
        if self.unreadable {
            return None;
        }
        let Some(v) = self.values.get(&(text(area), text(name))) else {
            return Some(0);
        };
        buf.get_mut(..v.len())?.copy_from_slice(v);
        Some(v.len())
    }
    fn put(&mut self, area: &CStr, name: &CStr, value: &[u8]) -> bool {
        // Limits of ESP-IDF
        assert!(area.count_bytes() <= 15 && name.count_bytes() <= 15);
        self.on() && {
            self.values.insert((text(area), text(name)), value.into());
            true
        }
    }
    fn erase(&mut self, area: &CStr) -> bool {
        self.on() && {
            self.values.retain(|k, _| k.0 != text(area));
            true
        }
    }
    fn reserve(&mut self, peer: u32) -> bool {
        self.on() && {
            self.peer = peer;
            true
        }
    }
    fn random(&mut self, out: &mut [u8]) {
        out.iter_mut().zip(1..).for_each(|(b, i)| *b = i);
    }
}

fn name(text: &str) -> Name {
    let mut out = [0; 32];
    out[..text.len()].copy_from_slice(text.as_bytes());
    out
}
const TAILSCALE: &str = "portsprout_air";
const WIREGUARD: &str = "portsprout_air_wireguard";
const TAILNET_PEER: [u8; 4] = [100, 64, 0, 9];
const TUNNEL_PEER: [u8; 4] = [198, 51, 100, 1];
const AUTH_KEY: &[u8] = b"tskey-auth-example-0123456789";

fn tunnel() -> Vec<u8> {
    let mut b = vec![1, 198, 51, 100, 2];
    b.extend([7; 32]);
    b.extend([9; 32]);
    b.extend([0, 25, 0xca, 0x6c, 1, 198, 51, 100, 1, 32]);
    b.extend(b"vpn.example.com");
    b
}
fn settings(image: &str, peer: [u8; 4], body: &[u8]) -> Vec<u8> {
    [&name(image)[..], &peer, body].concat()
}

/// A board that runs this image, with values of its service and of others.
fn running(image: &str) -> Memory {
    let areas: &[&str] = match image {
        TAILSCALE => &["microlink", "ml_peers"],
        _ => &["wg"],
    };
    let mut m = Memory {
        peer: 1,
        ..Default::default()
    };
    for area in areas.iter().chain(&["phy"]) {
        let key = (area.to_string(), "identity".into());
        m.values.insert(key, b"current".into());
    }
    m.powered()
}
/// Every pair of services, with valid settings for the second one.
fn changes() -> [(&'static str, &'static str, Vec<u8>, u32); 2] {
    [
        (
            TAILSCALE,
            WIREGUARD,
            settings(WIREGUARD, TUNNEL_PEER, &tunnel()),
            u32::from_be_bytes(TUNNEL_PEER),
        ),
        (
            WIREGUARD,
            TAILSCALE,
            settings(TAILSCALE, TAILNET_PEER, AUTH_KEY),
            u32::from_be_bytes(TAILNET_PEER),
        ),
    ]
}

#[test]
fn a_change_keeps_the_previous_settings_until_it_is_confirmed() {
    for (from, to, body, peer) in changes() {
        let before = running(from);
        let mut m = before.clone();
        let (next, public) = change::prepare(&name(from), &body, &mut m).unwrap();
        assert_eq!(next, name(to));
        assert!(
            before
                .values
                .iter()
                .all(|(k, v)| m.values.get(k) == Some(v))
        );
        assert_eq!(m.peer, 1, "the current peer stays responsible");
        assert_eq!(change::reserved(&name(from), &m), None);
        assert_eq!(change::reserved(&name(to), &m), Some(peer));
        if to == WIREGUARD {
            let key: [u8; 32] = m.value("wg", "key").try_into().unwrap();
            assert_eq!(public, wg_node::public_key(&key));
            assert_eq!(m.value("wg", "config"), tunnel());
            assert_eq!(m.value("wg", "limit"), [0; 8]);
        } else {
            assert_eq!(public, [0; 32]);
            assert_eq!(m.value("tailscale", "auth"), AUTH_KEY);
        }

        // The next image creates its identity, and is then confirmed.
        let mut done = m.clone();
        let identity = if to == WIREGUARD { "wg" } else { "microlink" };
        let key = (identity.to_string(), "new".to_string());
        done.values.insert(key, b"new".into());
        assert!(change::settle(&name(to), &mut done));
        assert_eq!(done.peer, peer);
        assert_eq!(done.value(identity, "new"), b"new");
        assert!(done.has("phy") && !done.has("change") && !done.has("tailscale"));
        let old = if from == WIREGUARD { "wg" } else { "microlink" };
        assert!(!done.has(old) && !(from == TAILSCALE && done.has("ml_peers")));

        // The previous image returns.
        assert!(change::settle(&name(from), &mut m));
        assert_eq!(m.values, before.values);
        assert_eq!(m.peer, 1);
    }
}

#[test]
fn a_loss_of_power_at_any_write_leaves_one_working_service() {
    for (from, to, body, peer) in changes() {
        let before = running(from);
        let mut whole = 0;
        for power in 0.. {
            let mut m = before.clone();
            m.power = power;
            let ok = change::prepare(&name(from), &body, &mut m).is_some();
            let mut m = m.powered();
            assert!(change::settle(&name(from), &mut m));
            assert_eq!(m.contents(), before.contents(), "{from}, {power} writes");
            if ok {
                whole = power;
                break;
            }
        }
        assert!(whole >= 3);

        let mut ready = before.clone();
        change::prepare(&name(from), &body, &mut ready).unwrap();
        let mut done = ready.clone();
        assert!(change::settle(&name(to), &mut done));
        for power in 0.. {
            let mut m = ready.clone();
            m.power = power;
            let ok = change::settle(&name(to), &mut m);
            // The image is confirmed. It has its peer after each start.
            assert!(change::reserved(&name(to), &m).unwrap_or(m.peer) == peer);
            let mut m = m.powered();
            assert!(change::settle(&name(to), &mut m));
            assert_eq!(m.contents(), done.contents(), "{to}, {power} writes");
            if ok {
                break;
            }
        }
    }
}

#[test]
fn a_failed_preparation_leaves_nothing_behind() {
    // One write fails and the following ones do not
    struct Faulty(Memory, usize);
    impl Faulty {
        fn works(&mut self) -> bool {
            self.1 = self.1.wrapping_sub(1);
            self.1 != 0
        }
    }
    impl Store for Faulty {
        fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize> {
            self.0.get(area, name, buf)
        }
        fn put(&mut self, area: &CStr, name: &CStr, value: &[u8]) -> bool {
            self.works() && self.0.put(area, name, value)
        }
        fn erase(&mut self, area: &CStr) -> bool {
            self.works() && self.0.erase(area)
        }
        fn reserve(&mut self, peer: u32) -> bool {
            self.works() && self.0.reserve(peer)
        }
        fn random(&mut self, out: &mut [u8]) {
            self.0.random(out)
        }
    }
    for (from, _, body, _) in changes() {
        let before = running(from);
        for write in 1.. {
            let mut store = Faulty(before.clone(), write);
            if change::prepare(&name(from), &body, &mut store).is_some() {
                break;
            }
            assert_eq!(store.0.values, before.values, "write {write}");
        }
    }
}

#[test]
fn settings_of_an_earlier_attempt_are_replaced() {
    for (from, _, body, _) in changes() {
        let mut m = running(from);
        change::prepare(&name(from), &body, &mut m).unwrap();
        let once = m.values.clone();
        m.values
            .insert(("wg".into(), "other".into()), b"current".into());
        if from == TAILSCALE {
            change::prepare(&name(from), &body, &mut m).unwrap();
            assert_eq!(m.values, once);
        }
    }
}

#[test]
fn invalid_settings_change_nothing() {
    let wireguard = |peer, body: &[u8]| settings(WIREGUARD, peer, body);
    let tailscale = |body: &[u8]| settings(TAILSCALE, TAILNET_PEER, body);
    let mut without_key = tunnel();
    without_key[37..69].fill(0);
    let mut hidden = settings(WIREGUARD, TUNNEL_PEER, &tunnel());
    hidden[31] = b'x';
    let cases = [
        (TAILSCALE, vec![]),
        (TAILSCALE, name(WIREGUARD).to_vec()),
        (TAILSCALE, wireguard(TUNNEL_PEER, b"")),
        (TAILSCALE, wireguard(TUNNEL_PEER, &without_key)),
        // Nobody could confirm: no peer, one outside the tunnel, the board
        (TAILSCALE, wireguard([0; 4], &tunnel())),
        (TAILSCALE, wireguard([203, 0, 113, 1], &tunnel())),
        (TAILSCALE, wireguard([198, 51, 100, 2], &tunnel())),
        (TAILSCALE, tailscale(AUTH_KEY)), // the same service
        (TAILSCALE, settings("other", TUNNEL_PEER, &tunnel())),
        (TAILSCALE, settings("", TUNNEL_PEER, &tunnel())),
        (TAILSCALE, hidden),
        (
            TAILSCALE,
            settings("portsprout_air_wireguard_qemu", TUNNEL_PEER, &tunnel()),
        ),
        (WIREGUARD, tailscale(b"")),
        (WIREGUARD, tailscale(b"tskey auth")),
        (WIREGUARD, tailscale(b"tskey\0")),
        (WIREGUARD, tailscale(&[b'a'; change::MAX_AUTH_KEY + 1])),
        (WIREGUARD, settings(TAILSCALE, TUNNEL_PEER, AUTH_KEY)),
        (WIREGUARD, settings(TAILSCALE, [0; 4], AUTH_KEY)),
    ];
    for (own, body) in cases {
        let before = running(own);
        let mut m = before.clone();
        assert_eq!(change::prepare(&name(own), &body, &mut m), None);
        assert_eq!(m.contents(), before.contents());
    }
    // Two images for the emulator
    let body = settings("portsprout_air_wireguard_qemu", TUNNEL_PEER, &tunnel());
    let mut m = running(TAILSCALE);
    assert!(change::prepare(&name("portsprout_air_qemu"), &body, &mut m).is_some());
    // Each profile stays with itself.
    let hardened = settings("portsprout_air_wireguard_hard", TUNNEL_PEER, &tunnel());
    for (own, body, possible) in [
        ("portsprout_air_hard", &hardened, true),
        ("portsprout_air_hard", &body, false),
        ("portsprout_air_qemu", &hardened, false),
        (TAILSCALE, &hardened, false),
    ] {
        let mut m = running(TAILSCALE);
        let name = change::prepare(&name(own), body, &mut m);
        assert_eq!(name.is_some(), possible, "{own}");
    }
}

#[test]
fn a_start_without_a_change_touches_nothing() {
    for own in [TAILSCALE, WIREGUARD] {
        // With settings of another service, for example after an installation over USB
        let mut m = running(TAILSCALE);
        m.values.extend(running(WIREGUARD).values);
        let before = m.clone();
        assert!(change::settle(&name(own), &mut m));
        assert_eq!(m.contents(), before.contents());
        m.unreadable = true;
        assert!(change::settle(&name(own), &mut m));
        assert_eq!(m.values, before.values);
    }
}

#[test]
fn only_managers_add_a_network() {
    let request = b"W\0\0\0\x0c\x03abcpassword";
    let c = run(Script::default(), request);
    assert!(c.output.is_empty() && c.log.is_empty());
    let c = run(reserved(), request);
    assert_eq!((c.output, c.log), (vec![1], vec!["network"]));
    assert_eq!(c.settings, b"\x03abcpassword");
    // Unfinished, and longer than any network
    let c = run(reserved(), &request[..9]);
    assert_eq!((c.output, c.log.len()), (vec![0], 0));
    let c = run(reserved(), b"W\0\0\0\x61");
    assert!(c.output.is_empty() && c.log.is_empty());
}

fn network(ssid: &str, pass: &str) -> Vec<u8> {
    [&[ssid.len() as u8], ssid.as_bytes(), pass.as_bytes()].concat()
}

#[test]
fn the_networks_take_turns() {
    let mut n = Networks::new();
    assert!(n.current().is_none());
    assert!(!n.add(b""));
    assert!(n.add(&network("home", "password1")));
    let ssid = |n: &Networks| String::from_utf8(n.current().unwrap().0.into()).unwrap();
    // One network is tried for ever.
    for _ in 0..600 {
        assert!(!n.failed(false));
        assert_eq!(ssid(&n), "home");
    }
    assert!(n.add(&network("cabin", "password2")));
    assert!(n.add(&network("phone", "password3")));
    let mut seen = Vec::new();
    for _ in 0..8 {
        seen.push(ssid(&n));
        n.failed(false);
    }
    let twice = ["home", "home", "cabin", "cabin", "phone", "phone"];
    assert_eq!(seen, [&twice[..], &twice[..2]].concat());

    // A network that worked gets two more attempts after a loss.
    assert_eq!(ssid(&n), "cabin");
    n.failed(false);
    assert!(!n.failed(true) && !n.failed(false));
    assert_eq!(ssid(&n), "cabin");
    assert!(n.failed(false));
    assert_eq!(ssid(&n), "phone");
    assert_eq!(n.current().unwrap().1, b"password3");
}

#[test]
fn networks_are_stored_beside_the_first_one() {
    let mut m = Memory::default().powered();
    let long = network(&"s".repeat(32), &"p".repeat(63));
    assert_eq!(long.len(), networks::MAX_LEN);
    for (i, n) in [
        network("home", "password1"),
        network("cabin", "password2"),
        long,
    ]
    .iter()
    .enumerate()
    {
        assert!(networks::store(n, &mut m));
        assert_eq!(m.values.len(), i + 1);
    }
    assert_eq!(m.value("air", "wifi"), network("home", "password1"));
    assert_eq!(m.value("air", "wifi1"), network("cabin", "password2"));

    // A new passphrase replaces the entry.
    assert!(networks::store(&network("cabin", "password4"), &mut m));
    assert!(networks::store(&network("home", "password5"), &mut m));
    assert_eq!(m.values.len(), 3);
    assert_eq!(m.value("air", "wifi1"), network("cabin", "password4"));
    assert_eq!(m.value("air", "wifi"), network("home", "password5"));

    assert!(networks::store(&network("phone", "password3"), &mut m));
    let full = m.clone();
    assert!(!networks::store(&network("fifth", "password6"), &mut m));
    assert!(!networks::store(b"\x05short", &mut m));
    assert_eq!(m.contents(), full.contents());

    let mut n = Networks::new();
    assert!(n.add(m.value("air", "wifi")));
    n.add_stored(&m);
    assert!(!n.add(&network("fifth", "password6")), "all four are there");
}

#[test]
fn managers_are_parsed() {
    assert_eq!(managers::parse(b""), Some([0; 4]));
    assert_eq!(
        managers::parse(&[100, 64, 0, 1]),
        Some([0x64400001, 0, 0, 0])
    );
    let four: Vec<u8> = (1..=16).collect();
    let list = managers::parse(&four).unwrap();
    assert_eq!(managers::to_bytes(&list)[..], four);
    for bad in [&[1, 2, 3][..], &[1; 20], &[0; 4], &[1, 2, 3, 4, 0, 0, 0, 0]] {
        assert_eq!(managers::parse(bad), None);
    }
}

#[test]
fn managers_are_stored() {
    let mut m = Memory::default().powered();
    assert_eq!(managers::stored(5, &m), [5, 0, 0, 0]);
    for list in [[5, 6, 7, 8], [9, 5, 0, 0], [6, 0, 0, 0], [0; 4]] {
        assert!(managers::store(&list, &mut m));
        assert_eq!(m.peer, list[0]);
        assert_eq!(managers::stored(m.peer, &m), list);
    }
    // From earlier versions: all but the first one
    for (others, list) in [
        (&[0, 0, 0, 6][..], [5, 6, 0, 0]),
        (&[1, 0, 0, 1], [5, 0x0100_0001, 0, 0]),
        (&[1, 0, 0, 1, 0, 0, 0, 7], [5, 0x0100_0001, 7, 0]),
        (&[1; 12], [5, 0x0101_0101, 0x0101_0101, 0x0101_0101]),
    ] {
        assert!(m.put(c"air", c"managers", others));
        assert_eq!(managers::stored(5, &m), list);
    }
    // Damaged or unreadable: only the first one
    for bad in [&[2, 0, 0, 0, 6][..], &[1; 6], &[1, 0, 0, 0, 0], &[2; 16]] {
        assert!(m.put(c"air", c"managers", bad));
        assert_eq!(managers::stored(5, &m), [5, 0, 0, 0]);
    }
    m.unreadable = true;
    assert_eq!(managers::stored(5, &m), [5, 0, 0, 0]);
}

#[test]
fn a_loss_of_power_leaves_the_old_or_the_new_managers() {
    let lists = [
        [0; 4],
        [5, 0, 0, 0],
        [6, 5, 0, 0],
        [5, 7, 0, 0],
        [8, 7, 6, 5],
    ];
    // The way that earlier versions stored them
    let earlier = |list: &Managers| {
        let mut m = Memory {
            peer: list[0],
            ..Default::default()
        };
        if list[1] != 0 {
            let others = managers::to_bytes(list)[4..].to_vec();
            let used = 4 * list[1..].iter().filter(|&&a| a != 0).count();
            m.values
                .insert(("air".into(), "managers".into()), others[..used].into());
        }
        m
    };
    let current = |list: &Managers| {
        let mut m = Memory::default().powered();
        assert!(managers::store(list, &mut m));
        m
    };
    for old in &lists {
        for new in &lists {
            for before in [earlier(old), current(old)] {
                for power in 0..3 {
                    let mut m = before.clone();
                    m.power = power;
                    let ok = managers::store(new, &mut m);
                    let want = if ok { new } else { old };
                    assert_eq!(managers::stored(m.peer, &m), *want, "{power} writes");
                    assert_eq!(ok, power > 0);
                }
            }
        }
    }
}

#[test]
fn managers_change_their_list_and_stay_on_it() {
    let list = |c: &Script| managers::to_bytes(&c.managers).to_vec();
    let c = run(Script::default(), b"P\0\0\0\0");
    assert!(c.output.is_empty());
    // An empty list matches no address, not even an unknown one.
    let c = run(
        Script {
            address: 9,
            ..reserved()
        },
        b"P\0\0\0\0",
    );
    assert!(c.output.is_empty());

    let c = run(reserved(), b"P\0\0\0\0");
    assert_eq!((c.output[0], &c.output[1..]), (1, &list(&c)[..]));
    assert!(c.log.is_empty());

    let c = run(reserved(), b"P\0\0\0\x08\0\0\0\x02\0\0\0\x03");
    assert_eq!((c.managers, &c.log[..]), ([2, 3, 0, 0], &["managers"][..]));
    assert_eq!((c.output[0], &c.output[1..]), (1, &list(&c)[..]));

    // Without the client, unfinished, and too long
    let c = run(reserved(), b"P\0\0\0\x04\0\0\0\x01");
    assert_eq!((c.output[0], c.managers, c.log.len()), (0, [1, 2, 0, 0], 0));
    let c = run(reserved(), b"P\0\0\0\x08\0\0\0\x02\0\0");
    assert_eq!((c.output[0], c.log.len()), (0, 0));
    let c = run(reserved(), b"P\0\0\0\x14");
    assert!(c.output.is_empty());
}

#[test]
fn only_managers_ask_about_the_route() {
    let request = b"R\0\0\0\x04abcd";
    for client in [
        Script::default(),
        Script {
            address: 9,
            ..reserved()
        },
    ] {
        let c = run(client, request);
        assert!(c.output.is_empty() && c.log.is_empty());
        assert_eq!(c.input.len(), 4, "the record is not even read");
    }
    let c = run(reserved(), &[&request[..], b"R\0\0\0\0"].concat());
    assert_eq!((c.output, c.log), (vec![4; 6], vec!["route"; 2]));
    assert!(c.settings.is_empty());
    let c = run(reserved(), request);
    assert_eq!(c.settings, b"abcd");
    // Unfinished, and more than the buffer or any record holds
    for bad in [&request[..8], b"R\0\0\0\x11", b"R\0\0\0\xd3"] {
        let c = run(reserved(), bad);
        assert!(c.output.is_empty() && c.log.is_empty());
    }
    const { assert!(route::MAX_LEN + route::MAX_ANSWER <= 1400) }; // BUF in device.rs
}

#[test]
fn a_new_route_restarts_the_board_after_the_answer() {
    for gone in [false, true] {
        let client = Script { gone, ..reserved() };
        let c = run(client, b"R\0\0\0\x04new!R\0\0\0\0");
        assert_eq!((c.output, c.log), (vec![1; 3], vec!["route", "restart"]));
        assert_eq!(c.input.len(), 5, "nothing else is read");
    }
}

// The LAN of the board, from private addresses that no text has to name
const LAN: u32 = 10 << 24 | 7 << 8;
const HOST: u32 = LAN + 20;
const LAN_ADDRESS: u32 = LAN + 5;
const LAN_GATEWAY: u32 = LAN + 1;
const ROUTER: [u8; 6] = [2, 0, 0, 0, 0, 1];
const OTHER_ROUTER: [u8; 6] = [2, 0, 0, 0, 0, 2];

fn joined(name: &str, router: [u8; 6], address: u32) -> route::Board {
    let mut text = [0; 32];
    text[..name.len()].copy_from_slice(name.as_bytes());
    route::Board {
        confirmed: true,
        network: Some(route::Network {
            address,
            mask: !0xff,
            gateway: LAN_GATEWAY,
            router,
            name: text,
            name_len: name.len(),
        }),
    }
}
fn place() -> route::Board {
    joined("example", ROUTER, LAN_ADDRESS)
}
fn padded(text: &[u8], len: usize) -> Vec<u8> {
    let mut out = text.to_vec();
    out.resize(len, 0);
    out
}
fn service(protocol: u8, port: u16, name: &str) -> Vec<u8> {
    let [high, low] = port.to_be_bytes();
    [&[protocol, 1, high, low][..], &padded(name.as_bytes(), 16)].concat()
}
/// A record that is on, or a request that replaces the one of this generation.
fn record(generation: u32, host: u32, services: &[Vec<u8>]) -> Vec<u8> {
    let mut out = generation.to_be_bytes().to_vec();
    out.extend([1, 1]);
    out.extend(host.to_be_bytes());
    out.push(7);
    out.extend(padded(b"example", 32));
    out.extend(ROUTER);
    out.push(services.len() as u8);
    out.extend(services.concat());
    out
}
fn web(generation: u32) -> Vec<u8> {
    let services = [service(6, 443, "web"), service(17, 53, "dns")];
    record(generation, HOST, &services)
}

/// Result, rule, state, rule and record of the answer
#[derive(Debug, PartialEq)]
struct Answer([u8; 4], Vec<u8>);

const DONE: u8 = 0;
const RESTARTS: u8 = 1;
const REFUSED: u8 = 2;
const CHANGED: u8 = 3;
const UNCONFIRMED: u8 = 4;
const NOT_STORED: u8 = 5;
const EMPTY: u8 = 0;
const OFF: u8 = 1;
const UNREADABLE: u8 = 2;
const OTHER_NETWORK: u8 = 3;
const NEEDS_CONFIRMATION: u8 = 4;
const UNSUITABLE: u8 = 5;
const NEEDS_RESTART: u8 = 7;
const CONTROL_SILENT: u8 = 8;
const NEEDS_APPROVAL: u8 = 9;
const OPEN: u8 = 10;

/// What MicroLink keeps, and does with a packet. `route::Router` says the same.
#[derive(Clone)]
struct Sim {
    host: u32,
    ports: Ports,
    gateway: [u8; 6],
    paused: bool,
    alive: bool,
    approved: bool,
    log: Vec<&'static str>,
}
type Shared = Rc<RefCell<Sim>>;

impl Sim {
    /// After a start of the board with this storage
    fn started(m: &impl Store) -> Shared {
        Rc::new(RefCell::new(Sim {
            host: route::host(m),
            ports: vec![],
            gateway: [0; 6],
            paused: true,
            alive: true,
            approved: true,
            log: vec![],
        }))
    }
    /// The services that a peer reaches on the host while the board is on this network
    fn passes(&self, board: &route::Board) -> Ports {
        match &board.network {
            Some(n) if self.host != 0 && !self.paused && n.router == self.gateway => {
                self.ports.clone()
            }
            _ => vec![],
        }
    }
}
impl route::Router for Shared {
    fn host(&self) -> u32 {
        self.borrow().host
    }
    fn allow(&mut self, ports: &[route::Port], gateway: &[u8; 6]) {
        let mut sim = self.borrow_mut();
        assert!((1..=8).contains(&ports.len()) && *gateway != [0; 6]);
        sim.ports = ports.iter().map(|p| (p.protocol, p.number)).collect();
        sim.gateway = *gateway;
        sim.paused = false;
        sim.log.push("allow");
    }
    fn pause(&mut self) {
        self.borrow_mut().paused = true;
        self.borrow_mut().log.push("pause");
    }
    fn close(&mut self) {
        self.borrow_mut().host = 0;
        self.borrow_mut().log.push("close");
    }
    fn report(&self) -> route::Report {
        route::Report {
            approved: self.borrow().approved,
            control_alive: self.borrow().alive,
            control_age: 0x0102_0304,
            host_age: 0x0506_0708,
            connections: 0x090a,
            counters: core::array::from_fn(|i| 1000 + i as u32),
        }
    }
}

/// Asks a board that has just started.
fn ask(request: &[u8], board: &route::Board, m: &mut impl Store) -> Answer {
    let mut router = Sim::started(m);
    ask_running(request, board, m, &mut router)
}
fn ask_running(
    request: &[u8],
    board: &route::Board,
    m: &mut impl Store,
    router: &mut Shared,
) -> Answer {
    let mut out = [0x5a; route::MAX_ANSWER];
    let n = route::answer(request, board, m, router, &mut out);
    assert_eq!(route::restarts(&out[..n]), out[2] == RESTARTS);
    // Lengths, and the network that the board is on
    let number = |at: usize| usize::from(out[at]) << 8 | usize::from(out[at + 1]);
    assert_eq!((number(0), number(112)), (n - 2, n - 114));
    let (name, router) = match &board.network {
        Some(n) => (&n.name[..n.name_len], n.router),
        None => (&[][..], [0; 6]),
    };
    assert_eq!(usize::from(out[6]), name.len());
    assert_eq!(
        (&out[7..39], &out[39..45]),
        (&padded(name, 32)[..], &router[..])
    );
    assert_eq!(out[45..56], [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 14]);
    let counters: Vec<_> = (1000u32..1014).flat_map(u32::to_be_bytes).collect();
    assert_eq!(out[56..112], counters);
    Answer(out[2..6].try_into().unwrap(), out[114..n].to_vec())
}
fn with_route(record: &[u8]) -> Memory {
    let mut m = Memory::default().powered();
    assert!(m.put(c"tailscale", c"route", record));
    m
}

#[test]
fn a_route_is_stored_and_opens_after_a_restart() {
    let board = place();
    let mut m = Memory::default().powered();
    let nothing = Answer([DONE, 0, EMPTY, 0], vec![0; 4]);
    assert_eq!(ask(b"", &board, &mut m), nothing);
    assert!(m.values.is_empty());

    let mut router = Sim::started(&m);
    let stored = Answer([RESTARTS, 0, NEEDS_RESTART, 0], web(1));
    assert_eq!(ask_running(&web(0), &board, &mut m, &mut router), stored);
    let waits = Answer([DONE, 0, NEEDS_RESTART, 0], web(1));
    assert_eq!(ask_running(b"", &board, &mut m, &mut router), waits);
    assert_eq!(router.borrow().passes(&board), []);
    let open = Answer([DONE, 0, OPEN, 0], web(1));
    assert_eq!(ask(b"", &board, &mut m), open);
    assert_eq!(m.value("tailscale", "route"), web(1));

    // An answer that was lost: the same request does not fit any more
    let changed = Answer([CHANGED, 0, OPEN, 0], web(1));
    for old in [0, 2, u32::MAX] {
        assert_eq!(ask(&web(old), &board, &mut m), changed);
        assert_eq!(ask(&old.to_be_bytes(), &board, &mut m), changed);
    }

    let mut off = web(1);
    off[5] = 0;
    let Answer(result, now) = ask(&off, &board, &mut m);
    assert_eq!((result, &now[4..]), ([DONE, 0, OFF, 0], &off[4..]));
    // The generation goes on after an empty record.
    let empty = Answer([DONE, 0, EMPTY, 0], vec![0, 0, 0, 3]);
    assert_eq!(ask(&[0, 0, 0, 2], &board, &mut m), empty);
    assert_eq!(ask(&web(3), &board, &mut m).1, web(4));

    // The number after the last one is not that of a missing record.
    let mut m = with_route(&web(u32::MAX));
    assert_eq!(ask(&web(u32::MAX), &board, &mut m).1, web(1));
}

#[test]
fn each_rule_of_the_record_is_checked() {
    let edit = |at: usize, value: &[u8]| {
        let mut r = web(0);
        r[at..at + value.len()].copy_from_slice(value);
        r
    };
    let mut cases = vec![
        (edit(4, &[0]), Rule::Format),
        (edit(4, &[2]), Rule::Format),
        (b"\0\0\0\0\x02".to_vec(), Rule::Format),
        (edit(5, &[4]), Rule::Flags),
        (edit(5, &[0x81]), Rule::Flags),
        (edit(10, &[0]), Rule::Network),
        (edit(10, &[6]), Rule::Network), // text after its end
        (edit(10, &[33]), Rule::Network),
        (edit(10, &[255]), Rule::Network),
        (edit(42, b"x"), Rule::Network),
        (edit(49, &[0]), Rule::Count),
        (edit(49, &[9]), Rule::Count),
        (edit(49, &[1]), Rule::Length),
        (edit(49, &[3]), Rule::Length),
        (edit(50, &[0]), Rule::Protocol),
        (edit(50, &[1]), Rule::Protocol),
        (edit(51, &[2]), Rule::Flags),
        (edit(52, &[0, 0]), Rule::Port),
        (edit(54, &[0]), Rule::Name),
        (edit(54, &[0x1b]), Rule::Name),
        (edit(54, &[0x7f]), Rule::Name),
        (edit(54, &[0xc3, 0xa5]), Rule::Name),
        (edit(69, b"x"), Rule::Name),
        (edit(70, &[6, 1, 1, 0xbb]), Rule::Duplicate),
        (edit(70, &[6, 0, 1, 0xbb]), Rule::Duplicate),
    ];
    for host in [
        [0, 0, 0, 0],
        [9, 255, 255, 255],
        [11, 0, 0, 0],
        [100, 64, 0, 9],
        [127, 0, 0, 1],
        [169, 254, 0, 1],
        [172, 15, 255, 255],
        [172, 32, 0, 0],
        [192, 0, 2, 10],
        [192, 167, 255, 255],
        [192, 169, 0, 0],
        [224, 0, 0, 1],
        [255, 255, 255, 255],
    ] {
        cases.push((edit(6, &host), Rule::Address));
    }
    for (request, rule) in cases {
        let refused = [REFUSED, rule as u8];
        let mut m = Memory::default().powered();
        assert_eq!(ask(&request, &place(), &mut m).0[..2], refused);
        assert!(m.values.is_empty());
        // The same as a record: closed, kept, and replaced by the next one
        let mut m = with_route(&request);
        let unreadable = Answer([DONE, 0, UNREADABLE, rule as u8], vec![0; 4]);
        assert_eq!(ask(b"", &place(), &mut m), unreadable);
        assert_eq!(m.value("tailscale", "route"), request);
        assert_eq!(ask(&web(0), &place(), &mut m).1, web(1));
    }

    // Off, it can have any private address. The limits of names and services
    let last = [
        0xac1f_ffff,
        0xac10_0000,
        0xc0a8_0000,
        0xc0a8_ffff,
        0x0a00_0000,
    ];
    for host in last {
        let mut r = record(0, host, &[service(17, 65535, "0123456789 ~!@#$")]);
        r[5] = 0;
        r[10] = 32;
        r[11..43].fill(0xff);
        r[43..49].fill(0); // and no confirmed network
        assert_eq!(ask(&r, &place(), &mut with_route(b"")).0, [DONE, 0, OFF, 0]);
    }
    let eight: Vec<_> = (1..=8).map(|port| service(6, port, "")).collect();
    let r = record(0, HOST, &eight);
    assert_eq!(r.len(), route::MAX_LEN);
    let Answer(result, now) = ask(&r, &place(), &mut with_route(b""));
    assert_eq!(result, [RESTARTS, 0, NEEDS_RESTART, 0]);
    assert_eq!(now[4..], r[4..]);
}

fn off(mut record: Vec<u8>) -> Vec<u8> {
    record[5] &= !1;
    record
}

/// A record that is on is refused here, and closed if it was stored before.
fn closed_here(record: &[u8], board: &route::Board, refused: Rule, state: u8, rule: u8) {
    let mut m = Memory::default().powered();
    let answer = Answer([REFUSED, refused as u8, EMPTY, 0], vec![0; 4]);
    assert_eq!(ask(record, board, &mut m), answer);
    assert!(m.values.is_empty());
    let mut m = with_route(record);
    let closed = Answer([DONE, 0, state, rule], record.to_vec());
    assert_eq!(ask(b"", board, &mut m), closed);
    // It can still be turned off.
    let turned_off = ask(&off(record.to_vec()), board, &mut m);
    assert_eq!(turned_off.0, [DONE, 0, OFF, 0]);
}

#[test]
fn the_host_has_to_suit_the_network() {
    let on = |host| record(0, host, &[service(6, 443, "")]);
    for (host, rule) in [
        (LAN_ADDRESS, Rule::Own),
        (LAN - 1, Rule::Outside),
        (LAN + 256, Rule::Outside),
        (LAN, Rule::Edge),
        (LAN + 255, Rule::Edge),
        (LAN_GATEWAY, Rule::Gateway),
    ] {
        closed_here(&on(host), &place(), rule, UNSUITABLE, rule as u8);
    }
    let mut intended = on(LAN_GATEWAY);
    intended[5] = 3;
    let mut m = Memory::default().powered();
    let stored = [RESTARTS, 0, NEEDS_RESTART, 0];
    assert_eq!(ask(&intended, &place(), &mut m).0, stored);
    assert_eq!(ask(b"", &place(), &mut m).0, [DONE, 0, OPEN, 0]);
}

#[test]
fn a_route_belongs_to_one_network() {
    let on = web(0);
    let elsewhere = |board: &route::Board| {
        closed_here(&on, board, Rule::Elsewhere, OTHER_NETWORK, 0);
    };
    let unknown = |record: &[u8], board: &route::Board| {
        closed_here(record, board, Rule::Router, NEEDS_CONFIRMATION, 0);
    };
    // Another name, also with the same gateway and addresses, or none
    for name in ["Example", "example2", "exampl"] {
        elsewhere(&joined(name, ROUTER, LAN_ADDRESS));
    }
    elsewhere(&route::Board {
        confirmed: true,
        network: None,
    });
    // The same name and addresses with another gateway, or before it is known
    for router in [OTHER_ROUTER, [0; 6]] {
        unknown(&on, &joined("example", router, LAN_ADDRESS));
        // Nothing more is said about the address in a network that is not confirmed.
        unknown(&on, &joined("example", router, HOST));
    }
    // Never confirmed, also while the gateway is not known
    let mut never = on.clone();
    never[43..49].fill(0);
    unknown(&never, &place());
    unknown(&never, &joined("example", [0; 6], LAN_ADDRESS));

    // Without a question: on the confirmed network again, with another address, and in a
    // range that has grown
    let mut m = with_route(&on);
    let mut state = |board: route::Board| ask(b"", &board, &mut m).0[2..].to_vec();
    assert_eq!(state(place()), [OPEN, 0]);
    assert_eq!(
        state(joined("example", OTHER_ROUTER, LAN_ADDRESS)),
        [NEEDS_CONFIRMATION, 0]
    );
    assert_eq!(state(place()), [OPEN, 0]);
    assert_eq!(state(joined("example", ROUTER, LAN + 9)), [OPEN, 0]);
    let mut wide = joined("example", ROUTER, LAN + 0x105);
    wide.network.as_mut().unwrap().mask = !0xffff;
    assert_eq!(state(wide), [OPEN, 0]);
    // The address of the host is the board's now, or the range is another one.
    let own = [UNSUITABLE, Rule::Own as u8];
    assert_eq!(state(joined("example", ROUTER, HOST)), own);
    let outside = [UNSUITABLE, Rule::Outside as u8];
    assert_eq!(state(joined("example", ROUTER, LAN + 0x105)), outside);

    // A new router: an ordinary write with what the board sees now
    let board = joined("example", OTHER_ROUTER, LAN_ADDRESS);
    let mut again = on.clone();
    again[43..49].copy_from_slice(&OTHER_ROUTER);
    let Answer(result, now) = ask(&again, &board, &mut m);
    assert_eq!((result, &now[4..]), ([DONE, 0, OPEN, 0], &again[4..]));
    assert_eq!(ask(b"", &place(), &mut m).0[2], NEEDS_CONFIRMATION);
}

#[test]
fn a_route_without_a_service_that_is_on_is_off() {
    let mut r = web(0);
    let nowhere = route::Board {
        confirmed: true,
        network: None,
    };
    r[51] = 0;
    let mut m = Memory::default().powered();
    assert_eq!(
        ask(&r, &nowhere, &mut m).0[..2],
        [REFUSED, Rule::Elsewhere as u8]
    );
    r[71] = 0;
    assert_eq!(ask(&r, &nowhere, &mut m).0, [DONE, 0, OFF, 0]);
}

#[test]
fn an_image_without_routes_says_so() {
    let mut out = [0x5a; route::MAX_ANSWER];
    for (request, outcome) in [(&b""[..], DONE), (&web(0), 6), (&[0; 4], 6), (b"x", 6)] {
        assert_eq!(route::unsupported(request, &mut out), 62);
        assert_eq!(out[..6], [0, 60, outcome, 0, 6, 0]);
        assert_eq!((&out[6..45], &out[45..53]), (&[0; 39][..], &[0xff; 8][..]));
        assert_eq!(out[53..62], [0, 0, 0, 0, 4, 0, 0, 0, 0]);
    }
}

#[test]
fn an_unconfirmed_image_reads_the_route_and_does_not_write_it() {
    let mut board = place();
    board.confirmed = false;
    let mut m = with_route(&web(7));
    let before = m.clone();
    assert_eq!(ask(b"", &board, &mut m), Answer([DONE, 0, OPEN, 0], web(7)));
    for request in [web(7), vec![0, 0, 0, 7], b"damaged".to_vec()] {
        let refused = Answer([UNCONFIRMED, 0, OPEN, 0], web(7));
        assert_eq!(ask(&request, &board, &mut m), refused);
    }
    assert_eq!(m.contents(), before.contents());
}

#[test]
fn a_failed_write_is_reported() {
    let mut m = with_route(&web(7));
    m.power = 0;
    let mut other = web(7);
    other[53] = 80;
    // The request replaces a port, and the old one stays closed.
    let failed = Answer([NOT_STORED, 0, NEEDS_RESTART, 0], web(7));
    assert_eq!(ask(&other, &place(), &mut m), failed);

    // A write that only seems to work
    struct Deaf(Memory);
    impl Store for Deaf {
        fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize> {
            self.0.get(area, name, buf)
        }
        fn put(&mut self, _: &CStr, _: &CStr, _: &[u8]) -> bool {
            true
        }
        fn erase(&mut self, _: &CStr) -> bool {
            unreachable!()
        }
        fn reserve(&mut self, _: u32) -> bool {
            unreachable!()
        }
        fn random(&mut self, _: &mut [u8]) {
            unreachable!()
        }
    }
    let mut m = Deaf(m);
    assert_eq!(ask(&other, &place(), &mut m), failed);
    assert_eq!(ask(&[0, 0, 0, 7], &place(), &mut m), failed);

    m.0.unreadable = true;
    let unreadable = [NOT_STORED, 0, UNREADABLE, Rule::Length as u8];
    assert_eq!(ask(&web(0), &place(), &mut m).0, unreadable);

    let mut m = with_route(&web(7));
    m.power = 0;
    let still = Answer([NOT_STORED, 0, NEEDS_RESTART, 0], web(7));
    assert_eq!(ask(&off(web(7)), &place(), &mut m), still);
}

/// Protocols and ports
type Ports = Vec<(u8, u16)>;

/// Notes what peers reach while a record is written.
struct Watched {
    memory: Memory,
    router: Shared,
    during: Option<Ports>,
}
impl Store for Watched {
    fn get(&self, area: &CStr, name: &CStr, buf: &mut [u8]) -> Option<usize> {
        self.memory.get(area, name, buf)
    }
    fn put(&mut self, area: &CStr, name: &CStr, value: &[u8]) -> bool {
        self.during = Some(self.router.borrow().passes(&place()));
        self.memory.put(area, name, value)
    }
    fn erase(&mut self, _: &CStr) -> bool {
        unreachable!()
    }
    fn reserve(&mut self, _: u32) -> bool {
        unreachable!()
    }
    fn random(&mut self, _: &mut [u8]) {
        unreachable!()
    }
}

const WEB: (u8, u16) = (6, 443);
const DNS: (u8, u16) = (17, 53);
const SSH: (u8, u16) = (6, 22);

/// The answer of a board that has this record open, and what peers reach during the write
/// and after it
fn replaced(old: &[u8], new: &[u8], works: bool) -> ([u8; 4], Ports, Ports) {
    let mut memory = with_route(old);
    let mut router = Sim::started(&memory);
    ask_running(b"", &place(), &mut memory, &mut router);
    memory.power = if works { 1 } else { 0 };
    let mut m = Watched {
        memory,
        router: router.clone(),
        during: None,
    };
    let Answer(result, _) = ask_running(new, &place(), &mut m, &mut router);
    let after = router.borrow().passes(&place());
    (result, m.during.expect("a write"), after)
}

#[test]
fn what_a_record_takes_away_ends_before_the_write() {
    let with = |ports: &[(u8, u16)]| {
        let services: Vec<_> = ports.iter().map(|p| service(p.0, p.1, "x")).collect();
        record(3, HOST, &services)
    };
    let both = with(&[WEB, DNS]);
    let open = [DONE, 0, OPEN, 0];
    let failed = [NOT_STORED, 0, OPEN, 0];
    let waits = [NOT_STORED, 0, NEEDS_RESTART, 0];
    let was = vec![WEB, DNS];

    // More, or only other names: the others are not interrupted
    let more = with(&[SSH, DNS, WEB]);
    let all = vec![SSH, DNS, WEB];
    assert_eq!(replaced(&both, &more, true), (open, was.clone(), all));
    assert_eq!(
        replaced(&both, &more, false),
        (failed, was.clone(), was.clone())
    );
    let mut renamed = both.clone();
    renamed[54] = b'y';
    assert_eq!(
        replaced(&both, &renamed, true),
        (open, was.clone(), was.clone())
    );

    // One less, or one that is off now
    let mut dns_off = both.clone();
    dns_off[71] = 0;
    for less in [with(&[WEB]), dns_off] {
        assert_eq!(replaced(&both, &less, true), (open, vec![], vec![WEB]));
        // The record still has the port. It is closed as asked until a restart.
        assert_eq!(replaced(&both, &less, false), (waits, vec![], vec![]));
    }
    // One for another
    let other = with(&[WEB, SSH]);
    assert_eq!(
        replaced(&both, &other, true),
        (open, vec![], vec![WEB, SSH])
    );
    assert_eq!(replaced(&both, &other, false), (waits, vec![], vec![]));

    // Off, or empty
    for (none, state) in [(off(both.clone()), OFF), (vec![0, 0, 0, 3], EMPTY)] {
        let closed = [DONE, 0, state, 0];
        assert_eq!(replaced(&both, &none, true), (closed, vec![], vec![]));
        assert_eq!(replaced(&both, &none, false), (waits, vec![], vec![]));
    }
    // Another host
    let mut moved = both.clone();
    moved[9] += 1;
    let restarts = [RESTARTS, 0, NEEDS_RESTART, 0];
    assert_eq!(replaced(&both, &moved, true), (restarts, vec![], vec![]));
    assert_eq!(replaced(&both, &moved, false), (waits, vec![], vec![]));
}

#[test]
fn a_route_that_was_off_opens_after_a_restart() {
    let mut m = with_route(&web(1));
    let mut router = Sim::started(&m);
    let board = place();
    assert_eq!(
        ask_running(&off(web(1)), &board, &mut m, &mut router).0,
        [DONE, 0, OFF, 0]
    );
    // The host is the same, but it is not announced any more.
    assert_eq!(
        ask_running(&web(2), &board, &mut m, &mut router).0,
        [RESTARTS, 0, NEEDS_RESTART, 0]
    );
    route::network_changed(board.network.as_ref(), &m, &mut router);
    assert_eq!(router.borrow().passes(&board), []);
    assert_eq!(ask(b"", &board, &mut m).0, [DONE, 0, OPEN, 0]);
}

#[test]
fn a_refused_request_does_not_touch_an_open_route() {
    let mut m = with_route(&web(1));
    let mut router = Sim::started(&m);
    let mut board = place();
    ask_running(b"", &board, &mut m, &mut router);
    router.borrow_mut().log.clear();
    let mut bad = off(web(1));
    bad[4] = 2;
    for request in [bad, off(web(2)), vec![0; 4]] {
        assert_eq!(
            ask_running(&request, &board, &mut m, &mut router).0[2],
            OPEN
        );
    }
    board.confirmed = false;
    assert_eq!(
        ask_running(&off(web(1)), &board, &mut m, &mut router).0,
        [UNCONFIRMED, 0, OPEN, 0]
    );
    assert_eq!(router.borrow().log, ["allow"; 4]);
}

#[test]
fn a_board_starts_closed() {
    let mut damaged = web(1);
    damaged[49] = 3;
    let mut other = web(1);
    other[4] = 2;
    for closed in [
        vec![],
        vec![0; 3],
        vec![0; 4],
        off(web(1)),
        web(1)[..60].to_vec(),
        damaged,
        other,
    ] {
        let m = with_route(&closed);
        let mut router = Sim::started(&m);
        assert_eq!(router.borrow().host, 0);
        route::network_changed(place().network.as_ref(), &m, &mut router);
        assert_eq!(router.borrow().passes(&place()), []);
    }
    let mut m = with_route(&web(1));
    assert_eq!(route::host(&m), HOST);
    assert_eq!(Sim::started(&m).borrow().passes(&place()), []);
    m.unreadable = true;
    assert_eq!(route::host(&m), 0);
}

#[test]
fn the_route_follows_the_network() {
    let m = with_route(&web(1));
    let mut router = Sim::started(&m);
    let mut join = |board: &route::Board| {
        route::network_changed(board.network.as_ref(), &m, &mut router);
        router.borrow().passes(board)
    };
    let nowhere = route::Board {
        confirmed: true,
        network: None,
    };
    let services = [WEB, DNS];
    assert_eq!(join(&place()), services);
    for other in [
        nowhere,
        joined("other", ROUTER, LAN_ADDRESS),
        joined("example", OTHER_ROUTER, LAN_ADDRESS),
        joined("example", ROUTER, HOST),
        joined("example", ROUTER, LAN + 0x105),
    ] {
        assert_eq!(join(&other), []);
        // Back, without a question, also with another address
        assert_eq!(join(&joined("example", ROUTER, LAN + 9)), services);
    }

    // The gateway often answers after the board has its address. The router notices it.
    let unknown = joined("example", [0; 6], LAN_ADDRESS);
    assert_eq!(join(&unknown), []);
    assert_eq!(router.borrow().passes(&place()), services);
    let other = joined("example", OTHER_ROUTER, LAN_ADDRESS);
    assert_eq!(router.borrow().passes(&other), []);
    // It must not wait where the address is not possible.
    let own = |router| joined("example", router, HOST);
    route::network_changed(own([0; 6]).network.as_ref(), &m, &mut router);
    assert_eq!(router.borrow().passes(&own(ROUTER)), []);

    // Never confirmed
    let mut never = web(1);
    never[43..49].fill(0);
    let m = with_route(&never);
    let mut router = Sim::started(&m);
    for board in [&unknown, &place()] {
        route::network_changed(board.network.as_ref(), &m, &mut router);
        assert_eq!(router.borrow().passes(board), []);
    }
}

/// One failed read, for example without memory, does not cost the route.
#[test]
fn a_record_that_cannot_be_read_for_a_moment() {
    let mut m = with_route(&web(1));
    let mut router = Sim::started(&m);
    let board = place();
    let check = |m: &Memory| {
        let read = route::network_changed(board.network.as_ref(), m, &mut router.clone());
        (read, router.borrow().passes(&board))
    };
    let open = (true, vec![WEB, DNS]);
    assert_eq!(check(&m), open);
    m.unreadable = true;
    assert_eq!(check(&m), (false, vec![]));
    m.unreadable = false;
    assert_eq!(check(&m), open);

    // The same when a manager asks. A change is refused, because it cannot be compared.
    m.unreadable = true;
    for request in [&b""[..], &off(web(1))] {
        let outcome = if request.is_empty() { DONE } else { CHANGED };
        let answer = ask_running(request, &board, &mut m, &mut router);
        assert_eq!(
            answer,
            Answer([outcome, 0, UNREADABLE, Rule::Length as u8], vec![0; 4])
        );
        assert_eq!(router.borrow().passes(&board), []);
    }
    m.unreadable = false;
    assert_eq!(ask_running(b"", &board, &mut m, &mut router).0[2], OPEN);
}

#[test]
fn the_state_says_what_the_vpn_still_needs() {
    let mut m = with_route(&web(1));
    let mut router = Sim::started(&m);
    let elsewhere = joined("other", ROUTER, LAN_ADDRESS);
    for (alive, approved, state) in [
        (false, false, CONTROL_SILENT),
        (false, true, CONTROL_SILENT),
        (true, false, NEEDS_APPROVAL),
        (true, true, OPEN),
    ] {
        router.borrow_mut().alive = alive;
        router.borrow_mut().approved = approved;
        let mut state_at = |board: &route::Board| ask_running(b"", board, &mut m, &mut router).0[2];
        assert_eq!(state_at(&place()), state);
        assert_eq!(state_at(&elsewhere), OTHER_NETWORK);
    }
}

#[test]
fn no_order_of_requests_opens_more_than_the_record() {
    // Every record after every other one, on every network, with writes that work or fail
    let mut moved = record(0, HOST + 1, &[service(6, 443, "")]);
    let new_router = record(0, HOST, &[service(6, 22, "")]);
    let mut requests = vec![vec![0; 4], web(0), off(web(0)), new_router.clone()];
    let mut other = new_router;
    other[43..49].copy_from_slice(&OTHER_ROUTER);
    requests.push(other);
    moved[5] = 3;
    requests.push(moved);
    let boards = [
        place(),
        joined("example", OTHER_ROUTER, LAN_ADDRESS),
        joined("other", ROUTER, LAN_ADDRESS),
        joined("example", [0; 6], LAN_ADDRESS),
        joined("example", ROUTER, HOST),
    ];
    let mut seed = 1u32;
    let mut random = |n: usize| {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 16) as usize % n
    };
    let mut m = Memory::default();
    let mut router = Sim::started(&m);
    let mut seen = [0; 11];
    for _ in 0..50_000 {
        let board = &boards[random(boards.len())];
        route::network_changed(board.network.as_ref(), &m, &mut router);
        let mut stored = [0; 256];
        let len = m.get(c"tailscale", c"route", &mut stored).unwrap();
        let mut request = requests[random(requests.len())].clone();
        request[..4].copy_from_slice(&stored[..4]);
        m.power = random(4).min(1);
        let Answer([outcome, _, state, _], now) = ask_running(&request, board, &mut m, &mut router);
        seen[usize::from(state)] += 1;

        let passes = router.borrow().passes(board);
        let asked = request.get(50..).unwrap_or_default().chunks(20);
        let wanted: Vec<_> = asked
            .filter(|s| request[5] & 1 != 0 && s[1] == 1)
            .map(|s| (s[0], u16::from_be_bytes([s[2], s[3]])))
            .collect();
        assert_eq!(state == OPEN, !passes.is_empty());
        if !passes.is_empty() {
            let named = board.network.as_ref().unwrap();
            assert_eq!(named.router[..], now[43..49]);
            assert_eq!(router.borrow().host.to_be_bytes(), now[6..10]);
            for (protocol, port) in &passes {
                let [high, low] = port.to_be_bytes();
                let entry = [*protocol, 1, high, low];
                assert!(now[50..].chunks(20).any(|s| s[..4] == entry));
            }
        }
        match outcome {
            DONE if len > 4 || request.len() > 4 => {
                assert_eq!(now[4..], request[4..]);
                assert!(passes.iter().all(|p| wanted.contains(p)));
            }
            // What was to be taken away is not left open. Additions change nothing.
            NOT_STORED if !passes.is_empty() => {
                assert!(passes.iter().all(|p| wanted.contains(p)));
                assert_eq!(request[6..49], now[6..49]);
            }
            RESTARTS => {
                assert!(passes.is_empty());
                router = Sim::started(&m);
            }
            _ => {}
        }
        if random(8) == 0 {
            router = Sim::started(&m); // a loss of power
        }
    }
    for state in [
        EMPTY,
        OFF,
        OTHER_NETWORK,
        NEEDS_CONFIRMATION,
        UNSUITABLE,
        NEEDS_RESTART,
        OPEN,
    ] {
        assert!(seen[usize::from(state)] > 500, "{seen:?}");
    }
}

/// Checks a record of any origin, without the rules of route.rs.
fn valid(r: &[u8]) -> bool {
    let services: Vec<_> = r.get(50..).unwrap_or_default().chunks(20).collect();
    let text = |b: &[u8], max: u8| {
        let end = b.iter().position(|&b| b == 0).unwrap_or(b.len());
        b[..end].iter().all(|b| (0x20..=max).contains(b)) && b[end..].iter().all(|&b| b == 0)
    };
    let mut ports: Vec<_> = services.iter().map(|s| (s[0], s.get(2..4))).collect();
    ports.sort();
    ports.dedup();
    (70..=210).contains(&r.len())
        && r.len() == 50 + 20 * usize::from(r[49])
        && (r[4], r[5] & 0xfc) == (1, 0)
        && matches!(r[6..8], [10, _] | [172, 16..=31] | [192, 168])
        && (1..=32).contains(&r[10])
        && r[11 + usize::from(r[10])..43].iter().all(|&b| b == 0)
        && ports.len() == services.len()
        && services
            .iter()
            .all(|s| matches!(s[..2], [6 | 17, 0 | 1]) && s[2..4] != [0, 0] && text(&s[4..], 0x7e))
}

/// A record is refused, or read back as it is. Its state never claims more.
fn survives(bytes: &[u8]) -> bool {
    let mut m = with_route(bytes);
    let Answer([outcome, _, state, rule], now) = ask(b"", &place(), &mut m);
    assert_eq!(outcome, DONE);
    assert!(state <= OPEN && state != 6);
    if bytes.len() < 4 || state == UNREADABLE {
        assert!(!valid(bytes));
        assert!(now.len() == 4 && (bytes.is_empty() || rule != 0));
    } else {
        assert!(valid(bytes) || bytes.len() == 4);
        assert_eq!(now, bytes);
    }
    // As a request it is stored under the same condition.
    let mut m = with_route(bytes.get(..4).unwrap_or_default());
    let [outcome, _, stored, _] = ask(bytes, &place(), &mut m).0;
    assert!(matches!(outcome, DONE | RESTARTS | REFUSED));
    if outcome != REFUSED && bytes.len() > 4 {
        // On is only stored where it fits.
        let now = [outcome, stored, state];
        assert!(valid(bytes));
        assert!(now == [DONE, OFF, OFF] || now == [RESTARTS, NEEDS_RESTART, OPEN]);
    }
    state == OPEN
}

#[test]
fn records_of_every_length_are_checked() {
    let eight: Vec<_> = (1..=8).map(|port| service(6, port, "x")).collect();
    let whole = [record(1, HOST, &eight), vec![0; 100]].concat();
    for n in 0..whole.len() {
        assert_eq!(survives(&whole[..n]), n == route::MAX_LEN, "{n} bytes");
        let mut r = whole[..n].to_vec();
        if n > 49 {
            r[49] = ((n - 50) / 20) as u8;
        }
        let fits = n > 50 && n <= route::MAX_LEN && (n - 50) % 20 == 0;
        assert_eq!(survives(&r), fits, "{n} bytes");
    }
}

#[test]
fn damaged_and_random_records_are_checked() {
    let good = web(1);
    for at in 0..good.len() {
        for value in 0..=255 {
            let mut r = good.clone();
            r[at] = value;
            survives(&r);
        }
    }
    let mut seed = 1u32;
    let mut random = || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        seed >> 16
    };
    let mut open = 0;
    for _ in 0..100_000 {
        let bytes: Vec<u8> = (0..random() % 230).map(|_| random() as u8).collect();
        survives(&bytes);
        // Closer to a record
        let mut r = web(1);
        for _ in 0..random() % 4 {
            let at = random() as usize % r.len();
            r[at] = if random() % 2 == 0 {
                random() as u8
            } else {
                r[random() as usize % r.len()]
            };
        }
        open += u32::from(survives(&r));
    }
    assert!((20_000..80_000).contains(&open), "{open}");
}

#[test]
fn a_change_of_the_service_removes_the_route() {
    for (from, to, body, _) in changes() {
        let mut m = running(from);
        for area in [c"wg", c"tailscale"] {
            assert!(m.put(area, c"route", &web(1)));
        }
        change::prepare(&name(from), &body, &mut m).unwrap();
        let (old, new) = match from {
            WIREGUARD => ("wg", "tailscale"),
            _ => ("tailscale", "wg"),
        };
        let route = |m: &Memory, area: &str| {
            let key = (area.to_string(), "route".to_string());
            m.values.contains_key(&key)
        };
        assert!(route(&m, old) && !route(&m, new));
        assert!(change::settle(&name(to), &mut m));
        assert!(!route(&m, old) && !route(&m, new));
    }
}
