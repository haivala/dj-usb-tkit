//! What can go wrong reading or writing ANLZ files.

/// An ANLZ error: a file couldn't be read or written, or doesn't hold what
/// a change needs.
#[derive(Debug)]
pub enum AnlzError {
    Io(std::io::Error),
    /// In English: a bug's or a damaged file's description.
    Invalid(String),
}

pub type AnlzResult<T> = Result<T, AnlzError>;

impl std::fmt::Display for AnlzError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AnlzError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for AnlzError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
