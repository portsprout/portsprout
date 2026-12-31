# Route one LAN host with Portsprout Air

An option of [Portsprout Air](../../firmware/air/README.md) gives tailnet peers access
to one IPv4 address on the board's Wi-Fi network, on listed TCP and UDP ports. The
[architecture](../architecture/tailscale-client.md#route-to-one-lan-host) describes what
it forwards.

**Status:** the first two checks in [step 4](#4-check) passed on one board in a tailnet. The
others were tested on a computer and in QEMU only. Use a lab network that you administer.

| Placeholder | Meaning |
| --- | --- |
| `<LAN_HOST>` | IPv4 address of the host, reserved in the router's DHCP server |
| `<PORT>` | A TCP port of that host to allow |
| `<OTHER_PORT>` | An open TCP port of that host that must stay blocked |
| `<CLIENT>` | Tailscale login or tag that gets access |

## 1. Build

Write the address to a file outside the repository. Images built with it contain the
address, so keep them private too.

```text
CONFIG_ML_HOST_ROUTER=y
CONFIG_ML_HOST_ROUTE="<LAN_HOST>/32"
CONFIG_ML_HOST_ROUTE_PORTS="tcp:<PORT>"
```

Up to eight ports can be listed, such as `"tcp:443, udp:53"`. From `firmware/air`, with
the paths of that file and of a private build directory:

```sh
idf.py -B "$PRIVATE_BUILD" -D SDKCONFIG="$PRIVATE_BUILD/sdkconfig" \
  -D IDF_TARGET=esp32c3 \
  -D SDKCONFIG_DEFAULTS="sdkconfig.defaults;$PRIVATE_FILE" build
```

An address or a list that is empty or invalid turns the route off. The board logs that
at startup and still joins the tailnet.

## 2. Limit access

Before the route is approved, add a grant for it in the tailnet policy:

```json
{
  "src": ["<CLIENT>"],
  "dst": ["<LAN_HOST>/32"],
  "ip": ["tcp:<PORT>"]
}
```

Grants are additive. A broader rule also applies, but the board forwards only the ports
in its own list. Keep the access of the reserved peer to the board, which updates need.

## 3. Install and approve

Install the image over the tailnet from the reserved peer, or by USB:

```sh
airctl -board "$BOARD_IP" -update "$PRIVATE_BUILD/portsprout_air.bin"
```

In the admin console, open the board under **Machines**, choose **Edit subnet routes**
and approve `<LAN_HOST>/32`. No other route should be offered. On a Linux client, run
`sudo tailscale set --accept-routes`.

## 4. Check

Use a client outside the LAN. Each denied check needs an allowed one next to it, so that
a stopped service does not look like a working rule.

| Check | Expected |
| --- | --- |
| Connect to `<LAN_HOST>` on `<PORT>` | Works |
| Connect to `<LAN_HOST>` on `<OTHER_PORT>`, with a grant for it | No connection |
| Connect to another host of the LAN | No connection |
| Connect from a peer without the grant | No connection |
| From the LAN, connect to a peer with the board as gateway | No connection |
| Remove the grant during a transfer | The transfer stops |
| Withdraw the approval during a transfer | The transfer stops |
| Block the board's internet access for more than five minutes, with a client on the LAN | The route stops, then returns |

A client on the same LAN that accepts routes also reaches the host through the board, not
directly.

`ping` and `traceroute` to the host never work. On the USB port, `ml_router` logs its
counters with the reason of each refusal, without addresses.

## 5. Remove

Withdraw the approval in the admin console and delete the grant. Then install an image
built without the private file.
