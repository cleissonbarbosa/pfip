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
PLUGINS = (
    "plugins/pfip/.claude-plugin/plugin.json",
    "plugins/pfip-codex/pfip/.codex-plugin/plugin.json",
)


def read_manifests():
    import tomllib  # Python 3.11; `archive` also runs on systems with an older one.

    files = {
        name: (ROOT / name).read_bytes().decode("utf-8")
        for name in ("Cargo.toml", "web/gleam.toml", *PLUGINS, "Cargo.lock")
    }
    workspace = tomllib.loads(files["Cargo.toml"])["workspace"]
    version = workspace["package"]["version"]
    # Workspace members are listed explicitly and named after their directories.
    members = sorted(Path(member).name for member in workspace["members"])
    packages = tomllib.loads(files["Cargo.lock"])["package"]
    local = [
        i for i, package in enumerate(packages)
        if "source" not in package and package["name"].startswith("pfip-")
    ]
    if not local or sorted(packages[i]["name"] for i in local) != members:
        sys.exit("Os crates locais do Cargo.lock não correspondem aos membros do workspace.")
    for i in local:
        if packages[i]["version"] != version:
            sys.exit(f"O crate {packages[i]['name']} no Cargo.lock não está na versão {version}.")
    versions = {
        "Cargo.toml": version,
        "web/gleam.toml": tomllib.loads(files["web/gleam.toml"])["version"],
        **{name: json.loads(files[name])["version"] for name in PLUGINS},
        "Cargo.lock": version,
    }
    if len(set(versions.values())) != 1:
        sys.exit("Versões diferentes: " + ", ".join(f"{name} {v}" for name, v in versions.items()))
    return files, versions, packages, local


def versions():
    _, found, _, _ = read_manifests()
    return found


def manifest_updates(previous, version):
    """Return only the five rewritten files, leaving the checkout untouched."""
    import tomllib

    files, found, packages, local = read_manifests()
    if found["Cargo.toml"] != previous:
        sys.exit(f"A versão dos manifestos não corresponde à última versão publicada ({previous}).")

    # Match the literal fields, not all occurrences of a number shared with dependencies.
    def update(text, field, name):
        pattern = rf'({field}")' + re.escape(previous) + '"'
        result, count = re.subn(pattern, lambda m: m[1] + version + '"', text, count=1, flags=re.MULTILINE)
        if count != 1:
            sys.exit(f"Não foi possível localizar o campo de versão em {name}.")
        return result

    toml_field = r"^[ \t]*version[ \t]*=[ \t]*"
    for name, text in files.items():
        if name == "Cargo.lock":
            # Block zero is the lockfile header. The other blocks have Cargo's package order.
            blocks = re.split(r"(?m)(?=^\[\[package\]\])", text)
            if len(blocks) != len(packages) + 1:
                sys.exit("Formato inesperado dos pacotes em Cargo.lock.")
            for i in local:
                blocks[i + 1] = update(blocks[i + 1], toml_field, name)
                packages[i]["version"] = version
            files[name] = "".join(blocks)
            valid = tomllib.loads(files[name])["package"] == packages
        else:
            parse = json.loads if name in PLUGINS else tomllib.loads
            expected = parse(text)
            field = r'"version"\s*:\s*' if name in PLUGINS else toml_field
            target = expected["workspace"]["package"] if name == "Cargo.toml" else expected
            target["version"] = version
            files[name] = update(text, field, name)
            valid = parse(files[name]) == expected
        if not valid:
            sys.exit(f"A atualização de {name} alteraria outros campos.")
    return {ROOT / name: text.encode("utf-8") for name, text in files.items()}


def section(title):
    """The text under `## <title>` in CHANGELOG.md, or None."""
    text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
    found = re.search(rf"^## {title}$\n(.*?)(?=^## |\Z)", text, re.MULTILINE | re.DOTALL)
    return found and found.group(1).strip()


def check(tag, notes):
    found = versions()
    version = found["Cargo.toml"]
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
