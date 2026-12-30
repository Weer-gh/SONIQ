#!/usr/bin/env bash
# For distribution: pair the tested APK with the strict matching source tree.
# Read only tracked Android files from the exact checkout; exclude keys/outputs/.git.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"
from_worktree=false
if [[ "${1:-}" == "--working-tree" ]]; then from_worktree=true; shift; fi
out="${1:-$root/build/soniq-corresponding-source.tar.gz}"
case "$out" in /*) ;; *) out="$PWD/$out";; esac
rev="$(git rev-parse HEAD)"
paths=(engine app gradle gradlew gradlew.bat gradle.properties settings.gradle.kts build.gradle.kts fixtures LICENSE AGENTS.md)
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
base="soniq-${rev:0:12}"
if $from_worktree; then
  base="$base-working-tree"
  mkdir -p "$tmp/$base"
  # Only known, non-ignored Android project files. Never private configs, APKs,
  # signing material, Cargo target, Gradle cache, local music, or .git data.
  git ls-files -co --exclude-standard -z -- "${paths[@]}" > "$tmp/files"
  python3 - "$tmp/files" "$tmp/$base" <<'PY_SRC'
import hashlib, pathlib, shutil, sys
dest = pathlib.Path(sys.argv[2])
hashes = []
for name in pathlib.Path(sys.argv[1]).read_bytes().split(b'\0'):
    if not name: continue
    path = pathlib.Path(name.decode())
    if not path.is_file(): continue  # locally deleted tracked file
    if path.is_symlink() or path.suffix in {'.jks','.keystore','.apk','.aab'} or path.name == 'local.properties':
        raise ValueError(f'Unexpected file in source snapshot: {path}')
    target = dest / path
    target.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(path, target)
    hashes.append(hashlib.sha256(target.read_bytes()).hexdigest() + "  " + str(path))
(dest / "WORKTREE-SHA256").write_text("\n".join(sorted(hashes)) + "\n")
PY_SRC
  rev="$rev + local changes; see WORKTREE-SHA256 (before vendor config was appended)"
else
  git cat-file -e "$rev:engine/Cargo.lock" || { echo "Build a committed native-engine revision, or pass --working-tree explicitly." >&2; exit 2; }
  if [[ -n "$(git status --porcelain --untracked-files=normal -- "${paths[@]}")" ]]; then
    echo "Refusing to label a modified Android tree as $rev." >&2; exit 2
  fi
  mkdir -p "$tmp/$base"
  git archive "$rev" -- "${paths[@]}" | tar -xf - -C "$tmp/$base"
fi
(
  cd "$tmp/$base/engine"
  # The .cargo/config.toml from git already contains Android linker flags.
  # The additional vendor block emitted by cargo lets recipients build offline.
  cargo vendor --locked --versioned-dirs vendor > "$tmp/vendor-config"
  printf '\n' >> .cargo/config.toml
  cat "$tmp/vendor-config" >> .cargo/config.toml
)
printf '%s\n' "$rev" > "$tmp/$base/SOURCE-REVISION"
mkdir -p "$(dirname "$out")"
tar -czf "$tmp/src.tar.gz" -C "$tmp" "$base"
cp "$tmp/src.tar.gz" "$out"
printf 'Corresponding Android source (%s): %s\n' "$rev" "$out"
