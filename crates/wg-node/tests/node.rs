//! A node against a simulated peer, network and flash memory, in simulated time.
use core::net::{Ipv4Addr, SocketAddrV4};
use std::collections::VecDeque;
use wg_node::{Clock, Config, HEADROOM, Node, Port, State, Storage, TAILROOM, public_key};
use wg_proto::{
    AllowedIp, DecapResult, EncapResult, Instant, ManagedSlice, Peer, PeerConfig, PublicKey,
    Random, RandomError, SecretKey, SoftwareCrypto, Tai64n, Tunnel,
};

const NODE_KEY: [u8; 32] = [0x48; 32];
const PEER_KEY: [u8; 32] = [0x50; 32];
const PSK: [u8; 32] = [0x61; 32];
const NODE_IP: [u8; 4] = [192, 0, 2, 2];
const PEER_IP: [u8; 4] = [192, 0, 2, 1];
const HOME: Ipv4Addr = Ipv4Addr::new(203, 0, 113, 1);
const NODE_ADDRESS: &[u8] = b"node";

struct Rng(u64);
impl Random for Rng {
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), RandomError> {
        for b in out {
            self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(11);
            *b = (self.0 >> 40) as u8;
        }
        Ok(())
    }
}

/// The surroundings of the node.
struct World {
    rng: Rng,
    sent: VecDeque<(SocketAddrV4, Vec<u8>)>,
    delivered: Vec<Vec<u8>>,
    stored: u64,
    writable: bool,
    name: Option<Ipv4Addr>,
    lookups: u32,
}

impl Port for World {
    fn send(&mut self, to: SocketAddrV4, datagram: &[u8]) {
        self.sent.push_back((to, datagram.to_vec()));
    }
    fn deliver(&mut self, packet: &[u8]) {
        self.delivered.push(packet.to_vec());
    }
    fn random(&mut self, out: &mut [u8]) {
        self.rng.try_fill_bytes(out).unwrap();
    }
    fn reserve(&mut self, limit: u64) -> bool {
        if self.writable {
            self.stored = limit;
        }
        self.writable
    }
    fn resolve(&mut self) -> Option<Ipv4Addr> {
        self.lookups += 1;
        self.name
    }
}

/// An ordinary peer that answers and does nothing by itself.
struct Remote {
    tunnel: Tunnel<'static, SoftwareCrypto, 16>,
    address: SocketAddrV4,
    rng: Rng,
    online: bool,
    received: Vec<Vec<u8>>,
    initiations: u32,
    keepalives: u32,
}

impl Remote {
    fn new(private: [u8; 32], psk: [u8; 32]) -> Self {
        let private = SecretKey::from_bytes(private);
        let allowed = Box::leak(Box::new([AllowedIp::v4(NODE_IP.into(), 32)]));
        let peer = Peer::new(
            &mut SoftwareCrypto,
            &private,
            PeerConfig {
                public_key: PublicKey(public_key(&NODE_KEY)),
                preshared_key: Some(SecretKey::from_bytes(psk)),
                allowed_ips: ManagedSlice::Borrowed(allowed),
                persistent_keepalive: None,
            },
        )
        .ok()
        .unwrap();
        let peers = Box::leak(Box::new([peer]));
        Self {
            tunnel: Tunnel::new(SoftwareCrypto, private, ManagedSlice::Borrowed(peers)),
            address: SocketAddrV4::new(HOME, 51820),
            rng: Rng(99),
            online: true,
            received: vec![],
            initiations: 0,
            keepalives: 0,
        }
    }

    fn receive(&mut self, mut datagram: Vec<u8>, now: u64) -> Option<Vec<u8>> {
        let mut reply = [0; 92];
        self.initiations += u32::from(datagram[0] == 1);
        match self.tunnel.decapsulate_in_place(
            &mut datagram,
            NODE_ADDRESS,
            Instant(now),
            &mut self.rng,
            &mut reply,
        ) {
            Ok(DecapResult::SendReply { len, .. }) => return Some(reply[..len].to_vec()),
            Ok(DecapResult::Keepalive { .. }) => self.keepalives += 1,
            Ok(DecapResult::InnerPacket { offset, len, .. }) => {
                self.received.push(datagram[offset..offset + len].to_vec())
            }
            _ => {}
        }
        None
    }

    fn seal(&mut self, packet: &[u8], now: u64) -> Option<Vec<u8>> {
        let mut out = vec![0; packet.len() + 64];
        match self.tunnel.encapsulate(packet, &mut out, Instant(now)) {
            Ok(EncapResult::SendPacket { len, .. }) => Some(out[..len].to_vec()),
            _ => None,
        }
    }
}

struct Test {
    node: Node<'static>,
    world: World,
    remote: Remote,
    now: u64,
    started: u64,
}

fn encoded(peer: [u8; 32]) -> Vec<u8> {
    let mut b = vec![1];
    b.extend(NODE_IP);
    b.extend(public_key(&peer));
    b.extend(PSK);
    b.extend([0, 25, 0xca, 0x6c, 1]);
    b.extend(PEER_IP);
    b.push(32);
    b.extend(b"vpn.example.com");
    b
}

fn node(stored: u64) -> Node<'static> {
    let storage = Box::leak(Box::new(Storage::new()));
    let bytes = encoded(PEER_KEY);
    let config = Config::parse(&bytes).unwrap();
    Node::new(storage, &config, &NODE_KEY, Clock::new(stored), 7777).unwrap()
}

impl Test {
    fn new(remote: Remote) -> Self {
        Self {
            node: node(0),
            world: World {
                rng: Rng(7),
                sent: VecDeque::new(),
                delivered: vec![],
                stored: 0,
                writable: true,
                name: Some(HOME),
                lookups: 0,
            },
            remote,
            now: 1000,
            started: 0,
        }
    }

    fn connected() -> Self {
        let mut t = Self::new(Remote::new(PEER_KEY, PSK));
        t.run(1);
        assert_eq!(t.state(), State::Connected);
        t
    }

    fn uptime(&self) -> u64 {
        self.now - self.started
    }

    fn state(&self) -> State {
        self.node.state(self.uptime())
    }

    fn exchange(&mut self) {
        while let Some((to, datagram)) = self.world.sent.pop_front() {
            if self.remote.online
                && to == self.remote.address
                && let Some(reply) = self.remote.receive(datagram, self.now)
            {
                self.incoming(reply);
            }
        }
    }

    fn incoming(&mut self, mut datagram: Vec<u8>) {
        let (from, now) = (self.remote.address, self.uptime());
        self.node
            .incoming(&mut datagram, from, now, &mut self.world);
    }

    fn run(&mut self, seconds: u64) {
        for _ in 0..seconds * 4 {
            self.now += 250;
            let now = self.uptime();
            self.node.poll(now, &mut self.world);
            self.exchange();
        }
    }

    fn send(&mut self, packet: &[u8]) {
        let mut buffer = vec![0; HEADROOM + packet.len() + TAILROOM];
        buffer[HEADROOM..HEADROOM + packet.len()].copy_from_slice(packet);
        let now = self.uptime();
        self.node
            .outgoing(&mut buffer, packet.len(), now, &mut self.world);
        self.exchange();
    }

    fn restart(&mut self, stored: u64) {
        self.node = node(stored);
        self.started = self.now;
    }
}

fn tcp(from: [u8; 4], to: [u8; 4], size: usize) -> Vec<u8> {
    let mut p = vec![0; size];
    p[0] = 0x45;
    p[2..4].copy_from_slice(&(size as u16).to_be_bytes());
    p[9] = 6;
    p[12..16].copy_from_slice(&from);
    p[16..20].copy_from_slice(&to);
    p[22..24].copy_from_slice(&7777u16.to_be_bytes());
    p
}

#[test]
fn packets_of_every_size_pass_in_both_directions() {
    let mut t = Test::connected();
    for size in (40..80).chain([1419, 1420]) {
        let packet = tcp(NODE_IP, PEER_IP, size);
        t.send(&packet);
        assert_eq!(t.remote.received.pop(), Some(packet));
        let packet = tcp(PEER_IP, NODE_IP, size);
        let sealed = t.remote.seal(&packet, t.now).unwrap();
        t.incoming(sealed);
        assert_eq!(t.world.delivered.pop(), Some(packet));
    }
    t.send(&tcp(NODE_IP, PEER_IP, 1421));
    assert!(t.remote.received.is_empty());
}

#[test]
fn unwanted_packets_do_not_pass() {
    let mut t = Test::connected();
    t.send(&tcp([192, 0, 2, 7], PEER_IP, 40)); // not from this node
    t.send(&tcp(NODE_IP, [192, 0, 2, 9], 40)); // not to an allowed address
    assert!(t.remote.received.is_empty());
    for packet in [
        tcp([192, 0, 2, 9], NODE_IP, 40), // not from an allowed address
        tcp(PEER_IP, [192, 0, 2, 9], 40), // not to this node
    ] {
        let now = t.now;
        // The remote tunnel routes by destination, so it is told the peer.
        let mut out = vec![0; 128];
        out[16..56].copy_from_slice(&packet);
        let Ok(EncapResult::SendPacket { len, .. }) = t
            .remote
            .tunnel
            .encapsulate_for_peer_in_place(0, &mut out, 40, Instant(now))
        else {
            panic!("no session");
        };
        t.incoming(out[..len].to_vec());
    }
    assert!(t.world.delivered.is_empty());
}

#[test]
fn an_idle_tunnel_renews_its_keys_every_two_minutes_and_not_more_often() {
    let mut t = Test::connected();
    for _ in 0..3600 {
        t.run(1);
        assert_eq!(t.state(), State::Connected);
    }
    assert!(
        (28..=31).contains(&t.remote.initiations),
        "{}",
        t.remote.initiations
    );
    assert!(
        (120..=180).contains(&t.remote.keepalives),
        "{}",
        t.remote.keepalives
    );
    assert_eq!(t.world.lookups, 1);
}

#[test]
fn received_data_is_acknowledged_after_ten_seconds() {
    let mut t = Test::connected();
    t.run(3);
    let sealed = t.remote.seal(&tcp(PEER_IP, NODE_IP, 40), t.now).unwrap();
    let before = t.remote.keepalives;
    t.incoming(sealed);
    t.run(9);
    assert_eq!(t.remote.keepalives, before);
    t.run(2);
    assert_eq!(t.remote.keepalives, before + 1);
}

#[test]
fn wrong_secrets_never_connect() {
    for (key, psk) in [
        ([0x51; 32], PSK),
        (PEER_KEY, [0x62; 32]),
        (PEER_KEY, [0; 32]),
    ] {
        let mut t = Test::new(Remote::new(key, psk));
        t.run(300);
        assert_eq!(t.state(), State::Connecting);
        // 18 attempts at about 5 seconds, then one every 30 seconds
        assert!(
            (22..=27).contains(&t.remote.initiations),
            "{}",
            t.remote.initiations
        );
    }
}

#[test]
fn a_replayed_packet_is_not_delivered_and_does_not_move_the_endpoint() {
    let mut t = Test::connected();
    let sealed = t.remote.seal(&tcp(PEER_IP, NODE_IP, 40), t.now).unwrap();
    t.incoming(sealed.clone());
    assert_eq!(t.world.delivered.len(), 1);
    let elsewhere = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 66), 1);
    let now = t.uptime();
    t.node
        .incoming(&mut sealed.clone(), elsewhere, now, &mut t.world);
    let mut damaged = t.remote.seal(&tcp(PEER_IP, NODE_IP, 40), t.now).unwrap();
    damaged[30] ^= 1;
    t.node.incoming(&mut damaged, elsewhere, now, &mut t.world);
    assert_eq!(t.world.delivered.len(), 1);
    assert_eq!(t.node.endpoint(), Some(t.remote.address));
}

#[test]
fn the_node_follows_a_peer_that_moves() {
    let mut t = Test::connected();
    t.remote.address = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 7), 4000);
    let sealed = t.remote.seal(&tcp(PEER_IP, NODE_IP, 40), t.now).unwrap();
    t.incoming(sealed);
    assert_eq!(t.node.endpoint(), Some(t.remote.address));
    t.run(600);
    assert_eq!((t.state(), t.world.lookups), (State::Connected, 1));
}

#[test]
fn the_name_is_looked_up_again_when_the_peer_does_not_answer() {
    let mut t = Test::connected();
    let moved = Ipv4Addr::new(198, 51, 100, 8);
    t.remote.address = SocketAddrV4::new(moved, 51820);
    t.world.name = Some(moved);
    t.run(110);
    assert_eq!(t.world.lookups, 1); // nothing is known to be wrong yet
    t.run(30);
    assert_eq!((t.state(), t.world.lookups), (State::Connected, 2));
}

#[test]
fn a_name_that_cannot_be_resolved_is_tried_again() {
    let mut t = Test::new(Remote::new(PEER_KEY, PSK));
    t.world.name = None;
    t.run(60);
    assert_eq!((t.state(), t.remote.initiations), (State::Connecting, 0));
    t.world.name = Some(HOME);
    t.run(7);
    assert_eq!(t.state(), State::Connected);
}

#[test]
fn unanswered_data_starts_a_handshake() {
    let mut t = Test::connected();
    // The peer restarts and forgets the session.
    t.remote = Remote::new(PEER_KEY, PSK);
    t.run(5);
    t.send(&tcp(NODE_IP, PEER_IP, 40));
    t.run(14);
    assert_eq!(t.remote.initiations, 0);
    t.run(3);
    assert_eq!(t.remote.initiations, 1);
    t.send(&tcp(NODE_IP, PEER_IP, 40));
    assert_eq!(t.remote.received.len(), 1);
}

#[test]
fn a_lost_peer_is_reported_and_found_again() {
    let mut t = Test::connected();
    t.remote.online = false;
    t.run(181);
    assert_eq!(t.state(), State::Reconnecting);
    t.run(3600);
    t.remote.online = true;
    t.run(31);
    assert_eq!(t.state(), State::Connected);
}

#[test]
fn a_restarted_node_connects_again() {
    let mut t = Test::connected();
    for _ in 0..5 {
        t.run(20);
        t.restart(t.world.stored);
        t.run(1);
        assert_eq!(t.state(), State::Connected);
    }
    // Without the stored limit the peer takes the timestamps for a replay.
    t.restart(0);
    t.run(60);
    assert_eq!(t.state(), State::Connecting);
}

#[test]
fn nothing_is_sent_when_timestamps_cannot_be_stored() {
    let mut t = Test::new(Remote::new(PEER_KEY, PSK));
    t.world.writable = false;
    t.run(30);
    assert_eq!((t.state(), t.remote.initiations), (State::StorageFailed, 0));
    t.world.writable = true;
    t.run(6);
    assert_eq!(t.state(), State::Connected);
}

#[test]
fn a_handshake_started_by_the_peer_is_accepted() {
    let mut t = Test::connected();
    t.run(30);
    let mut initiation = [0; 148];
    t.remote
        .tunnel
        .initiate_handshake(
            0,
            Instant(t.now),
            Tai64n::from_unix(1, 0),
            &mut t.remote.rng,
            &mut initiation,
        )
        .unwrap();
    t.incoming(initiation.to_vec());
    t.exchange(); // response, then the confirmation comes back
    t.exchange();
    t.incoming_data();
    t.run(400);
    assert_eq!(t.state(), State::Connected);
    // The same initiation again has no effect.
    let elsewhere = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 66), 1);
    let now = t.uptime();
    t.node
        .incoming(&mut initiation, elsewhere, now, &mut t.world);
    assert!(t.world.sent.is_empty());
}

impl Test {
    fn incoming_data(&mut self) {
        let sealed = self
            .remote
            .seal(&tcp(PEER_IP, NODE_IP, 40), self.now)
            .unwrap();
        self.incoming(sealed);
        assert_eq!(self.world.delivered.len(), 1);
    }
}

/// Initiations with a valid MAC1, which needs only the public key of the node.
fn flood(rng: &mut Rng) -> Vec<u8> {
    let mut attacker = [0; 32];
    rng.try_fill_bytes(&mut attacker).unwrap();
    let mut remote = Remote::new(attacker, PSK);
    let mut out = [0; 148];
    remote
        .tunnel
        .initiate_handshake(0, Instant(1), Tai64n::from_unix(1, 0), rng, &mut out)
        .unwrap();
    out.to_vec()
}

#[test]
fn a_flood_of_handshakes_is_limited_and_the_peer_still_connects() {
    let mut t = Test::new(Remote::new(PEER_KEY, PSK));
    let mut rng = Rng(3);
    let messages: Vec<_> = (0..50).map(|_| flood(&mut rng)).collect();
    let mut answers = 0;
    for second in 0..12 {
        for (i, m) in messages.iter().enumerate() {
            let from = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, i as u8 + 1), 9);
            let now = t.uptime();
            t.node.incoming(&mut m.clone(), from, now, &mut t.world);
        }
        // All answers are cookies, and no more than eight a second.
        while let Some((to, d)) = t.world.sent.pop_front() {
            assert_eq!((d.len(), to.port()), (64, 9));
            answers += 1;
        }
        t.run(1);
        if second == 11 {
            assert_eq!(t.state(), State::Connected);
        }
    }
    assert!(answers <= 12 * 8, "{answers}");
}

#[test]
fn a_node_does_not_accept_its_own_key_as_the_peer() {
    let bytes = encoded(NODE_KEY);
    let config = Config::parse(&bytes).unwrap();
    let storage = Box::leak(Box::new(Storage::new()));
    assert!(Node::new(storage, &config, &NODE_KEY, Clock::new(0), 7777).is_none());
}

/// Sends `count` datagrams of one byte, which need no knowledge of any key.
fn garbage(t: &mut Test, count: usize) {
    let from = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 66), 1);
    let now = t.uptime();
    for _ in 0..count {
        t.node.incoming(&mut [1], from, now, &mut t.world);
    }
}

#[test]
fn garbage_does_not_make_the_node_demand_cookies() {
    let mut t = Test::new(Remote::new(PEER_KEY, PSK));
    garbage(&mut t, 3);
    t.run(1);
    assert_eq!(t.state(), State::Connected);
}

#[test]
fn garbage_does_not_keep_a_moved_peer_from_connecting() {
    let mut t = Test::connected();
    t.run(30);
    t.remote.address = SocketAddrV4::new(Ipv4Addr::new(198, 51, 100, 7), 4000);
    let before = t.world.sent.len();
    let mut answered = false;
    for second in 0..60u64 {
        garbage(&mut t, 9);
        let mut initiation = [0; 148];
        t.remote
            .tunnel
            .initiate_handshake(
                0,
                Instant(t.now),
                Tai64n::from_unix(1 + second, 0),
                &mut t.remote.rng,
                &mut initiation,
            )
            .unwrap();
        t.incoming(initiation.to_vec());
        answered |= t.world.sent.len() > before;
        t.now += 1000;
    }
    assert!(
        answered,
        "60 authentic initiations got neither a response nor a cookie"
    );
}
