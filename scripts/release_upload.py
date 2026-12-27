"""Create or resume a draft using the GitHub CLI. Never publish a release."""

import hashlib
import json
import subprocess
import sys
import time
from pathlib import Path

PACKAGES = (
    "pfip-linux-arm64.tar.gz",
    "pfip-linux-x86_64.tar.gz",
    "pfip-macos-arm64.tar.gz",
    "pfip-macos-x86_64.tar.gz",
    "pfip-windows-x86_64.zip",
    "SHA256SUMS",
)
DELAYS = (0, 5, 10, 20, 40)
RELEASES = "repos/{owner}/{repo}/releases"
TRANSIENT = (subprocess.CalledProcessError, subprocess.TimeoutExpired)


def gh(*args):
    return subprocess.run(
        ["gh", *args], check=True, text=True, stdout=subprocess.PIPE, timeout=90,
    ).stdout


def find_draft(tag):
    # The endpoint for a tag only returns published releases. Include drafts on every page.
    rows = gh(
        "api", "--paginate", RELEASES + "?per_page=100",
        "--jq", ".[] | {id, tag_name, draft} | @json",
    )
    matches = [r for r in map(json.loads, rows.splitlines()) if r["tag_name"] == tag]
    if len(matches) > 1:
        sys.exit(f"Há mais de uma versão para {tag}. Confira os rascunhos.")
    if not matches:
        return None
    if not matches[0]["draft"]:
        sys.exit(f"A versão {tag} já foi publicada.")
    return matches[0]["id"]


def pending(tag, release_id, expected):
    release = json.loads(gh("api", f"{RELEASES}/{release_id}"))
    if release["id"] != release_id or release["tag_name"] != tag or not release["draft"]:
        sys.exit(f"O rascunho de {tag} mudou ou já foi publicado. Envio interrompido.")

    missing = dict.fromkeys(expected)
    seen = set()
    for asset in release["assets"]:
        name = asset["name"]
        if name not in expected or name in seen:
            sys.exit(f"Anexo inesperado ou duplicado no rascunho de {tag}: {name}")
        seen.add(name)
        if asset["state"] == "starter" and asset["size"] == 0:
            missing[name] = asset["id"]
        elif asset["state"] == "uploaded" and (asset["size"], asset.get("digest")) == expected[name]:
            del missing[name]
        else:
            sys.exit(f"O anexo {name} diverge ou não pôde ser verificado. Use os artefatos originais.")
    return missing


def ensure_draft(tag):
    release_id = find_draft(tag)
    if release_id is None:
        gh(
            "release", "create", tag, "--draft", "--verify-tag",
            "--title", f"PFIP {tag.removeprefix('v')}", "--notes-file", "notes.md",
        )
        release_id = find_draft(tag)
    return release_id


def upload_missing(tag, release_id, directory, expected):
    remaining = pending(tag, release_id, expected)
    for name in expected:
        if name not in remaining:
            continue
        empty_id = remaining[name]
        try:
            if empty_id is not None:
                # Only remove a confirmed, empty placeholder left by a failed upload.
                remaining = pending(tag, release_id, expected)
                if remaining.get(name) != empty_id:
                    continue
                gh("api", "--method", "DELETE", f"{RELEASES}/assets/{empty_id}")
                remaining = pending(tag, release_id, expected)
                if name not in remaining or remaining[name] is not None:
                    continue
            print(f"Enviando {name}…", flush=True)
            gh("release", "upload", tag, str(directory / name))
        except TRANSIENT:
            print(f"Envio de {name} sem confirmação. Conferindo o rascunho.", flush=True)

        # A timeout may mean the response was lost after a successful upload.
        # Refresh before the next write, even on the last attempt.
        remaining = pending(tag, release_id, expected)
    return remaining


def upload(tag, directory=Path("dist")):
    expected = {}
    for name in PACKAGES:
        path = directory / name
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        expected[name] = (path.stat().st_size, "sha256:" + digest)

    release_id = None
    for attempt, delay in enumerate(DELAYS, 1):
        if delay:
            print(f"Nova tentativa em {delay} s.", flush=True)
            time.sleep(delay)
        try:
            if release_id is None:
                release_id = ensure_draft(tag)
                if release_id is None:
                    continue
            print(f"Tentativa {attempt}/{len(DELAYS)} para {tag}.", flush=True)
            remaining = upload_missing(tag, release_id, directory, expected)
            if not remaining:
                print(f"Rascunho de {tag} conferido. Todos os arquivos estão prontos.")
                return
            print("Pendentes: " + ", ".join(remaining), flush=True)
        except TRANSIENT:
            print(f"Falha ao criar ou consultar o rascunho de {tag}.", flush=True)

    sys.exit(f"Não foi possível concluir {tag} em {len(DELAYS)} tentativas. Repita o job do rascunho.")


if __name__ == "__main__":
    upload(sys.argv[1])
