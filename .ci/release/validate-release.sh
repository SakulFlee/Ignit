#!/usr/bin/env bash
#
# Validate that a release tag matches the workspace version.
#
# Only runs for tag pipelines. Web pipelines use a free-form RELEASE_VERSION
# for dry runs and skip this check.
set -euo pipefail

tag="${CI_COMMIT_TAG:-}"

if [ -z "$tag" ]; then
    echo "No tag: web dry run, skipping version validation."
    exit 0
fi

version="$(cargo metadata --no-deps --format-version 1 \
    | jq -r '.packages[] | select(.name == "ignit") | .version')"

tag_version="${tag#v}"

if [ "$tag_version" = "$tag" ]; then
    echo "Release tag must start with v: $tag" >&2
    exit 1
fi

if [ "$tag_version" != "$version" ]; then
    echo "Release tag $tag does not match workspace version $version" >&2
    exit 1
fi

echo "Release tag $tag matches workspace version $version."
