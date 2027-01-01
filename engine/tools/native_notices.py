#!/usr/bin/env python3
"""Regenerate the checked-in crate notices from the exact Android Cargo.lock. No network if cached."""
from pathlib import Path
import hashlib
import json
import re
import subprocess

ENGINE = Path(__file__).resolve().parents[1]
OUT = ENGINE.parent / "app/src/main/assets/soniq-engine-licenses"
metadata = json.loads(subprocess.check_output(
    ["cargo", "metadata", "--locked", "--format-version=1", "--filter-platform", "aarch64-linux-android"],
    cwd=ENGINE))
packages = sorted((p for p in metadata["packages"] if p["source"]), key=lambda p: (p["name"], p["version"]))
homes = {p["name"]: Path(p["manifest_path"]).parent for p in packages}
texts = {}
labels = {}
def add(data, label):
    key = hashlib.sha256(data).hexdigest()
    if key not in texts:
        texts[key] = data
        labels[key] = label
    return labels[key]

header = """SONIQ · Native engine / Open-source notices

SONIQ is GPL-3.0-only. See SONIQ-GPL-3.0.txt.
This index includes runtime, proc-macro and build dependencies for the Android
engine. Manifest license expressions are upstream declarations; copyright notices
and complete accompanying license texts follow in CRATE-LICENSES.txt. Sources
are identified by exact version below and by checksum in engine/Cargo.lock.
A registry source archive for any <name>/<version> listed below is available at:
https://crates.io/api/v1/crates/<name>/<version>/download

FURTHER NATIVE COMPONENTS
• libusb1-sys (the MIT Rust wrapper) bundles libusb 1.0.27.11882, which is not
  MIT. libusb is statically linked, © the named contributors. See the original
  libusb-COPYING.txt (LGPL-2.1-or-later) and libusb-AUTHORS.txt; source and
  rebuild/relink directions are in SOURCE-AND-RELINK.txt.
• oboe-sys contains Google Oboe 1.8.1 and OboeExt: Apache-2.0. The associated
  AOSP copyright notices are included below. Sources are inside the exact
  oboe-sys crate (oboe/ and oboe-ext/); https://github.com/google/oboe.
• Project Symphonia crates are MPL-2.0. For the WavPack add-on 0.1.1 the
  published Cargo manifest declares GPL-3.0-or-later, while its distributed
  LICENSE, README and Rust source headers say MPL-2.0. Both texts and all
  original file notices are preserved; no permission broader than the upstream
  terms is implied. This is the Rust add-on, not the C WavPack library.
• Rust std and Android NDK runtime notices are supplied by the actual toolchains
  under toolchain/ in native APK builds. SONIQ does not own those components.

REGISTRY PACKAGES (package / manifest license / included texts / sources)
"""
lines = [header]
apache = homes["serde"] / "LICENSE-APACHE"
for p in packages:
    n, v = p["name"], p["version"]
    base = Path(p["manifest_path"]).parent
    files = sorted({q for q in base.iterdir() if q.is_file() and q.name.upper().startswith(
        ("LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"))})
    refs = [add(q.read_bytes(), f"{n}-{v}/{q.name}") for q in files]
    if not refs and "Apache-2.0" in (p["license"] or ""):
        refs.append(add(apache.read_bytes(), "Apache-2.0"))
    if not refs:
        raise ValueError(f"Missing license; inspect {n} manually")
    if n == "symphonia-codec-wavpack":
        refs.append("SONIQ-GPL-3.0.txt (GPLv3 license text)")
    lines += [n + " " + v + " | " + str(p["license"]) + "\n",
              "  " + "; ".join(refs) + "\n",
              "  https://crates.io/crates/" + n + "/" + v + "\n"]
    if p.get("repository"):
        lines.append("  " + p["repository"] + "\n")
    if p.get("authors"):
        lines.append("  Authors (manifest): " + ", ".join(p["authors"]) + "\n")
lines += ["\nOriginal notices from the bundled Oboe / OboeExt source:\n"]
notices = set()
for part in ("oboe", "oboe-ext"):
    for q in (homes["oboe-sys"] / part).rglob("*"):
        if q.is_file():
            for line in q.read_text(errors="replace").splitlines():
                line = line.strip(" \t/*")
                if re.match(r"(?i)copyright\s+(?:©|\(c\)|[0-9])", line):
                    notices.add(line)
lines += [s + "\n" for s in sorted(notices)]
lines += ["\ncesu8 1.1.0 adapts Rust's libcore/str.rs: copyright by The Rust Project Developers and individual Rust contributors (crate README).\n"]
OUT.mkdir(parents=True, exist_ok=True)
(OUT / "NOTICES.txt").write_text("".join(lines))
(OUT / "CRATE-LICENSES.txt").write_bytes(b"".join(
    ("\n==== " + labels[k] + " ====\n").encode() + data + b"\n" for k, data in texts.items()))
(OUT / "SONIQ-GPL-3.0.txt").write_bytes((ENGINE.parent / "LICENSE").read_bytes())
for n in ("COPYING", "AUTHORS"):
    (OUT / ("libusb-" + n + ".txt")).write_bytes((homes["libusb1-sys"] / "libusb" / n).read_bytes())
print(f"{len(packages)} package/version entries, {len(texts)} unique verbatim license/notice texts")
