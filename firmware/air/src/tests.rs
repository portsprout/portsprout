use super::change::{self, Name, Store};
use super::managers::{self, Managers};
use super::networks::{self, Networks};
use super::serve::{Client, serve};
use super::{Request, parse_wifi, slip, usb_buffers};
use core::ffi::CStr;
use std::collections::BTreeMap;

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
    assert_eq!(Request::parse(b"V\0\0\0\0"), Some(Request::Version));
    assert_eq!(
        Request::parse(b"U\0\x10\0\0"),
        Some(Request::Update(1 << 20))
    );
    assert_eq!(Request::parse(b"C\0\0\x01\0"), Some(Request::Change(256)));
    assert_eq!(Request::parse(b"W\0\0\0\x20"), Some(Request::Network(32)));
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
        buf.len() as isize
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
