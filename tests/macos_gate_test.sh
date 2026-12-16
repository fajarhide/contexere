#!/bin/bash
# Tests for scripts/macos_already_passed.sh (#1283) against a stub `gh`, so no network.
# It may skip a macOS job only when every check agrees; anything else runs the job.
set -uo pipefail

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPT="$ROOT/scripts/macos_already_passed.sh"
BIN=$(mktemp -d)
trap 'rm -rf "$BIN"' EXIT

# The stub answers each API path with what `gh --jq` would have printed.
cat > "$BIN/gh" <<'EOF'
#!/bin/bash
[ "${STUB_FAIL:-}" = 1 ] && exit 1
case "$*" in
    *"/pulls"*) echo "$STUB_HEAD" ;;
    *"git/commits/$GITHUB_SHA "*) echo "$STUB_TREE" ;;
    *"git/commits/"*) echo "$STUB_HEAD_TREE" ;;
    *"check-runs"*) echo "$STUB_PASSED" ;;
esac
EOF
chmod +x "$BIN/gh"
export PATH="$BIN:$PATH" GH_TOKEN=x GITHUB_REPOSITORY=o/r GITHUB_SHA=merge1

FAIL=0
# $1 label, $2 expected exit code, rest: env for the stub
case_() {
    local label="$1" want="$2"; shift 2
    env STUB_HEAD=head1 STUB_TREE=t1 STUB_HEAD_TREE=t1 STUB_PASSED=1 "$@" \
        bash "$SCRIPT" 'cargo test (macos-latest)' >/dev/null
    local got=$?
    [ "$got" = "$want" ] || { echo "FAIL: $label (exit $got, want $want)"; FAIL=1; }
}

case_ "same tree, check passed: skip" 0
case_ "no merged PR: run" 1 STUB_HEAD=
case_ "tree differs from PR head: run" 1 STUB_HEAD_TREE=t2
case_ "check did not pass: run" 1 STUB_PASSED=0
case_ "API error: run" 1 STUB_FAIL=1

[ "$FAIL" = 0 ] && echo "macos gate: all cases pass"
exit "$FAIL"
