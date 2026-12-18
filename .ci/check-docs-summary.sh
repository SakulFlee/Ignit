#!/usr/bin/env bash
set -euo pipefail

# Every Markdown page under docs/ must appear in docs/SUMMARY.md so it is
# reachable from the published book.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

status=0
while IFS= read -r -d '' page; do
    rel="${page#docs/}"
    [ "$rel" = "SUMMARY.md" ] && continue
    if ! grep -Fq "]($rel)" docs/SUMMARY.md; then
        echo "Not listed in docs/SUMMARY.md: docs/$rel" >&2
        status=1
    fi
done < <(find docs -name '*.md' -print0 | sort -z)

exit "$status"
