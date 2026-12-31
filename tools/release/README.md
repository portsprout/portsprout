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
installs one compares them. The checksums find damage, but not a file that somebody has
replaced together with `release.json`.

## Signatures

**Not in use: the project has no keys yet, and [keys.json](keys.json) is empty.** `sprout` then
offers releases without a signature.

The keys sign the bytes of `release.json`, which has the SHA-256 of every image, bootloader and
partition table. Two files of [minisign](https://jedisct1.github.io/minisign/) 2 accompany it:

| File | Algorithm |
| --- | --- |
| `release.json.minisig` | Ed25519 |
| `release.json.minisig2` | SLH-DSA-SHA2-128s, which also withstands quantum computers |

Both are required and have to come from the same pair in `keys.json`. A second pair in the file
is a spare: it replaces the first without a new `sprout` in between.

```json
[{ "ed25519": "RW…", "slh_dsa": "U0…" }]
```

The secret keys stay with the maintainer, never in this repository, in a workflow or on a web
server. After step 4 below, on the maintainer's computer, with the files of the draft in one folder:

```sh
tools/release/release.py check "$FOLDER"
minisign -S -s "$KEY_ED25519" -m "$FOLDER/release.json"
minisign -S -s "$KEY_SLH_DSA" -m "$FOLDER/release.json"
gh release upload "v$VERSION" "$FOLDER"/release.json.minisig "$FOLDER"/release.json.minisig2
```

Anyone can check a release without `sprout` and without a connection: `minisign -V -P KEY -m
release.json`, once with each key, and `shasum -a 256` for the files.

What a signature does not do:

- It says that the holder of the keys signed the file, not that the build is free of faults or
  came from the tagged source.
- A first copy of `sprout` brings the keys with it. Who can change this repository can change
  them for new copies, but not for existing ones.
- An installed `sprout` learns of a new or withdrawn key only from a newer `sprout`.
- It does not show that a newer release is being withheld.
- Boards do not check it. [Signed updates](../../docs/guides/signed-updates.md) are separate.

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
[examples](examples): a description, versions in their order, and signatures of the
description. Change them only together with all readers. A changed description needs new
signatures, by two new pairs of keys (`minisign -G -W`, for Ed25519 with `-E`) that are deleted
afterwards.

`--dev` accepts builds that are not at the tag. Their version ends with `-dev`.
