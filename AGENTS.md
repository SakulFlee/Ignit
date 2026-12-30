# AGENTS.md

Operating guide for everyone working in this repository: human contributors and AI coding agents alike.
It is also the project's contributor contract.

If you are an AI agent, treat this file as your project instructions.
If you are a human contributor, the same rules apply to you.

This file doubles as the repository index and starting point.
It was audited against `main` at `b879fe40` on 2026-12-05; update the audit line and the affected section when the repository moves.

---

## 1. Ownership and AI policy

AI tools are permitted and welcome.
Submitting code you have not inspected and understood is not.

- **You own what you submit.** The person who opens the pull request is the author and owner of the change, regardless of how it was produced.
- **Read and understand every line.** Do not paste generated code, patches, tests, or documentation that you cannot explain and maintain. If you cannot defend a line in review, remove it.
- **Verify that it works.** Run the build, formatter, linter, and test suite. Run or exercise the affected example when applicable. CI is a safety net, not a substitute for local verification.
- **No model attribution.** Do not mention AI models, providers, or versions in code, comments, documentation, commit messages, branch names, pull-request titles/descriptions, or changelogs. Do not add `Co-authored-by`, `Signed-off-by`, or “Generated with …” trailers for AI. AI tools must not be listed as authors, co-authors, owners, or contributors.
- **One responsible human.** The pull-request author is solely accountable for correctness, security, licensing, compatibility, and follow-up fixes. Asking someone else to review does not transfer that responsibility.
- **Keep the change deliberate.** Do not mix unrelated refactors, formatting churn, dependency updates, or generated files into a focused change. Do not commit secrets, credentials, or machine-specific paths.
- **Do not invent APIs.** Verify that functions, crates, and configuration actually exist in this tree and in the resolved dependency versions. Do not add dependencies without need and license review.
- **Respect licensing.** Only submit code you have the right to contribute. Check `LICENSE` and the license of any third-party code you adapt.
- **Agents must be honest.** Never report a command as passing unless it was run and passed. If something is blocked, say so and include the error.

In short: using AI as a tool is fine.
Publishing code you did not inspect, test, and take responsibility for is not.

---

## 2. Before you commit or open a merge request

From the repository root:

```bash
cargo fmt --all -- --check
cargo clippy -- -D warnings
cargo test --no-fail-fast
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
```

- GitLab is canonical and runs the merge-request and release pipelines (see section 7). GitHub keeps its mirror workflows; treat GitHub results as supporting evidence, not proof.
- Run the affected example(s) from the table in section 6.
- For changes to `Crates/cli` or its templates, test the CLI end to end: build it, scaffold a throwaway project, and exercise the affected `ignit build`/`ignit run` path.
- Review `git diff` yourself: no debug leftovers, secrets, generated assets, or unrelated files.
- Commit messages, merge-request metadata, and code must not contain AI/model attribution.

### Merge-request ownership checklist

- [ ] I have read and understood every line in this change.
- [ ] I can explain and maintain the change without relying on the tool that produced it.
- [ ] I ran formatting, clippy, tests, and the rustdoc build, and they pass.
- [ ] I ran or otherwise verified the affected example/app.
- [ ] The diff is focused and contains no unrelated or generated files.
- [ ] There is no AI/model attribution in commits, code, docs, or MR metadata.
- [ ] I accept ownership and responsibility for this change.

---

## 3. Repository overview

**Ignit** is a cross-platform real-time 3D rendering engine and framework written in Rust.
It renders PBR scenes (glTF import, image-based lighting, shadows) with **WGPU** and **WGSL** shaders.

- **Canonical repository:** [GitLab](https://gitlab.com/ignit-gfx/Ignit). Open merge requests there.
- **Mirrors:** [GitHub](https://github.com/SakulFlee/Ignit) is the legacy mirror. The former [Forgejo](https://forgejo.sakul-flee.de/SakulFlee/Ignit) mirror is discontinued. Do not open pull requests on the mirrors; port any existing proposal to a GitLab merge request first.
- **Remotes:** `origin` is GitLab (`git@gitlab.com:ignit-gfx/Ignit.git`); the `forgejo` remote is retained for read-only history. SSH is the supported push path.
- **Scope:** 54 engine crates in `Crates/` plus 5 example apps in `Examples/` — 59 workspace packages, roughly 133k lines of Rust and 5.2k lines of WGSL.
- **Release state:** `v1.8.0` is the newest tag; the workspace version is `1.9.0` for the pending v1.9 release. `docs/editor/` and `docs/ui/` describe the v1.8 editor work, and the mdbook user guide tracks `main`.
- **Branching:** `main` is protected (Maintainers push/merge). Every change goes through a merge request.
- New projects and platform builds go through the `ignit` CLI (`Crates/cli`); it is a primary user-facing part of the project.
- Edition: 2024. Workspace resolver: v2. Pinned toolchain: Rust 1.100.1; MSRV 1.95.
- License: see `LICENSE`. Do not rely on older documentation for licensing terms.

### History

The engine was rewritten several times; this explains some naming:

| Era | Language / API | Notes |
|-----|----------------|-------|
| Akimo (Java) | CPU 2D → LWJGL OpenGL/Vulkan | Original project name |
| Akimo (C++) | Vulkan bindings | Complete rewrite, same name |
| Orbital (Rust/Vulkan) | Rust + Vulkan bindings | First Rust iteration |
| Orbital (Rust/WGPU/WGSL) | Rust + WGPU/WGSL | Previous Rust iteration, renamed to Ignit |
| **Ignit (Rust/WGPU/WGSL)** | **Current** | Cross-platform shaders via WGPU/WGSL |

History is effectively single-author: 5,748 commits, newest release `v1.8.0`.

### Third-party fork repositories

The `ignit-gfx` GitLab group also hosts the forks the engine needed. Only one is an active dependency:

| Repository | Status |
|------------|--------|
| [`Ignit-Winit`](https://gitlab.com/ignit-gfx/Ignit-Winit) | **Active.** Published as `ignit-winit 0.30.13-ignit.1` and consumed from crates.io; based on rust-windowing `v0.30.13` and carries Android mouse/gamepad input routing and iOS indirect-pointer routing. The fork hardcodes `smol_str 0.2`, which is why `renovate.json` caps `smol_str` below `0.3`. |
| [`Ignit-Cosmic-Text`](https://gitlab.com/ignit-gfx/Ignit-Cosmic-Text) | Archival. `Crates/ui_text` resolves upstream `cosmic-text 0.19` from crates.io. |
| [`Ignit-Cryoglyph`](https://gitlab.com/ignit-gfx/Ignit-Cryoglyph) | Archival. No crate in this workspace resolves it. |
| [`Ignit-Iced`](https://gitlab.com/ignit-gfx/Ignit-Iced) | Archival. The v1.7 ECS-native UI replaced iced; kept for v1.6 consumers. |

Fork changes are released independently and then consumed by bumping the dependency in the root `Cargo.toml`. Do not patch a fork crate inside this workspace.

---

## 4. Workspace layout

Workspace members are `Examples/*` and `Crates/*` (see `Cargo.toml`).

| Path | Purpose |
|------|---------|
| `Crates/ignit` | Facade crate. Re-exports `twod`, `animation`, `app`, `audio`, `billboard`, `camera`, `debug_render`, `debug_ui`, `ecs`, `ecs_bridge`, `editor`, `editor_app`, `file_manager`, `importer`, `particles`, `physics`, feature-gated `physics_2d`/`physics_3d`, `procgeo`, `renderer`, `resources`, `scene_editor`, `shader_compute`, `shader_preprocessor`, `text`, `touch_ui`, `ui`, `ui_editor`, `ui_render`, `ui_text`, plus `macros::main`, `cgmath`, `wgpu`, and `winit`. |
| `Crates/app` | `App` builder, `Module` trait, `ModuleRuntime`, core/game schedules, realization systems, render layers and overlays. |
| `Crates/audio` | Audio foundation (`AudioBusId`, `AudioSettings`, `AudioClipHandle`, `AudioEvent`, listener/emitter components, diagnostics) plus the Kira/cpal backend, clip decoding, and spatial tracks behind the `kira` feature. |
| `Crates/ecs` (`ignit_ecs`) | ECS: world, entities, components, queries, systems, schedules, events. |
| `Crates/ecs_bridge` | Engine-specific ECS components/resources: camera, model, light, time, input snapshots, GPU resources, and importer state. |
| `Crates/core` | Caches, logging, MIP helpers, quaternion/projection utilities, `wgpu_util`. |
| `Crates/serialization` | `DocumentFormat` detection and RON/JSON/TOML/YAML parsing for engine documents. |
| `Crates/macros` | `#[ignit::main]` procedural macro generating desktop, Android, and iOS entry points. |
| `Crates/input` | Keyboard, mouse, touch, and gamepad input abstraction. |
| `Crates/file_manager` | Cross-platform asset/storage/cache I/O (desktop `Assets/`, Android APK assets, iOS bundle resources). |
| `Crates/math` | Transforms, modes, projections. |
| `Crates/camera`, `Crates/instance`, `Crates/vertex`, `Crates/mesh`, `Crates/model`, `Crates/light`, `Crates/cull`, `Crates/shadow`, `Crates/texture`, `Crates/material_shader` | Geometry, scene, and GPU resource crates. |
| `Crates/animation` | Animation clips, skeletons, and CPU skinning. |
| `Crates/physics` | Backend-agnostic physics foundation: fixed step, handles, poses, layers, events, queries, debug lines, diagnostics, and spring-bone math. No Rapier dependency. |
| `Crates/physics_2d` | Rapier 2D backend: `PhysicsWorld2D`, `PhysicsModule2D`, components, queries, events, character controller, and `PhysicsDebug2D`. |
| `Crates/physics_3d` | Rapier 3D backend: `PhysicsWorld3D`, `PhysicsModule3D`, components, queries, events, character controller, instance writeback, and `PhysicsDebug3D`. |
| `Crates/procgeo` | Procedural shapes and serialized scenes, including optional per-entity physics declarations. |
| `Crates/ibl_brdf`, `Crates/world_environment` | BRDF LUT and HDR/IBL environment handling. |
| `Crates/billboard` | Camera-facing textured billboards realized as normal models. |
| `Crates/particles` | CPU-simulated, GPU-ready particle emitters, effect descriptors, parallel simulation, and 3D/2D rendering through `ignit_renderer`. |
| `Crates/resources` | Compatibility re-export shim only; real types live in the fine-grained crates. |
| `Crates/shader_preprocessor` | Named WGSL `ShaderNode` registry and `ShaderBuilder`. |
| `Crates/shader_core` | `ShaderDescriptor`, variables, bind-group and pipeline plumbing. |
| `Crates/shader_compute` | Compute shader descriptors, bind groups, pipelines, and pipeline cache. |
| `Crates/shader_engine`, `Crates/shader_math`, `Crates/shader_pbr`, `Crates/shader_debug`, `Crates/shader_2d` | Reusable WGSL node libraries for engine, math, PBR, debug, and 2D/UI/text. |
| `Crates/renderer` | Main `Renderer` (shadow pass, skybox, models, timestamps) plus `Renderer2D`, `TextRenderer`, `UiRenderer`. |
| `Crates/render_graph` | Render graph construction and pass scheduling. |
| `Crates/2d` | 2D camera, vertices, shape descriptors, batching. |
| `Crates/text` | Fontdue-based font data, SDF atlas packing, 2D/billboard text mesh generation. |
| `Crates/ui` | ECS-native retained UI core: nodes, Taffy layout, themes, documents, focus, input routing, events, widgets. |
| `Crates/ui_text` | cosmic-text shaping, R8 alpha atlas, shaped-run cache, text editing. |
| `Crates/ui_render` | Batched wgpu UI overlay, scissor clipping, textures, glyphs, and the UI update module. |
| `Crates/editor` | Headless editor shell: document registry, selection/properties, panel registry, project layout, snapshot undo/redo. |
| `Crates/ui_editor` | WYSIWYG UI document editor, preview materialization, outliner/inspector/canvas/theme panels, docking chrome. |
| `Crates/scene_editor` | Procedural scene editor: `SceneEditorDocument`, scene chrome, 3D preview spawning, picking, and camera orbit. |
| `Crates/editor_app` | Unified editor application: one shell for UI and scene documents, shared panels, document tabs, and a document-aware centre viewport. Supports a toggle-key overlay mode for games and templates. |
| `Crates/debug_ui` | ECS-native debug panels: Performance, ECS, Console, Rendering, Animation, and Pipeline. The editor hosts them as optional windows; the legacy floating overlay remains for apps without the editor. |
| `Crates/touch_ui`, `Crates/debug_render` | Touch controls and debug overlays. |
| `Crates/importer_gltf` | glTF 2.0 importer with `KHR_lights_punctual`, async rayon tasks. |
| `Crates/cli` | `ignit-cli` package with the `ignit` binary. Project scaffolding (`init`, `init-android`, `init-ios`), templates, desktop/Android/iOS build and run, and `Ignit.toml` handling. |
| `Examples/` | Official templates as runnable workspace example crates. |
| `Images/` | README screenshots. |

### Dependency layers

Resolved with `cargo metadata`; use it when a change needs to know what it can safely depend on.

| Layer | Crates |
|-------|--------|
| Foundations | `ecs`, `serialization`, `math`, `vertex`, `cull`, `light`, `render_graph`, `editor`, `physics` |
| Platform / IO | `file_manager`, `input`, `core`, `texture`, `shader_preprocessor` |
| Shader stack | `shader_math` → `shader_engine` → `shader_pbr` / `shader_debug` / `shader_2d`, plus `shader_core`, `shader_compute`, `material_shader` |
| Scene and GPU resources | `mesh`, `instance`, `camera`, `model`, `animation`, `shadow`, `ibl_brdf`, `world_environment` |
| Rendering | `renderer` (main, 2D, text, UI), `billboard`, `2d`, `text`, `debug_render` |
| UI | `ui`, `ui_text`, `ui_render`, `debug_ui` |
| Editors | `ui_editor`, `scene_editor`, `editor_app` |
| Runtime | `ecs_bridge`, `procgeo`, `importer_gltf`, `app`, facade `ignit` |
| Audio | `audio` (foundation always; Kira/cpal backend via the facade `audio` feature) |
| Physics backends | `physics_2d`, `physics_3d` (opt-in facade features; keep Rapier inside them) |
| Tooling | `cli` → binary `ignit` |

### High-churn files

These files are the largest and absorb the most cross-cutting change; read the module and its callers before editing:

`Crates/renderer/src/renderer.rs`, `Crates/app/src/module_runtime.rs`, `Crates/ecs_bridge/src/resources.rs`, `Crates/ui/src/dock.rs`, `Crates/ui/src/widgets.rs`, `Crates/debug_ui/src/next/mod.rs`, `Crates/debug_ui/src/next/rendering.rs`, `Crates/editor_app/src/module.rs`, `Crates/ui_editor/src/module.rs`, `Crates/physics_2d/src/world.rs`, `Crates/importer_gltf/src/gltf/mod.rs`.

---

## 5. Core architecture and conventions

### App / module pattern

- Entry point: `App::new().add_module(MyModule).liftoff(event_loop, AppSettings)`.
- A `Module` is a plugin: it receives `&mut World`, `&Device`, `&Queue` in `setup` and returns systems. It can also register render overlays and save/restore/clear state.
- `App` combines modules in registration order; `ModuleRuntime` owns the ECS `World`, schedules, renderer, and overlay renderers.
- Overlays use the unified `LayerRenderer` API. `OverlaySubmission::MainEncoder` records into the scene encoder; `OverlaySubmission::MainSubmit` records its own command buffer but merges it into the scene submission (the UI layer); `OverlaySubmission::Owned` submits separately after the scene.
- Examples use `#[ignit::main]` on an `entrypoint(Result<EventLoop, EventLoopError>)`; the macro generates desktop, Android, and iOS entry points.

### Frame order

Per update: tick timers → process overlay events → poll gamepads → run core schedule → run the `UiSchedule` UI phase → process deferred touch/wheel input with UI capture → mask focused-text keyboard input → snapshot input → poll importer → run game schedule with `TotalTime` → process engine events.

Per redraw: apply the UI's dock viewport and camera aspect → realize cameras → lights → environment → models → shadow stagger and CPU frustum cull → build bind groups and extract scene data → shadow pass → skybox → models → main-encoder layer renderers (UI at `RenderLayer::UI`) → main-submit UI overlay → submit → owned-submission layer renderers → present.

### ECS

- Generational `Entity` handles; per-component-type sparse-set stores; type-erased resources behind `RwLock`.
- Components are blanket-implemented for `Any + Debug + Send + Sync`.
- Bundles are tuples of components attached in one call: `World::spawn_bundle((A, B))` creates an entity with both, and `World::attach_bundle(&entity, (A, B))` adds or replaces them. `Commands` mirrors both for deferred work.
- Queries: `Query<(Read<T>, Write<U>), (With<X>, Without<Y>)>` with macro-generated tuple impls.
- Closure systems support component refs, `Res<T>`, `ResMut<T>`, and `Commands`; complex systems can implement `System` directly.
- `Schedule` preserves registration order and batches non-conflicting systems. The default executor runs systems within a batch in parallel with rayon; each system uses its own command buffer, merged back in batch order.
- Interval systems: `System::desired_interval`, `Schedule::add_system_with_interval`, `add_low_priority_system` (1 s), and `with_interval`. The first tick always runs, missed ticks are dropped, and plain `Schedule::run` ignores intervals.
- Commands are deferred and flushed after schedule execution.
- Messaging uses ECS `Events<T>`, `EngineEvents`, `WindowEventQueue`, and importer channels.

### Resource realization

Camera, model, light, and environment resources follow descriptor → ECS component/dirty flag → realization system → GPU resource/cache.
Mesh, material, and descriptor caches are keyed by descriptor and use `ignit_core::cache::Cache` (5 s default TTL, `Arc` strong-count tracking).

### Physics

- Physics is **opt-in** per backend: `ignit` features `physics2d` and `physics3d`. Neither Rapier backend is built unless enabled. A module bootstraps its backend only when registered.
- Rapier is pinned exactly to `0.36.1`. Rapier types stay inside `ignit_physics_2d` and `ignit_physics_3d`; `ignit_physics` has no Rapier dependency. Engine/Rapier conversions live in each backend's `convert` module.
- World-2D and world-3D use **metres** and **+Y up**. UI stays +Y down; `UpdateCursorWorld2DSystem` converts the cursor. 2D also stores a `pixels_per_meter` value (default 100) for games that think in pixels.
- Gameplay writes **intent** (`TeleportRequest2D/3D`, `KinematicTarget2D/3D`, `Velocity2D/3D`, `CharacterController2D/3D`). Physics owns `PhysicsPose2DComponent`/`PhysicsPose3DComponent` and writes the interpolated pose for rendering. Teleport and jump requests are consumed so they cannot replay.
- One ordered system per backend runs register → prepare → step → publish events → writeback. Characters move before the solver and push dynamic bodies.
- 2D and 3D queries return ECS entities. Collision start/stop events are always published; contact-force events are opt-in per collider. Colliders enable all Rapier collision types so fixed sensors see kinematic characters.
- 3D model entities render from `ModelInstances`. `PhysicsSystem3D` writes the selected instance (lowest ULID by default, or `ModelInstanceSelector3D`) and only sets `ModelDirty` when the pose changed.
- Debug overlays are opt-in: `PhysicsDebug2D` (F8) uses `Renderer2D`; `PhysicsDebug3D` (F9) contributes lines to `DebugModule` through `DebugLineSegments`. `PhysicsDiagnostics2D` and `PhysicsDiagnostics3D` feed the debug UI's Physics sections.
- Examples: `minimal-2d` is the 2D reference; the all-in-one **Physics** room is the 3D reference. Both are mirrored into the CLI templates.

### Audio

- `ignit_audio` has a foundation layer that always compiles (buses, settings,
  clips, events, listener/emitter components, diagnostics) and a Kira/cpal
  backend behind the `kira` feature. The facade `audio` feature is default-on.
- Kira stays inside the backend. Gameplay uses `AudioSource`, `AudioListener`,
  `AudioPlayback`, `AudioEvent`, `AudioBusId`, and `AudioSettings`; do not
  expose Kira handles.
- `AudioSystem` runs in the game schedule after gameplay and physics. Register
  `AudioModule` last. The listener is the first enabled `AudioListener`, then
  the `ActiveCamera` entity, then the origin; pose comes from `Position` and
  `Rotation`.
- Spatial sources get a Kira spatial track routed through their bus, with
  distance attenuation, panning, and an optional lowpass. `PlaybackSettings`
  controls loop, volume, rate, distances, and spatialization.
- Clips are path-based (`Audio/Room.ogg`), decoded on the rayon pool, cached in
  `AudioAssets`, and played when ready. `AudioEvent::Play` queues until the
  decode finishes.
- Buses are Master, Music, Sfx, Ui, Ambient, and Voice; custom buses are created
  on first use. `AudioDiagnostics` feeds the Audio debug panel (#1600).
- `AudioDebug` (settings in the searchable Quick Settings menu, physical backquote or controller `L1+R1`; F10 is the Audio panel) draws listener axes, emitter
  spheres, attenuation rings, zone wireframes, and distance lines through
  `AudioDebugLineSegments`.
- `ignit_debug_render::TransformDebug` draws parent/child link lines, node axes,
  named-slot markers, and attachment links through
  `TransformDebugLineSegments`. Its categories live in the **Transforms** group
  in Quick Settings and the Rendering panel; install it alongside `DebugModule`.
- Doppler is opt-in per source (`PlaybackSettings::doppler`) and updates the
  live `playback_rate` from listener/source radial velocity.
- `PhysicsAudioOcclusion` (register after `PhysicsModule3D`) raycasts
  listener-to-emitter line of sight and writes `AudioOcclusionFactor`; the audio
  system smooths it into a per-emitter lowpass and gain.
- `AudioZone` provides sphere/box rooms with reverb presets, isolation, and
  `AudioZoneTrigger` entries. Boxes follow the entity's `Rotation`; emitter
  tracks pre-route to every preset send because Kira cannot add routes later.
- Linux needs ALSA (`libasound2-dev`); Android uses AAudio and needs API 26
  (the CLI default `min_sdk`); iOS activates an `AVAudioSession`.
- HRTF (#1599) is not implemented yet. `docs/audio/architecture.md` is the deep dive.

### Shaders and rendering

- Material shaders are assembled from named WGSL nodes declared by `ShaderDescriptor::nodes`, optional raw source, and variables.
- The preprocessor resolves dependencies and builds the `MaterialShader` pipeline.
- The global registry receives `math`, `engine`, `pbr`, and `world_environment` libraries before module setup.
- Main pass order: shadow → skybox → models → transparent → volumetrics → tonemap → AA. Models use CPU-culled compacted instance buffers when available.
- Volumetrics are opt-in through a `VolumetricSettings` ECS resource. When enabled, a compute pass injects height fog, diffuse environment/sky radiance, and shadowed light scattering into a froxel grid, another pass pre-integrates each froxel column into cumulative in-scattering and transmittance, and a fullscreen pass composites the prefix once per pixel after forward transparency and before tonemapping. Froxel slices are distributed linearly in view-space distance rather than NDC depth. A separate compute pass reprojects and blends previous-frame volumetric history to reduce view-aligned froxel shimmer.
- Anti-aliasing is selected with `AppSettings::anti_aliasing`: `Off`, `Fxaa`, `Smaa` (SMAA 1x), or `Taa`. SMAA quality is selected with `AppSettings::smaa_quality` (`Low`/`Medium`/`High`/`Ultra`); FXAA and SMAA run on the LDR post-chain output. TAA resolves HDR scene color before tonemapping using a per-frame subpixel camera jitter, previous-frame color and depth history, per-object motion vectors from previous-frame instance matrices, disocclusion rejection, and a neighborhood color clamp; history resets on mode changes, resizes, and detected camera cuts. Skinned vertex deformation and blended transparency still use the depth/clamp fallback. 2D, UI, and text render afterward and stay sharp. At runtime, `RenderSettings` is the live AA/quality resource; `ModuleRuntime` applies it each redraw. See `docs/rendering/anti-aliasing.md` for the trade-offs.
- Screen-space reflections are opt-in through `AppSettings::reflections_enabled` / `RenderSettings` and only run for deferred opaque pixels. A full-resolution trace replaces the PBR specular IBL term on polished surfaces (roughness-faded, sharing `calculate_specular_ibl` with the lighting path), and a 1:1 composite writes the HDR target the post chain reads. Screen-space pixels use a stored exact specular IBL term in a separate `Rgba16Float` target that the trace subtracts; planar pixels instead scale the deferred IBL by `1 - planar_weight` and add the mirrored radiance, so `(1 - w)·IBL + w·planar` avoids the subtraction residual around bright lights. Enabling reflections therefore uses `Rgba16Float` scene color, because the 6-bit `Rg11b10Ufloat` alternative quantizes the moon/stars. A `PlanarReflectionSettings` ECS resource adds up to four offscreen mirrored views for planar reflectors (the all-in-one marble floor and vertical platinum panel), removing the camera-frustum limit on those planes; planar passes are desktop-only in the example. See `docs/rendering/reflections.md`.
- Dynamic generated skies use an upper-hemisphere star map (4096×1024 desktop / 2048×512 mobile, 8×8 supersampled) for IBL; the analytic skybox sums a 3×3×3 star-cell neighbourhood for the direct sky so halos are not clipped at cell boundaries. `sample_environment_specular` evaluates the gradient and the moving sun/moon analytically, so the sky clock rewrites only `SkyParams` and the small diffuse cube instead of the full specular cube and its mips. Static generated skies and HDR files keep the full cubemap.
- Clouds are an analytic deck in the generated sky: `CloudLayerParameters` on `GeneratedSkyParameters`, overridden at runtime by the optional `CloudSettings` resource (`CloudMode::Sky`/`Off`). `cloud_layer` in `sky_common.wgsl` (mirrored in `shader_engine/src/wgsl/sky_color.wgsl`) drives the skybox, the analytic specular reflection path, and the analytic diffuse ambient. `wind_speed`/`wind_direction` scroll the deck while a dynamic sky clock runs; `wind_speed = 0` or pausing the clock freezes it. Live edits re-realize the generated environment once the settings settle. See `docs/rendering/clouds.md`.
- Block-compressed textures load from `.dds` files (BC1/BC3/BC5/BC7) or from `TextureDescriptor::Compressed` for in-memory data. `AppContext` requests `TEXTURE_COMPRESSION_BC` when the adapter exposes it; material realization substitutes a neutral 1x1 texture when it does not. DDS is 2D-only, requires block-aligned base extents, and uploads the mip chain stored in the file. See `docs/rendering/compressed-textures.md` for format mappings, mip/row-pitch rules, fallback behaviour, and the KTX2/Basis evaluation.
- 2D, text, and UI have separate renderer paths. Most WGSL is embedded in crates with `include_str!`; the shadow depth shader lives in `Crates/shadow/src/shadow_depth.wgsl`.

### Import pipeline

`ImportQueueResource` holds glTF tasks. `ImporterResource` owns a rayon pool and result channel. `sys_poll_importer` drains results and spawns ECS entities for models, cameras, and lights. The importer supports external/local URIs, inline data URIs, and `KHR_lights_punctual`.

glTF skins and animations are imported into `ignit_animation` clip and skeleton data. Every imported clip is attached as `AnimationClips`; `AnimationPlayer::crossfade` fades between clips and `Skeleton::apply_clips` blends the weighted layers. `sys_animate` advances `AnimationPlayer` components, evaluates skeleton poses, and writes CPU-skinned vertices into each model's skinned vertex buffer before scene extraction.

### UI and 2D

- `ignit_2d` provides shapes, batching, and `Camera2D`.
- `ignit_text` provides SDF glyph atlases and text meshes for 2D/billboards.
- `ignit_renderer` exposes `Renderer2D`, `TextRenderer`, and the legacy `UiRenderer` shim.
- `ignit_ui` is the ECS-native retained UI core. `UiSchedule` systems run after the core schedule and before the game schedule with `&mut World`; widgets are components driven by `UiInputState`/`UiEvent`. The update starts with dock interaction/apply so splitter drags and drop targets see last-frame regions before styles and layout run.
- `ignit_serialization::DocumentFormat` selects RON, JSON, TOML, or YAML from a document path's extension. UI documents, themes, dock layouts, editor projects, and procgeo scenes all use the same dispatch. RON is canonical and the fallback for unknown or missing extensions; documents are saved in the format of the target path.
- `ignit_ui_text` implements `UiTextMeasure` for Taffy and provides the R8 glyph atlas/quads.
- `ignit_ui_render` provides `UiLayerRenderer` (main-submit overlay at `RenderLayer::UI`) and `UiRenderModule`, which installs the UI phase and renderer.
- Dock layouts live in `ignit_ui::dock` (`UiDockLayout`, `UiDockState`, `UiViewportRect`). The viewport is the reserved `__ignit_viewport` window, so it is a normal dock item that can be tabbed, moved, closed, and reopened; `UiDockLayout::viewport_mode` records `Docked`/`Floating`/`Closed`. Docking is opt-in; disabled state keeps the full-window fast path. The UI phase publishes `UiViewportRect`, `ignit_ui_render` writes the physical `SceneViewport`, and the runtime sets the camera aspect and renderer viewport. The renderer clears the surface outside an inset viewport to the theme background, and skips the scene passes when `SceneViewport::visible` is false. With `UiDockState::floating_viewport` the scene renders into an offscreen target that the UI samples through `__ignit_scene_viewport`.
- `ignit_editor` is the headless editor shell; `ignit_ui_editor` implements its `EditorDocument` for `.ui.ron`, `.ui.json`, `.ui.toml`, and `.ui.yaml` and renders the editor with the same UI stack. Preview documents use `spawn_document`, not a separate materialization path.
- `ignit_scene_editor` implements `EditorDocument` for `ignit_procgeo::SceneBuilder`. It edits transforms, shapes, materials, first-class lights, camera, and environment fields; picking uses the active camera and the scene editor uses the docked 3D viewport (or the floating viewport's offscreen target).
- `ignit_editor_app` composes both document types into one process and one `EditorShell`. Its centre view follows the active document kind, and undo/redo stays scoped per document. `EditorAppSettings::toggle_key` makes it a toggleable in-game overlay; `manage_debug_ui` docks the regular debug panels into the editor as optional windows.
- `ignit_ui::menu` provides the resource-driven `UiMenuBar`/`UiMenu`/`UiMenuItem` model, generated menu buttons and nested popups, outside-click/Escape dismissal, hover submenus, and action emission. The editor top bar uses it for File/Edit/Scene/View/Help.
- Quick Settings is a reusable searchable modal owned by `ignit_ui::quick_menu` (registry, `QuickSetting` trait, values, fuzzy filtering) and rendered by `ignit_ui_render`. It opens with the physical Backquote key or controller `L1+R1`, supports mouse/keyboard/controller navigation, and captures all gameplay input while open. `DebugUiModule` registers every debug overlay setting, grouped into Debug render overlay, Physics 3D, Physics 2D, Transforms, Audio, and UI debug; the Rendering panel mirrors the same subsections. Plain `F1` and `F2`–`F7`/`F10` panel keys remain; modifier+F overlay shortcut families and the freeze shortcut are removed.
- `ignit_debug_ui` provides the Performance, ECS, Console, Rendering, Animation, Audio, and Pipeline panels. Rendering exposes AA mode, SMAA quality, active-camera projection, live volumetrics controls, the cloud deck controls, sky-clock controls, screen-space reflection controls, and the debug-overlay toggles including skeleton bones. Pipeline shows a live atlas of every render stage, including the reflection and planar buffers, with GPU timings, channel blending, exposure, and bloom-mip/volume-slice/shadow-layer selection; see `docs/rendering/debug-views.md`. Animation selects and crossfades clips, scrubs playback, and picks a joint for skin-weight visualization. The Audio panel lists sources, mixer state, and zones.
- `ignit_touch_ui` renders a virtual joystick overlay.

### Documentation

- The root `docs/` tree is the mdbook user guide (`book.toml`, `docs/SUMMARY.md`). It is published to GitLab Pages by `.gitlab/docs.yml` when documentation paths change on `main` (and from a manual scheduled `main` pipeline) at <https://ignit-gfx.gitlab.io/Ignit/>. Add new pages to `docs/SUMMARY.md`.
- Book page ownership:
  - **Concept pages** (`docs/concepts/`, including the ECS chapter under `docs/concepts/ecs/`) explain the model with one short example per idea. Keep them clean and send full implementations to the Cookbook.
  - **The Cookbook** (`docs/cookbook/`) is the task lookup: one goal per recipe, complete patterns, variants, and limits. A pattern has one canonical home there; concept pages link to it instead of duplicating the full code.
  - **Coming-from pages** (`docs/coming-from/`) are short orientation maps for Unity, Unreal, Godot, and Bevy. They map concepts, list surprising differences, and link to the concept and Cookbook pages. Their Ignit examples are split into component, entity, and module parts and kept minimal; do not turn these chapters into full tutorials.
  - **Subsystem overviews** (`docs/rendering/README.md`, `docs/physics/README.md`, `docs/audio/README.md`, `docs/ui/README.md`, and so on) cover capabilities, setup, and one quick example; deep dives keep architecture and limits.
- Link internal type names to their docs.rs page where the prose refers to a specific public type, especially in the coming-from and Cookbook pages. When linking to a section overview, use its generated `index.html`, not `README.md`: mdbook serves a directory's README as `index.html`, so a `README.md` link renders as a broken `README.html` link.
- Rustdoc is the detailed API reference and is published to docs.rs for `ignit` and every `ignit_*` crate. The `ignit` facade's `feature_flags` module is the only long-form guide carried in the crate; user-facing guides and deep dives live in the book so prose is not duplicated.
- Every crate inherits `[lints] workspace = true`, including `Examples/`. The root `[workspace.lints.rustdoc]` denies broken intra-doc links, links to private items, bare URLs, invalid HTML tags, and redundant explicit link targets. The root `[workspace.lints.rust]` denies `missing_docs` workspace-wide. `RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps` is part of the pre-commit gate and the `lint:doc` CI job.
- Document public items in their own module. Use a short intra-doc link such as ``[`Type`]`` and add an explicit target only when the label does not resolve; never link to a private item from public documentation.
- Doc examples must compile. Use a plain `rust` fence when the example runs without a GPU or window, `no_run` when it needs a device, event loop, or filesystem, and `text` for pseudo-code or command output. Ignit examples in the book must compile under `mdbook test`; `bash .ci/test-mdbook.sh` builds the required engine dependencies and runs the whole book. Use hidden `# ` lines for imports and unrelated boilerplate rather than leaving a snippet incomplete, and use `rust,ignore` only for comparison code from another engine whose dependency is not in this workspace. Do not leave Rust examples as `ignore` otherwise.
- Feature-gated items in crates with `[package.metadata.docs.rs] all-features = true` use `#[cfg_attr(docsrs, doc(cfg(feature = "…")))]` so docs.rs shows the required feature.
- New public modules and items must ship with doc comments. Do not add crate-level `#![warn(missing_docs)]`, `#[allow(missing_docs)]`, or `#[doc(hidden)]` to avoid the workspace lint; keep existing hidden items only when they are genuinely internal.

### Keeping the three documentation layers in sync

Documentation lives in three layers. Keep each fact in the layer that owns it and cross-link instead of duplicating prose:

- **API and technical definitions → rustdoc / docs.rs.** Update the owning crate's item and module docs when changing public types, fields, methods, traits, feature flags, or behaviour contracts. `Crates/ignit/src/lib.rs` also links the facade's re-exports to the relevant book chapters.
- **User guide and concepts → mdbook (`docs/`).** Update the book when changing how users build, configure, or understand the engine: concepts, workflows, feature overviews, CLI usage, or deep-dive architecture. Do not copy API definitions into the book; mention the type by name and link its docs.rs page. Add new pages to `docs/SUMMARY.md`, update the table of contents in `docs/README.md` when a top-level section changes, and run `bash .ci/run-mdbook.sh build`, `bash .ci/check-docs-summary.sh`, and `bash .ci/test-mdbook.sh`.
- **Overview → `README.md` (and generated crate READMEs).** README is deliberately short. Update it mainly when the feature overview, platform summary, quick start, showcase screenshots, or a new example/template/room changes. Do not add reference material or detailed guides there; link the book or docs.rs instead. After editing `README.md`, run `bash .ci/generate-crate-readmes.sh` and commit the updated `Crates/ignit/README.md` and `Crates/cli/README.md`.

When a change affects more than one layer, update all affected layers in the same merge request and check the cross-links in both directions.

When a feature or public workflow changes, update the documentation in this order: rustdoc for the API contract; the relevant subsystem overview and deep dive; a Cookbook recipe when the change creates or alters a user goal; and a coming-from mapping only when it changes how a familiar engine concept translates to Ignit. If the change moves pages, adds a book section, changes docs tooling, or changes these rules, update this `AGENTS.md` section and the key-files table in the same merge request. Do not leave `AGENTS.md` describing a book structure or docs gate that no longer exists.

---

## 6. Assets, build scripts, and examples

### Assets

Every example owns the assets it needs; there is no repository-wide `Assets/` tree.

| Path | Contents |
|------|----------|
| `Examples/all-in-one/Assets/` | Scene, PBR helmet, animated Fox variants, generated marble textures, and a generated BC1 DDS test sign used by the all-in-one example. |

Asset conversion is driven by the CLI, never by `build.rs`.

- `Examples/all-in-one/Assets/Textures/` holds the generated marble albedo and roughness maps. `cargo run -p template_all_in_one --example generate_marble` regenerates them and `--check` verifies the committed files; `.ci/check-marble-texture.sh` is the CI gate. The CLI embeds copies under `Crates/cli/src/template/app/`.

- `Assets/Sources/` holds authoring inputs: `.blend`, FBX, OBJ, glTF/GLB, DAE, STL, PLY, USD, ABC, and X3D.
- `Assets/Models/` holds finished runtime glTF assets. Files that need no conversion live here directly.
- `ignit convert` scans `Assets/Sources/`, exports to `Assets/Models/`, and also accepts an explicit file or directory. It defaults to GLB; a sibling `<name>.<ext>.toml` can select `gltf` or `gltf+bin`, override the output path, or change Blender export options.
- `ignit build` and `ignit run` convert stale assets before invoking Cargo, Gradle, or `xcodebuild`. `--skip-assets` and `IGNIT_SKIP_ASSET_CONVERSION=1` bypass the check.
- Blender is resolved from `--blender`, `BLENDER`, `[assets] blender_path`, the managed cache, or `PATH`. The CLI can download a pinned LTS build into `<cache>/Ignit/blender`; non-interactive runs need `IGNIT_BLENDER_AUTO_INSTALL=1` or an existing Blender.
- `Assets/Sources/` is excluded from Android APKs and iOS app bundles.
- `cargo build` still does not require Blender or any generated model files.

### Examples

Run from the example directory or from the repository root:

```bash
cd Examples/minimal-3d && cargo run
cd Examples/all-in-one && cargo run
cd Examples/minimal-2d && cargo run
cd Examples/ui && cargo run
cd Examples/editor && cargo run

cargo run -p template_minimal_3d
cargo run -p template_all_in_one
cargo run -p template_minimal_2d
cargo run -p template_ui
cargo run -p ignit_editor_demo
```

The minimal/ui/all-in-one templates install the unified editor overlay with
`F1`; it starts hidden. The standalone `Examples/editor` starts visible and also
uses `F1` to toggle. `F2`–`F7` open the optional debug panel windows; `F8`
opens the shortcut help window.

| Directory | Package | Notes |
|-----------|---------|-------|
| `Examples/minimal-3d` | `template_minimal_3d` | Procedural 3D scene; no asset files. |
| `Examples/all-in-one` | `template_all_in_one` | Scene, glTF, lighting, shadows, billboards, volumetric fog, SMAA, UI, overlays, a walkable physics gallery with switchable third/first/freecam camera, and the 3D **Physics** room. Ships its own minimal `Assets/`. |
| `Examples/minimal-2d` | `template_minimal_2d` | 2D physics showcase: falling props, stacking, character, sensor, and a Quick Settings debug overlay; no asset files. |
| `Examples/ui` | `template_ui` | ECS-native UI showcase: code/RON screens, themes, and widgets. |
| `Examples/editor` | `ignit_editor_demo` | Unified UI and scene editor with document tabs and a shared shell; developer tool. |

**Major-feature showcase rule:** every new big or important user-facing feature
must be added to the all-in-one example in a **new dedicated room**, including a
billboard for the room or feature. Do not fold a major feature into an existing
room just to avoid layout work. If every existing room position is occupied,
extend the gallery layout with another room instead. Update the room labels,
collision/gallery tests, and the mirrored CLI template copy in the same change.

The template app sources are canonical in `Examples/`. The publishable
`ignit-cli` crate carries copies under `Crates/cli/src/template/app/`, and
`.ci/test-templates.sh` checks that they stay in sync.
`Crates/cli/src/template/` also contains platform scaffolding such as Gradle
and Xcode files.

The `ignit` and `ignit-cli` crate READMEs are generated from the root
`README.md` plus `.ci/readme-headers/{ignit,cli}.md` by
`.ci/generate-crate-readmes.sh`. Run it after editing the root README;
the lint workflow checks that the generated files are current.

---

## 7. Tooling and CI

### Ignit CLI (`ignit`)

`Crates/cli` builds the `ignit` binary and is the main entry point for creating and building Ignit projects.

```bash
cargo build -p ignit-cli
cargo run -p ignit-cli -- --help

# Scaffold a project
ignit init my-game --template all-in-one
ignit init my-game --template all-in-one --android --ios

# Add Android or iOS support to an existing project
ignit init-android
ignit init-ios

# Convert authoring assets in Assets/Sources into glTF under Assets/Models
ignit convert
ignit convert Assets/Sources/Props/Crate.fbx
ignit convert --check

# Build and run (desktop is the default); stale assets are converted first
ignit build
ignit build android --release
ignit build ios
ignit run --release
ignit run ios --device "<simulator-udid>"
```

- `init` supports the `minimal-3d`, `all-in-one`, and `minimal-2d` templates and defaults to the published `ignit` crate. The interactive engine-source menu also offers GitLab `main`, the GitHub mirror `main`, a custom git repository, and a local checkout; `--engine-repo`, `--engine-branch`, and `--engine-path` override the menu. `--android` and `--ios` generate the native projects during `init`; otherwise `ignit build`/`ignit run` for those platforms generates them on demand.
- The CLI writes `Ignit.toml` for Android and iOS packaging/deployment settings. Missing SDK and deployment-target values are filled in when `build`/`run` generates a platform project (asked for in a terminal, defaults in non-interactive runs) and written back to `Ignit.toml`. The engine source is recorded in the generated `Cargo.toml`; the optional engine fields in `Ignit.toml` are only defaults for `init`.
- iOS support is simulator-only: `ignit build ios` targets the simulator, `ignit run ios --device` selects a simulator UDID, and physical-device builds and signing are not wired up. Generated iOS app crates need `staticlib` in the `[lib] crate-type`.
- `ignit convert` is the asset pipeline: it walks `Assets/Sources/`, runs Blender headlessly, validates the result, and atomically writes `Assets/Models/`. Per-file `.toml` files configure format, output, and export options. `build`/`run` call the same conversion step first.
- Template app sources live in `Examples/`; publishable copies live in `Crates/cli/src/template/app/` and are checked by `test-templates.sh`. The generators live in `Crates/cli/src/init/`. Platform scaffolding lives in `Crates/cli/src/template/`.
- Generated projects are plain Cargo projects; there is no generated dev shell or direnv setup.
- When changing CLI behavior or templates, test the generated project end to end, not only the CLI crate.

### Nix

`flake.nix` is packaging only: it builds the `ignit` CLI (`nix build .#ignit-cli`, `nix shell .#ignit-cli`, or `nix profile install .#ignit-cli`). It has no dev shell, no pinned toolchain, and no shell hooks; CI and local development use `rust-toolchain.toml` via rustup.

On NixOS, build projects inside a shell that provides the engine's system libraries:

```bash
nix-shell -p cargo pkg-config systemd wayland libxkbcommon vulkan-loader mesa alsa-lib --run 'ignit build'
```

Enable `hardware.graphics` for the Vulkan ICD. Android builds need a container or `programs.nix-ld`, because the CLI-managed SDK/JDK are generic Linux builds.

Keep the flake minimal. If the pinned git dependencies or toolchain drift, prefer fixing the package over reintroducing environment management.

### Cargo configuration

- `.cargo/config.toml` defines linkers for x86_64/aarch64/arm Linux cross targets.
- Release: LTO, `opt-level=3`, one codegen unit, no debug/incremental.
- Dev: `opt-level=1`, thin LTO, 16 codegen units; `wgpu`, `winit`, `hashbrown`, and `cgmath` are bumped to `opt-level=3`.
- Workspace lints live in the root `Cargo.toml` (`[workspace.lints.rust]` and `[workspace.lints.rustdoc]`) and are inherited by every crate through `[lints] workspace = true`; `missing_docs` is denied workspace-wide, and the standard `clippy::all` set is enforced by CI's `cargo clippy -- -D warnings`.

### CI

GitLab runs CI for merge requests and releases. The Forgejo workflows are removed; GitHub keeps its mirror workflows. Do not add branch-push pipelines: `main` is protected and feature branches are checked by their merge-request pipeline.

| System | Files | Behavior |
|--------|-------|----------|
| GitLab (canonical) | `.gitlab-ci.yml`, `.gitlab/*.yml` | MR pipelines run `lint:quick` (README check, UI F16, fmt), `lint:clippy` (clippy, physics feature matrix, optional auto-fix commit), `lint:doc` (rustdoc with `-D warnings`), `lint:templates` when relevant, and `test:smart` (nextest + doctests, scoped to directly changed crates). Tag pipelines build the full desktop matrix (Linux x86_64/aarch64, Windows x86_64/aarch64, macOS aarch64), the Android APKs, and the iOS simulator check; they package artifacts, create the GitLab Release, rebuild the CLI container image, and publish to crates.io after the release succeeds. |
| GitHub (mirror) | `.github/workflows/main.yml`, `.github/workflows/release.yml`, `.github/workflows/release-github.yml` | `main.yml` runs fmt, clippy, the UI `F16` check, UI example smoke builds, and the physics feature matrix. Tests run on pushes and `release/*` pull requests only (`if: github.event_name != 'pull_request' || startsWith(github.head_ref, 'release/')`). The macOS iOS simulator check runs on a `macos-latest` runner. Release tags use `release.yml` → `release-github.yml`. |
| TeamCity (legacy) | `.teamcity/settings.kts` | `cargo fmt --all -- --check`, `cargo clippy -- -D warnings`, `cargo test --no-fail-fast`. |

All CI systems use the toolchain pinned in `rust-toolchain.toml` through rustup. The extra gates that are easy to miss locally are `bash .ci/check-ui-f16.sh`, `bash .ci/test-templates.sh`, `bash .ci/generate-crate-readmes.sh --check`, `bash .ci/test-mdbook.sh`, the `ignit` physics feature matrix, and `.ci/smart-test.mjs --dry-run`.

The Linux merge-request jobs run from `registry.gitlab.com/ignit-gfx/ignit/ci-build:latest` (a lean Rust image). Release jobs that need the arm64 sysroot, mingw, the JDK, or LLVM run from `registry.gitlab.com/ignit-gfx/ignit/ci-release:latest`, which is built from the lean image. Both images are rebuilt from `.gitlab/image.yml`. Same-project merge requests that change `.ci/Dockerfile`, `.ci/Dockerfile.release`, or `rust-toolchain.toml` rebuild them automatically in the `.pre` stage before lint/test; changes to `.gitlab/image.yml` alone, fork merge requests, and web/tag pipelines keep the manual gate, so an untrusted or unrelated pipeline cannot replace the shared tags. If the automatic job was skipped, rebuild them before merging a Dockerfile change, then retry the jobs that pulled the old images. macOS jobs use `saas-macos-medium-m1` with `macos-26-xcode-26` and install Rust and sccache themselves. Windows x86_64 cross-compiles with mingw (`x86_64-pc-windows-gnu`) and Windows ARM64 with `cargo-xwin` (MSVC) on the release image; the native Windows runner is no longer used. Release jobs set `RUSTC_WRAPPER=sccache` and cache `.sccache` plus `target/` per target. The cache keys derive from `Cargo.lock`, so branches with the same lockfile share them, but GitLab's protected-branch cache setting separates tag/main caches from merge-request caches; the first tag after a lockfile change is cold.

### Release artifacts

Release tags (`v*`) run the GitLab release pipeline (`.gitlab/release.yml`) and the GitHub mirror workflow (`.github/workflows/release-github.yml`). Release builds do not run lint or tests; those stay in the merge-request pipelines. A release publishes:

- raw `ignit-cli-<version>-<target>` and `ignit-launcher-<version>-<target>` binaries
- one `ignit-examples-<version>-<target>.tar.gz` (Unix) or `.zip` (Windows) per desktop target containing every example; only `template_all_in_one` carries its runtime assets
- universal `ignit-template-<name>-<version>-universal.apk` files for the Android templates
- `SHA256SUMS`

The GitLab release covers Linux x86_64/aarch64, Windows x86_64/aarch64, macOS aarch64, and the Android templates. The iOS simulator build is a check, not a release artifact. The GitHub mirror keeps its existing desktop matrix (including Intel macOS) and publishes its own release.

GitLab releases are created with `glab` and stored in the generic package registry. Tag pushes to GitLab also rebuild the `ignit-cli` container image in the project registry.

Dependencies are auto-updated by Renovate (`renovate.json`). Whether the GitLab project is onboarded to Renovate is unverified; do not assume dependency-bot merge requests appear there.

### crates.io

The release also publishes to crates.io:

- the `ignit` facade and the `ignit_*` engine crates at the workspace version
- `ignit-cli`, whose binary is named `ignit`
- the windowing fork `ignit-winit`, the only fork this workspace resolves
- archival fork packages `ignit-cryoglyph`, `ignit-cosmic-text`, and the `ignit-iced-*` family, which are released from their own repositories

`Examples/*` are `publish = false`. The CLI templates are vendored under
`Crates/cli/src/template/app` so the `ignit-cli` crate is self-contained;
`.ci/test-templates.sh` keeps the copies in sync with `Examples/`.

Publish in dependency order. crates.io limits new crate names to a small burst
and then one every ten minutes, returning HTTP `429` with a retry timestamp;
retry after that timestamp rather than restarting the release. Use the
`CARGO_REGISTRY_TOKEN` CI/CD variable with `publish-new` and `publish-update`
scopes. Mark it protected and masked, and protect the `v*` tag pattern.

The tag pipeline first runs `release:crates-verify`: a workspace-wide
`cargo publish --workspace --dry-run` that packages and verifies every crate
(Cargo 1.100 resolves unpublished workspace siblings through a temporary local
registry, so a version bump does not break the dry run). The GitLab release is
only created if that passes. After the release succeeds, `publish:crates` runs
automatically with `--no-verify` (the dry run already verified the builds) and
skips versions that are already on crates.io, so a rate-limited or interrupted
run resumes by retrying the job. It publishes only this workspace; the fork
repositories have their own release process.

### WASM

`NOTE-for-WASM.md` documents COOP/COEP headers and the `wasm-threads` feature.
Treat the current WASM status as unverified: `Crates/ecs/src/system/runner.rs` unconditionally rejects `wasm32`, and no WASM target is built in CI.

---

## 8. Gotchas

- **One UI stack.** `ignit_ui`/`ignit_ui_text`/`ignit_ui_render` power both application UI and the debug overlay. Do not add a second widget or overlay stack.
- **Document formats are extension-selected.** `ignit_serialization::DocumentFormat` chooses RON, JSON, TOML, or YAML from the path; unknown or missing extensions fall back to RON. Use `from_source`/`to_source` rather than hand-rolled `ron::` calls when adding document types.
- **Docking is opt-in.** A default `UiDockState` is disabled, so `UiViewportRect` is not published and the scene keeps the full-window path. Enable it with `UiDockState::new`, `restore`, or by setting `enabled`, and set `host` to the root UI ID. `__ignit_viewport`, `__ignit_viewport_window`, and `__ignit_viewport_body` are reserved; `viewport_mode` must agree with the tree (docked means the tree contains the viewport).
- **Taffy is thread-affine.** Taffy 0.16 stores numeric lengths in a tagged `*const ()`; `UiLayoutEngine` asserts only `Send` and lives in a `Mutex`. Keep it on the UI thread.
- **`ignit_resources` is a shim.** It only re-exports types from the fine-grained resource crates.
- **There is no `ignit_shaders` crate.** Use the `ignit_shader_*` family.
- **`ignit_ecs` lives in `Crates/ecs`.**
- **Examples own their assets.** There is no repository-wide `Assets/` tree; the all-in-one example keeps its scene and models under `Examples/all-in-one/Assets/`.
- **Physics is opt-in.** Enable `physics2d` and/or `physics3d` on the `ignit` facade. Registering neither backend must keep Rapier out of the build.
- **Audio is default-on.** The facade `audio` feature compiles Kira/cpal and adds `ignit::audio::AudioModule`; disable default features to build without it. Linux needs ALSA development files (`libasound2-dev`), and a missing output device must stay non-fatal (`AudioStatus::Unavailable`, no-op commands). Android uses cpal’s AAudio backend, so the CLI default Android `min_sdk` is 26; iOS activates an `AVAudioSession` during backend startup.
- **Kira types stay in `ignit_audio`.** Gameplay uses `AudioBusId`, `AudioSettings`, `AudioClipHandle`, `AudioEvent`, and the audio components; do not expose Kira handles through the facade.
- **Audio runs after gameplay.** Register `AudioModule` last; spatial sources read `Position`/`Rotation` and the game schedule drains `AudioEvent`s once per frame.
- **Rapier stays in the backends.** Do not expose Rapier types through gameplay or the facade. Use engine components, `PhysicsPose2D/3D`, `QueryFilter`, and entity-returning queries.
- **World-2D is +Y up.** Screen-space UI is +Y down; use `world_to_screen`/`screen_to_world` rather than flipping axes by hand. 2D physics positions are metres, not pixels.
- **Physics owns dynamic poses.** Do not write a dynamic body's `Transform2D`/`Position` as gameplay intent; use `TeleportRequest2D/3D`. Requests are consumed on the next physics pass.
- **3D models move through `ModelInstances`.** `Position`/`Rotation` alone do not move a root rendered model. Physics writes the selected instance and sets `ModelDirty` only on change. Transform-hierarchy nodes use `LocalTransform` and compose their computed `GlobalTransform` with every instance placement; `Slots` and `Attachment` handle runtime followers, and `propagate_transforms` runs before realization.
- **Fixed sensors need all collision types.** 2D and 3D colliders enable every Rapier collision type so a fixed trigger sees a kinematic character. Do not narrow this without re-testing sensors.
- **`Assets/Sources` is authoring-only.** It is excluded from Android and iOS bundles; finished glTF belongs in `Assets/Models`.
- **The shadow depth shader is embedded.** It lives in `Crates/shadow/src/shadow_depth.wgsl`.
- **iOS is simulator-only.** `ignit build ios` builds for the iOS Simulator, and `ignit run ios --device` takes a simulator UDID, not a physical device. Device builds and code signing are not wired up; macOS with Xcode is required and engine rendering on iOS is not verified yet. iOS app crates need `staticlib` in `[lib] crate-type`.
- **`App` state hooks.** `CombinedModule` forwards `setup` and `register_overlays`, but not per-module `save_state`/`restore_state`/`clear_state`.
- **Compressed textures need adapter support.** `TEXTURE_COMPRESSION_BC` is requested conditionally; direct DDS/BC loads return `UnsupportedFormat` when the adapter lacks it. Material realization uses `Texture::from_descriptor_or_fallback` and substitutes a neutral 1x1 texture. DDS is 2D-only, requires block-aligned base extents, and does not generate mips.
- **CI coverage is uneven.** Linux is the primary target; Windows/macOS/Android/iOS paths exist but are not equally covered. GitLab builds and tests the full desktop/Android matrix plus an iOS simulator check; GitHub keeps its own lint/test and release workflows.

---

## 9. Key files

| File | Purpose |
|------|---------|
| `Cargo.toml` | Workspace members, dependencies, profiles, lints. |
| `rust-toolchain.toml` | Pinned Rust toolchain shared by local and CI. |
| `flake.nix` | Nix package for the `ignit` CLI (no dev shell). |
| `.cargo/config.toml` | Cross-compilation linkers. |
| `Crates/ignit/src/lib.rs` | Facade re-exports. |
| `Crates/cli/src/main.rs` | CLI commands and desktop/Android/iOS dispatch. |
| `Crates/cli/src/init/mod.rs` | Project scaffolding flow. |
| `Crates/cli/src/init/template.rs` | Generated project files (Cargo, config, sources). |
| `Crates/cli/src/assets/` | Blender-backed asset conversion, discovery, validation, and managed Blender installs. |
| `Crates/cli/src/ios/project.rs` | iOS Xcode project generation from `Crates/cli/src/template/ios/project.pbxproj`. |
| `Ignit.toml` | Engine, Android, and iOS project configuration for the CLI. |
| `Crates/app/src/module.rs` | `Module` lifecycle, including the `ui_systems` hook. |
| `Crates/app/src/module_runtime.rs` | Frame loop, schedules, realization, overlays. |
| `Crates/app/src/ui_schedule.rs` | Pre-game `UiSchedule`/`UiSystem` phase. |
| `Crates/ui/src/lib.rs` | UI core entry, resources, update order. |
| `Crates/ui/src/layout_engine.rs` | Taffy bridge and dirty reconciliation. |
| `Crates/ui/src/document.rs` | UI documents, spawning, hot reload, state restoration. |
| `Crates/serialization/src/lib.rs` | Document format detection and RON/JSON/TOML/YAML parsing. |
| `Crates/ui/src/widgets.rs` | v1 widget state machines and paint commands. |
| `Crates/ui_text/src/shape.rs` | cosmic-text shaping/cache and glyph quads. |
| `Crates/ui_render/src/runtime.rs` | Generic window-event conversion and UI update system. |
| `Crates/ui_render/src/renderer.rs` | Batched UI overlay, clipping, textures, glyphs. |
| `Crates/ui/src/dock.rs` | Dock tree, tab strips, splitters, viewport rect, and persistence. |
| `Crates/editor/src/lib.rs` | Headless editor shell entry and exports. |
| `Crates/ui_editor/src/module.rs` | UI editor chrome, preview, canvas, and per-frame editor systems. |
| `Crates/scene_editor/src/document.rs` | Scene `EditorDocument`: outliner, transforms, shapes, materials, lights, camera, environment. |
| `Crates/scene_editor/src/module.rs` | Scene editor chrome, model/light/camera preview spawning, picking, and orbit controls. |
| `Crates/editor_app/src/module.rs` | Unified editor chrome, document tabs, shared panels, and centre switching. |
| `Crates/app/src/systems/realize.rs` | GPU realization for cameras, models, lights, environments. |
| `Crates/app/src/systems/import.rs` | Import queue polling and entity spawning. |
| `Crates/audio/src/engine.rs` | Kira manager, buses, playback, spatial tracks, device fallback, diagnostics. |
| `Crates/audio/src/assets.rs` | Background clip decoding and the `AudioAssets` cache. |
| `Crates/audio/src/components.rs` | `AudioListener`, `AudioSource`, and `AudioPlayback`. |
| `Crates/audio/src/events.rs` | `AudioEvent` and `AudioPlayRequest`. |
| `Crates/audio/src/module.rs` | `AudioModule` resource wiring and system registration. |
| `Crates/audio/src/system.rs` | Listener/emitter reconciliation and diagnostics. |
| `Crates/audio/src/debug.rs` | Listener/emitter/zone overlay through `AudioDebugLineSegments`; categories live in Quick Settings and the Rendering panel. |
| `Crates/debug_render/src/transform_debug.rs` | Transform hierarchy, slot, and attachment debug lines through `TransformDebugLineSegments`; categories live in Quick Settings and the Rendering panel. |
| `docs/README.md`, `docs/SUMMARY.md` | Book index with contents table and mdbook table of contents. |
| `docs/concepts/ecs.md`, `docs/concepts/ecs/` | ECS concept chapter: mental model, data model, systems and queries, commands/events, patterns. |
| `docs/cookbook/` | Goal-based task recipes with complete examples, variants, and limits. |
| `docs/coming-from/` | Short Unity, Unreal, Godot, and Bevy concept maps and comparison examples. |
| `docs/audio/architecture.md` | Audio architecture, backend decision, platforms, and testing. |
| `Crates/ecs/src/world.rs` | ECS world, entities, components, resources. |
| `Crates/ecs/src/system/schedule.rs` | Scheduling, conflict batching, intervals. |
| `Crates/ecs/src/query/query.rs` | Query API. |
| `Crates/ecs_bridge/src/components.rs` | Engine ECS components. |
| `Crates/ecs_bridge/src/transform.rs` | Local/global transform hierarchy, slots, attachments, and propagation helpers. |
| `Crates/ecs_bridge/src/resources.rs` | Engine ECS resources. |
| `Crates/shader_preprocessor/src/registry.rs` | WGSL node registry. |
| `Crates/shader_core/src/lib.rs` | `ShaderDescriptor` and pipeline plumbing. |
| `Crates/texture/src/dds.rs` | DDS header parsing and block-compressed format mapping. |
| `Crates/texture/src/compressed.rs` | Shared block layout, mip-chain length, and compressed upload helpers. |
| `docs/editor/architecture.md` | Unified editor app, panels, viewport, scene documents, controls, limitations. |
| `docs/rendering/compressed-textures.md` | DDS formats, mip/row-pitch rules, adapter fallback, and KTX2 evaluation. |
| `Crates/shader_compute/src/lib.rs` | Compute shader descriptors, bind groups, and pipeline cache. |
| `Crates/animation/src/skeleton.rs` | Skeleton hierarchy and skinning-matrix evaluation. |
| `Crates/app/src/systems/animation.rs` | Animation advancement and CPU skinning. |
| `Crates/renderer/src/renderer.rs` | Pass ordering, models, overlays, 2D/UI/text. |
| `Crates/renderer/src/debug_view.rs` | Render-stage debug views and the pipeline-overview tile atlas. |
| `docs/rendering/debug-views.md` | Stage list, availability, controls, and limitations. |
| `Crates/renderer/src/volumetric.rs` | Froxel injection/composite pipelines for volumetric lighting and height fog. |
| `Crates/renderer/src/reflection.rs` | Screen-space reflection trace and composite pipelines, the mirrored planar pass, and their shared parameters. |
| `Crates/importer_gltf/src/lib.rs` | Async glTF importer, including opt-in collider generation. |
| `Crates/physics/src/pose.rs` | Pose ownership, history, and interpolation shared by both backends. |
| `Crates/physics/src/spring_bone.rs` | Rapier-free VRM-style secondary-motion chains and collision math. |
| `Crates/physics_2d/src/world.rs` | Rapier 2D world: bodies, colliders, queries, events, character, and debug snapshots. |
| `Crates/physics_2d/src/module.rs` | 2D frame system: register, prepare, step, publish, writeback. |
| `Crates/physics_2d/src/debug.rs` | 2D collider/contact overlay through `Renderer2D`. |
| `Crates/physics_3d/src/world.rs` | Rapier 3D world: bodies, colliders, queries, events, character, diagnostics, and debug snapshots. |
| `Crates/physics_3d/src/module.rs` | 3D frame system and selected-instance model writeback. |
| `Crates/physics_3d/src/debug.rs` | 3D collider/contact overlay through `DebugLineSegments`. |
| `docs/physics/2d.md`, `docs/physics/3d.md` | Physics component, query, character, and example guides. |
| `.gitlab-ci.yml` | GitLab pipeline triggers, stages, and shared Linux templates. |
| `.gitlab/image.yml` | CI image rebuild job (automatic on same-project image-input MRs, manual otherwise). |
| `.gitlab/lint.yml` | MR lint jobs: quick checks, clippy with optional auto-fix, template sync. |
| `.gitlab/test.yml` | Smart nextest/doctest job. |
| `.gitlab/release.yml` | Tag/web release matrix, packaging, GitLab Release, and container image. |
| `.gitlab/publish.yml` | crates.io dry-run gate and automatic publish. |
| `.ci/smart-test.mjs` | Changed-crate test selection, JUnit report, and MR summary. |
| `.ci/run-mdbook.sh` | Run mdbook with the pinned tooling fetched on demand. |
| `.ci/test-mdbook.sh` | Build the engine dependencies and run `mdbook test` over all book examples. |
| `.ci/check-docs-summary.sh` | Verify every docs page is listed in `docs/SUMMARY.md`. |
| `.ci/publish-crates.sh` | Workspace dry-run and resumable crates.io publishing. |
| `.ci/Dockerfile`, `.ci/Dockerfile.release` | Lean merge-request image and the release image built from it. |
| `.ci/release/` | Desktop staging, archiving, Android, iOS, and release validation scripts. |
| `.github/workflows/release.yml` | GitHub release entry point (calls `release-github.yml`). |
| `.github/workflows/release-github.yml` | GitHub release build, packaging, macOS desktop build, iOS simulator check, and publish workflow. |
| `.github/workflows/main.yml` | GitHub lint/test. |
| `.teamcity/settings.kts` | TeamCity configuration. |
| `Examples/all-in-one/Assets/Scenes/procgeo_demo.ron` | Procedural scene used by the all-in-one example. |
| `Examples/all-in-one/examples/generate_marble.rs` | Deterministic marble texture generator and `--check` verifier. |

---

## 10. Working on GitLab

### Issue and merge-request flow

1. Read the issue and its milestone before branching.
2. Branch from current `main` as `pr-<issue-number>` (for example issue #123 → `pr-123`). One issue per branch; do not mix unrelated fixes.
3. Reference the issue in the merge-request description with `Closes #<issue-number>`. GitLab closes it on merge, so the phrase is required.
4. Assign the merge request to `@SakulFlee` and copy the milestone from the issue. If the issue has no milestone, leave it empty and say so.
5. Do not merge `main` into the branch to "update" it unless a conflict requires it; keep the history reviewable.
6. Merge commits are the history convention (`Merge branch 'pr-123' into 'main'`). Do not squash unless explicitly asked.
7. Delete the source branch after merge.

### GitLab access

Pushes go over SSH. Everything else — assignee, milestone, labels, pipeline status and job logs — is done through the already-authenticated GitLab web UI with the browser tools. No token is required.

- Open the MR without a token: `git push -u origin pr-<id> -o merge_request.create -o merge_request.target=main -o merge_request.title="..." -o merge_request.remove_source_branch`.
- Then open the MR page in the browser, confirm the assignee is `@SakulFlee`, set the milestone copied from the issue, and use the Pipelines tab for CI state.
- The browser inherits the user's login; never ask for credentials or read them from another tool. If no browser is attached to the session, say so and ask how to proceed.
- A personal access token is optional and should not be requested by default. When supplied, it lives at `~/.opencode/gitlab-pat`, with `${XDG_CONFIG_HOME:-$HOME/.config}/ignit/gitlab-pat` as a fallback; both are mode `600`. It is only for bulk metadata updates or structured reads; never print it, copy it into the repository, or commit it. Use only the permissions the task needs on `ignit-gfx/Ignit` (merge requests, issues/milestones, pipelines).

### Commit and MR hygiene

- Conventional commit subjects with a scope: `feat(editor): …`, `fix(physics): …`, `perf(renderer): …`, `chore(cli): …`, `docs(ui): …`.
- No `Co-authored-by`, `Signed-off-by`, or "Generated with …" trailers for AI.
- Keep generated files out unless the change is specifically about them (crate READMEs, vendored templates, `Cargo.lock`).
- If a change affects `Examples/` template sources, update the vendored copies under `Crates/cli/src/template/app/` and run `bash .ci/test-templates.sh`.

---

## 11. Repository state and known gaps

Audited 2026-12-05 at `b879fe40`. CI migrated to GitLab on 2026-12-06; re-run the checks below before trusting this section.

### Verified baseline

```bash
cargo fmt --all -- --check                          # clean
cargo check -p ignit --no-default-features           # clean
cargo test -p ignit_ecs -p ignit_ui -p ignit_math    # all pass
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps   # clean
```

These do not cover the full workspace. `cargo clippy -- -D warnings` and the full test suite are the real gates but take considerably longer.

### Migration gaps

- The GitLab pipeline is new. Run a full web or API dry-run release (`RELEASE_VERSION=v1.9.0-rc1`) before cutting the next tag; it exercises every platform job without creating a release or publishing crates.
- Forgejo URLs remain only in historical notes; the repository metadata, README, crate READMEs, GitHub pull-request template, and CLI engine-source menu all point at GitLab.
- Windows ARM64 is new and cross-compiled with `cargo-xwin`; verify the produced executables on Windows ARM64 hardware. Windows x86_64 is cross-compiled with mingw (`x86_64-pc-windows-gnu`), matching the historical GNU artifacts.
- Release target caches are large (several GB per target). Watch the project cache storage and eviction; a lockfile change starts a fresh set.
- Hosted macOS runners are beta. Expect occasional queuing and retries.
- The `CARGO_REGISTRY_TOKEN` variable must be protected and masked, and the `v*` tag pattern must be protected, or `publish:crates` cannot read the token.
- The `GITLAB_BOT_TOKEN` project access token (`api` and `write_repository`) enables MR test summaries and the optional lint auto-fix; without it, those steps log and continue.

### Hygiene backlog

- 48 of 52 registered worktrees are stale/prunable (`git worktree prune` cleans the metadata; confirm before running).
- 169 local branches, 157 merged; 12 unmerged, including `fix/693-parallel-system-execution` and `feat/procgeo-model-resolution`. GitLab has 173 branches, partly a different historical set. `main` and all 21 tags agree between hosts.
- `docs/editor/` and `docs/ui/` describe the v1.8 editor work that shipped in that release.
