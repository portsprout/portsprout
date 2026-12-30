# Route one host with WireGuard

[Build the gateway and start both test pages](README.md) first. This example uses a dedicated gateway, one laptop and a separate LAN computer. No coordination service or Portsprout account is involved.

**Check before starting.** You need a reachable public IPv4 address, a stable endpoint name or address and permission to forward one UDP port. If you are behind carrier-grade NAT without an inbound route, try [NetBird](netbird.md) or [Tailscale](tailscale.md).

This is a lab configuration for an otherwise unused Linux gateway. It blocks other forwarded traffic while active. Do not apply it to a shared server, home router, container host or a system that already routes traffic.

## 1. Prepare keys

Install the tools on the **gateway**.

```sh
sudo apt install wireguard-tools nftables
ip route get 192.0.2.20
sysctl net.ipv4.ip_forward
sudo nft list ruleset
```

Record the LAN interface shown after `dev`. The example assumes `eth0`. Use a fresh system with IP forwarding off, no competing firewall rules and no existing `wg-ps` interface or configuration. The tunnel range `10.77.42.0/24` must not overlap either LAN.

On the **laptop**, install the [WireGuard app](https://www.wireguard.com/install/). Create an empty tunnel so the app generates a key pair. Keep the private key in place. Copy the laptop's **public** key to use on the gateway. For a Linux laptop with the command-line tools, use the same local key generation approach as below, but omit the gateway's firewall hooks.

On the **gateway**, the following creates a private configuration file and prints only its public key. If the file exists, stop and check why.

```sh
sudo install -d -m 700 /etc/wireguard
sudo sh -eu <<'KEYS'
umask 077
cd /etc/wireguard
test ! -e wg-ps.conf
key=$(wg genkey)
printf '[Interface]\nPrivateKey = %s\n' "$key" > wg-ps.conf
printf '%s\n' "$key" | wg pubkey
KEYS
```

Save the printed public key for the laptop. Never post private keys, QR codes or configuration files.

## 2. Restrict the gateway

On the gateway, use `sudoedit /etc/wireguard/portsprout.nft` to create the file below. Replace every occurrence of the LAN interface if it differs. Substitute the actual test host IP everywhere.

```nft
table inet portsprout_lab {
    chain input {
        type filter hook input priority filter; policy accept;
        iifname "wg-ps" drop
    }
    chain forward {
        type filter hook forward priority filter; policy drop;
        iifname "wg-ps" oifname "eth0" ip saddr 10.77.42.2 ip daddr 192.0.2.20 tcp dport 8080 ct state { new, established } accept
        iifname "eth0" oifname "wg-ps" ip saddr 192.0.2.20 ip daddr 10.77.42.2 tcp sport 8080 ct state established accept
    }
    chain postrouting {
        type nat hook postrouting priority srcnat; policy accept;
        oifname "eth0" ip saddr 10.77.42.2 ip daddr 192.0.2.20 tcp dport 8080 masquerade
    }
}
```

This blocks access to the gateway itself through the tunnel and permits only the test service through the gateway. Masquerading makes the test host reply to the gateway. It does not configure protection for other services on the gateway's LAN interface.

Check the rules without applying them. **Stop if this returns an error.**

```sh
sudo nft --check --file /etc/wireguard/portsprout.nft
```

Run `sudoedit /etc/wireguard/wg-ps.conf`. Append the lines below **after** the existing private key, replacing the placeholder with the laptop's public key.

```ini
Address = 10.77.42.1/24
ListenPort = 51820
PreUp = nft -f /etc/wireguard/portsprout.nft
PostUp = sysctl -w net.ipv4.ip_forward=1
PreDown = sysctl -w net.ipv4.ip_forward=0
PostDown = nft delete table inet portsprout_lab

[Peer]
PublicKey = REPLACE_WITH_LAPTOP_PUBLIC_KEY
AllowedIPs = 10.77.42.2/32
```

Start the interface once for testing. Check that the filtering table exists before proceeding. If startup fails, correct the configuration and check for a leftover table before trying again.

```sh
sudo systemctl start wg-quick@wg-ps
sudo nft list table inet portsprout_lab
sudo wg show wg-ps
```

On the internet router forward **UDP 51820 only** to the gateway's reserved address, `192.0.2.10`, on that same port. Never place the gateway in a router's DMZ or forward the web ports.

## 3. Connect the laptop

Keep the laptop's generated `[Interface]` and `PrivateKey` lines. Add the following underneath. Substitute the **gateway's public key** and your internet router's public address or DNS name. The example domain cannot connect.

```ini
Address = 10.77.42.2/32

[Peer]
PublicKey = REPLACE_WITH_GATEWAY_PUBLIC_KEY
Endpoint = gateway.example.org:51820
AllowedIPs = 192.0.2.20/32
```

On a Linux client using wg-quick, save the config as a root-only file at `/etc/wireguard/wg-ps.conf`. Use `sudo wg-quick up wg-ps` and `sudo wg-quick down wg-ps` to connect and disconnect. Other clients can use the app's switch.

## 4. Verify and tear down

Run the [three checks](verify.md) from another network. After the allowed request, check for a recent handshake with `sudo wg show wg-ps` on the gateway. A handshake confirms the tunnel. Getting the expected page confirms the remote service is reachable.

To test a reboot, first enable the service with `sudo systemctl enable wg-quick@wg-ps`. Reboot locally and repeat all checks. This file assumes sole ownership of IPv4 forwarding on a dedicated test machine.

After the experiment, disconnect the laptop, remove the router's UDP port forward, then run these on the gateway.

```sh
sudo systemctl disable --now wg-quick@wg-ps
sysctl net.ipv4.ip_forward
sudo nft list tables
```

Confirm forwarding is back to 0 and `portsprout_lab` is absent. If startup failed after loading the table, verify `wg-ps` is down first. Restore forwarding to its original value of 0, then remove only the lab table with `sudo nft delete table inet portsprout_lab` if it is still present. Retire the test keys when finished.

[WireGuard quick start](https://www.wireguard.com/quickstart/) · [wg-quick manual](https://manpages.debian.org/trixie/wireguard-tools/wg-quick.8.en.html) · [nftables manual](https://netfilter.org/projects/nftables/manpage.html)
