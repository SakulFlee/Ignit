#!/usr/bin/env bash
#
# Build the universal Android APKs for the three app templates.
#
# Usage: .ci/release/build-android.sh <version>
#
# Expects target/release/ignit to exist and a JDK 17+ on PATH.
set -euo pipefail

version="${1:?usage: build-android.sh <version>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

if command -v java >/dev/null 2>&1; then
    # shellcheck disable=SC2046
    export JAVA_HOME="$(dirname "$(dirname "$(readlink -f "$(command -v java)")")")"
    export PATH="$JAVA_HOME/bin:$PATH"
fi

if [ -z "${JAVA_HOME:-}" ] || [ ! -x "$JAVA_HOME/bin/java" ]; then
    echo "A JDK is required to build Android APKs" >&2
    exit 1
fi

java_major="$("$JAVA_HOME/bin/java" -version 2>&1 | sed -n 's/.*"\([0-9][0-9]*\).*/\1/p' | head -n1)"
if [ "${java_major:-0}" -lt 17 ]; then
    echo "JDK 17 or newer is required; found ${java_major:-unknown}" >&2
    exit 1
fi

cli="$root/target/release/ignit"
if [ ! -x "$cli" ]; then
    echo "Missing CLI binary: $cli" >&2
    exit 1
fi

mkdir -p "$root/dist"
work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT

for template in minimal-3d all-in-one minimal-2d; do
    case "$template" in
        all-in-one) suffix="allinone" ;;
        minimal-2d) suffix="minimal2d" ;;
        minimal-3d) suffix="minimal3d" ;;
        *) suffix="$template" ;;
    esac

    project="$work/$template"
    "$cli" init "release-$template" \
        --yes \
        --template "$template" \
        --project-path "$project" \
        --engine-path "$root" \
        --package "de.sakulflee.ignit.$suffix"

    # A universal APK with the phone, 32-bit ARM, and emulator ABIs.
    sed -i 's/^targets = .*/targets = ["arm64-v8a", "armeabi-v7a", "x86_64"]/' "$project/Ignit.toml"

    (
        cd "$project"
        CARGO_TARGET_DIR="$root/target/android-templates" "$cli" build android --release
    )

    apk="$(find "$project/Android/app/build/outputs/apk/release" -name '*.apk' | head -n1)"
    if [ -z "$apk" ]; then
        echo "No APK produced for template '$template'" >&2
        exit 1
    fi

    cp "$apk" "$root/dist/ignit-template-$template-$version-universal.apk"
done
