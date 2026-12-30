use blake2::{
    Blake2s256, Blake2sMac, Digest,
    digest::{KeyInit, Mac, consts::U16},
};
use pq_handshake::*;

const TIMESTAMP: [u8; 12] = [0x40, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8];
const PSK: [u8; 32] = [0x55; 32];

struct Pair {
    alice: Identity,
    bob: Identity,
    to_bob: Peer,
    to_alice: Peer,
    initiator: Initiator,
    responder: Responder,
    initiation: [u8; INITIATION_LEN],
}

fn identity(seed: u8) -> Identity {
    let mut identity = Identity::default();
    identity.init(&[seed; 32]);
    identity
}

fn peer(own: &Identity, public: &[u8; 32], psk: &[u8; 32]) -> Peer {
    let mut peer = Peer::default();
    peer.init(own, public, psk).unwrap();
    peer
}

/// Alice has created an initiation for Bob.
fn pair_with(retry: bool, alice_psk: &[u8; 32], bob_psk: &[u8; 32]) -> Pair {
    let (alice, bob) = (identity(1), identity(2));
    let mut pair = Pair {
        to_bob: peer(&alice, bob.public(), alice_psk),
        to_alice: peer(&bob, alice.public(), bob_psk),
        alice,
        bob,
        initiator: Initiator::default(),
        responder: Responder::default(),
        initiation: [0; INITIATION_LEN],
    };
    let mut random = [3; INITIATION_RANDOM_LEN];
    pair.initiator
        .start(
            &pair.alice,
            &pair.to_bob,
            0x1122_3344,
            &TIMESTAMP,
            retry,
            &mut random,
            &mut pair.initiation,
        )
        .unwrap();
    assert_eq!(random, [0; INITIATION_RANDOM_LEN]);
    pair
}

fn pair() -> Pair {
    pair_with(false, &PSK, &PSK)
}

impl Pair {
    fn accept(&mut self, message: &[u8]) -> Result<[u8; 12], Error> {
        let public = self.responder.receive(&self.bob, message)?;
        assert_eq!(&public, self.alice.public());
        self.responder.authenticate(&self.to_alice)
    }

    fn respond(&mut self) -> ([u8; RESPONSE_LEN], Session) {
        let (mut response, mut session) = ([0; RESPONSE_LEN], Session::default());
        let mut random = [4; RESPONSE_RANDOM_LEN];
        self.responder
            .respond(0x5566_7788, &mut random, &mut response, &mut session)
            .unwrap();
        assert_eq!(random, [0; RESPONSE_RANDOM_LEN]);
        (response, session)
    }

    fn finish(&mut self, message: &[u8]) -> Result<Session, Error> {
        let mut session = Session::default();
        self.initiator
            .finish(&self.alice, message, &mut session)
            .map(|()| session)
    }
}

/// Anyone who knows the receiver's public key can do this.
fn fix_mac1(message: &mut [u8], receiver: &[u8; 32]) {
    let key = Blake2s256::new()
        .chain_update(b"mac1----")
        .chain_update(receiver)
        .finalize();
    let end = message.len() - 32;
    let mut mac = <Blake2sMac<U16> as KeyInit>::new_from_slice(&key).unwrap();
    Mac::update(&mut mac, &message[..end]);
    message[end..end + 16].copy_from_slice(&mac.finalize().into_bytes());
}

#[test]
fn both_sides_agree() {
    for retry in [false, true] {
        let mut pair = pair_with(retry, &PSK, &PSK);
        let message = pair.initiation;
        let header = inspect(&message).unwrap();
        assert_eq!(header.kind, Kind::Initiation);
        assert_eq!((header.retry, header.sender), (retry, 0x1122_3344));
        assert_eq!(&message[1..4], &[0, 0, if retry { 0x80 } else { 0 }]);

        assert_eq!(pair.accept(&message), Ok(TIMESTAMP));
        let (response, bob) = pair.respond();
        let header = inspect(&response).unwrap();
        assert_eq!(header.kind, Kind::Response);
        assert_eq!(header.retry, retry);
        assert_eq!((header.sender, header.receiver), (0x5566_7788, 0x1122_3344));

        let alice = pair.finish(&response).unwrap();
        assert_eq!(alice.send_key, bob.receive_key);
        assert_eq!(alice.receive_key, bob.send_key);
        assert_ne!(alice.send_key, alice.receive_key);
        assert_eq!(
            (alice.local_index, alice.remote_index),
            (0x1122_3344, 0x5566_7788)
        );
        assert_eq!(
            (bob.local_index, bob.remote_index),
            (0x5566_7788, 0x1122_3344)
        );

        // Neither side can derive a second session from the same messages.
        assert_eq!(pair.finish(&response).err(), Some(Error::State));
        let mut session = Session::default();
        assert_eq!(
            pair.responder
                .respond(1, &mut [1; 64], &mut [0; RESPONSE_LEN], &mut session),
            Err(Error::State)
        );
    }
}

#[test]
fn tampering_without_a_new_mac1_is_caught_by_mac1() {
    let mut pair = pair();
    let message = pair.initiation;
    pair.accept(&message).unwrap();
    let (response, _) = pair.respond();
    for i in 4..INITIATION_LEN - 16 {
        let mut changed = message;
        changed[i] ^= 1;
        assert_eq!(pair.accept(&changed), Err(Error::Mac1), "byte {i}");
    }
    for i in 4..RESPONSE_LEN - 16 {
        let mut changed = response;
        changed[i] ^= 1;
        assert_eq!(pair.finish(&changed).err(), Some(Error::Mac1), "byte {i}");
    }
    pair.finish(&response).unwrap();
}

/// Every byte of every field, with a MAC1 that matches the changed message.
#[test]
fn tampering_with_a_new_mac1_is_caught_by_the_handshake() {
    let mut pair = pair();
    let message = pair.initiation;
    pair.accept(&message).unwrap();
    let (response, _) = pair.respond();

    for i in 0..INITIATION_LEN - 32 {
        let mut changed = message;
        changed[i] ^= 1;
        fix_mac1(&mut changed, pair.bob.public());
        let result = pair.accept(&changed);
        match i {
            // Only a flip of the retry bit itself would be accepted. It is a
            // routing hint and, like in wireguard-go, not authenticated.
            0..4 => assert_eq!(result, Err(Error::Type), "byte {i}"),
            // Like in WireGuard, the sender index is not authenticated. A
            // changed index only makes the handshake fail later.
            4..8 => assert_eq!(result, Ok(TIMESTAMP), "byte {i}"),
            _ => assert_eq!(result, Err(Error::Authentication), "byte {i}"),
        }
    }
    for i in 0..RESPONSE_LEN - 32 {
        if (4..8).contains(&i) {
            continue; // sender index, as above
        }
        let mut changed = response;
        changed[i] ^= 1;
        fix_mac1(&mut changed, pair.alice.public());
        let expected = match i {
            0..4 => Error::Type,
            8..12 => Error::Index,
            _ => Error::Authentication,
        };
        assert_eq!(pair.finish(&changed).err(), Some(expected), "byte {i}");
    }
    // None of the forgeries cancelled the handshake.
    pair.finish(&response).unwrap();
}

#[test]
fn classical_messages_are_refused() {
    let mut pair = pair();
    for kind in [1, 2] {
        for retry in [0, 0x80] {
            let mut message = [0; 148];
            (message[0], message[3]) = (kind, retry);
            let message = &message[..if kind == 1 { 148 } else { 92 }];
            assert_eq!(inspect(message), Err(Error::Classical));
            assert_eq!(pair.accept(message), Err(Error::Classical));
            assert_eq!(pair.finish(message).err(), Some(Error::Classical));
        }
    }
}

#[test]
fn wrong_lengths_and_types_are_refused() {
    let mut pair = pair();
    let message = pair.initiation;
    pair.accept(&message).unwrap();
    let (response, _) = pair.respond();
    for len in (0..INITIATION_LEN).filter(|len| *len != 148) {
        assert_eq!(pair.accept(&message[..len]), Err(Error::Length), "{len}");
    }
    for len in (0..RESPONSE_LEN).filter(|len| *len != 92) {
        assert_eq!(pair.finish(&response[..len]).err(), Some(Error::Length));
    }
    let mut long = message.to_vec();
    long.push(0);
    assert_eq!(pair.accept(&long), Err(Error::Length));
    assert_eq!(pair.accept(&response), Err(Error::Type));
    assert_eq!(pair.finish(&message).err(), Some(Error::Type));
    for kind in [0, 3, 4, 5] {
        long[0] = kind;
        assert_eq!(inspect(&long), Err(Error::Type));
    }
}

#[test]
fn wrong_static_keys() {
    let mut pair = pair();
    let mut message = pair.initiation;
    let carol = identity(9);

    // Meant for Bob, received by Carol.
    let mut responder = Responder::default();
    assert_eq!(responder.receive(&carol, &message), Err(Error::Mac1));
    fix_mac1(&mut message, carol.public());
    assert_eq!(
        responder.receive(&carol, &message),
        Err(Error::Authentication)
    );

    // Carol claims to be Alice: she knows only Alice's public key.
    let message = pair.initiation;
    let not_alice = peer(&pair.bob, carol.public(), &PSK);
    pair.responder.receive(&pair.bob, &message).unwrap();
    assert_eq!(pair.responder.authenticate(&not_alice), Err(Error::Peer));
    let forged_secret = peer(&carol, pair.alice.public(), &PSK);
    pair.responder.receive(&pair.bob, &message).unwrap();
    assert_eq!(
        pair.responder.authenticate(&forged_secret),
        Err(Error::Authentication)
    );
    // The error cleared the state.
    assert_eq!(
        pair.responder.authenticate(&pair.to_alice),
        Err(Error::State)
    );

    // The response is read with the wrong private key.
    pair.accept(&message).unwrap();
    let (mut response, _) = pair.respond();
    let mut session = Session::default();
    assert_eq!(
        pair.initiator.finish(&carol, &response, &mut session),
        Err(Error::Mac1)
    );
    fix_mac1(&mut response, carol.public());
    assert_eq!(
        pair.initiator.finish(&carol, &response, &mut session),
        Err(Error::Authentication)
    );
}

#[test]
fn wrong_psk() {
    let mut pair = pair_with(false, &PSK, &[0; 32]);
    let message = pair.initiation;
    pair.accept(&message).unwrap(); // the PSK is mixed in with the response
    let (response, _) = pair.respond();
    assert_eq!(pair.finish(&response).err(), Some(Error::Authentication));
}

#[test]
fn a_response_to_another_handshake_is_refused() {
    let mut pair = pair();
    let message = pair.initiation;
    pair.accept(&message).unwrap();
    let (response, _) = pair.respond();
    let mut start = |random: u8| {
        pair.initiator.start(
            &pair.alice,
            &pair.to_bob,
            0x1122_3344,
            &TIMESTAMP,
            false,
            &mut [random; INITIATION_RANDOM_LEN],
            &mut [0; INITIATION_LEN],
        )
    };
    start(8).unwrap();
    assert_eq!(pair.finish(&response).err(), Some(Error::Authentication));
}

#[test]
fn low_order_points_are_refused() {
    let mut pair = pair();
    let mut one = [0; 32];
    one[0] = 1;
    for point in [[0; 32], one] {
        assert_eq!(
            Peer::default().init(&pair.alice, &point, &PSK),
            Err(Error::InvalidKey)
        );
        let mut message = pair.initiation;
        message[8..40].copy_from_slice(&point);
        fix_mac1(&mut message, pair.bob.public());
        assert_eq!(pair.accept(&message), Err(Error::InvalidKey));
    }
}

#[test]
fn calls_out_of_order_and_empty_randomness() {
    let mut pair = pair();
    let message = pair.initiation;
    let (mut response, mut session) = ([0; RESPONSE_LEN], Session::default());
    assert_eq!(
        pair.responder.authenticate(&pair.to_alice),
        Err(Error::State)
    );

    // Responding to a sender that is not authenticated.
    pair.responder.receive(&pair.bob, &message).unwrap();
    assert_eq!(
        pair.responder
            .respond(1, &mut [1; 64], &mut response, &mut session),
        Err(Error::State)
    );
    pair.accept(&message).unwrap();
    assert_eq!(
        pair.responder
            .respond(1, &mut [0; 64], &mut response, &mut session),
        Err(Error::Random)
    );
    assert_eq!(response, [0; RESPONSE_LEN]);

    let mut unsent = [0xff; INITIATION_LEN];
    assert_eq!(
        pair.initiator.start(
            &pair.alice,
            &pair.to_bob,
            1,
            &TIMESTAMP,
            false,
            &mut [0; INITIATION_RANDOM_LEN],
            &mut unsent,
        ),
        Err(Error::Random)
    );
    assert_eq!(unsent, [0; INITIATION_LEN]);
}

#[test]
fn mac2() {
    let pair = pair();
    let mut message = pair.initiation;
    let cookie = [6; 16];
    assert_eq!(verify_mac2(&message, &cookie), Ok(false));
    write_mac2(&mut message, &cookie).unwrap();
    assert_eq!(verify_mac2(&message, &cookie), Ok(true));
    assert_eq!(verify_mac2(&message, &[7; 16]), Ok(false));
    message[INITIATION_LEN - 1] ^= 1;
    assert_eq!(verify_mac2(&message, &cookie), Ok(false));
}

/// Both roles against messages and keys recorded from wireguard-go.
#[test]
fn recorded_wireguard_go_handshakes() {
    let text = include_str!("wireguard_go.txt");
    let get = |name: &str| -> Vec<u8> {
        let hex = text
            .lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
            .unwrap();
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect()
    };
    fn fixed<const N: usize>(bytes: Vec<u8>) -> [u8; N] {
        bytes.try_into().unwrap()
    }
    let mut own = Identity::default();
    own.init(&fixed(get("rust_private")));
    let go = peer(&own, &fixed(get("go_public")), &fixed(get("psk")));

    let (mut initiator, mut session) = (Initiator::default(), Session::default());
    let mut message = [0; INITIATION_LEN];
    initiator
        .start(
            &own,
            &go,
            1,
            &fixed(get("timestamp")),
            false,
            &mut fixed(get("initiation_random")),
            &mut message,
        )
        .unwrap();
    assert_eq!(message[..], get("rust_initiation"));
    initiator
        .finish(&own, &get("go_response"), &mut session)
        .unwrap();
    assert_eq!(session.send_key[..], get("rust_initiator_send"));
    assert_eq!(session.receive_key[..], get("rust_initiator_receive"));

    let mut responder = Responder::default();
    let public = responder.receive(&own, &get("go_initiation")).unwrap();
    assert_eq!(public[..], get("go_public"));
    responder.authenticate(&go).unwrap();
    let mut message = [0; RESPONSE_LEN];
    responder
        .respond(
            2,
            &mut fixed(get("response_random")),
            &mut message,
            &mut session,
        )
        .unwrap();
    assert_eq!(message[..], get("rust_response"));
    assert_eq!(session.send_key[..], get("rust_responder_send"));
    assert_eq!(session.receive_key[..], get("rust_responder_receive"));
}
