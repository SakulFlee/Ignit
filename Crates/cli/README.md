> **`ignit-cli` package.** This installs the `ignit` binary:
> `cargo install ignit-cli`.
> This page mirrors the main project README.

<div align="center">

<img src="https://gitlab.com/ignit-gfx/Ignit/-/raw/main/.github/logo/Orbital_Logo.svg" alt="Ignit Engine Logo" width="200"/>

# 🛰️ Ignit Engine & Framework


![](https://img.shields.io/badge/GitLab-Canonical-orange?style=for-the-badge&logo=gitlab&logoSize=auto&link=https%3A%2F%2Fgitlab.com%2Fignit-gfx%2FIgnit)
![](https://img.shields.io/badge/GitHub-Mirror-blue?style=for-the-badge&logo=github&logoSize=auto&link=https%3A%2F%2Fgithub.com%2FSakulFlee%2FIgnit)

_Ignit_ is a cross-platform real-time graphical rendering engine & framework written in Rust.
The goal of this project is to bridge well established industry-standard techniques with upcoming (next-gen) and experimental techniques to form a robust new foundation for next-gen visual computing.

</div>

## Showcase

| glTF demo: Damaged Helmet| |
| - | - |
| ![A](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/DamagedHelmet.png) | |
| PBR Grid: Spheres | PBR Grid: Cubes |
| ![A](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/PBRGridSpheres.png) | ![A](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/PBRGridCubes.png) |

## Core Features 

<div align="center">

| Feature | Description |
|--------|-------------|
| **PBR Rendering** | Physically Based Rendering with realistic material properties and lighting |
| **Image-Based Lighting** | Advanced lighting using HDR environment maps for realistic reflections |
| **Screen-Space Reflections** | Polished deferred surfaces reflect on-screen geometry, blended with image-based lighting; an optional planar pass mirrors a floor plane for off-screen reflections |
| **GLTF 2.0 Support** | Full import capabilities for complex 3D scenes, materials, and animations |
| **2D & 3D Physics** | Opt-in Rapier backends with ECS components, queries, events, characters, and debug overlays |
| **Spatial Audio** | Kira/cpal mixer with ECS emitters, listener tracking, distance attenuation, buses, and async clip loading |
| **Cross-Platform** | Unified rendering across desktop platforms via WGPU abstraction |
| **Modular Architecture** | Flexible element system with message-based communication |
| **Modern Shaders** | WGSL-based shaders for cross-platform compatibility |

</div>

## Experiments

<div align="center">

| Experimental Concept | Description |
| - | - |
| HJAA (Halton-Jitter Anti-Aliasing) | Advanced spatial smoothing utilizing the [Halton Sequence](https://en.wikipedia.org/wiki/Halton_sequence) |
| IVXGI (Incremental Voxel-based Global Illumination) | A evolution of [Nvidia's VXGI](https://developer.download.nvidia.com/assets/events/GDC15/GEFORCE/VXGI_Dynamic_Global_Illumination_GDC15.pdf) for high performance dynamic lighting. |

</div>

> [!IMPORTANT]
> Documentation for experimental features will be released once they have been fully validated in practical, non-theoretical environments.

## Platform Compatibility

- ✅ **Windows**: Full support
- ✅ **Linux**: Full support
- ✅ **macOS**: Full support
- ⚠️ **Web**: Theoretically possible but not currently supported
- ⚠️ **Android**: Works but requires frequent updates to keep compatible
- ⚠️ **iOS**: Simulator build, install, and launch work through `ignit build ios` / `ignit run ios`. Engine rendering is not verified yet and needs a Metal-capable Mac; physical-device builds and signing are not wired up.

## Getting Started

The official project templates live in the `Examples/` directory. They are
workspace members and mirror the templates used by `ignit init`:

- **minimal-3d**: A small procedural 3D scene with a camera and a spotlight
- **all-in-one**: Procedural scene, glTF import, lighting, shadows, UI, overlays, and a walkable 3D physics gallery with third/first/freecam modes
- **minimal-2d**: A 2D physics showcase with falling props, stacking, a character, a sensor, and a debug overlay
- **ui**: ECS-native UI showcase with code- and RON-authored screens, themes, and widgets
- **editor**: Unified editor for UI and scene documents in one process, with document tabs and per-document undo

The examples are self-contained and can be run from their own directories:

```shell
(cd Examples/minimal-3d && cargo run)
(cd Examples/all-in-one && cargo run)
(cd Examples/minimal-2d && cargo run)
(cd Examples/ui && cargo run)
(cd Examples/editor && cargo run)
```

They can also be run from the repository root:

```shell
cargo run -p template_minimal_3d
cargo run -p template_all_in_one
cargo run -p template_minimal_2d
cargo run -p template_ui
```

### Physics

Physics is opt-in per backend; neither Rapier backend is built unless the game
enables it:

```toml
[dependencies]
ignit = { version = "…", features = ["physics2d"] } # or "physics3d", or both
```

- **2D** uses metres and **+Y up**; the UI stays +Y down. `minimal-2d` is the
  runnable reference, including a kinematic character and a sensor. Press F8 for
  collider and contact debug drawing.
- **3D** uses metres and +Y up. `all-in-one` makes the gallery walkable with a
  capsule player (WASD, Space, `C` cycles third person / first person / freecam)
  and has a physics room with a collapsing tower, bouncing balls, a moving
  platform, a second character, and a trigger. Press F9 for collider, axis, and
  contact debug drawing.
- Gameplay writes intent (`TeleportRequest2D/3D`, `KinematicTarget2D/3D`,
  `Velocity2D/3D`); physics owns the confirmed pose and writes the interpolated
  render pose. Rapier types stay inside the backend crates.

See [`docs/physics/2d.md`](docs/physics/2d.md) and
[`docs/physics/3d.md`](docs/physics/3d.md).

### Audio

Audio is enabled by default through the facade's `audio` feature:

```toml
[dependencies]
ignit = "…"
# or, for a headless build without a device:
# ignit = { version = "…", default-features = false, features = ["gamepad_input", "gamepad_input_poll", "auto_request_redraw"] }
```

Register `AudioModule` after gameplay and physics:

```text
App::new()
    .add_module(MyGame)
    .add_module(AudioModule::new())
    .liftoff(event_loop, settings)
```

- `AudioSource` + `Position` creates a spatial emitter; the listener follows an
  `AudioListener` entity or the `ActiveCamera`.
- `AudioEvent` plays one-shots and controls pause/resume/stop/seek/volume/rate.
- The mixer has `Master`, `Music`, `Sfx`, `Ui`, `Ambient`, and `Voice` buses;
  custom buses are created on first use.
- Clips decode on a worker thread and are cached by path. A missing output
  device is non-fatal.

The all-in-one **R11** room has a looping spatial ambience and an entry chime.
Linux needs `libasound2-dev` (or `alsa-lib` on NixOS). Android audio uses
AAudio and requires API 26; iOS activates an `AVAudioSession`.

See [`docs/audio/README.md`](docs/audio/README.md).

`minimal-3d` and `minimal-2d` need no asset files. `all-in-one` ships the scene, the PBR
helmet, and the animated Fox gallery it uses in `Examples/all-in-one/Assets/`.
It also renders a small BC1 DDS sign; see
[`docs/rendering/compressed-textures.md`](docs/rendering/compressed-textures.md)
for DDS formats, mip/row-pitch rules, and adapter fallback.
`ui` documents the new ECS-native stack: see
[`docs/ui/README.md`](docs/ui/README.md) for authoring, themes, RON documents,
hot reload, and the iced migration note. `editor` is a developer tool rather
than an `ignit init` template; it opens `Examples/editor/Assets/Scenes/`.

Install the CLI from crates.io and create a standalone project:

```shell
cargo install ignit-cli
ignit init my-game --template all-in-one
```

### CLI reference

`ignit --help` lists these commands:

| Command | Purpose |
|---------|---------|
| `ignit init [OPTIONS] [NAME]` | Initialize a new Ignit project |
| `ignit convert [OPTIONS] [PATHS]...` | Convert authoring assets in `Assets/Sources` into runtime glTF files |
| `ignit init-android` | Initialize an Android project for an existing Ignit project |
| `ignit init-ios [OPTIONS]` | Initialize an Xcode project for an existing Ignit project |
| `ignit build [OPTIONS] [PLATFORM]` | Build for a platform (defaults to desktop) |
| `ignit run [OPTIONS] [PLATFORM]` | Build, install, and run on a connected device or emulator (defaults to desktop) |

Top-level options are `-h, --help` and `-V, --version`.

`ignit init` accepts:

- `[NAME]` — project name; prompts when omitted.
- `--parent-path <PARENT_PATH>` — parent directory that gets a subdirectory named after the project.
- `--project-path <PROJECT_PATH>` — exact project directory; mutually exclusive with `--parent-path`.
- `-p, --package <PACKAGE>` — package/bundle name such as `com.mycompany.mygame`.
- `-t, --template <TEMPLATE>` — `minimal-3d`, `all-in-one`, or `minimal-2d`.
- `--android` / `--ios` — generate those native projects during init (`--ios` is macOS only).
- `--engine-repo <ENGINE_REPO>` — custom engine git repository (overrides the source menu); conflicts with `--engine-path`.
- `--engine-branch <ENGINE_BRANCH>` — engine git branch used with `--engine-repo`.
- `--engine-path <ENGINE_PATH>` — local engine checkout (overrides the source menu); conflicts with `--engine-repo`.
- `--yes` — skip interactive prompts and default to the crates.io engine.
- `--no-git` — do not initialize a Git repository for the generated project.

`ignit convert` accepts `[PATHS]...` source files or directories (defaulting to
`Assets/Sources`) plus `--all` (re-convert even up-to-date outputs), `--check`
(report stale outputs and exit non-zero without converting), `--dry-run` (print
planned conversions without running Blender), `--ignore-unsupported` (skip
unsupported files instead of failing), `--blender <BLENDER>` (Blender
executable), and `--blender-version <BLENDER_VERSION>` (version to use, for
example `4.5`).

`ignit build` accepts an optional `[PLATFORM]` of `desktop`, `android`, or `ios`
(default `desktop`), `-p, --package <PACKAGE>`, `--release`,
`--skip-assets`, `--features <FEATURES>` (space- or comma-separated Cargo
features), `--no-default-features`, and `--all-features`.

`ignit run` accepts the same `[PLATFORM]`, `-p, --package`, `--release`,
`--skip-assets`, and Cargo feature flags, plus `-d, --device <DEVICE>` (device
serial, AVD name, or iOS simulator UDID), `--skip-build` (install the existing
APK without rebuilding), and `--no-logcat` (do not stream logcat after launch).

`ignit init-android` takes no options. `ignit init-ios` accepts
`-p, --package <PACKAGE>` (workspace projects only) and `--force` (regenerate
the Xcode project, overwriting the current one).

### `Ignit.toml`

The CLI finds the project root by searching upward from the current directory
for `Ignit.toml`. `ignit init` writes the file; later `build`/`run` commands read
it and fill missing platform values back in (prompting interactively or using
defaults in non-interactive runs). Supported sections:

```toml
[ignit]
engine_repo = "https://gitlab.com/ignit-gfx/Ignit.git" # optional init defaults
engine_branch = "main"
engine_path = "/path/to/Ignit"

[assets]
blender_version = "4.5"       # omit to use the CLI default
blender_path = "/path/blender"
sources_dir = "Assets/Sources" # default
models_dir = "Assets/Models"   # default

[android]
package = "com.example.my_game"
min_sdk = 26                   # cpal AAudio output requires 26
target_sdk = 34
targets = ["arm64-v8a", "armeabi-v7a", "x86_64", "x86"]
apk_mode = "multiarch"
ndk_version = "26.2.11394342"
screen_orientation = "sensorLandscape"
keystore_path = "release.jks"  # optional release signing
keystore_password = "android"
key_alias = "androiddebugkey"
key_password = "android"

[ios]
bundle_id = "com.example.my_game"
deployment_target = "16.0"
app_name = "Ignit"
```

The `[ignit]` fields are defaults for `init`; the engine source is recorded in
the generated `Cargo.toml`. `--blender` and `BLENDER` take precedence over
`[assets] blender_path`, and asset conversion defaults to `Assets/Sources` and
`Assets/Models`.

### Asset conversion

Authoring assets live in `Assets/Sources/`; `ignit convert` exports them to
glTF under `Assets/Models/`. It accepts Blender projects and common interchange
formats (FBX, OBJ, glTF/GLB, DAE, STL, PLY, USD, ABC, and X3D) and writes GLB by
default.

```shell
ignit convert                              # convert stale inputs
ignit convert Assets/Sources/Crate.fbx     # convert one file
ignit convert --check                      # report stale outputs
```

Each input can have a sibling `<name>.<ext>.toml` for overrides:

```toml
format = "glb"                 # glb | gltf | gltf+bin
# output = "Models/Crate.glb"  # relative to Assets/

[blender.export]
cameras = true
lights = true
animations = true
apply_modifiers = true
```

`ignit build` and `ignit run` convert stale assets before building; pass
`--skip-assets` to bypass the check. The CLI uses an existing Blender, or
downloads a pinned LTS build into the Ignit cache when needed. Set
`blender_version` or `blender_path` in the `[assets]` section of `Ignit.toml` to
choose a specific installation. Files in `Assets/Models/` that already are
finished glTF are shipped directly and never converted.

To use the engine in your own project, add the published facade crate:

```toml
ignit = "1.8"
```

The engine crates are published under `ignit` and `ignit_*`; the windowing
fork is published as `ignit-winit`. The v1.7 UI stack
uses `ignit_ui`, `ignit_ui_text`, and `ignit_ui_render`, and powers both
application UI and the debug overlay. To track the repository instead:

```toml
ignit = { git = "https://gitlab.com/ignit-gfx/Ignit.git", branch = "main" }
```

### iOS

iOS builds require macOS with Xcode. The CLI builds a Rust static library for the
simulator architecture, generates the Xcode project on first use, and copies the
project's `Assets/` directory into the app bundle.

```shell
ignit init my-game --template minimal-3d --ios   # macOS only
ignit build ios                                  # simulator, debug
ignit run ios                                    # boot, install, and launch
ignit run ios --device <simulator-udid>          # pick a specific simulator
```

`ignit init` does not ask about platform support. Pass `--android` and/or
`--ios` to generate those native projects immediately; `ignit build android` and
`ignit build ios` generate them on demand otherwise. When a platform project is
created lazily by a build or run command, the CLI asks for the missing SDK
values in a terminal (or uses defaults in CI) and writes them back to
`Ignit.toml`. Android SDK/NDK/JDK setup still happens during the Android build;
iOS uses Xcode's SDK and asks for the deployment target when generating on
demand. `init-ios` remains available for an existing project, and
`init-ios --force` regenerates it.

Inside the engine workspace, pass the package explicitly, for example
`ignit build ios --package template_minimal_3d`.

The iOS Simulator renders through Metal, so it needs a Metal-capable Mac; there
is no software Metal fallback. Engine rendering inside the app is not verified
yet, and physical-device builds and code signing are not wired up.

## Nix

The flake packages the `ignit` CLI. It provides no dev shell — install the
binary and let Cargo build your project:

```shell
nix shell github:SakulFlee/Ignit#ignit-cli
# or
nix profile install github:SakulFlee/Ignit#ignit-cli
```

On NixOS, build from a shell that provides the engine's system libraries, and
enable `hardware.graphics` for the Vulkan drivers:

```shell
nix-shell -p cargo pkg-config systemd wayland libxkbcommon vulkan-loader mesa alsa-lib \
  --run 'ignit build'
```

Android builds need a container or `programs.nix-ld`, because the CLI-managed
SDK and JDK are generic Linux builds.

## Container

The `Containerfile` packages the `ignit` CLI with the desktop build
dependencies needed by generated projects. Release workflows publish the image
to both registries:

```shell
docker pull registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest
docker pull ghcr.io/sakulflee/ignit-cli:latest
```

Images are tagged with the release version (for example `1.6.3`) and with
`latest`. The examples below use the GitLab image; substitute the GitHub image
if you prefer:

```shell
docker run --rm -it -v "$PWD:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest \
  init my-game --template all-in-one
docker run --rm -it -v "$PWD/my-game:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest build
```

To build the image locally, use `docker build -f Containerfile -t ignit-cli .`
or `podman build -t ignit-cli .`, then pass `ignit-cli` instead of the registry
image.

The image runs as root, so files it creates in a bind mount are owned by root.
Pass your host UID/GID to keep ownership:

```shell
docker run --rm -it \
  --user "$(id -u):$(id -g)" \
  -e HOME=/tmp \
  -v "$PWD:/workspace" \
  ignit-cli build
```

`ignit run` needs access to the host display and GPU. For Wayland, pass through
`XDG_RUNTIME_DIR` and the Wayland socket, and add `--device /dev/dri`. Android
builds download the SDK and JDK into the container; mount a volume over
`/root/.cache/Ignit` (or `$HOME/.cache/Ignit` with `--user`) to keep them
between runs.

## Performance Reporting

The debug UI can write FPS, frame-stage timings and cache counters to
`Logs/performance.csv`. See
[PERFORMANCE_REPORTING.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/PERFORMANCE_REPORTING.md) for enabling capture and
retrieving the file on desktop, Android and iOS, plus the bundled analysis
notebook.

## Engine Concepts

### Elements

The primary way to add interactive objects to your world is through **Elements**. Elements are the core game objects that exist in the world and handle their own behavior. Each element can register itself with the world to define what resources it needs (models, cameras, etc.), and can respond to various events during the application lifecycle such as updates and messages from other elements.

### Messaging System

Elements communicate with each other and the world through a message-passing system rather than shared memory. This ensures loose coupling between elements and enables flexible, modular game design. Rather than sharing memory or directly accessing other elements, elements send messages to communicate. This approach is easily scalable - tags can be used multiple times, so messages will be automatically sent to all elements with a matching tag.

### World Architecture

The world manages resource stores (models, cameras, environments, lights), handles the asset import system, and creates the global bind group used by shaders. Resources follow a specific lifecycle involving creation, realization, caching, and cleanup.

## History

Ignit has a rich history spanning multiple iterations and rewrites. The project originally started as "Akimo" and was written in Java as a pure CPU renderer for 2D graphics. Over the years, it evolved through multiple iterations:

- **Akimo (Java)**: Started as a CPU-based 2D renderer, then upgraded to use LWJGL for OpenGL and Vulkan support
- **Akimo (C++)**: A complete rewrite in C++ with Vulkan bindings, still under the "Akimo" name
- **Orbital (Rust/Vulkan)**: A rewrite in Rust but still using Vulkan bindings
- **Orbital (Rust/WGPU/WGSL)**: The previous Rust/WGPU iteration, renamed to Ignit
- **Ignit (Rust/WGPU/WGSL)**: The current iteration, renamed from Orbital for v1.6.0

Each version learned from the previous ones. The current Ignit implementation is built in Rust and uses the WGPU graphics API abstraction layer for cross-platform support.

## Contributing

[GitLab](https://gitlab.com/ignit-gfx/Ignit) is the canonical repository; GitHub is a mirror.
Please open merge requests on GitLab.
If you can only use GitHub, treat a pull request as a proposal that will be ported to GitLab before merge.

AI tools are welcome, but the contributor owns the result:

- Inspect and understand every line you submit.
- Verify that it builds and that relevant tests, lints, and examples pass.
- Do not add AI/model attribution to code, commits, documentation, or pull-request metadata. AI tools are not authors, co-authors, owners, or contributors.
- The person opening the pull request is responsible for correctness, licensing, security, and follow-up maintenance.

See [AGENTS.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/AGENTS.md) for the full contribution contract, architecture map, tooling, and pre-PR checklist.

## License

This project is dual licensed in Rust's fashion:

- [MIT License](https://spdx.org/licenses/MIT.html)
- [Apache License 2.0](https://spdx.org/licenses/Apache-2.0.html)

For your own project you can chose whichever fits you better.
For templates/examples we recommend to also dual-licensing.

> We highly encourage everyone to share their sub-crates with the community so that others can benefit from it too!

[Ignit]: https://gitlab.com/ignit-gfx/Ignit
[WGPU]: https://wgpu.rs/
