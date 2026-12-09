//! What can go wrong analysing a track.

/// An analysis error: the detector failed on the audio it was given.
#[derive(Debug)]
pub enum AnalysisError {
    /// In English: the detector's description.
    Detection(String),
}

pub type AnalysisResult<T> = Result<T, AnalysisError>;

impl std::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Detection(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for AnalysisError {}
