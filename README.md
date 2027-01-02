![Portsprout product concepts: Air with Wi-Fi and USB power, Jack with Ethernet and USB-C power, Volt with Power over Ethernet](design/banner.jpg)

# Portsprout

Portsprout is an independent open-source project that investigates how small and
inexpensive a self-hosted VPN gateway can be. It gives access to selected devices
that cannot run a VPN client themselves.

**Status:** experimental. There is no release. The Tailscale image can give access to
listed ports of one LAN host, which [sprout](tools/sprout/README.md#share-services-of-the-lan)
sets up. This was tested in an emulator only. An earlier version of the route has had one short
test on hardware.

## Components

| Component | Description | State |
| --- | --- | --- |
| [Portsprout Air](firmware/air/README.md) | ESP32-C3 firmware that joins a VPN over Wi-Fi. One image per service: Tailscale, WireGuard | Tailscale: runs on hardware as an end node. WireGuard: tested in an emulator only |
| [pq-handshake](crates/pq-handshake) | The hybrid X25519 and ML-KEM-768 WireGuard handshake used by Tailscale, in `no_std` Rust | Interoperates with Tailscale's wireguard-go |
| [wg-node](crates/wg-node) | A WireGuard end node for microcontrollers, in `no_std` Rust | Interoperates with wireguard-go |
| [sprout](tools/sprout) | Terminal program that installs a board over USB and manages it through the tunnel | Tested on one board from macOS |
| [Installer page](web/installer/README.md) | Static web page that installs a board over USB from the browser | Not published. Tested with simulated and emulated boards only |
| [airctl](tools/airctl) | Provisions, inspects and updates an Air board | In use for development |
| [Linux gateway guides](docs/guides/README.md) | Upstream WireGuard, Tailscale or NetBird on a dedicated Linux machine | Not validated on hardware |
| [Design kit](design/README.md) | Brand assets and product concepts | Air, Jack and Volt are concept renders |

## Measured results

One ESP32-C3 at −57 to −67 dBm, 160 MHz, through Tailscale over Wi-Fi with the radio
setting of the firmware:

| Metric | Result |
| --- | --- |
| TCP from the board, short series | 0.6–1.2 Mbit/s |
| TCP to the board, short series | 0.3–1.1 Mbit/s |
| TCP to the board, medians of three endurance runs | 0.11, 0.12, 1.71 Mbit/s |
| TCP from the board, medians of the same runs | 0.10, 0.18, 1.47 Mbit/s |
| UDP to the board at 1 Mbit/s | 0% lost in four runs |

The method, the variation and the limitations are in
[Tailscale on the ESP32-C3](docs/benchmarks/air-tailscale.md).

## Documentation

- Architecture: [Tailscale client](docs/architecture/tailscale-client.md),
  [WireGuard client](docs/architecture/wireguard-client.md),
  [runtime selection](docs/architecture/runtime-selection.md),
  [hardened profile](docs/architecture/hardened-profile.md) (experimental, emulator only)
- Benchmarks: [Tailscale on the ESP32-C3](docs/benchmarks/air-tailscale.md),
  [WireGuard in the emulator](docs/benchmarks/air-wireguard-emulated.md)
- [Security properties and limitations](SECURITY.md)
- [Contributing](CONTRIBUTING.md), [code of conduct](CODE_OF_CONDUCT.md) and
  [repository policy](AGENTS.md)

## License

Code, documentation and original artwork use the [MIT license](LICENSE). The
[bundled fonts](design/README.md#fonts) use the SIL Open Font License 1.1.

Firmware images also contain [third-party components](firmware/air/THIRD_PARTY.md) under
their own licenses, and **proprietary Espressif radio libraries that are distributed as
binaries only**. A firmware image is therefore not fully open source.

Portsprout is not affiliated with Tailscale, WireGuard, NetBird or Espressif.
