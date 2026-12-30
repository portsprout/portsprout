#!/usr/bin/env python3
"""Check relative links and heading anchors in all tracked Markdown files."""
import pathlib
import re
import subprocess
import sys
import urllib.parse

ROOT = pathlib.Path(__file__).resolve().parents[1]


def anchors(path):
    found, code = set(), False
    for line in path.read_text().splitlines():
        code ^= line.startswith("```")
        if not code and (m := re.match(r"#+\s+(.*?)\s*#*$", line)):
            text = re.sub(r"\[([^]]*)\]\([^)]*\)", r"\1", m[1]).replace("`", "").lower()
            found.add(re.sub(r"[^\w\- ]", "", text).replace(" ", "-"))
    return found


def main():
    names = subprocess.run(["git", "-C", ROOT, "ls-files", "-z", "*.md"], capture_output=True, text=True, check=True).stdout
    bad = 0
    for name in filter(None, names.split("\0")):
        source = ROOT / name
        text = re.sub(r"```.*?```", "", source.read_text(), flags=re.S)
        for link in re.findall(r"\]\(<?([^)\s>]+)", text):
            if re.match(r"[a-z]+:", link):
                continue
            path, _, anchor = urllib.parse.unquote(link).partition("#")
            target = (source.parent / path).resolve() if path else source
            if not target.exists() or anchor and target.suffix == ".md" and anchor not in anchors(target):
                print(f"{name}: broken link {link}")
                bad += 1
    return bool(bad)


if __name__ == "__main__":
    sys.exit(main())
