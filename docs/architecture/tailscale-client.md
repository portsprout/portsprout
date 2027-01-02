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
| [MicroLink](https://github.com/CamM2325/microlink) | ebfd26ac7704 | MIT and BSD-3-Clause | Reported by a contributor on a small tailnet | Enforced by default |
| [TailTiny](https://github.com/Asimmimx/tailtiny) | f0d3f3bc409d | MIT and BSD-3-Clause | Reported as tested on every release | Not enforced |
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
- Session keys are erased when they expire, after 180 seconds. The revision above keeps
  replaced keys longer, because its reset after 540 seconds is never reached
  ([issue 58](https://github.com/CamM2325/microlink/issues/58)). An unanswered handshake
  is erased after 90 seconds.
- A path is accepted when the peer answers from another of its addresses
  ([issue 59](https://github.com/CamM2325/microlink/issues/59)). The address that was
  asked is used, not the source of the answer, which is not authenticated.
- Connection setup handles partial TLS writes to a relay and a control server response
  that arrives in pieces. Pull requests [53](https://github.com/CamM2325/microlink/pull/53)
  and [54](https://github.com/CamM2325/microlink/pull/54) report these defects.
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

## Route to one LAN host

The client can let peers reach one IPv4 address on the LAN. The address, the ports and the
network come from a [record](../../firmware/air/README.md#record-of-the-route) in flash.
Without one that is on, the router has no address and is not connected to the network
interfaces. The [guide](../guides/air-lan-host.md) describes its use.

MicroLink's own subnet router turns on IP forwarding and NAPT in lwIP. For a single
host that forwards too much (from the source of ESP-IDF 6.1.1 and MicroLink):

- Hosts on the LAN can send packets into the tunnel through the board.
- There is no port list and no limit per peer. The table takes 16 KB of heap.
- Open connections continue after the packet filter or the route changes.

The router leaves both off and tracks connections itself:

- A packet is forwarded only if its port is in the local list, the control plane has
  approved the route and was heard from within 300 seconds, and the packet filter has a
  rule for it. This applies to every packet of a connection, in both directions.
- The gateway of the board's network must have the hardware address in the record. The
  router looks it up in lwIP's ARP table for every packet. While it is unknown, the router
  asks for it at most once a second and forwards nothing.
- The address must be on the board's own network and must not be the board's.
- The LAN cannot open connections. Replies need a tracked connection.
- The source address is the board's. A connection belongs to one peer and ends when the
  peer is removed or changes its key or address.
- The table holds 32 connections, 16 per peer. When it is full, a connection that has
  been idle for an eighth of its timeout is replaced. Otherwise the new one is refused.
- ICMP, fragments, IP options and UDP replies over 1,280 bytes are dropped. The TCP
  segment size is limited to 1,240 bytes.

The address is announced at the start of the client. Ports change while it runs, and
closing ends all connections. A connection to Wi-Fi that ends stops the router until the
main task has compared the next network with the record.

The router and the record add 960 bytes of static RAM, of which 20 for each of the 32
connections, and 10.2 KB to the image. This was measured from the linked images against
the version without the router. It uses no heap of its own.

This is stricter than Tailscale's own client, whose filter accepts every TCP segment
that does not open a connection
([source](https://github.com/tailscale/tailscale/blob/v1.106.7/wgengine/filter/filter.go)).
Unanswered TCP connections (60 s) and single UDP exchanges (30 s) time out earlier than
RFC 5382 and RFC 4787 recommend.

The tests cover the packet parser with one million random and mutated packets under
AddressSanitizer, the path from a WireGuard peer to a LAN interface and back, and
lwIP on an emulated ESP32-C3.

## Open limitations

- Four peers have a slot at the same time. One can be reserved. The other known peers
  get a slot when they make contact, once a slot has been idle for 45 seconds. A fifth
  peer is refused while four are active. This has not been tested on hardware.
- The nearest relay region is a build option.
- A port denied by the tailnet policy has not been tested from a real peer.
- Handshake time and stack use have not been measured on the board.
- The route to a LAN host has had a short test on one board in a tailnet, in an earlier
  version that had the address built in and did not check the network: 23 of 23 HTTP
  requests to the listed port succeeded, and 3 of 3 connections to an open port that is
  not listed got no answer. Withdrawn access, connection attempts from the LAN and use
  over a longer time have not been tested there. The stored route has not run on hardware.
- lwIP's ARP table has ten entries. If the one of the gateway is replaced, the route pauses
  until the gateway answers. A false ARP answer for the gateway closes the route.
- The name of a hidden Wi-Fi network has not been tested.
- A device that takes over the address of the LAN host receives its traffic.
