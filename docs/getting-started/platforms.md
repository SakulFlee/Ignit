# Platforms

Ignit targets desktop first. Windows, Linux, and macOS are the primary targets;
Android and iOS have working build paths with some caveats. Web/WASM is not
currently supported.

## Desktop

| Platform | Status | Notes |
|----------|--------|-------|
| Windows | ✅ Full support | Vulkan or Direct3D 12 through `wgpu`. |
| Linux | ✅ Full support | Vulkan through `wgpu`; ALSA headers are needed for audio. |
| macOS | ✅ Full support | Metal through `wgpu`. |

On Linux, install `libasound2-dev` (Debian/Ubuntu) or `alsa-lib` (NixOS) for
audio, plus your distribution's Wayland or X11 development packages. Without an
audio output device the engine still runs; see [Audio overview](../audio/README.md).

## Android

Android builds work and require periodic upkeep as toolchains and platforms
change. The CLI downloads and manages the Android SDK, NDK, and JDK on first
use, and writes their paths and packaging settings to `Ignit.toml`.

- The default `min_sdk` is 26, required by the AAudio audio backend.
- `ignit init my-game --android` creates the Android project during
  `init`; otherwise `ignit build android` creates it on demand.
- Assets under `Assets/Sources/` are excluded from APKs.

## iOS

iOS uses the simulator build path and requires macOS with Xcode. The CLI builds
a Rust static library, generates an Xcode project, and copies `Assets/` into the
app bundle:

```shell
ignit init my-game --template minimal-3d --ios
ignit build ios
ignit run ios
ignit run ios --device <simulator-udid>
```

Engine rendering on iOS is not verified yet, and physical-device builds and
code signing are not wired up. The simulator uses Metal and needs a
Metal-capable Mac; there is no software fallback. Android and iOS builds are not
exercised end-to-end in CI.

## Web/WASM

`NOTE-for-WASM.md` documents COOP/COEP header requirements and the
`wasm-threads` feature, but treat the current status as unverified. The ECS
system runner rejects `wasm32`, and no WASM target is built in CI.

## Nix, containers, and CI

The repository includes a Nix flake for the CLI and a `Containerfile` for
reproducible Linux builds. See [Nix and containers](../reference/nix-and-containers.md).
