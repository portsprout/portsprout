# Linux gateway

These guides give one remote computer access to one TCP service on a second machine, through a dedicated Linux gateway running an upstream VPN client.

**Status:** not yet validated on physical hardware.

| Platform | Start at |
| --- | --- |
| Raspberry Pi 3B, 3B+ or 4B | [Parts and assembly](#parts-and-assembly) |
| Other dedicated Debian machine | [Prepare the gateway](#prepare-the-gateway) |

For the ESP32-C3, see [Portsprout Air](../../firmware/air/README.md) and its
[route to one LAN host](air-lan-host.md), [signed updates](signed-updates.md) and what to do
with a [lost, stolen or handed over board](end-of-use.md).

## Parts and assembly

- Raspberry Pi with Ethernet, a blank microSD card (16 GB or more), card reader and Ethernet cable.
- A power supply matched to the board. Pi 3B and 3B+ use micro-USB, Pi 4B uses USB-C.
- A laptop for setup and remote testing, a router with DHCP and one other computer on the LAN to run the test page.

1. Open [Raspberry Pi Imager](https://www.raspberrypi.com/software/). Pick the correct board, Raspberry Pi OS Lite (64-bit) and your blank microSD card. **Writing an image erases the selected card.** Verify its capacity and name.
2. In OS customisation, choose the hostname `portsprout`, create a local user and enable SSH with your public key. If you have no key, use a local keyboard and display for setup. Keep the private key on your computer.
3. Write and verify the image. Eject the card, insert it into the unpowered Pi, connect Ethernet to a LAN port on the router, then attach power. A single Ethernet connection carries both the tunnel and local traffic.
4. Find the Pi in the router's DHCP leases. Reserve its address and the test host's address so they stay stable. From your laptop, run `ssh YOUR_USER@GATEWAY_ADDRESS`. Verify the host key on first login.

See the [Raspberry Pi setup guide](https://www.raspberrypi.com/documentation/computers/getting-started.html) for the supported power supply, imaging and remote login options.

## Prepare the gateway

Use a fresh, dedicated machine on a lab network you control. Keep local console access while changing routing. Avoid hosts already running a VPN, firewall manager, containers or another router. Run these on the **gateway**.

```sh
sudo apt update
sudo apt upgrade
sudo apt install curl ca-certificates less
ip -br -4 address
ip -4 route
```

Reboot if required and reconnect. Replace these examples consistently in every step, including rules and test commands.

| Example | Meaning |
| --- | --- |
| `192.0.2.10` | Gateway's LAN address |
| `192.0.2.20` | Separate test computer on the LAN |
| `192.0.2.20/32` | A route to that one computer |
| TCP `8080` | Test page to allow |
| TCP `8081` | Second working page that the VPN must block |

Use distinct, non-overlapping IP ranges at the two sites. Only test on networks and devices you have permission to administer.

## Start two test pages

On the **separate LAN computer**, use Python 3 on Linux or macOS. Run this in one terminal. It serves a single harmless text file from a new directory. Limit local firewall access to the gateway on your lab LAN.

```sh
folder=$(mktemp -d) && printf 'portsprout-ok\n' > "$folder/check.txt" &&
  python3 -m http.server 8080 --bind 192.0.2.20 --directory "$folder"
```

In a second terminal on that same computer, start the negative control.

```sh
folder=$(mktemp -d) && printf 'local-only\n' > "$folder/check.txt" &&
  python3 -m http.server 8081 --bind 192.0.2.20 --directory "$folder"
```

On the **gateway**, both commands must return their respective text. If either fails, fix the LAN address, service or host firewall first. Never forward these HTTP ports on your internet router.

```sh
curl --noproxy '*' -fsS --max-time 5 http://192.0.2.20:8080/check.txt
curl --noproxy '*' -fsS --max-time 5 http://192.0.2.20:8081/check.txt
```

## Choose one VPN

| Guide | Best first choice when… | What you need |
| --- | --- | --- |
| [WireGuard](wireguard.md) | You want a direct connection with no coordination service. | A reachable UDP endpoint and control over your router |
| [Tailscale](tailscale.md) | You already use Tailscale or cannot forward ports. | A test tailnet where you can edit policies and routes |
| [NetBird](netbird.md) | You want to assign access to groups or run your own management server. | A test NetBird account or a self-hosted instance you administer |

Start with one guide on a clean system. The Linux builds use the provider's VPN client. No Portsprout binary is required. Third-party services have their own licensing and terms. For a route without any hosted VPN service, start with WireGuard.

**Finish with the [three connectivity checks](verify.md).** A successful VPN login alone tells you nothing about forwarding to a second device.
