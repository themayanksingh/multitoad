#!/usr/bin/env python3
"""Lists every library in the Mac app with its licence.

  scripts/licences.py             writes licenses/rust-libraries.txt
  scripts/licences.py --check     fails when that file is out of date
  scripts/licences.py --html FILE also writes the page the app opens from About
"""
import html
import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "licenses" / "rust-libraries.txt"
TARGET = "aarch64-apple-darwin"
NAMES = ("licen", "copying", "notice", "unlicense", "copyright")
# Parts of a library that carry a licence of their own.
INSIDE = {
    "transcribe-cpp-sys": ["ggml/LICENSE", "src/third_party/miniz/LICENSE", "src/third_party/silero_vad/LICENSE"],
    "opusic-sys": ["opus/COPYING"],
    "rust-stemmers": ["algorithms/LICENSE"],
    "ring": ["third_party/fiat/LICENSE"],
}
MIT = """MIT License

{who}

Permission is hereby granted, free of charge, to any person obtaining a copy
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


def libraries():
    """The packages linked into the app: no build tools, no tests."""
    meta = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET], cwd=ROOT / "src-tauri"))
    packages = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    seen, todo = set(), [meta["resolve"]["root"]]
    while todo:
        at = todo.pop()
        if at not in seen:
            seen.add(at)
            todo += [d["pkg"] for d in nodes[at]["deps"] if any(k["kind"] is None for k in d["dep_kinds"])]
    seen.discard(meta["resolve"]["root"])
    return sorted((packages[i] for i in seen), key=lambda p: (p["name"], p["version"]))


def texts(package):
    """The licence texts a library ships, or the standard one its licence names."""
    here = Path(package["manifest_path"]).parent
    folder = here
    # A library that is one folder of a bigger repository keeps its licence at the top.
    while True:
        found = sorted(f for f in folder.iterdir() if f.is_file() and f.name.lower().startswith(NAMES))
        if found or "git/checkouts" not in str(folder) or (folder / ".git").exists() or folder.parent.name == "checkouts":
            break
        folder = folder.parent
    found += [here / name for name in INSIDE.get(package["name"], [])]
    if folder != here:
        found += [f for f in here.iterdir() if f.is_file() and f.name.lower().startswith(NAMES)]
    if found:
        return [f.read_text(errors="replace").strip() for f in found]
    licence = package["license"] or ""
    if "MIT" in licence:
        who = ", ".join(re.sub(r"\s*<[^>]*>", "", a) for a in package["authors"]) or f"the {package['name']} authors"
        return [MIT.format(who=f"Copyright (c) {who}")]
    for name in ("Apache-2.0", "MPL-2.0"):
        if name in licence:
            return [f"The full text is in {name}.txt."]
    if package["name"] == "alloc-stdlib":
        return ["The same BSD-3-Clause licence as alloc-no-stdlib, from the same repository."]
    sys.exit(f"{package['name']} {package['version']} ({licence}) has no licence text. Add one.")


def listing():
    packages = libraries()
    where = lambda p: p["repository"] or f"https://crates.io/crates/{p['name']}"
    git = lambda p: re.sub(r"^git\+(.*?)\?rev=(\w+)#.*", r"\1 at \2", p["source"] or "")
    out = ["Libraries in Multitoad for Mac, and their licences.",
           "Made by scripts/licences.py. Do not edit.", "",
           "AND: every licence applies. OR: any one of them may be used.",
           "The source of each MPL-2.0 library is unchanged, and is at the address beside its name.", ""]
    for p in packages:
        address = git(p) if (p["source"] or "").startswith("git+") else where(p)
        if not p["source"]:
            address = "https://github.com/dkaraush/tinyasr at " + (ROOT / "src-tauri/vendor/tinyasr/REVISION").read_text().strip()
        out.append(f"{p['name']} {p['version']}  |  {(p['license'] or '').replace('/', ' OR ')}  |  {address}")
    groups = {}
    for p in packages:
        for text in texts(p):
            groups.setdefault(re.sub(r"\s+", " ", text), (text, []))[1].append(f"{p['name']} {p['version']}")
    for text, names in groups.values():
        out += ["", "=" * 80, ", ".join(dict.fromkeys(names)), "=" * 80, "", text]
    return "\n".join(line.rstrip() for line in "\n".join(out).splitlines()) + "\n"


def page(rust):
    parts = [("Notices", (ROOT / "THIRD_PARTY_NOTICES.md").read_text()), ("Multitoad", (ROOT / "LICENSE").read_text())]
    parts += [(f.stem, f.read_text()) for f in sorted((ROOT / "licenses").glob("*.txt")) if f != OUT]
    parts.append(("Rust libraries", rust))
    body = "".join(f"<h2>{html.escape(name)}</h2><pre>{html.escape(text)}</pre>" for name, text in parts)
    return ("<!doctype html><html lang=en><meta charset=utf-8><title>Multitoad: open source licences</title>"
            "<style>:root{color-scheme:light dark}body{font:15px/1.5 system-ui;max-width:48rem;margin:3rem auto;padding:0 1.5rem}"
            "pre{white-space:pre-wrap;overflow-wrap:anywhere;font:12.5px/1.5 ui-monospace,monospace}</style>"
            f"<h1>Open source licences</h1>{body}</html>\n")


if __name__ == "__main__":
    rust = listing()
    if "--check" in sys.argv:
        if not OUT.exists() or OUT.read_text() != rust:
            sys.exit("licenses/rust-libraries.txt is out of date. Run scripts/licences.py.")
    else:
        OUT.write_text(rust)
    if "--html" in sys.argv:
        Path(sys.argv[sys.argv.index("--html") + 1]).write_text(page(rust))
