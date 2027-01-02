# Installation

## Requirements

- Rust 1.95 or newer (the workspace pins Rust 1.100.1 through
  `rust-toolchain.toml`).
- A Vulkan, Metal, or Direct3D 12 capable GPU and driver.
- On Linux, the ALSA development package for audio (`libasound2-dev` on Debian
  and Ubuntu, `alsa-lib` on NixOS) and the usual Wayland/X11 development
  packages for the windowing backend.

Desktop is the primary target. Android and iOS have additional requirements
covered under [Platforms](platforms.md).

## Install the CLI

The `ignit` CLI is published as `ignit-cli`:

```shell
cargo install ignit-cli
```

It creates projects from the official templates and drives desktop, Android,
and iOS builds. See [Projects and the CLI](projects.md) for the command list.

### Use the CLI container instead

If you would rather not install the CLI and Rust toolchain locally, the
published `ignit-cli` container bundles the CLI and the desktop build
dependencies. Bind-mount your workspace and run the CLI inside it:

```shell
docker run --rm -it -v "$PWD:/workspace" \
  registry.gitlab.com/ignit-gfx/ignit/ignit-cli:latest \
  init my-game --template all-in-one
```

See [Containers](../ci/containers.md) for build commands, ownership, GPU
passthrough, and Android cache notes. For an integrated shell environment, see
[Distrobox](../ci/distrobox.md).

## Create and run a project

```shell
ignit init my-game --template all-in-one
cd my-game
ignit run
```

`ignit init` supports four templates:

| Template | What it shows |
|----------|---------------|
| `minimal-3d` | A small procedural 3D scene in `Assets/Scenes/minimal_3d.ron` with a floor, cube, camera, spotlight, and environment. |
| `minimal-2d` | A minimal static 2D scene in `Assets/Scenes/minimal_2d.ron` with a few shapes, camera, background, and debug overlays. |
| `all-in-one` | Procedural and glTF scenes, lighting, shadows, reflections, clouds, billboards, volumetrics, UI, audio, and a walkable 3D physics gallery. |
| `ui` | The ECS-native UI stack with code- and RON-authored screens, themes, and widgets. |

The same projects live in the repository under `Examples/` and can be run
directly from a workspace checkout:

```shell
cargo run -p template_minimal_3d
cargo run -p template_all_in_one
cargo run -p template_minimal_2d
cargo run -p template_ui
cargo run -p ignit_editor_demo
```

`ignit run` builds the project and launches it. Use `ignit build` when you only
want a build, and pass `android` or `ios` to target a mobile platform. The
minimal and all-in-one templates load their scene from `Assets/Scenes/` and
open it in the unified editor when you press `F1`.

## Use the engine directly

Generated projects use the published facade crate. To add Ignit to an existing
Rust application:

```toml
[dependencies]
ignit = "1.9"
```

Physics is off by default; enable the backends you need:

```toml
[dependencies]
ignit = { version = "1.9", features = ["physics3d"] }
```

Audio is enabled by default. See [Feature flags](../reference/feature-flags.md)
for the full list and for headless builds without an audio device.

To track the repository instead of a release:

```toml
[dependencies]
ignit = { git = "https://gitlab.com/ignit-gfx/Ignit.git", branch = "main" }
```

## Next steps

- [Your first app](first-app.md) walks through the module pattern and a minimal
  scene.
- [Core concepts](../concepts/ecs.md) explains the ideas behind the API.
