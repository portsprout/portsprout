"""Builds the update test, signs candidates with keys that exist only during the
run, and checks in QEMU which of them the firmware accepts.

    python3 test/update/run.py [--hardened] [BUILD_DIRECTORY]

With --hardened the emulated chip gets secure boot, flash and NVS encryption and
anti-rollback. The eFuses are a file, and no real chip is touched.

Needs an activated ESP-IDF and qemu-system-riscv32 (or its path in QEMU).
"""
import hashlib
import os
import pathlib
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
SLOT, FLASH, CANDIDATES = 0x5C000, 4 << 20, 0x120000
SECURE_VERSION, NAME, RELEASE = 32 + 4, 32 + 48, 32 + 256  # in the image
SECRET = b"a value that only the board may know"  # main/hardened.c


def run(*command):
    done = subprocess.run([str(c) for c in command], capture_output=True, text=True)
    if done.returncode:
        sys.exit(done.stdout[-4000:] + done.stderr[-4000:])


def rehash(image):
    """Makes the checksum and the hash of a changed image valid again."""
    at, checksum = 24, 0xEF
    for _ in range(image[1]):
        size = struct.unpack_from("<I", image, at + 4)[0]
        for b in image[at + 8 : at + 8 + size]:
            checksum ^= b
        at += 8 + size
    at |= 15
    image[at] = checksum
    image[at + 1 : at + 33] = hashlib.sha256(image[: at + 1]).digest()
    return image


def emulate(build, last, *options, wait=0):
    """Runs until a line starts with `last`, and cuts the power after `wait` seconds."""
    qemu = subprocess.Popen(
        [os.environ.get("QEMU", "qemu-system-riscv32"), "-nographic", "-machine", "esp32c3",
         "-drive", f"file={build}/flash.bin,if=mtd,format=raw", *options],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        errors="replace")
    lines = []
    try:
        timer = threading.Timer(300, qemu.kill)
        timer.start()
        for line in qemu.stdout:
            print(line, end="")
            lines.append(line.strip())
            if line.startswith(last):
                time.sleep(wait)
                break
        timer.cancel()
    finally:
        qemu.kill()
        qemu.wait()
    return lines


def compare(lines, expected):
    # A program that is not confirmed refuses all updates, whatever they are.
    if any("has not confirmed state" in line for line in lines):
        sys.exit("FAILED\nthe candidates were not checked")
    known = ("running", "protected", "secret", "not confirmed", "confirmed", "done")
    seen = [line for line in lines if line.startswith(known) or ": refused" in line or ": accepted" in line]
    if seen != expected:
        sys.exit(f"FAILED\nexpected {expected}\nseen     {seen}")


def main():
    hardened = "--hardened" in sys.argv
    folders = [a for a in sys.argv[1:] if a != "--hardened"]
    build = pathlib.Path(folders[0] if folders else tempfile.mkdtemp())
    profile = HERE / "sdkconfig.hardened" if hardened else HERE.parents[1] / "sdkconfig.signed"
    defaults = f"{HERE}/sdkconfig.defaults;{profile}"
    run("idf.py", "-C", HERE, "-B", build, f"-DSDKCONFIG={build}/sdkconfig",
        "-DIDF_TARGET=esp32c3", f"-DSDKCONFIG_DEFAULTS={defaults}", "build")
    unsigned = (build / "update_test.bin").read_bytes()

    with tempfile.TemporaryDirectory() as private:
        private = pathlib.Path(private)
        for key in "owner", "spare", "other":
            run("espsecure", "generate-signing-key", "-v", "2", "-s", "rsa3072", private / key)

        def signed(image, key="owner"):
            (private / "in").write_bytes(image)
            run("espsecure", "sign-data", "-v", "2", "-k", private / key,
                "-o", private / "out", private / "in")
            return (private / "out").read_bytes()

        def changed(*fields, key="owner"):
            image = bytearray(unsigned)
            for at, data in fields:
                image[at : at + len(data)] = data
            return signed(rehash(image), key)

        bootloader = (build / "bootloader/bootloader.bin").read_bytes()
        if hardened:
            (private / "boot").write_bytes(signed(bootloader))
            # The chip trusts the keys that have signed its first bootloader, and no others.
            run("espsecure", "sign-data", "-v", "2", "-k", private / "spare", "--append-signatures",
                "-o", private / "out", private / "boot")
            bootloader = (private / "out").read_bytes()
            assert len(bootloader) <= 0x8000

        good = signed(unsigned)
        bit = bytearray(good)
        bit[len(unsigned) // 4] ^= 1
        assert unsigned[RELEASE : RELEASE + 8] == b"PSPR" + struct.pack("<I", 2)
        candidates = {
            # First, on an empty slot. Later the rest of an earlier candidate with
            # the same content would complete it.
            "cut": good[:-4096],
            "unsigned": unsigned,
            "other key": signed(unsigned, "other"),
            "changed bit": rehash(bit),
            "older": changed((RELEASE + 4, struct.pack("<I", 1))),
            "other project": changed((NAME, b"other".ljust(32, b"\0"))),
            "no release": changed((RELEASE, bytes(8))),
            "newer": changed((RELEASE + 4, struct.pack("<I", 3))),
        }

        if hardened:
            del candidates["no release"], candidates["newer"]
            one, three = struct.pack("<I", 1), struct.pack("<I", 3)
            candidates["older for the chip"] = changed((SECURE_VERSION, one))
            candidates["newer"] = changed((RELEASE + 4, three), (SECURE_VERSION, three), key="spare")

    flash = bytearray(b"\xff" * FLASH)
    for at, data in (
        (0, bootloader),
        (0x8000, (build / "partition_table/partition-table.bin").read_bytes()),
        (0x10000, (build / "ota_data_initial.bin").read_bytes()),
        (0x20000, good),
    ):
        flash[at : at + len(data)] = data
    for i, (name, image) in enumerate(candidates.items()):
        assert len(image) + 32 <= SLOT
        at = CANDIDATES + i * SLOT
        flash[at : at + 32 + len(image)] = struct.pack("<28sI", name.encode(), len(image)) + image
    # Stands for the networks, the managers and the identity. No update may touch it.
    settings = bytes(i % 251 for i in range(0x6000))
    if not hardened:
        flash[0x9000:0xF000] = settings
    (build / "flash.bin").write_bytes(flash)

    # The first four fail in ESP-IDF, the others in the check that follows it.
    offers = []
    for name in candidates:
        if name == "newer":
            offers += [f"{name}: accepted, starts ota_1"]
        elif hardened or list(candidates).index(name) < 4:
            offers += [f"{name}: refused, starts ota_0"]
        else:
            offers += [f"{name}: refused, starts ota_0, erased"]
        if name == "other project":
            offers += ["expected project: accepted, starts ota_1"]

    if not hardened:
        compare(emulate(build, "done"), ["running ota_0", *offers, "running ota_1", "done"])
        if (build / "flash.bin").read_bytes()[0x9000:0xF000] != settings:
            sys.exit("FAILED\nan update has changed the settings")
        print("passed")
        return

    # A chip of revision 0.3 that has never started
    (build / "efuse.bin").write_bytes(bytes.fromhex("0" * 77 + "c" + "0" * 1970))
    options = ["-drive", f"file={build}/efuse.bin,if=none,format=raw,id=efuse",
               "-global", "driver=nvram.esp32c3.efuse,property=drive,value=efuse",
               "-global", "driver=timer.esp32c3.timg,property=wdt_disable,value=true"]
    first = ["running ota_0", "protected, eFuse version 2"]
    # The power fails while the next image is being written to ota_1.
    last = offers[-2]
    compare(emulate(build, last, *options, wait=0.5), [*first, "secret stored", *offers[:-1]])
    written = (build / "flash.bin").read_bytes()[0xA0000 : 0xA0000 + len(good)]
    if written[:4096] == b"\xff" * 4096 or written[-4096:] != b"\xff" * 4096:
        sys.exit("FAILED\nthe power did not fail during the update")
    update = ["running ota_1", "protected, eFuse version 2", "secret kept"]
    compare(emulate(build, "done", *options), [
        *first, "secret kept", *offers,
        *update, "not confirmed",  # the previous version returns
        *first, "secret kept", *offers,
        *update, "confirmed, eFuse version 3", "done"])
    contents = (build / "flash.bin").read_bytes()[:CANDIDATES]
    for what, plain in ("secret", SECRET), ("bootloader", bootloader[:64]), ("program", good[4096:4160]):
        if plain in contents:
            sys.exit(f"FAILED\nthe {what} is readable in the flash")
    print("passed")


main()
