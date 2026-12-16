#!/bin/bash
# Regression tests for scripts/update_homebrew_sha.sh (#1255, #1284): the desktop cask and
# the app tarball inside the formula move with it, a missing DMG checksum or a malformed cask stops the run, and both ways of
# finding the tap update the cask. Runs in throwaway git repos, never pushes.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPT="$ROOT/scripts/update_homebrew_sha.sh"
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1
export GIT_AUTHOR_NAME=test GIT_AUTHOR_EMAIL=test@example.com
export GIT_COMMITTER_NAME=test GIT_COMMITTER_EMAIL=test@example.com
export NO_PUSH=1

V=9.9.9
DMG_SHA=dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd
APP_SHA=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
ARM_SHA=bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb
FAIL=0
fail() { echo "FAIL: $1"; FAIL=1; }

# $1: dir. Lays out <dir>/omni (repo with contexere.rb) and <dir>/homebrew-tap.
setup() {
    local d="$1"
    mkdir -p "$d/omni" "$d/homebrew-tap/Formula" "$d/homebrew-tap/Casks"
    cp "$ROOT/contexere.rb" "$d/omni/contexere.rb"
    cp "$ROOT/contexere.rb" "$d/homebrew-tap/Formula/contexere.rb"
    printf 'cask "contexere-desktop" do\n  version "0.0.1"\n  sha256 "%064d"\nend\n' 0 \
        > "$d/homebrew-tap/Casks/contexere-desktop.rb"
    for r in omni homebrew-tap; do
        git -C "$d/$r" init -q -b main && git -C "$d/$r" add -A && git -C "$d/$r" commit -qm init
    done
    {
        echo "$ARM_SHA  contexere-v$V-aarch64-apple-darwin.tar.gz"
        for t in x86_64-apple-darwin aarch64-unknown-linux-musl x86_64-unknown-linux-musl; do
            printf '%064d  contexere-v%s-%s.tar.gz\n' 1 "$V" "$t"
        done
        echo "$DMG_SHA  contexere-desktop-v$V-aarch64-apple-darwin.dmg"
        echo "$APP_SHA  contexere-desktop-v$V-aarch64-apple-darwin.app.tar.gz"
    } > "$d/SHA256SUMS"
}

# $1: dir, rest: env assignments. Prints rc.
run() {
    local d="$1"; shift
    # An exported TAP_ROOT would point the run at a real tap, so drop it.
    (cd "$d/omni" && env -u TAP_ROOT SUMS_FILE="$d/SHA256SUMS" "$@" bash "$SCRIPT" "v$V" > "$d/out.log" 2>&1)
    echo $?
}

check_updated() {
    local d="$1" label="$2" cask="$1/homebrew-tap/Casks/contexere-desktop.rb"
    grep -q "^  version \"$V\"" "$cask" || fail "$label: cask version not set"
    grep -q "^  sha256 \"$DMG_SHA\"" "$cask" || fail "$label: cask sha256 not set"
    local f="$d/homebrew-tap/Formula/contexere.rb"
    grep -q "version \"$V\"" "$f" || fail "$label: formula version not set"
    # The app url names aarch64-apple-darwin too, so each line must keep its own checksum (#1284).
    grep -A1 "contexere-v#{version}-aarch64-apple-darwin.tar.gz" "$f" | grep -q "sha256 \"$ARM_SHA\"" \
        || fail "$label: CLI arm64 sha256 not set"
    grep -A1 "download/v$V/contexere-desktop-v$V-aarch64-apple-darwin.app.tar.gz" "$f" | grep -q "sha256 \"$APP_SHA\"" \
        || fail "$label: desktop app url or sha256 not set"
    [ "$(git -C "$d/homebrew-tap" log --format=%s -1)" = "update contexere to v$V" ] || fail "$label: no tap commit"
    git -C "$d/homebrew-tap" show --name-only --format= HEAD | grep -qx Casks/contexere-desktop.rb \
        || fail "$label: cask not in the tap commit"
}

T=$(mktemp -d)
trap 'rm -rf "$T"' EXIT

# 1. Tap beside the repo (../homebrew-tap): formula and cask in one commit.
setup "$T/a"
[ "$(run "$T/a")" = 0 ] || { fail "sibling tap: script failed"; cat "$T/a/out.log"; }
check_updated "$T/a" "sibling tap"

# 2. No sibling tap: brew --repository fajarhide/tap names it.
setup "$T/b"
mv "$T/b/homebrew-tap" "$T/b/brewtap"
mkdir -p "$T/b/bin"
printf '#!/bin/sh\n[ "$1 $2" = "--repository fajarhide/tap" ] && echo "%s"\n' "$T/b/brewtap" > "$T/b/bin/brew"
chmod +x "$T/b/bin/brew"
[ "$(run "$T/b" PATH="$T/b/bin:$PATH")" = 0 ] || { fail "brew tap: script failed"; cat "$T/b/out.log"; }
mv "$T/b/brewtap" "$T/b/homebrew-tap"
check_updated "$T/b" "brew tap"

# 3. No DMG checksum: the run stops before touching either repo.
setup "$T/c"
sed -i.bak '/\.dmg$/d' "$T/c/SHA256SUMS"
[ "$(run "$T/c")" != 0 ] || fail "missing dmg: script succeeded"
grep -q 'version "0.0.1"' "$T/c/homebrew-tap/Casks/contexere-desktop.rb" || fail "missing dmg: cask changed"
[ "$(git -C "$T/c/homebrew-tap" rev-list --count HEAD)" = 1 ] || fail "missing dmg: tap committed"

# 4. Cask without a sha256 line: the run fails and nothing is committed to the tap.
setup "$T/d"
sed -i.bak '/sha256/d' "$T/d/homebrew-tap/Casks/contexere-desktop.rb"
git -C "$T/d/homebrew-tap" commit -qam "drop sha"
[ "$(run "$T/d")" != 0 ] || fail "bad cask: script succeeded"
[ "$(git -C "$T/d/homebrew-tap" log --format=%s -1)" = "drop sha" ] || fail "bad cask: tap committed"

# 5. No app tarball checksum: the run stops before touching either repo.
setup "$T/e"
sed -i.bak '/\.app\.tar\.gz$/d' "$T/e/SHA256SUMS"
[ "$(run "$T/e")" != 0 ] || fail "missing app tarball: script succeeded"
[ "$(git -C "$T/e/homebrew-tap" rev-list --count HEAD)" = 1 ] || fail "missing app tarball: tap committed"

# 6. A prerelease, then the stable release: the app url follows each one whole (#1285).
setup "$T/f"
for v in 9.9.9-rc.1 9.9.9-rc.1 9.9.9; do
    sed "s/v$V-/v$v-/" "$T/f/SHA256SUMS" > "$T/f/SUMS.$v"
    (cd "$T/f/omni" && env -u TAP_ROOT SUMS_FILE="$T/f/SUMS.$v" bash "$SCRIPT" "v$v" > "$T/f/out.log" 2>&1) \
        || { fail "prerelease $v: script failed"; cat "$T/f/out.log"; }
    want="url \"https://github.com/fajarhide/contexere/releases/download/v$v/contexere-desktop-v$v-aarch64-apple-darwin.app.tar.gz\""
    grep -qF "$want" "$T/f/homebrew-tap/Formula/contexere.rb" || fail "prerelease $v: app url is not $want"
done

[ "$FAIL" = 0 ] && echo "release_sha_test: all passed"
exit "$FAIL"
