#!/usr/bin/env python3
"""Check the static Pages artifact without a server or network access."""

import re
import sys
from html.parser import HTMLParser
from pathlib import Path
from urllib.parse import unquote, urlsplit

SITE = Path(__file__).resolve().parent.parent / "site"


def css_links(css):
    css = re.sub(r"/\*.*?\*/", "", css, flags=re.S)
    pattern = r"""(?:url\(\s*|@import\s+(?=["']))(?:"([^"]*)"|'([^']*)'|([^'")\s]+))"""
    for match in re.finditer(pattern, css, re.I):
        yield next(value for value in match.groups() if value is not None), False


class Page(HTMLParser):
    def __init__(self):
        super().__init__()
        self.ids = set()
        self.links = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if "id" in attrs:
            self.ids.add(attrs["id"])
        if "href" in attrs:
            canonical = tag == "link" and attrs.get("rel") == "canonical"
            self.links.append((attrs["href"], tag in ("a", "area") or canonical))
        for name in ("src", "poster", "xlink:href"):
            if name in attrs:
                self.links.append((attrs[name], False))
        if tag == "object" and "data" in attrs:
            self.links.append((attrs["data"], False))
        for candidate in attrs.get("srcset", attrs.get("imagesrcset", "")).split(","):
            if candidate.strip():
                self.links.append((candidate.split()[0], False))
        self.links.extend(css_links(attrs.get("style", "")))

    def handle_data(self, data):
        if self.lasttag == "style":
            self.links.extend(css_links(data))


def check_link(source, link, allow_https, ids):
    if not link or not link.strip():
        return "endereço ausente"
    url = urlsplit(link)
    if allow_https and url.scheme == "https" and url.hostname:
        return
    path = unquote(url.path)
    if url.scheme or url.netloc or path.startswith("/") or "\\" in path:
        return "o recurso precisa de um caminho relativo"
    target = (source.parent / path).resolve() if path else source
    if not target.is_relative_to(SITE):
        return "caminho fora de site/"
    if target.is_dir():
        target /= "index.html"
    if not target.is_file() or any(part.startswith(".") for part in target.relative_to(SITE).parts):
        return "arquivo ausente"
    if url.fragment and target in ids and unquote(url.fragment) not in ids[target]:
        return "âncora ausente"


def main():
    # upload-pages-artifact follows symbolic links when building the archive.
    if SITE.is_symlink() or any(path.is_symlink() for path in SITE.rglob("*")):
        sys.exit("Não publique links simbólicos em site/.")
    if not (SITE / "index.html").is_file():
        sys.exit("Falta site/index.html.")

    ids = {}
    links = {}
    for path in sorted(SITE.rglob("*")):
        if path.suffix == ".html":
            page = Page()
            page.feed(path.read_text(encoding="utf-8"))
            page.close()
            ids[path] = page.ids
            links[path] = page.links
        elif path.suffix == ".css":
            links[path] = css_links(path.read_text(encoding="utf-8"))

    errors = []
    for source, references in links.items():
        for link, allow_https in references:
            error = check_link(source, link, allow_https, ids)
            if error:
                errors.append(f"{source.relative_to(SITE)}: {error} ({link})")
    if errors:
        sys.exit("\n".join(errors))
    print(f"Verificação de site/ concluída em {len(links)} arquivos HTML e CSS.")


if __name__ == "__main__":
    main()
