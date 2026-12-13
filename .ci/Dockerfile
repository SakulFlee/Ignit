FROM docker.io/library/rust:1.100.1-slim-bookworm

# Lean image for merge-request lint and tests. Cross-compilation libraries and
# the JDK live in .ci/Dockerfile.release so the frequent jobs pull less.
RUN apt-get update \
 && apt-get install -y --no-install-recommends \
      pkg-config gcc build-essential \
      libudev-dev libwayland-dev libxkbcommon-dev libvulkan-dev libasound2-dev \
      zip unzip git curl ca-certificates rsync jq zstd nodejs ripgrep \
 && rm -rf /var/lib/apt/lists/*

RUN cargo install cargo-binstall --locked \
 && cargo binstall --no-confirm sccache cargo-nextest cargo-xwin \
 && rm -rf /usr/local/cargo/registry /usr/local/cargo/git

RUN rustup component add --toolchain 1.100.1 rustfmt clippy

ENV PATH=/usr/local/cargo/bin:$PATH
