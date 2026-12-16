#!/bin/bash
# update_homebrew_sha.sh — Update SHA-256 values in contexere.rb after a GitHub Release
# Usage: ./scripts/update_homebrew_sha.sh [v0.5.0]
#
# If no version is given, reads it from Cargo.toml.

set -euo pipefail

VERSION="${1:-}"
if [ -z "$VERSION" ]; then
    VERSION="v$(grep '^version' Cargo.toml | head -1 | sed 's/version = "//;s/"//')"
fi

# Strip leading 'v' for consistency, then re-add
VERSION="${VERSION#v}"
BASE_URL="https://github.com/fajarhide/contexere/releases/download/v${VERSION}"

SHA256SUMS_URL="${BASE_URL}/SHA256SUMS"
TMP_SUMS=$(mktemp)

# Test hooks (tests/release_sha_test.sh): SUMS_FILE reads checksums from a local file,
# TAP_ROOT names the tap checkout, NO_PUSH=1 commits without pushing.
if [ -n "${SUMS_FILE:-}" ]; then
    cp "$SUMS_FILE" "$TMP_SUMS"
elif echo "Fetching SHA256SUMS from ${SHA256SUMS_URL}..." && ! curl -fsSL "$SHA256SUMS_URL" -o "$TMP_SUMS" 2>/dev/null; then
    echo "ERROR: Could not fetch SHA256SUMS from GitHub Release" >&2
    echo "URL: $SHA256SUMS_URL" >&2
    rm -f "$TMP_SUMS"
    exit 1
fi

fetch_sha() {
    local target="$1"
    local sha
    sha=$(grep "contexere-v${VERSION}-${target}.tar.gz" "$TMP_SUMS" | awk '{print $1}')
    if [ -z "$sha" ]; then
        echo "ERROR: Could not find SHA for ${target} in SHA256SUMS" >&2
        return 1
    fi
    echo "$sha"
}

SHA_AARCH64_MACOS=$(fetch_sha "aarch64-apple-darwin")
SHA_X86_MACOS=$(fetch_sha "x86_64-apple-darwin")
SHA_AARCH64_LINUX=$(fetch_sha "aarch64-unknown-linux-musl")
SHA_X86_LINUX=$(fetch_sha "x86_64-unknown-linux-musl")
# The desktop cask moves with the formula, or brew upgrade leaves the app on the old
# release (#1255).
DMG="contexere-desktop-v${VERSION}-aarch64-apple-darwin.dmg"
sum_of() { awk -v f="$1" '$2 == f || $2 == "*" f { print $1 }' "$TMP_SUMS"; }
SHA_DESKTOP=$(sum_of "$DMG")
if [ -z "$SHA_DESKTOP" ]; then
    echo "ERROR: Could not find SHA for ${DMG} in SHA256SUMS" >&2
    exit 1
fi
# The formula installs the app beside the CLI on Apple silicon (#1284).
APP_TGZ="contexere-desktop-v${VERSION}-aarch64-apple-darwin.app.tar.gz"
SHA_APP=$(sum_of "$APP_TGZ")
if [ -z "$SHA_APP" ]; then
    echo "ERROR: Could not find SHA for ${APP_TGZ} in SHA256SUMS" >&2
    exit 1
fi

rm -f "$TMP_SUMS"

# Sets the cask's version and sha256 in place; fails if either line is missing.
update_cask() {
    local cask="$1"
    grep -q '^  version "' "$cask" && grep -q '^  sha256 "' "$cask" || {
        echo "ERROR: ${cask} has no version or sha256 line" >&2
        return 1
    }
    sed -i.bak -e "s/^  version \".*\"/  version \"${VERSION}\"/" \
        -e "s/^  sha256 \".*\"/  sha256 \"${SHA_DESKTOP}\"/" "$cask"
    rm -f "$cask.bak"
}

echo "Updating contexere.rb..."

# Use awk to find the url line and replace the sha256 line immediately following it
# The desktop url is matched first: it also names aarch64-apple-darwin. It is rewritten
# whole, since a resource cannot read the formula's version and a prerelease suffix
# (0.9.5-rc.1) must not survive into the next stable url.
awk -v mac_arm="$SHA_AARCH64_MACOS" \
    -v mac_intel="$SHA_X86_MACOS" \
    -v lin_arm="$SHA_AARCH64_LINUX" \
    -v lin_intel="$SHA_X86_LINUX" \
    -v app="$SHA_APP" \
    -v app_url="${BASE_URL}/${APP_TGZ}" \
    '
    /contexere-desktop-v.*\.app\.tar\.gz/ { match($0, /^ */); print substr($0, 1, RLENGTH) "url \"" app_url "\""; getline; sub(/sha256 ".*"/, "sha256 \"" app "\""); print; next }
    /aarch64-apple-darwin/ { print; getline; sub(/sha256 ".*"/, "sha256 \"" mac_arm "\""); print; next }
    /x86_64-apple-darwin/ { print; getline; sub(/sha256 ".*"/, "sha256 \"" mac_intel "\""); print; next }
    /aarch64-unknown-linux-musl/ { print; getline; sub(/sha256 ".*"/, "sha256 \"" lin_arm "\""); print; next }
    /x86_64-unknown-linux-musl/ { print; getline; sub(/sha256 ".*"/, "sha256 \"" lin_intel "\""); print; next }
    { print }
    ' contexere.rb > contexere.rb.tmp && mv contexere.rb.tmp contexere.rb

# Also update the version line if it differs
CURRENT_VERSION=$(grep '  version ' contexere.rb | sed 's/.*"\(.*\)".*/\1/')
if [ "$CURRENT_VERSION" != "$VERSION" ]; then
    sed -i.bak "s/version \"${CURRENT_VERSION}\"/version \"${VERSION}\"/" contexere.rb
    rm -f contexere.rb.bak
    echo "  Version updated: ${CURRENT_VERSION} → ${VERSION}"
fi

echo ""
echo "✓ contexere.rb updated with real SHA-256 values"
echo "  AARCH64_MACOS: ${SHA_AARCH64_MACOS}"
echo "  X86_64_MACOS:  ${SHA_X86_MACOS}"
echo "  AARCH64_LINUX: ${SHA_AARCH64_LINUX}"
echo "  X86_64_LINUX:  ${SHA_X86_LINUX}"
echo "  DESKTOP_DMG:   ${SHA_DESKTOP}"
echo "  DESKTOP_APP:   ${SHA_APP}"
echo ""

# ─────────────────────────────────────────────────────────
# Sync with Homebrew Tap: formula and desktop cask in one commit
# ─────────────────────────────────────────────────────────
push() { [ "${NO_PUSH:-}" = 1 ] || git push origin main; }

if [ -z "${TAP_ROOT:-}" ]; then
    if [ -d ../homebrew-tap/Formula ]; then
        TAP_ROOT=../homebrew-tap
    else
        TAP_ROOT=$(brew --repository fajarhide/tap 2>/dev/null || echo "")
    fi
fi

if [ -n "$TAP_ROOT" ] && [ -d "$TAP_ROOT/Formula" ]; then
    echo "🔄 Syncing with Homebrew Tap at $TAP_ROOT..."
    cp contexere.rb "$TAP_ROOT/Formula/contexere.rb"
    # The rename lands in the same commit as the new version, so the tap never serves
    # a renamed formula that points at the old release (#876). Safe to repeat.
    (
        cd "$TAP_ROOT"
        git rm -q --ignore-unmatch Formula/omni.rb Aliases/contexere
        printf '{\n  "omni": "contexere"\n}\n' > formula_renames.json
        update_cask Casks/contexere-desktop.rb
        git add Formula/contexere.rb formula_renames.json Casks/contexere-desktop.rb
        git diff --cached --quiet || git commit -m "update contexere to v$VERSION"
        push
    )
    echo "✅ Tap updated!"
else
    echo "⚠️  Homebrew tap not found at ../homebrew-tap or via brew --repository fajarhide/tap."
    echo "Please update Formula/contexere.rb and Casks/contexere-desktop.rb by hand."
fi

# Final Sync for local contexere.rb
echo "📦 Committing updated contexere.rb to local repository..."
git add contexere.rb
git commit -m "chore: update formula SHA-256 for v$VERSION" || echo "No changes to commit in local repo"
push

echo "🎉 Contexere v$VERSION formula update complete!"
