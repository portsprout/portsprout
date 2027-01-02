# Security

Portsprout is experimental. There is no supported release, and it has not had an
independent security audit. Do not use it to protect a production network.

## Report a vulnerability

Use **Report a vulnerability** under the repository's Security tab. If it is not
available, open an issue that only asks for a private channel, without details.
Never send credentials, keys or unredacted captures.

## Properties of Portsprout Air with Tailscale

| Area | State |
| --- | --- |
| Tunnel handshake | X25519 and ML-KEM-768, without a classical fallback |
| Tunnel data | ChaCha20-Poly1305 |
| Control connection, relay, path discovery and node identity | Classical cryptography |
| Access control | The packet filter of the tailnet. A filter that cannot be read denies new inbound traffic. |
| Routes and exit node | Neither is advertised by default. A manager can [store a route](firmware/air/README.md#route-to-one-lan-host) to one LAN address, limited to eight listed ports and to one Wi-Fi network. The tailnet has to approve it. |
| Test service | Accepts connections from the tunnel only, one at a time |
| Updates | Accepted from at most four managers, which are listed on the board. The image hash, the project and a security version are checked. A [build option](docs/guides/signed-updates.md) also requires a signature. |
| Failed update | The previous version returns if no manager reaches the new one within ten minutes |

## Properties of Portsprout Air with WireGuard

This image has not run on hardware.

| Area | State |
| --- | --- |
| Tunnel handshake | Standard WireGuard: X25519 with a mandatory preshared key |
| Tunnel data | ChaCha20-Poly1305 |
| Post-quantum | No post-quantum key exchange. The preshared key keeps recorded traffic confidential against a later quantum computer, if it stays secret and was not exchanged over a classical channel. See [what it does not give](docs/architecture/wireguard-client.md#preshared-key) |
| Private key | Created on the board while the radio feeds the random generator. The board has no function to output it |
| Peers | One. It is authenticated by its public key and the preshared key |
| Access control | From allowed addresses, only the test service and ICMP echo requests |
| Routing | None. No forwarding, NAT or default route |
| Handshake floods | Cookies above 2 handshake messages per second, at most 8 per second from other addresses |
| Test service, updates | As with Tailscale. An image of another service is refused, unless a manager has sent the settings for it |

## Known limitations

- The keys of the board, the preshared key and the Wi-Fi credentials are unencrypted in
  flash. Whoever has the board in hand can read them within seconds over USB. See
  [lost, stolen or handed over](docs/guides/end-of-use.md) for what else can be read, and
  what to do.
- Secure boot and flash encryption are not enabled. Whoever has the board can also
  replace its program. A [hardened profile](docs/architecture/hardened-profile.md) with both
  is experimental and runs in the emulator only.
- A factory reset erases the settings area of the flash and checks that it reads as
  empty. It is not known to resist an examination of the chip in a laboratory. It does
  not change backups on a computer.
- Whoever controls a manager can replace the firmware, add Wi-Fi networks, change the
  route and change the list of managers. A manager is known by its tailnet address, which an administrator of
  the tailnet can give to another node.
- Without that option a changed image can state any version. With it the signature is
  RSA-3072, which a large quantum computer could forge. The option has been tested in an
  emulator, not on hardware.
- The refusal of updates from other peers and of connections from the local network
  is tested on a computer, not on hardware.
- The route to one LAN address has had a short test on one board, in an earlier version
  that had the address built in. The stored route, the effect of withdrawn access and
  connection attempts from the LAN were tested on a computer only.
- The route recognizes its Wi-Fi network by the name and the hardware address of the
  gateway. Both can be copied, so this prevents accidents and not attacks. On the network
  itself, a device that takes over the address of the host receives its traffic.
- The ML-KEM implementation and the changes to MicroLink are not audited.
- wg-proto and wg-node, which implement WireGuard, are new and not audited.

## Dependencies

Lock files are scanned with [OSV-Scanner](https://google.github.io/osv-scanner/)
on every push and pull request, and daily from the default branch.
