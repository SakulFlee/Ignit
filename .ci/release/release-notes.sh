#!/usr/bin/env bash
#
# Write release notes for the current checkout.
#
# Usage: .ci/release/release-notes.sh <output> [range]
#
# Without an explicit range, the notes cover everything since the previous tag
# reachable from HEAD^. Both the GitLab release pipeline and the GitHub mirror
# workflow use this so their notes stay identical.
set -euo pipefail

output="${1:?usage: release-notes.sh <output> [range]}"
range="${2:-}"

if [ -z "$range" ]; then
    previous="$(git describe --tags --abbrev=0 HEAD^ 2>/dev/null || true)"
    range="HEAD"

    if [ -n "$previous" ]; then
        range="$previous..HEAD"
    fi
fi

{
    printf '## Changes\n\n'
    git log --pretty=format:'- %s (%h)' "$range"
    printf '\n'
} > "$output"
