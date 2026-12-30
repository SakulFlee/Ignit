#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

# This is a generator check, not a packaged binary; skip debug info and LTO and
# cap parallelism so the shared template runner does not OOM.
CARGO_PROFILE_DEV_DEBUG=0 \
CARGO_PROFILE_DEV_LTO=false \
CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-2}" \
cargo run -q -p template_all_in_one --example generate_marble -- --check
