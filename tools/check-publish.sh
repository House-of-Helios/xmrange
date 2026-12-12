#!/bin/bash
set -uo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"
DEF="$(grep -m1 -oE '"4[1-9A-HJ-NP-Za-km-z]{94}"' crates/xmrange-core/src/config.rs | tr -d '"')"
[ ${#DEF} -eq 95 ] || { echo "CHECKER BROKEN: default wallet not found"; exit 2; }
REF="${1:-public}"
git rev-parse -q --verify "$REF^{commit}" >/dev/null || { echo "no branch $REF"; exit 2; }
ADDR='[48][0-9AB][1-9A-HJ-NP-Za-km-z]{93}'
PUBLIC_ENDS=("48edfH:icoD" "89Txfr:nWHL" "412345:Zabc")
public() { local a="$1" e; for e in "${PUBLIC_ENDS[@]}"; do [ "${a:0:6}" = "${e%%:*}" ] && [ "${a: -4}" = "${e##*:}" ] && return 0; done; return 1; }
ME="$(id -un)"
HOSTNAME_LOCAL="$(scutil --get LocalHostName 2>/dev/null || true)"
COMPUTER_NAME="$(scutil --get ComputerName 2>/dev/null || true)"
fail=0
report() {
  local label="$1" text="$2" n a
  n=0
  while read -r a; do [ -z "$a" ] && continue; public "$a" || n=$((n + 1)); done < <(grep -oE -- "$ADDR" <<<"$text" | grep -vxF -- "$DEF" | sort -u)
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n monero address(es) other than the default and the public ones"; fail=1; }
  n=$(grep -cE "/Users/$ME|$HOME" <<<"$text" || true)
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n line(s) with this Mac's home path or user name"; fail=1; }
  n=$(grep -oiE '[A-Z0-9._%+-]+@[A-Z0-9.-]+\.[A-Z]{2,}' <<<"$text" | grep -viE '^(support@moneroocean\.stream|git@.*)$|@example\.com$|@[0-9]x\.(png|jpg|tiff)$' | sort -u | wc -l | tr -d ' ')
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n e-mail address(es)"; fail=1; }
  n=$(grep -ciE "co-author""ed-by|generated with \[?claude" <<<"$text" || true)
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n attribution line(s)"; fail=1; }
  n=$(grep -ciE "shipping""[_ -]?port" <<<"$text" || true)
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n shared-folder line(s)"; fail=1; }
  n=0
  for own in "$HOSTNAME_LOCAL" "$COMPUTER_NAME"; do
    [ ${#own} -ge 4 ] && n=$((n + $(grep -ciF -- "$own" <<<"$text" || true)))
  done
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n line(s) that point at a particular person's computers"; fail=1; }
  n=$(grep -E "Hel""ios|[Oo]wn""er|[Rr]ul""ing|\bP[0-9]+-[A-Z]*[0-9]+\b|Ta""sk [0-9]|Pl""an [0-9]|[Ff]inal rev""iew|Book""keeper|Archi""vist|Deep Th""ought|Work""bench|doct""rine|M3 A""ir|M1 iM""ac|\bS""am'?s?\b|maint""ainer|\(P[0-9]+[ )]|\bP[0-9]+: |\([FIRTC][0-9]{1,2}\)|, [FIRTC][0-9]{1,2}\)|(//|\*|#) [FIRTC][0-9]{1,2}: |\bMin""or M[0-9]|[Ff]ix rou""nd|[Rr]e-?rev""iew [0-9FQm]|rev""iew [mM][0-9]|[Rr]ev""iew Foc""us|\(ru""ns/20|(tes""ted|pro""bed|meas""ured) 20[0-9]{2}-" <<<"$text" \
    | grep -cvE "House of Hel""ios|House-of-Hel""ios|househel""ios|house\.hel""ios|HouseOfHel""ios" || true)
  case "$label" in *.png|*.jpg|*.icns|*.woff2|*.ttf|*.tiff) n=0;; esac
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n line(s) with a name, a decision note or a plan tag"; fail=1; }
  n=$(grep -cE '(github_pat|gh[pousr])_[A-Za-z0-9_]{20,}' <<<"$text" || true)
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n GitHub token(s)"; fail=1; }
  n=$(grep -oE '\b([0-9]{1,3}\.){3}[0-9]{1,3}\b' <<<"$text" | grep -vE '^(127\.|0\.|10\.|192\.168\.|172\.(1[6-9]|2[0-9]|3[01])\.|255\.)' \
    | grep -vE '^(192\.0\.2\.|198\.51\.100\.|203\.0\.113\.)|^1\.2\.3\.4$|^205\.172\.58\.170$' | sort -u | wc -l | tr -d ' ')
  [[ "$label" == *.svg ]] && n=0
  [ "$n" -gt 0 ] && { echo "FOUND: $label: $n public IPv4 address(es)"; fail=1; }
  return 0
}
while IFS= read -r -d '' f; do
  case "$f" in *.png|*.jpg|*.icns|*.woff2|*.ttf|*.tiff) continue;; esac
  if ! text="$(git show "$REF:$f")"; then echo "FOUND: $f: could not be read"; fail=1; continue; fi
  grep -qI . <<<"$text" || continue
  report "$f" "$text"
done < <(git ls-tree -r -z --name-only "$REF")
report "git history of $REF" "$(git log "$REF" -p --no-color -- . ':(exclude)*.svg')"
report "git history of $REF *.svg" "$(git log "$REF" -p --no-color -- '*.svg')"
report "commit authors" "$(git log "$REF" --format='%an <%ae> %cn <%ce>')"
[ $fail -eq 0 ] && echo "publish check: PASS ($REF: every file + its whole history)"
exit $fail
