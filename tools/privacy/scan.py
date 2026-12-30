#!/usr/bin/env python3
"""Find personal, private or secret data before it is published.

  scan.py                      tracked files, as staged or committed
  scan.py --commits REVISION...  content, messages, names and identities of commits
  scan.py --stdin              text on standard input
  scan.py --local              also compare with this machine's own identifiers

Reports the category and location of a finding, never its value.
Exit status: 0 clean, 1 findings, 2 failure.
"""
import argparse
import collections
import ipaddress
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parents[2]
ALLOW = pathlib.Path(__file__).with_name("allow.txt")
DENY = ROOT / ".privacy-denylist"  # ignored by git, one literal value per line

RULES = {
    "credential": r"tskey-[a-z]+-\w{8,}|\bgh[pousr]_\w{30,}|github_pat_\w{30,}|\bAKIA[0-9A-Z]{16}\b"
    r"|\bxox[abprs]-[\w-]{10,}|-----BEGIN [A-Z ]*PRIVATE KEY-----",
    "WireGuard key": r"(?<![\w+/:=-])[A-Za-z0-9+/]{42}[AEIMQUYcgkosw048]=(?![\w=])",
    "assigned secret": r"(?i)\b(?:password|passphrase|passwd|psk|secret|api_?key|auth_?key)\b['\"]?\s*[:=]\s*"
    r"['\"](?!your|example|placeholder|test|<|\$|\*)[^'\"\s%{}]{8,}['\"]",
    "home directory": r"/Users/(?!you\b|example\b|runner\b)[A-Za-z0-9._-]+|/home/(?!user\b|you\b|runner\b|pi\b)[a-z0-9._-]+/"
    r"|[A-Z]:\\Users\\(?!you\b|example\b)\w+",
    "temporary session path": r"/private/(?:tmp|var/folders)/\w+",
    "MAC address": r"(?i)(?<![0-9a-f:])(?!00:00:5e:00:53:|02:00:00:00:00:|(?:00:){5}00|(?:ff:){5}ff)(?:[0-9a-f]{2}:){5}[0-9a-f]{2}(?![0-9a-f:])",
    "serial port name": r"\b(?:cu|tty)\.(?:usbmodem|usbserial-?)\d\w*",
    "tailnet name": r"(?i)\b[a-z0-9-]+\.tail[0-9a-f]{4,}\.ts\.net\b",
    "e-mail address": r"(?i)(?<![\w.+-])(?!noreply@)[\w.+-]+@(?!example\.|users\.noreply\.github\.com|[\w-]+\.example\b)[\w-]+(?:\.[\w-]+)*\.[a-z]{2,}\b",
}
DOCUMENTATION = [ipaddress.ip_network(n) for n in (
    "192.0.2.0/24", "198.51.100.0/24", "203.0.113.0/24", "198.18.0.0/15", "127.0.0.0/8", "0.0.0.0/8",
    "169.254.0.0/16", "224.0.0.0/4", "240.0.0.0/4", "255.255.255.255/32")]
CGNAT = ipaddress.ip_network("100.64.0.0/10")
IPV4 = re.compile(r"(?<![\w.])(\d{1,3}(?:\.\d{1,3}){3})(/\d{1,2})?(?![\w.]*\w)")
FORBIDDEN = re.compile(r"(?i)\.(bin|elf|a|o|pyc|pcap|pcapng|pem|key|p12|log|sqlite)$|(^|/)\.env|(^|/)sdkconfig$|wifi.*\.txt$")
PRINTABLE = re.compile(rb"[ -~]{6,}")
HASHES = re.compile(r"(^|/)(go\.sum|Cargo\.lock)$")


def git(*args):
    return subprocess.run(["git", "-C", str(ROOT), *args], capture_output=True, check=True).stdout


def lines(path):
    if not path.exists():
        return []
    return [v for l in path.read_text().splitlines() if (v := l.split("#")[0].strip())]


def machine_identifiers():
    """This machine's addresses, names and serial numbers. Nothing is stored."""
    def run(*cmd):
        try:
            return subprocess.run(cmd, capture_output=True, text=True, timeout=20).stdout
        except (OSError, subprocess.TimeoutExpired):
            return ""
    net = run("ifconfig") or run("ip", "addr")
    near = run("arp", "-an") or run("ip", "neigh")
    found = [a for a in re.findall(r"inet (\d+(?:\.\d+){3})", net) if not a.startswith("127.")]
    found += [a for a in re.findall(r"inet6 ([0-9a-f:]+)", net) if a not in ("::1", "fe80::1")]
    macs = re.findall(r"(?:ether|lladdr|at) ((?:[0-9a-f]{1,2}:){5}[0-9a-f]{1,2})", net + near)
    macs = [":".join(p.zfill(2) for p in m.split(":")) for m in macs]
    found += [v for m in macs if set(m) - set("0f:") for v in (m, m.replace(":", ""), m.replace(":", "-"))]
    found += [run("hostname").strip(), run("scutil", "--get", "ComputerName").strip(), run("scutil", "--get", "LocalHostName").strip()]
    usb, host = run("ioreg", "-p", "IOUSB", "-l", "-w0"), run("ioreg", "-rd1", "-c", "IOPlatformExpertDevice")
    found += re.findall(r'"USB Serial Number" = "([^"]+)"', usb)
    found += re.findall(r'"IOPlatform(?:SerialNumber|UUID)" = "([^"]+)"', host)
    status = run("tailscale", "status", "--json")
    found += re.findall(r'"(?:HostName|MagicDNSSuffix)": "([^"]+)"', status)
    found += re.findall(r'"(\d+(?:\.\d+){3})(?:/32)?"', status)
    generic = {"localhost", "portsprout-air", "portsprout"}
    return [v for v in found if len(v) >= 5 and v.lower() not in generic]


class Scanner:
    def __init__(self, local=False, deny=None):
        self.allow = {v.lower() for v in lines(ALLOW)}
        self.rules = {k: re.compile(v) for k, v in RULES.items()}
        self.private = lines(DENY) if deny is None else deny
        self.machine = machine_identifiers() if local else []

    def text(self, text, hashes=False):
        """Yields (line number, category)."""
        for n, line in enumerate(text.splitlines(), 1):
            for kind, rule in self.rules.items():
                if hashes and kind == "WireGuard key":
                    continue
                if any(m[0].lower() not in self.allow for m in rule.finditer(line)):
                    yield n, kind
            for m in IPV4.finditer(line):
                try:
                    a = ipaddress.ip_address(m[1])
                except ValueError:
                    continue
                if m[0] in self.allow or m[1] in self.allow or any(a in net for net in DOCUMENTATION):
                    continue
                yield n, "tailnet address" if a in CGNAT else "private address" if a.is_private else "public address"
            low = line.lower()
            for kind, values in ("denylisted value", self.private), ("identifier of this machine", self.machine):
                if any(re.search(r"(?<![\w.-])" + re.escape(v.lower()) + r"(?![\w-])", low) for v in values):
                    yield n, kind

    def blob(self, path, data):
        if FORBIDDEN.search(path):
            yield 0, "file type that must not be published"
        if metadata(data):
            yield 0, "image metadata"
        if b"\0" not in data[:8000]:
            yield from self.text(data.decode("utf-8", "replace"), bool(HASHES.search(path)))
        else:
            strings = b"\n".join(PRINTABLE.findall(data)).decode("ascii")
            yield from ((0, k + " in a binary file") for _, k in self.text(strings))
        yield from ((0, k + " in a file name") for _, k in self.text(path))


def metadata(data):
    """Exif, XMP or text comments in a JPEG or PNG file."""
    if data[:2] == b"\xff\xd8":
        i = 2
        while i + 4 <= len(data) and data[i] == 0xFF and data[i + 1] != 0xDA:
            if data[i + 1] in (0xE1, 0xED, 0xFE):
                return True
            i += 2 + int.from_bytes(data[i + 2:i + 4], "big")
    elif data[:8] == b"\x89PNG\r\n\x1a\n":
        i = 8
        while i + 8 <= len(data):
            if data[i + 4:i + 8] in (b"eXIf", b"tEXt", b"zTXt", b"iTXt", b"tIME"):
                return True
            i += 12 + int.from_bytes(data[i:i + 4], "big")
    return False


def tree(scanner):
    for entry in git("ls-files", "-sz").split(b"\0"):
        if entry:
            meta, path = entry.decode().split("\t", 1)
            for n, kind in scanner.blob(path, git("cat-file", "blob", meta.split()[1])):
                yield f"{path}:{n}" if n else path, kind


def commits(scanner, revisions):
    seen = set()
    for commit in git("rev-list", *revisions).decode().split():
        header = git("log", "-1", "--format=%an <%ae>%n%cn <%ce>%n%B", commit).decode("utf-8", "replace")
        for n, kind in scanner.text(header):
            yield f"{commit[:9]} message or identity", kind
        changed = git("diff-tree", "--root", "-r", "-m", "--no-commit-id", "--diff-filter=ACMRT", "-z", commit)
        parts = changed.split(b"\0")
        entries = collections.Counter((m.split()[3].decode(), p) for m, p in zip(parts[::2], parts[1::2])
                                      if m.split()[1] != b"160000")
        # A merge introduces only what differs from every parent. The rest belongs to the parents.
        parents = len(git("log", "-1", "--format=%P", commit).split()) or 1
        for (blob, path), count in entries.items():
            if count == parents and (blob, path) not in seen:
                seen.add((blob, path))
                for n, kind in scanner.blob(path.decode(), git("cat-file", "blob", blob)):
                    yield f"{commit[:9]} {path.decode()}" + (f":{n}" if n else ""), kind


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--commits", nargs=argparse.REMAINDER, metavar="REVISION", help="must come last")
    p.add_argument("--stdin", action="store_true")
    p.add_argument("--local", action="store_true")
    args = p.parse_args()
    scanner = Scanner(args.local)
    if args.stdin:
        found = [(f"line {n}", k) for n, k in scanner.text(sys.stdin.buffer.read().decode("utf-8", "replace"))]
    elif args.commits:
        found = list(commits(scanner, args.commits))
    else:
        found = list(tree(scanner))
    for where, kind in sorted(set(found)):
        print(f"{where}: {kind}")
    if found:
        print("Remove the data. Add a value to tools/privacy/allow.txt only if it is a public constant.", file=sys.stderr)
    return bool(found)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except subprocess.CalledProcessError as e:
        print(f"git failed: {e.args[1][3]}", file=sys.stderr)
        sys.exit(2)
