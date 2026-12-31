# Firmware releases

A release on GitHub has the tag `v` and the number in
[`version.txt`](../../firmware/air/version.txt), which follows
[Semantic Versioning](https://semver.org). A number with a suffix, such as `0.2.0-rc.1`, is a
pre-release. The files:

| File | Contents |
| --- | --- |
| `release.json` | Version, date, and for each service the start of the hash of its program, its security version, its options and the size and SHA-256 of its files |
| `portsprout_air-*.bin`, `portsprout_air_wireguard-*.bin` | The application images, for updates |
| `bootloader-*.bin`, `partition-table-*.bin` | What an installation over USB needs as well |
| `NOTICES.txt` | The [licenses](../../firmware/air/THIRD_PARTY.md) that have to accompany the images |

An image with an [option of the build](../../firmware/air/README.md#operate-and-update), such as a route
to a LAN host, is refused: it belongs to one owner and can hold an address. Only the ability to
store a route, option 8, may be in a release.

Service, version, security version and build are also inside the image, and a program that
installs one compares them. Nothing is signed. The checksums find damage, but not a file that
somebody has replaced together with `release.json`.

## Make a release

1. Set the number in `version.txt` and merge it. Raise `AIR_SECURITY_VERSION` in
   `firmware/air/main/update.c` only if [older versions must not return](../../docs/guides/signed-updates.md#security-version).
2. Test the images of that commit on a board. The checks cannot do this.
3. Tag the commit on `main` and push the tag:

   ```sh
   git tag -a v0.1.0 -m "Portsprout Air 0.1.0"
   git push origin v0.1.0
   ```

4. The [workflow](../../.github/workflows/release.yml) builds both services, compares every file
   with its description and creates a draft. It stops if the tag differs from `version.txt` or
   is not on `main`.
5. Read the files, write the notes and publish the draft. Only then does `sprout` see it.
6. Set the next number in `version.txt`. Otherwise later builds would call themselves an
   earlier version than the release.

Do not replace the files of a published release. Publish a new version instead.

## Try it

With ESP-IDF activated, from the root of the repository:

```sh
tools/release/build.sh /tmp/air-builds
tools/release/release.py make --dev /tmp/air-release /tmp/air-builds/tailscale /tmp/air-builds/wireguard
(cd tools/release && python3 -m unittest)
```

The tests of this program, of `sprout` and of the installer read the same
[examples](examples): a description, and versions in their order. Change them only together
with all readers.

`--dev` accepts builds that are not at the tag. Their version ends with `-dev`.
