# Runtime selection

## Decision

Portsprout Air runs on ESP-IDF with FreeRTOS and lwIP. The application logic is
Rust, compiled as a `no_std` static library and linked through a small C interface.

## Reasons

- The Tailscale clients reported to run on an ESP32-C3 without PSRAM are C
  components for ESP-IDF. See the [candidates](tailscale-client.md#candidates).
- A static library with a C interface keeps the application and the WireGuard
  handshake in Rust without a Rust `std` runtime.

The decision was not based on performance. A prototype on esp-hal and Embassy was
compared with ESP-IDF in short UDP trials. Both lost packets, most cases ran once,
and the comparison did not show that either is faster or more reliable. The prototype
is not published, so its figures are not reported here.

## Options

| Option | Advantages | Costs |
| --- | --- | --- |
| ESP-IDF with a Rust static library | Vendor-maintained Wi-Fi and TCP/IP. Existing C components can be used. | Unsafe C boundary. Task stacks and socket copies use memory. |
| esp-hal, Embassy and smoltcp | `no_std` Rust above the radio library | No Tailscale client |
| ESP-IDF in C | No language boundary | No Rust application code |

The [esp-idf-svc](https://github.com/esp-rs/esp-idf-svc) bindings are not used. They
need the Rust `std` runtime, and the C interface covers the few calls required.

## Consequences

- Wi-Fi, TCP/IP and most of the tunnel are C code. MicroLink is a patched third-party
  component with its own review and update process.
- Both runtimes link precompiled Espressif radio libraries. Neither can be built
  entirely from source.
- The decision can be revisited when a `no_std` Tailscale client fits the memory of
  the ESP32-C3.
