# wgtest

Tests the WireGuard image of [Portsprout Air](../../firmware/air/README.md) against
wireguard-go. The peer and its IP stack run inside the test process and all sockets
are bound to the loopback interface, so the tests need no privileges and do not change
the network of the computer.

A test whose variable is not set is skipped. `-short` leaves out those that take
minutes.

| Tests | Variable | Value |
| --- | --- | --- |
| `TestHost…` | `WGTEST_NODE` | The program `loopback_node`, which runs the protocol part on the computer |
| `TestBoard…` | `WGTEST_QEMU` | [Espressif's QEMU](https://github.com/espressif/qemu), `qemu-system-riscv32` |
| | `WGTEST_BUILD` | Build directory of an image for the emulator |
| `TestBoardChange…`, `TestBoardStoredRoute`, `TestBoardSproutAccess` | `WGTEST_TAILSCALE_BUILD` | Build directory of a Tailscale image for the emulator |
| `TestBoardChanged` | `WGTEST_NVS` | A Python with `esp_idf_nvs_partition_gen`, such as that of ESP-IDF |
| `TestBoardStores` | `WGTEST_FLASH` | Set by `firmware/air/test/hardened.py --vpn`, which runs this test |
| `TestBoardAirctl` | `WGTEST_AIRCTL` | The program `airctl` |
| `TestBoardSproutAccess` | `WGTEST_SPROUT` | The program `sprout` |

```sh
host=$(rustc -vV | sed -n 's/^host: //p')
(cd ../../crates/wg-node && cargo build --release --locked --example loopback_node --target "$host")
export WGTEST_NODE="$PWD/../../crates/wg-node/target/$host/release/examples/loopback_node"

# With ESP-IDF activated
idf.py -C ../../firmware/air -B /tmp/air-emulated -D AIR_SERVICE=wireguard -D AIR_EMULATED=ON build
(cd ../airctl && go build -o /tmp/airctl .)
export WGTEST_BUILD=/tmp/air-emulated WGTEST_QEMU=qemu-system-riscv32 WGTEST_AIRCTL=/tmp/airctl

go test -v -timeout 60m .
```

The emulator needs the ports 7777 (TCP) and 15353 (UDP) of the loopback interface.

`AIR_EMULATED` replaces Wi-Fi by the Ethernet device of QEMU and the USB port by the
UART. Such an image has `_qemu` in its name, so a board refuses it as an update.
