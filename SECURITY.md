# Security

Portsprout is experimental. There is no supported release, and it has not had an
independent security audit. Do not use it to protect a production network.

## Report a vulnerability

Use **Report a vulnerability** under the repository's Security tab. If it is not
available, open an issue that only asks for a private channel, without details.
Never send credentials, keys or unredacted captures.

## Properties of Portsprout Air

| Area | State |
| --- | --- |
| Tunnel handshake | X25519 and ML-KEM-768, without a classical fallback |
| Tunnel data | ChaCha20-Poly1305 |
| Control connection, relay, path discovery and node identity | Classical cryptography |
| Access control | The packet filter of the tailnet. A filter that cannot be read denies new inbound traffic. |
| Routes and exit node | Neither is advertised by default. A build option routes one LAN address, limited to listed ports. |
| Test service | Accepts connections from the tunnel only, one at a time |
| Updates | Accepted from one reserved peer only. The image hash, the project and a security version are checked. A [build option](docs/guides/signed-updates.md) also requires a signature. |
| Failed update | The previous version returns if the reserved peer cannot reach the new one within ten minutes |

## Known limitations

- The node key, and Wi-Fi credentials when stored, are unencrypted in flash.
  Physical access exposes them. Remove a lost board from the tailnet and change
  the Wi-Fi passphrase.
- Secure boot and flash encryption are not enabled.
- Whoever controls the reserved peer can replace the firmware. The peer is known by
  its tailnet address, which an administrator of the tailnet can give to another
  node.
- Without that option a changed image can state any version. With it the signature is
  RSA-3072, which a large quantum computer could forge. The option has been tested in an
  emulator, not on hardware.
- The refusal of updates from other peers and of connections from the local network
  is tested on a computer, not on hardware.
- The option that routes one LAN address has had a short test on one board. The effect of
  withdrawn access and connection attempts from the LAN were tested on a computer only.
- The ML-KEM implementation and the changes to MicroLink are not audited.

## Dependencies

Lock files are scanned with [OSV-Scanner](https://google.github.io/osv-scanner/)
on every push and pull request, and daily from the default branch.
