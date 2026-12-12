#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")/.."

REPO="House-of-Helios/xmrange"
PRIVATE=(_Plans _Research _Workflows _Archive _Past _Reports _Inbox data THESIS.md CLAUDE.md tools/make-dev-app.sh .mcp.json)
while IFS= read -r p; do PRIVATE+=("$p"); done < <(git ls-tree --name-only HEAD | grep '^_' || true)

[ -z "$(git status --porcelain)" ] || { echo "❌ uncommitted changes — commit first"; exit 1; }
git remote get-url origin >/dev/null 2>&1 || git remote add origin "https://github.com/$REPO.git"

INDEX=$(mktemp); trap 'rm -f "$INDEX"' EXIT
export GIT_INDEX_FILE="$INDEX"
git read-tree HEAD
for p in "${PRIVATE[@]}"; do git rm -r -q --cached --ignore-unmatch -- "$p"; done
TREE=$(git write-tree)
unset GIT_INDEX_FILE

PARENT=$(git rev-parse -q --verify refs/heads/public || true)
if [ -n "$PARENT" ] && [ "$(git rev-parse "$PARENT^{tree}")" = "$TREE" ]; then
  echo "🐙 nothing new for GitHub"
  COMMIT="$PARENT"
else
  MSG="${1:-$(git log -1 --format=%s)}"
  COMMIT=$(GIT_AUTHOR_NAME="House of Helios" GIT_AUTHOR_EMAIL="" GIT_COMMITTER_NAME="House of Helios" GIT_COMMITTER_EMAIL="" \
    git commit-tree "$TREE" ${PARENT:+-p "$PARENT"} -m "$MSG")
fi

for p in "${PRIVATE[@]}"; do
  if git ls-tree -r --name-only "$COMMIT" | grep -q -e "^$p\$" -e "^$p/"; then echo "❌ $p is in the public tree"; exit 1; fi
done
tools/check-publish.sh "$COMMIT" || { echo "❌ privacy check failed — public not moved, nothing pushed"; exit 1; }
if [ "$COMMIT" != "$PARENT" ]; then
  git update-ref refs/heads/public "$COMMIT" ${PARENT:+"$PARENT"}
  echo "🐙 public ← $(git rev-parse --short "$COMMIT") ($MSG)"
fi

git push -q origin public:main
echo "✅ https://github.com/$REPO"
