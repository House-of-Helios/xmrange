#!/bin/bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
SRC="$ROOT/vendor/xmrig-mo"
PIN="419d1302a9a1fc17939ac65e3fe15adc1ca94d1d"
PATCH="$ROOT/patches/xmrig-mo-xmrange.patch"

if [ ! -d "$SRC/.git" ]; then
  rm -rf "$SRC"
  git clone --filter=blob:none https://github.com/MoneroOcean/xmrig.git "$SRC"
fi
if [ "$(git -C "$SRC" rev-parse HEAD)" != "$PIN" ]; then
  git -C "$SRC" fetch --depth 1 origin "$PIN"
  git -C "$SRC" checkout --quiet "$PIN"
fi
if git -C "$SRC" apply --reverse --check "$PATCH" 2>/dev/null; then
  echo "patches already applied"
else
  git -C "$SRC" apply "$PATCH"
  echo "patches applied"
fi
grep -q "kMinimumDonateLevel = 0" "$SRC/src/donate.h"
grep -q "XMRange privacy patch" "$SRC/src/base/kernel/Base.cpp"

cmake -S "$SRC" -B "$SRC/build" -DCMAKE_BUILD_TYPE=Release \
  -DWITH_HWLOC=OFF -DCMAKE_OSX_DEPLOYMENT_TARGET=11.3 \
  -DOPENSSL_ROOT_DIR="$(brew --prefix openssl@3)" >/dev/null
cmake --build "$SRC/build" -j "$(sysctl -n hw.ncpu)" >/dev/null
"$SRC/build/xmrig" --version | head -1
