#!/usr/bin/env bash
# Local quality gate: the same checks CI runs (.github/workflows/ci.yml), minus the Docker build.
# The pre-push hook (.githooks/pre-push) runs this; nothing is pushed unless it passes.
#
#   scripts/check.sh           full gate
#   scripts/check.sh --fast    skip the web app's browser smoke (quick local iterations; the hook never uses it)
#   scripts/check.sh --live    also run the real-network checks (Yahoo, OpenFIGI) before a deploy
set -euo pipefail

cd "$(git rev-parse --show-toplevel)"
fast=false
live=false
for arg in "$@"; do
  case "$arg" in
    --fast) fast=true ;;
    --live) live=true ;;
    *) echo "unknown option: $arg" >&2; exit 2 ;;
  esac
done

step() { printf '\n\033[1;34m==> %s\033[0m\n' "$*"; }

# docs/FAILURES.md 8a: debug builds once filled the disk (175 GB). Warn well before that.
if [ -d target/debug ]; then
  kb=$(du -sk target/debug 2>/dev/null | cut -f1)
  if [ "${kb:-0}" -gt $((60 * 1024 * 1024)) ]; then
    echo "warning: target/debug is $((kb / 1024 / 1024)) GB; run 'cargo clean --profile dev' (keep target/ itself: it holds the study caches)"
  fi
fi

step "Merge script self-test (docs/FAILURES.md 1a-1c)"
scripts/merge_chain.sh --self-test

step "Rust format"
cargo fmt --all -- --check
step "Rust clippy (warnings are errors)"
cargo clippy --workspace --all-targets --all-features -- -D warnings
step "Rust tests"
cargo test --workspace --all-features
if command -v cargo-audit >/dev/null 2>&1; then
  step "Dependency audit"
  cargo audit --deny warnings
else
  echo "cargo-audit not installed; CI still runs it (cargo install cargo-audit to run locally)"
fi

# The desktop app (GPUI) is its own workspace with its own toolchain (rust-toolchain.toml).
# GPUI needs a display stack: this runs on macOS here, and CI runs it on a macOS runner.
if [ "$(uname)" = Darwin ]; then
  step "Desktop app (GPUI): format, clippy, tests"
  (cd apps/desktop && cargo fmt -- --check && cargo clippy --all-targets -- -D warnings && cargo test)
  # The same app for the browser (Docker builds it for production); skipped without its toolchain.
  if rustup toolchain list 2>/dev/null | grep -q '^nightly-2026-10-31'; then
    step "Desktop app for the web (wasm32): compiles"
    (cd apps/desktop && RUSTFLAGS="-D warnings" cargo +nightly-2026-10-31 check --lib --target wasm32-unknown-unknown)
  else
    printf '  (skipped web build check: rustup toolchain install nightly-2026-10-31 --target wasm32-unknown-unknown)\n'
  fi
fi

# The web app is the GPUI app compiled to WebAssembly: build it, serve it, and check it starts
# in Chromium and WebKit. Needs the web toolchain and Node; skipped otherwise (Docker and CI
# build and smoke it either way).
if [ "$fast" = false ] && rustup toolchain list 2>/dev/null | grep -q '^nightly-2026-10-31' \
  && command -v wasm-bindgen >/dev/null 2>&1 && command -v node >/dev/null 2>&1; then
  step "Web app: build, serve, browser smoke (Chromium, WebKit)"
  web=$(mktemp -d)
  scripts/build_web.sh "$web" >/dev/null
  cargo build --release -p gm-api --quiet
  port=18765
  GM_PORT=$port WEB_ASSETS_DIR="$web" ./target/release/gm-api >/dev/null 2>&1 &
  api=$!
  trap 'kill $api 2>/dev/null; rm -rf "$web"' EXIT
  for _ in $(seq 1 30); do curl -fsS "http://127.0.0.1:$port/health" >/dev/null 2>&1 && break; sleep 1; done
  (cd tests/browser && { [ -d node_modules ] || npm ci --silent; } && node smoke.mjs "http://127.0.0.1:$port/")
else
  printf '  (skipped the web app smoke: needs nightly-2026-10-31, wasm-bindgen 0.2.130 and Node; or --fast)\n'
fi
if [ "$live" = true ]; then
  step "Live: Rust providers against real Yahoo and OpenFIGI"
  cargo test --workspace -- --ignored live
fi

# A build that rewrote a lockfile means the commit's lockfile is stale: CI and Docker build with
# --locked and would fail (0.28: the app's Cargo.lock still named removed dependencies).
step "Lockfiles match what was built"
if ! git diff --quiet -- Cargo.lock apps/desktop/Cargo.lock; then
  printf '  A lockfile changed during this run; commit it:\n'
  git diff --stat -- Cargo.lock apps/desktop/Cargo.lock
  exit 1
fi

printf '\n\033[1;32mAll checks passed.\033[0m\n'
