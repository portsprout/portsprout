use crate::config::{Config, MAX_ALLOWED};
use crate::guard::{Guard, Verdict};
use crate::{Clock, filter, public_key};
use core::net::{Ipv4Addr, SocketAddrV4};
use wg_proto::cookie::{derive_mac1_key, verify_mac1};
use wg_proto::{
    AllowedIp, DecapResult, EncapResult, HANDSHAKE_INIT_SIZE, HANDSHAKE_RESP_SIZE, Instant,
    ManagedSlice, Peer, PeerConfig, PublicKey, Random, RandomError, SecretKey, SoftwareCrypto,
    TRANSPORT_HEADER_SIZE, TRANSPORT_OVERHEAD, Tunnel,
};
use zeroize::Zeroize;

/// Largest packet inside the tunnel.
pub const MTU: usize = 1420;
/// Free bytes that [`Node::outgoing`] needs before the packet.
pub const HEADROOM: usize = TRANSPORT_HEADER_SIZE;
/// Free bytes that it needs after the packet, for padding and the tag.
pub const TAILROOM: usize = 15 + 16;

/// 960 packets, enough for reordering on a Wi-Fi link.
const REPLAY_WORDS: usize = 16;

// Times in milliseconds. The names are those of the WireGuard paper.
const REKEY_AFTER_TIME: u64 = 120_000;
const REKEY_TIMEOUT: u64 = 5_000;
const KEEPALIVE_TIMEOUT: u64 = 10_000;
const JITTER_MASK: u32 = 0xff;
/// Attempts at the normal pace, about 90 seconds. Slower ones follow without end.
const FAST_ATTEMPTS: u32 = 18;
const SLOW_RETRY: u64 = 30_000;
/// Unanswered attempts before the name of the endpoint is looked up again.
const ATTEMPTS_PER_ADDRESS: u32 = 3;

const TYPE_INITIATION: u8 = 1;
const TYPE_RESPONSE: u8 = 2;

/// What the node needs from its surroundings.
pub trait Port {
    /// Sends a UDP datagram.
    fn send(&mut self, to: SocketAddrV4, datagram: &[u8]);
    /// Hands a packet from the tunnel to the IP stack of the node.
    fn deliver(&mut self, packet: &[u8]);
    /// Fills `out` from a cryptographically secure generator.
    fn random(&mut self, out: &mut [u8]);
    /// Stores the limit for [`Clock`] durably, and reports success.
    fn reserve(&mut self, limit: u64) -> bool;
    /// Looks up the address of the endpoint. May block for some seconds.
    fn resolve(&mut self) -> Option<Ipv4Addr>;
}

struct Rng<'p, P>(&'p mut P);

impl<P: Port> Random for Rng<'_, P> {
    fn try_fill_bytes(&mut self, out: &mut [u8]) -> Result<(), RandomError> {
        self.0.random(out);
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    /// There has been no session yet.
    Connecting,
    Connected,
    /// The last session has expired.
    Reconnecting,
    /// Timestamps cannot be stored, so no handshake can start.
    StorageFailed,
}

/// Memory for a [`Node`], which refers to it for the rest of its life.
pub struct Storage<'a> {
    allowed: [AllowedIp; MAX_ALLOWED],
    peer: Option<Peer<'a, REPLAY_WORDS>>,
}

impl Storage<'_> {
    pub const fn new() -> Self {
        Self {
            allowed: [AllowedIp::v4(Ipv4Addr::BROADCAST, 32); MAX_ALLOWED],
            peer: None,
        }
    }
}

impl Default for Storage<'_> {
    fn default() -> Self {
        Self::new()
    }
}

/// The tunnel. All times are milliseconds since the start of the device.
pub struct Node<'a> {
    tunnel: Tunnel<'a, SoftwareCrypto, REPLAY_WORDS>,
    clock: Clock,
    guard: Guard,
    mac1_key: [u8; 32],
    address: Ipv4Addr,
    service: u16,
    port: u16,
    keepalive: u64,

    /// Where the peer was last heard, or where its name points to.
    endpoint: Option<SocketAddrV4>,
    storage_failed: bool,
    had_session: bool,
    /// Initiations since the last completed handshake.
    attempts: u32,
    next_attempt: u64,
    /// When the session that this node started has to be replaced.
    rekey_at: Option<u64>,
    last_sent: u64,
    /// The first data that was sent since the peer was last heard.
    unanswered: Option<u64>,
    /// When data from the peer has to be acknowledged with a keepalive.
    owed: Option<u64>,
}

impl<'a> Node<'a> {
    /// `service` is the TCP port that is reachable through the tunnel. `None` if
    /// the key of the peer is unusable or belongs to this node.
    pub fn new(
        storage: &'a mut Storage<'a>,
        config: &Config,
        private: &[u8; 32],
        clock: Clock,
        service: u16,
    ) -> Option<Self> {
        if public_key(private) == config.peer {
            return None;
        }
        let mac1_key = derive_mac1_key(&mut SoftwareCrypto, &public_key(private));
        let private = SecretKey::from_bytes(*private);
        let allowed = &mut storage.allowed[..config.allowed().len()];
        allowed.copy_from_slice(config.allowed());
        let peer = Peer::new(
            &mut SoftwareCrypto,
            &private,
            PeerConfig {
                public_key: PublicKey(config.peer),
                preshared_key: Some(config.preshared_key.clone()),
                allowed_ips: ManagedSlice::Borrowed(allowed),
                persistent_keepalive: None, // see poll()
            },
        )
        .ok()?;
        let peers = core::slice::from_mut(storage.peer.insert(peer));
        Some(Self {
            tunnel: Tunnel::new(SoftwareCrypto, private, ManagedSlice::Borrowed(peers)),
            clock,
            guard: Guard::default(),
            mac1_key,
            address: config.address,
            service,
            port: config.port,
            keepalive: u64::from(config.keepalive_s) * 1000,
            endpoint: None,
            storage_failed: false,
            had_session: false,
            attempts: 0,
            next_attempt: 0,
            rekey_at: None,
            last_sent: 0,
            unanswered: None,
            owed: None,
        })
    }

    fn active(&self, now: u64) -> bool {
        self.tunnel.peers()[0].has_active_session(Instant(now))
    }

    pub fn state(&self, now: u64) -> State {
        if self.active(now) {
            State::Connected
        } else if self.storage_failed {
            State::StorageFailed
        } else if self.had_session {
            State::Reconnecting
        } else {
            State::Connecting
        }
    }

    /// The current address of the peer.
    pub fn endpoint(&self) -> Option<SocketAddrV4> {
        self.endpoint
    }

    /// Runs the timers. Call it several times a second.
    pub fn poll(&mut self, now: u64, port: &mut impl Port) {
        let active = self.active(now);
        if !active && self.had_session && self.rekey_at.is_some() {
            // Expired keys serve no purpose. WireGuard keeps them for longer.
            self.tunnel.peers_mut()[0].zero_keys();
            (self.rekey_at, self.unanswered, self.owed) = (None, None, None);
        }
        let due = |since: Option<u64>, after: u64| since.is_some_and(|t| now >= t + after);
        let wanted = !active
            || due(self.rekey_at, 0)
            || due(self.unanswered, KEEPALIVE_TIMEOUT + REKEY_TIMEOUT);
        if wanted && now >= self.next_attempt {
            self.initiate(now, active, port);
        }
        if active && (due(self.owed, 0) || due(Some(self.last_sent), self.keepalive)) {
            let mut buffer = [0; TRANSPORT_OVERHEAD];
            self.encrypt(&mut buffer, 0, now, port);
        }
    }

    fn initiate(&mut self, now: u64, active: bool, port: &mut impl Port) {
        // The current address is kept while a session is only renewed.
        let look_up =
            self.attempts.is_multiple_of(ATTEMPTS_PER_ADDRESS) && (!active || self.attempts > 0);
        if (look_up || self.endpoint.is_none())
            && let Some(address) = port.resolve()
        {
            self.endpoint = Some(SocketAddrV4::new(address, self.port));
        }
        let pause = if self.attempts < FAST_ATTEMPTS {
            REKEY_TIMEOUT
        } else {
            SLOW_RETRY
        };
        let mut jitter = [0; 4];
        port.random(&mut jitter);
        self.next_attempt = now + pause + u64::from(u32::from_le_bytes(jitter) & JITTER_MASK);
        self.attempts = self.attempts.saturating_add(1);

        let Some(endpoint) = self.endpoint else {
            return;
        };
        if let Some(limit) = self.clock.reservation(now) {
            self.storage_failed = !port.reserve(limit);
            if self.storage_failed {
                return;
            }
            self.clock.reserved(limit);
        }
        let Some(stamp) = self.clock.next(now) else {
            return;
        };
        let mut out = [0; HANDSHAKE_INIT_SIZE];
        if self
            .tunnel
            .initiate_handshake(0, Instant(now), stamp, &mut Rng(port), &mut out)
            .is_ok()
        {
            port.send(endpoint, &out);
        }
    }

    /// Encrypts the packet of `len` bytes that starts at [`HEADROOM`], and sends it.
    /// A packet is dropped while there is no session.
    pub fn outgoing(&mut self, buffer: &mut [u8], len: usize, now: u64, port: &mut impl Port) {
        let end = HEADROOM.saturating_add(len);
        if len <= MTU
            && let Some(packet) = buffer.get(HEADROOM..end)
            && filter::outbound(packet, self.address)
        {
            self.encrypt(buffer, len, now, port);
        }
    }

    fn encrypt(&mut self, buffer: &mut [u8], len: usize, now: u64, port: &mut impl Port) {
        let Some(endpoint) = self.endpoint else {
            return;
        };
        let result = if len == 0 {
            self.tunnel.encapsulate_keepalive(0, buffer, Instant(now))
        } else {
            self.tunnel.encapsulate_in_place(buffer, len, Instant(now))
        };
        if let Ok(EncapResult::SendPacket { len: size, .. }) = result {
            port.send(endpoint, &buffer[..size]);
            self.last_sent = now;
            self.owed = None;
            if len > 0 {
                self.unanswered.get_or_insert(now);
            }
        }
    }

    /// Processes a UDP datagram, which is decrypted in place.
    pub fn incoming(
        &mut self,
        datagram: &mut [u8],
        from: SocketAddrV4,
        now: u64,
        port: &mut impl Port,
    ) {
        let kind = datagram.first().copied().unwrap_or(0);
        if kind == TYPE_INITIATION || kind == TYPE_RESPONSE {
            // Only a sender that knows the public key of the node may use up its
            // limits.
            if !self.has_mac1(datagram) {
                return;
            }
            match self.guard.admit(now, self.endpoint == Some(from)) {
                Verdict::Normal => self.tunnel.set_under_load(false),
                Verdict::DemandCookie => self.tunnel.set_under_load(true),
                Verdict::Drop => return,
            }
        }
        let mut source = [0; 6];
        source[..4].copy_from_slice(&from.ip().octets());
        source[4..].copy_from_slice(&from.port().to_be_bytes());
        let mut reply = [0; HANDSHAKE_RESP_SIZE];
        let result = self.tunnel.decapsulate_in_place(
            datagram,
            &source,
            Instant(now),
            &mut Rng(port),
            &mut reply,
        );
        match result {
            Ok(DecapResult::SendReply { peer_idx, len }) => {
                // The address in an initiation is not taken over: a recorded one
                // could be replayed after a restart of the node.
                if kind == TYPE_RESPONSE && peer_idx.is_some() {
                    self.heard(from);
                    self.had_session = true;
                    self.attempts = 0;
                    self.rekey_at = Some(now + REKEY_AFTER_TIME);
                    self.last_sent = now;
                    self.owed = None;
                }
                port.send(from, &reply[..len]);
                reply.zeroize();
            }
            Ok(DecapResult::Keepalive { .. }) => self.received(from, now),
            Ok(DecapResult::InnerPacket { offset, len, .. }) => {
                self.received(from, now);
                self.owed.get_or_insert(now + KEEPALIVE_TIMEOUT);
                let packet = &datagram[offset..offset + len];
                if filter::inbound(packet, self.address, self.service) {
                    port.deliver(packet);
                }
            }
            Ok(DecapResult::Done) | Err(_) => {}
        }
    }

    fn has_mac1(&self, datagram: &[u8]) -> bool {
        // MAC1 and MAC2 end both kinds of handshake message.
        datagram
            .split_last_chunk::<32>()
            .and_then(|(signed, macs)| Some((signed, macs.first_chunk::<16>()?)))
            .is_some_and(|(signed, mac1)| {
                verify_mac1(&mut SoftwareCrypto, &self.mac1_key, signed, mac1)
            })
    }

    /// An authenticated message that cannot be a replay came from this address.
    fn heard(&mut self, from: SocketAddrV4) {
        self.endpoint = Some(from);
        self.unanswered = None;
    }

    fn received(&mut self, from: SocketAddrV4, now: u64) {
        self.heard(from);
        if self.rekey_at.is_none() {
            // The peer started this session. It also renews it. This is a fallback.
            self.had_session = true;
            self.rekey_at = Some(now + REKEY_AFTER_TIME + 2 * REKEY_TIMEOUT);
        }
    }
}
