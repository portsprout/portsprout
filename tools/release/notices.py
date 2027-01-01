"""Collects the notices that have to accompany the images: the licenses of the ESP-IDF
components in the builds, of the crates, of the Rust library and of Portsprout."""
import json
import pathlib
import re
import subprocess

HERE = pathlib.Path(__file__).resolve().parent
REPOSITORY = HERE.parent.parent
AIR = REPOSITORY / "firmware" / "air"
LICENSE = re.compile(r"(licen[cs]e|copying|copyright|notice)([-.].*)?|.*-license\.txt", re.I)
ASIDE = {"test", "tests", "examples", "docs", "apps", "subproject"}
FEATURES = {"portsprout_air": "tailscale", "portsprout_air_wireguard": "wireguard"}


def licenses(folder):
    found = [p.relative_to(folder) for p in sorted(folder.rglob("*"))
             if p.is_file() and LICENSE.fullmatch(p.name)]
    return [(str(p), folder / p) for p in found if not ASIDE.intersection(p.parts)]


def components(build):
    """The components in the image of a build that bring a license of their own."""
    facts = json.loads((build / "project_description.json").read_text())
    idf = pathlib.Path(facts["idf_path"])
    yield "ESP-IDF", [("LICENSE", idf / "LICENSE"), ("COPYRIGHT.rst", idf / "docs/en/COPYRIGHT.rst")]
    linked = (build / facts["app_elf"]).with_suffix(".map").read_text(errors="replace")
    for name, component in facts["build_component_info"].items():
        if f"/lib{name}.a(" not in linked:
            continue
        folder = pathlib.Path(component["dir"])
        found = licenses(folder)
        if name == "wpa_supplicant":
            # Its COPYING refers to the terms in this file.
            found.append(("README", folder / "README"))
        if found:
            yield name, found


def crates(service):
    """The crates that are linked into the image of a service."""
    cargo = ["cargo", "metadata", "--locked", "--format-version=1", "--no-default-features",
             f"--features={FEATURES[service]}", "--filter-platform=riscv32imc-unknown-none-elf"]
    facts = json.loads(subprocess.run(cargo, cwd=AIR, check=True, stdout=subprocess.PIPE).stdout)
    packages = {p["id"]: p for p in facts["packages"]}
    nodes = {n["id"]: n for n in facts["resolve"]["nodes"]}
    left, seen = [facts["resolve"]["root"]], set()
    while left:
        package = packages[left.pop()]
        macro = any("proc-macro" in t["kind"] for t in package["targets"])
        if package["id"] in seen or macro:
            continue
        seen.add(package["id"])
        left += [d["pkg"] for d in nodes[package["id"]]["deps"]
                 if any(k["kind"] is None for k in d["dep_kinds"])]
        folder = pathlib.Path(package["manifest_path"]).parent
        if REPOSITORY in folder.parents:
            continue
        found = licenses(folder)
        if not found:
            raise SystemExit(f"error: the crate {package['name']} has no license text")
        yield f"{package['name']} {package['version']}", found


def rust():
    command = ["rustc", "--print", "sysroot"]
    root = subprocess.run(command, cwd=AIR, check=True, stdout=subprocess.PIPE, text=True).stdout
    folder = pathlib.Path(root.strip()) / "share/doc/rust/licenses"
    names = ["MIT.txt", "Apache-2.0.txt", "LLVM-exception.txt"]
    return "Rust core library and compiler-builtins", [(n, folder / n) for n in names]


def collect(builds):
    """`builds`: the build folder of each service."""
    parts = {"Portsprout": [("LICENSE", REPOSITORY / "LICENSE")]}
    for service, build in builds.items():
        for name, found in [*components(build), *crates(service)]:
            parts.setdefault(name, found)
    parts.update([rust()])
    # The files of ESP-IDF only refer to these texts.
    for path in sorted((HERE / "licenses").iterdir()):
        parts[f"{path.stem}, in ESP-IDF"] = [(path.name, path)]

    out = ["Notices for the firmware images of Portsprout\n\n"
           "The images also contain parts of the GCC runtime libraries, under GPL-3.0 with the\n"
           "GCC Runtime Library Exception. An equal text is printed once.\n"]
    printed = {}
    for part, files in parts.items():
        for name, path in files:
            text = path.read_text(encoding="utf-8", errors="replace").strip()
            title = f"{part}: {name}"
            same = printed.setdefault(" ".join(text.split()), title)
            out.append(f"{'=' * 80}\n{title}\n{'=' * 80}\n\n"
                       + (f"{text}\n" if same == title else f"The same text as {same}\n"))
    return "\n".join(out)
