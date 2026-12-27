"""Install the local PFIP marketplace and configure the Codex stdio bridge."""

import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile


PLUGIN = "pfip@pfip-local"
REPOSITORY = Path(__file__).resolve().parents[1]


def pfip_executable():
    override = os.environ.get("PFIP")
    if override:
        executable = shutil.which(override)
        if not executable:
            raise RuntimeError("PFIP deve indicar um executável do pfip para o Codex.")
        return Path(executable).resolve()

    artifacts = subprocess.check_output(
        ["cargo", "build", "--quiet", "-p", "pfip-cli", "--bin", "pfip",
         "--message-format=json-render-diagnostics"],
        text=True,
    )
    for line in artifacts.splitlines():
        artifact = json.loads(line)
        if artifact.get("reason") == "compiler-artifact" and artifact.get("executable"):
            return Path(artifact["executable"]).resolve()
    raise RuntimeError("O Cargo não informou o caminho do executável pfip.")


def configure_token(pfip, credential, env):
    if credential.is_symlink() or (credential.exists() and not credential.is_file()):
        raise RuntimeError(f"O caminho da credencial não é um arquivo regular: {credential}")
    if credential.exists() and os.environ.get("PLUGIN_NEW_TOKEN") != "1":
        if credential.stat().st_mode & 0o077:
            raise RuntimeError(f"Restrinja a credencial com chmod 600: {credential}")
        print("O token do Codex foi reaproveitado. Para trocá-lo, use PLUGIN_NEW_TOKEN=1.")
        return

    listed = subprocess.check_output([pfip, "token", "list"], env=env, text=True)
    names = {line.split("\t", 1)[0] for line in listed.splitlines()[1:]}
    name = os.environ.get("PLUGIN_TOKEN_NAME", "").strip()
    if name:
        if name in names:
            raise RuntimeError(f"Já existe um token chamado {name!r}. Escolha outro com PLUGIN_TOKEN_NAME.")
    else:
        name = "codex"
        suffix = 2
        while name in names:
            name = f"codex-{suffix}"
            suffix += 1

    # Keep the old credential usable until the new file is complete. mkstemp uses 0600.
    fd, temp_name = tempfile.mkstemp(dir=credential.parent)
    temp_path = Path(temp_name)
    try:
        with os.fdopen(fd, "w") as secret_file:
            output = subprocess.check_output(
                [pfip, "token", "create", "--name", name], env=env, text=True
            )
            token = re.search(r"^pfip_[0-9a-f]{64}$", output, re.MULTILINE)
            if not token:
                raise RuntimeError("O pfip não retornou um token válido.")
            secret_file.write(token[0] + "\n")
        temp_path.replace(credential)
    finally:
        temp_path.unlink(missing_ok=True)
    print(f"Token {name!r} criado e guardado para o Codex.")


def check_connection(bridge, env):
    request = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "pfip-plugin-install", "version": "1"},
        },
    }
    try:
        result = subprocess.run(
            bridge, input=json.dumps(request) + "\n", env=env,
            capture_output=True, text=True, timeout=5, check=True,
        )
        response = json.loads(result.stdout)
        if response.get("id") == 1 and response.get("result", {}).get("serverInfo"):
            print("O serviço PFIP respondeu pela ponte MCP. Abra um novo chat no Codex.")
            return
    except (subprocess.SubprocessError, ValueError):
        pass
    print("Plugin instalado. Confira se o serviço está rodando no mesmo ambiente com `make serve`.")
    print("Se o token tiver sido revogado, rode a instalação com PLUGIN_NEW_TOKEN=1.")


def install():
    if not shutil.which("codex"):
        raise RuntimeError("Codex CLI (comando `codex`) não encontrado no PATH.")
    os.chdir(REPOSITORY)
    pfip = pfip_executable()
    bridge_help = subprocess.check_output([pfip, "mcp", "--help"], text=True)
    if "--token-file" not in bridge_help:
        raise RuntimeError("O executável pfip precisa aceitar `mcp --token-file`. Use o binário deste checkout.")

    codex_dir = Path(os.environ.get("CODEX_HOME") or Path.home() / ".codex").resolve()
    install_dir = codex_dir / "pfip"
    marketplace = install_dir / "marketplace"
    credentials = install_dir / "credentials"
    credentials.mkdir(parents=True, exist_ok=True, mode=0o700)

    path_variables = ("PFIP_HOME",) if os.environ.get("PFIP_HOME") else (
        "XDG_CONFIG_HOME", "XDG_DATA_HOME"
    )
    bridge_env = {
        name: str(Path(os.environ[name]).resolve())
        for name in path_variables if os.environ.get(name)
    }
    # Bind the saved token to the PFIP environment so switching databases cannot reuse it.
    environment_id = hashlib.sha256(json.dumps(bridge_env, sort_keys=True).encode()).hexdigest()
    credential = credentials / f"{environment_id}.token"
    bridge = [str(pfip), "mcp", "--token-file", str(credential)]
    env = os.environ | bridge_env

    with (install_dir / "install.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        template = REPOSITORY / "plugins/pfip-codex"
        catalog = marketplace / ".agents/plugins/marketplace.json"
        catalog.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(template / "marketplace.json", catalog)
        shutil.copytree(template / "pfip", marketplace / "pfip", dirs_exist_ok=True)
        server = {"command": bridge[0], "args": bridge[1:], "env": bridge_env}
        (marketplace / "pfip/.mcp.json").write_text(
            json.dumps({"mcpServers": {"pfip": server}}, indent=2) + "\n", encoding="utf-8"
        )
        subprocess.run(["codex", "plugin", "marketplace", "add", marketplace], check=True)
        subprocess.run(["codex", "plugin", "add", PLUGIN], check=True)
        configure_token(pfip, credential, env)

    check_connection(bridge, env)


if __name__ == "__main__":
    try:
        install()
    except (OSError, RuntimeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Erro: {error}")
