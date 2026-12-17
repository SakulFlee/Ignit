use std::fmt::Display;

/// Errors produced while loading, decoding, generating, or caching environments.
#[derive(Debug)]
pub enum WorldEnvironmentError {
    /// An I/O error while reading or writing cached bytes.
    IO(std::io::Error),
    /// An image decoding error from an HDR environment source.
    Image(image::ImageError),
    /// A file-manager lookup or cache-access error.
    Fs(ignit_file_manager::FsError),
    /// A texture creation, upload, or readback error.
    Texture(ignit_texture::TextureError),
    /// A generic error with a human-readable message.
    Msg(String),
}

impl WorldEnvironmentError {
    /// Creates a generic environment error from a message.
    pub fn msg(msg: impl Into<String>) -> Self {
        Self::Msg(msg.into())
    }
}

impl From<ignit_texture::TextureError> for WorldEnvironmentError {
    fn from(error: ignit_texture::TextureError) -> Self {
        Self::Texture(error)
    }
}

impl std::error::Error for WorldEnvironmentError {}

impl Display for WorldEnvironmentError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::IO(e) => write!(f, "IO error: {e}"),
            Self::Image(e) => write!(f, "Image error: {e}"),
            Self::Fs(e) => write!(f, "FileManager error: {e}"),
            Self::Texture(e) => write!(f, "Texture error: {e}"),
            Self::Msg(m) => write!(f, "{m}"),
        }
    }
}
