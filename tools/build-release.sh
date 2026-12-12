#!/bin/bash
set -euo pipefail
export PATH=/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
if [ "${ARCH:-arm64}" = x86_64 ]; then
  MACOSX_DEPLOYMENT_TARGET=10.15 RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$ROOT=." \
    cargo build -q --release --target x86_64-apple-darwin -p xmrange-cli -p xmrange-app
  OUT="$ROOT/target/x86_64-apple-darwin/release"
else
  RUSTFLAGS="--remap-path-prefix=$HOME=~ --remap-path-prefix=$ROOT=." cargo build -q --release -p xmrange-cli -p xmrange-app
  OUT="$ROOT/target/release"
fi
echo "$OUT/xmrange"
echo "$OUT/xmrange-app"
