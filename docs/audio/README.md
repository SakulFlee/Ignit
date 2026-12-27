# Audio overview

Ignit ships spatial audio built on [Kira](https://github.com/tesselode/kira)
for playback and DSP and [cpal](https://github.com/RustAudio/cpal) for the
device layer. Audio is enabled by default through the facade's `audio` feature;
disable default features to build without a device.

The stack is split into an always-compiled foundation (buses, settings, clip
handles, events, listener/emitter components, diagnostics) and an opt-out
Kira/cpal backend behind the `audio` feature. Gameplay touches only the
foundation types; Kira handles stay inside `ignit_audio`.

## Quick start

Register `AudioModule` after gameplay and physics so the mixer sees the final
listener and emitter poses:

```rust,no_run
# extern crate ignit;
# use ignit::app::{App, AppSettings, Module};
# use ignit::audio::AudioModule;
# use ignit::physics_3d::PhysicsModule3D;
# struct MyGame;
# impl Module for MyGame {
#     fn setup(
#         &self,
#         _ecs: &mut ignit::ecs::World,
#         _device: &ignit::wgpu::Device,
#         _queue: &ignit::wgpu::Queue,
#     ) -> Vec<Box<dyn ignit::ecs::System>> {
#         vec![]
#     }
# }
# let event_loop = ignit::winit::event_loop::EventLoop::builder()
#     .build()
#     .expect("event loop");
# let settings = AppSettings::default();
App::new()
    .add_module(PhysicsModule3D::new())
    .add_module(MyGame)
    .add_module(AudioModule::new())
    .liftoff(event_loop, settings)
    .expect("run");
```

`AudioModule::new()` opens the default output device. A missing device is
non-fatal: the backend reports `AudioStatus::Unavailable`, logs once, and every
audio command becomes a no-op. `AudioModule::disabled()` skips the device
entirely for headless tests.

## Playing a clip

Clips are paths under `Assets/`. Send a play request through the `AudioEvent`
queue:

```rust
# extern crate ignit;
use ignit::audio::{AudioBusId, AudioEvent, AudioPlayRequest, PlaybackSettings};
use ignit::cgmath::Point3;
use ignit::ecs::Events;

let mut events = Events::<AudioEvent>::new();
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

Clips decode on the rayon pool, are cached by path, and start when decoding
finishes; a request queued while the clip is still pending is retried
automatically. Entity-targeted voices can be paused, resumed, stopped, sought,
faded, and have volume or playback rate adjusted with later `AudioEvent`
variants. The event queue is owned by `AudioModule`; gameplay sends requests
and does not clear it. See
[Send and consume events](../cookbook/events.md) for the general event
ownership rules.

## Spatial sources

Add `AudioSource` and a `Position` to an emitter:

```rust
# extern crate ignit;
use ignit::audio::{AudioBusId, AudioSource, PlaybackSettings};
use ignit::cgmath::Point3;
use ignit::ecs::World;
use ignit::ecs_bridge::Position;

let mut ecs = World::new();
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

The listener is the first enabled `AudioListener` entity, then the entity in
`ActiveCamera`, then the world origin. Listener pose comes from `Position` and
`Rotation`. Spatial sources get distance attenuation, panning, an optional
distance lowpass, optional Doppler, and per-source opt-in HRTF binaural
rendering. `AudioPlayback` is written to the emitter every frame for UI and
gameplay.

## Mixer and buses

Built-in buses are `Master`, `Music`, `Sfx`, `Ui`, `Ambient`, and `Voice`;
custom buses are created on first use. `AudioSettings` holds master volume and
mute state; `AudioDiagnostics` reports backend status, listener presence,
voices, buses, and clip states. The debug UI Audio panel (F10) displays them.

Rooms and zones are `AudioZone` volumes with acoustics presets, isolation, and
optional entry triggers. Optional `PhysicsAudioOcclusion` raycasts line of
sight and writes an occlusion factor that the audio system turns into smoothed
lowpass and gain.

## Platform notes

| Platform | Requirement |
|----------|-------------|
| Linux | ALSA development files (`libasound2-dev`, or `alsa-lib` on NixOS) |
| Windows | WASAPI; no extra setup |
| macOS | CoreAudio; no extra setup |
| Android | AAudio, API 26 or newer (CLI default `min_sdk` is 26) |
| iOS | `AVAudioSession` with the `Ambient` category; simulator-only pipeline |

## Deep dive

[Audio architecture](architecture.md) covers the Kira/cpal choice, mixer and
spatial-track internals, HRTF profiles and CPU cost, occlusion, zones, debug
overlay, testing, and future work.
