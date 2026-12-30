# Route one host with Tailscale

[Build the gateway and start both test pages](README.md) first. Use a fresh lab tailnet that you administer. The gateway runs Tailscale, the test computer runs only the two HTTP services.

This path uses Tailscale's hosted coordination service. For a self-managed option without a control plane, see [WireGuard](wireguard.md).

## 1. Join the gateway and laptop

On the gateway, use the [Linux installation guide](https://tailscale.com/docs/install/linux). One option is to download and inspect the official installer in a temporary directory.

```sh
work=$(mktemp -d)
curl -fsSL https://tailscale.com/install.sh -o "$work/tailscale-install.sh"
less "$work/tailscale-install.sh"
```

If the download succeeded and you trust the script, continue.

```sh
sh "$work/tailscale-install.sh"
sudo tailscale up
tailscale status
```

Open the sign-in link on your laptop. Install the [client](https://tailscale.com/download) on that laptop and join the same tailnet. Confirm that both machines appear in the admin console. Do not share sign-in links.

## 2. Limit access before advertising the route

In the admin console open **Access controls**. On a new, disposable test tailnet only, replace the default allow-all policy with the following minimal policy. Substitute your exact Tailscale login identity and the test host's LAN IP. A user identity covers all devices owned by that identity. Use a dedicated test identity.

```json
{
  "grants": [
    {
      "src": ["you@example.com"],
      "dst": ["192.0.2.20/32"],
      "ip": ["tcp:8080"]
    }
  ]
}
```

Use the editor's validation before saving. Grants and ACLs are additive. A broad rule left in place can also permit port 8081. Do not replace an existing team's policy or rely on Tailscale for your only management session while editing it.

## 3. Advertise and approve

Check the starting value on the gateway with `sysctl net.ipv4.ip_forward`. These steps assume it is 0 and the named sysctl file is unused. This lab uses IPv4 only.

```sh
echo 'net.ipv4.ip_forward = 1' | sudo tee /etc/sysctl.d/90-portsprout-lab.conf
sudo sysctl -p /etc/sysctl.d/90-portsprout-lab.conf
sudo tailscale set --advertise-routes=192.0.2.20/32
```

In **Machines**, find the gateway, open its menu, choose **Edit subnet routes**, check only the single host route and save. Leave subnet route masquerading at its default. No inbound port forward is required for this guide.

On a **Linux laptop**, enable acceptance of subnet routes with `sudo tailscale set --accept-routes=true`. On macOS, check that subnet routes are enabled in the client. A route tells the client where to send traffic. The policy determines which traffic is allowed.

## 4. Test and remove

Run the [three checks](verify.md) using the laptop's connect and disconnect controls. Test a new connection after rebooting the gateway.

On completion, withdraw the route on the gateway and sign out.

```sh
sudo tailscale set --advertise-routes=
sudo tailscale logout
```

Remove the lab machine, route approval and test policy from the admin console as appropriate. Restore the laptop's previous route preference. If this guide alone enabled forwarding on the dedicated gateway, undo that change.

```sh
sudo rm /etc/sysctl.d/90-portsprout-lab.conf
sudo sysctl -w net.ipv4.ip_forward=0
```

[Subnet router setup](https://tailscale.com/docs/features/subnet-routers/how-to/setup) · [Grants](https://tailscale.com/docs/reference/syntax/grants) · [Route injection](https://tailscale.com/docs/reference/route-injection)
