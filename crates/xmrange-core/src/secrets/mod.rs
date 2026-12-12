use std::fmt;

pub mod key_file;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretError {
    Corrupt(String),
    Io(String),
}

impl fmt::Display for SecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SecretError::Corrupt(m) => write!(f, "the saved key is unreadable ({m}); it was left untouched"),
            SecretError::Io(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for SecretError {}
