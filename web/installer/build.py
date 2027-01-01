#!/usr/bin/env python3
"""Puts the installer page together: build.py NEW_FOLDER [FOLDER ...]

A folder holds a release, with its release.json, or a build of the firmware. Without one
the page says that it has nothing to install. Python 3.9 and the pinned Rust toolchain are
enough.
"""
import datetime
import hashlib
import json
import os
import pathlib
import re
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
REPOSITORY = HERE.parent.parent
TARGET = "wasm32-unknown-unknown"
NUMBER = r"(?:0|[1-9]\d*)"
IDENTIFIER = rf"(?:{NUMBER}|\d*[A-Za-z-][0-9A-Za-z-]*)"
VERSION = re.compile(rf"{NUMBER}\.{NUMBER}\.{NUMBER}(-{IDENTIFIER}(\.{IDENTIFIER})*)?", re.A)
# The ability to store a route. The others belong to one owner, see firmware/air/main/update.c.
ALLOWED = 8
ESPTOOL_SHA256 = "c2e3f3797d9f4f7b070d089ed7f9b07fa0caf87ab50cf284ea9aeeac40efca3d"
FONTS = {
    "SpaceGrotesk_400Regular.ttf": "sans.ttf",
    "SpaceGrotesk_700Bold.ttf": "sans-bold.ttf",
    "DMMono_400Regular.ttf": "mono.ttf",
}
# Layout, drawing and style are those of the page of sprout.
SHARED = REPOSITORY / "tools" / "sprout" / "web"
DESIGN = ["mark.svg", "OFL-SpaceGrotesk.txt", "OFL-DMMono.txt"]


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def cargo(*arguments, **more):
    command = ["cargo", *arguments]
    return subprocess.run(command, cwd=HERE / "rules", check=True, **more)


def target_folder():
    answer = cargo("metadata", "--format-version=1", "--no-deps", "--locked",
                   capture_output=True, text=True)
    return pathlib.Path(json.loads(answer.stdout)["target_directory"])


def rules():
    """The rules as WebAssembly, without the folders of the computer that builds them."""
    home = pathlib.Path.home()
    folders = {
        REPOSITORY: "/portsprout",
        pathlib.Path(os.environ.get("CARGO_HOME", home / ".cargo")): "/cargo",
        pathlib.Path(os.environ.get("RUSTUP_HOME", home / ".rustup")): "/rustup",
    }
    flags = [f"--remap-path-prefix={old}={new}" for old, new in folders.items()]
    environment = {**os.environ, "CARGO_ENCODED_RUSTFLAGS": "\x1f".join(flags)}
    environment.pop("RUSTFLAGS", None)
    cargo("build", "--locked", "--release", "--lib", "--target", TARGET, env=environment)
    return (target_folder() / TARGET / "release" / "installer_rules.wasm").read_bytes()


def packages():
    """The licenses of the packages in the rules."""
    answer = cargo("metadata", "--format-version=1", "--locked", "--filter-platform", TARGET,
                   capture_output=True, text=True)
    for package in json.loads(answer.stdout)["packages"]:
        if package["source"]:
            text = pathlib.Path(package["manifest_path"]).with_name("LICENSE-MIT")
            yield f"licenses/rules/{package['name']}.txt", text.read_bytes()


def shared():
    """Files from the page of sprout, which stands at the root of its server. This one can
    stand in a folder."""
    page = (HERE / "page" / "index.html").read_text()
    other = (SHARED / "index.html").read_text()
    for name, part in (("logo", r' *<svg class="logo".*?</svg>\n'),
                       ("drawing", r' *<div id="picture".*?(?= *<div id="page">)')):
        mark = re.compile(rf" *<!-- {name} -->\n")
        found = re.search(part, other, re.DOTALL)
        if not found or len(mark.findall(page)) != 1:
            sys.exit(f"error: the {name} is not in the page of sprout, or has no place in this one")
        page = mark.sub(lambda _: found[0], page)
    return {
        "index.html": page.encode(),
        "style.css": (SHARED / "style.css").read_bytes().replace(b'url("/', b'url("'),
        "view.js": (SHARED / "view.js").read_bytes(),
        "way.js": (SHARED / "way.js").read_bytes(),
    }


def is_release(version):
    """A build from a working tree has "dev" in its version. The image has room for 31
    characters, and each of the three numbers fits in 64 bits.
    tools/release/examples/versions.json has examples."""
    return bool(VERSION.fullmatch(version)) and len(version) < 32 \
        and all(int(n) < 2 ** 64 for n in version.partition("-")[0].split(".")) \
        and "dev" not in re.split(r"[.-]", version)


def order(version):
    """The precedence of Semantic Versioning."""
    numbers, _, more = version.partition("-")
    parts = [(0, int(p), "") if p.isdigit() else (1, 0, p) for p in more.split(".")]
    return [int(n) for n in numbers.split(".")], not more, parts


def check(paths):
    """Applies the rules of the page to a bootloader, a table and an image."""
    answer = cargo("run", "--quiet", "--locked", "--example", "check", "--", *map(str, paths),
                   stdout=subprocess.PIPE, text=True).stdout
    said = dict(line.partition(" ")[::2] for line in answer.splitlines())
    security, options = (int(said[k]) if k in said else None for k in ("security", "options"))
    return said["project"], said["build"], said["version"], security, options


def description(path):
    """A release.json as tools/release writes it. Members that are not known here stay."""
    about = json.loads(path.read_text())
    if about.get("format") != 1:
        sys.exit(f"error: {path} has format {about.get('format')}, which is not known here")
    if not is_release(about["version"]):
        sys.exit(f"error: {path} has no version of a release")
    if datetime.date.fromisoformat(about["date"]).isoformat() != about["date"]:
        sys.exit(f"error: {path} has a date in another form than 2027-02-20")
    for image in about["images"]:
        if type(image.get("security")) is not int or type(image.get("options")) is not int:
            sys.exit(f"error: {path} does not say how an image was built")
        if image["options"] & ~ALLOWED:
            sys.exit(f"error: {path} has an image with an option that no release may have")
        for part in ("bootloader", "table", "image"):
            if not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9._-]*", image[part]["file"]):
                sys.exit(f"error: {path} names a file outside of its folder")
    return about


def release(folder):
    """The description of a release and the files that it names."""
    about = description(folder / "release.json")
    version = about["version"]
    # Whoever passes on the images also has to pass on these.
    files = {f"images/{version}/NOTICES.txt": (folder / "NOTICES.txt").read_bytes()}
    for image in about["images"]:
        paths = []
        for part in ("bootloader", "table", "image"):
            name, size, checksum = (image[part][key] for key in ("file", "size", "sha256"))
            data = (folder / name).read_bytes()
            if (len(data), sha256(data)) != (size, checksum):
                sys.exit(f"error: {folder / name} is not the file of its release.json")
            files[f"images/{version}/{name}"] = data
            paths.append(folder / name)
        said = image["service"], image["build"], version, image["security"], image["options"]
        if check(paths) != said:
            sys.exit(f"error: {paths[-1]} is not what its release.json says")
    return about, files


def image(folder):
    """The same for a build folder of the firmware, which has no release."""
    images = sorted(folder.glob("portsprout_*.bin"))
    if len(images) != 1:
        sys.exit(f"error: {folder} holds {len(images)} images, not one")
    paths = {
        "bootloader": folder / "bootloader" / "bootloader.bin",
        "table": folder / "partition_table" / "partition-table.bin",
        "image": images[0],
    }
    service, build, _, security, _ = check(paths.values())
    about, files = {"service": service, "build": build, "security": security}, {}
    for part, path in paths.items():
        data = path.read_bytes()
        name = f"{part}-{service}-{build}.bin"
        files[f"images/local/{name}"] = data
        about[part] = {"file": name, "size": len(data), "sha256": sha256(data)}
    return about, files


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    site, *folders = [pathlib.Path(a).resolve() for a in sys.argv[1:]]
    if site.exists() and any(site.iterdir()):
        sys.exit(f"error: {site} is not empty")
    files = {p.name: p.read_bytes() for p in (HERE / "page").iterdir()}
    files.update(shared())

    policy = next(line.split(": ", 1)[1] for line in files["_headers"].decode().splitlines()
                  if "Content-Security-Policy" in line)
    if policy.replace("; frame-ancestors 'none'", "") not in files["index.html"].decode():
        sys.exit("error: the policies in _headers and index.html differ")

    vendor = HERE / "vendor" / "esptool-js"
    files["esptool.js"] = (vendor / "bundle.js").read_bytes()
    if sha256(files["esptool.js"]) != ESPTOOL_SHA256:
        sys.exit("error: vendor/esptool-js/bundle.js is not the file that was checked")
    for path in [*vendor.glob("LICENSE*"), vendor / "README.md"]:
        files[f"licenses/esptool-js/{path.name}.txt"] = path.read_bytes()
    for name in DESIGN:
        files[name] = (REPOSITORY / "design" / name).read_bytes()
    for name, short in FONTS.items():
        files[short] = (REPOSITORY / "design" / name).read_bytes()
    files["licenses/portsprout.txt"] = (REPOSITORY / "LICENSE").read_bytes()
    files["rules.wasm"] = rules()
    files.update(packages())

    releases, local = [], []
    for folder in folders:
        published = (folder / "release.json").exists()
        about, own = (release if published else image)(folder)
        (releases if published else local).append(about)
        files.update(own)
    releases.sort(key=lambda r: order(r["version"]), reverse=True)
    if len({r["version"] for r in releases}) < len(releases):
        sys.exit("error: two folders hold the same version")
    if local:
        notices = REPOSITORY / "firmware" / "air" / "THIRD_PARTY.md"
        files["licenses/firmware.txt"] = notices.read_bytes()
    versions = {"format": 1, "releases": releases, "local": local}
    files["releases.json"] = (json.dumps(versions, indent=2) + "\n").encode()

    # What is published must not tell where it was built.
    home = str(pathlib.Path.home()).encode()
    for name, data in files.items():
        if home in data:
            sys.exit(f"error: {name} contains the path of a home directory")
    for name, data in files.items():
        path = site / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    print(f"{len(files)} files, {len(releases)} releases, {len(local)} local builds: {site}")


if __name__ == "__main__":
    main()
