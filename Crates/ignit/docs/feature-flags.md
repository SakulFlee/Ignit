# Feature flags

The facade enables a small default set. Physics backends are opt-in; audio is
default-on and can be disabled.

| Feature | Default | Effect |
|---------|---------|--------|
| `gamepad_input` | yes | semantic gamepad vocabulary (buttons, axes, ids) |
| `gamepad_input_poll` | yes | polls the gilrs backend every frame; implies `gamepad_gilrs` |
| `gamepad_gilrs` | via `gamepad_input_poll` | desktop gilrs backend; mobile uses platform providers |
| `auto_request_redraw` | yes | requests a redraw when the previous frame finished |
| `audio` | yes | compiles the Kira/cpal backend and `ignit::audio::AudioModule` |
| `physics2d` | no | compiles the Rapier 2D backend, `ignit::physics_2d`, and the editor's 2D physics preview |
| `physics3d` | no | compiles the Rapier 3D backend, `ignit::physics_3d`, and the editor's 3D physics preview |
| `renderdoc` | no | hooks for RenderDoc captures |

Enable a backend explicitly:

```toml
[dependencies]
ignit = { version = "1.9", features = ["physics3d"] }
# or "physics2d", or both
```

With neither feature, Rapier is not compiled and the `physics_2d` / `physics_3d`
modules are absent. Registering no physics module keeps the backend out of the
frame entirely. See the [Physics guide](https://ignit-gfx.gitlab.io/Ignit/physics/)
for the backends and component model.

## Audio

`audio` is enabled by default. The Kira/cpal backend links the platform device
layer, which needs ALSA development files on Linux (`libasound2-dev` on Debian
and Ubuntu, `alsa-lib` on NixOS). A machine without an output device still runs:
the backend reports `AudioStatus::Unavailable` and audio commands become no-ops.

On Android, cpal uses AAudio, which requires API 26; the CLI defaults the
Android `min_sdk` to 26. On iOS the backend activates an `AVAudioSession`
(`Ambient`, which respects the silent switch) before creating the audio unit.

Disable the backend for headless or server builds:

```toml
[dependencies]
ignit = { version = "1.9", default-features = false, features = [
    "gamepad_input",
    "gamepad_input_poll",
    "auto_request_redraw",
] }
```

## Sub-crate features

The facade forwards the input features to `ignit_input` and `ignit_app`.
`ignit_ecs` has `wasm-threads` (wasm32 only) and `ignit_app` exposes the same
gamepad and `auto_request_redraw` switches. Depend on the fine-grained crates
only when you need the smaller build; the facade is the supported entry point.

## docs.rs

The crates with features (`ignit`, `ignit_app`, `ignit_audio`, `ignit_ecs`,
`ignit_input`) declare `all-features = true` in `[package.metadata.docs.rs]`, so
docs.rs documents the full API and annotates feature-gated items with the
feature they require. Locally, use `--all-features` for the same view:

```shell
cargo doc -p ignit --all-features --no-deps
```
