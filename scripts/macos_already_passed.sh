#!/bin/bash
# Exit 0 when the pushed commit's tree is the tree of a merged PR head whose check
# named $1 succeeded, so the push to main can skip that macOS job (#1283). A release
# needed a macOS runner four times in a row and most of the wait was queueing.
# Any doubt, including an API error, exits 1 and the job runs.
# Needs GH_TOKEN, GITHUB_REPOSITORY and GITHUB_SHA.
set -uo pipefail

check="${1:?usage: macos_already_passed.sh <check name>}"
repo="$GITHUB_REPOSITORY"
sha="$GITHUB_SHA"

head=$(gh api "repos/$repo/commits/$sha/pulls" \
    --jq '[.[] | select(.merged_at != null)][0].head.sha // empty') || exit 1
[ -n "$head" ] || { echo "no merged PR for $sha"; exit 1; }

tree=$(gh api "repos/$repo/git/commits/$sha" --jq .tree.sha) || exit 1
head_tree=$(gh api "repos/$repo/git/commits/$head" --jq .tree.sha) || exit 1
[ "$tree" = "$head_tree" ] || { echo "tree differs from PR head $head"; exit 1; }

passed=$(gh api -X GET "repos/$repo/commits/$head/check-runs" -f check_name="$check" \
    --jq '[.check_runs[] | select(.conclusion == "success")] | length') || exit 1
[ "${passed:-0}" -gt 0 ] || { echo "'$check' did not pass on PR head $head"; exit 1; }

echo "'$check' passed on PR head $head with the same tree, skipping it"
