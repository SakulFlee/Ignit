# CI and environments

Ignit can be built and tested on a headless Linux runner, in NixOS, or inside a
container. Rendering examples need a GPU adapter or a software Vulkan driver at
runtime, but compilation, documentation, and most unit tests do not.

## Building in CI

A typical Linux check job needs the same system libraries as a desktop build:

- A C/C++ toolchain and `pkg-config` (`build-essential`, `gcc`, `pkg-config`).
- Wayland/X11 and input development packages (`libudev-dev`,
  `libwayland-dev`, `libxkbcommon-dev`).
- Vulkan headers (`libvulkan-dev`) for `wgpu`.
- ALSA headers (`libasound2-dev` on Debian/Ubuntu, `alsa-lib` on NixOS) when
  compiling the default `audio` feature.

A minimal feature-matrix and documentation check mirrors the repository's own
CI:

```shell
cargo check -p ignit --no-default-features
cargo check -p ignit --features physics2d
cargo check -p ignit --features physics3d
cargo check -p ignit --features "physics2d physics3d"
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

Unit tests cover ECS, layout, math, asset parsing, audio decoding, and physics
helpers without requiring a display. Tests that need a GPU adapter or audio
device should be gated or run on a machine with the relevant hardware or
software driver.

## Headless audio

The `audio` feature is enabled by default and links the platform audio device
layer. A missing output device is non-fatal at runtime: the backend reports
`AudioStatus::Unavailable` and audio commands become no-ops. For servers or
test runners where you do not want the backend compiled at all, use
`AudioModule::disabled()` or disable default features:

```toml
[dependencies]
ignit = { version = "1.9", default-features = false, features = [
    "gamepad_input",
    "gamepad_input_poll",
    "auto_request_redraw",
] }
```

## Reproducible environments

- [Nix and NixOS](nixos.md) — package and build with the repository flake and
  provide the runtime libraries on NixOS.
- [Containers](containers.md) — use the published `ignit-cli` container instead
  of installing the CLI locally, or build from the repository `Containerfile`.
- [Distrobox](distrobox.md) — create an integrated development environment from
  the `ignit-cli` image with the repository `distrobox.ini` manifest.

## Related

- [Platforms](../getting-started/platforms.md)
- [Feature flags](../reference/feature-flags.md)
- [Installation](../getting-started/installation.md)
