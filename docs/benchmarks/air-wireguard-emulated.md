# WireGuard in the emulator

**This image has not run on hardware.** The results show the function of the program,
not the performance of a board.

## Objective

Determine whether the WireGuard image of Portsprout Air works with an ordinary
WireGuard peer, refuses what it should refuse, and recovers from restarts, a lost peer
and a failed update.

## Method

[wgtest](../../tools/wgtest) runs wireguard-go with its own IP stack as the peer. It
starts the image in Espressif's QEMU with a new flash, and provisions it over the
emulated serial port. Handshakes are counted at the peer. A test with a wrong secret
passes only if the board has tried at least twice and never connects.

## Configuration

| Item | Value |
| --- | --- |
| Emulator | QEMU esp_develop_9.2.2_20260417, machine `esp32c3`, on an Apple M4 |
| Firmware | `AIR_SERVICE=wireguard`, `AIR_EMULATED=ON`, ESP-IDF 6.1.1, Rust 1.101.0, wg-proto 0.1.0 |
| Peer | wireguard-go b3bc704ef0ee, gVisor netstack 20250503011706 |
| Network | Emulated Ethernet behind the user-mode NAT of QEMU, instead of Wi-Fi |
| Tunnel | MTU 1,420 bytes, preshared key, persistent keepalive 25 s |

## Results in the emulator

One run per row unless stated.

| Check | Result |
| --- | --- |
| Handshake, and echo replies for payloads of 0 to 1,392 bytes | Passed, 17 sizes |
| TCP, 1 MiB in each direction | Passed |
| Echo request from an address that is not allowed; TCP to another port | No answer |
| Wrong preshared key; wrong public key of the peer; board unknown to the peer | Refused, 20 s each |
| TCP from the local network to the tunnel address, also with the address of the peer | Refused. Without the binding to the tunnel interface it is accepted |
| Endpoint name with another address after the start | Connected 7.5 s after the change |
| Peer lost | Reported after 174 s, connected 1 s after its return |
| Power loss | Connected 2.0 s after the start with the same key, 3 of 3 |
| 500 s with an echo request every 0.5 s | 5 handshakes, 0 of 993 requests lost |
| 200 handshake initiations per second for 10 s | 0 of 40 echo requests lost |
| Update with the image of another service, a lower security version, a wrong hash, no image, or above the slot size | Refused, the board continues |
| Update, confirmed by the peer | Kept after a power loss |
| Update that the reserved peer does not ask for its state | Previous image returned after ten minutes |
| Provisioning, status and update with `airctl` | Passed, 20 of 20 |
| Private key, preshared key and passphrase after the settings were erased with `airctl` | Not found in the flash |
| The same secrets in the serial output | Not found |

The `airctl` test failed in 2 of 10 runs before its last version, because it waited for
an answer on a connection from before the restart of the board.

## Results on the computer

The protocol part, compiled for the computer, with the same peer:

| Check | Result |
| --- | --- |
| Echo replies, disallowed source, wrong secrets | As above |
| Four restarts with stored timestamps | Connected each time. Old timestamps are refused |
| 500 s with an echo request every 0.5 s | 5 handshakes, 0 of 996 requests lost |
| Connection start under 200 initiations per second | Connected after 5.0 s, with a cookie |

## Memory

| Item | Bytes |
| --- | ---: |
| Release image | 814,080, 59% of a slot is free |
| Static data and code in RAM, release image | 94,402 of 321,296 |
| Smallest free heap, emulated image | 239,796 |
| Smallest free stack of the tunnel task, emulated image | 2,220 of 8,192 |
| Smallest free stack of the main task, emulated image | 1,284 of 6,144 |

## Limitations

- The emulated image has no Wi-Fi driver, whose buffers use heap on a board. Its free
  heap is therefore too high.
- Transfer times in the emulator are not reported as throughput. They depend on the
  computer.
- Random numbers come from the emulator. The generator of the chip is not tested.
- The system timer of QEMU continues over a restart by software. The ten minutes until
  a rollback therefore count from the start of the emulator.
- Packet loss, reordering and roaming of the board are not tested.
- Other WireGuard implementations, such as the one in Linux, are not tested.

## Conclusion

The image interoperates with wireguard-go and passes all function tests in the
emulator. Operation on a board with Wi-Fi, its memory use and its speed are open.
