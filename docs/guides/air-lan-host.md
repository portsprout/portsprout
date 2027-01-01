# Route one LAN host with Portsprout Air

The Tailscale image of [Portsprout Air](../../firmware/air/README.md) can give tailnet
peers access to one IPv4 address on the board's Wi-Fi network, on up to eight listed TCP
and UDP ports. The [architecture](../architecture/tailscale-client.md#route-to-one-lan-host)
describes what it forwards.

**Status: incomplete.** The firmware stores and applies the route, but no tool in this
repository can send it to the board yet. Step 1 therefore needs a client of your own. The
stored route was tested on a computer only. An earlier version, with the address
built in, passed the first two checks in [step 4](#4-check) on one board. Use a lab network
that you administer.

| Placeholder | Meaning |
| --- | --- |
| `<LAN_HOST>` | Private IPv4 address of the host, reserved in the router's DHCP server |
| `<PORT>` | A TCP port of that host to allow |
| `<OTHER_PORT>` | An open TCP port of that host that must stay blocked |
| `<CLIENT>` | Tailscale login or tag that gets access |

## 1. Store the route

A manager of the board sends request `R` to TCP port 7777 of its tailnet address. The
[record](../../firmware/air/README.md#record-of-the-route) has the address, the ports, and
the name and gateway of the Wi-Fi network that the board reports in its answer. The board
has to be on that network. It answers, restarts, and then offers the route.

Sending that name and gateway confirms the network. Check first that the board is in the
right place: it cannot tell your network from one with a copied name and gateway address.
After the router was replaced the route is closed, until a manager confirms the new one.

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
in its own list.

Keep the access of the managers to TCP port 7777 of the board, which changes need, and
give it to nobody else. The board serves one client at a time there, so another peer
could hold the port and keep the managers from turning the route off. Withdrawing the
approval in the admin console works in any case.

## 3. Approve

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
| Remove the port from the record during a transfer | The transfer stops |
| Block the board's internet access for more than five minutes, with a client on the LAN | The route stops, then returns |
| Move the board to another Wi-Fi network, and back | The route stops, then returns |

A client on the same LAN that accepts routes also reaches the host through the board, not
directly.

`ping` and `traceroute` to the host never work. On the USB port, `ml_router` logs its
counters with the reason of each refusal, without addresses.

## 5. Remove

Send a record that is off, or an empty one. The route closes at once. Then withdraw the
approval in the admin console and delete the grant: the board offers the address until it
restarts, and the console remembers the approval.
