#!/usr/bin/env python3
"""Write THIRD_PARTY_LICENSES: the notices for everything compiled into the shipped plugins.

Usage (from the repo root, after `cargo fetch`):
    python3 tools/third_party_licenses.py > THIRD_PARTY_LICENSES

Walks the normal (non-build, non-dev) dependencies of every package in `plugins/` with
`cargo metadata`, and copies each crate's own licence files from the cargo registry. The
non-crate notices (font, Matchering, This Is The Voice) come first.
"""

import glob
import hashlib
import json
import os
import subprocess
import sys

TARGET = "x86_64-unknown-linux-gnu"
LICENSE_FILE_PATTERNS = ("LICENSE*", "LICENCE*", "COPYING*", "COPYRIGHT*", "NOTICE*", "UNLICENSE*",
                         "fonts/*.txt")
RULE = "=" * 78
FONT_LICENSE = "crates/ui/assets/fonts/OFL.txt"

MATCHERING_NOTICE = """\
Matchering 2.0.6
https://github.com/sergree/matchering
Copyright (C) 2016-2022 Sergree
Licence: GPL-3.0 (see LICENSE)

crates/dsp/src/matchering/ is a Rust port of Matchering 2.0.6, modified for Polish.
"""

THIS_IS_THE_VOICE_NOTICE = """\
This Is The Voice
https://github.com/pehadavid/ThisIsTheVoice
Polish Vocal uses ideas and the vocal register table from src/dsp/VoiceRegister.hpp
(no code ported).

MIT License

Copyright (c) 2026 Pierre-Alain David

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
SOFTWARE.
"""

RUST_STD_NOTICE = """\
Rust standard library
https://github.com/rust-lang/rust
Copyright (c) The Rust Project Contributors
Licence: MIT OR Apache-2.0 (texts as in the crates below)
"""


def shipped_crates():
    metadata = json.loads(subprocess.check_output(
        ["cargo", "metadata", "--format-version", "1", "--locked", "--filter-platform", TARGET]))
    packages = {package["id"]: package for package in metadata["packages"]}
    nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
    workspace = set(metadata["workspace_members"])
    roots = [id for id in workspace if f"{os.sep}plugins{os.sep}" in packages[id]["manifest_path"]]
    seen, stack = set(), list(roots)
    while stack:
        id = stack.pop()
        if id in seen:
            continue
        seen.add(id)
        for dependency in nodes[id]["deps"]:
            if any(kind["kind"] is None for kind in dependency["dep_kinds"]):
                stack.append(dependency["pkg"])
    crates = [packages[id] for id in seen if id not in workspace]
    return sorted(crates, key=lambda package: (package["name"], package["version"]))


def license_files(package):
    folder = os.path.dirname(package["manifest_path"])
    found = set()
    for pattern in LICENSE_FILE_PATTERNS:
        found.update(path for path in glob.glob(os.path.join(folder, pattern)) if os.path.isfile(path))
    if package["license_file"]:
        found.add(os.path.join(folder, package["license_file"]))
    return sorted(found)


def section(title, body):
    return f"{RULE}\n{title}\n{RULE}\n\n{body.rstrip()}\n\n"


def main():
    out = [
        "Third-party notices for Polish\n\n"
        "Polish is GPL-3.0-or-later (see LICENSE). The plugins include the software below.\n"
        "Each entry keeps its own copyright notice and licence.\n\n",
        section("JetBrains Mono font (embedded)", open(FONT_LICENSE).read()),
        section("Matchering", MATCHERING_NOTICE),
        section("This Is The Voice", THIS_IS_THE_VOICE_NOTICE),
        section("Rust standard library", RUST_STD_NOTICE),
    ]
    crates = shipped_crates()
    summary = "\n".join(f"{c['name']} {c['version']}  {c['license'] or 'see licence file'}" for c in crates)
    out.append(section(f"Rust crates ({len(crates)})", summary))

    first_crate_with_text = {}
    missing = []
    for crate in crates:
        name = f"{crate['name']} {crate['version']}"
        header = f"Licence: {crate['license'] or 'see below'}\n"
        if crate["repository"]:
            header += f"Source: {crate['repository']}\n"
        if crate["authors"]:
            header += f"Authors: {', '.join(crate['authors'])}\n"
        if crate["source"] is None:
            header += "Vendored and modified for Polish (see vendor/baseview/POLISH_PATCH.md).\n"
        parts = [header]
        files = license_files(crate)
        if not files:
            missing.append(name)
            parts.append(f"Copyright (c) {', '.join(crate['authors']) or 'the ' + crate['name'] + ' authors'}\n"
                         "The crate ships no licence file; the standard licence text, as reproduced\n"
                         "for other crates in this file, applies.\n")
        for path in files:
            text = open(path, encoding="utf-8", errors="replace").read()
            digest = hashlib.sha256(text.encode()).hexdigest()
            label = os.path.basename(path)
            if digest in first_crate_with_text:
                parts.append(f"--- {label}: same text as {first_crate_with_text[digest]} ---\n")
            else:
                first_crate_with_text[digest] = f"{label} of {name}"
                parts.append(f"--- {label} ---\n\n{text.rstrip()}\n")
        out.append(section(name, "\n".join(parts)))

    sys.stdout.write("".join(out))
    if missing:
        print(f"no licence file: {', '.join(missing)}", file=sys.stderr)


if __name__ == "__main__":
    main()
