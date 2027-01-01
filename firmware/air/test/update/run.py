"""Builds the update test, signs candidates with keys that exist only during the
run, and checks in QEMU which of them the firmware accepts.

    python3 test/update/run.py [BUILD_DIRECTORY]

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

HERE = pathlib.Path(__file__).resolve().parent
SLOT, FLASH, CANDIDATES = 0x5C000, 4 << 20, 0x120000
NAME, RELEASE = 32 + 48, 32 + 256  # in the image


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


def main():
    build = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else tempfile.mkdtemp())
    defaults = f"{HERE}/sdkconfig.defaults;{HERE.parents[1]}/sdkconfig.signed"
    run("idf.py", "-C", HERE, "-B", build, f"-DSDKCONFIG={build}/sdkconfig",
        "-DIDF_TARGET=esp32c3", f"-DSDKCONFIG_DEFAULTS={defaults}", "build")
    unsigned = (build / "update_test.bin").read_bytes()

    with tempfile.TemporaryDirectory() as private:
        private = pathlib.Path(private)
        for key in "owner", "other":
            run("espsecure", "generate-signing-key", "-v", "2", "-s", "rsa3072", private / key)

        def signed(image, key="owner"):
            (private / "in").write_bytes(image)
            run("espsecure", "sign-data", "-v", "2", "-k", private / key,
                "-o", private / "out", private / "in")
            return (private / "out").read_bytes()

        def changed(at, data):
            image = bytearray(unsigned)
            image[at : at + len(data)] = data
            return signed(rehash(image))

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
            "older": changed(RELEASE + 4, struct.pack("<I", 1)),
            "other project": changed(NAME, b"other".ljust(32, b"\0")),
            "no release": changed(RELEASE, bytes(8)),
            "newer": changed(RELEASE + 4, struct.pack("<I", 3)),
        }

    flash = bytearray(b"\xff" * FLASH)
    for at, data in (
        (0, (build / "bootloader/bootloader.bin").read_bytes()),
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
    flash[0x9000:0xF000] = settings
    (build / "flash.bin").write_bytes(flash)

    qemu = subprocess.Popen(
        [os.environ.get("QEMU", "qemu-system-riscv32"), "-nographic", "-machine", "esp32c3",
         "-drive", f"file={build}/flash.bin,if=mtd,format=raw"],
        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True,
        errors="replace")
    lines = []
    try:
        timer = threading.Timer(300, qemu.kill)
        timer.start()
        for line in qemu.stdout:
            print(line, end="")
            lines.append(line.strip())
            if line.startswith("done"):
                break
        timer.cancel()
    finally:
        qemu.kill()

    # The first four fail in ESP-IDF, the others in the check that follows it.
    expected = ["running ota_0"]
    for name in candidates:
        if name == "newer":
            expected += [f"{name}: accepted, starts ota_1"]
        elif list(candidates).index(name) < 4:
            expected += [f"{name}: refused, starts ota_0"]
        else:
            expected += [f"{name}: refused, starts ota_0, erased"]
        if name == "other project":
            expected += ["expected project: accepted, starts ota_1"]
    expected += ["running ota_1", "done"]
    seen = [line for line in lines if line in expected or ": refused" in line or ": accepted" in line]
    if seen != expected:
        sys.exit(f"FAILED\nexpected {expected}\nseen     {seen}")
    if (build / "flash.bin").read_bytes()[0x9000:0xF000] != settings:
        sys.exit("FAILED\nan update has changed the settings")
    print("passed")


main()
