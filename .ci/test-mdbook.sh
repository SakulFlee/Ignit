#!/usr/bin/env bash
set -euo pipefail

# Compile every Rust example in the mdbook. mdbook hands examples to rustdoc,
# which needs the engine and its dependencies on its crate search path. Build
# one feature set into a dedicated target directory and flatten the resulting
# libraries so rustdoc can resolve them without duplicate feature builds.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
TARGET_DIR="${IGNIT_MDBOOK_TARGET_DIR:-$ROOT/.cache/mdbook-test-target}"
DEPS_DIR="${IGNIT_MDBOOK_DEPS_DIR:-$ROOT/.cache/mdbook-test-deps}"

cd "$ROOT"
cargo build --target-dir "$TARGET_DIR" -p ignit --features physics2d,physics3d

rm -rf "$DEPS_DIR"
mkdir -p "$DEPS_DIR"
find "$TARGET_DIR/debug" \( -name '*.rlib' -o -name '*.so' \) -type f \
    -exec ln -sf {} "$DEPS_DIR/" \;

# mdbook runs rustdoc from a temporary directory, where rustup would pick the
# default toolchain instead of this repository's pinned one.
TOOLCHAIN_BIN="$(rustc --print sysroot)/bin"
export PATH="$TOOLCHAIN_BIN:$ROOT/.cache/docs-tools:$PATH"

"$ROOT/.ci/run-mdbook.sh" test -L "$DEPS_DIR" "$ROOT"
