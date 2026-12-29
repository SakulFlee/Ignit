#!/usr/bin/env bash
set -euo pipefail

# Run mdbook with binaries fetched on demand. CI images and developer machines
# do not need a global mdbook installation; set MDBOOK or install the tools on
# PATH to use another build.
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN_DIR="${IGNIT_DOCS_TOOLS:-$ROOT/.cache/docs-tools}"
MDBOOK_VERSION="${MDBOOK_VERSION:-0.5.4}"
MDBOOK_MERMAID_VERSION="${MDBOOK_MERMAID_VERSION:-0.17.1}"

case "$(uname -m)" in
    # Static musl builds run on both the lean RSS/library CI images regardless
    # of their glibc version. The GNU mdBook binary fails to start on older
    # bookworm-based runners with "required file not found".
    x86_64) ARCH="x86_64-unknown-linux-musl" ;;
    aarch64|arm64) ARCH="aarch64-unknown-linux-musl" ;;
    *)
        echo "No prebuilt mdbook for $(uname -m); install mdbook and mdbook-mermaid on PATH" >&2
        exit 1
        ;;
esac

mkdir -p "$BIN_DIR"

fetch() {
    local name="$1" url="$2"
    if ! command -v "$name" >/dev/null 2>&1 && [ ! -x "$BIN_DIR/$name" ]; then
        echo "Fetching $name..." >&2
        curl -sSfL "$url" | tar -xz -C "$BIN_DIR"
    fi
}

fetch mdbook \
    "https://github.com/rust-lang/mdBook/releases/download/v${MDBOOK_VERSION}/mdbook-v${MDBOOK_VERSION}-${ARCH}.tar.gz"
fetch mdbook-mermaid \
    "https://github.com/badboy/mdbook-mermaid/releases/download/v${MDBOOK_MERMAID_VERSION}/mdbook-mermaid-v${MDBOOK_MERMAID_VERSION}-${ARCH}.tar.gz"

export PATH="$BIN_DIR:$PATH"
cd "$ROOT"
exec mdbook "$@"
