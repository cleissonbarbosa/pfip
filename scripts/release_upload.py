"""Upload verified release assets. Only --publish COMMIT can make a draft public."""

import argparse
import hashlib
import json
import subprocess
import sys
import time
from pathlib import Path
from urllib.parse import quote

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


def find_release(tag):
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
    return matches[0]["id"]


def verify_tag(tag, commit):
    ref = quote(f"refs/tags/{tag}", safe="")
    actual = gh("api", f"repos/{{owner}}/{{repo}}/commits/{ref}", "--jq", ".sha").strip()
    if actual != commit:
        sys.exit(f"A tag {tag} já não aponta para o commit testado. Publicação interrompida.")


def release_state(tag, release_id, expected, notes=None):
    release = json.loads(gh("api", f"{RELEASES}/{release_id}"))
    if release["id"] != release_id or release["tag_name"] != tag:
        sys.exit(f"O identificador ou a tag de {tag} mudou. Envio interrompido.")
    if notes is not None:
        title = f"PFIP {tag.removeprefix('v')}"
        body = (release["body"] or "").replace("\r\n", "\n").strip()
        if release["name"] != title or body != notes or release["prerelease"]:
            sys.exit(f"O título, as notas ou o tipo da versão {tag} divergem. Confira o rascunho.")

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
    if not release["draft"] and missing:
        sys.exit(f"A versão {tag} já foi publicada com arquivos diferentes.")
    return release["draft"], missing


def pending(tag, release_id, expected):
    draft, missing = release_state(tag, release_id, expected)
    if not draft:
        sys.exit(f"O rascunho de {tag} já foi publicado. Envio interrompido.")
    return missing


def ensure_release(tag, notes_file):
    release_id = find_release(tag)
    if release_id is None:
        gh(
            "release", "create", tag, "--draft", "--verify-tag",
            "--title", f"PFIP {tag.removeprefix('v')}", "--notes-file", str(notes_file),
        )
        release_id = find_release(tag)
    return release_id


def upload_missing(tag, release_id, directory, expected, remaining):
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


def publish(tag, release_id, expected, commit, notes):
    # Recheck the tested tag and the exact draft immediately before making it public.
    verify_tag(tag, commit)
    draft, missing = release_state(tag, release_id, expected, notes)
    if missing:
        return False
    if draft:
        try:
            gh("api", "--method", "PATCH", f"{RELEASES}/{release_id}", "-F", "draft=false")
        except TRANSIENT:
            print("Publicação sem resposta. Consultando a versão no GitHub.", flush=True)
        # A timeout is ambiguous. Read back the same release even on the last attempt.
        draft, _ = release_state(tag, release_id, expected, notes)
    return not draft


def local_assets(directory):
    expected = {}
    for name in PACKAGES:
        path = directory / name
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        expected[name] = (path.stat().st_size, "sha256:" + digest)

    return expected


def upload(tag, directory=Path("dist"), *, publish_commit=None, notes_file=Path("notes.md")):
    expected = local_assets(directory)
    notes = None
    if publish_commit is not None:
        notes = notes_file.read_text(encoding="utf-8").strip()
        if not notes or any(size == 0 for size, _ in expected.values()):
            sys.exit("As notas e os arquivos da versão não podem estar vazios.")
        checksums = (directory / "SHA256SUMS").read_text(encoding="utf-8").splitlines()
        actual = [
            f"{digest.removeprefix('sha256:')}  {name}"
            for name, (_, digest) in expected.items() if name != "SHA256SUMS"
        ]
        if sorted(checksums) != sorted(actual):
            sys.exit("SHA256SUMS não corresponde aos cinco pacotes locais.")

    release_id = None
    for attempt, delay in enumerate(DELAYS, 1):
        if delay:
            print(f"Nova tentativa em {delay} s.", flush=True)
            time.sleep(delay)
        try:
            if publish_commit is not None:
                verify_tag(tag, publish_commit)
            if release_id is None:
                release_id = ensure_release(tag, notes_file)
                if release_id is None:
                    continue
            print(f"Tentativa {attempt}/{len(DELAYS)} para {tag}.", flush=True)
            draft, remaining = release_state(tag, release_id, expected, notes)
            if not draft:
                if publish_commit is None:
                    sys.exit(f"A versão {tag} já foi publicada.")
                print(f"Versão {tag} já publicada e conferida.")
                return
            if remaining:
                remaining = upload_missing(tag, release_id, directory, expected, remaining)
            if remaining:
                print("Pendentes: " + ", ".join(remaining), flush=True)
                continue
            if publish_commit is None:
                print(f"Rascunho de {tag} conferido. Todos os arquivos estão prontos.")
                return
            if publish(tag, release_id, expected, publish_commit, notes):
                print(f"Versão {tag} publicada e conferida.")
                return
        except TRANSIENT:
            print(f"Falha na comunicação com o GitHub para a versão {tag}.", flush=True)

    sys.exit(f"Não foi possível concluir {tag} em {len(DELAYS)} tentativas. Repita o job da versão.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Envie os arquivos de uma versão do PFIP ao GitHub.")
    parser.add_argument("tag")
    parser.add_argument("--publish", metavar="COMMIT", help="Publique a versão do commit testado.")
    args = parser.parse_args()
    upload(args.tag, publish_commit=args.publish)
