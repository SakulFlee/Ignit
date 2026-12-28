#!/usr/bin/env bash
#
# Build the workspace for one desktop release target.
#
# Usage: .ci/release/build-desktop.sh <rust-target> [jobs]
#
# The library crates build with the requested parallelism, but the binaries
# (the CLI and every example) build one at a time. Several fat-LTO codegen
# units at once exceed the runner's memory budget and rustc is OOM-killed,
# which is why a plain `cargo build -j 4` fails on the aarch64 runner.
set -euo pipefail

target="${1:?usage: build-desktop.sh <rust-target> [jobs]}"
jobs="${2:-4}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

binaries=(
    ignit-cli
    ignit-launcher
    template_minimal_3d
    template_minimal_2d
    template_all_in_one
    template_ui
    ignit_editor_demo
)

excludes=()
for package in "${binaries[@]}"; do
    excludes+=(--exclude "$package")
done

cargo build --release --target "$target" --workspace "${excludes[@]}" -j "$jobs"

for package in "${binaries[@]}"; do
    echo "Building $package for $target"
    cargo build --release --target "$target" -p "$package" -j 1
done
