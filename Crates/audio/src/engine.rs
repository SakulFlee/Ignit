use std::sync::Arc;
use std::time::Duration;

use cgmath::Point3;
use glam::{Quat, Vec3};
use hashbrown::{HashMap, HashSet};
use ignit_ecs::Entity;
use kira::{
    AudioManager, AudioManagerSettings, Decibels, Easing, Mapping, Mix, PlaybackRate, Tween, Value,
    backend::DefaultBackend,
    effect::{
        filter::{FilterBuilder, FilterHandle, FilterMode},
        reverb::ReverbBuilder,
    },
    listener::ListenerHandle,
    sound::{
        EndPosition, PlaybackPosition, PlaybackState, Region,
        static_sound::{StaticSoundData, StaticSoundHandle, StaticSoundSettings},
    },
    track::{
        SendTrackBuilder, SendTrackHandle, SendTrackId, SpatialTrackBuilder, SpatialTrackHandle,
        TrackBuilder, TrackHandle,
    },
};

use crate::{
    Attenuation, AudioAssets, AudioBusId, AudioClipHandle, AudioClipState, AudioDiagnostics,
    AudioError, AudioEvent, AudioPlayRequest, AudioPlayback, AudioPlaybackState, AudioSettings,
    AudioSource, AudioStatus, AudioZoneAcoustics, HrtfSettings, PlaybackSettings,
};

struct Bus {
    track: TrackHandle,
    volume: f32,
}

struct Voice {
    handle: StaticSoundHandle,
}

struct SpatialVoice {
    track: SpatialTrackHandle,
    sound: StaticSoundHandle,
    clip: AudioClipHandle,
    bus: AudioBusId,
    position: Point3<f32>,
    duration: f64,
    base_rate: f32,
    doppler_rate: f32,
    occlusion_filter: FilterHandle,
    occlusion_visibility: f32,
    spatial_gain: f32,
    hrtf: Option<crate::hrtf::HrtfHandle>,
    hrtf_settings: HrtfSettings,
    zone_acoustics: Option<AudioZoneAcoustics>,
}

struct SpatialOneShot {
    _track: SpatialTrackHandle,
    sound: StaticSoundHandle,
}

/// Owns the output device and the mixer.
///
/// The engine is stored as an ECS resource by [`AudioModule`]. It is
/// deliberately thin: gameplay talks to it through [`AudioEvent`]s and (in the
/// spatial layer) components, while this type owns the Kira manager, the
/// primary listener, and the named mixer buses.
///
/// [`AudioModule`]: crate::AudioModule
pub struct AudioEngine {
    manager: Option<AudioManager<DefaultBackend>>,
    /// Kept alive for the lifetime of the engine; dropping it removes the
    /// listener from the mixer.
    listener: Option<ListenerHandle>,
    buses: HashMap<AudioBusId, Bus>,
    zone_sends: HashMap<AudioZoneAcoustics, SendTrackId>,
    zone_send_handles: Vec<SendTrackHandle>,
    voices: HashMap<Entity, Voice>,
    one_shots: Vec<Voice>,
    spatial: HashMap<Entity, SpatialVoice>,
    spatial_one_shots: Vec<SpatialOneShot>,
    source_entities: HashSet<Entity>,
    stopped_sources: HashSet<Entity>,
    pending: Vec<AudioPlayRequest>,
    status: AudioStatus,
    master_volume: f32,
    muted: bool,
    applied_master: Option<f32>,
    applied_listener: Option<(Vec3, Quat)>,
    previous_listener_position: Option<Vec3>,
    listener_velocity: Vec3,
    dropped_voices: u64,
}

impl AudioEngine {
    /// Opens the default output device and creates the built-in buses.
    ///
    /// A missing device is not an error: the engine reports
    /// [`AudioStatus::Unavailable`] and commands become no-ops.
    pub fn new(settings: &AudioSettings) -> Self {
        #[cfg(target_os = "ios")]
        configure_ios_audio_session();

        let mut engine = Self {
            manager: None,
            listener: None,
            buses: HashMap::new(),
            zone_sends: HashMap::new(),
            zone_send_handles: Vec::new(),
            voices: HashMap::new(),
            one_shots: Vec::new(),
            spatial: HashMap::new(),
            spatial_one_shots: Vec::new(),
            source_entities: HashSet::new(),
            stopped_sources: HashSet::new(),
            pending: Vec::new(),
            status: AudioStatus::Disabled,
            master_volume: settings.master_volume(),
            muted: settings.is_muted(),
            applied_master: None,
            applied_listener: None,
            previous_listener_position: None,
            listener_velocity: Vec3::ZERO,
            dropped_voices: 0,
        };

        match AudioManager::<DefaultBackend>::new(AudioManagerSettings::default()) {
            Ok(mut manager) => {
                match manager.add_listener(Vec3::ZERO, Quat::IDENTITY) {
                    Ok(listener) => engine.listener = Some(listener),
                    Err(error) => {
                        log::warn!("Could not create the audio listener: {error}");
                    }
                }
                engine.manager = Some(manager);
                engine.status = AudioStatus::Active;
                engine.apply_master_volume();
                engine.create_zone_sends();

                for bus in [
                    AudioBusId::Music,
                    AudioBusId::Sfx,
                    AudioBusId::Ui,
                    AudioBusId::Ambient,
                    AudioBusId::Voice,
                ] {
                    if let Err(error) = engine.ensure_bus(&bus) {
                        log::warn!("Could not create audio bus '{}': {error}", bus.name());
                    }
                }

                log::info!("Audio backend started");
            }
            Err(error) => {
                let reason = error.to_string();
                log::warn!("Audio backend unavailable: {reason}");
                engine.status = AudioStatus::Unavailable { reason };
            }
        }

        engine
    }

    /// Creates an engine without opening a device.
    ///
    /// Useful for headless tests and for modules that intentionally run without
    /// audio.
    pub fn disabled() -> Self {
        Self {
            manager: None,
            listener: None,
            buses: HashMap::new(),
            zone_sends: HashMap::new(),
            zone_send_handles: Vec::new(),
            voices: HashMap::new(),
            one_shots: Vec::new(),
            spatial: HashMap::new(),
            spatial_one_shots: Vec::new(),
            source_entities: HashSet::new(),
            stopped_sources: HashSet::new(),
            pending: Vec::new(),
            status: AudioStatus::Disabled,
            master_volume: 1.0,
            muted: false,
            applied_master: None,
            applied_listener: None,
            previous_listener_position: None,
            listener_velocity: Vec3::ZERO,
            dropped_voices: 0,
        }
    }

    /// Returns the current backend state.
    pub fn status(&self) -> &AudioStatus {
        &self.status
    }

    /// Returns whether the mixer is running.
    pub fn is_active(&self) -> bool {
        self.status.is_active()
    }

    /// Returns the configured master volume, before muting is applied.
    pub fn master_volume(&self) -> f32 {
        self.master_volume
    }

    /// Sets the master volume. Values are clamped to `0.0..=1.0`.
    pub fn set_master_volume(&mut self, volume: f32) {
        self.master_volume = volume.clamp(0.0, 1.0);
        self.apply_master_volume();
    }

    /// Returns whether the output is muted.
    pub fn is_muted(&self) -> bool {
        self.muted
    }

    /// Mutes or unmutes the mixer without discarding the master volume.
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
        self.apply_master_volume();
    }

    /// Returns the volume of a bus, or `None` when it has not been created.
    pub fn bus_volume(&self, bus: &AudioBusId) -> Option<f32> {
        if *bus == AudioBusId::Master {
            return Some(self.master_volume);
        }
        self.buses.get(bus).map(|bus| bus.volume)
    }

    /// Iterates the sub-bus volumes. The master bus is excluded.
    pub fn bus_volumes(&self) -> impl Iterator<Item = (&AudioBusId, f32)> {
        self.buses.iter().map(|(id, bus)| (id, bus.volume))
    }

    /// Sets a bus volume, creating a custom bus on first use.
    ///
    /// Values are clamped to `0.0..=1.0`. On a disabled or unavailable engine
    /// this is a no-op and returns `Ok(())`, so gameplay code does not need to
    /// branch on the backend state.
    pub fn set_bus_volume(
        &mut self,
        bus: impl Into<AudioBusId>,
        volume: f32,
    ) -> Result<(), AudioError> {
        self.set_bus_volume_with_tween(bus.into(), volume, Tween::default())
    }

    fn set_bus_volume_with_tween(
        &mut self,
        bus: AudioBusId,
        volume: f32,
        tween: Tween,
    ) -> Result<(), AudioError> {
        let volume = volume.clamp(0.0, 1.0);

        if bus == AudioBusId::Master {
            self.master_volume = volume;
            self.apply_master_volume();
            return Ok(());
        }

        self.ensure_bus(&bus)?;
        if let Some(entry) = self.buses.get_mut(&bus) {
            entry.track.set_volume(amplitude_to_decibels(volume), tween);
            entry.volume = volume;
        }
        Ok(())
    }

    /// Applies an [`AudioSettings`] snapshot to the mixer.
    pub fn apply_settings(&mut self, settings: &AudioSettings) {
        self.master_volume = settings.master_volume();
        self.muted = settings.is_muted();
        self.apply_master_volume();
    }

    /// Updates the primary listener pose.
    pub fn set_listener_pose(&mut self, position: Vec3, orientation: Quat, delta_seconds: f32) {
        if delta_seconds > 0.0
            && let Some(previous) = self.previous_listener_position
        {
            let velocity = (position - previous) / delta_seconds;
            self.listener_velocity = if velocity.length() > 1e-4 {
                velocity
            } else {
                Vec3::ZERO
            };
        }
        self.previous_listener_position = Some(position);

        let Some(listener) = self.listener.as_mut() else {
            return;
        };
        if self.applied_listener == Some((position, orientation)) {
            return;
        }
        listener.set_position(position, Tween::default());
        listener.set_orientation(
            crate::hrtf::listener_orientation(orientation),
            Tween::default(),
        );
        self.applied_listener = Some((position, orientation));
    }

    /// Creates or updates a retained [`AudioSource`] and returns its snapshot.
    ///
    /// The caller is responsible for requesting the clip from
    /// [`AudioAssets`]. Until the decode finishes this returns a stopped
    /// snapshot and the source starts on a later frame.
    #[allow(clippy::too_many_arguments)]
    pub fn update_emitter(
        &mut self,
        entity: Entity,
        source: &AudioSource,
        position: Option<Point3<f32>>,
        assets: &AudioAssets,
        occlusion: f32,
        muffle: f32,
        zone: Option<AudioZoneAcoustics>,
        delta_seconds: f32,
    ) -> AudioPlayback {
        self.source_entities.insert(entity);

        if !self.is_active() || !source.autoplay || self.stopped_sources.contains(&entity) {
            return AudioPlayback::default();
        }

        let spatial = source.settings.spatial && position.is_some();
        let duration = assets.state(&source.clip).duration().unwrap_or(0.0);

        if spatial {
            let position = position.expect("spatial source has a position");

            let needs_recreate = match self.spatial.get(&entity) {
                Some(voice) => {
                    voice.clip != source.clip
                        || voice.bus != source.bus
                        || voice.hrtf_settings != source.settings.hrtf
                }
                None => false,
            };
            if needs_recreate {
                self.spatial.remove(&entity);
            }

            let listener_pose = self.applied_listener;
            if let Some(voice) = self.spatial.get_mut(&entity) {
                voice.duration = duration;
                voice.spatial_gain = spatial_loudness_gain(source.settings.spatialization_strength);
                let previous = voice.position;
                if previous != position {
                    voice
                        .track
                        .set_position(to_glam_point(position), Tween::default());
                    voice.position = position;
                }
                apply_doppler(
                    voice,
                    previous,
                    position,
                    &source.settings,
                    self.applied_listener.map(|(position, _)| position),
                    self.listener_velocity,
                    delta_seconds,
                );
                if let Some(handle) = voice.hrtf.as_ref() {
                    crate::hrtf::update_direction(handle, position, listener_pose);
                }
                apply_zone(voice, zone, &self.zone_sends);
                apply_occlusion(voice, occlusion, muffle, &source.settings, delta_seconds);
                return playback_snapshot(&voice.sound, voice.duration);
            }

            let Some(data) = assets.get(&source.clip) else {
                return AudioPlayback::default();
            };

            let (mut track, occlusion_filter, hrtf) =
                match self.create_spatial_track(&source.bus, position, &source.settings) {
                    Ok(track) => track,
                    Err(error) => {
                        self.dropped_voices += 1;
                        log::warn!("Could not create spatial source: {error}");
                        return AudioPlayback::default();
                    }
                };
            let sound = match track.play(apply_sound_settings(data, &source.settings)) {
                Ok(sound) => sound,
                Err(error) => {
                    self.dropped_voices += 1;
                    log::warn!("Could not start spatial source: {error}");
                    return AudioPlayback::default();
                }
            };

            log::debug!(
                "Started spatial audio '{}' on entity {:?}",
                source.clip.path(),
                entity
            );
            self.spatial.insert(
                entity,
                SpatialVoice {
                    track,
                    sound,
                    clip: source.clip.clone(),
                    bus: source.bus.clone(),
                    position,
                    duration,
                    base_rate: source.settings.playback_rate,
                    doppler_rate: 1.0,
                    occlusion_filter,
                    occlusion_visibility: 1.0,
                    spatial_gain: spatial_loudness_gain(source.settings.spatialization_strength),
                    hrtf,
                    hrtf_settings: source.settings.hrtf.clone(),
                    zone_acoustics: None,
                },
            );
            if let Some(voice) = self.spatial.get_mut(&entity) {
                if let Some(handle) = voice.hrtf.as_ref() {
                    crate::hrtf::update_direction(handle, position, listener_pose);
                }
                apply_zone(voice, zone, &self.zone_sends);
            }

            let voice = self.spatial.get(&entity).expect("just inserted");
            return playback_snapshot(&voice.sound, voice.duration);
        }

        if let Some(voice) = self.voices.get(&entity) {
            return playback_snapshot(&voice.handle, duration);
        }

        let Some(data) = assets.get(&source.clip) else {
            return AudioPlayback::default();
        };
        let request = AudioPlayRequest {
            clip: source.clip.clone(),
            entity: Some(entity),
            position: None,
            bus: source.bus.clone(),
            settings: source.settings.clone(),
        };
        log::debug!(
            "Started audio source '{}' on entity {:?}",
            source.clip.path(),
            entity
        );
        if let Err(error) = self.play_decoded(request, data) {
            self.dropped_voices += 1;
            log::warn!("Could not start audio source: {error}");
            return AudioPlayback::default();
        }

        self.voices
            .get(&entity)
            .map_or_else(AudioPlayback::default, |voice| {
                playback_snapshot(&voice.handle, duration)
            })
    }

    /// Stops sources whose entity no longer has an [`AudioSource`].
    pub fn retain_emitters(&mut self, active: &HashSet<Entity>) {
        let stale: Vec<Entity> = self
            .source_entities
            .iter()
            .copied()
            .filter(|entity| !active.contains(entity))
            .collect();
        for entity in stale {
            self.source_entities.remove(&entity);
            if let Some(mut voice) = self.spatial.remove(&entity) {
                voice.sound.stop(Tween::default());
            }
            self.stop_entity(entity);
        }
        self.stopped_sources
            .retain(|entity| active.contains(entity));
    }

    /// Processes one audio command.
    ///
    /// Missing clips are queued and start automatically once decoding
    /// finishes. A failed decode is logged and dropped.
    pub fn handle_event(&mut self, event: AudioEvent, assets: &mut AudioAssets) {
        if self.manager.is_none() {
            return;
        }

        match event {
            AudioEvent::Play(request) => {
                if let Some(entity) = request.entity {
                    remove_pending_for_entity(&mut self.pending, entity);
                }
                if matches!(assets.state(&request.clip), AudioClipState::Unloaded) {
                    assets.load(request.clip.clone());
                }
                self.try_play(request, assets);
            }
            AudioEvent::Pause(entity) => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.pause(Tween::default());
                }
            }
            AudioEvent::Resume(entity) => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.resume(Tween::default());
                }
            }
            AudioEvent::Stop(entity) => {
                remove_pending_for_entity(&mut self.pending, entity);
                self.stop_entity(entity);
            }
            AudioEvent::SetLooping { entity, looping } => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.set_loop_region(looping.then_some(Region {
                        start: PlaybackPosition::Seconds(0.0),
                        end: EndPosition::EndOfAudio,
                    }));
                }
            }
            AudioEvent::Seek { entity, position } => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.seek_to(position);
                }
            }
            AudioEvent::SetVolume {
                entity,
                volume,
                fade,
            } => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.set_volume(amplitude_to_decibels(volume), tween_from_seconds(fade));
                }
            }
            AudioEvent::SetPlaybackRate { entity, rate, fade } => {
                let rate = rate.clamp(0.01, 8.0);
                if let Some(voice) = self.spatial.get_mut(&entity) {
                    voice.base_rate = rate;
                    let effective = (voice.base_rate * voice.doppler_rate).clamp(0.01, 8.0);
                    voice.sound.set_playback_rate(
                        PlaybackRate(effective as f64),
                        tween_from_seconds(fade),
                    );
                } else if let Some(sound) = self.sound_mut(entity) {
                    sound.set_playback_rate(PlaybackRate(rate as f64), tween_from_seconds(fade));
                }
            }
            AudioEvent::SetBusVolume { bus, volume, fade } => {
                if let Err(error) =
                    self.set_bus_volume_with_tween(bus, volume, tween_from_seconds(fade))
                {
                    log::warn!("Could not set audio bus volume: {error}");
                }
            }
            AudioEvent::FadeOut { entity, duration } => {
                if let Some(sound) = self.sound_mut(entity) {
                    sound.stop(tween_from_seconds(Some(duration.max(0.0))));
                }
            }
        }
    }

    /// Starts queued playback whose clips have finished decoding.
    pub fn flush_pending(&mut self, assets: &AudioAssets) {
        if self.pending.is_empty() {
            return;
        }

        let mut keep = Vec::with_capacity(self.pending.len());
        for request in std::mem::take(&mut self.pending) {
            match assets.state(&request.clip) {
                AudioClipState::Loaded { .. } => {
                    if let Some(data) = assets.get(&request.clip)
                        && let Err(error) = self.play_decoded(request, data)
                    {
                        self.dropped_voices += 1;
                        log::warn!("Could not start audio playback: {error}");
                    }
                }
                AudioClipState::Failed { error } => {
                    log::warn!("Dropping playback for '{}': {error}", request.clip.path());
                }
                AudioClipState::Unloaded | AudioClipState::Pending => keep.push(request),
            }
        }
        self.pending = keep;
    }

    /// Releases finished one-shots and stale entity voices.
    pub fn tick(&mut self) {
        let finished_spatial: Vec<Entity> = self
            .spatial
            .iter()
            .filter(|(_, voice)| matches!(voice.sound.state(), PlaybackState::Stopped))
            .map(|(entity, _)| *entity)
            .collect();
        for entity in finished_spatial {
            if self.source_entities.contains(&entity) {
                self.stopped_sources.insert(entity);
            }
        }

        let finished_voices: Vec<Entity> = self
            .voices
            .iter()
            .filter(|(_, voice)| matches!(voice.handle.state(), PlaybackState::Stopped))
            .map(|(entity, _)| *entity)
            .collect();
        for entity in finished_voices {
            if self.source_entities.contains(&entity) {
                self.stopped_sources.insert(entity);
            }
        }

        self.one_shots.retain(|voice| !is_stopped(voice));
        self.voices.retain(|_, voice| !is_stopped(voice));
        self.spatial
            .retain(|_, voice| !matches!(voice.sound.state(), PlaybackState::Stopped));
        self.spatial_one_shots
            .retain(|voice| !matches!(voice.sound.state(), PlaybackState::Stopped));
    }

    /// Builds a diagnostics snapshot for the debug UI.
    pub fn diagnostics(&mut self) -> AudioDiagnostics {
        let mut diagnostics = AudioDiagnostics::default();
        self.write_diagnostics(&mut diagnostics);
        diagnostics
    }

    /// Refreshes an existing diagnostics snapshot without reallocating its bus
    /// list.
    pub fn write_diagnostics(&mut self, diagnostics: &mut AudioDiagnostics) {
        let mut active_voices = 0;
        let mut bus_count = 0;

        if let Some(manager) = self.manager.as_mut() {
            active_voices += manager.main_track().num_sounds();
            bus_count += 1;
        }
        for bus in self.buses.values() {
            active_voices += bus.track.num_sounds();
            bus_count += 1;
        }
        // Spatial tracks are children of the buses, so `num_sounds` on the bus
        // does not include them.
        active_voices += self.spatial.len() + self.spatial_one_shots.len();

        diagnostics.status = self.status.clone();
        diagnostics.master_volume = self.effective_master_volume();
        diagnostics.bus_count = bus_count;
        diagnostics.listener = self.listener.is_some();
        diagnostics.active_voices = active_voices;
        diagnostics.dropped_voices = self.dropped_voices;
        diagnostics.bus_volumes.clear();
        diagnostics
            .bus_volumes
            .extend(self.buses.iter().map(|(id, bus)| (id.clone(), bus.volume)));
    }

    fn try_play(&mut self, request: AudioPlayRequest, assets: &AudioAssets) {
        match assets.state(&request.clip) {
            AudioClipState::Loaded { .. } => {
                if let Some(data) = assets.get(&request.clip)
                    && let Err(error) = self.play_decoded(request, data)
                {
                    self.dropped_voices += 1;
                    log::warn!("Could not start audio playback: {error}");
                }
            }
            AudioClipState::Failed { error } => {
                log::warn!("Dropping playback for '{}': {error}", request.clip.path());
            }
            AudioClipState::Unloaded | AudioClipState::Pending => self.pending.push(request),
        }
    }

    fn play_decoded(
        &mut self,
        request: AudioPlayRequest,
        data: Arc<StaticSoundData>,
    ) -> Result<(), AudioError> {
        let data = apply_sound_settings(data, &request.settings);
        let duration = data.duration().as_secs_f64();
        let hrtf_settings = request.settings.hrtf.clone();
        let listener_pose = self.applied_listener;

        if request.settings.spatial
            && let Some(position) = request.position
        {
            let (mut track, occlusion_filter, hrtf) =
                self.create_spatial_track(&request.bus, position, &request.settings)?;
            let sound = track
                .play(data)
                .map_err(|error| AudioError::Playback(error.to_string()))?;
            if let Some(handle) = hrtf.as_ref() {
                crate::hrtf::update_direction(handle, position, listener_pose);
            }

            if let Some(entity) = request.entity {
                self.stopped_sources.remove(&entity);
                if let Some(mut previous) = self.spatial.remove(&entity) {
                    previous.sound.stop(Tween::default());
                }
                self.spatial.insert(
                    entity,
                    SpatialVoice {
                        track,
                        sound,
                        clip: request.clip,
                        bus: request.bus,
                        position,
                        duration,
                        base_rate: request.settings.playback_rate,
                        doppler_rate: 1.0,
                        occlusion_filter,
                        occlusion_visibility: 1.0,
                        spatial_gain: spatial_loudness_gain(
                            request.settings.spatialization_strength,
                        ),
                        hrtf,
                        hrtf_settings,
                        zone_acoustics: None,
                    },
                );
            } else {
                self.spatial_one_shots.push(SpatialOneShot {
                    _track: track,
                    sound,
                });
            }
            return Ok(());
        }

        let handle = self.play_on_bus(&request.bus, data)?;
        let voice = Voice { handle };

        if let Some(entity) = request.entity {
            self.stopped_sources.remove(&entity);
            if let Some(mut previous) = self.voices.remove(&entity) {
                previous.handle.stop(Tween::default());
            }
            self.voices.insert(entity, voice);
        } else {
            self.one_shots.push(voice);
        }

        Ok(())
    }

    fn play_on_bus(
        &mut self,
        bus: &AudioBusId,
        data: StaticSoundData,
    ) -> Result<StaticSoundHandle, AudioError> {
        if *bus == AudioBusId::Master {
            let Some(manager) = self.manager.as_mut() else {
                return Err(AudioError::Device("audio backend is not active".into()));
            };
            return manager
                .main_track()
                .play(data)
                .map_err(|error| AudioError::Device(error.to_string()));
        }

        self.ensure_bus(bus)?;
        let Some(entry) = self.buses.get_mut(bus) else {
            return Err(AudioError::Device("audio backend is not active".into()));
        };
        entry
            .track
            .play(data)
            .map_err(|error| AudioError::Playback(error.to_string()))
    }

    fn stop_entity(&mut self, entity: Entity) {
        if let Some(mut voice) = self.voices.remove(&entity) {
            voice.handle.stop(Tween::default());
        }
        if let Some(mut voice) = self.spatial.remove(&entity) {
            voice.sound.stop(Tween::default());
        }
        if self.source_entities.contains(&entity) {
            self.stopped_sources.insert(entity);
        }
    }

    fn sound_mut(&mut self, entity: Entity) -> Option<&mut StaticSoundHandle> {
        if let Some(voice) = self.voices.get_mut(&entity) {
            return Some(&mut voice.handle);
        }
        self.spatial.get_mut(&entity).map(|voice| &mut voice.sound)
    }

    fn create_zone_sends(&mut self) {
        for preset in AudioZoneAcoustics::ALL {
            if preset == AudioZoneAcoustics::Outdoor {
                continue;
            }
            let builder = SendTrackBuilder::new().with_effect(
                ReverbBuilder::new()
                    .feedback(preset.feedback())
                    .damping(preset.damping())
                    .mix(Mix::WET),
            );
            let Some(manager) = self.manager.as_mut() else {
                return;
            };
            match manager.add_send_track(builder) {
                Ok(handle) => {
                    self.zone_sends.insert(preset, handle.id());
                    self.zone_send_handles.push(handle);
                }
                Err(error) => {
                    log::warn!("Could not create audio zone send: {error}");
                }
            }
        }
    }

    fn create_spatial_track(
        &mut self,
        bus: &AudioBusId,
        position: Point3<f32>,
        settings: &PlaybackSettings,
    ) -> Result<
        (
            SpatialTrackHandle,
            FilterHandle,
            Option<crate::hrtf::HrtfHandle>,
        ),
        AudioError,
    > {
        let Some(listener_id) = self.listener.as_ref().map(ListenerHandle::id) else {
            return Err(AudioError::Device("audio listener is unavailable".into()));
        };

        let max_distance = settings
            .max_distance
            .max(settings.min_distance + 0.01)
            .max(0.02);
        let min_distance = settings.min_distance.clamp(0.01, max_distance - 0.01);

        let hrtf_request = if settings.hrtf.enabled {
            crate::hrtf::create_hrtf_effect(&settings.hrtf)
        } else {
            None
        };
        let using_hrtf = hrtf_request.is_some();
        let mut builder = SpatialTrackBuilder::new()
            .volume(amplitude_to_decibels(spatial_loudness_gain(
                settings.spatialization_strength,
            )))
            .distances((min_distance, max_distance))
            .attenuation_function(attenuation_to_easing(settings.attenuation))
            .spatialization_strength(if using_hrtf {
                0.0
            } else {
                settings.spatialization_strength.clamp(0.0, 1.0)
            });
        let hrtf = if let Some((effect, handle)) = hrtf_request {
            builder.add_built_effect(effect);
            Some(handle)
        } else {
            None
        };

        if settings.lowpass {
            builder = builder.with_effect(
                FilterBuilder::new()
                    .mode(FilterMode::LowPass)
                    .cutoff(Value::FromListenerDistance(Mapping {
                        input_range: (min_distance as f64, max_distance as f64),
                        output_range: (20_000.0, 2_000.0),
                        easing: Easing::Linear,
                    }))
                    .mix(1.0),
            );
        }
        // Kept on every spatial voice so zone isolation still works when
        // line-of-sight occlusion is disabled in PlaybackSettings.
        let occlusion_filter = builder.add_effect(
            FilterBuilder::new()
                .mode(FilterMode::LowPass)
                .cutoff(20_000.0)
                .mix(1.0),
        );
        let send_ids: Vec<SendTrackId> = self.zone_sends.values().copied().collect();
        for send in send_ids {
            builder = builder.with_send(send, Decibels::SILENCE);
        }

        let position = to_glam_point(position);
        if *bus == AudioBusId::Master {
            let Some(manager) = self.manager.as_mut() else {
                return Err(AudioError::Device("audio backend is not active".into()));
            };
            return manager
                .add_spatial_sub_track(listener_id, position, builder)
                .map(|track| (track, occlusion_filter, hrtf))
                .map_err(|error| AudioError::ResourceLimit(error.to_string()));
        }

        self.ensure_bus(bus)?;
        let Some(entry) = self.buses.get_mut(bus) else {
            return Err(AudioError::Device("audio backend is not active".into()));
        };
        entry
            .track
            .add_spatial_sub_track(listener_id, position, builder)
            .map(|track| (track, occlusion_filter, hrtf))
            .map_err(|error| AudioError::ResourceLimit(error.to_string()))
    }

    fn effective_master_volume(&self) -> f32 {
        if self.muted { 0.0 } else { self.master_volume }
    }

    fn apply_master_volume(&mut self) {
        let effective = self.effective_master_volume();
        if self.applied_master == Some(effective) {
            return;
        }
        if let Some(manager) = self.manager.as_mut() {
            manager
                .main_track()
                .set_volume(amplitude_to_decibels(effective), Tween::default());
            self.applied_master = Some(effective);
        }
    }

    fn ensure_bus(&mut self, bus: &AudioBusId) -> Result<(), AudioError> {
        if *bus == AudioBusId::Master || self.buses.contains_key(bus) {
            return Ok(());
        }

        let Some(manager) = self.manager.as_mut() else {
            return Ok(());
        };

        match manager.add_sub_track(TrackBuilder::new()) {
            Ok(mut track) => {
                track.set_volume(amplitude_to_decibels(1.0), Tween::default());
                self.buses.insert(bus.clone(), Bus { track, volume: 1.0 });
                Ok(())
            }
            Err(error) => Err(AudioError::ResourceLimit(error.to_string())),
        }
    }
}

fn is_stopped(voice: &Voice) -> bool {
    matches!(voice.handle.state(), PlaybackState::Stopped)
}

#[allow(clippy::too_many_arguments)]
fn apply_doppler(
    voice: &mut SpatialVoice,
    previous: Point3<f32>,
    current: Point3<f32>,
    settings: &PlaybackSettings,
    listener: Option<Vec3>,
    listener_velocity: Vec3,
    delta_seconds: f32,
) {
    if !settings.doppler {
        if (voice.doppler_rate - 1.0).abs() > f32::EPSILON {
            voice.doppler_rate = 1.0;
            voice.sound.set_playback_rate(
                PlaybackRate(voice.base_rate.clamp(0.01, 8.0) as f64),
                Tween::default(),
            );
        }
        return;
    }
    if delta_seconds <= 0.0 {
        return;
    }
    let Some(listener_position) = listener else {
        return;
    };

    let current = to_glam_point(current);
    let previous = to_glam_point(previous);
    let source_velocity = (current - previous) / delta_seconds;
    let direction = (current - listener_position).normalize_or_zero();
    let radial = (source_velocity - listener_velocity).dot(direction);
    let target = doppler_ratio(
        radial,
        settings.speed_of_sound,
        settings.doppler_strength,
        settings.max_doppler_ratio,
    );
    let alpha = (delta_seconds * 8.0).clamp(0.05, 1.0);
    voice.doppler_rate += (target - voice.doppler_rate) * alpha;
    let rate = (voice.base_rate * voice.doppler_rate).clamp(0.01, 8.0);
    voice
        .sound
        .set_playback_rate(PlaybackRate(rate as f64), Tween::default());
}

fn apply_zone(
    voice: &mut SpatialVoice,
    acoustics: Option<AudioZoneAcoustics>,
    sends: &HashMap<AudioZoneAcoustics, SendTrackId>,
) {
    if voice.zone_acoustics == acoustics {
        return;
    }
    // A short linear fade avoids clicks when the emitter crosses a zone
    // boundary while swapping the active reverb send.
    let tween = Tween {
        duration: Duration::from_millis(120),
        ..Tween::default()
    };
    for (preset, send) in sends {
        let volume = if Some(*preset) == acoustics {
            preset.wet_volume()
        } else {
            0.0
        };
        let _ = voice
            .track
            .set_send(*send, amplitude_to_decibels(volume), tween);
    }
    voice.zone_acoustics = acoustics;
}

fn apply_occlusion(
    voice: &mut SpatialVoice,
    factor: f32,
    muffle: f32,
    settings: &PlaybackSettings,
    delta_seconds: f32,
) {
    let target = occlusion_target(factor, muffle, settings.occlusion);
    let alpha = if delta_seconds > 0.0 {
        (delta_seconds * 6.0).clamp(0.05, 1.0)
    } else {
        1.0
    };
    voice.occlusion_visibility += (target - voice.occlusion_visibility) * alpha;

    let visibility = voice.occlusion_visibility.clamp(0.0, 1.0);
    let (cutoff, gain) = occlusion_levels(visibility, settings);
    voice
        .occlusion_filter
        .set_cutoff(Value::Fixed(cutoff), Tween::default());
    voice.track.set_volume(
        amplitude_to_decibels(gain * voice.spatial_gain),
        Tween::default(),
    );
}

fn spatial_loudness_gain(spatialization_strength: f32) -> f32 {
    // Kira folds stereo to mono and splits it across the ears when spatializing,
    // which leaves a centred source about 6 dB below its non-spatial playback at
    // full strength. Compensate progressively with the panning strength.
    1.0 + 0.5 * spatialization_strength.clamp(0.0, 1.0)
}

fn occlusion_target(factor: f32, muffle: f32, occlusion_enabled: bool) -> f32 {
    let factor = if occlusion_enabled {
        factor.clamp(0.0, 1.0)
    } else {
        1.0
    };
    factor * (1.0 - muffle.clamp(0.0, 1.0))
}

fn occlusion_levels(visibility: f32, settings: &PlaybackSettings) -> (f64, f32) {
    let visibility = visibility.clamp(0.0, 1.0);
    let lowpass = settings.occlusion_lowpass.max(80.0) as f64;
    let cutoff = lowpass + (20_000.0 - lowpass) * visibility as f64;
    let gain = settings.occlusion_gain.clamp(0.0, 1.0)
        + (1.0 - settings.occlusion_gain.clamp(0.0, 1.0)) * visibility;
    (cutoff, gain)
}

fn doppler_ratio(radial_velocity: f32, speed_of_sound: f32, strength: f32, max_ratio: f32) -> f32 {
    let speed = speed_of_sound.max(1.0);
    let radial = radial_velocity * strength.clamp(0.0, 10.0);
    let denominator = speed + radial;
    let max_ratio = max_ratio.clamp(1.0, 8.0);
    if denominator <= 1e-3 {
        return max_ratio;
    }
    (speed / denominator).clamp(1.0 / max_ratio, max_ratio)
}

fn playback_snapshot(sound: &StaticSoundHandle, duration: f64) -> AudioPlayback {
    AudioPlayback {
        state: playback_state(sound.state()),
        position: sound.position(),
        duration,
    }
}

fn playback_state(state: PlaybackState) -> AudioPlaybackState {
    match state {
        PlaybackState::Paused => AudioPlaybackState::Paused,
        PlaybackState::Stopped | PlaybackState::Stopping => AudioPlaybackState::Stopped,
        PlaybackState::Playing
        | PlaybackState::Pausing
        | PlaybackState::WaitingToResume
        | PlaybackState::Resuming => AudioPlaybackState::Playing,
    }
}

fn apply_sound_settings(
    data: Arc<StaticSoundData>,
    settings: &PlaybackSettings,
) -> StaticSoundData {
    data.with_settings(StaticSoundSettings {
        loop_region: settings.looping.then_some(Region {
            start: PlaybackPosition::Seconds(0.0),
            end: EndPosition::EndOfAudio,
        }),
        volume: Value::Fixed(amplitude_to_decibels(settings.volume)),
        playback_rate: Value::Fixed(PlaybackRate(settings.playback_rate.clamp(0.01, 8.0) as f64)),
        ..StaticSoundSettings::default()
    })
}

fn attenuation_to_easing(attenuation: Attenuation) -> Option<Easing> {
    match attenuation {
        Attenuation::Linear => Some(Easing::Linear),
        Attenuation::EaseIn => Some(Easing::InPowi(2)),
        Attenuation::EaseOut => Some(Easing::OutPowi(2)),
        Attenuation::None => None,
    }
}

fn to_glam_point(point: Point3<f32>) -> Vec3 {
    Vec3::new(point.x, point.y, point.z)
}

/// Drops queued play requests already targeting `entity`.
///
/// Starting or stopping an entity-targeted playback must cancel a request that
/// is still waiting for its clip to decode, otherwise it would start later
/// against a stale entity or after the caller stopped it.
fn remove_pending_for_entity(pending: &mut Vec<AudioPlayRequest>, entity: Entity) {
    pending.retain(|request| request.entity != Some(entity));
}

fn tween_from_seconds(seconds: Option<f32>) -> Tween {
    match seconds {
        Some(seconds) if seconds > 0.0 => Tween {
            duration: Duration::from_secs_f32(seconds),
            ..Tween::default()
        },
        _ => Tween::default(),
    }
}

/// Activates an audio session before cpal creates the audio unit.
///
/// cpal configures the session buffer size but leaves the category at the
/// process default. `Ambient` mixes with other audio and respects the silent
/// switch, which is the least surprising default for a game; use `Playback`
/// when output must ignore the switch.
#[cfg(target_os = "ios")]
fn configure_ios_audio_session() {
    use objc2_avf_audio::{AVAudioSession, AVAudioSessionCategoryAmbient};

    // SAFETY: AVAudioSession is a process-wide singleton and these calls are
    // made once during backend startup, before any audio unit is created.
    unsafe {
        let session = AVAudioSession::sharedInstance();
        let Some(category) = AVAudioSessionCategoryAmbient else {
            log::warn!("AVAudioSessionCategoryAmbient is unavailable");
            return;
        };
        if let Err(error) = session.setCategory_error(category) {
            log::warn!("Could not set the iOS audio session category: {error:?}");
        }
        if let Err(error) = session.setActive_error(true) {
            log::warn!("Could not activate the iOS audio session: {error:?}");
        }
    }
}

/// Converts a linear amplitude in `0.0..=1.0` to decibels.
///
/// Kira interprets raw `f32` volumes as decibels, so every engine volume goes
/// through this conversion. Zero maps to [`Decibels::SILENCE`].
fn amplitude_to_decibels(amplitude: f32) -> Decibels {
    let amplitude = amplitude.clamp(0.0, 1.0);
    if amplitude <= 0.0 {
        Decibels::SILENCE
    } else {
        Decibels(20.0 * amplitude.log10())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linear_volumes_convert_to_decibels() {
        assert_eq!(amplitude_to_decibels(1.0), Decibels::IDENTITY);
        assert_eq!(amplitude_to_decibels(0.0), Decibels::SILENCE);
        assert!((amplitude_to_decibels(0.5).0 - -6.020_6).abs() < 0.001);
    }

    #[test]
    fn disabled_engine_accepts_commands_without_a_device() {
        let mut engine = AudioEngine::disabled();
        assert_eq!(*engine.status(), AudioStatus::Disabled);
        assert!(!engine.is_active());

        engine.set_master_volume(0.25);
        engine.set_muted(true);
        assert_eq!(engine.master_volume(), 0.25);
        assert!(engine.is_muted());
        assert!(engine.set_bus_volume(AudioBusId::Music, 0.5).is_ok());
        assert!(engine.set_bus_volume("custom", 2.0).is_ok());
        assert_eq!(engine.bus_volume(&AudioBusId::Master), Some(0.25));

        let diagnostics = engine.diagnostics();
        assert_eq!(diagnostics.status, AudioStatus::Disabled);
        assert_eq!(diagnostics.master_volume, 0.0);
        assert_eq!(diagnostics.bus_count, 0);
        assert_eq!(diagnostics.active_voices, 0);
        assert!(diagnostics.bus_volumes.is_empty());
    }

    #[test]
    fn disabled_engine_applies_settings() {
        let mut engine = AudioEngine::disabled();
        let mut settings = AudioSettings::new();
        settings.set_master_volume(0.75);
        engine.apply_settings(&settings);
        assert_eq!(engine.master_volume(), 0.75);
        assert_eq!(engine.diagnostics().master_volume, 0.75);
    }

    #[test]
    fn doppler_ratio_moves_in_the_expected_direction() {
        assert!((doppler_ratio(0.0, 343.0, 1.0, 2.0) - 1.0).abs() < 1e-6);
        assert!(doppler_ratio(-100.0, 343.0, 1.0, 2.0) > 1.0);
        assert!(doppler_ratio(100.0, 343.0, 1.0, 2.0) < 1.0);
        assert_eq!(doppler_ratio(-10_000.0, 343.0, 1.0, 2.0), 2.0);
        assert_eq!(doppler_ratio(10_000.0, 343.0, 1.0, 2.0), 0.5);
    }

    #[test]
    fn occlusion_extremes_map_to_lowpass_and_gain() {
        let settings = crate::PlaybackSettings::new();
        let (clear_cutoff, clear_gain) = occlusion_levels(1.0, &settings);
        assert_eq!(clear_cutoff, 20_000.0);
        assert!((clear_gain - 1.0).abs() < 1e-6);
        let (blocked_cutoff, blocked_gain) = occlusion_levels(0.0, &settings);
        assert_eq!(blocked_cutoff, 800.0);
        assert!((blocked_gain - 0.35).abs() < 1e-6);
    }

    #[test]
    fn zone_muffle_applies_without_line_of_sight_occlusion() {
        assert_eq!(occlusion_target(0.0, 0.0, true), 0.0);
        assert!((occlusion_target(0.5, 0.5, true) - 0.25).abs() < 1e-6);
        assert_eq!(occlusion_target(0.0, 0.0, false), 1.0);
        assert!((occlusion_target(0.0, 0.5, false) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn spatial_loudness_gain_tracks_spatialization_strength() {
        assert_eq!(spatial_loudness_gain(0.0), 1.0);
        assert!((spatial_loudness_gain(1.0) - 1.5).abs() < 1e-6);
        assert!(spatial_loudness_gain(0.75) > spatial_loudness_gain(0.25));
        assert_eq!(spatial_loudness_gain(2.0), 1.5);
    }

    #[test]
    fn pending_requests_for_an_entity_are_replaced_or_stopped() {
        let entity = Entity::new(4, 1);
        let other = Entity::new(5, 0);
        let mut pending = vec![
            AudioPlayRequest::new("Audio/first.wav").on_entity(entity),
            AudioPlayRequest::new("Audio/other.wav").on_entity(other),
            AudioPlayRequest::new("Audio/one-shot.wav"),
        ];

        remove_pending_for_entity(&mut pending, entity);
        assert_eq!(pending.len(), 2);
        assert!(pending.iter().all(|request| request.entity != Some(entity)));
        assert!(pending.iter().any(|request| request.entity == Some(other)));
        assert!(pending.iter().any(|request| request.entity.is_none()));

        pending.push(AudioPlayRequest::new("Audio/second.wav").on_entity(entity));
        pending.retain(|request| request.entity != Some(entity));
        assert_eq!(pending.len(), 2);
        assert!(pending.iter().all(|request| request.entity != Some(entity)));
    }

    #[test]
    fn loop_setting_controls_the_loop_region() {
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames: std::iter::once(kira::Frame::ZERO)
                .collect::<Vec<_>>()
                .into(),
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let looping = apply_sound_settings(
            Arc::new(data.clone()),
            &crate::PlaybackSettings::new().with_looping(true),
        );
        assert!(looping.settings.loop_region.is_some());
        let once = apply_sound_settings(
            Arc::new(data),
            &crate::PlaybackSettings::new().with_looping(false),
        );
        assert!(once.settings.loop_region.is_none());
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn spatial_event_play_keeps_the_clip_duration() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");

        let entity = Entity::new(9, 0);
        let clip = AudioClipHandle::new("Audio/duration-test.wav");
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames: (0..4_410)
                .map(|index| {
                    let time = index as f32 / 44_100.0;
                    let sample = (time * 440.0 * std::f32::consts::TAU).sin() * 0.01;
                    kira::Frame {
                        left: sample,
                        right: sample,
                    }
                })
                .collect::<Vec<_>>()
                .into(),
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(clip.clone(), data);

        engine.handle_event(
            AudioEvent::Play(
                AudioPlayRequest::new(clip)
                    .on_entity(entity)
                    .at(Point3::new(1.0, 0.0, 0.0))
                    .with_settings(crate::PlaybackSettings::new().with_volume(0.01)),
            ),
            &mut assets,
        );
        let source = AudioSource::new("Audio/duration-test.wav").with_settings(
            crate::PlaybackSettings::new()
                .with_volume(0.01)
                .with_spatial(true),
        );
        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Playing);
        assert!(
            (playback.duration - 0.1).abs() < 1e-3,
            "expected 0.1s duration, got {}",
            playback.duration
        );
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn stopped_source_does_not_restart_from_autoplay() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");

        let entity = Entity::new(0, 0);
        let source = crate::AudioSource::new("Audio/stopped-test.wav").with_settings(
            crate::PlaybackSettings::new()
                .with_looping(true)
                .with_volume(0.01),
        );
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames: std::iter::once(kira::Frame::ZERO)
                .collect::<Vec<_>>()
                .into(),
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(source.clip.clone(), data);

        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Playing);

        engine.handle_event(AudioEvent::Stop(entity), &mut assets);
        assert!(engine.spatial.is_empty());

        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Stopped);
        assert!(engine.spatial.is_empty());
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn set_looping_stops_a_looping_source_at_its_end() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");

        let entity = Entity::new(2, 0);
        let source = crate::AudioSource::new("Audio/loop-toggle-test.wav").with_settings(
            crate::PlaybackSettings::new()
                .with_looping(true)
                .with_volume(0.01),
        );
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames: (0..882)
                .map(|index| {
                    let time = index as f32 / 44_100.0;
                    let sample = (time * 440.0 * std::f32::consts::TAU).sin() * 0.01;
                    kira::Frame {
                        left: sample,
                        right: sample,
                    }
                })
                .collect::<Vec<_>>()
                .into(),
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(source.clip.clone(), data);

        engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        std::thread::sleep(std::time::Duration::from_millis(80));
        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Playing);

        engine.handle_event(
            AudioEvent::SetLooping {
                entity,
                looping: false,
            },
            &mut assets,
        );
        std::thread::sleep(std::time::Duration::from_millis(80));
        engine.tick();
        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Stopped);
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn non_looping_source_stops_and_does_not_restart() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active audio backend");

        let entity = Entity::new(1, 0);
        let source = crate::AudioSource::new("Audio/one-shot-test.wav").with_settings(
            crate::PlaybackSettings::new()
                .with_looping(false)
                .with_volume(0.01),
        );
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames: (0..882)
                .map(|index| {
                    let time = index as f32 / 44_100.0;
                    let sample = (time * 440.0 * std::f32::consts::TAU).sin() * 0.01;
                    kira::Frame {
                        left: sample,
                        right: sample,
                    }
                })
                .collect::<Vec<_>>()
                .into(),
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let mut assets = AudioAssets::new();
        assets.insert_loaded_for_test(source.clip.clone(), data);

        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Playing);

        std::thread::sleep(std::time::Duration::from_millis(80));
        engine.tick();
        let playback = engine.update_emitter(
            entity,
            &source,
            Some(Point3::new(1.0, 0.0, 0.0)),
            &assets,
            1.0,
            0.0,
            None,
            0.016,
        );
        assert_eq!(playback.state, AudioPlaybackState::Stopped);
        assert!(engine.spatial.is_empty());
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn plays_a_generated_clip() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(engine.is_active(), "expected an active backend");

        let frames: Arc<[kira::Frame]> = (0..4_410)
            .map(|index| {
                let time = index as f32 / 44_100.0;
                let sample = (time * 440.0 * std::f32::consts::TAU).sin() * 0.1;
                kira::Frame {
                    left: sample,
                    right: sample,
                }
            })
            .collect::<Vec<_>>()
            .into();
        let data = StaticSoundData {
            sample_rate: 44_100,
            frames,
            settings: StaticSoundSettings::default(),
            slice: None,
        };
        let request = AudioPlayRequest::new("Audio/live-test.wav").with_settings(
            crate::PlaybackSettings::new()
                .with_volume(0.2)
                .with_spatial(false),
        );

        engine
            .play_decoded(request, Arc::new(data))
            .expect("play generated clip");
        assert!(engine.diagnostics().active_voices >= 1);
    }

    #[test]
    #[ignore = "requires a working audio output device"]
    fn opens_the_default_device() {
        let mut engine = AudioEngine::new(&AudioSettings::default());
        assert!(
            engine.is_active(),
            "expected an active backend, got {:?}",
            engine.status()
        );

        let diagnostics = engine.diagnostics();
        assert!(diagnostics.listener);
        assert!(diagnostics.bus_count >= 6);

        engine
            .set_bus_volume(AudioBusId::Music, 0.5)
            .expect("music bus");
        assert_eq!(engine.bus_volume(&AudioBusId::Music), Some(0.5));

        let diagnostics = engine.diagnostics();
        assert!(
            diagnostics.bus_volumes.iter().any(
                |(id, volume)| *id == AudioBusId::Music && (*volume - 0.5).abs() < f32::EPSILON
            )
        );
    }
}
