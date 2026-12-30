# Does the gateway actually work?

[Start here](README.md) · [WireGuard](wireguard.md) · [Tailscale](tailscale.md) · [NetBird](netbird.md)

The local baseline must already pass on both ports. Move the **client laptop** to a different network, such as a phone hotspot. Disconnect any Ethernet or Wi-Fi path back to the test LAN. Make sure the hotspot has a different subnet and that no other VPN is connected.

## Three checks

Run these commands from the **remote client** in each state below. Substitute the LAN computer's address. The requests use fresh connections and skip HTTP proxies.

```sh
curl --noproxy '*' -fsS --max-time 5 http://192.0.2.20:8080/check.txt
curl --noproxy '*' -fsS --max-time 5 http://192.0.2.20:8081/check.txt
```

| Client VPN | TCP 8080 | TCP 8081 |
| --- | --- | --- |
| Before connecting | No connection | No connection |
| Connected | Exactly `portsprout-ok` | No connection |
| After disconnecting | No connection | No connection |

A response of any kind on a blocked port, including an HTTP error, needs investigation. If the result is ambiguous, inspect the test servers' logs. Confirm that both pages still work **from the gateway** after testing. Otherwise a stopped page could look like a working access rule.

## If it fails

| Symptom | First check |
| --- | --- |
| Response with VPN off | Stop. Check for an overlapping LAN, another route or an exposed service. |
| No response while connected | Confirm the laptop has the host route, the gateway is online and the test host allows the gateway on TCP 8080. |
| Both pages reachable | Stop the VPN, review broad access policies and check for alternate paths. Do not deploy. |
| Only the gateway is reachable | Confirm the target address belongs to the second device. Check IP forwarding and the return path or masquerading. |
| Stops after reboot | Check the service status and whether forwarding, the address reservation and the access rules survived. |

On Linux use `ip route get 192.0.2.20` on the laptop. On macOS use `route -n get 192.0.2.20`. Inspect the interface before and after connecting.

## Finish the lab

1. Stop both test servers with Ctrl+C. Remove any temporary host firewall exceptions.
2. Follow the teardown section of the VPN guide. Revoke unused access and remove router port forwards.
3. Before trying a real service, replace the example address and port in **both** the route and the access rules. Keep application authentication enabled. Repeat the checks with a harmless request.

The test covers one IPv4 host and two TCP ports. It does not establish general network isolation, IPv6 behaviour, throughput or reliability. Use a separate lab before trusting any gateway on a production network.

## Share a result

[Open an issue](https://github.com/portsprout/portsprout/issues/new/choose) with a short report. Skip raw configuration files and logs.

```text
Board and OS version
VPN and client versions
Connection type
Both ports reachable locally before and after
Result with VPN off / on / off
Result after reboot
Steps that needed clarification
```

Keep keys, addresses, tokens, serial numbers, Wi-Fi names and identifying details private.
