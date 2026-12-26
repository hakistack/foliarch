use crate::Diagnostics;

/// Result of a Foliarch operation.
pub type Result<T, E = Error> = std::result::Result<T, E>;

/// Why an operation failed.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Reading or writing failed.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    /// The input is not a format Foliarch recognises.
    #[error("unrecognised input format: {0}")]
    UnknownFormat(String),
    /// Both formats are known, but no converter connects them.
    #[error("conversion from {from} to {to} is not implemented")]
    UnsupportedConversion {
        /// Detected input format.
        from: String,
        /// Requested output format.
        to: String,
    },
    /// The document is encrypted.
    #[error("the document is encrypted, which is not supported")]
    Encrypted,
    /// The document is damaged or violates its format.
    #[error("invalid document ({part}): {message}")]
    InvalidDocument {
        /// Container part or structure where the problem is.
        part: String,
        /// What is wrong with it.
        message: String,
    },
    /// The document exceeds a configured [`Limits`](crate::Limits) value.
    #[error("resource limit exceeded: {limit} (maximum {max})")]
    LimitExceeded {
        /// Name of the limit.
        limit: &'static str,
        /// Its configured value.
        max: u64,
    },
    /// No usable font is available.
    #[error("no usable font: {0}")]
    NoFont(String),
    /// The text of a picture could not be read.
    #[error("text recognition: {0}")]
    Recognition(String),
    /// Writing the output format failed.
    #[error("could not write {format}: {message}")]
    Export {
        /// Output format.
        format: &'static str,
        /// What went wrong.
        message: String,
    },
    /// Strict mode refused a conversion that would lose fidelity.
    #[error("strict mode: the conversion would lose fidelity ({} issue(s))", .0.len())]
    Strict(Diagnostics),
}

impl Error {
    /// Shorthand for [`Error::InvalidDocument`].
    pub fn invalid(part: impl Into<String>, message: impl ToString) -> Self {
        Self::InvalidDocument {
            part: part.into(),
            message: message.to_string(),
        }
    }
}
