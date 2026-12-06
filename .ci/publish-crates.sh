#!/usr/bin/env bash
#
# Publish the workspace to crates.io.
#
# Usage:
#   .ci/publish-crates.sh              # dry run: package and verify every crate
#   DRY_RUN=0 .ci/publish-crates.sh    # publish (tag pipelines only)
#
# Environment:
#   DRY_RUN              1 (default) to package and verify, 0 to publish
#   CRATES               optional space-separated list of crate names
#   CARGO_REGISTRY_TOKEN required when DRY_RUN=0
#   CI_COMMIT_TAG        required when DRY_RUN=0
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

DRY_RUN="${DRY_RUN:-1}"
CRATES="${CRATES:-}"
TAG="${CI_COMMIT_TAG:-}"
API_URL="https://crates.io/api/v1/crates"

fail() {
    echo "$*" >&2
    exit 1
}

version="$(cargo metadata --no-deps --format-version 1 \
    | jq -r '.packages[] | select(.name == "ignit") | .version')"

if [ "$DRY_RUN" = "0" ]; then
    [ -n "${CARGO_REGISTRY_TOKEN:-}" ] || fail "CARGO_REGISTRY_TOKEN is not configured"
    [ -n "$TAG" ] || fail "Refusing to publish: this job must run from a v* tag"

    tag_version="${TAG#v}"
    [ "$tag_version" != "$TAG" ] || fail "Refusing to publish: tag must start with v"
    [ "$tag_version" = "$version" ] \
        || fail "Refusing to publish: tag $TAG does not match workspace version $version"

    git fetch --tags --force --quiet origin
    exact="$(git describe --tags --exact-match 2>/dev/null || true)"
    [ "$exact" = "$TAG" ] || fail "Refusing to publish: checkout is not exactly at tag $TAG"
fi

echo "Workspace version: $version (dry run: $DRY_RUN)"

# Metadata and license checks. These catch problems that packaging alone does
# not, such as a missing license file in a published crate.
cargo metadata --no-deps --format-version 1 > /tmp/ignit-metadata.json

while IFS=$'\t' read -r name license manifest; do
    if [ -z "$license" ]; then
        fail "Missing license metadata for $name"
    fi

    directory="$(dirname "$manifest")"
    if ! compgen -G "$directory/LICENSE*" >/dev/null \
        && ! compgen -G "$directory/COPYING*" >/dev/null; then
        fail "No license file in $directory"
    fi

    echo "ok: $name ($license)"
done < <(jq -r --arg selected "$CRATES" '
    .packages[]
    | select(.publish != [])
    | select($selected == ""
        or (.name as $name
            | ($selected | split(" ") | index($name)) != null))
    | [.name, .license // "", .manifest_path]
    | @tsv
' /tmp/ignit-metadata.json)

if ! cargo package --list -p ignit_2d --allow-dirty \
    | grep -qE '^(LICENSE|LICENCE|COPYING|NOTICE)'; then
    fail "Cargo did not include a license file in ignit_2d"
fi

if [ "$DRY_RUN" = "1" ]; then
    # Cargo's workspace dry run builds every crate against a temporary local
    # registry, so a version bump does not need the sibling crates to exist on
    # crates.io yet. A stale overlay from an interrupted run breaks it.
    rm -rf target/package

    if [ -n "$CRATES" ]; then
        args=()
        for crate in $CRATES; do
            args+=(-p "$crate")
        done
        cargo publish "${args[@]}" --dry-run --locked
    else
        cargo publish --workspace --dry-run --locked
    fi

    echo "Crates.io dry run succeeded."
    exit 0
fi

# Publish in dependency order. Skip versions that are already on crates.io so
# an interrupted or rate-limited run can be resumed by retrying the job.
while true; do
    cargo metadata --no-deps --format-version 1 > /tmp/ignit-metadata.json

    mapfile -t names < <(jq -r --arg selected "$CRATES" '
        .packages[]
        | select(.publish != [])
        | select($selected == ""
            or (.name as $name
                | ($selected | split(" ") | index($name)) != null))
        | .name
    ' /tmp/ignit-metadata.json)

    if [ ${#names[@]} -eq 0 ]; then
        fail "No matching publishable crates"
    fi

    args=()
    excludes=()
    pending=0

    if [ -z "$CRATES" ]; then
        args=(--workspace)
    fi

    for name in "${names[@]}"; do
        crate_version="$(jq -r --arg name "$name" \
            '.packages[] | select(.name == $name) | .version' \
            /tmp/ignit-metadata.json)"

        if curl -fsS -A "ignit-publish-workflow" \
            "${API_URL}/${name}/${crate_version}" \
            >/dev/null 2>&1; then
            if [ -z "$CRATES" ]; then
                excludes+=(--exclude "$name")
            fi
            continue
        fi

        pending=$((pending + 1))
        if [ -n "$CRATES" ]; then
            args+=(-p "$name")
        fi
    done

    if [ "$pending" -eq 0 ]; then
        echo "All selected crates are already published at this version."
        break
    fi

    echo "Publishing $pending crate(s)..."
    if output="$(cargo publish "${args[@]}" "${excludes[@]}" --locked --no-verify 2>&1)"; then
        printf '%s\n' "$output"
        echo "PUBLISH COMPLETE"
        break
    fi

    printf '%s\n' "$output"

    if printf '%s' "$output" | grep -q '429 Too Many Requests'; then
        when="$(printf '%s\n' "$output" \
            | sed -n 's/.*try again after \(.*\) GMT and see.*/\1 GMT/p' \
            | head -1)"
        target="$(date -u -d "$when" +%s 2>/dev/null || echo 0)"
        now="$(date -u +%s)"
        wait=$((target - now + 30))
        [ "$wait" -lt 60 ] && wait=60
        echo "Rate limited; waiting ${wait}s until $when"
        sleep "$wait"
        continue
    fi

    if printf '%s' "$output" | grep -Eq 'already (exists|uploaded)'; then
        echo "Registry changed during the run; retrying with a fresh published set."
        sleep 10
        continue
    fi

    echo "PUBLISH FAILED" >&2
    exit 1
done
