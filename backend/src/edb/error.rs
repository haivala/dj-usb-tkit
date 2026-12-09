//! What can go wrong reading or writing an eDB.

/// An eDB error: an SQLite/SQLCipher call failed, or the file doesn't hold
/// what a read or write needs.
#[derive(Debug)]
pub enum EdbError {
    Sql(rusqlite::Error),
    /// In English: a bug's or a damaged file's description.
    Invalid(String),
}

pub type EdbResult<T> = Result<T, EdbError>;

impl std::fmt::Display for EdbError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Sql(err) => write!(f, "{err}"),
            Self::Invalid(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for EdbError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Sql(err) => Some(err),
            Self::Invalid(_) => None,
        }
    }
}

impl From<rusqlite::Error> for EdbError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Sql(err)
    }
}
