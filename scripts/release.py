#!/usr/bin/env python3
"""Check the version numbers and pack the ready programs (docs/arquitetura/distribuicao.md).

Usage:
  release.py check [--tag v1.2.3 --notes FILE]   one version everywhere, and its notes
  release.py archive NAME BINARY                 dist/NAME.tar.gz, or .zip for Windows
"""

import argparse
import json
import re
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
COMMON = {
    "packaging/LEIA-ME.txt": "LEIA-ME.txt",
    "CHANGELOG.md": "CHANGELOG.md",
    "LICENSE": "LICENSE",
    "THIRD-PARTY-NOTICES.md": "THIRD-PARTY-NOTICES.md",
}
# The installer of the window looks for its files at the places they have in the repository.
LINUX = ("desktop/install.py", "desktop/pfip-desktop", "web/priv/static/pfip-icon-glass.png")
PROGRAMS = {"pfip", "desktop/install.py", "desktop/pfip-desktop"}


def versions():
    import tomllib  # Python 3.11; `archive` also runs on systems with an older one.

    found = {
        "Cargo.toml": tomllib.loads((ROOT / "Cargo.toml").read_text())["workspace"]["package"]["version"],
        "web/gleam.toml": tomllib.loads((ROOT / "web/gleam.toml").read_text())["version"],
    }
    for plugin in ("plugins/pfip/.claude-plugin/plugin.json",
                   "plugins/pfip-codex/pfip/.codex-plugin/plugin.json"):
        found[plugin] = json.loads((ROOT / plugin).read_text())["version"]
    return found


def section(title):
    """The text under `## <title>` in CHANGELOG.md, or None."""
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    found = re.search(rf"^## {title}$\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    return found and found.group(1).strip()


def check(tag, notes):
    found = versions()
    version = found["Cargo.toml"]
    if len(set(found.values())) != 1:
        sys.exit("Versões diferentes: " + ", ".join(f"{file} {number}" for file, number in found.items()))
    if tag:
        if tag != f"v{version}":
            sys.exit(f"A marca é {tag}, e a versão do código é {version}.")
        text = section(rf"{re.escape(version)} \(\d{{4}}-\d{{2}}-\d{{2}}\)")
        if not text:
            sys.exit(f"O CHANGELOG.md não tem a seção `## {version} (AAAA-MM-DD)` com o que mudou.")
        if notes:
            notes.write_text(text + "\n", encoding="utf-8")
    print(f"Versão {version} em {len(found)} arquivos.")


def archive(name, binary):
    files = {binary: f"pfip{binary.suffix}"}
    files.update({ROOT / source: target for source, target in COMMON.items()})
    if name.startswith("pfip-linux"):
        files.update({ROOT / source: source for source in LINUX})

    dist = ROOT / "dist"
    dist.mkdir(exist_ok=True)
    if name.startswith("pfip-windows"):
        output = dist / f"{name}.zip"
        with zipfile.ZipFile(output, "w", zipfile.ZIP_DEFLATED) as pack:
            for source, target in files.items():
                pack.write(source, f"{name}/{target}")
    else:
        output = dist / f"{name}.tar.gz"
        with tarfile.open(output, "w:gz") as pack:
            for source, target in files.items():
                entry = pack.gettarinfo(source, f"{name}/{target}")
                entry.uid = entry.gid = 0
                entry.uname = entry.gname = ""
                entry.mode = 0o755 if target in PROGRAMS else 0o644
                with open(source, "rb") as content:
                    pack.addfile(entry, content)
    print(f"{output.relative_to(ROOT)}: {output.stat().st_size / 1e6:.1f} MB")


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    checking = commands.add_parser("check")
    checking.add_argument("--tag")
    checking.add_argument("--notes", type=Path)
    packing = commands.add_parser("archive")
    packing.add_argument("name")
    packing.add_argument("binary", type=Path)
    args = parser.parse_args()
    if args.command == "check":
        check(args.tag, args.notes)
    else:
        archive(args.name, args.binary)


if __name__ == "__main__":
    main()
