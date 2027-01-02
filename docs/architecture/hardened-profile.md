# Hardened profile of Portsprout Air

Portsprout Air has two profiles. **Standard** is easy to install, to develop for and to
recover. **Hardened** also protects the stored keys and the program against somebody who has
the board in hand. It is a choice for boards that run unattended, or for owners who accept
the consequences:

| | Standard | Hardened |
| --- | --- | --- |
| Chosen | By default | Only on request, in a procedure of its own |
| Writes eFuses, which cannot be undone | Never | Once, from a computer, when the board is set up |
| Program | Any | Only signed images |
| Recovery over USB | Always: every program can be replaced | Reset of the settings only. A board whose program does not start is lost |
| Way back to the other profile | | None |

**Status:** experimental, until an independent review. Only the standard profile exists for
boards. The firmware builds with the hardened profile for Espressif's QEMU only: with
`AIR_HARDENED`, [CMake](../../firmware/air/CMakeLists.txt) requires `AIR_EMULATED`, and the
[source](../../firmware/air/main/bridge.c) does not compile for a board if one of the
protections below is turned on. No chip has been changed.

## What it changes

| Attacker | Standard | Hardened |
| --- | --- | --- |
| Reads the flash over USB or from the chip | Gets [everything that is stored](../guides/end-of-use.md#what-the-board-reveals) | Gets encrypted data |
| Writes another program over USB | The board runs it | The port for this is closed |
| Controls a computer that the board is plugged into | Can do both of the above | Can switch the board off, and sees its [state](#usb-port) |
| Controls a manager, but not the signing key | Installs any firmware | Installs only signed images, and none below the version in the eFuses |
| Finds a defect in the running firmware | Full control | Reads what the firmware can read. Cannot make a changed program start |
| Has laboratory equipment | Full control | See [limits](#limits) |

## Stored secrets

All secrets are in the partition `nvs`. Flash encryption does not cover it, because NVS
handles its own pages. It needs NVS encryption in addition.

| Area and name | Contents | Secret |
| --- | --- | --- |
| `air`: `wifi`, `wifi1` to `wifi3` | Names and passphrases of Wi-Fi networks | Yes |
| `wg`: `key`, `config` | Private key of the board. Configuration with the preshared key | Yes |
| `microlink`: `machine_pri`, `wg_private`, `disco_pri` | Private keys of the Tailscale node | Yes |
| `tailscale`: `auth` | Auth key, from a change to Tailscale until its confirmation | Yes |
| `air`: managers and a pending change. `tailscale`: route. `ml_peers`: peers | Addresses and names | Private |

During a [change of the service](../../firmware/air/README.md#change-the-service) the
settings of both services are in these areas, also in `nvs`. There is no partition for core
dumps. A backup by `sprout` is a copy of the flash in clear text, and the profile does not
change existing ones.

## Settings

For ESP-IDF 6.1.1 and ESP32-C3 from revision 0.3, the first with Secure Boot v2. The options
are in [`sdkconfig.defaults`](../../firmware/air/hardened/sdkconfig.defaults), the eFuses in
[`provision.py`](../../firmware/air/hardened/provision.py).

| Protection | Choice | eFuses |
| --- | --- | --- |
| Secure Boot v2 | RSA-3072, the only scheme of this chip | Digests of the signing keys. Free key slots are revoked. JTAG is turned off |
| Flash encryption | Release mode, with a key of its own for each chip | The key, unreadable for software, and the encryption counter |
| NVS encryption | Keys in a partition `nvs_keys`, which flash encryption protects | None. ESP-IDF derives these keys from the flash key |
| Anti-rollback | Security version of the image, 16 steps | Raised when an update is confirmed. Nothing else on the board writes eFuses |
| Download mode | Turned off | The last one |

- ESP-IDF writes a constant into `nvs_keys` and reads it back through the decryption of the
  flash. The result is secret and different on each chip, but always the same on one chip. A
  reset therefore protects by erasing the settings, not by a new key. The other scheme needs an
  additional HMAC key in the eFuses, which would stay the same as well.
- The bootloader of ESP-IDF turns on missing protections by itself. A
  [check in front of it](../../firmware/air/hardened/guard/guard.c) stops instead, so a hardened
  image that is written to an ordinary board by mistake changes nothing there.
- With the flash key deleted, the download mode could no longer repair a board. It would only
  allow a connected computer to erase the flash, and so to destroy the board. Espressif
  recommends to turn it off if it is not needed.
- A crash must restart the board without a report. The WireGuard image does this already. The
  Tailscale image of the standard profile prints registers and the stack over USB.

### Room for the bootloader

The bootloader cannot be replaced by an update, and with Secure Boot it is more than twice as
large as the ordinary one. In front of the usual partition table at 0x8000 it only fits
without log messages, and then fills the space to the last sector. The hardened profile
therefore has a table of its own. A hardened board starts with an erased flash, so nothing has
to move.

| Address | Size | Contents |
| --- | --- | --- |
| 0x0 | 64 KiB | Bootloader: 45,056 bytes with its error messages and a sector of signatures. 20,480 bytes are free (test program, ESP-IDF 6.1.1) |
| 0x10000 | 4 KiB | Partition table |
| 0x11000 | 4 KiB | `nvs_keys` |
| 0x12000 | 8 KiB | `otadata` |
| 0x14000 | 24 KiB | `nvs` |
| 0x1a000 | 24 KiB | Free |
| 0x20000, 0x200000 | 1,920 KiB each | Applications, as in the standard profile |

The test fails if less than 16 KiB of the first 64 KiB are free. This is the reserve for
later versions of ESP-IDF and for more options.

## Keys and versions

A board trusts up to three signing keys. Whoever sets it up chooses them, and the choice is
final for this board:

| Choice | Installs |
| --- | --- |
| Keys of the project | Official releases |
| Keys of the owner | What the owner has built and signed |
| Both | Either of them |

- The project holds the keys of official releases offline. It never needs a key of an owner,
  and the tools must offer all three choices: an owner can always build, sign and install
  firmware without the project, if the board was set up for it.
- Each side has at least two keys, **owner** and **spare**, created and used offline and kept
  on different media or hardware tokens, as with
  [signed updates](../guides/signed-updates.md#1-create-a-key). A board that trusts both sides
  has no room for a second spare key. None of the keys comes near this repository, its workflow
  or a manager. The project has none yet.
- All trusted keys sign the bootloader. Updates are signed with the owner key only.
- **Owner key stolen:** sign an update with the spare key. When it runs, it revokes the stolen
  key with `esp_ota_revoke_secure_boot_public_key()`. A bootloader that both keys have signed
  still starts.
- **Both keys lost:** the board runs on without updates. **Both stolen:** replace the board.
- The automatic revocation of a key after a failed check stays off. It can disable a board.
- The security version of ESP-IDF is the same number as `AIR_SECURITY_VERSION`, for both
  services. It rises only to lock out a version with a known defect. After 16 steps there are
  no more.

## Provisioning

A computer writes the eFuses, with Espressif's tools, over USB. The installation of the
standard profile, `sprout` and the web installer never do this. Espressif
[recommends this way](https://docs.espressif.com/projects/esp-idf/en/v6.1.1/esp32c3/security/security-features-enablement-workflows.html)
because a loss of power while a chip protects itself can leave one that never starts again.

1. Check the revision, and that no protection is active. Show what will be irreversible, and
   ask for a confirmation that names the board.
2. Create a random flash key for this board. Encrypt the signed bootloader, the partition
   table and the signed image with it, and write them to an erased flash.
3. Write the eFuses in the order of `provision.py`. After a loss of power between two steps,
   the computer repeats them with the same files.
4. Start the board. The firmware [compares the eFuses](../../firmware/air/main/hardened.c) with
   the profile and reports the result as its state: 252 if only the download mode is left, 253
   if anything else is missing. It accepts no settings then. With the flash key, the computer
   can still correct the flash.
5. Turn off the download mode, and delete the flash key from the computer. Nobody can back up
   this key later, and no tool may use the same one for several boards.
6. Only now send Wi-Fi credentials and VPN settings.

Whoever keeps the flash key and gets hold of the board can read all its secrets. The computer
therefore holds the key in memory only, or on a medium that is erased.

## USB port

On a standard board whoever holds it can replace its program, so the commands over USB need no
protection. On a hardened board they would be a way around it. These rules take their place:

- **An empty board can be set up.** It has no secrets yet.
- **A board with settings accepts one command over USB: the reset.** It neither shows nor
  changes its settings. All changes come through the VPN from a manager.
- **The reset needs a finger on the BOOT button** while the command arrives. The computer that
  feeds the board cannot erase it alone.

| Command or message | Empty | During the setup | With settings |
| --- | --- | --- | --- |
| Managers, service, Wi-Fi network | Accepted | Refused | Refused |
| Read or replace the route | Refused | Refused | Refused |
| Reset | With the button | With the button | With the button |
| State of the connection | Shown | Shown | Shown |
| Tunnel address, signal, memory, public key | Shown | Shown | Not shown |
| Login link of Tailscale | | Shown | Not shown |
| Log and crash report | None | None | None |

The Wi-Fi network comes last and completes the settings. The setup ends with the next start. If
the board then finds settings without a network, it erases them, and is empty: whoever sets it
up next must not get its identity. The [rules](../../firmware/air/src/usb.rs) apply to an image
with this profile only.

A login link on a board with settings would let its holder
move the board, and its access to the LAN, to another tailnet. If the key of the node expires,
extend it at Tailscale or reset the board.

## Recovery

| Event | Result |
| --- | --- |
| Loss of power during the setup | Until the download mode is off: repeat the step |
| Loss of power during an update | The board starts its current version |
| The new version is not confirmed within ten minutes | The previous one returns. The eFuses have not changed yet |
| The new version is confirmed | The version in the eFuses rises, and older images no longer start |
| A confirmed version turns out to be defective | Install a newer one over the network |
| The Wi-Fi network or all managers are gone | Reset, and set the board up again. It gets new keys |
| Loss of power during a reset | The reset first erases `nvs_keys`, as a mark. If the next start finds it empty, it erases the settings before it does anything else |
| The key of the settings is damaged | The program starts without them, reports state 251 and accepts the reset only |
| The stored Wi-Fi network is damaged | The board erases all settings at its next start, and is empty |
| Neither slot starts | The board is lost. Nothing can write a program to it |

- A security version should rise only in a release that has run for some time with the same
  number as before.
- A lost board keeps its keys as far as the [limits](#limits) allow. Still
  [remove its access and change the passphrases](../guides/end-of-use.md#a-lost-or-stolen-board):
  the running board remains a member of the VPN.
- Before a board changes hands, reset it. Its signing keys stay, so the next owner depends on
  whoever holds them.

## Changes in the product

The firmware has the comparison of step 4, the rules for the USB port and the reset. An image
with this profile has a project name of its own, so that other boards refuse it and the other
way round. Still missing:

- The revocation of a key.
- A tool for the provisioning, and a `sprout` that knows hardened boards and their states. Now
  it refuses a board with protections, and cannot recognise one whose download mode is off.

## Limits

- Espressif [AR2023-007](https://documentation.espressif.com/AR2023-007%20Security%20Advisory%20Concerning%20Bypassing%20Secure%20Boot%20and%20Flash%20Encryption%20using%20CPA%20and%20FI%20attack%20on%20ESP32-C3%20and%20ESP32-C6%20EN.html):
  measurements of the power consumption together with voltage glitches bypass flash encryption
  and Secure Boot on this chip. No revision corrects it. Different keys on each board keep the
  damage to one board.
- A running board holds its keys in memory. A defect in the firmware can reveal them.
- The flash can still be erased or exchanged with a soldering iron. Its encryption does not
  recognise old contents: whoever has copied the flash of a board can write the copy back to the
  same board, also after a reset. NVS shows how many entries it has, and their sizes.
- RSA-3072 is not post-quantum. The ROM of the chip knows no other scheme, so a post-quantum
  signature could only be an additional check in the application.
- Nothing here changes the protection of the traffic, or replaces an encrypted protocol
  between the board and a host on the LAN.

## Evidence

`firmware/air/test/update/run.py --hardened` builds a
[test program](../../firmware/air/test/update) with the update code of the firmware and the
settings above, and runs it on an emulated chip of revision 0.3 whose eFuses are a file. The
signing keys and the flash key exist only during the run. It checks:

- The signed bootloader leaves the reserve free.
- On a chip without protections the bootloader stops and writes no eFuse.
- `provision.py` protects the chip with `espefuse`. The power fails after each step, and the
  next run completes the work. Before the download mode is turned off, `esptool` corrects a
  damaged flash. Afterwards `espefuse` gets no access.
- ESP-IDF confirms the release mode of Secure Boot and flash encryption. Two keys are valid and
  the third slot is revoked.
- The power fails during the first start, when the key of the settings or the first setting has
  been written. The next start is complete.
- The board refuses an image that is cut off, unsigned, signed with another key, changed by
  one bit, of another project, with a lower version of the project, or with a lower version
  than the eFuses. It accepts a newer one that is signed with the spare key.
- After a loss of power during an update, and after an update that is not confirmed, the
  previous version runs and accepts the same update again.
- The board writes no eFuse until an update is confirmed, and then only its version.
- A stored value survives all this. Neither it nor the bootloader nor the program is readable
  in the flash.

Without the option, the same cases run against the ordinary [signed
build](../guides/signed-updates.md).

`firmware/air/test/hardened.py` does the same with the firmware itself, once for each service.
Ethernet of QEMU takes the place of Wi-Fi, a strapping pin that of the button, and the board
reaches no network. The test sets the board up over its serial port, decrypts the flash with the
key of the run, and checks:

- The secrets of the [table](#stored-secrets) are in `nvs`: after the setup the Wi-Fi network,
  and the key and the configuration of WireGuard or the three private keys of Tailscale. With the
  option `--vpn`, [wgtest](../../tools/wgtest/README.md) connects to the WireGuard image and adds
  a second network and the auth key for a change to Tailscale.
- None of the values, nor a name or an area, is readable in the flash. In the decrypted flash,
  no stored value of 16 bytes or more is outside `nvs`.
- No secret is in the output of the board, from the first start to the last reset.
- The board refuses and stores nothing while the download mode is open, or if a protection is
  missing.
- With settings, the board shows its state and nothing else. It answers no command, and the
  secrets and the managers stay the same.
- The reset works with the button only. Afterwards nothing of the old contents of `nvs` is left.
- A reset and a first start that lost power after erasing or writing the key are completed by the
  next start. These states were written into the flash, not caused by a loss of power.
- With a damaged key the board accepts the reset only. With a damaged network it is empty and has
  a new identity.

The test fails if NVS encryption is left out, the button is ignored, a reset leaves the
settings, an address is shown, settings without a network stay, or a missing protection is
ignored.

The workflow runs all of this except `--vpn`.

Not tested: a real chip, a loss of power while an eFuse block is being written, a tailnet and
what its control server makes the board store, memory and time that encryption costs on a chip,
the revocation of a key, and resistance to physical attacks. QEMU does not show how a chip
behaves electrically.

## Before the first board

- An independent review of this design and of the handshake of the Tailscale image.
- The permission for a board that is given up for the test. It cannot return to the standard
  profile.
- Keys of the project, if the board is to run official releases.
