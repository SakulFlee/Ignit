# Audio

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
platform, and its Android/WASM story is weak. Ignit uses:

- **cpal** for the cross-platform device layer: WASAPI, CoreAudio, ALSA,
  AAudio, and WebAudio.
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
| HRTF / binaural rendering | no; tracked in #1599 |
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
cpal device (WASAPI / CoreAudio / ALSA / AAudio / WebAudio)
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

`AudioPlayback { state, position, duration }` is written to the emitter entity
every frame for UI and gameplay.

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

- A looping spatial pad orbits the room on a blue beacon.
- Entering the room sends a one-shot chime.
- Walking around the source pans it; leaving the room attenuates it.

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
| Web | cpal has a WebAudio backend, but Ignit's WASM target is unverified. |

## Testing

The audio crate is testable without hardware:

```shell
cargo test -p ignit_audio
```

Tests cover the amplitude/decibel conversion, bus and settings behaviour, clip
decoding from generated WAV data, the async cache, listener resolution, and
system wiring. Device tests are marked `#[ignore]`:

```shell
cargo test -p ignit_audio -- --ignored
```

The all-in-one example also decodes its committed clips in a headless test and
has an ignored device test for the ambience source.

Manual checklist:

- [ ] Walk around the R11 source and confirm panning follows the direction.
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
  acoustics, isolation, trigger mode, and membership.
- Zone isolation muffle works for spatial sources even when
  `PlaybackSettings::occlusion` is disabled; the line-of-sight factor is then
  ignored.
- Portals between zones are not implemented.

The all-in-one R11 room is a `Hall` zone with isolation and an `EveryEnter`
chime trigger.

## Debug overlay

`AudioDebug` draws the listener axes, emitter spheres, min/max distance rings,
zone boundaries, and a listener-to-emitter line coloured by distance. Zone
wireframes are tinted by acoustics preset. It is off by default and toggles
with **Shift+F10** (the Audio panel keeps plain **F10**); `AudioDebugSettings`
exposes the categories and sizes.
The lines use `AudioDebugLineSegments`, which the debug renderer combines with
the physics overlay's `DebugLineSegments`.

## Future work

- **HRTF (#1599):** a custom Kira `Effect` behind `add_built_effect`, with the
  listener-relative direction published through lock-free state.
- **Streaming:** `AudioAssets` currently decodes whole files. Streaming music
  needs an asset reader API; `AssetSource` only exposes `read_bytes`.
- **Editor placement:** audio sources and zones are not yet authorable in the
  scene editor or procgeo documents.
