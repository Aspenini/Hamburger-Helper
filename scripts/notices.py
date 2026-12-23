"""Rewrites THIRD_PARTY_NOTICES.txt from the libraries built into the Windows app.

Run it after changing dependencies: python scripts/notices.py
"""

import json
import re
import subprocess
from html.parser import HTMLParser
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
NAMES = ("license", "licence", "copying", "copyright", "notice", "unlicense", "third_party_notices", "ofl")


def run(*cmd):
    return subprocess.run(cmd, cwd=ROOT, check=True, capture_output=True, encoding="utf-8").stdout


def is_notice(path):
    name = path.name.lower()
    return path.is_file() and (name.startswith(NAMES) or "-license" in name or "_notice" in name)


class PlainText(HTMLParser):
    """The text of an HTML page, with a line break around each block. Repeated license texts are printed once."""

    def __init__(self):
        super().__init__()
        self.out, self.skip, self.pre, self.seen = [], 0, None, {}

    def handle_starttag(self, tag, attrs):
        self.skip += tag in ("style", "script", "title")
        if tag == "pre":
            self.pre = len(self.out)
        if tag in ("p", "h1", "h2", "h3", "h4", "li", "pre", "br", "summary", "div"):
            self.out.append("\n- " if tag == "li" else "\n")

    def handle_endtag(self, tag):
        self.skip -= tag in ("style", "script", "title")
        if tag == "pre" and self.pre is not None:
            text = "".join(self.out[self.pre :])
            number = self.seen.get(" ".join(text.split()))
            if number:
                self.out[self.pre :] = [f"\n(Same as text {number} above.)"]
            else:
                self.seen[" ".join(text.split())] = len(self.seen) + 1
                self.out[self.pre :] = [f"\n[Text {len(self.seen)}]\n", text]
            self.pre = None
        if tag in ("p", "h1", "h2", "h3", "h4", "pre", "summary"):
            self.out.append("\n")

    def handle_data(self, data):
        if not self.skip:
            self.out.append(data)


def read(path):
    text = path.read_text(encoding="utf-8")
    if path.suffix == ".html":
        page = PlainText()
        page.feed(text)
        text = re.sub(r"\n\s*\n+", "\n\n", "".join(page.out))
    return "\n".join(line.rstrip() for line in text.strip().splitlines())


def linked_packages():
    """Everything compiled into the exe: no build scripts, tests or proc macros."""
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", "x86_64-pc-windows-msvc"))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = meta["resolve"]["root"]
    seen, todo = set(), [root]
    while todo:
        id = todo.pop()
        if id in seen or any("proc-macro" in t["kind"] for t in packages[id]["targets"]):
            continue
        seen.add(id)
        todo += [d["pkg"] for d in nodes[id]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    return sorted((packages[id] for id in seen - {root}), key=lambda p: p["name"])


def main():
    sections, rune, repo = [], [], None
    for p in linked_packages():
        folder = Path(p["manifest_path"]).parent
        if p["source"].startswith("git+"):
            repo = next(d for d in folder.parents if (d / "Cargo.lock").exists())
            rune.append(p["name"])
            files = sorted(f for f in folder.rglob("*") if is_notice(f))
        else:
            files = sorted(f for f in folder.iterdir() if is_notice(f))
            # Where there's a choice of license, use MIT.
            if "OR" in p["license"] and "AND" not in p["license"]:
                files = [f for f in files if "MIT" in f.name] or files
            if not files:
                raise SystemExit(f"{p['name']} has no license file. Add its notice by hand.")
        sections += [(f"{p['name']} {p['version']} ({p['license']}): {f.name}", f) for f in files]

    rust = Path(run("rustc", "--print", "sysroot").strip()) / "share/doc/rust/COPYRIGHT-library.html"
    sections = [
        ("Rune (MIT): LICENSE", repo / "LICENSE"),
        ("Rune: THIRD_PARTY_NOTICES.md", repo / "THIRD_PARTY_NOTICES.md"),
        ("Rust standard library: COPYRIGHT-library.html", rust),
        *sections,
    ]

    # The same text often ships with several libraries, so print it once under all their names.
    texts = {}
    for title, path in sections:
        texts.setdefault(read(path), []).append(title)
    line = "=" * 80
    out = "Hamburger Helper includes the open source software below. Thank you to everyone who made it.\n\n"
    out += "SteamCMD and butler aren't included. The app downloads them from Valve and itch.io, under their own terms.\n\n"
    out += f"Rune libraries used: {', '.join(rune)}\n"
    for text, titles in texts.items():
        out += f"\n{line}\n" + "\n".join(titles) + f"\n{line}\n\n{text}\n"
    (ROOT / "THIRD_PARTY_NOTICES.txt").write_text(out, encoding="utf-8", newline="\n")
    print(f"{len(sections)} notices, {len(texts)} different texts")


main()
