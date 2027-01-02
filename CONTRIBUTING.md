# Contributing

Portsprout is at an early stage, and its interfaces change without notice. Open an
issue before a larger change, so that the approach can be agreed first.

All contributions follow the [repository policy](AGENTS.md) and the
[code of conduct](CODE_OF_CONDUCT.md). Pay particular
attention to its sections on [privacy](AGENTS.md#privacy) and
[measurements](AGENTS.md#measurements).

## Set up a clone

Enable the version-controlled Git hooks:

```sh
git config core.hooksPath .githooks
```

They need Python 3.9 or later. They check the commit message and scan the staged
tree and all outgoing commits for private data. They also compare with the
addresses, names and serial numbers of the computer they run on. Nothing is
stored or sent.

Put further values that must never be published, one per line, in
`.privacy-denylist`. Git ignores this file. The scanner reports the location of a
finding and never its value.

If the scanner reports a public constant, add the exact value with a reason to
`tools/privacy/allow.txt`.

## Checks

```sh
python3 tools/privacy/scan.py --local
(cd tools/privacy && python3 -m unittest)
(cd tools/release && python3 -m unittest)
python3 tools/check_links.py

host=$(rustc -vV | sed -n 's/^host: //p')
(cd crates/pq-handshake && cargo fmt --check && cargo test --locked --target "$host")
(cd crates/wg-node && cargo fmt --check && cargo test --locked --target "$host")
(cd firmware/air && cargo fmt --check && cargo test --locked --lib --target "$host")
(cd tools/airctl && go vet . && go test .)
(cd tools/sprout && cargo fmt --check && cargo test --locked)
(cd web/installer/rules && cargo fmt --check && cargo test --locked)
# With Chrome or Chromium, which CHROME can name
(cd tools/sprout && cargo build --locked --bins --examples && python3 -m unittest discover tests/browser)
(cd web/installer/test && python3 -m unittest)

# With ESP-IDF activated
cmake -S firmware/air/test -B /tmp/air-test && cmake --build /tmp/air-test
ctest --test-dir /tmp/air-test --output-on-failure
idf.py -C firmware/air/test/storage -B /tmp/air-storage --preview set-target linux build
/tmp/air-storage/storage_test.elf
python3 firmware/air/test/update/run.py # needs qemu-system-riscv32
python3 firmware/air/test/update/run.py --hardened
python3 firmware/air/test/hardened.py wireguard --vpn # the option needs Go
python3 firmware/air/test/hardened.py tailscale # needs MICROLINK_DIR

osv-scanner scan source --recursive .
```

[Portsprout Air](firmware/air/README.md) describes the firmware build. Test a change to
the WireGuard image with [wgtest](tools/wgtest/README.md), which includes an emulator. The
[README of sprout](tools/sprout/README.md#test) describes its test on a real board.
The last step of [the workflow](.github/workflows/checks.yml) has the commands for a change
to the MicroLink patch: its host tests, and a check of the forwarding code in the image.
[Release acceptance](docs/acceptance.md) lists what each test covers, at which level, and what
has no test.

## Open a pull request

1. Fork the repository and branch from `main`.
2. Keep the pull request to one topic. Its title follows
   [Conventional Commits](https://www.conventionalcommits.org/), because pull
   requests are squashed into one commit with that title.
3. State what was tested on hardware and what was not.
4. Wait for the checks. A maintainer has to approve the workflows of outside
   contributors.

Commit with a [GitHub noreply address](https://docs.github.com/en/account-and-profile/reference/email-addresses-reference#your-noreply-email-address).
The checks reject other addresses.

Contributions are licensed under the [MIT license](LICENSE). Submit only work that
you have the right to license, and keep the notices of third-party code. You are
responsible for all of it, including parts produced with automated tools.

## Report a measurement

Include the chip revision, SDK and toolchain versions, build configuration,
payload size, sample size, signal strength and all failed runs. Replace addresses,
names and serial numbers with placeholders. Do not attach raw logs or captures.

## Security

Do not open a public issue for a vulnerability. See [SECURITY.md](SECURITY.md).
