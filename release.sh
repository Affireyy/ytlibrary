#!/usr/bin/env bash
# Usage: bash release.sh --version 1.0.0 [--message "notes"] [--no-watch]
#
# Bumps the version in Cargo.toml, commits everything, tags vX.Y.Z and pushes.
# The tag triggers .github/workflows/release.yml, which builds the .dmg (macOS),
# .exe installer (Windows) and .AppImage (Linux) and publishes the GitHub release.
set -euo pipefail

VERSION=""
MESSAGE=""
WATCH=1

usage() { echo "Usage: bash release.sh --version X.Y.Z [--message \"commit message\"] [--no-watch]"; exit 1; }

while [[ $# -gt 0 ]]; do
  case "$1" in
    --version|-v) VERSION="${2:-}"; shift 2 ;;
    --message|-m) MESSAGE="${2:-}"; shift 2 ;;
    --no-watch)   WATCH=0; shift ;;
    -h|--help)    usage ;;
    *) echo "Unknown option: $1"; usage ;;
  esac
done

VERSION="${VERSION#v}"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+([-.][0-9A-Za-z.]+)?$ ]] || { echo "error: --version must look like 1.0.0"; usage; }
TAG="v$VERSION"

cd "$(dirname "$0")"
git rev-parse --is-inside-work-tree >/dev/null 2>&1 || { echo "error: not a git repository"; exit 1; }
git remote get-url origin >/dev/null 2>&1 || { echo "error: no 'origin' remote set"; exit 1; }
if git rev-parse -q --verify "refs/tags/$TAG" >/dev/null; then echo "error: tag $TAG already exists"; exit 1; fi

BRANCH="$(git symbolic-ref --short HEAD)"
echo "==> Releasing $TAG from branch '$BRANCH'"

# 1. bump version in Cargo.toml (first `version =` line, i.e. the [package] one)
perl -0pi -e 's/^version\s*=\s*"[^"]*"/version = "'"$VERSION"'"/m' Cargo.toml
cargo update --workspace --quiet 2>/dev/null || cargo check --quiet   # refresh Cargo.lock

# 2. commit
git add -A
if git diff --cached --quiet; then
  echo "==> Nothing to commit (version already $VERSION) - tagging current HEAD"
else
  git commit -q -m "${MESSAGE:-Release $TAG}"
fi

# 3. tag + push (the tag push starts the build workflow)
git tag -a "$TAG" -m "Release $TAG"
git push origin "$BRANCH"
git push origin "$TAG"

echo "==> Pushed $TAG. GitHub Actions is now building the .dmg, .exe and .AppImage."

# 4. optionally follow the build
if [[ $WATCH -eq 1 ]] && command -v gh >/dev/null 2>&1; then
  sleep 5
  RUN_ID="$(gh run list --workflow release.yml --branch "$TAG" --limit 1 --json databaseId --jq '.[0].databaseId' 2>/dev/null || true)"
  [[ -n "$RUN_ID" ]] && gh run watch "$RUN_ID" --exit-status || true
  gh release view "$TAG" --web >/dev/null 2>&1 || true
  gh release view "$TAG" 2>/dev/null | head -20 || true
else
  echo "    Follow it at: $(git remote get-url origin | sed -E 's#(git@github.com:|https://github.com/)##; s#\.git$##; s#^#https://github.com/#')/actions"
fi
