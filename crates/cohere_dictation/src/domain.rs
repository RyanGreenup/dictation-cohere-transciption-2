//! Errors shared across commands.

use std::{fmt, io};

/// A command failure and its process exit code.
#[derive(Debug)]
pub struct Error {
    code: u8,
    message: String,
}

impl Error {
    pub(crate) fn new(code: u8, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }

    pub(crate) fn context(action: &str, cause: impl fmt::Display) -> Self {
        Self::new(1, format!("{action}: {cause}"))
    }

    pub(crate) fn command(name: &str, cause: &io::Error) -> Self {
        if cause.kind() == io::ErrorKind::NotFound {
            Self::new(1, format!("`{name}` not found on PATH"))
        } else {
            Self::context(&format!("could not run {name}"), cause)
        }
    }

    /// Process exit code for this failure.
    pub fn exit_code(&self) -> u8 {
        self.code
    }
}

impl fmt::Display for Error {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str(&self.message)
    }
}

impl std::error::Error for Error {}
