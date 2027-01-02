# Hardened profile of Portsprout Air

A design for a board that protects its stored keys and its program against somebody who has
it in hand.

**Status:** a proposal. No image of this project has these protections, and an ordinary build
[stops with an error](../../firmware/air/main/bridge.c) if one of them is turned on. A
[test program](#evidence) runs the whole chain in Espressif's QEMU. No chip has been changed.

Every setting below writes eFuses at the first start. An eFuse cannot be reset: the chip
keeps the profile, and the key it trusts, for the rest of its life. Therefore the profile is
a build of its own, and neither `sprout` nor the web installer may offer it among the
ordinary choices.

## What it changes

| Attacker | Ordinary board | Hardened board |
| --- | --- | --- |
| Reads the flash over USB or from the chip | Gets [everything that is stored](../guides/end-of-use.md#what-the-board-reveals) | Gets encrypted data |
| Writes another program over USB | The board runs it | The board does not start it |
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

For ESP-IDF 6.1.1 and ESP32-C3 from revision 0.3, the first with Secure Boot v2. The exact
options are in [`sdkconfig.hardened`](../../firmware/air/test/update/sdkconfig.hardened).

| Protection | Choice | Written at the first start |
| --- | --- | --- |
| Secure Boot v2 | RSA-3072, the only scheme of this chip | Digests of the keys that signed the bootloader. Free key slots are revoked. JTAG is turned off |
| Download mode | Secure: no reading of flash or memory | One eFuse |
| Flash encryption | Release mode, key created by the chip | The key, unreadable for software, and the encryption counter |
| NVS encryption | Keys in a partition `nvs_keys`, which flash encryption protects | No eFuse. The firmware creates the keys |
| Anti-rollback | Security version of the image, 16 steps | Raised when an update is confirmed |

- The other scheme for NVS encryption derives its keys from an HMAC key in an eFuse. Secure
  Boot takes away the right to protect further eFuses from reading, so that key would have to
  be written earlier.
- `nvs_keys` needs 4 KiB at 0x12000, which is free in the
  [partition table](../../firmware/air/partitions.csv). The application slots do not move.
- The signed bootloader only fits before the partition table at 0x8000 without its log
  messages: 28,672 bytes and a signature sector of 4,096 bytes (build of the test program).
  It therefore says nothing if it refuses to start an image.
- The bootloader cannot be replaced by an update.
- A crash must restart the board without a report. The WireGuard image does this already. The
  Tailscale image prints registers and the stack over USB.

## Keys and versions

- At least two signing keys, **owner** and **spare**, sign the first bootloader. Up to three
  are possible, and none can be added later. Updates are signed with the owner key only.
- Both are created and used offline, on different media or hardware tokens, as with
  [signed updates](../guides/signed-updates.md#1-create-a-key). Neither comes near this
  repository, its workflow or a manager.
- **Owner key stolen:** sign an update with the spare key. When it runs, it revokes the stolen
  key with `esp_ota_revoke_secure_boot_public_key()`. A bootloader that both keys have signed
  still starts.
- **Both keys lost:** the board runs on without updates. **Both stolen:** replace the board.
- The automatic revocation of a key after a failed check stays off. It can disable a board.
- The keys of flash and NVS are different on each chip and exist only there. Nobody can back
  them up, and no tool may set the same one on several boards.
- The security version of ESP-IDF is the same number as `AIR_SECURITY_VERSION`, for both
  services. It rises only to lock out a version with a known defect. After 16 steps there are
  no more.

## Provisioning

1. Check the revision and that no protection is active. Erase the whole flash: existing
   settings are not converted.
2. Write the bootloader, signed with both keys, the partition table and the signed image.
3. Start the board once on a reliable power supply, and wait for the result.
4. The firmware compares the eFuses with the profile. Until they match it accepts no settings.
5. Only now send Wi-Fi credentials and VPN settings.

Espressif
[warns](https://docs.espressif.com/projects/esp-idf/en/v6.1.1/esp32c3/security/security-features-enablement-workflows.html)
that a loss of power while the protections are turned on can leave a chip that never starts
again. It recommends to write the eFuses from a computer instead. That needs a tool that
handles the flash key, so it is an [open decision](#open-decisions).

## Updates and recovery

| Event | Result |
| --- | --- |
| Loss of power during an update | The board starts its current version |
| The new version is not confirmed within ten minutes | The previous one returns. The eFuses have not changed yet |
| The new version is confirmed | The version in the eFuses rises, and older images no longer start |
| A confirmed version turns out to be defective | Install a newer one over the network |
| Neither slot starts | The board is lost. USB can no longer write a program that it accepts |

A security version should therefore rise only in a release that has run for some time with the
same number as before.

A lost board keeps its keys as far as the [limits](#limits) allow. Still
[remove its access and change the passphrases](../guides/end-of-use.md#a-lost-or-stolen-board):
the running board remains a member of the VPN. Before a board changes hands, the firmware has
to erase its settings and NVS keys itself, because no tool can do it over USB.

## Changes in the product

The firmware and the tools need these before an image with this profile is useful:

- A project name of its own, so that ordinary boards refuse the image and vice versa.
- The check of step 4, and the revocation of a key.
- A complete reset in the firmware. `sprout reset` erases the flash from the outside and
  refuses protected boards.
- New rules for the USB port. Today whoever has the board can replace its program, so these
  commands need no protection: read and replace the route, erase all settings, and name a
  manager for the current run. On a hardened board they would be a way around it.
- No crash report in the Tailscale image.

## Limits

- Espressif [AR2023-007](https://documentation.espressif.com/AR2023-007%20Security%20Advisory%20Concerning%20Bypassing%20Secure%20Boot%20and%20Flash%20Encryption%20using%20CPA%20and%20FI%20attack%20on%20ESP32-C3%20and%20ESP32-C6%20EN.html):
  measurements of the power consumption together with voltage glitches bypass flash encryption
  and Secure Boot on this chip. No revision corrects it. Different keys on each board keep the
  damage to one board.
- A running board holds its keys in memory. A defect in the firmware can reveal them.
- Encrypted flash can still be erased. NVS shows how many entries it has, and their sizes.
- RSA-3072 is not post-quantum. The ROM of the chip knows no other scheme, so a post-quantum
  signature could only be an additional check in the application.
- Nothing here changes the protection of the traffic, or replaces an encrypted protocol
  between the board and a host on the LAN.

## Evidence

`firmware/air/test/update/run.py --hardened` builds a
[test program](../../firmware/air/test/update) with the update code of the firmware and all
settings above, and starts it on an emulated chip of revision 0.3 whose eFuses are a file. The
signing keys exist only during the run. It checks:

- After the first start all protections are active, two keys are valid and the third slot is
  revoked.
- The board refuses an image that is cut off, unsigned, signed with another key, changed by
  one bit, of another project, with a lower version of the project, or with a lower version
  than the eFuses. It accepts a newer one that is signed with the spare key.
- After a loss of power during an update, and after an update that is not confirmed, the
  previous version runs and accepts the same update again.
- The eFuses rise with the confirmation, not before.
- A stored value survives all this. Neither it nor the bootloader nor the program is readable
  in the flash.

Without the option, the same cases run against the ordinary [signed
build](../guides/signed-updates.md).

Not tested: a real chip, the product images with this profile, memory and time that
encryption costs, the revocation of a key, a loss of power at the first start, and resistance
to physical attacks. QEMU does not show how a chip behaves electrically.

## Open decisions

- Whether the profile is worth a separate image, and for which use.
- Who holds the keys: each owner, as with signed updates, or the project for its releases.
- Whether the chip writes its eFuses itself or a computer does.
- Which board is used for the first test. It cannot return to the ordinary firmware.
