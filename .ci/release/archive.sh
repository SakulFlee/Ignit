#!/usr/bin/env bash
#
# Turn the staged dist/<target> directories into release archives.
#
# Usage: .ci/release/archive.sh <version>
#
# Reads every dist/<rust-target>/ directory and writes
# release/ignit-examples-<version>-<target>.tar.gz (Unix) or .zip (Windows)
# plus the per-target CLI and launcher binaries. The release job adds the APKs and checksums.
set -euo pipefail

version="${1:?usage: archive.sh <version>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
release="$root/release"

rm -rf "$release"
mkdir -p "$release"

shopt -s nullglob
targets=("$root"/dist/*/)
shopt -u nullglob

if [ ${#targets[@]} -eq 0 ]; then
    echo "No staged desktop targets under $root/dist" >&2
    exit 1
fi

for dir in "${targets[@]}"; do
    target="$(basename "$dir")"
    archive="ignit-examples-$version-$target"

    cli="$dir/ignit-cli"
    extension=""
    if [ -f "$cli.exe" ]; then
        cli="$cli.exe"
        extension=".exe"
    fi

    if [ ! -f "$cli" ]; then
        echo "Missing CLI binary in $dir" >&2
        exit 1
    fi

    cp "$cli" "$release/ignit-cli-$version-$target$extension"

    launcher="$dir/ignit-launcher"
    if [ -f "$launcher.exe" ]; then
        launcher="$launcher.exe"
        extension=".exe"
    else
        extension=""
    fi
    if [ ! -f "$launcher" ]; then
        echo "Missing launcher binary in $dir" >&2
        exit 1
    fi
    cp "$launcher" "$release/ignit-launcher-$version-$target$extension"

    work="$root/dist/.archive-$target"
    rm -rf "$work"
    mkdir -p "$work"
    cp -a "$dir/." "$work/$archive"

    if [[ "$target" == *windows* ]]; then
        (cd "$work" && zip -qr "$release/$archive.zip" "$archive")
    else
        (cd "$work" && tar -czf "$release/$archive.tar.gz" "$archive")
    fi

    rm -rf "$work"
done

cp "$root/LICENSE" "$release/LICENSE"

# Release notes from the commit range since the previous tag.
git fetch --tags --quiet origin 2>/dev/null || true
bash "$root/.ci/release/release-notes.sh" "$root/release-notes.md"

echo "Archived ${#targets[@]} desktop target(s) into $release"
