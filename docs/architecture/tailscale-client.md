# Tailscale client for the ESP32-C3

## Decision

Portsprout Air uses [MicroLink](https://github.com/CamM2325/microlink), revision
ebfd26ac7704, on ESP-IDF. A Rust application calls it through a small C interface.
Portsprout maintains its changes as a [patch](../../firmware/air/patches/microlink.patch).

Reasons:

- It applies the tailnet's packet filter and denies new inbound traffic until a
  policy has arrived.
- Its license permits reuse.
- With reduced buffers it fits an ESP32-C3 without PSRAM.

## Candidates

Source review on 2026-12-30. Memory figures and test claims are the projects' own.

| Project | Revision | License | ESP32-C3 without PSRAM | Packet filter on the device |
| --- | --- | --- | --- | --- |
| [MicroLink](https://github.com/CamM2325/microlink) | ebfd26ac7704 | MIT | Reported by a contributor on a small tailnet | Enforced by default |
| [TailTiny](https://github.com/Asimmimx/tailtiny) | f0d3f3bc409d | MIT | Reported as tested on every release | Not enforced |
| [tailscale-esp32](https://github.com/0xdilo/tailscale-esp32) | dbd49fe40180 | MIT | No, needs PSRAM | Implemented, denies by default |
| [esphome-tailscale](https://github.com/Csontikka/esphome-tailscale) | 8ce593fae4b4 | MIT | Reported, 32–74 KB free when connected | Not found in the source |
| [tailscale-iot](https://github.com/alfs/tailscale-iot) | 7707cf2bb58c | None found | Built for the C3, targets Headscale | Not reviewed |

- TailTiny removes the packet filter from the network map to save memory. Any peer
  with a tunnel could reach every listening port, which excludes it for a gateway.
- tailscale-iot has no license, which excludes reuse.
- esphome-tailscale enables telemetry by default.
- tailscale-esp32 reserves 104 KiB of task stacks. A C3 port would be a separate
  project.

## Changes to MicroLink

- The hybrid handshake replaces the classical one. It runs on its own task with a
  28 KB stack that exists only while there is work.
- The network map is received in one block and parsed one peer at a time. The
  modelled peak fell from about 212 KB to 86 KB (calculated).
- A packet filter that cannot be parsed or stored denies new inbound traffic.
- DERP reconnects continuously, skips oversized frames and honors Retry-After.
- An identity key is created only when none is stored, not after a read error.
- ChaCha20 keeps its state in registers and combines data by words.
- The build stops on an ESP-IDF 6.1 configuration without
  `CONFIG_ESP_NETIF_BRIDGE_EN`. That version writes a status flag through the state
  pointer of every network interface, which corrupts the WireGuard key pair.

The host tests of the patched client pass under AddressSanitizer and
UndefinedBehaviorSanitizer and include a session with Tailscale's wireguard-go.

## Post-quantum key exchange

Tunnel traffic must use post-quantum key exchange. The firmware has no classical
fallback, so every peer needs Tailscale 1.106 or later.

| Layer | Key exchange |
| --- | --- |
| WireGuard tunnel | X25519 and ML-KEM-768, `Noise_IKhfs+psk2_25519+MLKEM768_ChaChaPoly_BLAKE2s` |
| Control protocol | X25519, defined by Tailscale |
| TLS to control and relay servers | Classical. Mbed TLS had no ML-KEM key exchange when reviewed |
| Node identity and signatures | Classical, defined by Tailscale |

An initiation is 1,348 bytes instead of 148, a response 1,196 bytes instead of 92.
Peers select this handshake when the node reports capability version 152 or later.
See [Tailscale's documentation](https://tailscale.com/docs/concepts/post-quantum-cryptography)
and [wireguard-go](https://github.com/tailscale/wireguard-go).

## Open limitations

- Four peers have a slot at the same time. One can be reserved. The other known peers
  get a slot when they make contact, once a slot has been idle for 45 seconds. A fifth
  peer is refused while four are active. This has not been tested on hardware.
- The nearest relay region is a build option.
- A port denied by the tailnet policy has not been tested from a real peer.
- Handshake time and stack use have not been measured on the board.
