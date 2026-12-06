#!/usr/bin/env bash
#
# Install the pinned Rust toolchain on a macOS or Linux runner.
#
# The Linux CI image already provides Rust; this is for the macOS runners,
# which use GitLab-provided VM images instead of our container.
set -euo pipefail

cargo_home="${CARGO_HOME:-$HOME/.cargo}"

if ! command -v rustup >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs \
        | sh -s -- -y --profile minimal --default-toolchain none
fi

export PATH="$cargo_home/bin:$PATH"

if [ -f "$cargo_home/env" ]; then
    # shellcheck disable=SC1090
    source "$cargo_home/env"
fi

cd "$(dirname "${BASH_SOURCE[0]}")/.."

rustup toolchain install --profile minimal
rustup component add rustfmt clippy
rustup default 1.100.1

if ! command -v sccache >/dev/null 2>&1; then
    if command -v brew >/dev/null 2>&1; then
        eval "$(brew shellenv)"
        brew install sccache || true
    fi
fi

if ! command -v sccache >/dev/null 2>&1; then
    echo "sccache is unavailable; continuing without it" >&2
    unset RUSTC_WRAPPER
fi

rustc --version
cargo --version
if command -v sccache >/dev/null 2>&1; then
    sccache --version
fi
