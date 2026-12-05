#!/usr/bin/env bash
#
# Cross-compile a Windows ARM64 release with cargo-xwin (MSVC toolchain).
#
# Usage: .ci/release/build-windows-aarch64.sh <version>
set -euo pipefail

version="${1:?usage: build-windows-aarch64.sh <version>}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"

export XWIN_CACHE_DIR="${XWIN_CACHE_DIR:-$root/.xwin-cache}"
export RUSTFLAGS="${RUSTFLAGS:-} -C target-feature=+crt-static"

rustup target add aarch64-pc-windows-msvc

cargo xwin build --release --target aarch64-pc-windows-msvc -j 4
bash .ci/release/stage-desktop.sh aarch64-pc-windows-msvc "$version"
