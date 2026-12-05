# Physics platforms and release

## Supported targets

- **Desktop Linux, Windows, macOS**: the primary physics targets. CI checks the
  feature combinations on Linux; GitHub runs the macOS/iOS simulator checks for
  the engine.
- **Android**: Rapier and both backends are pure Rust and build for the Android
  targets. The CLI templates enable the backend they use. Physics is not
  separately exercised on a device in CI.
- **iOS**: simulator builds use the same code. Physical-device builds and code
  signing remain out of scope for the engine.
- **Web/WASM**: no WASM target is built in CI. `Crates/ecs/src/system/runner.rs`
  rejects `wasm32`, so treat WASM physics as unverified. There is no parallel
  physics path to gate; the frame system runs on the ECS schedule.

## Release checks

- `cargo check --workspace --locked` compiles every physics crate during the
  publish workflow.
- The publish workflow also checks `ignit` with both physics features enabled.
- The Forgejo lint and GitHub main workflows check `ignit` with no backend,
  `physics2d`, `physics3d`, and both.
- The physics crates are normal workspace members, so release packaging already
  includes them. Examples are published as `ignit-examples-*` archives; the
  all-in-one archive carries its scene and model assets, and minimal-2d has no
  assets.

## Publishing order

Cargo publishes workspace packages in dependency order. The physics crates sit
between `ignit_physics` and the facade:

1. `ignit_physics`
2. `ignit_physics_2d`, `ignit_physics_3d`
3. `ignit`

Do not publish the backends before `ignit_physics`, and do not publish `ignit`
before its backends. The publish workflow already skips versions that exist on
crates.io so a rate-limit stop can be resumed.
