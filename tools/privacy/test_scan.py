"""Synthetic data only. Values are assembled so that this file stays clean."""
import pathlib
import subprocess
import sys
import tempfile
import unittest
from unittest import mock

import scan

HEX = ":".join(["a4", "5e", "60", "01", "02", "03"])
FOUND = {
    "credential": ["tskey-" + "auth-kEXAMPLE1234", "ghp" + "_" + "a" * 36, "-----BEGIN " + "PRIVATE KEY-----"],
    "WireGuard key": ["PrivateKey = " + "a" * 42 + "A="],
    "assigned secret": ["password" + ' = "correct-horse"'],
    "home directory": ["/Users" + "/alice/src", "/home" + "/alice/src"],
    "MAC address": [HEX, HEX.upper()],
    "serial port name": ["/dev/cu." + "usbmodem1101"],
    "tailnet name": ["host.tail" + "12ab34.ts.net"],
    "e-mail address": ["alice" + "@corp.test"],
    "tailnet address": ["100." + "101.102.103"],
    "private address": ["192." + "168.7.7"],
    "public address": ["8." + "8.4.4"],
}
CLEAN = ["192.0.2.1 198.51.100.7 203.0.113.9 127.0.0.1 198.18.0.2", "00:00:5e:00:53:01", "/dev/cu.usbmodemEXAMPLE",
         "you@example.com", "/Users/you/src /home/runner/work", 'password = "your-password"', "100.64.0.0/10",
         "Co-Authored-By: A Tool <noreply@example.com>", "h1:" + "a" * 42 + "A=", "ESP-IDF 6.1.1"]


class ScanTest(unittest.TestCase):
    def kinds(self, text, deny=()):
        return {k for _, k in scan.Scanner(deny=list(deny)).text(text)}

    def test_each_category_is_found(self):
        for kind, samples in FOUND.items():
            for s in samples:
                with self.subTest(kind=kind):
                    self.assertIn(kind, self.kinds(s))

    def test_public_and_documentation_values_pass(self):
        for s in CLEAN:
            with self.subTest(s):
                self.assertEqual(self.kinds(s), set())

    def test_an_allowed_value_does_not_hide_its_neighbor(self):
        self.assertIn("public address", self.kinds("1.1.1.1 " + "1.1.1." + "10"))

    def test_denylist_matches_whole_words_in_any_case(self):
        self.assertEqual(self.kinds("on Example-Host now", ["example-host"]), {"denylisted value"})
        self.assertEqual(self.kinds("example-hostess", ["example-host"]), set())

    def test_file_types_and_image_metadata(self):
        s = scan.Scanner(deny=[])
        self.assertTrue(list(s.blob("dump.bin", b"")))
        exif = b"\xff\xd8\xff\xe1\x00\x04ab\xff\xda"
        plain = b"\xff\xd8\xff\xe0\x00\x04ab\xff\xda"
        self.assertTrue(scan.metadata(exif))
        self.assertFalse(scan.metadata(plain))

    def test_text_in_a_binary_file(self):
        data = b"\0\1\2" + b"/Users" + b"/alice/src/scan.py" + b"\0\3"
        kinds = [k for _, k in scan.Scanner(deny=[]).blob("module.dat", data)]
        self.assertEqual(kinds, ["home directory in a binary file"])

    def test_a_merge_reports_only_what_it_introduces(self):
        with tempfile.TemporaryDirectory() as d, mock.patch.object(scan, "ROOT", pathlib.Path(d)):
            def git(*args):
                subprocess.run(["git", "-C", d, "-c", "user.name=T", "-c", "user.email=t@example.com",
                                "-c", "commit.gpgsign=false", "-c", "core.hooksPath=/dev/null", *args],
                               check=True, capture_output=True)

            def add(name):
                pathlib.Path(d, name).write_text("192." + "168.7.7")
                git("add", "-A")

            git("init", "-q", "-b", "a")
            git("commit", "-q", "--allow-empty", "-m", "base")
            git("switch", "-q", "-c", "b")
            add("side")
            git("commit", "-q", "-m", "side")
            git("switch", "-q", "a")
            git("commit", "-q", "--allow-empty", "-m", "main")
            git("merge", "-q", "--no-ff", "--no-commit", "b")
            add("merge")
            git("commit", "-q", "-m", "merge")
            found = [where.split()[1] for where, _ in scan.commits(scan.Scanner(deny=[]), ["-1", "a"])]
        self.assertEqual(found, ["merge:1"])

    def test_the_value_is_never_printed(self):
        secret = "tskey-" + "auth-kEXAMPLE1234"
        r = subprocess.run([sys.executable, scan.__file__, "--stdin"], input=secret, capture_output=True, text=True)
        self.assertEqual(r.returncode, 1)
        self.assertNotIn(secret, r.stdout + r.stderr)
        self.assertIn("credential", r.stdout)


if __name__ == "__main__":
    unittest.main()
