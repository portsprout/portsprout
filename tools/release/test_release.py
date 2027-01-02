"""Synthetic builds only."""
import hashlib
import json
import pathlib
import struct
import tempfile
import unittest

import release

PROGRAM = b"the linked program"
EXAMPLES = pathlib.Path(__file__).with_name("examples")


def image(service="portsprout_air", version="0.2.0", security=1, elf=PROGRAM, chip=5, magic=b"PSPR", options=0):
    d = bytearray(256)
    d[:4] = b"\x32\x54\xcd\xab"
    d[16:16 + len(version)] = version.encode()
    d[48:48 + len(service)] = service.encode()
    d[144:176] = hashlib.sha256(elf).digest()
    data = bytes(d) + magic + struct.pack("<I", security) + b"PSPO" + struct.pack("<I", options) + bytes(1000)
    b = bytearray(24)
    b[0], b[1], b[12], b[23] = 0xE9, 1, chip, 1
    b += struct.pack("<II", 0x3C000020, len(data)) + data
    b += bytes((len(b) + 16) // 16 * 16 - len(b))
    return bytes(b) + hashlib.sha256(b).digest()


class Release(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = pathlib.Path(folder.name)
        self.out = self.root / "out"
        self.builds = [self.build(s) for s in reversed(release.SERVICES)]

    def build(self, service, folder=None, **more):
        build = self.root / (folder or service)
        for part in ("bootloader", "partition_table"):
            (build / part).mkdir(parents=True)
        facts = {"app_bin": f"{service}.bin", "app_elf": f"{service}.elf"}
        (build / "project_description.json").write_text(json.dumps(facts))
        (build / f"{service}.bin").write_bytes(image(service, **more))
        (build / f"{service}.elf").write_bytes(PROGRAM)
        (build / "bootloader/bootloader.bin").write_bytes(image("bootloader"))
        (build / "partition_table/partition-table.bin").write_bytes(b"\xaa\x50" + bytes(3070))
        return build

    def make(self, builds=None, **more):
        return release.make(self.out, builds or self.builds, lambda _: "notices", **more)

    def refused(self, text, call, *arguments, **more):
        with self.assertRaisesRegex(release.Refused, text):
            call(*arguments, **more)

    def test_the_description_is_that_of_the_files(self):
        self.assertEqual(self.make(), "0.2.0")
        made = json.loads((self.out / "release.json").read_text())
        self.assertEqual([made["format"], made["version"]], [1, "0.2.0"])
        first = made["images"][0]
        data = (self.out / "portsprout_air-0.2.0.bin").read_bytes()
        self.assertEqual(first["image"], {"file": "portsprout_air-0.2.0.bin", "size": len(data),
                                          "sha256": hashlib.sha256(data).hexdigest()})
        self.assertEqual(first["build"], hashlib.sha256(PROGRAM).hexdigest()[:8])
        self.assertEqual((first["service"], first["security"]), ("portsprout_air", 1))
        self.assertEqual(len(list(self.out.iterdir())), 8)
        self.refused("exists", self.make)

    def test_only_builds_that_belong_together(self):
        old, other = self.build("portsprout_air", "old", version="0.1.0"), self.builds[0]
        for builds in ([old, other], [other], [other, other], [self.build("portsprout_air_qemu"), other]):
            with self.assertRaises(release.Refused):
                self.make(builds)
            self.assertFalse(self.out.exists())

    def test_a_build_that_is_no_release_is_refused(self):
        for i, version in enumerate(["0.2.0-dev", "0.2.0-rc.1-dev", "1", "v0.2.0", "0.2.0+1", "0.02.0"]):
            builds = [self.build(s, f"{i}{s}", version=version) for s in release.SERVICES]
            with self.assertRaises(release.Refused, msg=version):
                release.make(self.root / f"out{i}", builds, lambda _: "notices")
        builds = [self.build(s, f"a{s}", version="0.2.0-dev") for s in release.SERVICES]
        self.assertEqual(self.make(builds, dev=True), "0.2.0-dev")
        builds = [self.build(s, f"b{s}", version="0.2.0-rc.1") for s in release.SERVICES]
        self.assertEqual(release.make(self.root / "rc", builds, lambda _: "n"), "0.2.0-rc.1")

    def test_an_image_comes_from_its_program(self):
        (self.builds[0] / "portsprout_air_wireguard.elf").write_bytes(b"another program")
        self.refused("was not made from", self.make)

    def test_changed_files_are_found(self):
        self.make()
        path = self.out / "portsprout_air-0.2.0.bin"
        good = path.read_bytes()
        path.write_bytes(good[:500] + b"\1" + good[501:])
        self.refused("differs", release.check, self.out)
        path.write_bytes(good)
        (self.out / "more.txt").write_text("")
        self.refused("additional", release.check, self.out)
        (self.out / "more.txt").unlink()
        self.assertEqual(release.check(self.out), "0.2.0")
        (self.out / "release.json.minisig").write_text("")
        self.refused("additional", release.check, self.out)
        (self.out / "release.json.minisig2").write_text("")
        self.assertEqual(release.check(self.out), "0.2.0")

        main = self.out / "release.json"
        text = main.read_text()
        made = json.loads(text)
        for old, new, why in [('"security": 1', '"security": 2', "says"),
                              ('"build": "', '"build": "0', "says"),
                              ('"format": 1', '"format": 2', "format"),
                              ('"portsprout-air"', '"portsprout"', "product"),
                              (made["date"], made["date"].replace("-", ""), "date"),
                              ("releases/tag/v", "releases/tag/", "notes")]:
            main.write_text(text.replace(old, new, 1))
            self.refused(why, release.check, self.out)

    def test_only_sound_programs_for_the_chip(self):
        good = image()
        for bad in [b"", good[:-1], good + b"\0", image(chip=9), good[:300] + b"\1" + good[301:]]:
            with self.assertRaises(release.Refused):
                release.describe(bad, "image")
        self.refused("not Portsprout", release.describe, image(magic=bytes(4)), "image")
        for options in (1, 2, 4, 9, 16):
            self.refused("option", release.describe, image(options=options), "image")

    # sprout and the installer page read these files in their tests.

    def test_the_example_of_a_release(self):
        builds = [self.build(s, f"e{s}", options=8 if s == "portsprout_air" else 0)
                  for s in release.SERVICES]
        self.make(builds, date="2027-02-20")
        example = EXAMPLES / "release.json"
        self.assertEqual((self.out / "release.json").read_text(), example.read_text())

    def test_the_versions_of_releases(self):
        versions = json.loads((EXAMPLES / "versions.json").read_text())
        for version in versions["releases"]:
            self.assertTrue(release.number(version), version)
        for version in versions["local"] + versions["refused"]:
            self.assertFalse(release.number(version), version)


if __name__ == "__main__":
    unittest.main()
