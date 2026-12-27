"""Prepare a PFIP version from a published tag, without creating commits or tags."""

import argparse
import datetime
import html
import re
import subprocess
import sys
from pathlib import Path
from zoneinfo import ZoneInfo

import release

REPOSITORY = "https://github.com/cleissonbarbosa/pfip"
NUMBER = r"(?:0|[1-9][0-9]*)"
TAG = re.compile(rf"v({NUMBER})\.({NUMBER})\.({NUMBER})")
CONVENTIONAL = re.compile(r"([\w-]+)(?:\([^)]+\))?(!)?:\s+")
GROUPS = {
    "breaking": "Mudanças incompatíveis",
    "feat": "Novidades",
    "fix": "Correções",
    "perf": "Desempenho",
    "docs": "Documentação",
    "other": "Outras mudanças",
}


def git(*args):
    return subprocess.check_output(
        ["git", *args], cwd=release.ROOT, encoding="utf-8", errors="replace",
    )


def changes_since(base):
    if not TAG.fullmatch(base):
        sys.exit(f"Tag de versão inválida: {base}. Use vX.Y.Z.")
    if git("rev-parse", "--is-shallow-repository").strip() != "false":
        sys.exit("A preparação exige o histórico Git completo e as tags.")
    ref = f"refs/tags/{base}"
    ancestry = subprocess.run(
        ["git", "merge-base", "--is-ancestor", ref, "HEAD"], cwd=release.ROOT, check=False,
    )
    if ancestry.returncode:
        sys.exit(f"A tag {base} não existe ou não faz parte do histórico desta branch.")
    # Only a public subject or an explicit release note goes into the changelog.
    log = git("log", "--no-merges", "--reverse", "-z", "--format=%H%x00%s%x00%b", f"{ref}..HEAD")
    if not log:
        sys.exit(f"Não há mudanças desde {base}.")
    fields = iter(log.removesuffix("\0").split("\0"))
    changes = {key: [] for key in GROUPS}
    for sha, subject, body in zip(fields, fields, fields, strict=True):
        match = CONVENTIONAL.match(subject)
        kind = match[1].lower() if match else "other"
        # Examples in a commit body are not release instructions. Only read the final footer.
        footer = re.split(r"\n[ \t]*\n", body.rstrip())[-1]
        if not re.match(r"(?:[\w-]+|BREAKING CHANGE):[ \t]", footer):
            footer = ""
        if (match and match[2]) or re.search(r"^BREAKING[ -]CHANGE:[ \t]+\S", footer, re.MULTILINE):
            kind = "breaking"
        elif kind == "breaking" or kind not in GROUPS:
            kind = "other"
        note = re.search(r"^Release-note:[ \t]+(.+)$", footer, re.IGNORECASE | re.MULTILINE)
        if note and note[1].strip():
            # Treat the trailer as plain text, even in the Actions step summary.
            label = re.sub(r"([\\`*_{}\[\]()~|])", r"\\\1", html.escape(note[1].strip()))
        else:
            # A code span quotes the original English title without activating Markdown or mentions.
            longest = max((len(run) for run in re.findall(r"`+", subject)), default=0)
            fence = "`" * (longest + 1)
            text = subject or "(sem título)"
            if text.startswith("`") or text.endswith("`"):
                text = f" {text} "
            label = f"{fence}{text}{fence}"
        changes[kind].append(f"- {label} ([{sha[:7]}]({REPOSITORY}/commit/{sha}))")
    return changes


def next_version(base, bump, changes):
    major, minor, patch = map(int, TAG.fullmatch(base).groups())
    if bump == "auto":
        bump = "major" if changes["breaking"] else "minor" if changes["feat"] else "patch"
    if bump == "major":
        return f"{major + 1}.0.0"
    if bump == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def changelog(text, base, version, changes, date):
    # Keep the introduction and every previous release verbatim.
    previous = re.search(r"^## (?!Não publicado$)", text, re.MULTILINE)
    if not previous or not text.startswith("## " + base[1:] + " (", previous.start()):
        sys.exit(f"A última seção do CHANGELOG.md precisa corresponder a {base}.")
    intro, history = text[:previous.start()], text[previous.start():]
    intro, _, unpublished = intro.partition("## Não publicado\n")
    parts = [f"## {version} ({date})"]
    if unpublished.strip():
        parts.append(unpublished.strip())
    for kind, title in GROUPS.items():
        if changes[kind]:
            parts.append(f"### {title}\n\n" + "\n".join(changes[kind]))
    parts.append(f"[Comparar {base} com v{version}]({REPOSITORY}/compare/{base}...v{version})")
    section = "\n\n".join(parts)
    return intro.rstrip() + "\n\n" + section + "\n\n" + history, section


def prepare(base, bump, date, write=False):
    changes = changes_since(base)
    version = next_version(base, bump, changes)
    tag = f"v{version}"
    if git("tag", "--list", tag).strip():
        sys.exit(f"A tag {tag} já existe. Confira a execução da versão antes de continuar.")
    files = release.manifest_updates(base[1:], version)
    path = release.ROOT / "CHANGELOG.md"
    content, section = changelog(path.read_text(encoding="utf-8"), base, version, changes, date)
    files[path] = content.encode("utf-8")
    if write:
        if git("status", "--porcelain", "--untracked-files=no"):
            sys.exit("Há alterações locais. Prepare a versão em uma cópia limpa.")
        for path, data in files.items():
            path.write_bytes(data)
    return tag, section


def main():
    parser = argparse.ArgumentParser(description="Prepare a versão do PFIP a partir da última release.")
    parser.add_argument("--base-tag", required=True, help="Tag da última versão publicada.")
    parser.add_argument("--bump", choices=("auto", "patch", "minor", "major"), default="auto")
    parser.add_argument("--write", action="store_true", help="Atualize os arquivos locais.")
    parser.add_argument("--summary", type=Path, help="Arquivo de resumo do GitHub Actions.")
    args = parser.parse_args()
    today = datetime.datetime.now(ZoneInfo("America/Sao_Paulo")).date()
    tag, section = prepare(args.base_tag, args.bump, today, args.write)
    if args.summary:
        # The proposed tag does not yet exist when the user previews the comparison.
        head = git("rev-parse", "HEAD").strip()
        comparison = f"/compare/{args.base_tag}..."
        preview = section.replace(comparison + tag + ")", comparison + head + ")")
        with args.summary.open("a", encoding="utf-8") as summary:
            summary.write(f"**{args.base_tag} → {tag}** · Commit `{head[:7]}`\n\n{preview}\n")
        print(tag)
    else:
        print(section)


if __name__ == "__main__":
    main()
