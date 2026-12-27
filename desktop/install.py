#!/usr/bin/python3
import argparse
import os
from pathlib import Path
import shutil
import subprocess


APP_ID = "io.github.cleissonbarbosa.PFIP"


def desktop_argument(path):
    # Exec quoting has a string-escaping layer and an argument-escaping layer.
    argument = str(path).replace("%", "%%")
    argument = "".join("\\" + char if char in '\\"`$' else char for char in argument)
    return '"' + argument.replace("\\", "\\\\") + '"'


def install(source, binary, bin_dir, applications):
    icon_source = source.parent.parent / "web/priv/static/pfip-icon-glass.png"
    icon_dir = applications.parent / "icons/hicolor/256x256/apps"
    icon_dir.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(icon_source, icon_dir / f"{APP_ID}.png")

    bin_dir.mkdir(parents=True, exist_ok=True)
    launcher = bin_dir / "pfip-desktop"
    shutil.copyfile(source, launcher)
    launcher.chmod(0o755)

    applications.mkdir(parents=True, exist_ok=True)
    entry = applications / f"{APP_ID}.desktop"
    entry.write_text(
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Name=PFIP\n"
        "Comment=Gerencia o servidor local e abre o dashboard\n"
        f"Exec={desktop_argument(launcher)} --pfip {desktop_argument(binary)}\n"
        f"Icon={APP_ID}\n"
        "Terminal=false\n"
        "StartupWMClass=pfip-desktop\n"
        "Categories=Office;Finance;\n",
        encoding="utf-8",
    )
    return entry


def main():
    parser = argparse.ArgumentParser(description="Instala o aplicativo desktop do PFIP para o usuário atual.")
    parser.add_argument("pfip", type=Path, help="Caminho do executável pfip")
    binary = parser.parse_args().pfip.expanduser().absolute()
    try:
        subprocess.run(
            [binary, "desktop-info", "--help"], check=True, timeout=5,
            stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
    except (OSError, subprocess.SubprocessError):
        parser.exit(1, f"O executável {binary} está ausente ou não oferece suporte ao aplicativo desktop.\n")
    data_dir = Path(os.environ.get("XDG_DATA_HOME") or Path.home() / ".local/share")
    source = Path(__file__).with_name("pfip-desktop")
    entry = install(source, binary, Path.home() / ".local/bin", data_dir / "applications")
    print(f"PFIP disponível no menu de aplicativos ({entry}).")


if __name__ == "__main__":
    main()
