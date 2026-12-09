//! What can go wrong reading or writing audio files.

/// An audio error: a file couldn't be read or written, or doesn't hold
/// what the change needs.
#[derive(Debug)]
pub enum AudioError {
    Io(std::io::Error),
    /// In English: a bug's or a damaged file's description.
    Invalid(String),
}

pub type AudioResult<T> = Result<T, AudioError>;

impl std::fmt::Display for AudioError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AudioError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for AudioError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
