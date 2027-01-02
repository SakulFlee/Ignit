# CLI reference

`ignit --help` lists all commands. Top-level options are `-h, --help` and
`-V, --version`.

| Command | Purpose |
|---------|---------|
| `ignit init [OPTIONS] [NAME]` | Initialize a new Ignit project |
| `ignit convert [OPTIONS] [PATHS]...` | Convert authoring assets in `Assets/Sources` into runtime glTF |
| `ignit init-android` | Initialize an Android project for an existing Ignit project |
| `ignit init-ios [OPTIONS]` | Initialize an Xcode project for an existing Ignit project |
| `ignit build [OPTIONS] [PLATFORM]` | Build for a platform (defaults to desktop) |
| `ignit run [OPTIONS] [PLATFORM]` | Build, install, and run on a connected device or simulator |

## `ignit init`

Accepts:

- `[NAME]` — project name; prompts when omitted. The project name is decoupled
  from the folder: `--parent-path` and plain `ignit init` derive a lowercase
  slug folder (for example `My Game` becomes `my-game`), while `--project-path`
  sets the folder explicitly. Cargo, crate/library, binary, and default
  Android/iOS package identifiers are also derived from the name (`My-Game`,
  `my_game`, and `com.example.my_game`). Path separators and control characters
  are rejected.
- `--parent-path <PARENT_PATH>` — parent directory that gets a subdirectory
  named after the project.
- `--project-path <PROJECT_PATH>` — exact project directory; mutually exclusive
  with `--parent-path`.
- `-p, --package <PACKAGE>` — package/bundle name such as
  `com.mycompany.mygame`.
- `-t, --template <TEMPLATE>` — `minimal-3d`, `all-in-one`, or `minimal-2d`
  (and `ui` where offered in the menu).
- `--android` / `--ios` — generate those native projects during init (`--ios`
  is macOS only).
- `--engine-repo <ENGINE_REPO>` — custom engine git repository; conflicts with
  `--engine-path`.
- `--engine-branch <ENGINE_BRANCH>` — engine branch used with `--engine-repo`.
- `--engine-path <ENGINE_PATH>` — local engine checkout; conflicts with
  `--engine-repo`.
- `--yes` — skip interactive prompts and default to the crates.io engine.
- `--no-git` — do not initialize a Git repository for the generated project.

The interactive engine-source menu also offers GitLab `main`, the GitHub
mirror, a custom repository, and a local checkout.

## `ignit build` / `ignit run`

Both accept:

- optional `[PLATFORM]` of `desktop`, `android`, or `ios` (default `desktop`),
- `-p, --package <PACKAGE>`,
- `--release`,
- `--skip-assets`,
- `--features <FEATURES>` (space- or comma-separated Cargo features),
- `--no-default-features`, `--all-features`.

`ignit run` additionally accepts:

- `-d, --device <DEVICE>` — device serial, AVD name, or iOS simulator UDID,
- `--skip-build` — install the existing APK without rebuilding,
- `--no-logcat` — do not stream logcat after launch,
- `--editor` — launch the desktop app with its editor overlay visible
  (sets `IGNIT_EDITOR=1` for the app process).

## `ignit convert`

Accepts `[PATHS]...` source files or directories (defaulting to
`Assets/Sources`) plus:

- `--all` — re-convert even up-to-date outputs,
- `--check` — report stale outputs and exit non-zero without converting,
- `--dry-run` — print planned conversions without running Blender,
- `--ignore-unsupported` — skip unsupported files instead of failing,
- `--blender <BLENDER>` — Blender executable,
- `--blender-version <BLENDER_VERSION>` — Blender version to use, for example
  `4.5`.

See [Asset conversion](assets.md) for output layout and per-file configuration.

## `ignit init-android` / `ignit init-ios`

`ignit init-android` takes no options. `ignit init-ios` accepts
`-p, --package <PACKAGE>` (workspace projects only) and `--force` (regenerate
the Xcode project, overwriting the current one).

## Environment variables

- `IGNIT_SKIP_ASSET_CONVERSION=1` — bypass the automatic asset conversion step
  in `build`/`run`.
- `IGNIT_BLENDER_AUTO_INSTALL=1` — allow non-interactive Blender download into
  the cache.
- `BLENDER` — Blender executable path, overridden by `--blender`.
- `IGNIT_EDITOR=1` — start an app that embeds `EditorAppModule` with its editor
  overlay visible (same effect as `ignit run --editor`).
- `IGNIT_EDITOR_OPEN` — path to a scene document opened directly by the
  standalone editor example.
