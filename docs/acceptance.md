# Release acceptance

What a release of [Portsprout Air](../firmware/air/README.md) and
[sprout](../tools/sprout/README.md) has to do, what tests it, and what is open. Copy the
[record](#record) for each release and fill it in.

## Levels

A result counts for its own level only. A simulated result is never a result of a board.

| Level | What runs | What it cannot show |
| --- | --- | --- |
| Automated | Parts of the firmware on the computer, or `sprout` against a simulated board: a program that speaks the protocol of the chip | The firmware image, the chip, radio, USB |
| Emulator | An image in [Espressif's QEMU](https://github.com/espressif/qemu) | Wi-Fi, USB, timing and memory of a board, a login to a tailnet |
| Board | The image of the release on an ESP32-C3 | Other revisions, antennas and access points |

"None" means that no test or no published result exists. It does not mean that the case
fails.

## Run the tests

Automated tests, which also run in [the workflow](../.github/workflows/checks.yml), are
under [Checks](../CONTRIBUTING.md#checks). The tests of the route are in the last step of
the workflow. The emulator needs ESP-IDF, `MICROLINK_DIR` for Tailscale, and builds of the
commit to be released, from the root of the repository:

```sh
export QEMU=qemu-system-riscv32
build() { idf.py -C firmware/air -B "/tmp/$1" -D SDKCONFIG="/tmp/$1/sdkconfig" \
    -D IDF_TARGET=esp32c3 -D AIR_SERVICE="$2" -D AIR_EMULATED="$3" build; }
build air-tailscale tailscale OFF
build air-wireguard wireguard OFF
build air-tailscale-emulated tailscale ON
build air-wireguard-emulated wireguard ON

cd tools/sprout
for s in tailscale wireguard; do
    AIR_BUILD=/tmp/air-$s cargo test --locked --test qemu installs -- --ignored
    AIR_BUILD=/tmp/air-$s-emulated cargo test --locked --test qemu gets -- --ignored
done
```

`firmware/air/test/update/run.py` needs the emulator too and is part of the workflow. The
tests of [wgtest](../tools/wgtest/README.md) that start with `TestBoard` run in the emulator,
in spite of their name. Neither they nor the commands above are part of the workflow.

For the first test on a board, use one without settings that are needed. The test
erases it. `wifi.txt` holds a name and a passphrase in two lines and stays outside the
repository. `AIR_BUILD` and `AIR_WIREGUARD_BUILD` are absolute paths of the two builds
without `AIR_EMULATED`:

```sh
AIR_BUILD=/tmp/air-tailscale AIR_WIREGUARD_BUILD=/tmp/air-wireguard SPROUT_WIFI=wifi.txt \
    cargo test --release --test hardware -- --ignored --nocapture
```

## Scenarios

Files with tests:

| Name | File |
| --- | --- |
| `simulated`, `flash`, `app`, `link`, `web`, `remote`, `fleet`, `reset`, `qemu`, `hardware` | `tools/sprout/tests/NAME.rs` |
| `air` | `firmware/air/src/tests.rs` |
| `wg-node` | `crates/wg-node/tests/node.rs` and `parts.rs` |
| `wgtest` | `tools/wgtest/*_test.go` |
| `storage`, `update` | `firmware/air/test/storage`, `firmware/air/test/update` |
| `listen` | `firmware/air/test/test_listen.c` |
| `router`, `filter`, `peer_slots`, `wg_hybrid` | `test/host/test_NAME.c`, which [the patch](../firmware/air/patches/microlink.patch) adds to MicroLink |

Results on a board are from the [benchmark](benchmarks/air-tailscale.md), the
[test of sprout](../tools/sprout/README.md#test) and the
[Tailscale client](architecture/tailscale-client.md#open-limitations), each from one board.

### 1. Blank board

- **Expected:** `sprout` writes the image, the bootloader and the table, and chooses the slot
  last. The board gets its network and shows a login link (Tailscale) or its public key
  (WireGuard).
- **Automated:** `simulated: a_blank_board_gets_online`,
  `flash: a_blank_board_gets_everything_and_the_choice_of_the_slot_last`,
  `web: a_new_board_is_set_up`. All for Tailscale. WireGuard: the pages with
  `app: a_wireguard_board_gets_its_tunnel_and_shows_its_key`. From end to end only the change from
  Tailscale is tested, see 2.
- **Emulator:** both services, in two parts: `qemu: installs_updates_and_saves_in_the_emulator`
  and `qemu: gets_its_settings_in_the_emulator`.
- **Board:** none that started with an empty flash.
- **By hand:** `esptool --chip esp32c3 --port "$PORT" erase-flash`, then `sprout`.

### 2. Existing Portsprout installation

- **Expected:** the image goes to the other slot. Networks, managers and identity stay, and so
  does the previous version. A change of the service erases the settings, after a question.
- **Automated:** `simulated: an_update_keeps_network_and_previous_version`,
  `simulated: a_wireguard_update_keeps_the_settings`, `simulated: a_board_changes_to_wireguard`,
  `flash: the_settings_of_another_service_are_erased_only_with_consent`.
- **Emulator:** the slots with `qemu: installs_updates_and_saves_in_the_emulator`, without
  settings.
- **Board:** Tailscale updated, changed to WireGuard and back, in two runs. An update of the
  WireGuard image over USB: none.
- **By hand:** `hardware: installs_on_a_board`. Then run `sprout` on a board that is online and
  compare its address or public key before and after.

### 3. Replacement of other firmware

- **Expected:** `sprout` names what it finds, offers a backup and replaces the partition table.
- **Automated:** the plan with `flash: another_program_is_replaced_with_its_partition_table`, the
  questions with `app: settings_of_other_programs_are_not_erased_silently`, every
  interruption with `flash: an_interrupted_installation_can_be_repeated`. None from end to end.
- **Emulator:** none.
- **Board:** none.
- **Open:** boards with secure boot or flash encryption are refused and were never tried.
- **By hand:** write an example of ESP-IDF first, then run `sprout`.

### 4. Backup and restoration

- **Expected:** the file equals the flash, only its user can read it, and an incomplete file does
  not stay. Restored, the board has its earlier program and settings. A WireGuard board can
  then be [refused by its peer](architecture/wireguard-client.md) for a time.
- **Automated:** `simulated: a_backup_is_complete_and_private`,
  `simulated: a_backup_from_a_board_that_is_lost_leaves_no_file`,
  `app: faults_lead_back_to_a_useful_step`. Restoration: none.
- **Emulator:** backup with `qemu: installs_updates_and_saves_in_the_emulator`. Restoration: none.
- **Board:** 4 MB saved and checked in two runs. Restoration: none.
- **Open:** `sprout` does not restore. [esptool](../tools/sprout/README.md) does.
- **By hand:** save, install, restore, save again. `cmp` finds no difference if the board
  did not start in between.

### 5. Invalid Wi-Fi credentials

- **Expected:** `sprout` says that the board cannot join and why, and takes another passphrase
  without writing the image again.
- **Automated:** `simulated: a_wrong_passphrase_is_replaced`,
  `app: a_wrong_passphrase_can_be_corrected`,
  `link: the_reason_of_a_failed_connection_is_found_in_the_log`,
  `air: wifi_credentials_are_bounded`, `air: the_networks_take_turns`.
- **Emulator:** none. It has no Wi-Fi.
- **Board:** none.
- **By hand:** a wrong passphrase, then a name that does not exist, then the right ones.

### 6. USB disconnected during installation

- **Expected:** an update leaves the version that runs untouched until the slot is chosen. Without
  a previous version the installation can be repeated. `sprout` says which of the two is true.
- **Automated:** `simulated: an_interrupted_write_can_be_repeated`,
  `flash: an_update_never_touches_the_version_that_runs`,
  `flash: an_interrupted_installation_can_be_repeated`,
  `app: a_failed_write_says_what_is_true`.
- **Emulator:** none.
- **Board:** two writes ended by the tool after 320 KB. One was continued, and after the other
  the previous version started. Cable removed: none.
- **By hand:** remove the cable while the image is written, and again while the startup area is
  written. Repeat with an empty board.

### 7. Power interruption

- **Expected:** after any loss of power the board has the old or the new settings, and one image
  that starts.
- **Automated:** `air: a_loss_of_power_at_any_write_leaves_one_working_service`,
  `air: a_loss_of_power_leaves_the_old_or_the_new_managers`, and `storage` with the storage code
  of ESP-IDF on the computer.
- **Emulator:** restarts of the WireGuard image with `wgtest: TestBoardExchange`, and during a
  change of the service with `wgtest: TestBoardChange`. Tailscale: none with a connection.
- **Board:** a Tailscale board was disconnected and reached its tailnet again. Power lost
  while it writes: none.
- **By hand:** remove the power of a board that is online, and again right after `sprout add-wifi`.

### 8. Successful VPN registration

- **Expected:** Tailscale: the board appears in the tailnet after the login and keeps its identity.
  WireGuard: it connects after its key was added to the peer. `sprout` shows the key exchange
  that the board reports for its session.
- **Automated:** the messages with `simulated: a_blank_board_gets_online` and
  `simulated: a_board_changes_to_wireguard`. The key exchange with
  `remote: a_board_says_how_its_tunnel_is_protected` and
  `fleet: the_tunnel_is_described_only_while_the_board_answers`. That it ends with the session
  with `fleet: an_old_answer_does_not_count`, `peer_slots` and `wg_hybrid`. The WireGuard
  protocol with `wgtest: TestHostExchange` and `wg-node: a_restarted_node_connects_again`. Tailscale against
  a control server: none.
- **Emulator:** WireGuard with `wgtest: TestBoardExchange`. Tailscale: none.
- **Board:** Tailscale registered with an interactive login and kept its identity after an update.
  WireGuard with a peer: none. The report of the key exchange: none.
- **By hand:** set the board up, open the link or add the key, then `ping` it and run
  `sprout status`. With Tailscale compare `Tunnel` with `Protocol` in the output of
  `tailscale status --json`, which stays private.

### 9. Failed or pending VPN registration

- **Expected:** `sprout` shows what is missing and does not claim a connection. The board tries
  again without help.
- **Automated:** `app: the_page_claims_only_what_is_known`, `web: a_new_board_is_set_up`,
  `link: reports`. WireGuard: `wg-node: wrong_secrets_never_connect`,
  `wg-node: a_lost_peer_is_reported_and_found_again`, `wgtest: TestHostWrongSecrets`.
- **Emulator:** WireGuard with `wgtest: TestBoardWrongSecrets`. Tailscale: none.
- **Board:** none. In the tests of `sprout` the login link was shown and not used.
- **Open:** a login that expired, was denied or waits for the approval of an administrator is
  only read as a message. What the board does then has no test.
- **By hand:** leave the link unused for an hour, then log in. For WireGuard, add the key to the
  peer only after ten minutes.

### 10. Allowed and denied service access

- **Expected:** the board answers in the tunnel only, and only on its service port. Only managers
  can change it. Tailscale applies the packet filter of the policy. With the
  [route](guides/air-lan-host.md) that the Tailscale image can store, only listed ports of one
  host are reached.
- **Automated:** `listen`, `filter`, `router`, `air: only_managers_can_update`,
  `wg-node: only_the_service_and_echo_requests_enter`, `wg-node: unwanted_packets_do_not_pass`.
- **Emulator:** WireGuard with `wgtest: TestBoardExchange`, `wgtest: TestBoardLocalNetwork`,
  `wgtest: TestBoardManagers`, `wgtest: TestBoardForgedOutgoing`. Tailscale: the settings of the
  route with `wgtest: TestBoardStoredRoute` and `wgtest: TestBoardSproutAccess`, without traffic.
- **Board:** Tailscale: ports without a service were refused. With the route, 23 of 23 requests to
  the listed port succeeded, and 3 of 3 connections to a port that is not listed got no answer. A
  port that the policy denies: none. This was an earlier version with a built-in route. WireGuard:
  none.
- **By hand:** ask a listed port, a port that is not listed, a listed port that the policy denies,
  and the service port from the local network.

### 11. Route revocation

- **Expected:** when the route or the rule is withdrawn, open connections end in both directions,
  and they do not return with the rule. The same happens if the control server is silent.
- **Automated:** `router` (`test_control_plane`, `test_approval`), `peer_slots`
  (`test_removal_and_new_keys`, `test_patches_and_expiry`).
- **Emulator:** none.
- **Board:** none.
- **Open:** Tailscale only. The WireGuard image has no route.
- **By hand:** keep a transfer through the route open, withdraw the approval, and note the time
  until it ends. Repeat with the rule of the policy.

### 12. Firmware update over the network

- **Expected:** a manager installs an image of the same service. The board checks it, restarts and
  keeps it once a manager confirms it.
- **Automated:** `remote: an_update_ends_when_the_new_version_answers`,
  `fleet: all_boards_are_updated_one_after_the_other`,
  `air: only_managers_confirm_a_new_application`,
  `air: bytes_after_an_image_are_not_written_or_executed`.
- **Emulator:** WireGuard with `wgtest: TestBoardUpdate`. Tailscale: none over the network. What an
  image with [signed updates](guides/signed-updates.md) accepts: `update`.
- **Board:** Tailscale: one image installed in 46 s, and one with an inverted bit refused. From a
  peer that is not a manager: none. WireGuard: none.
- **By hand:** `sprout update` from a manager and from another peer.

### 13. Interrupted update

- **Expected:** the version that runs continues, and the update can be repeated.
- **Automated:** `air: a_failed_update_is_discarded_without_a_restart`,
  `remote: a_failed_update_has_a_reason`, `fleet: a_failed_update_ends_the_series`.
- **Emulator:** a file that was cut, with `update`. A connection or power lost during the
  transfer: none.
- **Board:** Tailscale: one interrupted transfer left the running version unaffected. Power lost
  during the transfer: none. WireGuard: none.
- **By hand:** stop `sprout update` half way, and remove the power half way.

### 14. Rollback

- **Expected:** a new version that no manager confirms within ten minutes, or that restarts before,
  gives way to the previous one with its settings.
- **Automated:** `air: a_change_keeps_the_previous_settings_until_it_is_confirmed`,
  `flash: versions_that_the_bootloader_gave_up_do_not_count_as_running`.
- **Emulator:** WireGuard with `wgtest: TestBoardUpdate` and `wgtest: TestBoardChanged`, without
  `-short`. Tailscale: none.
- **Board:** Tailscale: an image that never joins the tailnet was replaced by the previous version.
  WireGuard: none.
- **Open:** an installation over USB is not confirmed and does not return by itself.
- **By hand:** `sprout update`, and end it before the board answers again. Wait eleven
  minutes.

### 15. Factory reset

- **Expected:** `sprout reset` erases networks, keys and managers of both services after the word is
  typed. An interrupted reset can be repeated. The access to the VPN remains until it is removed.
- **Automated:** `reset: everything_of_both_services_is_erased`,
  `reset: only_the_word_confirms`, `reset: an_interrupted_reset_can_be_repeated`,
  `reset: a_foreign_program_is_refused`.
- **Emulator:** both services with `qemu: gets_its_settings_in_the_emulator`.
- **Board:** none.
- **By hand:** `sprout reset`, then save the flash and search it for the name of the network. Set
  the board up again.

### 16. Lost device

- **Expected:** without the board, its access is [removed at the provider or the
  peer](guides/end-of-use.md#a-lost-or-stolen-board). `sprout forget` changes only the list.
- **Automated:** `reset: the_list_changes_only_on_request`, `remote: commands_note_the_board`.
  Tailscale: a removed peer with `peer_slots`. The removal of the board itself: none.
- **Emulator:** WireGuard: a peer that does not know the key, with `wgtest: TestBoardWrongSecrets`.
  Tailscale: none.
- **Board:** none.
- **Open:** whoever has the board can read its flash. No reset over the network exists.
- **By hand:** follow the guide with a board that is online, and note when it no longer answers.

## Record

Results: pass, fail, not run, or not applicable. Evidence is a link to a workflow run, or a
sentence that can be reproduced. Follow the rules on [privacy](../AGENTS.md#privacy): no
addresses, names, serial numbers or raw logs. Keep failed runs. A case that was simulated
stays "not run" in the column for the board.

| Release | |
| --- | --- |
| Version and commit | |
| Image, size and SHA-256, each service | |
| ESP-IDF, Rust, QEMU | |
| Workflow run | |
| Board: revision, signal, system of the computer | |

| Scenario | Automated | Emulator, Tailscale | Emulator, WireGuard | Board, Tailscale | Board, WireGuard | Evidence and deviations |
| --- | --- | --- | --- | --- | --- | --- |
| 1. Blank board | | | | | | |
| 2. Existing installation | | | | | | |
| 3. Other firmware | | not available | not available | | | |
| 4. Backup and restoration | | | | | | |
| 5. Invalid Wi-Fi credentials | | not available | not available | | | |
| 6. USB disconnected | | not available | not available | | | |
| 7. Power interruption | | not available | | | | |
| 8. Successful registration | | not available | | | | |
| 9. Failed registration | | not available | | | | |
| 10. Allowed and denied access | | not available | | | | |
| 11. Route revocation | | not available | not applicable | | not applicable | |
| 12. Update | | not available | | | | |
| 13. Interrupted update | | not available | not available | | | |
| 14. Rollback | | not available | | | | |
| 15. Factory reset | | | | | | |
| 16. Lost device | | not available | | | | |

A release is accepted if no result is a failure, and if its notes name every case that was
not run on a board.
