"""Builds the update test, signs candidates with keys that exist only during the
run, and checks in QEMU which of them the firmware accepts.

    python3 test/update/run.py [--hardened] [BUILD_DIRECTORY]

With --hardened the emulated chip gets secure boot, flash and NVS encryption and
anti-rollback from the computer, as in ../../hardened/provision.py. Its eFuses are a file.

Needs an activated ESP-IDF and qemu-system-riscv32 (or its path in QEMU).
"""
import contextlib
import hashlib
import os
import pathlib
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time

HERE = pathlib.Path(__file__).resolve().parent
sys.path.append(str(HERE.parents[1] / "hardened"))
from provision import close, provision, state, steps, write

SLOT, FLASH, CANDIDATES = 0x5C000, 4 << 20, 0x120000
SECURE_VERSION, NAME, RELEASE = 32 + 4, 32 + 48, 32 + 256  # in the image
SECRET = b"a value that only the board may know"  # main/hardened.c
# Of the 64 KiB for the bootloader. Nothing can make room later.
BOOTLOADER, RESERVE = 0x10000, 0x4000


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


def wait_for(path, condition):
    with open(path, "rb") as flash:
        end = time.monotonic() + 60
        while not condition(lambda at, size: os.pread(flash.fileno(), size, at)):
            if time.monotonic() > end:
                sys.exit("FAILED\nthe moment for the loss of power did not come")
            time.sleep(0.001)


def emulate(build, last, *options, until=None):
    """Runs until a line starts with `last`. With `until`, the power fails as soon as this
    function finds in the flash what it waits for."""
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
                if until:
                    wait_for(build / "flash.bin", until)
                break
        else:
            sys.exit(f"FAILED\nno line {last!r}")
        timer.cancel()
    finally:
        qemu.kill()
        qemu.wait()
    return lines


@contextlib.contextmanager
def download_mode(build, chip):
    """Starts the chip for the tools of the computer, and gives their port."""
    with socket.create_server(("127.0.0.1", 0)) as free:
        port = free.getsockname()[1]
    qemu = subprocess.Popen(
        [os.environ.get("QEMU", "qemu-system-riscv32"), "-nographic", "-monitor", "none",
         "-machine", "esp32c3", "-drive", f"file={build}/flash.bin,if=mtd,format=raw", *chip,
         "-global", "driver=esp32c3.gpio,property=strap_mode,value=0x02",
         "-serial", f"tcp:127.0.0.1:{port},server=on,wait=off"],
        stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL)
    try:
        time.sleep(1)
        yield f"socket://127.0.0.1:{port}"
    finally:
        qemu.kill()
        qemu.wait()


def protect(build, chip, app, private, digests):
    """Gives the chip its protections, as the computer that sets up a board."""
    files = private / "flash", digests, 2
    # The power fails after each step, one further every time, until all are done.
    for last in range(len(steps(*files))):
        with download_mode(build, chip) as port:
            for step, name in enumerate(provision(port, *files)):
                print(f"eFuses: {name}")
                if step == last:
                    break
    emulate(build, "starts, download mode open", *chip)
    # Something has gone wrong in the flash. The computer can still correct it.
    flash = build / "flash.bin"
    good = flash.read_bytes()
    flash.write_bytes(good[:0x20000] + bytes(4096) + good[0x21000:])
    (private / "part").write_bytes(app[:4096])
    with download_mode(build, chip) as port:
        write(port, 0x20000, private / "part")
    if flash.read_bytes() != good:
        sys.exit("FAILED\nthe flash was not corrected")
    emulate(build, "starts, download mode open", *chip)
    with download_mode(build, chip) as port:
        close(port)
    with download_mode(build, chip) as port:
        try:
            state(port)
        except SystemExit:
            print("closed for the tools")
        else:
            sys.exit("FAILED\nthe download mode is still open")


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
    air = HERE.parents[1]
    profile = f"{air}/hardened/sdkconfig.defaults;{HERE}/sdkconfig.hardened" if hardened else f"{air}/sdkconfig.signed"
    run("idf.py", "-C", HERE, "-B", build, f"-DSDKCONFIG={build}/sdkconfig",
        "-DIDF_TARGET=esp32c3", f"-DSDKCONFIG_DEFAULTS={HERE}/sdkconfig.defaults;{profile}",
        f"-DHARDENED={'ON' if hardened else 'OFF'}", "build")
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
            # The chip trusts the keys whose digests the computer writes, and no others.
            run("espsecure", "sign-data", "-v", "2", "-k", private / "spare", "--append-signatures",
                "-o", private / "out", private / "boot")
            bootloader = (private / "out").read_bytes()
            free = BOOTLOADER - len(bootloader)
            print(f"bootloader: {len(bootloader)} bytes with signatures, {free} free")
            if free < RESERVE:
                sys.exit(f"FAILED\nless than {RESERVE} bytes are free")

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

        parts = [(0, bootloader),
                 (0x10000 if hardened else 0x8000, (build / "partition_table/partition-table.bin").read_bytes()),
                 (0x12000 if hardened else 0x10000, (build / "ota_data_initial.bin").read_bytes()),
                 (0x20000, good)]
        offered = [(CANDIDATES + i * SLOT, struct.pack("<28sI", name.encode(), len(image)) + image)
                   for i, (name, image) in enumerate(candidates.items())]
        assert all(len(data) <= SLOT for _, data in offered)
        # Stands for the networks, the managers and the identity. No update may touch it.
        settings = bytes(i % 251 for i in range(0x6000))

        def fill(parts):
            flash = bytearray(b"\xff" * FLASH)
            for at, data in parts:
                flash[at : at + len(data)] = data
            (build / "flash.bin").write_bytes(flash)

        if hardened:
            # A chip of revision 0.3 that has never started
            efuse = build / "efuse.bin"
            efuse.write_bytes(bytes.fromhex("0" * 77 + "c" + "0" * 1970))
            chip = ["-drive", f"file={efuse},if=none,format=raw,id=efuse",
                    "-global", "driver=nvram.esp32c3.efuse,property=drive,value=efuse",
                    "-global", "driver=timer.esp32c3.timg,property=wdt_disable,value=true"]
            # On a chip without protections the program does not start, and nothing is written.
            empty = efuse.read_bytes()
            fill(parts)
            emulate(build, "this chip is not protected", *chip)
            if efuse.read_bytes() != empty or (build / "flash.bin").read_bytes()[:CANDIDATES].count(good) != 1:
                sys.exit("FAILED\nthe bootloader has changed an ordinary chip")

            (private / "flash").write_bytes(os.urandom(32))
            digests = []
            for key in "owner", "spare":
                digests.append(private / f"{key}.digest")
                run("espsecure", "digest-sbv2-public-key", "-k", private / key, "-o", digests[-1])
            for i, (at, data) in enumerate(parts):
                (private / "in").write_bytes(data)
                run("espsecure", "encrypt-flash-data", "--aes-xts", "-k", private / "flash",
                    "--address", hex(at), "-o", private / "out", private / "in")
                parts[i] = at, (private / "out").read_bytes()
            fill(parts + offered)
            protect(build, chip, parts[-1][1], private, digests)
        else:
            fill(parts + offered + [(0x9000, settings)])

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

    first = ["running ota_0", "protected, eFuse version 2"]
    provisioned, ready = efuse.read_bytes(), (build / "flash.bin").read_bytes()
    empty = b"\xff" * 32
    # The power fails during the first start, when the board has prepared the key of its
    # settings, and when it has written the first of them.
    for at in 0x11000, 0x14000:
        emulate(build, "", *chip, until=lambda read: read(at, 32) != empty)
        lines = emulate(build, "secret", *chip)
        compare(lines, [*first, "secret kept" if "secret kept" in lines else "secret stored"])
        (build / "flash.bin").write_bytes(ready)
    # The power fails while the next image is being written to ota_1, which was erased before.
    # A quarter is there, and the end is not.
    quarter, end = 0xA0000 + len(good) // 4 // 32 * 32, 0xA0000 + len(good) - 4096

    def partly(read):
        return read(quarter, 32) != empty and read(end, 32) == empty

    last = offers[-2]
    compare(emulate(build, last, *chip, until=partly), [*first, "secret stored", *offers[:-1]])
    written = (build / "flash.bin").read_bytes()
    if not partly(lambda at, size: written[at : at + size]):
        sys.exit("FAILED\nthe power did not fail during the update")
    if efuse.read_bytes() != provisioned:
        sys.exit("FAILED\nthe board has written eFuses before an update was confirmed")
    update = ["running ota_1", "protected, eFuse version 2", "secret kept"]
    compare(emulate(build, "done", *chip), [
        *first, "secret kept", *offers,
        *update, "not confirmed",  # the previous version returns
        *first, "secret kept", *offers,
        *update, "confirmed, eFuse version 3", "done"])
    if sum((a ^ b).bit_count() for a, b in zip(efuse.read_bytes(), provisioned)) != 1:
        sys.exit("FAILED\nthe update has written more than its version to the eFuses")
    contents = (build / "flash.bin").read_bytes()[:CANDIDATES]
    for what, plain in ("secret", SECRET), ("bootloader", bootloader[:64]), ("program", good[4096:4160]):
        if plain in contents:
            sys.exit(f"FAILED\nthe {what} is readable in the flash")
    print("passed")


if __name__ == "__main__":
    main()
