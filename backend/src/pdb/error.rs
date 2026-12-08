//! What can go wrong reading or writing a PDB.

/// A PDB error: the file couldn't be read or written, or its bytes (or the
/// change asked of them) don't make a PDB the writers can produce.
#[derive(Debug)]
pub enum PdbError {
    Io(std::io::Error),
    /// In English: a bug's or a damaged file's description.
    Invalid(String),
}

pub type PdbResult<T> = Result<T, PdbError>;

impl std::fmt::Display for PdbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Io(err) => write!(f, "{err}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for PdbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            Self::Invalid(_) => None,
        }
    }
}

impl From<std::io::Error> for PdbError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
