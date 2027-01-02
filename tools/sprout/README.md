# sprout

A terminal program that installs Portsprout on ESP32-C3 boards over USB. It
identifies the board, saves a backup, writes the firmware and gives the board its
Wi-Fi network. For Tailscale it then shows the login link, for WireGuard the public
key of the board, and in both cases the state of the connection.

It has been tried on one ESP32-C3 SuperMini from one macOS computer, see
[Test](#test). Otherwise it is tested against a simulated board and, in Espressif's
QEMU, against the ROM code of the ESP32-C3 and against both firmware images.

It also manages a board that runs, through its tunnel: state, updates, Wi-Fi networks
and the computers that may do this. The memory report and the USB uplink for development
are in [airctl](../airctl) only.

## Use

The guide installs images that were built on this computer. Build
[the firmware](../../firmware/air/README.md#build) first. Then, from this directory:

```sh
cargo run --release
```

It runs on macOS and Linux. The build needs a C compiler for the TLS library, unless it is
[without network access](#without-network-access). On Linux the user needs access to the serial port, often
through the group `dialout` or `uucp`.

| Option | Effect |
| --- | --- |
| `--port PATH` | Uses this serial port and looks for no other |
| `--no-reset` | For a port without reset lines, such as an emulator in download mode |
| `--private` | Starts with names, addresses and links hidden |
| `--light`, `--dark` | The background of the terminal. By default `sprout` asks the terminal |
| `--offline` | Sends no request to GitHub, with any command. See [Published versions](#published-versions) |

Without `--port` it looks for the USB serial port that is built into the chip. The
firmware list offers the newest image of each service in the `firmware/*/build*`
directories around the working directory or the program. Any other application image
can be chosen by its path. The project name in an image tells which service it is. An
image of another service than the chosen one is refused, and so is one with an unknown
name.

The window needs 80 x 24 characters. From 100 x 30 the steps stand beside the question.
The bottom line lists the keys that work at the moment. The background stays that of
the terminal, and every state has a sign or a word besides its colour. `NO_COLOR`
removes all colours.

For Tailscale, `sprout` proposes the tailnet address of this computer as the one that may
manage the board. Up to four can be given. Without any, the board is updated over USB only.

`p` hides the names of networks, addresses, serial numbers, public keys and login links
on the screen. It does not hide the paths of files. In a field it is a letter.

## The list of boards

```sh
sprout devices
```

shows the boards that this computer knows: state, signal, version, the networks it gave
them and whether an update is ready. A board gets into the list when its installation
over USB ends online, when a command of the next section reaches it, or with `+`. The
screen asks every board again each 30 seconds.

`u` updates the selected board, and `a` all boards with an update, one after the other.
The first failure ends the series. `v` shows the published versions with their dates and
the local build, and what each of them is to the version on the selected board.

If the output is not a terminal, `sprout devices` prints one line per board: name,
address, service, build, `answers` or `silent`, version and newest published version, with
tabs between them.

The list is in `$XDG_CONFIG_HOME/portsprout/devices` or `~/.config/portsprout/devices`,
readable only by its user. It holds names, tunnel addresses and names of networks, but no
passphrase and no key. Every computer has its own list.

## What counts as an update

A build identifier tells two images apart, but not which one is newer. `sprout` compares
[semantic versions](https://semver.org), which boards and images carry since version 0.1.0:

| The image is | When | Offered as an update |
| --- | --- | --- |
| Newer | Its version is higher | Yes, unless it is a pre-release or a build from a working tree, such as `0.2.0-dev` |
| Another build | It has the same version | No |
| Of unknown age | The board or the image has no version | No |
| Older | Its version is lower | No, and it has to be confirmed as older |
| Withdrawn | Its security version is lower | Never. The board refuses it too |
| For another service | Its project name differs | Never over the network |

Everything but the last two can be installed deliberately: on the page of versions, with
`v`, or with `sprout update BOARD VERSION`. The local build is the image that was built last
on this computer. It is in the same list and is never offered as an update if its version
ends with `-dev`. An image that carries the number of a release, but is not among the
published ones, is shown as an update only in the list. The update of all boards and
`sprout update BOARD` leave it out. Without a network, write `local` or a path after the
board.

An older version lacks later corrections, also of security problems, and may not know every
setting of the board.

A board can also lose or gain an option that was built into an image, such as the
[route to a LAN host](../../docs/guides/air-lan-host.md). `sprout` installs the image only
after a confirmation, and leaves the board out when all are updated, if

- the image lacks an option of the board,
- the board does not report its options, as before version 0.1.0,
- one of the two has an option that this `sprout` does not know, or
- the image has a route built in. The option does not say to which host, so two images with
  the same option can open different ones.

The question before an update of all boards names those that are left out, with the reason.

An update keeps the Wi-Fi networks, the managers and the identity of the board, which are
stored apart from the program.

## Published versions

`sprout` reads the [releases](../release/README.md) of this repository on GitHub. It offers
the newest stable one, lists pre-releases as such, and loads an image when it is installed.

GitHub sees the internet address of the computer, the time and the name `sprout`. The
request contains no token, no version of `sprout` and nothing about the computer or its
boards. `sprout` asks only

- while the list of boards is open and for `sprout devices`, at most once an hour, and not
  sooner than ten minutes after a failure,
- if a person wants it, with "Check again", `versions` or `update` without `local` or a
  path, at most once a minute.

With `--offline` it uses what is on the computer. Without a connection the list of boards
works as before, with the versions that are known already.

It accepts HTTPS and hosts of GitHub only, also after a redirect. An image is installed if
its size and SHA-256 are those of `release.json`, and if service, version, security version
and build inside the image are the same. This finds damage and mistakes. The releases are not
signed, so it does not protect against somebody who can publish in this repository.

The files are in `$XDG_CACHE_HOME/portsprout` or `~/.cache/portsprout`, readable only by the
user, and are checked again when they are used. The folder can be deleted at any time.

### Without network access

```sh
cargo build --release --no-default-features
```

This `sprout` has no TLS library and cannot ask GitHub. It uses versions that another one has
left in the folder above, builds in the `firmware` directories and files, and does everything
else as before. `sprout --version` says which kind it is.

Measured with Rust 1.101 for macOS on arm64: 4.4 MB with network access, 2.8 MB without.

## The page in the browser

```sh
sprout web
```

shows the guide through an installation and the list as a page in the browser of this
computer. It runs until Control-C is pressed. `--no-browser` only prints the file that
leads to the page, and `--port` and `--no-reset` work as in the terminal.

The page draws the way from this computer to each board as a line, and the page of a board
shows all of it: the VPN, the Wi-Fi network, the board and the
[services](#share-services-of-the-lan) that others in the VPN reach through it. What works is
lit. What does not answer is pale and says so in words as well.

Below the line, the page of a board names its version and what can replace it. It also leads
to the Wi-Fi networks, to the computers that may manage the board, and to an image from a
file. The page then says what the image is to the version on the board, and asks before it
installs it. "Take it to another place" gives the board the Wi-Fi network there before it is
unplugged here. "Versions" shows what is published.

Each service has a switch. Turning one on shows what others can reach then, and asks. Turning
one off needs no question. "Add a service" starts from a kind of service, such as Home
Assistant or a printer, fills in the usual port and says what others can do with it. It is
offered if the program on the board can share services. The states are those of
`sprout access`.

The page looks for a board on USB after "Set up a board" is pressed, since the program on
a board pauses while it is looked at. The installation goes on if the page is closed or
loaded again. A WireGuard file is chosen in the browser. For an installation over USB,
images and backups are paths on this computer. The page has no private mode.

Before a board is written, the page says what is lost and whether a backup exists. It also
offers a name for the list on this computer. The name of the board in its VPN is another one
and does not change.

The last page says that the board is connected only after this computer has an answer from
it through the tunnel. Until then it shows what the board reported over USB, and what to
check if the answer does not come.

The page can replace firmware, so it is closed to everyone else:

- The server listens on 127.0.0.1 only, on a free port. There is no option for another
  address.
- Every start makes a secret of 256 bits from the random source of the system. The page
  sends it with every request that reads or changes something. The server also checks
  the exact address in `Host` and `Origin`, and accepts changes only as JSON.
- The secret reaches the browser through a file that only the user can read, because
  the arguments of a program are visible to other users. The file is deleted at the end.
  The page takes the secret out of the address bar and keeps it until the tab is closed.
  The browser can keep the first address in its history.
- The server never returns a passphrase or a preshared key, and the page does not store
  what is typed.
- The page is part of the program. It loads nothing from another host, and its policy
  forbids inline scripts and styles. The program itself asks GitHub, not the browser. Links
  to a release open GitHub in a new tab.

It does not protect against other programs of the same user, or against extensions of
the browser. If the default program for HTML files is not a browser, open the file in
one. A browser that may not read temporary files, such as one in a sandbox, asks for the
address in the file instead.

## Manage a board over the network

```sh
sprout status
sprout versions
sprout update
sprout add-wifi
sprout managers portsprout-air "$THIS_COMPUTER" "$OTHER_COMPUTER"
```

The first argument is the name of the board in the list, its name in the tailnet or its
tunnel address, by default `portsprout-air`. A second board of a tailnet has another
name, which the admin console of the tailnet shows.

| Command | Effect |
| --- | --- |
| `status` | Shows state, signal, version, free memory and the [protection of the tunnel](#protection-of-the-tunnel). Any peer that reaches the board can ask |
| `versions` | Shows the published versions, and with a board what each of them is to the version on it |
| `update` | Installs [an update](#what-counts-as-an-update) if there is one. The number of a version after the board stands for that release, `local` for the image that was built last on this computer, and a path for that file. An older version needs `--downgrade`, and one that takes away an option of the board, or may do so, `--remove-options`. It waits until the board has restarted. If the new version cannot be reached, the board returns to the previous one after ten minutes |
| `add-wifi` | Adds a network, or changes the passphrase of a known one. The board uses it from its next start on. `sprout add-wifi < file` reads the name and the passphrase from two lines |
| `managers` | Shows the list of managers, or replaces it. The new list has to contain this computer |
| `rename` | Gives a board in the list of this computer another name |
| `forget` | Removes a board from the list of this computer. The board keeps running and keeps its access. See [the difference](#remove-or-reset-a-board) |

`add-wifi` and `managers` need firmware that knows them. An older version closes the
connection, and takes a list of several managers over USB for none.

### Protection of the tunnel

`status`, the list of boards and the page of a board show how the tunnel gets its keys. The
board says so itself. `sprout` does not conclude it from the service.

| Tunnel | Meaning |
| --- | --- |
| Hybrid (X25519 and ML-KEM-768) | The session of the board with this computer, in Tailscale |
| X25519 with a preshared key | Standard WireGuard, the session of the board with its server. This computer has a tunnel of its own to the server |
| Key exchange not known | The version on the board does not say it, or the board has no session with the address of this computer |
| Not connected | The board does not answer |

**Accepts** is the rule of the program on the board. It is there also if the session is not
known, and does not prove one. The list asks every 30 seconds. It forgets the last answer when a
board stops answering, and at the latest after a minute, also if the computer slept or no page
was open in between.

This covers the key exchange only. In both services the peers prove their identity with
X25519, and the connection from the board to a device on its LAN is not a part of the tunnel.

To compare with the other end, `tailscale status --json` on this computer has `Protocol`
with the value `wg-v1-ts-pqh-v1` for a hybrid session, from Tailscale 1.106.4 on. Its output
contains the names and addresses of the tailnet, so keep it private.

### Take a board to another place

Give the board the Wi-Fi of the new place while it is still connected at the old one:

```sh
sprout add-wifi cabin
```

Then unplug it, and plug it in there. In the page of a board, **Take it to another place**
does the same. The board tries a network only when it is there, so a wrong passphrase shows
then. It keeps the networks it had, up to four, and joins the old one again after it was
taken back. Name, tunnel address, keys and managers stay.
[Shared services](#share-services-of-the-lan) belong to one network, and stay closed on
every other one until they are shared there.

## Share services of the LAN

A Tailscale board can let others reach one device on its Wi-Fi network, on up to eight
listed TCP and UDP ports. The [firmware](../../firmware/air/README.md#route-to-one-lan-host)
has to be able to store a route. Nothing is shared until this is set.

```sh
sprout access cabin                                    # what is shared, and whether it is open
sprout access cabin allow "$ADDRESS" 443=Web udp:53    # share, add or rename ports of a device
sprout access cabin disable web                        # by name or port
sprout access cabin off                                # all of them, on brings them back
sprout access cabin verify
```

Before anything is opened, `sprout` shows the device, the ports and the network, and asks.
`--yes` answers for scripts. Closing needs no answer and holds at once. Only `clear` asks,
because it deletes the settings. The board restarts
for another device, and when the first service is turned on. Another device takes the place
of the one before. `remove` deletes services, and `clear` everything. The router of the
network is refused as a device unless `--router` is given.

The services belong to one Wi-Fi network, known by its name and its router. Elsewhere the
board keeps them closed, also on a network with the same name, passphrase and addresses.
To share there, confirm the network with `on` or `allow`. `--yes` does not cover this
without `--new-network`.

| `sprout access` says | Meaning |
| --- | --- |
| Turned off | The settings are kept, and nothing passes |
| Waiting for approval | The route has to be [approved](../../docs/guides/air-lan-host.md) in the admin console of the VPN |
| Closed | With the reason, such as another network or a silent VPN |
| Open | Nothing on the board stops the listed ports. A line below tells when the device last answered through the board. Whether it works for a certain person also depends on the rules of the VPN |

`verify` connects from this computer to each shared TCP port and to one port that is not
shared, and compares the counters of the board. A port counts as reached or refused only if
the board has seen the attempt. On the same network as the device nothing is shown, because
the connection does not need the board. UDP ports and other devices are not tested.

Turning a route off does not withdraw its approval in the admin console.

## Remove or reset a board

These are three different actions:

| Action | How | Effect |
| --- | --- | --- |
| Remove from this computer | `sprout forget BOARD` | Only the list of this computer changes. The board keeps running, and keeps its networks, keys and access |
| Remove its access to the VPN | Tailscale: in the [admin console](https://login.tailscale.com/admin/machines). WireGuard: in the configuration of the peer. `sprout` cannot do it | The board has no connection to the VPN any more. Its keys and Wi-Fi networks stay on it |
| Factory reset | `sprout reset`, with the board on USB | Erases the Wi-Fi networks, the managers, the tunnel settings, and the identity and keys of both services. The entry at the provider or the peer stays |

The guide for a [lost, stolen or handed over board](../../docs/guides/end-of-use.md) puts
them in order.

`sprout reset` shows the board and asks for the word `erase`. Anything else changes
nothing. `--yes` is for scripts and does not ask. `--port` and `--no-reset` work as in the
guide. Afterwards it says what remains to be done at the provider or the peer, and
offers to remove the board from the list.

It erases the settings area of the flash and checks that the area reads as empty. For
this the program on the board does not have to start, and its version does not matter. The
installed program stays, and the board starts as a new one. After an interruption, run it
again. A board with another program is refused, as is one with secure boot or flash
encryption.

There is no factory reset over the network.

## WireGuard

The board needs a file in the format of `wg-quick`, without a private key and with a
preshared key. The [firmware](../../firmware/air/README.md#wireguard-image) has an
example. The rules are those of `airctl`: a setting that the board would not follow is
an error with its line number.

The board creates its private key. When it has joined the Wi-Fi network, `sprout` shows
the public key and the address for the configuration of the peer, and waits until the
peer answers. The file is not needed after that.

A board that gets another Wi-Fi network or another file starts over and has a new
public key. An update keeps the key.

## Change the service

The settings on a board belong to one service. If the board has settings of the other
one, `sprout` says so and continues only if they are erased. This deletes the network
and the identity of the board: its private key, and for Tailscale the membership in the
tailnet. A backup is offered before anything is written.

## What is written

| Step | Contents | If it is interrupted |
| --- | --- | --- |
| 1 | The slot that is not in use, in blocks of 64 KB | A previous Portsprout version still starts |
| 2 | Erased settings, only if chosen | A previous Portsprout version still starts, without its settings |
| 3 | Bootloader and partition table, only if they differ | The board may not start until it is written again |
| 4 | The choice of the slot | The previous choice stays |

A board with another program has no version to return to. It may not start until the
installation is complete.

Every block is compared with the flash after it is written. An image is accepted if
it is for the ESP32-C3, its hash is right, it is a known service and it fits. Boards
with secure boot or flash encryption are refused.

The stored network and the node identity stay unless the settings are erased. The
other slot is overwritten by the next installation.

An installation over USB is not reverted automatically if the new version does not
connect, unlike an update over the network.

## Backup

The backup is a copy of the whole flash. It contains the passphrase and the private
keys of a board that has been set up. The file is readable only by its owner, and the
suggested place is the home directory. To restore it, where `$PORT` is the serial port:

```sh
esptool --chip esp32c3 --port "$PORT" write-flash 0 portsprout-backup.bin
```

After this a WireGuard peer refuses the board until it is added to the peer again. See
[Timestamps](../../docs/architecture/wireguard-client.md#timestamps-without-a-clock).

## Secrets

- The passphrase and the preshared key are neither displayed nor logged. An error in the
  WireGuard file names the line, never a value. The memory that `sprout` holds them in
  is overwritten after use. Copies in the terminal, the flashing library and the serial
  driver are not.
- `sprout` does not delete the WireGuard file, which contains the preshared key.
- The login link is shown but not logged. Opening it passes it to the browser as a
  program argument, which other users of the computer can see for a moment.
- The board stores the network and its keys unencrypted. See
  [Security](../../SECURITY.md#known-limitations).

## Test

```sh
cargo test --locked
cargo run --example board -- blank
cargo run -- --port "$SIMULATED_PORT" --no-reset
```

The example prints the port of a simulated board: `blank`, `tailscale`, `wireguard` or
`other`. `cargo run --example web` prints a command that starts `sprout web` with
simulated boards, a server that plays GitHub and a list of its own. `tests/qemu.rs` describes the tests with QEMU.
`BLESS=1` rewrites the expected screens in `tests/screens.txt`.

`python3 -m unittest discover tests/browser` opens the page in headless Chrome after
`cargo build --bins --examples`. Other browsers and real boards were not tried with it.

`sprout access` was tried with simulated boards only.

`sprout reset` was tried with simulated boards and, for both services, in the emulator, not
on a real board.

`sprout devices` updated a series of one real and one simulated board, with a third one
that did not answer.

`tests/hardware.rs` erases and writes a real board. Results of two runs with revision
0.4, macOS, and images of 1,095,104 and 814,080 bytes. The signal was about −83 dBm
before the first run and was not measured for the second:

| Step | First run | Second run |
| --- | --- | --- |
| Identify the board, four times in each run | 4.0 s | 3.9 to 4.0 s |
| Save and check 4 MB | 12.9 s | 12.7 s |
| Write the Tailscale image and the startup area | 8.9 s | 10.0 s |
| Write the WireGuard image, empty settings and the startup area | 8.1 s | 8.1 s |
| From the start of the board to the login link, with a new network | 5.1 s | 5.1 s |

Each run replaced WireGuard by Tailscale, updated it, and changed back to WireGuard. Two
writes were cut off after 320 KB in the tool, not by removing the cable. One was
continued. After the other the previous version started with its network. The login and
the peer were not part of the test.

## Third-party components

The code is under the [MIT license](../../LICENSE). `espflash` and its flasher stub
write the flash (MIT or Apache-2.0), `ratatui` draws the screens (MIT). `serialport`
is used unmodified under MPL-2.0. `rustix` (MIT, Apache-2.0 or Apache-2.0 with LLVM
exception) reads the answer of the terminal. The page contains the fonts Space Grotesk and
DM Mono under the SIL Open Font License 1.1, with their licences, from the
[design kit](../../design/README.md#fonts). Its server and its JSON are part of `sprout`:
they accept only what the page sends, and values that can be secret are overwritten after
use.

`ureq` asks GitHub (MIT or Apache-2.0). Its connection is encrypted by `rustls` (Apache-2.0,
ISC or MIT) with `aws-lc-rs` (ISC, Apache-2.0, MIT and BSD-3-Clause), and checked with the
certificates of Mozilla in `webpki-roots` (CDLA-Permissive-2.0). `serde_json` and `semver` (MIT
or Apache-2.0) read the releases.
