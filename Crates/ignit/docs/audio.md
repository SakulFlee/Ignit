# Audio

Ignit ships a spatial audio stack built on Kira and cpal. The `audio` feature is
enabled by default; disable default features to omit the backend entirely.

The deep dive lives in
[`docs/audio/README.md`](https://gitlab.com/ignit-gfx/Ignit/-/blob/main/docs/audio/README.md).

## Install the module

Register `AudioModule` after gameplay and physics so the mixer sees the final
listener and emitter transforms:

```text
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(MyGame)
    .add_module(AudioModule::new())
    .liftoff(event_loop, settings)
```

`AudioModule::new()` opens the default output device. A missing device is
non-fatal: the backend reports `AudioStatus::Unavailable` and audio commands
become no-ops. `AudioModule::disabled()` skips the device for headless tests.

## Play a clip

Clips are paths under `Assets/`:

```text
let request = AudioPlayRequest::new("Audio/room_enter.wav")
    .on_bus(AudioBusId::Sfx)
    .at(Point3::new(30.0, 2.0, 0.0))
    .with_settings(
        PlaybackSettings::new()
            .with_volume(0.85)
            .with_distances(1.0, 12.0),
    );

events.send(AudioEvent::Play(request));
```

Playback starts immediately when the clip is decoded, or queues until the rayon
decode task finishes. Entity-targeted requests can be paused, resumed, stopped,
seeked, faded, and volume/rate-adjusted with later `AudioEvent`s.

`AudioAssets` caches decoded clips. `AudioClipState` reports `Unloaded`,
`Pending`, `Loaded { duration }`, or `Failed { error }`.

## Emit spatial audio

Add `AudioSource` and `Position` to an entity:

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

The listener is the first enabled `AudioListener` entity, then the
`ActiveCamera` entity, then the world origin. Listener pose comes from
`Position` and `Rotation`. Sources without a position, or with
`spatial = false`, play on their bus without spatialization. Spatial panning
applies up to +3.5 dB of loudness compensation at full strength so 100% volume
stays close to non-spatial playback.

Opt-in binaural rendering is available per source with
`PlaybackSettings::with_hrtf(HrtfSettings::new().with_enabled(true))`. The
built-in measured SADIE II profiles (Low/Medium/High) add elevation and
front/back cues and replace Kira's left/right panning for that source; a custom
`.hrir` sphere can be supplied with `HrtfSettings::with_profile`. Invalid
profiles fall back to Kira panning.

The engine writes `AudioPlayback { state, position, duration }` on the emitter
every frame.

## Mixer

The built-in buses are `Master`, `Music`, `Sfx`, `Ui`, `Ambient`, and `Voice`.
Custom buses are created on first use:

```text
engine.set_bus_volume(AudioBusId::Music, 0.35)?;
engine.set_bus_volume("dialogue", 0.8)?;
```

`AudioSettings` holds the master volume and mute state. `AudioDiagnostics`
reports backend status, bus volumes, listener presence, active/dropped voices,
and loaded/failed clips. The all-in-one **R11** room demonstrates a looping
spatial source, a moving HRTF beacon with a broadband click test track, and an
entry chime.

## Platforms

Linux needs ALSA development files (`libasound2-dev` / `alsa-lib`). Android uses
cpal's AAudio backend and requires API 26; the CLI defaults `min_sdk` to 26. iOS
activates an `AVAudioSession` with the `Ambient` category, which respects the
silent switch.

## Current limits

- HRTF is opt-in per source with built-in measured SADIE II profiles or a
  custom `.hrir` sphere; head tracking and personalized profiles are not
  supported.
- Doppler is opt-in per source (`PlaybackSettings::with_doppler(true)`).
- Occlusion needs `PhysicsAudioOcclusion` after the 3D physics module.
- Zones support sphere/box containment (boxes follow entity rotation), reverb
  presets, isolation, and entry triggers; portals and propagation between
  zones are not implemented.
- Music is decoded in memory; streaming from `AssetSource` is not implemented.
- One primary listener.
