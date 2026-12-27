#!/usr/bin/env python3
"""Use a built `pfip` as a person would, in a temporary directory with fictitious data.

Usage: smoke-test.py [--system-keyring] <pfip command>...

By default the keys go to a file and the secret store of the system stays closed.
`--system-keyring` uses that store and leaves an entry in it: only for machines that are thrown
away afterwards (docs/arquitetura/qualidade.md, "Programa pronto").
"""

import argparse
import http.cookiejar
import json
import os
import re
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

COMMAND_TIMEOUT = 120
START_TIMEOUT = 60


def fail(message):
    sys.exit(f"FALHOU: {message}")


def step(message):
    print(f"ok  {message}", flush=True)


class Pfip:
    def __init__(self, command, home, system_keyring=False):
        self.command = command
        self.env = {**os.environ, "PFIP_HOME": str(home)}
        self.env.pop("PFIP_KEY_BACKEND", None)
        if not system_keyring:
            self.env["PFIP_KEY_BACKEND"] = "file"

    def run(self, *args, code=0):
        done = subprocess.run(
            [*self.command, *map(str, args)], env=self.env, timeout=COMMAND_TIMEOUT,
            stdin=subprocess.DEVNULL, capture_output=True, encoding="utf-8", errors="replace",
        )
        if done.returncode != code:
            # The arguments and the errors carry no key: `init` and `key export` print it on stdout.
            fail(f"`pfip {' '.join(map(str, args))}` saiu com {done.returncode}: {done.stderr.strip()}")
        return done.stdout + done.stderr

    def serve(self):
        return subprocess.Popen(
            [*self.command, "serve"], env=self.env, stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )


def database_key(output):
    found = re.search(r"\b[0-9a-f]{64}\b", output)
    return found.group() if found else fail("a chave do banco não foi mostrada")


def check_key_survives(command, home, system_keyring):
    pfip = Pfip(command, home, system_keyring)
    created = database_key(pfip.run("init"))
    if database_key(pfip.run("key", "export")) != created:
        fail("a chave lida por outro processo é diferente da criada")
    in_file = (home / "config/db.key").exists()
    if in_file == system_keyring:
        fail(f"a chave deveria estar {'no armazenamento do sistema' if system_keyring else 'em arquivo'}")
    step(f"ambiente criado, e a chave lida por um processo novo ({'sistema' if system_keyring else 'arquivo'})")


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def seed_demo(pfip, home):
    pfip.run("dev", "seed", "--dir", home)
    config = home / "config/config.toml"
    text = config.read_text(encoding="utf-8")
    port = free_port()
    # Another port than the real service of this machine, and no quote provider.
    changed = text.replace("port = 7341", f"port = {port}").replace("enabled = true", "enabled = false")
    if f"port = {port}" not in changed:
        fail("o `config.toml` padrão mudou, e a porta não foi trocada")
    config.write_text(changed, encoding="utf-8")
    pfip.run("backup", "now")
    step("carteira de demonstração criada, com um backup")
    return port


def wait_until_ready(service, base):
    deadline = time.monotonic() + START_TIMEOUT
    while time.monotonic() < deadline:
        if service.poll() is not None:
            fail(f"o serviço terminou ao iniciar, com {service.returncode}")
        try:
            with urllib.request.urlopen(f"{base}/health", timeout=2) as answer:
                if json.load(answer)["status"] == "ok":
                    return
        except (urllib.error.URLError, OSError):
            time.sleep(0.2)
    fail("o serviço não respondeu a tempo")


def check_dashboard(pfip, base):
    login = re.search(rf"{base}/login\?code=\S+", pfip.run("open", "--no-browser"))
    if not login:
        fail("`pfip open` não mostrou o endereço de acesso")
    browser = urllib.request.build_opener(
        urllib.request.ProxyHandler({}),
        urllib.request.HTTPCookieProcessor(http.cookiejar.CookieJar()),
    )
    with browser.open(login.group(), timeout=10) as page:
        script = re.search(r'src="(/[^"]+\.mjs)"', page.read().decode())
    if not script:
        fail("a página do dashboard não carrega o próprio código")
    with browser.open(base + script.group(1), timeout=10) as code:
        if len(code.read()) < 100_000:
            fail("o dashboard dentro do programa está vazio")
    request = urllib.request.Request(
        f"{base}/api/v1/call/networth_get", data=b"{}", method="POST",
        headers={"Content-Type": "application/json", "X-PFIP-Requested-With": "pfip-web"},
    )
    with browser.open(request, timeout=30) as answer:
        amount = json.load(answer)["net_worth"]["value"]["amount"]
    if not re.fullmatch(r"\d+\.\d+", amount) or not amount.strip("0."):
        fail("o patrimônio da carteira de demonstração não foi calculado")
    step("dashboard aberto com o endereço de `pfip open`, com o patrimônio calculado")


def newest_backup(home):
    return max((home / "data/backups").glob("*.ferrous"), key=lambda path: path.name)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--system-keyring", action="store_true")
    parser.add_argument("pfip", nargs="+")
    args = parser.parse_args()
    sys.stdout.reconfigure(encoding="utf-8")

    with tempfile.TemporaryDirectory(prefix="pfip-smoke-", ignore_cleanup_errors=True) as root:
        root = Path(root).resolve()
        step(Pfip(args.pfip, root).run("--version").strip())
        check_key_survives(args.pfip, root / "novo", args.system_keyring)

        demo = root / "demo"
        pfip = Pfip(args.pfip, demo)
        base = f"http://127.0.0.1:{seed_demo(pfip, demo)}"
        service = pfip.serve()
        try:
            wait_until_ready(service, base)
            check_dashboard(pfip, base)
            if "em execução" not in pfip.run("restore", newest_backup(demo), code=1):
                fail("o `restore` foi recusado por outro motivo que não o serviço ligado")
        finally:
            service.terminate()
            service.wait(timeout=30)
        pfip.run("restore", newest_backup(demo))
        step("`restore` recusado com o serviço ligado e feito depois de parado")
        if "0 falha(s)" not in pfip.run("doctor"):
            fail("`pfip doctor` encontrou falhas")
        step("`pfip doctor` sem falhas")


if __name__ == "__main__":
    main()
