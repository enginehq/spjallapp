#!/usr/bin/env python3
"""Writes the licences of everything in the app that others made, which has to go with it.

    python3 scripts/licences.py out/licences.txt SYSTEM [SPARKLE_LICENSE]

SYSTEM is one of those below. The app has to be built for it first, into $CARGO_TARGET_DIR if that is
set.

Every package that ends up in the app is named with its licence and what its files say, every text
only once. Fails when a package names no licence, or one that nobody has looked at yet.
"""

import json
import os
import pathlib
import re
import subprocess
import sys

# What it is built for, the package that it is, and what its WebRTC is called.
SYSTEMS = {
    "mac": ("aarch64-apple-darwin", "spjallapp", "mac-arm64"),
    "windows": ("x86_64-pc-windows-msvc", "spjallapp", "win-x64"),
    "android": ("aarch64-linux-android", "spjallapp-android", "android-arm64"),
    "linux-x86_64": ("x86_64-unknown-linux-gnu", "spjallapp", "linux-x64"),
    "linux-aarch64": ("aarch64-unknown-linux-gnu", "spjallapp", "linux-arm64"),
}
# What their licences ask for is met by this list and, for MPL and AGPL, by the source next to the
# download.
KNOWN = {
    "0BSD", "AGPL-3.0-only", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0",
    "BlueOak-1.0.0", "CC0-1.0", "CDLA-Permissive-2.0", "ISC", "MIT",
    "MIT-0", "MPL-2.0", "MPL-2.0+", "OFL-1.1", "Unicode-3.0", "Unlicense", "Zlib", "zlib-acknowledgement", "LLVM-exception",
    "LicenseRef-Element-Commercial",
}
FILES = re.compile(r"(licen[cs]e|copying|notice|unlicense|copyright|third.party)", re.I)
# Files that explain or make licences instead of being one.
NOT = re.compile(r"\.(rs|py|sh|toml|ya?ml|json|js|ts|h|c|cc|html)$", re.I)


def run(*command):
    return subprocess.run(command, check=True, capture_output=True, text=True).stdout


def used(target, app):
    """The ids of the packages that are linked into the app, not those that only build it."""
    meta = json.loads(run("cargo", "metadata", "--format-version=1", "--filter-platform", target))
    # The tree is the only one to say which features, and so which packages, are really used.
    tree = run("cargo", "tree", "-p", app, "--target", target, "-e", "normal",
               "--prefix", "none", "-f", "{p}")
    names = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    return [p for p in meta["packages"] if (p["name"], "v" + p["version"]) in names]


def texts(package):
    folder = pathlib.Path(package["manifest_path"]).parent
    found = {f for f in folder.iterdir() if f.is_file() and FILES.search(f.name)}
    assets = folder / "assets"
    if assets.is_dir():
        found |= {f for f in assets.rglob("*") if f.is_file() and FILES.search(f.name)}
    for folder in (folder / "LICENSES", folder / "licenses"):
        if folder.is_dir():
            found |= {f for f in folder.iterdir() if f.is_file()}
    # A workspace keeps them at its top, up to where the source was unpacked.
    if not found:
        for up in pathlib.Path(package["manifest_path"]).parents[1:5]:
            found = {f for f in up.iterdir() if f.is_file() and FILES.search(f.name)}
            if found or up.name in ("checkouts", "src") or (up / ".git").exists():
                break
    if package.get("license_file"):
        found.add(pathlib.Path(package["manifest_path"]).parent / package["license_file"])
    return sorted(f for f in found if not NOT.search(f.name))


# For packages that only name their licence.
MIT = """MIT License

Copyright (c) {who}

Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
associated documentation files (the "Software"), to deal in the Software without restriction,
including without limitation the rights to use, copy, modify, merge, publish, distribute,
sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial
portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT
LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN
NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE
SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def standard(package, files):
    """The usual text of a licence that a package names without bringing it."""
    licence = package["license"]
    if "MIT" in licence:
        who = ", ".join(re.sub(r"\s*<.*?>", "", a) for a in package["authors"])
        return MIT.format(who=who or f"the authors of {package['name']}")
    title = "Mozilla Public License" if "MPL" in licence else "Apache License"
    for file in files:
        text = file.read_text(encoding="utf-8", errors="replace").strip()
        # The whole of it, not a notice that only points there.
        if text.startswith(title) and len(text) > 9000:
            return text
    sys.exit(f"{package['name']} brings no text of {licence}, and nothing else does.")


def main():
    out, system = pathlib.Path(sys.argv[1]), sys.argv[2]
    target, app, webrtc_name = SYSTEMS[system]
    packages, seen, unknown = [], {}, []
    for package in sorted(used(target, app), key=lambda p: (p["name"].lower(), p["version"])):
        # Our own.
        if package["name"].startswith("spjallapp"):
            continue
        name, licence = f'{package["name"]} {package["version"]}', package.get("license") or ""
        parts = set(re.split(r"[\s()/]+", licence)) - {"", "OR", "AND", "WITH"}
        if not parts or parts - KNOWN:
            unknown.append(f"{name}: {licence or 'no licence'}")
        packages.append((name, licence, package.get("repository") or "", texts(package), package))
    if unknown:
        sys.exit("Look at these licences, then add them to KNOWN:\n  " + "\n  ".join(unknown))

    built = pathlib.Path(os.environ.get("CARGO_TARGET_DIR", "target"))
    webrtc = [f for folder in (built / "release/build", built / target / "release/build")
              for f in folder.rglob(f"livekit_webrtc/**/{webrtc_name}-release/LICENSE.md")]
    webrtc.sort(key=lambda f: f.stat().st_mtime)
    if not webrtc:
        sys.exit("Build the app first: WebRTC's licences come with its library.")
    packages.append(("WebRTC and what is in it", "BSD-3-Clause and others",
                     "https://webrtc.googlesource.com/src", [webrtc[-1]], None))
    if system == "mac":
        packages.append(("Sparkle and what is in it", "MIT and others",
                         "https://github.com/sparkle-project/Sparkle", [pathlib.Path(sys.argv[3])], None))
    if system == "android":
        kotlin = {"name": "Kotlin", "license": "Apache-2.0", "authors": []}
        packages.append(("Kotlin's standard library", "Apache-2.0",
                         "https://github.com/JetBrains/kotlin", [], kotlin))
    every = [file for *_, files, _ in packages for file in files]

    head, body = [], []
    for name, licence, home, files, package in packages:
        numbers = []
        said = [file.read_text(encoding="utf-8", errors="replace") for file in files]
        if not any(said):
            said = [standard(package, every)]
        for text in said:
            text = "\n".join(line.rstrip() for line in text.splitlines()).strip()
            if not text:
                continue
            same = re.sub(r"\s+", " ", text)
            if same not in seen:
                seen[same] = len(seen) + 1
                body.append(f"\n{'=' * 78}\n[{seen[same]}]\n\n{text}\n")
            numbers.append(seen[same])
        line = f"{name}\n    {licence}"
        if numbers:
            line += "  " + " ".join(f"[{n}]" for n in dict.fromkeys(numbers))
        head.append(line + (f"\n    {home}" if home else ""))
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(
        "Spjallapp is made with the work of others. This is what they made and what they say about\n"
        "using it. The numbers lead to the texts further down.\n\n"
        + "\n\n".join(head) + "\n" + "".join(body), encoding="utf-8")
    print(f"{out}: {len(packages)} packages, {len(seen)} texts")


main()
