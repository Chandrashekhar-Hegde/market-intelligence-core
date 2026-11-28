#!/usr/bin/env bash
# Builds the GPUI app (apps/desktop) for the browser: WebAssembly + JS bindings + loader page +
# icons, into OUT_DIR. The same code as the desktop app; gm-api serves the folder.
#
#   scripts/build_web.sh <out_dir>
#
# Needs the toolchain GPUI's web platform requires (nightly, as Longbridge's own gallery uses),
# the wasm32 target, and wasm-bindgen-cli matching apps/desktop/Cargo.lock.
set -euo pipefail
OUT="${1:?usage: scripts/build_web.sh <out_dir>}"
TOOLCHAIN="${WEB_TOOLCHAIN:-nightly-2026-10-31}"
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT/apps/desktop"

# GPUI's render tree needs more than wasm-ld's default 1 MiB stack.
cargo "+$TOOLCHAIN" rustc --locked --lib --target wasm32-unknown-unknown --release -- \
  -C link-arg=-zstack-size=8388608

mkdir -p "$OUT/assets"
wasm-bindgen target/wasm32-unknown-unknown/release/gm_desktop.wasm \
  --out-dir "$OUT" --target web --no-typescript
cp web/index.html "$OUT/"

# Icons load on demand from <base>/assets/icons; they ship inside gpui-kit-assets.
ICONS="$(find "${CARGO_HOME:-$HOME/.cargo}/registry/src" -maxdepth 4 -type d \
  -path '*gpui-kit-assets-0.11*/assets/icons' | head -1)"
[ -n "$ICONS" ] || { echo "gpui-kit-assets icons not found" >&2; exit 1; }
rm -rf "$OUT/assets/icons"
cp -R "$ICONS" "$OUT/assets/icons"
echo "web build in $OUT ($(du -sh "$OUT/gm_desktop_bg.wasm" | cut -f1) wasm)"
