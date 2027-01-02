"""Builds the firmware with the hardened profile, sets it up in QEMU, and checks what it leaves
in the flash, what the USB port accepts and shows, and what a reset erases.

    python3 test/hardened.py tailscale|wireguard [--vpn] [BUILD_DIRECTORY]

With --vpn, which needs Go, tools/wgtest then connects to the WireGuard image and stores what
only arrives through the VPN.

All keys and settings exist only during the run, and the board reaches no network. Needs an
activated ESP-IDF, qemu-system-riscv32 (or its path in QEMU) and, for Tailscale, MICROLINK_DIR.
"""
import os
import pathlib
import queue
import subprocess
import sys
import tempfile
import threading
import time

AIR = pathlib.Path(__file__).resolve().parents[1]
sys.path.append(f"{os.environ['IDF_PATH']}/components/nvs_flash/nvs_partition_tool")
from nvs_parser import NVS_Partition
from update.run import download_mode, run
from provision import close, provision

KEYS, NVS, NVS_END = 0x11000, 0x14000, 0x1A000
TABLE, OTADATA, APP, SLOT, FLASH = 0x10000, 0x12000, 0x20000, 0x1E0000, 4 << 20
SECURITY_VERSION = 1
DAMAGED, DOWNLOAD_MODE_OPEN, NOT_PROTECTED, WAITING, FAILED = range(251, 256)
BUTTON = "-global", "driver=esp32c3.gpio,property=strap_mode,value=0x0c"  # main/emulated.c
SSID, PASSWORD, HOST = b"Example Home", b"a passphrase for one run", b"vpn.example.com"
SERVICES = {
    "tailscale": {
        "image": "portsprout_air_hard",
        "manager": bytes([100, 64, 0, 15]),
        "secrets": {("air", "wifi"), ("microlink", "machine_pri"), ("microlink", "wg_private"),
                    ("microlink", "disco_pri")},
    },
    "wireguard": {
        "image": "portsprout_air_wireguard_hard",
        "manager": bytes([198, 51, 100, 1]),
        "secrets": {("air", "wifi"), ("wg", "key"), ("wg", "config")},
    },
}


def fail(text):
    sys.exit(f"FAILED\n{text}")


def slip(frame):
    return b"\xc0" + frame.replace(b"\xdb", b"\xdb\xdd").replace(b"\xc0", b"\xdb\xdc") + b"\xc0"


class Board:
    """The running chip. The end of the block is a loss of power."""

    def __init__(self, flash, chip, *options):
        self.qemu = subprocess.Popen(
            [os.environ.get("QEMU", "qemu-system-riscv32"), "-nographic", "-monitor", "none",
             "-serial", "stdio", "-machine", "esp32c3", "-drive", f"file={flash},if=mtd,format=raw",
             "-net", "nic,model=open_eth", "-net", "user,restrict=on", *chip, *options],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.output, self.frames = b"", queue.Queue()
        threading.Thread(target=self.read, daemon=True).start()

    def __enter__(self):
        return self

    def __exit__(self, *_):
        self.qemu.kill()
        self.qemu.wait()

    def read(self):
        rest = b""
        while data := os.read(self.qemu.stdout.fileno(), 4096):
            self.output += data
            *parts, rest = (rest + data).split(b"\xc0")
            for part in filter(None, parts):
                self.frames.put(part.replace(b"\xdb\xdc", b"\xc0").replace(b"\xdb\xdd", b"\xdb"))

    def send(self, kind, body=b""):
        self.qemu.stdin.write(slip(kind + body))
        self.qemu.stdin.flush()

    def until(self, condition, seconds=90):
        """All frames up to the first one that meets the condition"""
        seen, end = [], time.monotonic() + seconds
        while not seen or not condition(seen[-1]):
            try:
                seen.append(self.frames.get(timeout=max(0, end - time.monotonic())))
            except queue.Empty:
                fail(f"the board did not get there: {self.output[-400:]}")
        return seen

    def during(self, seconds):
        time.sleep(seconds)
        return [self.frames.get() for _ in range(self.frames.qsize())]


def ready(frame):
    return frame.startswith(b"Rportsprout-air")


def state(value):
    return lambda frame: frame[:1] == b"S" and len(frame) == 19 and frame[1] == value


def online(frame):
    return frame[:1] == b"S" and len(frame) == 19 and frame[1] not in (WAITING, FAILED)


def closed(frames):
    """Nothing but the state may be in them, and what the ROM prints at each start."""
    for frame in frames:
        if not frame.startswith(b"ESP-ROM:") and (frame[:1] != b"S" or len(frame) != 19 or any(frame[2:])):
            fail(f"a board with settings shows {frame}")


class Storage:
    def __init__(self, flash, key, private):
        self.raw, self.key, self.private = flash.read_bytes(), key, private
        run("espsecure", "decrypt-flash-data", "--aes-xts", "-k", key, "--address", 0,
            "-o", private / "plain.bin", flash)
        self.plain = (private / "plain.bin").read_bytes()
        self.entries, self.places = {}, {}
        if self.raw[KEYS : KEYS + 32] == b"\xff" * 32:
            return
        (private / "keys.bin").write_bytes(self.plain[KEYS : KEYS + 0x1000])
        (private / "nvs.bin").write_bytes(self.raw[NVS:NVS_END])
        run(sys.executable, "-m", "esp_idf_nvs_partition_gen", "decrypt", private / "nvs.bin",
            private / "keys.bin", private / "nvs.plain.bin")
        self.settings = bytearray((private / "nvs.plain.bin").read_bytes())
        for at in range(0, len(self.settings), 32):
            if self.raw[NVS + at : NVS + at + 32] == bytes(32):  # erased, and not encrypted
                self.settings[at : at + 32] = bytes(32)
        areas = {}
        written = [(page, entry) for page in NVS_Partition("nvs", self.settings).pages
                   if not page.is_empty for entry in page.entries if entry.state == "Written"]
        for _, entry in written:
            if entry.metadata["namespace"] == 0:
                areas[entry.data["value"]] = entry.key
        for page, entry in written:
            kind = entry.metadata["type"]
            if entry.metadata["namespace"] == 0 or kind == "blob_index":
                continue
            value = b"".join(bytes(child.raw) for child in entry.children)
            value = value[: entry.data["size"]] if value else bytes(entry.raw[24:32])
            name = areas.get(entry.metadata["namespace"]), entry.key
            self.entries[name] = self.entries.get(name, b"") + value
            self.places[name] = NVS + page.start_address + 64 + 32 * entry.index

    def blocks(self):
        """What is written in nvs, without the headers of the pages."""
        entries = (self.raw[page + at : page + at + 32]
                   for page in range(NVS, NVS_END, 0x1000) for at in range(64, 0x1000, 32))
        return {entry for entry in entries if entry not in (b"\xff" * 32, bytes(32))}


def check_secrets(storage, secrets, known):
    """Every stored value must be readable with the keys, and only with them and in nvs."""
    missing = secrets - storage.entries.keys()
    if missing:
        fail(f"not stored: {missing}")
    print("stored:", ", ".join(sorted("/".join(map(str, name)) for name in storage.entries)))
    # A shorter value, such as a counter, can be anywhere by chance.
    values = {"/".join(name): value for name, value in storage.entries.items() if len(value) >= 16}
    outside = storage.plain[:NVS] + storage.plain[NVS_END:]
    for name, value in (values | known).items():
        # A long value is in several entries of 32 bytes.
        part = value[:32]
        if part not in storage.settings:
            fail(f"the search does not find {name}")  # so it could not find a leak either
        if part in storage.raw:
            fail(f"{name} is readable in the flash")
        if part in outside:
            fail(f"{name} is also stored outside nvs")
    for area, name in storage.entries:
        for word in (area, name):
            if len(word) >= 4 and word.encode() in storage.raw[NVS:NVS_END]:
                fail(f"the name {word} is readable in nvs")


def main():
    name, *rest = sys.argv[1:]
    service, vpn = SERVICES[name], "--vpn" in rest
    folders = [a for a in rest if a != "--vpn"]
    build = pathlib.Path(folders[0] if folders else tempfile.mkdtemp())
    run("idf.py", "-C", AIR, "-B", build, f"-DSDKCONFIG={build}/sdkconfig", "-DIDF_TARGET=esp32c3",
        f"-DAIR_SERVICE={name}", "-DAIR_EMULATED=ON", "-DAIR_HARDENED=ON", "build")
    with tempfile.TemporaryDirectory() as private:
        check(name, service, build, pathlib.Path(private), vpn)
    print("passed")


def through_vpn(private, chip, flash, secrets):
    """Starts from the empty board in `flash`."""
    board = private / "vpn"
    board.mkdir()
    (board / "flash.bin").write_bytes(flash)
    (board / "flash_args").write_text("0x0 flash.bin\n")
    (board / "qemu").write_text(f'#!/bin/sh\nexec {os.environ.get("QEMU", "qemu-system-riscv32")} "$@" {" ".join(chip)}\n')
    (board / "qemu").chmod(0o700)
    done = subprocess.run(
        ["go", "test", "-count=1", "-v", "-run", "^TestBoardStores$", "."], cwd=AIR.parents[1] / "tools/wgtest",
        env=os.environ | {"WGTEST_BUILD": str(board), "WGTEST_QEMU": str(board / "qemu"),
                          "WGTEST_FLASH": str(board / "after")}, capture_output=True, text=True)
    if done.returncode or not (board / "after").exists():
        fail(done.stdout[-2000:] + done.stderr[-2000:])
    check_secrets(Storage(board / "after", private / "key", private),
                  secrets | {("air", "wifi1"), ("tailscale", "auth")},
                  {"the second passphrase": b"example passphrase 1", "the auth key": b"tskey-auth-example-0123456789"})


def check(name, service, build, private, vpn):
    flash, efuse, key = private / "flash.bin", private / "efuse", private / "key"
    chip = ("-drive", f"file={efuse},if=none,format=raw,id=efuse",
            "-global", "driver=nvram.esp32c3.efuse,property=drive,value=efuse",
            "-global", "driver=timer.esp32c3.timg,property=wdt_disable,value=true")

    def start(*options):
        return Board(flash, chip, *options)

    def stored():
        return Storage(flash, key, private)

    # Build, sign, encrypt and provision, as in update/run.py
    key.write_bytes(os.urandom(32))
    run("espsecure", "generate-signing-key", "-v", "2", "-s", "rsa3072", private / "owner")
    run("espsecure", "digest-sbv2-public-key", "-k", private / "owner", "-o", private / "digest")
    content = bytearray(b"\xff" * FLASH)
    for at, file, sign in ((0, "bootloader/bootloader.bin", True),
                           (TABLE, "partition_table/partition-table.bin", False),
                           (OTADATA, "ota_data_initial.bin", False), (APP, service["image"] + ".bin", True)):
        source = build / file
        if sign:
            run("espsecure", "sign-data", "-v", "2", "-k", private / "owner", "-o", private / "signed", source)
            source = private / "signed"
        print(f"{file}: {source.stat().st_size} bytes")
        run("espsecure", "encrypt-flash-data", "--aes-xts", "-k", key, "--address", hex(at),
            "-o", private / "encrypted", source)
        data = (private / "encrypted").read_bytes()
        content[at : at + len(data)] = data
    flash.write_bytes(content)
    # A chip that has never started. Without its calibration from the factory ESP-IDF measures at
    # the start, which QEMU cannot do.
    fuses = bytearray(1024)
    fuses[38] = 0x0C  # WAFER_VERSION_MINOR 3
    fuses[64] = 0x01  # BLK_VERSION_MAJOR 1
    efuse.write_bytes(fuses)
    with download_mode(private, chip) as port:
        for _ in provision(port, key, [private / "digest"], SECURITY_VERSION):
            pass

    psk, peer = os.urandom(32), os.urandom(32)
    manager, wifi = service["manager"], bytes([len(SSID)]) + SSID + PASSWORD
    config = (b"\x01" + bytes([198, 51, 100, 2]) + peer + psk + bytes([0, 25, 0xCA, 0x6C, 1])
              + bytes([198, 51, 100, 1, 32]) + HOST)
    known = {"the passphrase": PASSWORD, "the network": SSID}
    if name == "wireguard":
        known |= {"the preshared key": psk, "the endpoint": HOST}
    output = []

    def set_up(board):
        board.send(b"n", manager)
        if name == "wireguard":
            board.send(b"c", config)
        board.send(b"s", wifi)

    def refuses(board, condition, seconds=8):
        """No command gets an answer, and the board shows its state only."""
        closed(board.until(condition))
        for kind in b"ncwslupf":
            board.send(bytes([kind]), {ord("n"): manager, ord("c"): config, ord("l"): b""}.get(kind, wifi))
        closed(board.during(seconds))
        output.append(board.output)

    def resets(before):
        """With the button the board becomes empty, and nothing of the old settings is left:
        their key is the same after the reset."""
        with start(*BUTTON) as board:
            closed(board.until(lambda frame: frame[:1] == b"S"))
            board.send(b"f")
            board.until(ready)
            output.append(board.output)
        gone(before)

    def gone(before):
        now = stored()
        if now.entries or now.blocks() & before.blocks():
            fail(f"the reset has left {now.entries.keys()}")

    def unchanged(content):
        """The bootloader may write into otadata, and the board nothing."""
        now = flash.read_bytes()
        changed = {at for at in range(0, FLASH, 0x1000) if now[at : at + 0x1000] != content[at : at + 0x1000]}
        if not changed <= {OTADATA, OTADATA + 0x1000}:
            fail(f"the board has written to {[hex(at) for at in sorted(changed)]}")

    with start() as board:
        refuses(board, state(DOWNLOAD_MODE_OPEN))
    unchanged(content)
    print("no settings while the download mode is open")
    with download_mode(private, chip) as port:
        close(port)
    fuses = bytearray(efuse.read_bytes())
    fuses[6] ^= 1 << 3  # DIS_PAD_JTAG, as if the computer had left it out
    good = efuse.read_bytes()
    efuse.write_bytes(fuses)
    with start() as board:
        refuses(board, state(NOT_PROTECTED))
    efuse.write_bytes(good)
    unchanged(content)
    print("no settings if a protection is missing")
    if vpn:
        through_vpn(private, chip, flash.read_bytes(), service["secrets"])

    with start() as board:
        board.until(ready)
        board.send(b"f")  # without the button
        board.send(b"l")
        if not all(map(ready, board.during(3))):
            fail("an empty board answers more than that it is empty")
        set_up(board)
        seen = board.until(online)
        if name == "wireguard":
            seen += board.until(lambda frame: frame[:1] == b"K" and any(frame[1:]))
        set_up(board)  # only once
        board.during(8)
        output.append(board.output)
    print("set up")
    configured = flash.read_bytes()
    for what, value in known.items():
        if value in configured:
            fail(f"{what} is readable in the flash")
    first = stored()
    check_secrets(first, service["secrets"], known)

    with start() as board:
        refuses(board, online, 15)
    again = stored()
    check_secrets(again, service["secrets"], known)
    for entry in service["secrets"] | {("air", "managers"), ("air", "peer")}:
        if first.entries[entry] != again.entries[entry]:
            fail(f"{entry} has changed")
    print("with settings: shows the state only, accepts nothing without the button")
    resets(again)
    print("reset with the button: empty")

    def damaged(*places):
        image = bytearray(configured)
        for at, data in places:
            image[at : at + len(data)] = data
        flash.write_bytes(image)

    blank = b"\xff" * 0x1000
    for what, places in {
        "after the key": [(KEYS, blank)],
        "in the settings": [(KEYS, blank), (NVS, blank)],
    }.items():
        damaged(*places)
        with start() as board:
            board.until(ready)
        gone(first)
        print(f"reset without power {what}: completed by the next start")
    damaged((KEYS, os.urandom(32)), (NVS, b"\xff" * (NVS_END - NVS)))
    with start() as board:
        board.until(ready)
    print("first start without power after a part of the key: completed by the next start")
    damaged((KEYS, os.urandom(32)))
    before = flash.read_bytes()
    with start() as board:
        refuses(board, state(DAMAGED))
    unchanged(before)
    resets(first)
    print("damaged key: accepts the reset only")
    # Whoever can write the flash damages the network, to set up the board as its owner.
    for entry in ("air", "wifi"), ("air", "peer"):
        damaged((first.places[entry], os.urandom(32)))
        with start() as board:
            board.until(ready)
        gone(first)
    print("damaged network: empty, without the identity")

    for secret in [*known.values(), *(first.entries[entry] for entry in service["secrets"])]:
        if any(secret[:32] in text or slip(secret[:32])[1:-1] in text for text in output):
            fail("the board has sent a secret")
    print("no secret in the output")


if __name__ == "__main__":
    main()
