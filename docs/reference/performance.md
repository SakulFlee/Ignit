# Performance reporting

Ignit can write a CSV report with one row per one-second timing window. The same
window feeds the FPS, timing, and cache-counter lines in the console, but the
CSV path is independent and can be enabled on its own.

The runtime default is profile-aware:

- **Debug:** CSV capture is on by default. Set `IGNIT_PERF_CSV=0` to opt out.
- **Release:** CSV capture is off by default. Set `IGNIT_PERF_CSV=1` to opt in
  without rebuilding.
- `IGNIT_PERF_CONSOLE=1` independently enables console summaries in either
  profile.

## Render scale and performance target

The 3D scene can render at an internal resolution smaller than the window
surface. The tonemap/anti-aliasing pass stretches the result back to the
surface; 2D, UI, and text overlays stay at native resolution.

`AppSettings` and the live `RenderSettings` resource expose:

- `render_scale` — fixed internal scale (`1.0`, `0.75`, `0.5`, `0.25`, …),
- `adaptive_render_scale` — tune the scale once per FPS window,
- `target_fps` — frame rate the adaptive controller tries to hold,
- `fps_limit` — optional runtime frame cap,
- `min_render_scale` / `max_render_scale` — adaptive bounds (default `0.25` /
  `1.0`).

```rust
# extern crate ignit;
use ignit::app::AppSettings;

let settings = AppSettings {
    target_fps: 30,
    adaptive_render_scale: true,
    ..AppSettings::default()
};
```

Adaptive scaling is off by default on desktop and on by default on Android and
iOS. The target is capped to the reported display refresh rate and to
`fps_limit` when VSync is disabled. The runtime lowers the scale immediately
but raises it only after four consecutive timing windows meet the target and
the next step is predicted to still meet it. Every scale change is logged and
recorded in the next CSV row.

The Rendering debug panel exposes adaptive scaling, target FPS, fixed
`1x`/`0.75x`/`0.5x`/`0.25x` presets, and the runtime frame cap. The limiter
ignores the frame cap while VSync is enabled, because presentation is already
paced by the compositor. Each CSV row records the active `fps_limit`.

Raw FPS is only comparable when native surface resolution, internal render
resolution, and refresh rate match. On Android, winit does not expose a refresh
rate; Ignit falls back to the Java `Display.getRefreshRate()` value captured at
startup, then to ADPF's preferred update rate.

## Enable CSV capture from the debug UI

1. Start the app with the debug UI available. Debug builds include it by
   default; release builds need `DebugUiModule::new().allow_in_release(true)`.
2. Press **F1** to open the debug panels.
3. Open **Performance** and enable **Write performance CSV**.
4. Optionally enable **Log FPS, timings & cache counters** for console output.

The file is created when the switch is enabled; disabling and re-enabling
truncates and starts a new file. A metadata sidecar is written next to it:

```text
Logs/performance.csv
Logs/performance_meta.json
```

The runtime uses the process working directory as storage root, and the panel
shows both paths. Copy both files together when sharing a capture; the metadata
records hardware, display, and renderer settings.

## Enable from code

```rust
# extern crate ignit;
use ignit::ecs::World;
use ignit::ecs_bridge::PerformanceLogConfig;
use ignit::wgpu::{Device, Queue};
use ignit::app::Module;
use ignit::ecs::System;

struct PerformanceLogging;

impl Module for PerformanceLogging {
    fn setup(
        &self,
        ecs: &mut World,
        _device: &Device,
        _queue: &Queue,
    ) -> Vec<Box<dyn System>> {
        ecs.insert_resource(PerformanceLogConfig {
            console: false,
            csv: true,
        });
        vec![]
    }
}
```

Add the module after the runtime's default setup so it overrides
`PerformanceLogConfig::for_current_build()` (CSV on in debug, off in release).

## Retrieve the CSV

On desktop the file is under the working directory of the process:

| How the app was started | Typical path |
|-------------------------|--------------|
| `cargo run -p template_all_in_one` from the repository root | `<repo>/Logs/performance.csv` |
| `cd Examples/all-in-one && cargo run` | `Examples/all-in-one/Logs/performance.csv` |
| `ignit run` from a generated project | `<project>/Logs/performance.csv` |

On Android, pull the file from the app's storage with `adb`; on iOS use Xcode
or the simulator's app container. The repository's `PERFORMANCE_REPORTING.md`
has the full platform instructions and describes the bundled analysis notebook.
