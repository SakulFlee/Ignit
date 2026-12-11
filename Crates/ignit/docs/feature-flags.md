# Feature flags

The facade enables a small default set. Everything that pulls in platform
integration or a physics backend is opt-in.

| Feature | Default | Effect |
|---------|---------|--------|
| `gamepad_input` | yes | semantic gamepad vocabulary (buttons, axes, ids) |
| `gamepad_input_poll` | yes | polls the gilrs backend every frame; implies `gamepad_gilrs` |
| `gamepad_gilrs` | via `gamepad_input_poll` | desktop gilrs backend; mobile uses platform providers |
| `auto_request_redraw` | yes | requests a redraw when the previous frame finished |
| `physics2d` | no | compiles the Rapier 2D backend and `ignit::physics_2d` |
| `physics3d` | no | compiles the Rapier 3D backend and `ignit::physics_3d` |
| `renderdoc` | no | hooks for RenderDoc captures |

Enable a backend explicitly:

```toml
[dependencies]
ignit = { version = "1.7", features = ["physics3d"] }
# or "physics2d", or both
```

With neither feature, Rapier is not compiled and the `physics_2d` / `physics_3d`
modules are absent. Registering no physics module keeps the backend out of the
frame entirely.

## Sub-crate features

The facade forwards the input features to `ignit_input` and `ignit_app`.
`ignit_ecs` has `wasm-threads` (wasm32 only) and `ignit_app` exposes the same
gamepad and `auto_request_redraw` switches. Depend on the fine-grained crates
only when you need the smaller build; the facade is the supported entry point.

## docs.rs

The four crates with features (`ignit`, `ignit_app`, `ignit_ecs`,
`ignit_input`) declare `all-features = true` in `[package.metadata.docs.rs]`, so
docs.rs documents the full API and annotates feature-gated items with the
feature they require. Locally, use `--all-features` for the same view:

```shell
cargo doc -p ignit --all-features --no-deps
```
