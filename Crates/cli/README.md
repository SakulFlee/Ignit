> **`ignit-cli` package.** This installs the `ignit` binary:
> `cargo install ignit-cli`.
> This page mirrors the main project README.

<div align="center">

<img src="https://gitlab.com/ignit-gfx/Ignit/-/raw/main/.github/logo/Orbital_Logo.svg" alt="Ignit Engine Logo" width="200"/>

# 🛰️ Ignit Engine & Framework

![](https://img.shields.io/badge/GitLab-Canonical-orange?style=for-the-badge&logo=gitlab&logoSize=auto&link=https%3A%2F%2Fgitlab.com%2Fignit-gfx%2FIgnit)
![](https://img.shields.io/badge/GitHub-Mirror-blue?style=for-the-badge&logo=github&logoSize=auto&link=https%3A%2F%2Fgithub.com%2FSakulFlee%2FIgnit)

_Ignit_ is a cross-platform real-time 3D rendering engine and framework written in Rust.
It combines physically based rendering with a modular, ECS-first architecture so applications can use the parts they need and replace the parts they do not.

</div>

## Showcase

Captured from the `all-in-one` example, covering the gallery rooms, the animated
gallery and physics room, and the unified editor overlay.

| | |
| - | - |
| **Overview · marble hallway, reflections, and player**<br>![Overview](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-Overview.webp) | **Unified editor · outliner, viewport, and inspector**<br>![Editor](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-Editor.webp) |
| **R1 · Object showcase**<br>![R1 Objects](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R1-Objects.webp) | **R2 · Helmet gallery**<br>![R2 Helmet Gallery](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R2-Helmet-Gallery.webp) |
| **R3 · Matte materials**<br>![R3 Matte Materials](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R3-Matte-Materials.webp) | **R4 · Metallic materials and planar mirror**<br>![R4 Metallic Materials](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R4-Metallic-Materials.webp) |
| **R5 · Colored helmet showcase**<br>![R5 Colored Helmet](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R5-Colored-Helmet.webp) | **R6 · Transparency**<br>![R6 Transparency](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R6-Transparency.webp) |
| **R7 · Anti-aliasing staircase**<br>![R7 Anti-Aliasing](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R7-Anti-Aliasing.webp) | **R8 · Custom shader**<br>![R8 Custom Shader](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R8-Custom-Shader.webp) |
| **R9 · Animation gallery (animated)**<br>![R9 Animation Gallery](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R9-Animation.webp) | **R10 · BC1 DDS textures**<br>![R10 DDS Textures](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R10-DDS-Textures.webp) |
| **R11 · Spatial audio room**<br>![R11 Audio Room](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-R11-Audio.webp) | **Physics room (animated)**<br>![Physics Room](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-Physics.webp) |

## Features

- **ECS-first core.** Entities, components, resources, systems, and schedules drive gameplay and the engine itself. Descriptors declare intent; realization turns them into GPU resources only when needed.
- **Transform hierarchy and slots.** Parent/child groups propagate transforms, while named entity and skeleton-joint slots let held props, riders, and future IK targets follow a frame at runtime without changing the scene tree.
- **PBR rendering with `wgpu` and WGSL.** Image-based lighting, cascaded and point shadows, screen-space and planar reflections, volumetric lighting, analytic and raymarched clouds, bloom, glare, FXAA, SMAA, and TAA.
- **Modular and replaceable.** Optional physics, audio, UI, editor, importer, and debug crates plug into the ECS through data contracts. Features are opt-in through Cargo feature flags.
- **2D and 3D physics.** Opt-in Rapier backends with ECS components, intent-driven poses, characters, queries, collision events, and debug overlays.
- **Spatial audio.** Kira/cpal mixer with buses, asynchronous clip decoding, spatial emitters, optional HRTF, Doppler, occlusion, and room zones.
- **glTF 2.0 and assets.** Asynchronous importer with skins, animation clips, and `KHR_lights_punctual`; Blender-backed asset conversion through the CLI.
- **ECS-native UI and editor.** Retained UI with RON/JSON/TOML/YAML documents, themes, widgets, docking, and a unified UI and scene editor.
- **CLI and templates.** `ignit init`, `build`, `run`, and `convert` for desktop, Android, and iOS.

## Quick start

```shell
cargo install ignit-cli
ignit init my-game --template all-in-one
cd my-game
ignit run
```

The templates are also runnable workspace examples:

```shell
cargo run -p template_all_in_one
cargo run -p template_minimal_3d
cargo run -p template_minimal_2d
cargo run -p template_ui
cargo run -p ignit_editor_demo
```

For a guided walkthrough, start with [Your first app](https://ignit-gfx.gitlab.io/Ignit/getting-started/first-app.html) and [Core concepts](https://ignit-gfx.gitlab.io/Ignit/concepts/ecs.html) in the user guide.

## Documentation

- **[User guide](https://ignit-gfx.gitlab.io/Ignit/)** — [getting started](https://ignit-gfx.gitlab.io/Ignit/getting-started/installation.html), [core concepts](https://ignit-gfx.gitlab.io/Ignit/concepts/ecs.html), feature guides, deep dives, and reference.
- **[API reference](https://docs.rs/ignit)** — detailed documentation for `ignit` and every published crate.
- **Examples** — `minimal-3d`, `all-in-one`, `minimal-2d`, `ui`, and `editor` in `Examples/`.
- **Contributing** — [AGENTS.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/AGENTS.md) covers architecture, tooling, and the pull-request checklist.

## Platforms

- ✅ **Windows**: Full support
- ✅ **Linux**: Full support
- ✅ **macOS**: Full support
- ⚠️ **Android**: Works, with periodic upkeep needed
- ⚠️ **iOS**: Simulator builds and launch work; rendering and device signing are unverified

## Contributing

[GitLab](https://gitlab.com/ignit-gfx/Ignit) is the canonical repository; GitHub is a mirror.
Open merge requests on GitLab. AI tools are welcome, but the contributor owns the result — inspect and understand every line, run the checks, and do not add AI attribution. See [AGENTS.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/AGENTS.md) for the full contract.

## License

Dual licensed under either of:

- [MIT License](https://spdx.org/licenses/MIT.html)
- [Apache License 2.0](https://spdx.org/licenses/Apache-2.0.html)

For your own project you can choose whichever fits you better. For templates and examples we recommend dual-licensing as well.
