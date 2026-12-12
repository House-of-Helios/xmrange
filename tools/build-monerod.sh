#!/bin/bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
WHAT="${1:-all}"
SRC="$ROOT/vendor/monero"
TAG="v0.18.5.3"
PIN="22578c3f7d7b4b6dd85ff7daa42a827d97cc53d0"
JOBS="$(sysctl -n hw.ncpu)"
MAP="-ffile-prefix-map=$ROOT=. -ffile-prefix-map=$HOME=~"
NOENUM="-Wno-enum-constexpr-conversion"
export SDKROOT="$(xcrun --show-sdk-path)"
export CCACHE_DISABLE=1
CC_BIN="$(xcrun -f clang)"; CXX_BIN="$(xcrun -f clang++)"; AR_BIN="$(xcrun -f ar)"

if [ ! -d "$SRC/.git" ]; then
  rm -rf "$SRC"
  git clone --filter=blob:none https://github.com/monero-project/monero.git "$SRC"
fi
if [ "$(git -C "$SRC" rev-parse HEAD)" != "$PIN" ]; then
  git -C "$SRC" fetch --depth 1 origin "$PIN"
  git -C "$SRC" checkout --quiet "$PIN"
fi
git -C "$SRC" submodule update --init --recursive --quiet

TOOLS="$SRC/build-out/hosttools"
export PATH="$TOOLS/bin:$PATH"
host_tool() {
  local name="$1" ver="$2" url="$3" sha="$4" tgz="$TOOLS/src/$1-$2.tar.gz"
  [ -x "$TOOLS/bin/$name" ] && return 0
  mkdir -p "$TOOLS/src"
  [ -f "$tgz" ] || curl -sSfL -o "$tgz" "$url"
  echo "$sha  $tgz" | shasum -a 256 -c --quiet
  rm -rf "$TOOLS/src/$name-$ver" && tar -xzf "$tgz" -C "$TOOLS/src"
  ( cd "$TOOLS/src/$name-$ver" && ./configure --prefix="$TOOLS" >/dev/null \
    && make -j "$JOBS" >/dev/null && make install >/dev/null )
}
host_tool m4 1.4.19 https://ftp.gnu.org/gnu/m4/m4-1.4.19.tar.gz \
  3be4a26d825ffdfda52a56fc43246456989a3630093cced3fbddf4771ee58a70
host_tool autoconf 2.72 https://ftp.gnu.org/gnu/autoconf/autoconf-2.72.tar.gz \
  afb181a76e1ee72832f6581c0eddf8df032b83e2e0239ef79ebedc4467d92d6e

build_one() {
  local arch="$1" host min target out prefix
  case "$arch" in
    arm64)  host=aarch64-apple-darwin; min=11.3 ;;
    x86_64) host=x86_64-apple-darwin;  min=10.15 ;;
    *) echo "unknown arch $arch" >&2; exit 2 ;;
  esac
  target="$arch-apple-macos$min"
  out="$SRC/build-out/$arch"
  prefix="$SRC/contrib/depends/$host"
  mkdir -p "$out"

  local -a overrides=(
    native_packages= darwin_packages="ncurses readline sodium"
    OSX_MIN_VERSION="$min"
    darwin_CC="$CC_BIN -arch $arch -mmacosx-version-min=$min"
    darwin_CXX="$CXX_BIN -arch $arch -mmacosx-version-min=$min -stdlib=libc++"
    darwin_CFLAGS="-pipe $MAP $NOENUM"
    boost_toolset_darwin=clang boost_archiver_darwin="$AR_BIN"
    boost_config_opts_darwin="--toolset=clang runtime-link=shared"
    boost_cxxflags="-std=c++11 $MAP $NOENUM"
    zeromq_cxxflags="-std=c++11 $MAP -Wno-deprecated-declarations"
    openssl_config_opts_darwin=no-autoload-config
    'openssl_build_cmds=$(MAKE) build_libs OPENSSLDIR=/var/empty/xmrange-openssl ENGINESDIR=/var/empty/xmrange-openssl/engines-3 MODULESDIR=/var/empty/xmrange-openssl/ossl-modules'
    unbound_config_opts_darwin=--sysconfdir=/var/empty/xmrange-unbound
  )
  local salt; salt="xmrange-$(printf '%s\n' "${overrides[@]}" | shasum -a 256 | cut -c1-16)"
  make -C "$SRC/contrib/depends" -j "$JOBS" HOST="$host" HOST_ID_SALT="$salt" \
    "${overrides[@]}" >"$out/depends.log" 2>&1 \
    || { tail -40 "$out/depends.log"; exit 1; }

  cat >"$out/toolchain.cmake.new" <<EOF
include("$prefix/share/toolchain.cmake")
set(CMAKE_C_COMPILER "$CC_BIN")
set(CMAKE_CXX_COMPILER "$CXX_BIN")
set(CMAKE_C_COMPILER_TARGET "$target")
set(CMAKE_CXX_COMPILER_TARGET "$target")
set(CMAKE_ASM_COMPILER_TARGET "$target")
set(CMAKE_ASM-ATT_COMPILER_TARGET "$target")
set(CMAKE_C_FLAGS_INIT "$MAP")
set(CMAKE_CXX_FLAGS_INIT "$MAP $NOENUM -stdlib=libc++")
set(CMAKE_OSX_SYSROOT "$SDKROOT")
set(CMAKE_OSX_DEPLOYMENT_TARGET "$min")
set(CMAKE_OSX_ARCHITECTURES "$arch")
set(CMAKE_FIND_ROOT_PATH "$prefix" "$SDKROOT" /usr)
EOF
  if cmp -s "$out/toolchain.cmake.new" "$out/toolchain.cmake"; then rm "$out/toolchain.cmake.new"
  else mv "$out/toolchain.cmake.new" "$out/toolchain.cmake"; fi

  cmake -S "$SRC" -B "$out/build" -DCMAKE_TOOLCHAIN_FILE="$out/toolchain.cmake" \
    -DCMAKE_BUILD_TYPE=Release -DUSE_CCACHE=OFF -DBUILD_DOCUMENTATION=OFF -DBUILD_TESTS=OFF \
    -DMANUAL_SUBMODULES=ON -DUSE_DEVICE_TREZOR=OFF \
    -DMD_LIBRARY=MD_LIBRARY-NOTFOUND -DBSD_LIBRARY=BSD_LIBRARY-NOTFOUND >"$out/cmake.log" 2>&1 \
    || { tail -40 "$out/cmake.log"; exit 1; }
  cmake --build "$out/build" --target daemon -j "$JOBS" >"$out/build.log" 2>&1 \
    || { grep -m20 -E 'error|Error' "$out/build.log"; exit 1; }
  cp "$out/build/bin/monerod" "$out/monerod"
  strip "$out/monerod"
  while read -r rp; do
    install_name_tool -delete_rpath "$rp" "$out/monerod" 2>/dev/null
  done < <(otool -l "$out/monerod" | awk '/LC_RPATH/{getline; getline; print $2}')
  codesign --force --sign - "$out/monerod" >/dev/null 2>&1
  lipo -info "$out/monerod"
  if otool -L "$out/monerod" | tail -n +2 | grep -vE '^\s+(/usr/lib/|/System/)'; then
    echo "non-system library linked" >&2; exit 1
  fi
  local text; text="$(LC_ALL=C tr -c '[:print:]' '\n' < "$out/monerod" | grep -E '.{4,}')"
  if grep -F -e HouseOfHelios -e "$HOME" <<<"$text" >/dev/null; then
    echo "repo or home path in $out/monerod" >&2; exit 1
  fi
  "$out/monerod" --version 2>/dev/null || arch -x86_64 "$out/monerod" --version
}

case "$WHAT" in
  arm64|x86_64) build_one "$WHAT" ;;
  all) build_one arm64; build_one x86_64 ;;
  *) echo "usage: $0 [arm64|x86_64|all]" >&2; exit 2 ;;
esac
