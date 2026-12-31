# WireGuard client for the ESP32-C3

## Decision

The WireGuard image of Portsprout Air uses
[wg-proto](https://crates.io/crates/wg-proto) 0.1.0 for the messages, cryptography,
replay window and cookies. The crate [wg-node](../../crates/wg-node) adds what a
device needs around it: timers, timestamps, flood limits, a packet filter and the
configuration format. The wire protocol is standard WireGuard.

Reasons:

- It is `no_std` Rust without `unsafe` code, allocator, clock or sockets, so the same
  code runs in host tests and on the board.
- It implements cookies in both directions, a replay window and allowed addresses,
  and erases keys.
- It uses the same versions of the RustCrypto and dalek crates as
  [pq-handshake](../../crates/pq-handshake).
- About 1,900 lines of source without tests could be reviewed completely.

The main risk is its age. The repository and the only release are from December 2026,
it has one maintainer, and it is not audited. The version is pinned exactly.

## Candidates

Source and metadata review on 2026-12-30.

| Project | Version or revision | License | Result |
| --- | --- | --- | --- |
| [wg-proto](https://github.com/umi-eng/wg-rs) | 0.1.0 | MIT or Apache-2.0 | Chosen |
| [wireguard-lwip](https://github.com/smartalock/wireguard-lwip) | cfba91666590 | BSD-3-Clause | About 3,200 lines of C, in use for five years. An [advisory](https://github.com/smartalock/wireguard-lwip/security/advisories/GHSA-7grw-r329-8g8c) of November 2026 covers a redirected endpoint and memory errors |
| [esp_wireguard](https://github.com/droscy/esp_wireguard) | 0.4.9 | BSD-3-Clause | Derived from wireguard-lwip, with the corrections |
| [boringtun](https://github.com/cloudflare/boringtun) | 6dcc889a95ad | BSD-3-Clause | Needs the Rust `std` runtime |
| [wireguard-sans-io](https://crates.io/crates/wireguard-sans-io) | 1.0.0 | MIT or Apache-2.0 | Contains its own cryptographic primitives |
| [wirefeather](https://crates.io/crates/wirefeather) | 0.3.0 | MIT or Apache-2.0 | No cookies |

wireguard-lwip is the alternative if wg-proto is abandoned. It has more users, and a
history of memory errors that Rust excludes.

## Node

- One peer. The board opens the connection and accepts none from other peers.
- No forwarding, NAT, advertised network or default route. The interface has only its
  own address. A network larger than a /8 is not accepted as allowed.
- From the tunnel, the filter passes TCP to the test service and ICMP echo requests,
  addressed to the board, from an allowed address. IP options and fragments are dropped.
- The test service is bound to the tunnel interface. lwIP otherwise accepts packets
  for the tunnel address from Wi-Fi.
- The peer is followed to a new address after an authenticated response or data
  packet, not after an initiation, which could be a recording.

## Timers

wg-proto has its own timers. They answer a keepalive as if it were data: two such
nodes made 240 handshakes in one simulated hour without traffic, about 30 are
expected. wg-node does not use them.

| Event | Action |
| --- | --- |
| Start, or no session | Handshake every 5 seconds plus up to 255 ms, after 18 attempts every 30 seconds, without end |
| Session of 120 seconds | New handshake. The old session continues meanwhile |
| Data without an answer for 15 seconds | New handshake |
| Received data without an answer for 10 seconds | Keepalive |
| Nothing sent for the configured interval, 25 seconds by default | Keepalive |
| Session of 180 seconds | Keys are erased |
| Connection start, and every third attempt without an answer | The name of the endpoint is looked up again |

## Timestamps without a clock

A WireGuard peer refuses a handshake whose timestamp is not later than the last one.
The board has no clock. It counts milliseconds from a value in flash. Before it uses
a timestamp, it stores a limit one day ahead, and continues from the limit after a
restart. This costs one write per start and per day.

Restoring an old copy of the flash sets the timestamps back. The peer then refuses the
board until the peer's record is removed, for example by adding the peer again.

The board does not store the timestamps that it receives. After a restart of the
board, a recorded initiation of the peer can be replayed once. It creates a session
that the sender cannot use, and does not change the endpoint.

## Preshared key

Standard WireGuard exchanges keys with X25519, which a large quantum computer would
break. The board refuses a configuration without a preshared key or with one that is
zero.

- **It gives** confidentiality of recorded traffic against a later quantum computer,
  provided that the preshared key stays secret and was not itself sent over a channel
  that relies on classical key exchange.
- **It does not give** post-quantum forward secrecy: with the preshared key and a
  quantum computer, all recorded sessions can be decrypted. It does not hide the
  identity of the board from an attacker who can break X25519, and it is not a
  post-quantum key exchange.

The [Tailscale image](tailscale-client.md#post-quantum-key-exchange) uses a hybrid key
exchange with ML-KEM-768 instead.

## One image per service

`AIR_SERVICE` selects the service at build time. An image contains one service, and
the project name in its descriptor identifies it. The board refuses an update with
another name, because the image would not find its keys and could not be reached. The
exception is an announced [change of the service](../../firmware/air/README.md#change-the-service).
Tailscale images from before this check do not have it. For them only `airctl`
prevents a wrong update.

A service consists of a Rust module with a fixed set of functions, `src/<service>.rs`,
and its C part, `main/<service>.c`. Provisioning, Wi-Fi, storage, updates and the test
service are common.

## Verification

wireguard-go is the peer in all tests, see [wgtest](../../tools/wgtest). The results
are in [WireGuard in the emulator](../benchmarks/air-wireguard-emulated.md).
