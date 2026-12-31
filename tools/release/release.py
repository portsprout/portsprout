#!/usr/bin/env python3
"""Makes the files of a firmware release from build folders, and checks them.

    release.py make [--dev] NEW_FOLDER BUILD_FOLDER...
    release.py check [--dev] FOLDER

One build folder for each service. --dev accepts builds that are not a release, to try
this program. README.md describes the files.
"""
import datetime
import hashlib
import json
import pathlib
import re
import struct
import sys
import tempfile

import notices

SERVICES = ["portsprout_air", "portsprout_air_wireguard"]
PAGE = "https://github.com/portsprout/portsprout/releases/tag/v"
NUMBER = r"(?:0|[1-9]\d*)"
IDENTIFIER = rf"(?:{NUMBER}|\d*[A-Za-z-][0-9A-Za-z-]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(-{IDENTIFIER}(\.{IDENTIFIER})*)?", re.A)
# The ability to store a route. The other options in firmware/air/main/update.c belong to one
# owner: a route would publish an address, and an update would take it away or bring one.
ALLOWED = 8
SLOT, TABLE_OFFSET, TABLE_SIZE = 0x1E0000, 0x8000, 0x1000
PRODUCT = "portsprout-air"
FACTS = "service", "build", "security", "options"
MAIN, NOTICES = "release.json", "NOTICES.txt"
SIGNATURES = {MAIN + ".minisig", MAIN + ".minisig2"}


class Refused(Exception):
    pass


def need(condition, text):
    if not condition:
        raise Refused(text)


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def number(version):
    """Whether this is the version of a release. A build from a working tree has "dev" in it.
    Each of the three numbers fits in 64 bits, as sprout reads them."""
    return (VERSION.fullmatch(version) and len(version) < 32
            and all(int(n) < 2 ** 64 for n in version.partition("-")[0].split("."))
            and "dev" not in re.split(r"[.-]", version))


def program(data, name):
    """Checks a program for the ESP32-C3 like its ROM code, and returns its descriptor."""
    need(len(data) > 304 and data[0] == 0xE9, f"{name} is not a program")
    need(struct.unpack_from("<H", data, 12)[0] == 5, f"{name} is for another chip")
    end = 24
    for _ in range(data[1]):
        need(end + 8 <= len(data), f"{name} is incomplete")
        end += 8 + struct.unpack_from("<I", data, end + 4)[0]
    end = (end + 16) // 16 * 16
    need(data[23] == 1 and data[end:] == hashlib.sha256(data[:end]).digest(),
         f"{name} is damaged or has something after its hash")
    return data[32:288]


def describe(data, name):
    """What an application says about itself, and the hash of its program."""
    d = program(data, name)
    need(d[:4] == b"\x32\x54\xcd\xab" and data[288:292] == b"PSPR", f"{name} is not Portsprout")
    magic, options = struct.unpack_from("<4sI", data, 296)
    need(magic == b"PSPO" and options & ~ALLOWED == 0, f"{name} was built with an option")

    def text(at):
        return d[at:at + 32].split(b"\0")[0].decode("ascii")

    return {"service": text(48), "version": text(16), "build": d[144:148].hex(),
            "security": struct.unpack_from("<I", data, 292)[0], "options": options}, d[144:176].hex()


def names(service, version):
    return {"image": f"{service}-{version}.bin",
            "bootloader": f"bootloader-{service}-{version}.bin",
            "table": f"partition-table-{service}-{version}.bin"}


def check(folder, dev=False):
    """Every file agrees with release.json, and every image with what is said about it."""
    release = json.loads((folder / MAIN).read_text())
    version = release["version"]
    need(release["format"] == 1, "unknown format")
    need(release["product"] == PRODUCT, "another product")
    need(number(version) or dev and VERSION.fullmatch(version), f"{version} is not a release")
    date = release["date"]
    need(datetime.date.fromisoformat(date).isoformat() == date, "a date in another form")
    need(release["notes"] == PAGE + version, "wrong link to the notes")
    need([i["service"] for i in release["images"]] == SERVICES, "not one image of each service")
    known = {MAIN, NOTICES}
    for image in release["images"]:
        files = {}
        for part, name in names(image["service"], version).items():
            data = files[part] = (folder / name).read_bytes()
            said = {"file": name, "size": len(data), "sha256": sha256(data)}
            need(image[part] == said, f"{name} differs from {MAIN}")
            known.add(name)
        about, _ = describe(files["image"], image["image"]["file"])
        said = {"version": version, **{k: image[k] for k in FACTS}}
        need(about == said, f"{image['image']['file']} says {about}")
        need(len(files["image"]) <= SLOT, "an image is larger than its slot")
        program(files["bootloader"], image["bootloader"]["file"])
        need(len(files["bootloader"]) <= TABLE_OFFSET, "a bootloader is too large")
        table = files["table"]
        need(table[:2] == b"\xaa\x50" and len(table) <= TABLE_SIZE, "a partition table is damaged")
    there = {p.name for p in folder.iterdir()}
    if there >= SIGNATURES:
        known |= SIGNATURES
    need(there == known, f"missing or additional files: {sorted(there ^ known)}")
    need((folder / NOTICES).stat().st_size > 0, "no notices")
    return version


def make(folder, builds, collect=notices.collect, dev=False, date=None):
    need(not folder.exists(), f"{folder} exists")
    found = {}
    for build in builds:
        facts = json.loads((build / "project_description.json").read_text())
        data = (build / facts["app_bin"]).read_bytes()
        about, program_hash = describe(data, facts["app_bin"])
        need(program_hash == sha256((build / facts["app_elf"]).read_bytes()),
             f"{facts['app_bin']} was not made from {facts['app_elf']}")
        need(about["service"] not in found, f"two builds of {about['service']}")
        found[about["service"]] = about, build, {
            "image": data,
            "bootloader": (build / "bootloader/bootloader.bin").read_bytes(),
            "table": (build / "partition_table/partition-table.bin").read_bytes(),
        }
    need(sorted(found) == SERVICES, f"builds of {', '.join(SERVICES)} are needed")
    version = found[SERVICES[0]][0]["version"]

    files, images = {}, []
    for service in SERVICES:
        about, _, parts = found[service]
        entry = {k: about[k] for k in FACTS}
        for part, name in names(service, version).items():
            files[name] = parts[part]
            entry[part] = {"file": name, "size": len(parts[part]), "sha256": sha256(parts[part])}
        images.append(entry)
    date = date or datetime.datetime.now(datetime.timezone.utc).date().isoformat()
    release = {"format": 1, "product": PRODUCT, "version": version, "date": date,
               "notes": PAGE + version, "images": images}
    files[MAIN] = (json.dumps(release, indent=2) + "\n").encode()
    files[NOTICES] = collect({s: found[s][1] for s in SERVICES}).encode()
    with tempfile.TemporaryDirectory(dir=folder.parent) as place:
        new = pathlib.Path(place) / "new"
        new.mkdir()
        for name, data in files.items():
            (new / name).write_bytes(data)
        check(new, dev)
        new.rename(folder)
    return version


def main():
    dev = "--dev" in sys.argv
    command, *paths = [a for a in sys.argv[1:] if a != "--dev"] or [""]
    paths = [pathlib.Path(p).resolve() for p in paths]
    try:
        if command == "make" and len(paths) > 1:
            print(make(paths[0], paths[1:], dev=dev))
        elif command == "check" and len(paths) == 1:
            print(check(paths[0], dev))
        else:
            sys.exit(__doc__)
    except (Refused, OSError, KeyError, ValueError) as e:
        sys.exit(f"error: {e}")


if __name__ == "__main__":
    main()
