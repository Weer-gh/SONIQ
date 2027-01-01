#!/usr/bin/env bash
# Build the real native libraries; fail if either ABI is absent. Does not sign or publish.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root/engine"
out="${SONIQ_JNI_OUT:-$root/app/build/generated/soniq/jniLibs}"
ndk_version=27.2.12479018
sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
if [[ -z "${ANDROID_NDK_HOME:-}" && -n "$sdk" ]]; then export ANDROID_NDK_HOME="$sdk/ndk/$ndk_version"; fi
: "${ANDROID_NDK_HOME:?Set ANDROID_NDK_HOME or install ndk;27.2.12479018 under ANDROID_HOME}"
[[ -f "$ANDROID_NDK_HOME/source.properties" ]] || { echo "Missing NDK at $ANDROID_NDK_HOME" >&2; exit 2; }
command -v cargo >/dev/null || { echo "Install Rust and add cargo to PATH" >&2; exit 2; }
cargo ndk --version >/dev/null || { echo "Install cargo-ndk (cargo install --locked cargo-ndk)" >&2; exit 2; }
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
cargo ndk --platform 28 -t arm64-v8a -t x86_64 -o "$tmp" build --release --locked --package soniq-engine-android
# Also works with the Bash 3 / BSD userland supplied by macOS.
readelf=""
for toolchain in "$ANDROID_NDK_HOME"/toolchains/llvm/prebuilt/*; do
  if [[ -x "$toolchain/bin/llvm-readelf" ]]; then readelf="$toolchain/bin/llvm-readelf"; break; fi
done
[[ -n "$readelf" ]] || { echo "Missing llvm-readelf in selected NDK" >&2; exit 2; }
for abi in arm64-v8a x86_64; do
  lib="$tmp/$abi/libsoniq_engine_android.so"
  [[ -s "$lib" ]] || { echo "No SONIQ native library for $abi" >&2; exit 3; }
  case "$abi" in arm64-v8a) triple=aarch64-linux-android ;; x86_64) triple=x86_64-linux-android ;; esac
  # Both the dependency edge and the exact per-ABI NDK runtime must ship.
  "$readelf" -d "$lib" | grep -F 'Shared library: [libc++_shared.so]' >/dev/null || {
    echo "Missing required C++ runtime DT_NEEDED for $abi" >&2; exit 3;
  }
  cp "$toolchain/sysroot/usr/lib/$triple/libc++_shared.so" "$tmp/$abi/"
  for dep in "$tmp/$abi"/*.so; do
    "$readelf" --program-headers --wide "$dep" | awk '
      $1=="LOAD" {present=1; if ($NF !~ /^0x[0-9a-fA-F]+$/ || length($NF)<6 || (length($NF)==6 && substr($NF,3,1) ~ /[0123]/)) bad=1}
      END {exit (!present || bad)}' || { echo "ELF LOAD not 16 KiB aligned: $dep" >&2; exit 3; }
  done
  # Ensure the advertised external contract is really exported by the shared library.
  syms="$tmp/exports-$abi"
  "$readelf" --dyn-syms --wide "$lib" > "$syms"
  jni_prefix=Java_studio_pureblack_engine_NativeBindings_
  for symbol in soniq_create soniq_destroy soniq_command soniq_snapshot soniq_free_string \
    "${jni_prefix}nCreate" "${jni_prefix}nDestroy" "${jni_prefix}nCommand" "${jni_prefix}nSnapshot" \
    "${jni_prefix}nLoadFd" "${jni_prefix}nAttachUsb" "${jni_prefix}nImportPreset" "${jni_prefix}nExportPreset"; do
    awk -v sym="$symbol" '$7!="UND" && $8==sym {ok=1} END {exit !ok}' "$syms" || {
      echo "Missing C ABI $symbol in $abi" >&2; exit 3;
    }
  done
done
# All ABIs passed: replace generated outputs and remove any stale generated dependencies.
mkdir -p "$out"
for abi in arm64-v8a x86_64; do
  mkdir -p "$out/$abi"
  if [[ ! -f "$tmp/$abi/libc++_shared.so" ]]; then rm -f -- "$out/$abi/libc++_shared.so"; fi
  for lib in "$tmp/$abi"/*.so; do cp "$lib" "$out/$abi/${lib##*/}"; done
done
printf 'SONIQ native libraries: %s\n' "$out"
# Bundle the legal notices from the exact runtimes used for this binary without
# committing multi-megabyte, machine-specific SDK documentation into Git.
notice_out="${SONIQ_NOTICES_OUT:-$root/app/build/generated/soniq/notices/soniq-engine-licenses/toolchain}"
rust_doc="$(rustc --print sysroot)/share/doc/rust"
mkdir -p "$notice_out"
for doc in NOTICE NOTICE.toolchain; do cp "$ANDROID_NDK_HOME/$doc" "$notice_out/NDK-$doc.txt"; done
if [[ -f "$rust_doc/COPYRIGHT-library.html" ]]; then
  cp "$rust_doc/COPYRIGHT-library.html" "$notice_out/RUST-STDLIB.html"
elif [[ -f "$rust_doc/COPYRIGHT.html" ]]; then
  cp "$rust_doc/COPYRIGHT.html" "$notice_out/RUST-STDLIB.html"
else
  echo "Missing Rust distribution copyright notices in $rust_doc. Use the rustup toolchain distribution." >&2; exit 4
fi
printf '%s\n' "$(rustc -Vv)" > "$notice_out/RUST-VERSION.txt"
