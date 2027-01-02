# Portsprout Air

Firmware for an ESP32-C3 with 4 MB flash and no PSRAM. It joins a VPN as an end node
and offers a small test service. It forwards nothing unless a manager has stored a
[route](#route-to-one-lan-host). There is one image per service:

| Image | State |
| --- | --- |
| Tailscale, described below. The board joins a tailnet as `portsprout-air`. | Runs on hardware |
| [WireGuard](#wireguard-image) | **Has not run on hardware.** Tested in an emulator only |

The application is written in Rust. [MicroLink](https://github.com/CamM2325/microlink)
implements the Tailscale protocol, [pq-handshake](../../crates/pq-handshake) the
WireGuard handshake, and `main/bridge.c` connects them to ESP-IDF. See the
[architecture](../../docs/architecture/tailscale-client.md), the
[measurements](../../docs/benchmarks/air-tailscale.md) and the
[security properties](../../SECURITY.md).

## Requirements

- An ESP32-C3 board with native USB, and a USB data cable.
- ESP-IDF 6.1.1, the Rust version in `rust-toolchain.toml` and Go for `airctl`.
- A tailnet whose peers run Tailscale 1.106 or later. There is no classical
  handshake fallback.
- 2.4 GHz Wi-Fi with WPA2 and about −70 dBm or better at the board.

## Build

From this directory:

```sh
git clone https://github.com/CamM2325/microlink ../../../microlink
git -C ../../../microlink checkout ebfd26ac7704
git -C ../../../microlink apply "$PWD/patches/microlink.patch"
export MICROLINK_DIR="$(cd ../../../microlink && pwd)"

idf.py set-target esp32c3
idf.py build
(cd ../../tools/airctl && go build)
```

`CONFIG_ML_DERP_REGION` selects the relay region. The default is Dallas.
`tailscale netcheck` lists the regions by latency.

`version.txt` holds the version, which follows [Semantic Versioning](https://semver.org).
Every image carries it. An ordinary build adds `-dev`, such as `0.1.0-dev`, because it is
not the release. The [release workflow](../../tools/release/README.md) sets
`-D AIR_RELEASE=ON`, which needs an unchanged tree at the tag of this version.

Two builds of one commit with the same tools give the same files if the folders of the
source, of MicroLink and of the build have the same paths. With other paths the program is
the same, but its build identifier differs: Cargo derives names of symbols from the path,
and the identifier is a hash of the linked file with its symbols. The image contains no
path and no time.

## Install

[sprout](../../tools/sprout/README.md) guides through these steps for both images. The
commands below do the same by hand.

Flashing replaces the installed program. Back it up first. A backup can contain
credentials: store it privately.

```sh
esptool --chip esp32c3 --port "$PORT" read-flash 0 ALL original.bin
idf.py -p "$PORT" flash
```

Store the Wi-Fi network and the tailnet address of the computer that will manage the
board, its reserved peer. The file `credentials` holds the SSID and the passphrase on two lines.

```sh
../../tools/airctl/airctl -port "$PORT" -wifi credentials -peer "$MANAGER_IP" -save
```

The first start prints a login link. Whoever opens it adds the board to their
tailnet. Afterwards the board starts from any USB power supply.

| Option | Effect |
| --- | --- |
| Without `-save` | Credentials stay in memory and are needed after each restart |
| Without `-wifi` | Internet access through the computer's USB port, for development |
| `-erase-settings` | Erases the Wi-Fi networks and the managers, and restarts the board. The Tailscale node identity stays. A [factory reset](#factory-reset) erases it as well |
| `-status 1s` | Shows the state and signal strength every second |

## Operate and update

Up to four computers can manage a board. They install a new version over the tunnel, add
Wi-Fi networks and change the list of managers. This needs no USB cable:

```sh
sprout status "$BOARD"
sprout update "$BOARD" build/portsprout_air.bin
sprout add-wifi "$BOARD"
sprout managers "$BOARD" "$MANAGER_IP" "$OTHER_MANAGER_IP"
```

`airctl -board "$BOARD_IP" -memory` also lists the free heap that DMA can use, the
number of failed allocations, how often two handshake tasks held memory at once, and
the stack bytes that each task has never used.

The previous version stays in flash. It returns if no manager reaches the new one within
ten minutes. The node identity is kept.

The board keeps four Wi-Fi networks. It starts with the one from the installation and
tries the next one after two failed attempts. A network that was added is used from the
next start on. Only the first manager has a reserved peer slot, see
[Limitations](#limitations). A manager cannot remove itself from the list. After a return
to an earlier version only the first manager may be known, and with the oldest ones only
the first network.

The board refuses an image of another project, one with a lower security version than
its own, and one built before the security version was introduced. A build can also
require a [signature](../../docs/guides/signed-updates.md).

The test service listens on TCP port 7777 of the tailnet address. A request is one
byte and a 32-bit big-endian count: `S` returns that many bytes, `D` accepts them and
answers with the count, `I` returns the state of the board, `N` the name of its image, `V`
its version and `T` the [protection of the tunnel](#protection-of-the-tunnel). A version from
before `V` or `T` closes the connection instead. Managers only: `M`
returns the memory report, `U` receives an image, `W` a Wi-Fi network, `P` a list of
managers, `R` the [record of a route](#record-of-the-route) and `C` the settings of
[another service](#change-the-service). The service has one client at a time and disconnects
one that is silent for 30 seconds.

The answer to `V` starts with one byte, the number of bytes that follow: 32 bytes of text, a
32-bit security version and 32 bits for the options of the build. Later versions may add
fields at the end, which a client skips.

| Option | Meaning |
| --- | --- |
| 1 | Has a route to one LAN host built in. Only earlier images |
| 2 | Is a subnet router of MicroLink |
| 4 | Accepts [signed updates](../../docs/guides/signed-updates.md) only |
| 8 | Can store a [route to one LAN host](#route-to-one-lan-host) |

An image holds its own options after its security version. One that lacks an option of
the running version takes it away. A client keeps bits that it does not know, and treats
each as an option that it cannot name.

### Protection of the tunnel

The answer to `T` starts with one byte, the number of bytes that follow: how the session with
the client got its keys, and the only way that the board accepts. Later versions may add
fields at the end.

| Value | Key exchange |
| --- | --- |
| 0 | The board has no session with the address of the client |
| 1 | Hybrid: X25519 and ML-KEM-768. Tailscale calls this protocol `wg-v1-ts-pqh-v1` |
| 2 | Standard WireGuard: X25519 and a preshared key |

The first value is what the board sees at that moment: a session counts until 180 seconds
after its handshake, when WireGuard stops accepting its keys. The second one is fixed in the
image. The Tailscale image reports the session with the tailnet address of the client. The
WireGuard image reports the one with its only peer. If the client is another computer behind
that peer, its own tunnel can differ. Neither value says anything about the way from the board
to a host on its LAN, which is not encrypted by the board.

## Factory reset

```sh
sprout reset
```

erases over USB everything that the board has stored: Wi-Fi networks, managers, tunnel
settings, and the identity and keys of both services. The installed program stays. It
works with every version of the firmware, also if the program does not start. See
[sprout](../../tools/sprout/README.md#remove-or-reset-a-board).

## Route to one LAN host

The Tailscale image can let peers reach one IPv4 address on the LAN, on up to eight listed
TCP and UDP ports. The host and the ports are in a record in flash, so that they need no
new build. Without a record that is on, the board offers no route and forwards nothing.

[sprout](../../tools/sprout/README.md#share-services-of-the-lan) writes the record, in the
terminal or in the browser. The [guide](../../docs/guides/air-lan-host.md) describes all
steps. The WireGuard image has no routes and answers so.

| Change of the record | Effect |
| --- | --- |
| Off or empty | Ends all connections before the record is written |
| A port less | Nothing passes while the record is written. Then only the connections of that port have ended |
| A port more | At once. Other connections continue |
| On, or another host | The board stores it, answers and restarts |

If the board cannot store a change that takes something away, the route stays closed until
the next start, and the previous record applies again after it.

The board announces the host to the tailnet from the start on, also while the route is
closed, and until the next start after it was turned off. Turning it off on the board does
not withdraw the approval in the admin console.

### Record of the route

The layout and the numbers of the rules are in [route.rs](src/route.rs).

`R` without a body reads the record. With a body it replaces the whole record. The body has
the same layout and starts with the generation of the record that it replaces, so that a
change based on an old copy is refused. A body with only the generation empties the record.
The answer, with big-endian numbers:

| Offset | Bytes | Field |
| --- | --- | --- |
| 0 | 2 | Number of bytes that follow |
| 2 | 1 | Result: 0 done, 1 done and the board restarts, 2 refused by a rule, 3 the record has changed, 4 the image is not confirmed yet, 5 not stored, 6 this image has no routes |
| 3 | 1 | The rule for result 2, otherwise 0 |
| 4 | 1 | State of the route, see below |
| 5 | 1 | The rule for states 2 and 5, otherwise 0 |
| 6 | 33 | Length and name of the Wi-Fi network that the board is on now, padded with zeros. Length 0: none |
| 39 | 6 | Hardware address of the gateway of that network. Zeros until the board knows it |
| 45 | 4 | Seconds since the VPN control server was heard from. All bits set: never |
| 49 | 4 | Seconds since a packet of the host was passed on. All bits set: never |
| 53 | 2 | Open connections |
| 55 | 1 | Number of counters |
| 56 | 4 each | Counters since the start, see below |
| then | 2 | Length of the record |
| then | 4 to 210 | The record, or only its generation if it is empty or unreadable |

Over USB, frame `l` has the body of the request and frame `L` the answer. They work at any
time, so that a route can also be turned off without a network.

Later versions can have more counters, and more fields after the record. A client uses the
three lengths and skips what it does not know.

| State | Meaning |
| --- | --- |
| 0 | The record is empty |
| 1 | It is off, or none of its services is on |
| 2 | It cannot be read or is not understood |
| 3 | The board is on another network, or on none |
| 4 | The network has the right name, but [needs confirmation](#network-of-the-route) |
| 5 | The address of the host is not suitable on this network |
| 6 | This image has no routes |
| 7 | The record applies after a restart |
| 8 | The control server of the VPN was not heard from for 300 seconds, or not yet |
| 9 | The route is not approved in the admin console |
| 10 | Open |

Only state 10 lets anything through. It does not mean that the host answers, or that the
tailnet policy allows a certain peer. The time since a packet of the host and the counters
help to find out.

This version has 14 counters of packets: passed on to the host, passed on to the tunnel,
refused by the policy of the tailnet for all traffic of the board, and then those that the
router refused: closed, malformed, fragment, source outside the tailnet, port not listed,
not approved or control server silent, policy of the tailnet, no such connection, table
full, too big, and network not confirmed.

The host has a private address. A record that is on must also fit the network that the
board is on. One that is off can be stored anywhere. A record that this version does not
understand stays in flash until a manager replaces it. The storage of ESP-IDF drops one
with a wrong checksum. A change of the service erases the record, and so does
`-erase-settings`.

### Network of the route

A route belongs to one network. Two places can use the same name, passphrase and address
range, so the record also has the hardware address of the default gateway. It is the same
at all access points of one network.

- A manager confirms the network with an ordinary write of the name and gateway address
  that the board reports. The board accepts a record that is on only for the network that
  it is on, and never confirms one itself.
- With another name, another gateway or one that it does not know yet, the route is closed.
  Back on the confirmed network no new confirmation is needed.
- A replaced router needs a new confirmation.
- The board learns of another gateway from its ARP messages. If the access point is moved to
  another LAN while the Wi-Fi connection stays up, the address from before can count for up to
  five minutes.
- This protects against accidents. It does not stop somebody who copies the name and the
  hardware address.

The board does not log the address of the gateway.

## WireGuard image

The board connects to one ordinary WireGuard peer with a reachable address. It does not
use MicroLink, and `MICROLINK_DIR` is not needed. See the
[architecture](../../docs/architecture/wireguard-client.md) and the
[tests](../../docs/benchmarks/air-wireguard-emulated.md).

```sh
idf.py -B build-wireguard -D AIR_SERVICE=wireguard build
idf.py -B build-wireguard -p "$PORT" flash
```

Write a configuration in the format of `wg-quick`, without a private key. The preshared
key is mandatory. Create it with `wg genpsk` on the peer and transfer it over a channel
that you trust.

```ini
[Interface]
Address = 198.51.100.2/32

[Peer]
PublicKey = <public key of the peer>
PresharedKey = <output of wg genpsk>
Endpoint = vpn.example.com:51820
AllowedIPs = 198.51.100.1/32
PersistentKeepalive = 25
```

Then store it on the board, with the tunnel address that may update it:

```sh
../../tools/airctl/airctl -port "$PORT" -wifi credentials -wg tunnel.conf \
    -peer 198.51.100.1 -save
```

The board creates its private key on the first start and never sends it. `airctl`
prints the public key. Add it to the peer with the same preshared key and the address
of the board as allowed address. The board then reports `state=connected`. Delete
`tunnel.conf` afterwards.

`airctl -board` and `-update` work as above, with
`build-wireguard/portsprout_air_wireguard.bin`. `-erase-settings` also erases the private key.

## Change the service

A board refuses the image of the other service unless it has the settings for it. With
USB, `sprout` replaces the service and its settings.

The firmware can also change its service over the network. No tool in this repository
offers this yet. It has been tested in the emulator, without a login to a tailnet:

1. A manager sends the name of the next image, its own address in the next network and the
   settings: a WireGuard configuration, or a Tailscale auth key. The board stores them
   beside the current ones. For WireGuard it creates a private key and answers with the
   public key.
2. The board accepts one image of that service.
3. The new image runs. If the manager reaches it within ten minutes, the board erases the
   settings of the previous service. Otherwise the previous image returns with its settings,
   and those of the new service are erased.

## Limitations

- WireGuard: one peer, IPv4 only, no DNS inside the tunnel, no `ListenPort`.
- WireGuard: a crash restarts the board without a report, because a report would
  contain keys.
- Tailscale: four peers at a time. A peer that makes contact gets the slot of one
  that has been idle for 45 seconds. `-peer` reserves one slot.
- Transmit power is 11 dBm and aggregated reception is off, based on one board and one
  access point.
- Log output on the USB port can name peers. Do not publish it.
