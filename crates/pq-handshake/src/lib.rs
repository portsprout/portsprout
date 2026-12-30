//! Tailscale's hybrid post-quantum WireGuard handshake,
//! `Noise_IKhfs+psk2_25519+MLKEM768_ChaChaPoly_BLAKE2s`.
//!
//! Only the hybrid handshake exists here. Messages with the size of a classical
//! WireGuard handshake are refused with [`Error::Classical`].
//!
//! The caller supplies randomness and the TAI64N timestamp, allocates indices,
//! rejects replayed timestamps and limits the rate of incoming initiations.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

// The stack sizes in the C header, and the wipes below, are for one Keccak
// state at a time. Four at a time need 3 KB more.
#[cfg(all(target_arch = "riscv32", not(mlkem_native_serial_fips202)))]
compile_error!("build with RUSTFLAGS=\"--cfg mlkem_native_serial_fips202\"");

mod crypto;
pub mod ffi;

use crypto::{Secret, kem};
use zeroize::{Zeroize, Zeroizing};

pub const INITIATION_LEN: usize = 1348;
pub const RESPONSE_LEN: usize = 1196;
pub const COOKIE_REPLY_LEN: usize = 64;
/// X25519 private key followed by the ML-KEM seed `d || z`.
pub const INITIATION_RANDOM_LEN: usize = 32 + kem::SEED;
/// X25519 private key followed by the ML-KEM message `m`.
pub const RESPONSE_RANDOM_LEN: usize = 64;

const CLASSICAL_INITIATION_LEN: usize = 148;
const CLASSICAL_RESPONSE_LEN: usize = 92;

const CONSTRUCTION: &[u8] = b"Noise_IKhfs+psk2_25519+MLKEM768_ChaChaPoly_BLAKE2s";
const IDENTIFIER: &[u8] = b"WireGuard v1 zx2c4 Jason@zx2c4.com";

const TYPE_INITIATION: u32 = 1;
const TYPE_RESPONSE: u32 = 2;
const TYPE_COOKIE_REPLY: u32 = 3;
/// Tailscale marks retried handshakes in the top bit of the type field. MAC1
/// covers it, but anyone who knows the receiver's public key can compute MAC1.
const RETRY: u32 = 1 << 31;

const MAC1: usize = 32; // distance from the end of a handshake message
const MAC2: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(i32)]
pub enum Error {
    /// A null or misaligned pointer reached the C interface.
    Argument = -1,
    Length = -2,
    /// The message has the size of a classical handshake. Never fall back.
    Classical = -3,
    /// The type field does not match the message.
    Type = -4,
    Mac1 = -5,
    /// Decryption failed: tampering, or the wrong static key or PSK.
    Authentication = -6,
    /// A low-order X25519 point or an ML-KEM key outside its valid range.
    InvalidKey = -7,
    /// The call is out of order, or the handshake is already complete.
    State = -8,
    /// The response is addressed to another index.
    Index = -9,
    /// The peer is not the one that sent the initiation.
    Peer = -10,
    /// The random buffer is all zero, as it is after use.
    Random = -11,
}

fn le32(bytes: &[u8]) -> u32 {
    u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn array<const N: usize>(bytes: &[u8], offset: usize) -> &[u8; N] {
    bytes[offset..].first_chunk().expect("offsets are constant")
}

fn array_mut<const N: usize>(bytes: &mut [u8], offset: usize) -> &mut [u8; N] {
    bytes[offset..]
        .first_chunk_mut()
        .expect("offsets are constant")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Kind {
    Initiation = 1,
    Response = 2,
}

/// Unauthenticated header fields, used to find the right handshake.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub kind: Kind,
    pub retry: bool,
    pub sender: u32,
    /// Zero in an initiation.
    pub receiver: u32,
}

/// Checks type and size. Nothing is authenticated.
pub fn inspect(message: &[u8]) -> Result<Header, Error> {
    if message.len() < 12 {
        return Err(Error::Length);
    }
    let field = le32(message);
    let (kind, hybrid, classical) = match field & !RETRY {
        TYPE_INITIATION => (Kind::Initiation, INITIATION_LEN, CLASSICAL_INITIATION_LEN),
        TYPE_RESPONSE => (Kind::Response, RESPONSE_LEN, CLASSICAL_RESPONSE_LEN),
        _ => return Err(Error::Type),
    };
    if message.len() == classical {
        return Err(Error::Classical);
    }
    if message.len() != hybrid {
        return Err(Error::Length);
    }
    Ok(Header {
        kind,
        retry: field & RETRY != 0,
        sender: le32(&message[4..]),
        receiver: match kind {
            Kind::Initiation => 0,
            Kind::Response => le32(&message[8..]),
        },
    })
}

fn accept(message: &[u8], kind: Kind, public: &[u8; 32]) -> Result<Header, Error> {
    let header = inspect(message)?;
    if header.kind != kind {
        return Err(Error::Type);
    }
    let (covered, macs) = message.split_at(message.len() - MAC1);
    let key = crypto::hash(b"mac1----", public);
    if !crypto::mac_matches(&key, covered, &macs[..16]) {
        return Err(Error::Mac1);
    }
    Ok(header)
}

/// Writes MAC1 and leaves MAC2 zero.
fn finish_message(message: &mut [u8], receiver: &[u8; 32]) {
    let (covered, macs) = message.split_at_mut(message.len() - MAC1);
    let key = crypto::hash(b"mac1----", receiver);
    macs[..16].copy_from_slice(&crypto::mac(&key, covered));
    macs[16..].fill(0);
}

/// Decrypts a cookie reply. `mac1` is MAC1 of the last handshake message sent
/// to this peer. The cookie is valid for 120 seconds.
pub fn open_cookie_reply(peer: &Peer, mac1: &[u8; 16], reply: &[u8]) -> Result<[u8; 16], Error> {
    if reply.len() != COOKIE_REPLY_LEN {
        return Err(Error::Length);
    }
    if le32(reply) != TYPE_COOKIE_REPLY {
        return Err(Error::Type);
    }
    let key = crypto::hash(b"cookie--", &peer.public);
    crypto::open_extended(&key, array(reply, 8), mac1, array(reply, 32))
}

/// Fills in MAC2 of a finished handshake message.
pub fn write_mac2(message: &mut [u8], cookie: &[u8; 16]) -> Result<(), Error> {
    inspect(message)?;
    let (covered, mac2) = message.split_at_mut(message.len() - MAC2);
    mac2.copy_from_slice(&crypto::mac(cookie, covered));
    Ok(())
}

/// Checks MAC2 against the cookie that the caller issued to the sender's address.
pub fn verify_mac2(message: &[u8], cookie: &[u8; 16]) -> Result<bool, Error> {
    inspect(message)?;
    let (covered, mac2) = message.split_at(message.len() - MAC2);
    Ok(crypto::mac_matches(cookie, covered, mac2))
}

/// This device's static X25519 key pair.
#[derive(Default)]
#[repr(C)]
pub struct Identity {
    private: [u8; 32],
    public: [u8; 32],
}

impl Identity {
    /// Sets the key pair in place, so that no copy is left on the stack.
    pub fn init(&mut self, private: &[u8; 32]) {
        self.private = *private;
        self.public = crypto::public_key(private);
        crypto::wipe_stack::<{ crypto::KEY_STACK }>();
    }

    pub fn public(&self) -> &[u8; 32] {
        &self.public
    }
}

/// A remote peer and the precomputed static-static secret.
#[derive(Default)]
#[repr(C)]
pub struct Peer {
    public: [u8; 32],
    psk: [u8; 32],
    static_static: [u8; 32],
}

impl Peer {
    /// Use an all-zero `psk` when there is none. Fails for low-order points.
    pub fn init(
        &mut self,
        identity: &Identity,
        public: &[u8; 32],
        psk: &[u8; 32],
    ) -> Result<(), Error> {
        let result = self.init_inner(identity, public, psk);
        crypto::wipe_stack::<{ crypto::KEY_STACK }>();
        result
    }

    #[inline(never)]
    fn init_inner(
        &mut self,
        identity: &Identity,
        public: &[u8; 32],
        psk: &[u8; 32],
    ) -> Result<(), Error> {
        self.static_static = *crypto::dh(&identity.private, public)?.as_bytes();
        self.public = *public;
        self.psk = *psk;
        Ok(())
    }
}

/// Transport keys of a completed handshake.
#[derive(Default)]
#[repr(C)]
pub struct Session {
    pub send_key: [u8; 32],
    pub receive_key: [u8; 32],
    pub local_index: u32,
    pub remote_index: u32,
}

#[derive(Default)]
#[repr(C)]
struct Symmetric {
    chain: [u8; 32],
    hash: [u8; 32],
}

impl Symmetric {
    fn new(responder: &[u8; 32]) -> Self {
        let chain = crypto::hash(CONSTRUCTION, &[]);
        let hash = crypto::hash(&crypto::hash(&chain, IDENTIFIER), responder);
        Self { chain, hash }
    }

    fn mix_hash(&mut self, data: &[u8]) {
        self.hash = crypto::hash(&self.hash, data);
    }

    fn mix_key(&mut self, input: &[u8]) {
        let mut output = Zeroizing::new([[0; 32]; 1]);
        crypto::kdf(&self.chain, input, &mut output);
        self.chain = output[0];
    }

    fn mix_key_and_derive(&mut self, input: &[u8]) -> Secret {
        let mut output = Zeroizing::new([[0; 32]; 2]);
        crypto::kdf(&self.chain, input, &mut output);
        self.chain = output[0];
        Zeroizing::new(output[1])
    }

    fn mix_psk(&mut self, psk: &[u8; 32]) -> Secret {
        let mut output = Zeroizing::new([[0; 32]; 3]);
        crypto::kdf(&self.chain, psk, &mut output);
        self.chain = output[0];
        self.mix_hash(&output[1]);
        Zeroizing::new(output[2])
    }

    fn seal(&mut self, key: &Secret, counter: u8, buffer: &mut [u8]) {
        crypto::seal(key, counter, &self.hash, buffer);
        self.mix_hash(buffer);
    }

    fn open(
        &mut self,
        key: &Secret,
        counter: u8,
        sealed: &[u8],
        output: &mut [u8],
    ) -> Result<(), Error> {
        crypto::open(key, counter, &self.hash, sealed, output)?;
        self.mix_hash(sealed);
        Ok(())
    }

    /// The initiator sends with the first key and the responder with the second.
    fn split(&self) -> Zeroizing<[[u8; 32]; 2]> {
        let mut output = Zeroizing::new([[0; 32]; 2]);
        crypto::kdf(&self.chain, &[], &mut output);
        output
    }
}

fn check_random(random: &[u8]) -> Result<(), Error> {
    if random.iter().fold(0, |all, byte| all | byte) == 0 {
        return Err(Error::Random);
    }
    Ok(())
}

/// An initiation in progress. Holds the ML-KEM seed rather than the expanded
/// key, which saves about 3 KiB and costs one more key generation in `finish`.
#[repr(C)]
pub struct Initiator {
    symmetric: Symmetric,
    psk: [u8; 32],
    ephemeral: [u8; 32],
    kem_seed: [u8; kem::SEED],
    local_index: u32,
    waiting: u32,
}

impl Default for Initiator {
    fn default() -> Self {
        Self {
            symmetric: Symmetric::default(),
            psk: [0; 32],
            ephemeral: [0; 32],
            kem_seed: [0; kem::SEED],
            local_index: 0,
            waiting: 0,
        }
    }
}

impl Initiator {
    /// Creates an initiation. Replaces any earlier handshake in `self`.
    ///
    /// `timestamp` is TAI64N and must be greater than in every earlier
    /// initiation to this peer, also after a restart.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        identity: &Identity,
        peer: &Peer,
        local_index: u32,
        timestamp: &[u8; 12],
        retry: bool,
        random: &mut [u8; INITIATION_RANDOM_LEN],
        message: &mut [u8; INITIATION_LEN],
    ) -> Result<(), Error> {
        self.clear();
        let result = check_random(random).and_then(|()| {
            self.start_inner(
                identity,
                peer,
                local_index,
                timestamp,
                retry,
                random,
                message,
            )
        });
        random.zeroize();
        if result.is_err() {
            self.clear();
            message.fill(0);
        }
        crypto::wipe_stack::<{ crypto::START_STACK }>();
        result
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn start_inner(
        &mut self,
        identity: &Identity,
        peer: &Peer,
        local_index: u32,
        timestamp: &[u8; 12],
        retry: bool,
        random: &[u8; INITIATION_RANDOM_LEN],
        message: &mut [u8; INITIATION_LEN],
    ) -> Result<(), Error> {
        self.ephemeral = *array(random, 0);
        self.kem_seed = *array(random, 32);
        self.symmetric = Symmetric::new(&peer.public);
        let symmetric = &mut self.symmetric;

        let kind = TYPE_INITIATION | if retry { RETRY } else { 0 };
        message[..4].copy_from_slice(&kind.to_le_bytes());
        message[4..8].copy_from_slice(&local_index.to_le_bytes());

        let public = crypto::public_key(&self.ephemeral);
        message[8..40].copy_from_slice(&public);
        symmetric.mix_key(&public);
        symmetric.mix_hash(&public);

        let shared = crypto::dh(&self.ephemeral, &peer.public)?;
        let key = symmetric.mix_key_and_derive(shared.as_bytes());

        kem::write_public_key(&self.kem_seed, array_mut(message, 40));
        symmetric.seal(&key, 0, &mut message[40..1240]);

        message[1240..1272].copy_from_slice(&identity.public);
        symmetric.seal(&key, 1, &mut message[1240..1288]);

        let key = symmetric.mix_key_and_derive(&peer.static_static);
        message[1288..1300].copy_from_slice(timestamp);
        symmetric.seal(&key, 0, &mut message[1288..1316]);

        finish_message(message, &peer.public);
        self.psk = peer.psk;
        self.local_index = local_index;
        self.waiting = 1;
        Ok(())
    }

    /// Consumes the response. A rejected message leaves the handshake waiting,
    /// so that forged packets cannot cancel it. Success clears it.
    pub fn finish(
        &mut self,
        identity: &Identity,
        message: &[u8],
        session: &mut Session,
    ) -> Result<(), Error> {
        let result = self.finish_inner(identity, message, session);
        if result.is_ok() {
            self.clear();
        }
        crypto::wipe_stack::<{ crypto::FINISH_STACK }>();
        result
    }

    #[inline(never)]
    fn finish_inner(
        &self,
        identity: &Identity,
        message: &[u8],
        session: &mut Session,
    ) -> Result<(), Error> {
        let header = accept(message, Kind::Response, &identity.public)?;
        if self.waiting != 1 {
            return Err(Error::State);
        }
        if header.receiver != self.local_index {
            return Err(Error::Index);
        }
        let mut symmetric = Symmetric {
            chain: self.symmetric.chain,
            hash: self.symmetric.hash,
        };

        let ephemeral = array(message, 12);
        symmetric.mix_hash(ephemeral);
        symmetric.mix_key(ephemeral);

        let shared = crypto::dh(&self.ephemeral, ephemeral)?;
        let key = symmetric.mix_key_and_derive(shared.as_bytes());

        let shared = self.open_kem(&mut symmetric, &key, &message[44..1148])?;
        symmetric.mix_key(&*shared);

        let shared = crypto::dh(&identity.private, ephemeral)?;
        symmetric.mix_key(shared.as_bytes());

        let key = symmetric.mix_psk(&self.psk);
        symmetric.open(&key, 0, &message[1148..1164], &mut [])?;

        let keys = symmetric.split();
        session.send_key = keys[0];
        session.receive_key = keys[1];
        session.local_index = self.local_index;
        session.remote_index = header.sender;
        Ok(())
    }

    /// Separate function, so that the ciphertext buffer leaves the stack early.
    #[inline(never)]
    fn open_kem(
        &self,
        symmetric: &mut Symmetric,
        key: &Secret,
        sealed: &[u8],
    ) -> Result<Secret, Error> {
        let mut ciphertext = [0; kem::CIPHERTEXT];
        symmetric.open(key, 0, sealed, &mut ciphertext)?;
        kem::decapsulate(&self.kem_seed, &ciphertext)
    }

    /// Wipes all key material.
    pub fn clear(&mut self) {
        self.symmetric.chain.zeroize();
        self.symmetric.hash.zeroize();
        self.psk.zeroize();
        self.ephemeral.zeroize();
        self.kem_seed.zeroize();
        self.local_index = 0;
        self.waiting = 0;
    }
}

const STAGE_RECEIVED: u32 = 1;
const STAGE_AUTHENTICATED: u32 = 2;

/// An incoming initiation, handled in three steps:
///
/// 1. [`receive`](Self::receive) identifies the sender.
/// 2. [`authenticate`](Self::authenticate) proves it and returns the timestamp.
/// 3. [`respond`](Self::respond), once the caller has accepted the timestamp.
///
/// Any error clears the state.
#[repr(C)]
pub struct Responder {
    symmetric: Symmetric,
    psk: [u8; 32],
    remote_static: [u8; 32],
    remote_ephemeral: [u8; 32],
    remote_kem: [u8; kem::PUBLIC],
    timestamp: [u8; 28],
    remote_index: u32,
    retry: u32,
    stage: u32,
}

impl Default for Responder {
    fn default() -> Self {
        Self {
            symmetric: Symmetric::default(),
            psk: [0; 32],
            remote_static: [0; 32],
            remote_ephemeral: [0; 32],
            remote_kem: [0; kem::PUBLIC],
            timestamp: [0; 28],
            remote_index: 0,
            retry: 0,
            stage: 0,
        }
    }
}

impl Responder {
    /// Decrypts the sender's static public key, which the caller uses to find
    /// the peer. The sender is not authenticated yet: anyone who knows this
    /// device's public key can get this far.
    pub fn receive(&mut self, identity: &Identity, message: &[u8]) -> Result<[u8; 32], Error> {
        self.clear();
        let result = self.receive_inner(identity, message);
        if result.is_err() {
            self.clear();
        }
        crypto::wipe_stack::<{ crypto::KEY_STACK }>();
        result.map(|()| self.remote_static)
    }

    #[inline(never)]
    fn receive_inner(&mut self, identity: &Identity, message: &[u8]) -> Result<(), Error> {
        let header = accept(message, Kind::Initiation, &identity.public)?;
        self.symmetric = Symmetric::new(&identity.public);
        let symmetric = &mut self.symmetric;

        self.remote_ephemeral = *array(message, 8);
        symmetric.mix_key(&self.remote_ephemeral);
        symmetric.mix_hash(&self.remote_ephemeral);

        let shared = crypto::dh(&identity.private, &self.remote_ephemeral)?;
        let key = symmetric.mix_key_and_derive(shared.as_bytes());
        symmetric.open(&key, 0, &message[40..1240], &mut self.remote_kem)?;
        symmetric.open(&key, 1, &message[1240..1288], &mut self.remote_static)?;

        self.timestamp = *array(message, 1288);
        self.remote_index = header.sender;
        self.retry = header.retry.into();
        self.stage = STAGE_RECEIVED;
        Ok(())
    }

    /// Proves that the sender holds the peer's static key and returns the
    /// timestamp. The caller must reject it unless it is greater than the last
    /// accepted timestamp from this peer.
    pub fn authenticate(&mut self, peer: &Peer) -> Result<[u8; 12], Error> {
        let mut timestamp = [0; 12];
        let result = self.authenticate_inner(peer, &mut timestamp);
        if result.is_err() {
            self.clear();
        }
        crypto::wipe_stack::<{ crypto::AUTHENTICATE_STACK }>();
        result.map(|()| timestamp)
    }

    #[inline(never)]
    fn authenticate_inner(&mut self, peer: &Peer, timestamp: &mut [u8; 12]) -> Result<(), Error> {
        if self.stage != STAGE_RECEIVED {
            return Err(Error::State);
        }
        // Both values are public keys.
        if self.remote_static != peer.public {
            return Err(Error::Peer);
        }
        let key = self.symmetric.mix_key_and_derive(&peer.static_static);
        self.symmetric.open(&key, 0, &self.timestamp, timestamp)?;
        kem::check_public_key(&self.remote_kem)?;
        self.psk = peer.psk;
        self.stage = STAGE_AUTHENTICATED;
        Ok(())
    }

    /// Creates the response and the transport keys. As in WireGuard, do not
    /// send data before a valid transport message has arrived.
    pub fn respond(
        &mut self,
        local_index: u32,
        random: &mut [u8; RESPONSE_RANDOM_LEN],
        message: &mut [u8; RESPONSE_LEN],
        session: &mut Session,
    ) -> Result<(), Error> {
        let result = check_random(random)
            .and_then(|()| self.respond_inner(local_index, random, message, session));
        random.zeroize();
        if result.is_err() {
            message.fill(0);
        }
        self.clear();
        crypto::wipe_stack::<{ crypto::RESPOND_STACK }>();
        result
    }

    #[inline(never)]
    fn respond_inner(
        &mut self,
        local_index: u32,
        random: &[u8; RESPONSE_RANDOM_LEN],
        message: &mut [u8; RESPONSE_LEN],
        session: &mut Session,
    ) -> Result<(), Error> {
        if self.stage != STAGE_AUTHENTICATED {
            return Err(Error::State);
        }
        let symmetric = &mut self.symmetric;
        let ephemeral = array(random, 0);

        // wireguard-go repeats the retry bit of the initiation in the response.
        let kind = TYPE_RESPONSE | if self.retry != 0 { RETRY } else { 0 };
        message[..4].copy_from_slice(&kind.to_le_bytes());
        message[4..8].copy_from_slice(&local_index.to_le_bytes());
        message[8..12].copy_from_slice(&self.remote_index.to_le_bytes());

        let public = crypto::public_key(ephemeral);
        message[12..44].copy_from_slice(&public);
        symmetric.mix_hash(&public);
        symmetric.mix_key(&public);

        let shared = crypto::dh(ephemeral, &self.remote_ephemeral)?;
        let key = symmetric.mix_key_and_derive(shared.as_bytes());

        let shared = kem::encapsulate(&self.remote_kem, array(random, 32), &mut message[44..1132])?;
        symmetric.seal(&key, 0, &mut message[44..1148]);
        symmetric.mix_key(&*shared);

        let shared = crypto::dh(ephemeral, &self.remote_static)?;
        symmetric.mix_key(shared.as_bytes());

        let key = symmetric.mix_psk(&self.psk);
        symmetric.seal(&key, 0, &mut message[1148..1164]);
        finish_message(message, &self.remote_static);

        let keys = symmetric.split();
        session.send_key = keys[1];
        session.receive_key = keys[0];
        session.local_index = local_index;
        session.remote_index = self.remote_index;
        Ok(())
    }

    /// Wipes all key material.
    pub fn clear(&mut self) {
        self.symmetric.chain.zeroize();
        self.symmetric.hash.zeroize();
        self.psk.zeroize();
        self.remote_static.zeroize();
        self.remote_ephemeral.zeroize();
        self.remote_kem.zeroize();
        self.timestamp.zeroize();
        self.remote_index = 0;
        self.retry = 0;
        self.stage = 0;
    }
}

macro_rules! wipe_on_drop {
    ($($name:ident { $($field:ident),+ })+) => {$(
        impl Drop for $name {
            fn drop(&mut self) {
                $(self.$field.zeroize();)+
            }
        }
    )+};
}

wipe_on_drop! {
    Identity { private }
    Peer { psk, static_static }
    Session { send_key, receive_key }
    Symmetric { chain, hash }
    Initiator { psk, ephemeral, kem_seed }
    Responder { psk }
}
