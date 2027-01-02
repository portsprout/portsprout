# Post-quantum cryptography in Portsprout Air

Which layers resist a large quantum computer, which do not, and what would change that.
Sources read on 2027-01-02, for ESP-IDF 6.1.1 and Tailscale 1.106.6.

Portsprout Air as a whole is not post-quantum. The Tailscale image protects the
confidentiality of its tunnel traffic with a hybrid key exchange. The WireGuard image relies
on a preshared key for this.

## Layers

| Layer | Now | Against a quantum computer | Decided by |
| --- | --- | --- | --- |
| Tunnel, Tailscale image | [X25519 and ML-KEM-768](tailscale-client.md#post-quantum-key-exchange), no fallback | Recorded traffic stays confidential | Tailscale's protocol |
| Tunnel, WireGuard image | X25519 and a mandatory [preshared key](wireguard-client.md#preshared-key) | Recorded traffic stays confidential while the preshared key is secret. Only classical forward secrecy, no post-quantum forward secrecy | WireGuard's protocol |
| Identity of nodes and peers | X25519, in both images | No protection | Both protocols |
| Control connection and relays of Tailscale | Classical | No protection. Traffic between nodes stays encrypted by the tunnel | Tailscale |
| Signature of updates | RSA-3072, as a [build option](../guides/signed-updates.md) | No protection | This project, within the limits of the chip |
| From the board to a host on the LAN | What the service itself uses | Depends on the service | The owner of the service |

Without protected identities, somebody who has a quantum computer while a connection is made
could take the place of a node. This does not reveal traffic that was recorded before.

The tunnel ends at the board. A service behind the
[route to one LAN host](../guides/air-lan-host.md) needs an encrypted protocol of its own,
such as SSH or TLS.

## Check a connection

The output of these commands contains names and addresses. Note the result only.

**Tailscale**, on the other node, from version 1.106.4. Replace the address with that of the
board:

```sh
tailscale status --json | jq -r '.Peer[] | select(.TailscaleIPs | index("100.64.0.15")) | .Protocol'
```

`wg-v1-ts-pqh-v1` is a session with the hybrid key exchange, `wg-v1` a classical one, and
`null` means that there is no session. `tailscale status --verbose` marks a peer with
`hybrid-pq`, but can describe a session that has ended.

**WireGuard:** `sudo wg show` on the peer prints `preshared key: (hidden)` in the section of
the board if one is set. Without it the board does not connect.

**SSH through the route:** `ssh -v` prints the key exchange after `kex: algorithm:`.
`mlkem768x25519-sha256` is hybrid and the default
[since OpenSSH 10.0](https://www.openssh.org/pq.html).

## Standards

NIST [announced](https://csrc.nist.gov/news/2026/accelerating-cryptographic-algorithm-transition)
earlier dates for its transition on 2026-12-30. Its
[timelines](https://csrc.nist.gov/Projects/crypto-transitions/timelines) say:

| Algorithm | Plan of NIST |
| --- | --- |
| Signatures with P-256 and Ed25519 | Deprecated. Not allowed after 2027, except to check old signatures |
| Signatures with RSA from 2,048 bits | Acceptable through 2028, deprecated from 2029, not allowed from 2033 |
| ML-KEM, ML-DSA, SLH-DSA | Acceptable. ML-KEM-768 and ML-DSA-65 are the defaults |
| LMS, XMSS | Acceptable, but not for general use: a signer must never use a state twice |

These are rules for agencies of the United States and their suppliers, not deadlines for a
private VPN. They mention neither X25519 nor WireGuard, so they are no approval of the
handshakes above.

## What is followed

| Subject | State | What would change this project |
| --- | --- | --- |
| Identity and control connection of Tailscale | Classical, which [Tailscale states as a limit](https://tailscale.com/docs/concepts/post-quantum-cryptography) | A published protocol. Until then the image keeps its policy of hybrid sessions only |
| WireGuard, version 2 | Its author [is investigating](https://lists.zx2c4.com/pipermail/wireguard/2026-December/009817.html) a successor. There is no design, date or promise of compatibility | A specification. The image remains a standard WireGuard client |
| Post-quantum signatures of updates | The ROM of the chip checks RSA only. ML-DSA is in the source of ESP-IDF, without an option to build it | See below |

A post-quantum signature can only be a second check by the application, in addition to the
one that exists. A signature with ML-DSA-65 has 3,309 bytes and its public key 1,952
([FIPS 204](https://csrc.nist.gov/pubs/fips/204/final)). Unknown, and to be measured before a
decision: flash, stack and heap of the check, its duration beside a tunnel that is in use, and
how a board recovers when the check itself has a defect. LMS needs less code, but a signer
that restores an old copy of its state can lose the key.

## Evidence and gaps

- The hybrid handshake works in both directions between a computer and Tailscale's
  wireguard-go, revision 5d2f71d36889, as the [library](../../crates/pq-handshake) and as part
  of MicroLink. A classical initiation and a wrong preshared key are refused. The tests start
  with `crates/pq-handshake/interop/run.sh` and, in the patched MicroLink,
  `test/host/interop/run.sh`. They need a checkout of wireguard-go and are not part of the
  workflow.
- On the ESP32-C3 the duration of the handshake, the largest use of its stack, and failed
  allocations during a rekey or a reconnection have not been measured.
- Nobody outside the project has reviewed the handshake in Rust, its integration in C, or how
  keys are created and erased. Such a review comes before any claim that the firmware is ready
  for production.
