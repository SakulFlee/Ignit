# Projects and the CLI

The `ignit` CLI manages an Ignit project directory, converts assets, and builds
or runs the app on desktop and mobile. Each project has an `Ignit.toml` at its
root; the CLI finds the project root by searching upward from the current
directory for that file.

## Everyday commands

```shell
ignit init my-game --template all-in-one
cd my-game
ignit run
```

- `ignit init [NAME]` scaffolds a project from a template. It can generate
  Android and iOS projects immediately with `--android` and `--ios`.
- `ignit build [PLATFORM]` builds for `desktop` (the default), `android`, or
  `ios`.
- `ignit run [PLATFORM]` builds and launches the app on a connected device or
  simulator. Pass `--editor` on desktop to start the editor overlay visible.
- `ignit convert` converts authoring files under `Assets/Sources/` into glTF
  under `Assets/Models/`. `ignit build` and `ignit run` do this automatically
  for stale inputs.
- `ignit init-android` and `ignit init-ios` add platform projects to an
  existing project.

Commands and their options are listed in the [CLI reference](../reference/cli.md).
Project settings, including Android and iOS packaging and Blender paths, are
documented in the [Ignit.toml reference](../reference/ignit-toml.md).

## What a generated project contains

A new project is a normal Cargo project:

- `Cargo.toml` depends on the published `ignit` crate and picks the engine
  source recorded during `ignit init`.
- `src/main.rs` and `src/lib.rs` contain the entry point and module code from
  the chosen template. The templates are copies of the runnable examples under
  `Examples/` in the engine repository.
- `Ignit.toml` stores CLI settings. Missing Android or iOS values are filled in
  and written back when a platform project is generated.
- `Assets/Scenes/` holds the scene documents shipped with the template;
  `Assets/Sources/` holds authoring inputs; `Assets/Models/` holds runtime glTF.
  See [Assets and the content pipeline](../concepts/assets.md).
- Android and iOS projects are generated on demand unless created during
  `ignit init`.

Run `ignit build` after changing `Cargo.toml`, and `ignit run` to launch. When
building inside the engine workspace itself, pass `--package` so the CLI knows
which workspace member to build, for example
`ignit build ios --package template_minimal_3d`.

## Keeping assets fresh

`ignit build` and `ignit run` check whether `Assets/Sources/` has stale outputs
and run the conversion step first. Pass `--skip-assets` or set
`IGNIT_SKIP_ASSET_CONVERSION=1` to bypass it. See
[Asset conversion](../reference/assets.md) for Blender discovery, per-file
overrides, and output rules.
