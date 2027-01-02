"""Writes the eFuses of the hardened profile, as a computer would when it sets up a board.

On a chip this cannot be undone, and the profile is not released. Therefore it only talks to
an emulated chip. See docs/architecture/hardened-profile.md.
"""
import json
import subprocess


def steps(flash_key, digests, version):
    """After a loss of power between two of them, all are repeated with the same files."""
    keys = ["BLOCK_KEY0", flash_key, "XTS_AES_128_KEY"]
    for i, digest in enumerate(digests):
        keys += [f"BLOCK_KEY{i + 1}", digest, f"SECURE_BOOT_DIGEST{i}"]
    settings = {f"SECURE_BOOT_KEY_REVOKE{i}": 1 for i in range(len(digests), 3)}
    settings |= dict.fromkeys(("DIS_DOWNLOAD_ICACHE", "DIS_DOWNLOAD_MANUAL_ENCRYPT", "DIS_DIRECT_BOOT",
                               "DIS_PAD_JTAG", "DIS_USB_JTAG"), 1)
    settings |= {"SOFT_DIS_JTAG": 7, "SECURE_VERSION": (1 << version) - 1}
    return (
        # The keys stay readable until espefuse has compared them.
        ("burn-key", "--no-read-protect", *keys),
        ("burn-efuse", *(x for setting in settings.items() for x in setting)),
        ("read-protect-efuse", "BLOCK_KEY0"),
        # After this no further key can be hidden.
        ("write-protect-efuse", "RD_DIS", "DIS_ICACHE"),
        # From here the chip only starts what is encrypted and signed.
        ("burn-efuse", "SPI_BOOT_CRYPT_CNT", 7, "SECURE_BOOT_EN", 1),
    )


# After a successful start. Until then the computer can correct the flash, and after this
# nobody can erase or write it over USB. The flash key is deleted on the computer.
CLOSE = ("burn-efuse", "DIS_DOWNLOAD_MODE", 1)


def tool(name, port, *command):
    if not port.startswith("socket://127.0.0.1:"):
        raise SystemExit("only an emulated chip may be changed")
    done = subprocess.run([name, "--chip", "esp32c3", "--port", port, "--before", "no-reset",
                           *map(str, command)], capture_output=True, text=True)
    if done.returncode:
        raise SystemExit(done.stdout[-3000:] + done.stderr[-3000:])
    return done.stdout


def espefuse(port, *command):
    return tool("espefuse", port, "--do-not-confirm", *command)


def write(port, at, file):
    """Writes an encrypted file. The chip takes it as it is."""
    tool("esptool", port, "--after", "no-reset", "--no-stub", "write-flash", "--force", hex(at), file)


def state(port):
    out = espefuse(port, "summary", "--format", "json")
    return {name: fuse["value"] for name, fuse in json.loads(out[out.index("{"):]).items()}


def provision(port, flash_key, digests, version):
    """Yields after each step."""
    now = state(port)
    if now["WAFER_VERSION_MAJOR"] == 0 and now["WAFER_VERSION_MINOR"] < 3:
        raise SystemExit("Secure Boot v2 needs revision 0.3")
    for command in steps(flash_key, digests, version):
        # A hidden key can neither be compared nor written again.
        if command[0] != "burn-key" or not int(str(now["RD_DIS"]), 0) & 1:
            espefuse(port, *command)
        yield command[0]


def close(port):
    espefuse(port, *CLOSE)
