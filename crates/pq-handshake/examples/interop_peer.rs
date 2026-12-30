//! Test peer for `interop/pq_interop_test.go`. Reads one command per line and
//! answers with one line of hex fields, or `error <code>`. It uses the C
//! interface, so that the interoperability tests cover it as well.
//! Never use it with real keys.

use std::io::{BufRead, Write};

use chacha20poly1305::{ChaCha20Poly1305, KeyInit, Nonce, aead::AeadInOut};
use pq_handshake::{ffi::*, *};

fn decode(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn fixed<const N: usize>(text: &str) -> [u8; N] {
    decode(text).try_into().unwrap()
}

fn encode(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn check(code: i32) -> Result<(), i32> {
    if code == OK { Ok(()) } else { Err(code) }
}

#[derive(Default)]
struct State {
    identity: Identity,
    peer: Peer,
    initiator: Initiator,
    responder: Responder,
    session: Session,
}

impl State {
    fn session(&self) -> String {
        format!(
            "{} {} {} {}",
            encode(&self.session.send_key),
            encode(&self.session.receive_key),
            self.session.local_index,
            self.session.remote_index
        )
    }

    fn run(&mut self, fields: &[&str]) -> Result<String, i32> {
        match fields {
            // Private key, peer public key, PSK.
            ["keys", private, public, psk] => {
                let mut own = [0; 32];
                unsafe {
                    check(pqh_identity_init(
                        &mut self.identity,
                        &fixed(private),
                        &mut own,
                    ))?;
                    check(pqh_peer_init(
                        &mut self.peer,
                        &self.identity,
                        &fixed(public),
                        &fixed(psk),
                    ))?;
                }
                Ok(encode(&own))
            }
            ["start", index, timestamp, retry, random] => {
                let mut message = [0; INITIATION_LEN];
                check(unsafe {
                    pqh_initiator_start(
                        &mut self.initiator,
                        &self.identity,
                        &self.peer,
                        index.parse().unwrap(),
                        &fixed(timestamp),
                        retry.parse().unwrap(),
                        &mut fixed(random),
                        &mut message,
                    )
                })?;
                Ok(encode(&message))
            }
            ["finish", message] => {
                let message = decode(message);
                check(unsafe {
                    pqh_initiator_finish(
                        &mut self.initiator,
                        &self.identity,
                        message.as_ptr(),
                        message.len(),
                        &mut self.session,
                    )
                })?;
                Ok(self.session())
            }
            ["receive", message] => {
                let message = decode(message);
                let (mut public, mut timestamp) = ([0; 32], [0; 12]);
                unsafe {
                    check(pqh_responder_receive(
                        &mut self.responder,
                        &self.identity,
                        message.as_ptr(),
                        message.len(),
                        &mut public,
                    ))?;
                    check(pqh_responder_authenticate(
                        &mut self.responder,
                        &self.peer,
                        &mut timestamp,
                    ))?;
                }
                Ok(format!("{} {}", encode(&public), encode(&timestamp)))
            }
            ["respond", index, random] => {
                let mut message = [0; RESPONSE_LEN];
                check(unsafe {
                    pqh_responder_respond(
                        &mut self.responder,
                        index.parse().unwrap(),
                        &mut fixed(random),
                        &mut message,
                        &mut self.session,
                    )
                })?;
                Ok(format!("{} {}", encode(&message), self.session()))
            }
            // Transport messages. The C stack does this in the firmware.
            ["seal", counter, text] => {
                let counter: u64 = counter.parse().unwrap();
                let mut packet = 4u32.to_le_bytes().to_vec();
                packet.extend(self.session.remote_index.to_le_bytes());
                packet.extend(counter.to_le_bytes());
                let mut text = decode(text);
                let tag = ChaCha20Poly1305::new((&self.session.send_key).into())
                    .encrypt_inout_detached(&nonce(counter), &[], text.as_mut_slice().into())
                    .unwrap();
                packet.extend(text);
                packet.extend(tag);
                Ok(encode(&packet))
            }
            ["open", packet] => {
                let packet = decode(packet);
                let index = u32::from_le_bytes(packet[4..8].try_into().unwrap());
                assert_eq!(index, self.session.local_index);
                let counter = u64::from_le_bytes(packet[8..16].try_into().unwrap());
                let (text, tag) = packet[16..].split_at(packet.len() - 32);
                let mut text = text.to_vec();
                ChaCha20Poly1305::new((&self.session.receive_key).into())
                    .decrypt_inout_detached(
                        &nonce(counter),
                        &[],
                        text.as_mut_slice().into(),
                        tag.try_into().unwrap(),
                    )
                    .map_err(|_| -100)?;
                Ok(format!("-{}", encode(&text)))
            }
            // Opens a cookie reply to `message` and returns `message` with MAC2.
            ["cookie", message, reply] => {
                let (mut message, reply) = (decode(message), decode(reply));
                let end = message.len() - 16;
                let mac1: [u8; 16] = message[end - 16..end].try_into().unwrap();
                let mut cookie = [0; 16];
                unsafe {
                    check(pqh_open_cookie_reply(
                        &self.peer,
                        &mac1,
                        reply.as_ptr(),
                        reply.len(),
                        &mut cookie,
                    ))?;
                    check(pqh_write_mac2(message.as_mut_ptr(), message.len(), &cookie))?;
                    assert_eq!(pqh_verify_mac2(message.as_ptr(), message.len(), &cookie), 1);
                }
                Ok(encode(&message))
            }
            _ => panic!("unknown command"),
        }
    }
}

fn nonce(counter: u64) -> Nonce {
    let mut nonce = Nonce::default();
    nonce[4..].copy_from_slice(&counter.to_le_bytes());
    nonce
}

fn main() {
    let mut state = State::default();
    let mut output = std::io::stdout();
    for line in std::io::stdin().lock().lines() {
        let line = line.unwrap();
        let fields: Vec<&str> = line.split(' ').collect();
        let answer = state
            .run(&fields)
            .unwrap_or_else(|code| format!("error {code}"));
        writeln!(output, "{answer}").unwrap();
        output.flush().unwrap();
    }
}
