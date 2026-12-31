#!/usr/bin/env python3
"""Puts the installer page together: build.py NEW_FOLDER [FIRMWARE_BUILD_FOLDER ...]

Without a build folder of the firmware the page says that it has no image. Python 3.9 and
the pinned Rust toolchain are enough.
"""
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
MARK = "    <!-- drawing -->\n"
ESPTOOL_SHA256 = "c2e3f3797d9f4f7b070d089ed7f9b07fa0caf87ab50cf284ea9aeeac40efca3d"
FONTS = {
    "SpaceGrotesk_400Regular.ttf": "sans.ttf",
    "SpaceGrotesk_700Bold.ttf": "sans-bold.ttf",
    "DMMono_400Regular.ttf": "mono.ttf",
}
# Layout, drawing and style are those of the page of sprout.
SHARED = REPOSITORY / "tools" / "sprout" / "web"
DESIGN = ["logo.svg", "logo-inverse.svg", "mark.svg", "OFL-SpaceGrotesk.txt", "OFL-DMMono.txt"]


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
    drawing = re.search(r' *<div id="scene".*(?=  </body>)', (SHARED / "index.html").read_text(),
                        re.DOTALL)
    if not drawing or page.count(MARK) != 1:
        sys.exit("error: the drawing is not in the page of sprout, or has no place in this one")
    return {
        "index.html": page.replace(MARK, drawing[0]).encode(),
        "style.css": (SHARED / "style.css").read_bytes().replace(b'url("/', b'url("'),
        "view.js": (SHARED / "view.js").read_bytes(),
        "way.js": (SHARED / "way.js").read_bytes(),
    }


def image(folder):
    """The three files that a board needs from a build folder of the firmware."""
    images = sorted(folder.glob("portsprout_*.bin"))
    if len(images) != 1:
        sys.exit(f"error: {folder} holds {len(images)} images, not one")
    files = {
        "bootloader": folder / "bootloader" / "bootloader.bin",
        "table": folder / "partition_table" / "partition-table.bin",
        "image": images[0],
    }
    cargo("run", "--quiet", "--locked", "--example", "check", "--", *map(str, files.values()))
    return {name: path.read_bytes() for name, path in files.items()}


def main():
    if len(sys.argv) < 2 or sys.argv[1].startswith("-"):
        sys.exit(__doc__)
    site, *builds = [pathlib.Path(a).resolve() for a in sys.argv[1:]]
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

    manifest = []
    for build in builds:
        entry = {}
        for name, data in image(build).items():
            path = f"images/{name}-{sha256(data)[:16]}.bin"
            files[path] = data
            entry[name] = {"path": path, "size": len(data), "sha256": sha256(data)}
        manifest.append(entry)
    if manifest:
        notices = REPOSITORY / "firmware" / "air" / "THIRD_PARTY.md"
        files["licenses/firmware.txt"] = notices.read_bytes()
    files["manifest.json"] = (json.dumps({"images": manifest}, indent=2) + "\n").encode()

    # What is published must not tell where it was built.
    home = str(pathlib.Path.home()).encode()
    for name, data in files.items():
        if home in data:
            sys.exit(f"error: {name} contains the path of a home directory")
    for name, data in files.items():
        path = site / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
    print(f"{len(files)} files, {len(manifest)} images: {site}")


if __name__ == "__main__":
    main()
