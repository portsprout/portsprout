//! Configuration, timestamps, flood limits and the packet filter.
use core::net::Ipv4Addr;
use wg_node::{Clock, Config, MAX_CONFIG_LEN, STEP_SECONDS, filter, private_key, public_key};

fn encoded(allowed: &[[u8; 5]], host: &[u8]) -> Vec<u8> {
    let mut b = vec![1, 192, 0, 2, 2];
    b.extend([7; 32]);
    b.extend([9; 32]);
    b.extend([0, 25, 0xca, 0x6c, allowed.len() as u8]);
    b.extend(allowed.concat());
    b.extend(host);
    b
}

const PEER: [u8; 5] = [192, 0, 2, 1, 32];

#[test]
fn a_configuration_is_read_completely() {
    let bytes = encoded(&[PEER, [198, 51, 100, 0, 24]], b"vpn.example.com");
    let c = Config::parse(&bytes).unwrap();
    assert_eq!(c.address, Ipv4Addr::new(192, 0, 2, 2));
    assert_eq!((c.peer, c.keepalive_s, c.port), ([7; 32], 25, 51820));
    assert_eq!(c.host, "vpn.example.com");
    assert!(c.allows(Ipv4Addr::new(192, 0, 2, 1)));
    assert!(c.allows(Ipv4Addr::new(198, 51, 100, 200)));
    assert!(!c.allows(Ipv4Addr::new(192, 0, 2, 3)));
    let longest = encoded(&[PEER; 8], &[b'a'; 253]);
    assert_eq!(longest.len(), MAX_CONFIG_LEN);
    assert!(Config::parse(&longest).is_some());
}

#[test]
fn unusable_configurations_are_refused() {
    let good = encoded(&[PEER], b"192.0.2.9");
    assert!(Config::parse(&good).is_some());
    let with = |at: usize, value: &[u8]| {
        let mut b = good.clone();
        b[at..at + value.len()].copy_from_slice(value);
        b
    };
    for (what, bytes) in [
        ("empty", vec![]),
        ("other version", with(0, &[2])),
        ("no address", with(1, &[0; 4])),
        ("multicast address", with(1, &[224, 0, 0, 1])),
        ("no peer", with(5, &[0; 32])),
        ("no preshared key", with(37, &[0; 32])),
        ("no keepalive", with(69, &[0, 0])),
        ("slow keepalive", with(69, &[0, 121])),
        ("no port", with(71, &[0, 0])),
        ("default route", encoded(&[[0, 0, 0, 0, 0]], b"a")),
        ("half a default route", encoded(&[[128, 0, 0, 0, 1]], b"a")),
        ("prefix length", encoded(&[[192, 0, 2, 1, 33]], b"a")),
        ("host bits", encoded(&[[192, 0, 2, 1, 24]], b"a")),
        ("no networks", encoded(&[], b"a")),
        ("nine networks", encoded(&[PEER; 9], b"a")),
        ("no host", encoded(&[PEER], b"")),
        ("long host", encoded(&[PEER], &[b'a'; 254])),
        ("host with a zero", encoded(&[PEER], b"a\0b")),
        ("host with a colon", encoded(&[PEER], b"a:1")),
    ] {
        assert!(Config::parse(&bytes).is_none(), "{what}");
    }
    for n in 0..75 {
        assert!(Config::parse(&good[..n]).is_none(), "{n} bytes");
    }
}

#[test]
fn keys_are_clamped_and_a_stuck_generator_is_refused() {
    let key = private_key(core::array::from_fn(|i| i as u8 | 0x81)).unwrap();
    assert_eq!((key[0] & 7, key[31] & 0xc0), (0, 0x40));
    assert!(private_key([0; 32]).is_none());
    assert!(private_key([0xff; 32]).is_none());
    // RFC 7748, section 6.1
    let hex = |s: &str| -> [u8; 32] {
        core::array::from_fn(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
    };
    assert_eq!(
        public_key(&hex(
            "77076d0a7318a57d3c16c17251b26645df4c2f87ebc0992ab177fba51db92c2a"
        )),
        hex("8520f0098930a754748b7ddcb43ef75a0dbf3a0d26381af4eba4a98eaa9b4e6a")
    );
}

/// Timestamps in one run, with flash writes counted.
struct Flash {
    stored: u64,
    writes: u32,
}

fn stamp(clock: &mut Clock, flash: &mut Flash, uptime: u64) -> [u8; 12] {
    if let Some(limit) = clock.reservation(uptime) {
        assert!(clock.next(uptime).is_none(), "used before it was stored");
        flash.stored = limit;
        flash.writes += 1;
        clock.reserved(limit);
    }
    clock.next(uptime).unwrap().0
}

#[test]
fn timestamps_increase_across_restarts() {
    let mut flash = Flash {
        stored: 0,
        writes: 0,
    };
    let mut last = [0; 12];
    for run in 0..50u64 {
        let mut clock = Clock::new(flash.stored);
        for uptime in [0, 0, 1, 5_000, 5_000, 120_000, run * 7_000_000 + 130_000] {
            let now = stamp(&mut clock, &mut flash, uptime);
            assert!(now > last, "run {run} at {uptime}");
            last = now;
        }
    }
}

#[test]
fn a_running_clock_writes_once_a_day() {
    let mut flash = Flash {
        stored: 0,
        writes: 0,
    };
    let mut clock = Clock::new(0);
    for minute in 0..30 * 24 * 60 {
        stamp(&mut clock, &mut flash, minute * 60_000);
    }
    assert!((30..=31).contains(&flash.writes), "{}", flash.writes);
    assert!(flash.stored <= 31 * STEP_SECONDS);
}

#[test]
fn a_damaged_limit_stops_the_clock_instead_of_wrapping() {
    let mut clock = Clock::new(u64::MAX);
    let limit = clock.reservation(1).unwrap();
    clock.reserved(limit);
    assert!(clock.next(1).is_none());
}

const OWN: Ipv4Addr = Ipv4Addr::new(192, 0, 2, 2);

fn packet(protocol: u8, payload: &[u8]) -> Vec<u8> {
    let mut p = vec![0x45, 0, 0, 0, 0, 0, 0x40, 0, 64, protocol, 0, 0];
    p.extend([192, 0, 2, 1, 192, 0, 2, 2]);
    p.extend(payload);
    let n = p.len() as u16;
    p[2..4].copy_from_slice(&n.to_be_bytes());
    p
}

fn tcp(port: u16) -> Vec<u8> {
    let mut t = vec![0x9c, 0x40];
    t.extend(port.to_be_bytes());
    t.resize(20, 0);
    packet(6, &t)
}

#[test]
fn only_the_service_and_echo_requests_enter() {
    let allowed = |p: &[u8]| filter::inbound(p, OWN, 7777);
    let good = tcp(7777);
    assert!(allowed(&good));
    assert!(allowed(&packet(1, &[8, 0, 0, 0, 0, 0, 0, 0])));
    let with = |at: usize, value: &[u8]| {
        let mut p = good.clone();
        p[at..at + value.len()].copy_from_slice(value);
        p
    };
    for (what, p) in [
        ("other port", tcp(80)),
        ("echo reply", packet(1, &[0; 8])),
        ("redirect", packet(1, &[5, 0, 0, 0, 0, 0, 0, 0])),
        ("UDP", packet(17, &[0; 20])),
        ("short TCP", packet(6, &[0; 19])),
        ("other destination", with(19, &[3])),
        ("own source", with(12, &OWN.octets())),
        ("multicast source", with(12, &[224, 0, 0, 1])),
        ("first fragment", with(6, &[0x20])),
        ("later fragment", with(7, &[1])),
        ("options", with(0, &[0x46])),
        ("IPv6", with(0, &[0x65])),
        ("wrong length", with(3, &[39])),
        ("header only", good[..20].to_vec()),
        ("empty", vec![]),
    ] {
        assert!(!allowed(&p), "{what}");
    }
}

#[test]
fn only_own_packets_leave() {
    let mut p = tcp(7777);
    assert!(!filter::outbound(&p, OWN));
    p[12..16].copy_from_slice(&OWN.octets());
    assert!(filter::outbound(&p, OWN));
}
