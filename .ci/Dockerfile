FROM docker.io/library/rust:1.100.1-bookworm

RUN dpkg --add-architecture arm64 \
 && apt-get update \
 && apt-get install -y --no-install-recommends \
      pkg-config gcc build-essential \
      libudev-dev libwayland-dev libxkbcommon-dev libvulkan-dev \
      mesa-vulkan-drivers libgl1-mesa-dri \
      libudev-dev:arm64 libwayland-dev:arm64 libxkbcommon-dev:arm64 libvulkan-dev:arm64 \
      libc6-dev:arm64 \
      gcc-aarch64-linux-gnu gcc-mingw-w64-x86-64 \
      clang lld llvm \
      zip unzip default-jdk-headless \
      git curl ca-certificates rsync jq zstd nodejs ripgrep \
 && rm -rf /var/lib/apt/lists/*

RUN cargo install cargo-binstall --locked \
 && cargo binstall --no-confirm sccache cargo-nextest cargo-xwin

# The cc crate resolves a symlinked clang-cl to clang and loses the cl driver
# mode. A wrapper keeps the MSVC-style flags working.
RUN printf '#!/bin/sh\nexec clang --driver-mode=cl "$@"\n' > /usr/local/bin/clang-cl \
 && chmod +x /usr/local/bin/clang-cl

COPY rust-toolchain.toml /tmp/rust-toolchain.toml
RUN cd /tmp \
 && rustup toolchain install \
 && rustup component add rustfmt clippy \
 && rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu x86_64-pc-windows-gnu aarch64-pc-windows-msvc

ENV PKG_CONFIG_ALLOW_CROSS=1 \
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
    CC_x86_64_pc_windows_gnu=x86_64-w64-mingw32-gcc \
    AR_x86_64_pc_windows_gnu=x86_64-w64-mingw32-ar \
    SCCACHE_DIR=/root/.cache/sccache \
    PATH=/usr/local/cargo/bin:$PATH
