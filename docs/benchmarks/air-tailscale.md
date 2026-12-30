# Tailscale on the ESP32-C3

## Objective

Determine whether an ESP32-C3 without PSRAM can operate as a Tailscale node over
Wi-Fi, at what throughput, and which radio settings it needs.

## Configuration

| Item | Value |
| --- | --- |
| Board | ESP32-C3 SuperMini, revision v0.4, 4 MB flash, 160 MHz, onboard antenna |
| Firmware | Portsprout Air, ESP-IDF 6.1.1, Rust 1.101.0, patched MicroLink ebfd26ac7704 |
| Peer | One computer with Tailscale 1.106.5 |
| Network | One infrastructure access point, 2.4 GHz channel 6, 20 MHz. The peer used 5 GHz. |
| Path | Direct, handshake `wg-v1-ts-pqh-v1` |
| Radio | 802.11b/g, 11 dBm, power saving off, unless stated |

One board, one peer and one access point were used. RSSI is measured by the board.

## Function

| Check | Result |
| --- | --- |
| Registration with an interactive login, no auth key | Passed |
| Identity kept after an update | Passed |
| Encrypted ICMP, TCP in both directions | Passed |
| Ports without a service | Refused |
| Reset to reachable, without USB host | 13–14 s, two resets |
| Port denied by the tailnet policy | Not tested |

## Throughput

TCP payload through the tunnel. Ranges cover all runs.

| Uplink | RSSI | Size | Runs per direction | From the board, Mbit/s | To the board, Mbit/s |
| --- | --- | --- | --- | --- | --- |
| Wi-Fi | −63 dBm, first three minutes after start | 300 kB | 3 | 1.67–1.74 | 1.58–1.81 |
| Wi-Fi | −63 dBm, same period | 1 MB | 3 | 1.44–1.72 | 0.41–1.44 |
| Wi-Fi | −64 dBm, later | 1 MB | 0 / 11 | – | 0.25–0.37 |
| Wi-Fi | −64 dBm, later | 300 kB | 0 / 9 | – | 0.26–0.40 |
| Wi-Fi | −69 dBm | 300 kB | 6 | 0.78–1.13 | 0.12–0.25 |
| Wi-Fi | −69 dBm | 1 MB | 3 / 1 | 0.52–0.80 | 0.18 |
| USB relay, no Wi-Fi association | – | 1 MB | 3 | 2.13–2.21 | 2.06–2.21 |

At −63 dBm no packet was lost in two runs of 100 ICMP requests with 1,200 bytes,
14 ms average round trip. Over the USB relay 50 of 50 requests were answered,
4.6 ms average.

Traffic to the board dropped to about 0.3 Mbit/s some minutes after the start. The
same loss occurs without Tailscale, see below. The cause is not established.

## Loss under load without Tailscale

UDP datagrams of 1,400 bytes were sent to the board's local address for five
seconds, with 50 ICMP requests alongside. RSSI −64 dBm, two runs.

| Load, Mbit/s | ICMP loss, run 1 | ICMP loss, run 2 |
| ---: | ---: | ---: |
| 0 | 6% | 16% |
| 0.5 | 14% | 8% |
| 1 | 76% | 36% |
| 2 | 100% | 100% |
| 4 | 100% | 100% |

The port was closed, so the board may also have sent ICMP errors. The result
locates the loss below the tunnel. It does not separate the radio from the driver.

## Radio settings

**Transmit power.** 150 ICMP requests with 200 bytes per run, 802.11n enabled,
RSSI −71 to −80 dBm. The peer used a path that itself lost 3–7%.

| Power, dBm | Runs | Loss per run, % |
| ---: | ---: | --- |
| 2 | 2 | 100, 99.3 |
| 5 | 3 | 23.3, 17.3, 36.0 |
| 7 | 3 | 6.0, 12.7, 6.7 |
| 8.5 | 3 | 5.3, 4.0, 3.3 |
| 11 | 6 | 10.0, 6.0, 8.0, 6.7, 6.0, 6.0 |
| 13 | 2 | 4.0, 4.0 |
| 15 | 3 | 84.0, 36.0, 9.3 |
| 20 | 3 | 100, 100, 100 |

In a separate test with the board as access point, association succeeded in 0 of 5
cold starts at 20 dBm and in 5 of 5 at each of 15, 11 and 8.5 dBm.

**802.11 mode.** 50 ICMP requests with 1,400 bytes per run, RSSI −67 to −71 dBm.

| Mode | Runs | Lost per run |
| --- | ---: | --- |
| 802.11b/g/n, 8.5–15 dBm | 6 | 16%, 14%, 22%, 4%, 4%, 32% |
| 802.11b/g/n, 20 dBm | 1 | 100% |
| 802.11b/g or b, 11–15 dBm | 5 | 0%, 4%, 0%, 2%, 0% |

In five of the six 802.11n runs, the number of frames that reached the IP stack of
the board matched the number of replies. The loss was therefore on the way to the
board. At 20 dBm, 38 of 50 arrived but no reply was received.

**Signal strength.** At −75 dBm or weaker, packets of 1,400 bytes failed at every
power and in every mode tried, with losses of 18–100%. Requests with 200 bytes
often passed in the same runs, so small packets alone do not qualify a link.

**TCP parameters.** Windows of 11,520 instead of 5,760 bytes, longer receive queues
and selective acknowledgements gave no gain in two alternating rounds at −69 dBm and
lowered the smallest free heap.

## Encryption

ChaCha20-Poly1305 on 1,424 bytes, 160 MHz, Wi-Fi off, median of 101 runs. The upper
bound is calculated from the cycle count.

| Implementation | Cycles | Upper bound, Mbit/s |
| --- | ---: | ---: |
| MicroLink, C at `-O2`, before the change | 100,055 | 18.2 |
| chacha20poly1305 0.11, Rust | 101,596 | 17.9 |
| Portsprout change to MicroLink | 73,821 | 24.7 |

The changed code matched the original on 20,000 random cases and the RFC 8439
vector.

## Memory

| Condition | Lowest free heap |
| --- | ---: |
| USB relay | 69.6 KB |
| Wi-Fi, −63 dBm, after transfers | 62.0 KB |
| Wi-Fi, −69 dBm, after transfers | 28.4–54.6 KB |
| Wi-Fi, below −75 dBm | 16.3 KB |

## Updates over the tailnet

One run per case, RSSI −70 to −73 dBm.

| Case | Result |
| --- | --- |
| Valid image, 1,091,296 bytes | Installed in 46 s |
| File that is not an image | Refused by airctl |
| Image with one inverted bit | Refused by the board |
| Transfer interrupted | Running version unaffected |
| Image that never joins the tailnet | Previous version restored automatically |
| Update from a peer other than the reserved one | Not tested |

## Limitations

- The access point, channel use and antenna were not varied independently.
- Radio settings were selected on one board and may not transfer to others.
- Endurance has not been measured.

## Conclusion

The board operates as a directly connected Tailscale node with a post-quantum
handshake. It needs a strong signal, reduced transmit power and, in this
configuration, 802.11n disabled. Sustained throughput to the board is unstable and
limited below the tunnel.
