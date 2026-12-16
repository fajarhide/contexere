#!/bin/bash
# Tests for scripts/macos_already_passed.sh (#1283) against a stub `gh`, so no network.
# It may skip a macOS job only when every check agrees; anything else runs the job.
set -uo pipefail

command -v jq >/dev/null || { echo "macos gate test needs jq: brew install jq, or apt install jq"; exit 1; }

ROOT=$(cd "$(dirname "$0")/.." && pwd)
SCRIPT="$ROOT/scripts/macos_already_passed.sh"
BIN=$(mktemp -d)
trap 'rm -rf "$BIN"' EXIT

# The stub returns fake API JSON per path and runs the script's own --jq filter over
# it with real jq, so the filters are under test too. Like the API, it keeps only
# check runs named by `-f check_name=`.
cat > "$BIN/gh" <<'EOF'
#!/bin/bash
[ "${STUB_FAIL:-}" = 1 ] && exit 1
filter=. name= path=
while [ $# -gt 0 ]; do
    case "$1" in
        --jq) filter="$2"; shift ;;
        -f) name="${2#check_name=}"; shift ;;
        repos/*) path="$1" ;;
    esac
    shift
done
case "$path" in
    */pulls) json="$STUB_PULLS" ;;
    */git/commits/"$GITHUB_SHA") json="{\"tree\":{\"sha\":\"$STUB_TREE\"}}" ;;
    */git/commits/*) json="{\"tree\":{\"sha\":\"$STUB_HEAD_TREE\"}}" ;;
    */check-runs) json=$(jq -c --arg n "$name" '{check_runs: [.[] | select(.name == $n)]}' <<<"$STUB_RUNS") ;;
    *) exit 1 ;;
esac
jq -r "$filter" <<<"$json"
EOF
chmod +x "$BIN/gh"
export PATH="$BIN:$PATH" GH_TOKEN=x GITHUB_REPOSITORY=o/r GITHUB_SHA=merge1

CHECK='cargo test (macos-latest)'
MERGED='[{"merged_at":"2026-12-16T00:00:00Z","head":{"sha":"head1"}}]'
PASSED="[{\"name\":\"$CHECK\",\"conclusion\":\"success\"}]"

FAIL=0
# $1 label, $2 expected exit code, rest: env overrides for the stub
case_() {
    local label="$1" want="$2"; shift 2
    env STUB_PULLS="$MERGED" STUB_TREE=t1 STUB_HEAD_TREE=t1 STUB_RUNS="$PASSED" "$@" \
        bash "$SCRIPT" "$CHECK" >/dev/null
    local got=$?
    [ "$got" = "$want" ] || { echo "FAIL: $label (exit $got, want $want)"; FAIL=1; }
}

case_ "same tree, check passed: skip" 0
case_ "no PR: run" 1 STUB_PULLS='[]'
case_ "PR not merged: run" 1 STUB_PULLS='[{"merged_at":null,"head":{"sha":"head1"}}]'
case_ "tree differs from PR head: run" 1 STUB_HEAD_TREE=t2
case_ "check failed: run" 1 STUB_RUNS="[{\"name\":\"$CHECK\",\"conclusion\":\"failure\"}]"
case_ "only another check passed: run" 1 STUB_RUNS='[{"name":"cargo test (windows-latest)","conclusion":"success"}]'
case_ "API error: run" 1 STUB_FAIL=1

[ "$FAIL" = 0 ] && echo "macos gate: all cases pass"
exit "$FAIL"
