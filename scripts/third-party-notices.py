#!/usr/bin/env python3
"""Generate THIRD-PARTY-NOTICES.md from the locked dependencies.

Covers the crates linked into the `pfip` binary, on every target, and the
packages compiled into the embedded dashboard bundle. Reads only local files:
the Cargo registry, `web/build/packages` and `web/node_modules`, so run
`cargo fetch` and `make web-deps` first.

Usage: third-party-notices.py [--check]
"""

import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUTPUT = ROOT / "THIRD-PARTY-NOTICES.md"
WEB = ROOT / "web"
LICENSE_NAME = re.compile(r"^(un)?(licen[cs]e|copying|copyright|notice)([-_.].*)?$", re.I)
SOURCE_SUFFIXES = {".rs", ".py", ".js", ".mjs", ".ts", ".html", ".json", ".toml"}

MIT_BODY = """Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE."""

# Code copied into a package that ships without the original license file.
# Source: the "Licence" section of the gleass README.
EMBEDDED = [
    {
        "name": "liquid-glass",
        "version": "em gleass",
        "license": "MIT",
        "url": "https://github.com/bilalgursen/liquid-glass",
        "texts": [f"MIT License\n\nCopyright (c) 2026 Bilal Abdullah Gürşen\n\n{MIT_BODY}"],
    },
    {
        "name": "Tailwind CSS (preflight)",
        "version": "em gleass",
        "license": "MIT",
        "url": "https://github.com/tailwindlabs/tailwindcss",
        "texts": [f"MIT License\n\nCopyright (c) Tailwind Labs, Inc.\n\n{MIT_BODY}"],
    },
]


def run(*args):
    return subprocess.run(args, cwd=ROOT, check=True, capture_output=True, text=True).stdout


def license_texts(directory):
    files = [
        path
        for path in directory.rglob("*")
        if path.is_file()
        and LICENSE_NAME.match(path.name)
        and path.suffix.lower() not in SOURCE_SUFFIXES
        and "node_modules" not in path.relative_to(directory).parts
    ]
    texts = (path.read_text(errors="replace").strip() for path in sorted(files))
    return [text for text in texts if text]


def elect_mit(expression, texts):
    """Keep only the MIT text of a crate that offers MIT as one of its alternatives."""
    if " AND " in expression or "MIT" not in re.split(r"\s+OR\s+|\s*/\s*", expression):
        return texts
    mit = [text for text in texts if "Permission is hereby granted, free of charge" in text]
    return mit or texts


def rust_components():
    metadata = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    packages = {(p["name"], p["version"]): p for p in metadata["packages"]}
    tree = run(
        "cargo", "tree", "--locked", "-p", "pfip-cli", "-e", "normal",
        "--target", "all", "--prefix", "none", "--format", "{p}",
    )  # fmt: skip
    found = {}
    for line in tree.splitlines():
        parts = line.split()
        if len(parts) < 2:
            continue
        package = packages[(parts[0], parts[1].removeprefix("v"))]
        if package["source"] is None:
            continue
        expression = package["license"] or "ver o arquivo de licença"
        texts = license_texts(Path(package["manifest_path"]).parent)
        found[(package["name"], package["version"])] = {
            "name": package["name"],
            "version": package["version"],
            "license": expression,
            "url": package["repository"] or f"https://crates.io/crates/{package['name']}",
            "texts": elect_mit(expression, texts),
        }
    return [found[key] for key in sorted(found)]


def dashboard_components():
    direct = tomllib.loads((WEB / "gleam.toml").read_text())["dependencies"]
    locked = {p["name"]: p for p in tomllib.loads((WEB / "manifest.toml").read_text())["packages"]}
    pending, names = list(direct), set()
    while pending:
        name = pending.pop()
        if name not in names:
            names.add(name)
            pending.extend(locked[name]["requirements"])
    components = []
    for name in sorted(names):
        directory = WEB / "build/packages" / name
        manifest = tomllib.loads((directory / "gleam.toml").read_text())
        components.append(
            {
                "name": name,
                "version": locked[name]["version"],
                "license": " OR ".join(manifest["licences"]),
                "url": f"https://hex.pm/packages/{name}",
                "texts": license_texts(directory),
            }
        )
    for name in sorted(json.loads((WEB / "package.json").read_text())["dependencies"]):
        directory = WEB / "node_modules" / name
        manifest = json.loads((directory / "package.json").read_text())
        components.append(
            {
                "name": name,
                "version": manifest["version"],
                "license": manifest["license"],
                "url": f"https://www.npmjs.com/package/{name}",
                "texts": license_texts(directory),
            }
        )
    return components + EMBEDDED


def table(components):
    rows = ["| Componente | Versão | Licença |", "|---|---|---|"]
    rows += [f"| [{c['name']}]({c['url']}) | {c['version']} | {c['license']} |" for c in components]
    return "\n".join(rows)


def render():
    rust, dashboard = rust_components(), dashboard_components()
    texts, missing = {}, []
    for component in dashboard + rust:
        label = f"{component['name']} {component['version']}"
        if not component["texts"]:
            missing.append(f"- {label}: {component['license']}")
        for text in component["texts"]:
            key = re.sub(r"\s+", " ", text)
            texts.setdefault(key, (text, []))[1].append(label)
    sections = []
    for text, users in texts.values():
        fence = "`" * max(3, 1 + max((len(m) for m in re.findall(r"`+", text)), default=0))
        users = ", ".join(dict.fromkeys(users))
        sections.append(f"**Vale para:** {users}\n\n{fence}text\n{text}\n{fence}")
    return f"""# Avisos de terceiros

O PFIP é distribuído sob a [AGPL-3.0-or-later](LICENSE). O binário inclui os componentes abaixo, cada um com a própria licença.

Este arquivo é gerado por `make third-party-notices`, a partir das versões fixadas. Não o edite à mão.

## Dashboard

Compilados em `web/priv/static/` e embutidos no binário.

{table(dashboard)}

## Backend

Crates ligados ao binário `pfip`, em qualquer sistema. A biblioteca padrão do Rust, também incluída, é MIT OR Apache-2.0. Onde o autor oferece a MIT como alternativa, vale a MIT.

{table(rust)}

## Componentes sem arquivo de licença no pacote

Declaram a licença nos metadados e não trazem o texto dela no pacote publicado:

{chr(10).join(missing)}

As que são MIT seguem este texto, com o copyright dos autores de cada uma:

```text
{MIT_BODY}
```

O texto da Apache-2.0 está na seção seguinte e em <https://www.apache.org/licenses/LICENSE-2.0>.

## Textos das licenças

{(chr(10) * 2 + "---" + chr(10) * 2).join(sections)}
"""


def main():
    content = render()
    if sys.argv[1:] == ["--check"]:
        if not OUTPUT.exists() or OUTPUT.read_text() != content:
            sys.exit("THIRD-PARTY-NOTICES.md está desatualizado: rode make third-party-notices")
        return
    OUTPUT.write_text(content)
    print(f"{OUTPUT.name}: {len(content) // 1024} KB")


if __name__ == "__main__":
    main()
