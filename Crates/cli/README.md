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

![All-in-one showcase: marble reflections, PBR materials, glTF helmet, and procedural gallery](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-Showcase.png)

![Unified editor overlay with outliner, viewport, and inspector](https://gitlab.com/ignit-gfx/Ignit/-/raw/main/Images/AiO-Editor.png)

## Features

- **ECS-first core.** Entities, components, resources, systems, and schedules drive gameplay and the engine itself. Descriptors declare intent; realization turns them into GPU resources only when needed.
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

## Documentation

- **[User guide](https://ignit-gfx.gitlab.io/Ignit/)** — concepts, guides, deep dives, and reference.
- **[API reference](https://docs.rs/ignit)** — detailed documentation for `ignit` and every published crate.
- **Examples** — `minimal-3d`, `all-in-one`, `minimal-2d`, `ui`, and `editor` in `Examples/`.
- **Contributing** — [AGENTS.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/AGENTS.md) covers architecture, tooling, and the pull-request checklist.

## Platforms

- ✅ **Windows**: Full support
- ✅ **Linux**: Full support
- ✅ **macOS**: Full support
- ⚠️ **Android**: Works, with periodic upkeep needed
- ⚠️ **iOS**: Simulator builds and launch work; rendering and device signing are unverified
- ⚠️ **Web**: Not currently supported

## Contributing

[GitLab](https://gitlab.com/ignit-gfx/Ignit) is the canonical repository; GitHub is a mirror.
Open merge requests on GitLab. AI tools are welcome, but the contributor owns the result — inspect and understand every line, run the checks, and do not add AI attribution. See [AGENTS.md](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/AGENTS.md) for the full contract.

## License

Dual licensed under either of:

- [MIT License](https://spdx.org/licenses/MIT.html)
- [Apache License 2.0](https://spdx.org/licenses/Apache-2.0.html)

For your own project you can choose whichever fits you better. For templates and examples we recommend dual-licensing as well.
