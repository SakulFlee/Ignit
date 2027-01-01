# Feature flags

The `ignit` facade enables a small default set. Physics backends are opt-in;
audio is default-on and can be disabled.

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

Enable a physics backend explicitly:

```toml
[dependencies]
ignit = { version = "1.9", features = ["physics3d"] }
# or "physics2d", or both
```

With neither physics feature, Rapier is not compiled and the `physics_2d` /
`physics_3d` modules are absent.

Audio is enabled by default. Many Linux builds need the ALSA development package
(`libasound2-dev` on Debian/Ubuntu, `alsa-lib` on NixOS). For a headless or
server build without a device:

```toml
[dependencies]
ignit = { version = "1.9", default-features = false, features = [
    "gamepad_input",
    "gamepad_input_poll",
    "auto_request_redraw",
] }
```

The detailed reference, including sub-crate features and docs.rs behaviour, is
the [`feature_flags` module on docs.rs](https://docs.rs/ignit/latest/ignit/feature_flags/index.html).
