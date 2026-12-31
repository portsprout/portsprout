# Lost, stolen or handed over

What to do when a [Portsprout Air](../../firmware/air/README.md) leaves your hands, and how
to change its secrets. `sprout` has [three actions](../../tools/sprout/README.md#remove-or-reset-a-board)
that are easy to confuse: it can remove a board from its list, it can erase a board on USB,
and it cannot end the access of a board to the VPN.

## What the board reveals

Flash encryption and secure boot are off. Whoever has the board can copy the whole flash
over USB, without opening it and without a password. The copy contains:

| Service | Contents |
| --- | --- |
| Both | Names and passphrases of up to four Wi-Fi networks, tunnel addresses of the managers |
| Tailscale | Private keys of the node. Public keys, tunnel addresses, network addresses and the start of the names of up to 16 peers |
| WireGuard | Private key of the board, preshared key, public key, name and port of the peer, allowed addresses |

With this somebody can join the Wi-Fi networks, and can take the place of the board in the
VPN from another device until its access is removed. They reach what the policy of the
tailnet or the firewall of the peer allows the board. The private keys of the managers and
of the peers are not on the board.

A board that comes back can have another program. Install the firmware again before use.

## A lost or stolen board

1. [Remove its access to the VPN](#remove-the-access-to-the-vpn).
2. Change the passphrase of every Wi-Fi network that the board has known. The list of
   `sprout devices` shows only those that this computer gave it.
3. Give the remaining boards the [new passphrase](#change-the-wi-fi-passphrase).
4. Remove the board from the list with `sprout forget BOARD`.

A factory reset over the network does not exist. If the board comes back, run
`sprout reset` before it is set up again.

## Remove the access to the VPN

**Tailscale.** Open [Machines](https://login.tailscale.com/admin/machines) in the admin
console, find the board, by default `portsprout-air`, open its menu and choose **Remove**.
This needs the role of an administrator. The board
[loses its connection at once](https://tailscale.com/docs/features/access-control/device-management/how-to/remove).
If you created an auth key for the board, revoke it under **Settings**, **Keys**. If the
policy names the address of the board, remove it there too.

**WireGuard.** On the peer, delete the `[Peer]` section of the board from the
configuration. On Linux, this ends the access without a restart of the interface:

```sh
sudo wg set "$INTERFACE" peer "$BOARD_PUBLIC_KEY" remove
```

`sudo wg show` lists the public key beside the tunnel address of the board. The preshared key
belongs to this section only. If you used it for another peer as well, replace it there.

## Change the Wi-Fi passphrase

While the board is connected, from a computer that may manage it:

1. Run `sprout add-wifi BOARD` with the name of the network and the new passphrase. The
   board uses it from its next start on.
2. Change the passphrase in the access point.
3. Disconnect the board from its power supply and connect it again.

If the access point changed first, set up the board again over USB with `sprout`. A board
with WireGuard gets a new key by this.

## Change the keys

**Tailscale.** Run `sprout reset`, then set up the board with `sprout`. It joins the tailnet
as a new machine with a new login. Remove the old machine from the admin console.

**WireGuard.** Create a preshared key with `wg genpsk` on the peer and put it into the file
for the board. Run `sprout` and give it this file: the board erases its settings and creates a
new private key. Replace the public key and the preshared key in the configuration of the
peer.

Whoever has copied the flash still knows the Wi-Fi passphrases. Change these as well.

## Hand a board to someone else

1. [Remove its access to the VPN](#remove-the-access-to-the-vpn).
2. Connect it over USB and run `sprout reset`. It erases both services, and checks that the
   settings area reads as empty.
3. Remove it from the list. `sprout reset` offers this.
4. Delete backups of its flash and its WireGuard file. A backup contains all that is listed
   [above](#what-the-board-reveals), also after the reset.

The reset is enough against somebody who reads the flash over USB. It is not known to resist
an examination of the chip in a laboratory. If that matters, change the passphrases of the
Wi-Fi networks too, or do not hand over the board.

The new owner sets it up with `sprout`. The program stays on the board after a reset, and the
board cannot prove which program it is. The new owner should therefore install an image that
they trust.
