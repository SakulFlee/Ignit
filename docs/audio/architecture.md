# Audio architecture

Ignit's audio stack is split into a small, always-compiled foundation crate and
an opt-out Kira/cpal backend. Games use ECS components and events; Kira handles
decoding, mixing, spatialization, and the output device.

```toml
[dependencies]
ignit = "1.9"
```

The facade's `audio` feature is enabled by default. Disable default features to
build without a device:

```toml
[dependencies]
ignit = { version = "1.9", default-features = false, features = [
    "gamepad_input",
    "gamepad_input_poll",
    "auto_request_redraw",
] }
```

## Why Kira and cpal

There is no universally adopted "Vulkan of audio". OpenAL is the closest legacy
API, but its Rust bindings are unmaintained, it needs a native runtime on every
platform, and its Android story is weak. Ignit uses:

- **cpal** for the cross-platform device layer: WASAPI, CoreAudio, ALSA, and
  AAudio.
- **Kira** for decoding, mixer tracks, spatial tracks, sends/effects, tweening,
  and playback control.

Both are MIT/Apache-2.0. Kira is pinned to the `0.12` minor and its types stay
inside `ignit_audio`; gameplay never touches a Kira handle.

### What Kira does and does not do

| Capability | Status |
| --- | --- |
| Distance attenuation, listener-relative panning | yes |
| Distance-driven lowpass | yes (`PlaybackSettings::lowpass`) |
| Mixer buses, master volume, mute, fades | yes |
| Looping, seek, playback rate, volume | yes |
| HRTF / binaural rendering | yes (opt-in per source) |
| Wall occlusion | yes, with `PhysicsAudioOcclusion` |
| Doppler pitch shift | yes (opt-in per source) |
| Room zones | yes; portals and propagation are not implemented |

## Architecture

```text
Gameplay / physics / animation
        |  Position, Rotation, AudioEvent
        v
AudioSystem (game schedule, after gameplay/physics)
  reconcile listener + emitters
  poll clip decoding
  queue one-shots, update spatial tracks
        |
        v
AudioEngine (ignit_audio, Kira)
  tracks / spatial tracks / buses / sends / effects
        |
        v
cpal device (WASAPI / CoreAudio / ALSA / AAudio)
```

The backend runs on its own audio thread. `AudioSystem` is a thin command
dispatcher; it does not run DSP on the game thread.

## Getting started

Register the module **after** gameplay and physics so the mixer sees the final
frame transforms:

```text
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(MyGame)
    .add_module(AudioModule::new())
    .liftoff(event_loop, settings)
```

`AudioModule::new()` opens the default device. A missing device is non-fatal:
the engine reports `AudioStatus::Unavailable`, logs once, and every audio
command becomes a no-op. `AudioModule::disabled()` skips the device entirely,
which is useful for headless tests.

## Clips and playback

Clips are addressed by a path relative to `Assets/`:

```text
let clip = AudioClipHandle::new("Audio/explosion.ogg");
```

Handles are cheap, path-based, and can be created before decoding starts.
`AudioAssets` decodes on the rayon pool, caches the result, and deduplicates
concurrent requests. `AudioClipState` reports `Unloaded`, `Pending`,
`Loaded { duration }`, or `Failed { error }`.

### Clip analysis and inspection

Decoding also produces a bounded `AudioAnalysis` on the rayon worker: a
waveform peak envelope (`minimums`/`maximums` buckets) and a small linear
spectrogram (short-time frequency bins normalized to `0.0..=1.0`). The
analysis helpers live in the always-compiled `ignit_audio::analysis` foundation
module and accept mono samples or an indexed sample closure, so they work
without a device or the `kira` feature.

`AudioModule` installs the shared `AudioInspection` resource. The audio system
syncs each cached clip's `AudioAnalysisState` (`Pending`, `Ready`, or `Failed`)
into it and ensures an editor-previewed clip decodes for visualization even
when no output device is active. Editors publish the previewed clip with
`AudioInspection::set_preview`; UI crates render the waveform/spectrogram
without depending on Kira types. The debug Audio panel shows the detailed
waveform and spectrogram for the previewed clip or selected `AudioSource`, and
the Project Explorer card shows a compact waveform strip while previewing.

Start a one-shot through the event queue:

```text
events.send(AudioEvent::Play(
    AudioPlayRequest::new("Audio/room_enter.wav")
        .on_bus(AudioBusId::Sfx)
        .at(Point3::new(30.0, 2.0, 0.0))
        .with_settings(
            PlaybackSettings::new()
                .with_volume(0.85)
                .with_distances(1.0, 12.0),
        ),
));
```

Playback starts when the decode finishes; a request queued while the clip is
still `Pending` is retried automatically.

Entity-targeted playback can be controlled later:

| Event | Effect |
| --- | --- |
| `Pause(entity)` / `Resume(entity)` | pause or resume one retained voice |
| `Stop(entity)` | stop and release the voice |
| `Seek { entity, position }` | seek to seconds |
| `SetVolume { entity, volume, fade }` | linear volume with an optional fade |
| `SetPlaybackRate { entity, rate, fade }` | speed and pitch |
| `SetBusVolume { bus, volume, fade }` | mixer bus volume |
| `FadeOut { entity, duration }` | fade to silence and stop |

## Spatial sources

Add `AudioSource` and a `Position` to an emitter:

```text
ecs.spawn_bundle((
    AudioSource::new("Audio/room_ambience.wav")
        .on_bus(AudioBusId::Ambient)
        .with_settings(
            PlaybackSettings::new()
                .with_looping(true)
                .with_volume(0.5)
                .with_distances(1.5, 16.0),
        ),
    Position(Point3::new(30.0, 2.0, 0.0)),
));
```

The listener is resolved in this order:

1. The first enabled `AudioListener` component.
2. The entity in the `ActiveCamera` resource.
3. The world origin with identity rotation.

Listener pose comes from the entity's `Position` and `Rotation` components.
`AudioSource` without a `Position`, or with
`PlaybackSettings::spatial = false`, plays on its bus without spatialization.

Each spatial source gets a Kira spatial track routed through its bus. The track
applies:

- Distance attenuation between `min_distance` and `max_distance`.
- Left/right panning scaled by `spatialization_strength`. Spatial voices apply
  up to +3.5 dB of loudness compensation at full panning strength to offset
  Kira's mono fold-down and ear panning.
- An optional distance-driven lowpass (`lowpass = true`).
- Optional Doppler shift from the listener/source radial velocity
  (`doppler = true`). `doppler_strength`, `speed_of_sound` (343 m/s), and
  `max_doppler_ratio` tune it; it is off by default.
- Optional binaural HRTF rendering (`PlaybackSettings::hrtf`), described
  below.

`AudioPlayback { state, position, duration }` is written to the emitter entity
every frame for UI and gameplay.

## HRTF and binaural rendering

HRTF is off by default. Enable it per source:

```text
use ignit::audio::{HrtfQuality, HrtfSettings};

PlaybackSettings::new().with_hrtf(
    HrtfSettings::new()
        .with_enabled(true)
        .with_quality(HrtfQuality::Medium),
);
```

The built-in profiles are compact spherical subsets of the measured SADIE II
D1/KU100 dataset (48 kHz, Apache-2.0; provenance and license are in
`Crates/audio/assets/NOTICE`). `HrtfQuality::Low` uses a 42-vertex sphere with
64-tap impulse responses, `Medium` a 162-vertex sphere with 128 taps, and
`High` a 162-vertex sphere with 256 taps. SADIE II does not measure below
about -60 degrees elevation; those bottom vertices are filled from the nearest
measured kernels so the mesh stays closed.

Set `HrtfSettings::with_profile("Audio/profile.hrir")` to load a custom binary
HRIR sphere in the `hrtf` crate's format instead. If a custom profile cannot
be read or parsed, the engine logs a warning and keeps Kira's panning path.

When HRTF is active, the spatial track sets Kira's panning strength to zero so
the source is not double-panned. Distance attenuation, zone sends, occlusion,
Doppler, and the optional distance lowpass still apply. The effect is a custom
Kira `Effect` attached with `add_built_effect`; it runs `hrtf::HrtfProcessor`
overlap-save FFT convolution. The game thread resolves the listener-relative
direction from `Position` and `Rotation` each frame and publishes a coherent
`(right, up, front)` vector through a lock-free sequence lock. `init` parses
and resamples the profile and plans the FFTs on the caller thread; `process`
uses only preallocated buffers (129-frame processing blocks, a fixed output
FIFO with constant 129-frame latency, and fixed history buffers) and performs
no heap allocation or locking.

Release-build CPU cost per active voice on a desktop x86_64 machine (measured
with `cargo test --release -p ignit_audio hrtf_cpu_cost_benchmark -- --ignored
--nocapture`):

| Quality | Cost per 1 s of audio | Share of one core |
| --- | --- | --- |
| Low | 1.09 ms | 0.11% |
| Medium | 1.29 ms | 0.13% |
| High | 1.82 ms | 0.18% |

The values scale with voice count and vary by CPU. A practical desktop budget
is up to 32 High or 64 Medium HRTF voices before HRTF convolution alone uses
around 6-8% of one core; prefer Low on mobile and keep HRTF off for distant or
background emitters.

## Occlusion

Add `PhysicsAudioOcclusion` after the 3D physics module. It casts one ray from
the listener to every spatial `AudioSource`, excludes the source collider, and
writes an `AudioOcclusionFactor` component (`1.0` clear, `0.0` blocked). The
audio system smooths that factor and drives a per-emitter lowpass and volume
gain.

```text
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(PhysicsAudioOcclusion::new())
    .add_module(MyGame)
    .add_module(AudioModule::new())
```

`PlaybackSettings` exposes `occlusion` (default on), `occlusion_lowpass`
(default 800 Hz), and `occlusion_gain` (default 0.35). Without the physics
module, or without a physics world, the factor stays clear and audio works
normally. The audio crate never depends on Rapier.

## Mixer and buses

The built-in buses are `Master`, `Music`, `Sfx`, `Ui`, `Ambient`, and `Voice`.
Custom buses are created on first use:

```text
engine.set_bus_volume(AudioBusId::Music, 0.35)?;
engine.set_bus_volume("dialogue", 0.8)?;
```

`AudioSettings` holds the master volume and mute state as an ECS resource. The
system applies it every frame. `AudioDiagnostics` reports the backend status,
master volume, bus count and volumes, listener presence, active/dropped voices,
and loaded/failed clips.

## All-in-one demo

`Examples/all-in-one` has an audio room in **R11** (the empty first-row room at
`x: 25..35, z: -5..5`):

- A looping HRTF spatial pad orbits the room on a blue beacon.
- A looping high-frequency HRTF click track (`Audio/hrtf_ping.wav`) shares the
  beacon position, making front/back and elevation cues easy to hear.
- Entering the room sends a one-shot chime through the non-HRTF panning path.
- Walking around the source pans it and changes its front/back timbre;
  leaving the room attenuates it.

Run it from the repository root:

```shell
cd Examples/all-in-one
cargo run
```

## Platform notes

| Platform | Requirement |
| --- | --- |
| Linux | ALSA development files (`libasound2-dev`, `alsa-lib`). cpal uses ALSA even when PipeWire or PulseAudio is the server. |
| Windows | WASAPI; no extra setup. |
| macOS | CoreAudio; no extra setup. |
| Android | cpal uses AAudio, which requires **API 26**. The CLI defaults `min_sdk` to 26. |
| iOS | The backend activates an `AVAudioSession` with the `Ambient` category, which mixes with other audio and respects the silent switch. iOS is simulator-only in the current pipeline. |

## Testing

The audio crate is testable without hardware:

```shell
cargo test -p ignit_audio
```

Tests cover the amplitude/decibel conversion, bus and settings behaviour, clip
decoding from generated WAV data, the async cache, listener resolution,
HRTF impulse/left-right/front-back/elevation cues and arbitrary block lengths,
and system wiring. Device tests and the HRTF CPU benchmark are marked
`#[ignore]`:

```shell
cargo test -p ignit_audio -- --ignored
```

The all-in-one example also decodes its committed clips in a headless test and
has an ignored device test for the ambience source.

Manual checklist:

- [ ] Walk around the R11 source and confirm panning follows the direction.
- [ ] Confirm the orbiting HRTF pad has clear left/right separation and that
      the broadband HRTF ping clicks change front/back/elevation timbre as the
      beacon orbits, while the chime keeps the non-HRTF panning path.
- [ ] Walk away and confirm distance attenuation and muffling.
- [ ] Enter the room and confirm the chime plays once per entry.
- [ ] Pause/resume/seek/volume/rate through `AudioEvent` and confirm the
      `AudioPlayback` snapshot changes.
- [ ] Start on a machine without an output device; confirm one warning and a
      running app.
- [ ] Check master/bus volume changes are reflected in `AudioDiagnostics`.

## Zones and rooms

`AudioZone` marks a sphere or a box around an entity's `Position`. Boxes
follow the entity's `Rotation` and spheres are rotation-invariant.
Each zone selects an acoustics preset (`Outdoor`, `SmallRoom`, `Hall`, `Cave`,
`Muffled`) and can muffle sources outside it with `isolation` and
`audible_outside`.

- Emitters inside a zone route to that preset's reverb send. The engine creates
  every emitter track with silent routes to all presets, then crossfades the
  active send because Kira cannot add routes after a track is created.
- The listener's zone is resolved by priority, then volume. Entering or leaving
  publishes `AudioZoneEvent`.
- `AudioZoneTrigger` can play a clip on entry (`Once`), on every entry with a
  cooldown (`EveryEnter`), or loop while inside (`LoopWhileInside`).
- Sources outside the listener's zone are muffled by `isolation`; set
  `audible_outside = false` to silence them entirely.
- The F10 Audio panel lists the listener's active zone and each zone's shape,
  acoustics, isolation, trigger mode, and membership, alongside the
  waveform/spectrogram visualization of the previewed or selected clip.
- Zone isolation muffle works for spatial sources even when
  `PlaybackSettings::occlusion` is disabled; the line-of-sight factor is then
  ignored.
- Portals between zones are not implemented.

The all-in-one R11 room is a `Hall` zone with isolation and an `EveryEnter`
chime trigger.

Procedural scene documents can author the same sources, zones, and triggers
through `ignit_procgeo::scene::{SceneAudioSource, SceneAudioZone,
SceneAudioTrigger}`. The scene editor lists and edits them and spawns preview
`AudioSource`/`AudioZone` entities so their markers and trigger volumes appear
in the viewport. Consumers map the plain scene fields onto `AudioSource`,
`PlaybackSettings`, `AudioZone`, and `AudioZoneTrigger` in their spawn path.

## Debug overlay

`AudioDebug` draws the listener axes, emitter spheres, min/max distance rings,
zone boundaries, and a listener-to-emitter line coloured by distance. Zone
wireframes are tinted by acoustics preset. It is off by default and its master
switch, listener, emitter, distance-ring, and zone categories live in the
quick settings menu (physical backquote key or controller `L1+R1`) and the
debug UI Rendering panel. The Audio panel keeps plain **F10**.
`AudioDebugSettings` exposes the categories and sizes.
The lines use `AudioDebugLineSegments`, which the debug renderer combines with
the physics overlay's `DebugLineSegments`.

## Future work

- **HRTF:** head tracking, personalized profiles, ambisonics, and
  room/occlusion-aware HRTF are not implemented.
- **Streaming:** `AudioAssets` currently decodes whole files. Streaming music
  needs an asset reader API; `AssetSource` only exposes `read_bytes`.
