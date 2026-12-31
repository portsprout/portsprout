# sprout

A terminal program that installs Portsprout on ESP32-C3 boards over USB. It
identifies the board, saves a backup, writes the firmware and gives the board its
Wi-Fi network. For Tailscale it then shows the login link, for WireGuard the public
key of the board, and in both cases the state of the connection.

It has not been tried on a physical board. It is tested against a simulated board
and, in Espressif's QEMU, against the ROM code of the ESP32-C3 and against both
firmware images.

`sprout` replaces neither the network update nor the diagnostics of
[airctl](../airctl).

## Use

Build [the firmware](../../firmware/air/README.md#build) first. Then, from this
directory:

```sh
cargo run --release
```

It runs on macOS and Linux. On Linux the user needs access to the serial port, often
through the group `dialout` or `uucp`.

| Option | Effect |
| --- | --- |
| `--port PATH` | Uses this serial port and looks for no other |
| `--no-reset` | For a port without reset lines, such as an emulator in download mode |

Without `--port` it looks for the USB serial port that is built into the chip. The
firmware list offers the newest image of each service in the `firmware/*/build*`
directories around the working directory or the program. Any other application image
can be chosen by its path. The project name in an image tells which service it is. An
image of another service than the chosen one is refused, and so is one with an unknown
name.

The full layout needs 110 x 35 characters and a terminal that sets
`COLORTERM=truecolor`. A compact layout starts at 80 x 24. `NO_COLOR` removes all
colours.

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
connect, unlike an update with `airctl`.

## Backup

The backup is a copy of the whole flash. It contains the passphrase and the private
keys of a board that has been set up. The file
is readable only by its owner, and the suggested place is the home directory. To
restore it, where `$PORT` is the serial port:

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
`other`. `tests/qemu.rs` describes the tests with QEMU. `BLESS=1` rewrites the expected screens in `tests/screens.txt`.

## Third-party components

The code is under the [MIT license](../../LICENSE). `espflash` and its flasher stub
write the flash (MIT or Apache-2.0), `ratatui` draws the screens (MIT). `serialport`
is used unmodified under MPL-2.0. `assets/air.rgb` is derived from the
[product concepts](../../design/README.md) of this project.
