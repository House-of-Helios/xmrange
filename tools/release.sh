#!/bin/bash
set -euo pipefail
export PATH=/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
die() { echo "❌ $*" >&2; exit 1; }

REPO="House-of-Helios/xmrange"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
TAG="v$VERSION"
NOTES="${NOTES:?NOTES=\"what changed\" tools/release.sh}"
KEY="$ROOT/_devdata/release-signing.key"
TOKEN_FILE="$ROOT/_devdata/github-read-token"
sign() { swift tools/release-sign.swift "$@"; }

[ -z "$(git status --porcelain)" ] || die "uncommitted changes — commit first"
[ -f "$KEY" ] || die "no signing key at _devdata/release-signing.key"
PUB_APP="$(sed -n 's/^pub const RELEASE_PUBKEY: &str = "\([0-9a-f]*\)";/\1/p' crates/xmrange-core/src/update.rs)"
[ -n "$PUB_APP" ] && [ "$(sign public "$KEY")" = "$PUB_APP" ] || die "the signing key does not match RELEASE_PUBKEY in update.rs"
! gh release view "$TAG" --repo "$REPO" >/dev/null 2>&1 || die "$TAG is already released"
VIS="$(gh repo view "$REPO" --json visibility --jq .visibility)"
if [ "$VIS" = PRIVATE ]; then
  [ -s "$TOKEN_FILE" ] || die "private repo: put a read-only token for $REPO in _devdata/github-read-token"
  XMRANGE_GITHUB_READ_TOKEN="$(tr -d '[:space:]' < "$TOKEN_FILE")"
  export XMRANGE_GITHUB_READ_TOKEN
else
  unset XMRANGE_GITHUB_READ_TOKEN
fi

OUT="$ROOT/_devdata/release/$VERSION"
rm -rf "$OUT" && mkdir -p "$OUT"
for arch in arm64 x86_64; do ARCH=$arch tools/check-release.sh; done
APP="$(ARCH=universal tools/build-release-app.sh)"
CLI_BIN="$(ARCH=arm64 tools/build-release.sh | sed -n 1p)"
tools/check-release.sh "$CLI_BIN" "$APP/Contents/MacOS/xmrange-app" >/dev/null || die "the shipped app binary fails the release scan"
if [ "$VIS" != PRIVATE ] && grep -aqE '(github_pat|gh[pousr])_[A-Za-z0-9_]{20,}' "$APP/Contents/MacOS/"*; then
  die "public repo, but the build carries a GitHub token"
fi
DMG="$OUT/XMRange.dmg"
tools/build-dmgbuild.sh >/dev/null
DB="$ROOT/vendor/dmgbuild"
PYTHONPATH="$DB/dmgbuild/src:$DB/ds_store/src:$DB/mac_alias/src:$DB/meta" python3 -m dmgbuild \
  -s tools/dmg-settings.py -D app="$APP" -D background="$ROOT/assets/dmg/background.png" XMRange "$DMG" >/dev/null
(cd "$OUT" && shasum -a 256 XMRange.dmg > XMRange.dmg.sha256)
SHA="$(cut -d' ' -f1 "$DMG.sha256")"
SIG="$(sign sign "$KEY" "$VERSION" "$SHA")"
sign verify "$PUB_APP" "$VERSION" "$SHA" "$SIG" >/dev/null || die "the signature does not verify with the app's key"
ASSET="{\"file\":\"XMRange.dmg\",\"sha256\":\"$SHA\",\"sig\":\"$SIG\"}"
echo "release: $DMG"

NOTES_JSON="$(python3 -c 'import json,sys; print(json.dumps(sys.argv[1]))' "$NOTES")"
printf '{"version":"%s","notes":%s,"assets":{"arm64":%s,"x86_64":%s}}\n' "$VERSION" "$NOTES_JSON" "$ASSET" "$ASSET" > "$OUT/appcast.json"
python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$OUT/appcast.json" || die "appcast.json is not valid JSON"
BODY="$OUT/notes.md"
cat > "$BODY" <<EOF
$NOTES

**Install:** download **XMRange.dmg** (every Mac, Apple silicon and Intel), open it, drag XMRange onto Applications. The app is ad-hoc signed (no Apple Developer account), so macOS asks once: see the README's "open anyway" steps.
EOF
tools/publish.sh "XMRange $VERSION"
PUBLIC_SHA="$(git rev-parse public)"
gh release create "$TAG" --repo "$REPO" --draft --target "$PUBLIC_SHA" --title "XMRange $VERSION" --notes-file "$BODY" \
  "$DMG" "$DMG.sha256" "$OUT/appcast.json"

DL="$(mktemp -d "$ROOT/_devdata/release/verify-$VERSION.XXXX")"
gh release download "$TAG" --repo "$REPO" --dir "$DL"
(cd "$DL" && shasum -a 256 -c XMRange.dmg.sha256)
for arch in arm64 x86_64; do
  read -r FILE FSHA FSIG < <(python3 -c 'import json,sys; a=json.load(open(sys.argv[1]))["assets"][sys.argv[2]]; print(a["file"],a["sha256"],a["sig"])' "$DL/appcast.json" "$arch")
  [ "$FILE" = XMRange.dmg ] && [ "$(shasum -a 256 "$DL/$FILE" | cut -d' ' -f1)" = "$FSHA" ] || die "$arch: the feed does not match the downloaded DMG"
  sign verify "$PUB_APP" "$VERSION" "$FSHA" "$FSIG" >/dev/null || die "$arch: downloaded feed's signature does not verify"
done
hdiutil attach -nobrowse -readonly -mountpoint "$DL/dmg" "$DL/XMRange.dmg" >/dev/null
ok=1
M="$DL/dmg/XMRange.app"
[ -d "$M" ] && [ -L "$DL/dmg/Applications" ] && [ -f "$DL/dmg/.background.tiff" ] && [ -f "$DL/dmg/.DS_Store" ] && codesign --verify --deep --strict "$M" || ok=0
V="$(/usr/libexec/PlistBuddy -c 'Print CFBundleShortVersionString' "$M/Contents/Info.plist" 2>/dev/null || true)"
[ "$V" = "$VERSION" ] || ok=0
for f in "$M/Contents/MacOS/"*; do lipo "$f" -verify_arch arm64 x86_64 || ok=0; done
hdiutil detach "$DL/dmg" >/dev/null
[ "$ok" = 1 ] || die "the downloaded DMG does not hold a verified universal XMRange.app $VERSION and the Applications shortcut (the release is still a draft: nobody was offered it)"
gh release edit "$TAG" --repo "$REPO" --draft=false --latest >/dev/null
echo "✅ $TAG released and verified from GitHub: https://github.com/$REPO/releases/tag/$TAG"

rm -rf "$ROOT/target" "$OUT" "$DL"
echo "🧹 removed target/ and the local release files"
