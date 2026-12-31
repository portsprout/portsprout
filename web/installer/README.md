# Installer page

A web page that installs Portsprout on an ESP32-C3 board over USB, from the browser and
without other software. It identifies the board, offers a backup, writes the firmware,
gives the board its Wi-Fi network and shows the login link of Tailscale or the public key
for WireGuard. It does the first installation only. Everything over the network, such as
updates, is in [sprout](../../tools/sprout/README.md).

**Status:** experimental and not published. It has been tested with simulated and emulated
boards only, see [Test](#test). No real board has been tried.

## Who has to be trusted

Whoever controls the host of the page controls what is installed on the boards of its
visitors, and sees what they type if the page is changed. The page compares each file with
the SHA-256 in `releases.json`, which comes from the same host. This checksum finds damaged
files. It does not show who made them.

**The images are not signed yet.** Before the page is offered to others, images need a
signature with a key that the host does not have, and a way to check it that does not
depend on the host.

## Build

The page needs the pinned Rust toolchain and Python 3.9 or later. From the root of the
repository:

```sh
python3 web/installer/build.py /tmp/installer "$RELEASE" "$OLDER_RELEASE" firmware/air/build
python3 web/installer/serve.py /tmp/installer
```

This serves the page on `http://localhost:8080`. The first argument of `build.py` is a new
or empty folder. Each of the others is one of these:

| Folder | On the page |
| --- | --- |
| The files of a release, with its `release.json` and `NOTICES.txt` | Its version |
| A [build of the firmware](../../firmware/air/README.md#build) with one image | "Local build" and the start of its hash. It has no version number |

Without them the page says that it has nothing to install. The build refuses an image that
sprout would refuse, and a release whose files differ from its `release.json` or say
something else about themselves.

A release brings the notices of its components. For a local build the page gets the
[list of components](../../firmware/air/THIRD_PARTY.md) and not the license texts that it
names. Do not publish a page with a local build.

## Versions

`releases.json` holds `format`, `releases` with the contents of each `release.json`, the
newest first, and `local` with the images of local builds. The files are in
`images/<version>/` and `images/local/`.

The page proposes the newest version without a suffix. Older versions and pre-releases are
behind "Choose another version". Before anything is written, the page loads the bootloader,
the partition table and the image of the chosen version and service, and no other. It
compares size and SHA-256 with the list, and the list with the service, build, version and
security version inside the image. After that the installation needs no network.

The page does not offer an image with a lower
[security version](../../docs/guides/signed-updates.md#security-version) than the program
on the board, which the board would refuse as an update. Over USB the board cannot refuse
it: sprout and esptool can still write one.

## Host

The folder holds static files. Any host can serve it, also in a subfolder, that uses HTTPS
and sends the headers in `_headers`, a format that Cloudflare Pages and Netlify read. Other
hosts need the same headers in their own configuration. `index.html` repeats the content
security policy, except for `frame-ancestors`, which works only as a header.

| Header | Effect |
| --- | --- |
| `Content-Security-Policy` | Only files of the page itself. No inline script or style, no form, no frame, and no text as HTML (Trusted Types). `wasm-unsafe-eval` allows the page to compile `rules.wasm` |
| `Permissions-Policy` | Serial ports for the page itself only |
| `Strict-Transport-Security` | HTTPS for a year |
| Others | No sniffing of types, no referrer, isolation from other origins, no old copies |

## Browsers

The page needs Web Serial: Chrome or Edge from version 89, Firefox from version 151, on a
computer. Another browser gets an explanation and a link to sprout. The layout needs
`:has()`, which Chrome and Edge have from version 105. Only headless Chrome has been tested.

If the page is closed after the board was identified, the board stays in download mode
until it is restarted with its RST button or its cable.

## What is written

The rules are the modules of sprout, compiled to WebAssembly: checks of the image, the
layout of the flash, [the order of writing](../../tools/sprout/README.md#what-is-written),
the frames and the WireGuard file. Differences from sprout:

- The backup goes to the download folder of the browser, with the usual permissions of a
  file. Only the user can tell whether it was saved.
- The page registers no computer that may manage the board. It can be updated over USB
  only, until sprout installs it with one.
- The board can only get images of the list.
- The page cannot reach the board through its tunnel. The last page names what the board
  has reported and what a person can try.

## Secrets

- The Wi-Fi password and the preshared key go to the USB port and nowhere else. They are
  not stored or logged. The page overwrites its own copies when the board has them. Copies
  in the browser, such as the value of the field, cannot be overwritten.
- The page uses no cookies, no storage, no accounts, no analytics and no other host.
- Text from the board is shown as text only. The login link opens only if it is HTTPS.
- A backup can contain passwords and private keys.

## Test

```sh
(cd web/installer/rules && cargo test --locked)
(cd web/installer/test && python3 -m unittest)
```

The second command needs Chrome, whose path `CHROME` can give. It builds the page with
invented releases and goes through it in headless Chrome. `test/serial.js` takes the place
of `navigator.serial` and fails like the browser, for example without a click of the user.
Behind it are the reset logic of the USB port and the simulated board of sprout. The
commands to the board are checked for what a real chip refuses: sizes, checksums, order,
and commands of the flasher stub before it runs.

With QEMU, the board runs the ROM code of the ESP32-C3 and gets a real image. QEMU has no
radio, so that the image and the bootloader of a build with `-D AIR_EMULATED=ON` take their
place before the first start. This takes several minutes:

```sh
QEMU=qemu-system-riscv32 AIR_BUILD=/tmp/air-wireguard AIR_EMULATED=/tmp/air-emulated \
    python3 -m unittest test_page.Emulator
```

Not covered: the USB port of a real board, its resets, the timing of its flash, the window
of the browser that lists the ports, and other browsers.

## Parts

| Path | Contents |
| --- | --- |
| `rules/` | The modules of sprout with an interface for the page |
| `page/board.js` | The port: flash through esptool-js, talk with the program |
| `page/images.js` | The list of versions, and the files of the chosen one |
| `page/flow.js` | The state of the installation, without words or elements |
| `page/pages.js` | The words for each state |
| `vendor/esptool-js/` | The [flashing library](vendor/esptool-js/README.md) of Espressif |

Layout, style and drawing are `view.js`, `way.js`, `style.css` and a part of `index.html` in
`tools/sprout/web`. `build.py` copies them, so that a change there also changes this page.

The code is under the [MIT license](../../LICENSE), esptool-js under Apache-2.0, and the
crates in the rules under MIT or Apache-2.0. The [fonts](../../design/README.md#fonts) are
under the SIL Open Font License 1.1. The build copies the license texts next to the page.
