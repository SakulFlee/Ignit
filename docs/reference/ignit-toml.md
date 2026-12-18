# `Ignit.toml` reference

The CLI finds the project root by searching upward from the current directory
for `Ignit.toml`. `ignit init` writes the file; later `build` and `run` commands
read it and fill missing platform values back in, prompting interactively in a
terminal or using defaults in non-interactive runs.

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

## Sections

- **`[ignit]`** — defaults for `init`. The engine source is recorded in the
  generated `Cargo.toml`, so these are not consulted by later builds.
- **`[assets]`** — asset conversion defaults. `--blender` and the `BLENDER`
  environment variable take precedence over `blender_path`. Sources default to
  `Assets/Sources` and outputs to `Assets/Models`.
- **`[android]`** — package name, SDK targets, ABI list, APK mode, NDK version,
  orientation, and optional signing configuration. Missing values are filled in
  when an Android project is generated.
- **`[ios]`** — bundle id, deployment target, and app name. Missing values are
  filled in when an iOS project is generated.

See [Asset conversion](assets.md) and [Platforms](../getting-started/platforms.md)
for how these settings are used.
