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
| Radio | 802.11b/g, 11 dBm, power saving off, unless stated. The firmware now uses 802.11n, see [802.11 mode under load](#80211-mode-under-load). |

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
same loss occurs without Tailscale. See [802.11 mode under load](#80211-mode-under-load).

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

These runs measured single packets on a weak signal. Under load the result is different.

**Signal strength.** At −75 dBm or weaker, packets of 1,400 bytes failed at every
power and in every mode tried, with losses of 18–100%. Requests with 200 bytes
often passed in the same runs, so small packets alone do not qualify a link.

**TCP parameters.** Windows of 11,520 instead of 5,760 bytes, longer receive queues
and selective acknowledgements gave no gain in two alternating rounds at −69 dBm and
lowered the smallest free heap.

## 802.11 mode under load

**Method.** Four settings in alternating order, four runs each. The board restarted
before every run. A run has five TCP transfers of 300 kB to the board, three from it, and
UDP with 1,400 bytes for ten seconds: 1 Mbit/s through the tunnel and 2 Mbit/s to the
local address. The board counted the datagrams.

| Setting | RSSI, dBm | TCP to the board, median per run, Mbit/s | From the board, median, Mbit/s | UDP loss, tunnel | UDP loss, local |
| --- | --- | --- | ---: | --- | --- |
| 802.11b/g | −59 to −64 | 0.34, 0.42, 0.39, 0.30 | 1.11 | 93, 65, 65, 75% | 84, 95, 86, 83% |
| 802.11n | −58 to −59 | 0, 0, 0.10, 0.06 | 0.21 | 32, 39, 29, 31% | 20, 27, 19, 18% |
| 802.11n, no aggregated reception | −58 to −59 | 0.64, 0.88, 0.81, 0.32 | 0.73 | 0, 0, 0, 0% | 94, 0, 0, 56% |
| 802.11n, no aggregation | −58 to −63 | 0.38, 0.77, 0.85, 0.36 | 0.88 | 0, 0, 0, 0% | 2, 0, 90, 26% |

With plain 802.11n 8 of 20 transfers to the board failed. They count as 0. In an
earlier series on another channel the same setting worked, so the failure is not
constant.

**Cause of the low rate with 802.11b/g.** In samples during TCP transfers the access
point sent 65–93% of its frames to the board at 1 Mbit/s and most others at 2 Mbit/s.
With 802.11n and no aggregated reception it used mostly MCS 0–3. That it misses
acknowledgements of the board is a hypothesis.

**Sustained load.** One run per setting, in this order:

| | 802.11n, no aggregated reception | 802.11b/g |
| --- | --- | --- |
| Duration | 25 min | 23 min |
| TCP to the board, median and range, Mbit/s | 0.56 (0.28–0.84), n = 75 | 0.37 (0–0.53), n = 54, 3 failed |
| Median of the first and last five transfers | 0.56, 0.55 | 0.37, 0.34 |
| UDP loss at 1 Mbit/s | 0% in 25 of 25 samples | 13–88% in 18 of 18 samples |
| Wi-Fi disconnects | 0 | 7 |

Throughput did not decrease with uptime in either run. With 802.11b/g it was already
0.28–0.36 Mbit/s 13 seconds after a start. The 1.6–1.8 Mbit/s of the first
measurements was reached again only in run 3 under [Endurance](#endurance).

**Limits of the comparison.**

- The access point changed its channel during the measurements, and RSSI changed with
  it. At equal RSSI the gain for TCP is not established. The lower loss through the
  tunnel occurred at every RSSI.
- The order of the sustained runs was not reversed. The access point changed channels
  during the second one, and afterwards the board lost its connection repeatedly for
  more than two hours with either setting. The disconnects are therefore not
  attributed to the setting.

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

The rows above are from firmware before the memory changes. For later values see
[Endurance](#endurance).

## Endurance

**Method.** Three runs on one board on the same day, 802.11n without aggregated
reception. A sample has 20 ICMP requests and a status request through the tunnel.
Every fifth sample adds two TCP transfers of 300 kB per direction. Runs 2 and 3 have
the change to the handshake described below. Before run 3 the access point was set to a fixed
channel, and the board was disconnected from power and started again.

| Measure | Run 1 | Run 2 | Run 3 |
| --- | --- | --- | --- |
| Duration, samples | 1 h 54 min, 100 | 43 min, 41 | 31 min, 31 |
| RSSI, dBm | −57 to −64 | −57 to −59 | −62 to −67 |
| Restarts | 0 | 0 | 0 |
| ICMP loss, average | 24.4% | 0.1% | 0.2% |
| Samples with 0% and with 100% loss | 57, 17 | 40, 0 | 30, 0 |
| Status requests without an answer | 24 | 0 | 0 |
| Round trip, median and 95th percentile | 227 ms, 1,991 ms | 159 ms, 248 ms | 8 ms, 19 ms |
| TCP to the board, median and range, Mbit/s | 0.11 (0.07–0.16), n = 14 | 0.12 (0.09–0.24), n = 18 | 1.71 (1.50–1.80), n = 14 |
| TCP from the board, median and range, Mbit/s | 0.10 (0.01–0.30), n = 18 | 0.18 (0.11–0.24), n = 18 | 1.47 (0.81–1.60), n = 14 |
| TCP transfers that failed or timed out | 48 of 80 | 0 of 36 | 0 of 28 |
| Lowest free heap | 8.7 KB | 56.7 KB | 75.3 KB |
| Overlapping handshake tasks | 15 | 0 | 0 |

Free memory did not decrease over time in any run. In run 1 the lowest value was
45.2 KB for 36 minutes and fell while handshakes overlapped. A finished handshake task
keeps its 28 KB until the idle task runs, and a second task could start before that.
The firmware now waits until the memory is free. A host test covers the change.

The Wi-Fi link was unstable in run 1 for a reason that was not found, and stable in
run 2. The runs therefore do not show how much of the difference is due to the change.
In runs 1 and 2 throughput was lower than in the earlier series, and requests to the
local address, outside the tunnel, also took more than 100 ms. Run 3 reached the rates of
the first measurements again, at a weaker signal. Runs 2
and 3 used the same image, and both began within minutes of a restart, so the difference
points to the Wi-Fi link. The effects of the fixed channel, the position of the board and
other traffic were not separated.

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
- Endurance was measured for less than two hours. The change to the handshake was not
  measured on an unstable link.

## Conclusion

The board operates as a directly connected Tailscale node with a post-quantum
handshake. It needs a strong signal and reduced transmit power. With this access point
802.11n without aggregated reception avoids the loss that 802.11b/g shows under load.
Throughput depends on the Wi-Fi link: with the same radio settings the medians of the
endurance runs were between 0.1 and 1.7 Mbit/s.
