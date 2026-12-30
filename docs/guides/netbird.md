# Route one host with NetBird

[Build the gateway and start both test pages](README.md) first. Use a dedicated test account where you can create groups, networks and policies. You can use NetBird Cloud or an existing [self-hosted installation](https://docs.netbird.io/selfhosted/selfhosted-quickstart).

## 1. Connect the laptop and gateway

Install the [NetBird client](https://docs.netbird.io/get-started/install) on your laptop. Sign in to your test account. For self-hosting, select your management server on both devices.

On the gateway, follow [NetBird for Linux](https://docs.netbird.io/get-started/install/linux). To review the official installer before running it, use a temporary directory.

```sh
work=$(mktemp -d)
curl -fsSL https://pkgs.netbird.io/install.sh -o "$work/netbird-install.sh"
less "$work/netbird-install.sh"
```

If the download succeeded and you trust it, run the installer. Check the original forwarding state and record it for teardown.

```sh
sysctl net.ipv4.ip_forward net.ipv6.conf.all.forwarding
sh "$work/netbird-install.sh"
```

On a headless gateway, use interactive login via the printed sign-in URL if supported. For NetBird Cloud run `sudo netbird up`. For self-hosting use `sudo netbird up --management-url https://YOUR_MANAGEMENT_SERVER` instead. If your login flow requires a setup key, use a short-lived, single-use key and the [official headless instructions](https://docs.netbird.io/use-cases/remote-access/access-home-devices). Keep the key out of your shell history and Git.

Run `sudo netbird status`. Check that both peers are online in the same dashboard.

## 2. Create the network

1. Create a peer group named `lab-laptop`. Add only the remote laptop. Review any default broad peer-to-peer policy in this isolated test account. The test only needs access through the gateway, not to the gateway itself.
2. Go to **Networking → Network Routing → Networks**. Choose **Add Network** and name it `portsprout-lab`.
3. Choose **Add Resource**. Put the separate test computer's IP, `192.0.2.20/32`, in a new resource group called `lab-page`. Do not enter the gateway's address.
4. In the resource's access controls, create a one-way policy from `lab-laptop` to `lab-page`. Select **TCP** and enter **8080** as the only port. Save the resource and policy. Check that no other policy grants broader access.
5. On this network choose **Add Routing Peer**, select the gateway and leave masquerading enabled. The test computer will see the gateway's LAN IP as the source.

NetBird normally enables forwarding automatically on Linux. If traffic fails, check `sysctl net.ipv4.ip_forward` on the gateway and compare with the [routing peer requirements](https://docs.netbird.io/manage/networks/how-routing-peers-work). Confirm the laptop has selected the resource's route. Avoid legacy Network Routes for this walkthrough.

## 3. Test and remove

Use the laptop's connection switch for the [three checks](verify.md). Confirm the expected result again after a gateway reboot.

When finished, remove the lab policy, resource, routing peer assignment and network. Disconnect the gateway with `sudo netbird down`, remove the lab peers and groups from the dashboard, and revoke any unused setup key. If retiring this dedicated gateway, stop the NetBird service and restore only the forwarding settings changed by this experiment. Confirm the remote checks now fail.

[Networks and resources](https://docs.netbird.io/manage/networks) · [Remote access walkthrough](https://docs.netbird.io/use-cases/remote-access/access-home-devices)
