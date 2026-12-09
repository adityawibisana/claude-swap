//! One error type for the whole library. Messages are written for the person
//! using the app: they say what happened and what to do, and never carry a
//! token or the contents of a credential.

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A plain message for the person using the app.
    #[error("{0}")]
    Msg(String),

    #[error("{context}: {source}")]
    Io {
        context: String,
        #[source]
        source: std::io::Error,
    },

    #[error("{path} could not be read as JSON: {source}")]
    Json {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },

    #[error(
        "{0} is held by another program. Claude Code is probably refreshing its sign-in; try again in a few seconds."
    )]
    LockTimeout(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub fn msg(text: impl Into<String>) -> Error {
    Error::Msg(text.into())
}

/// Attach a short description to an I/O error.
pub trait IoContext<T> {
    fn ctx(self, context: impl FnOnce() -> String) -> Result<T>;
}

impl<T> IoContext<T> for std::io::Result<T> {
    fn ctx(self, context: impl FnOnce() -> String) -> Result<T> {
        self.map_err(|source| Error::Io {
            context: context(),
            source,
        })
    }
}
