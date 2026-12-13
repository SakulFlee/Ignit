/// Errors returned by the audio backend.
#[derive(Debug, thiserror::Error)]
pub enum AudioError {
    /// The output device could not be opened.
    #[error("audio device unavailable: {0}")]
    Device(String),

    /// The backend ran out of mixer resources (tracks, listeners, sounds).
    #[error("audio resource limit reached: {0}")]
    ResourceLimit(String),
}
