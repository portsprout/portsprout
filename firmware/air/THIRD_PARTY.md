# Third-party components

Code from other projects that is linked into the firmware images. Whoever distributes an
image has to pass on the notices that these licenses require. This list is not a substitute
for them. A [release](../../tools/release/README.md) contains the texts in `NOTICES.txt`,
which `tools/release/notices.py` collects from the components of its build.

| Component | Image | License | Text |
| --- | --- | --- | --- |
| [ESP-IDF](https://github.com/espressif/esp-idf) 6.1.1 | Both | Apache-2.0 | `LICENSE` |
| Espressif libraries for Wi-Fi and radio | Both | Apache-2.0, as binaries only. The source is not published. | `components/esp_wifi/lib/LICENSE`, `components/esp_phy/lib/LICENSE` |
| FreeRTOS, lwIP, Mbed TLS, wpa_supplicant, C library, TLSF, FreeBSD net80211, in ESP-IDF | Both | MIT, BSD, Apache-2.0 | [Copyrights and licenses](https://github.com/espressif/esp-idf/blob/v6.1.1/docs/en/COPYRIGHT.rst). The terms of wpa_supplicant are in the `README` of its component. ESP-IDF lacks the texts of TLSF and net80211, which are in `tools/release/licenses` |
| GCC runtime libraries | Both | GPL-3.0 with the GCC Runtime Library Exception | In the toolchain. The exception allows images under any license. |
| Rust core library, compiler-builtins | Both | MIT or Apache-2.0, in part with the LLVM exception | In the toolchain |
| [MicroLink](https://github.com/CamM2325/microlink) ebfd26ac7704, changed | Tailscale | MIT | `LICENSE` |
| wireguard-lwip in MicroLink, changed | Tailscale | BSD-3-Clause | `components/microlink/components/wireguard_lwip/LICENSE` |
| X25519 of the STROBE project, in MicroLink | Tailscale | MIT, Cryptography Research, Inc. | `x25519-license.txt` |
| poly1305-donna, in MicroLink | Tailscale | Public domain or MIT | Header of the source files |
| [cJSON](https://github.com/DaveGamble/cJSON) 1.7.19 | Tailscale | MIT | `LICENSE` |
| [mlkem-native](https://github.com/pq-code-package/mlkem-native) | Tailscale | Apache-2.0, ISC or MIT | `LICENSE` |
| [wg-proto](https://crates.io/crates/wg-proto) 0.1.0 | WireGuard | MIT or Apache-2.0 | In the crate |
| curve25519-dalek, x25519-dalek, subtle | Both | BSD-3-Clause | In the crates |
| RustCrypto and other crates in [Cargo.lock](Cargo.lock) | Both | MIT or Apache-2.0, managed: 0BSD | In the crates |

MicroLink's own license file calls its X25519 code public domain. The file that it refers
to is an MIT license, which applies here.

The licenses of the crates that an image uses:

```sh
cargo tree --locked -e normal --target riscv32imc-unknown-none-elf \
  --no-default-features --features tailscale --prefix none --format '{p} {l}'
```
