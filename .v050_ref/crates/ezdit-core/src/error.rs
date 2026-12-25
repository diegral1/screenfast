//! One user-facing error type shared by every crate.
//!
//! Every `Display` implementation is one actionable sentence a toast can show unchanged. Library
//! code returns [`Result`]; the UI logs the same value with `tracing` before displaying it.

use thiserror::Error;

/// Convenience alias for fallible operations that end up in the UI.
pub type Result<T, E = UserError> = std::result::Result<T, E>;

/// An error whose `Display` text is safe to show to the user.
#[derive(Debug, Error)]
pub enum UserError {
    /// A project file could not be opened.
    #[error("Could not open this project: {message}")]
    Project {
        /// What exactly failed, in one sentence.
        message: String,
    },

    /// A file could not be read or written.
    #[error("Could not access {path}: {message}")]
    Io {
        /// The path involved, when known.
        path: String,
        /// The underlying reason.
        message: String,
    },

    /// A media file is missing, unsupported or damaged.
    #[error("Could not use this media: {message}")]
    Media {
        /// What exactly failed, in one sentence.
        message: String,
    },

    /// Export failed.
    #[error("Export failed: {message}")]
    Export {
        /// What exactly failed, in one sentence.
        message: String,
    },

    /// Recording or capture failed.
    #[error("Recording failed: {message}")]
    Capture {
        /// What exactly failed, in one sentence.
        message: String,
    },

    /// A platform permission is missing.
    #[error("Permission needed: {message}")]
    Permission {
        /// The permission and the shortest path to grant it.
        message: String,
    },

    /// A feature is not available in this build yet.
    #[error("{feature} is not available in this build yet.")]
    NotImplemented {
        /// Human-readable feature name.
        feature: &'static str,
    },
}

impl UserError {
    /// Creates a project error.
    #[must_use]
    pub fn project(message: impl Into<String>) -> Self {
        Self::Project {
            message: message.into(),
        }
    }

    /// Creates a media error.
    #[must_use]
    pub fn media(message: impl Into<String>) -> Self {
        Self::Media {
            message: message.into(),
        }
    }

    /// Creates an I/O error with the path that failed.
    #[must_use]
    pub fn io(path: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Io {
            path: path.into(),
            message: message.into(),
        }
    }

    /// Creates a permission error.
    #[must_use]
    pub fn permission(message: impl Into<String>) -> Self {
        Self::Permission {
            message: message.into(),
        }
    }

    /// Returns the message shown to the user.
    #[must_use]
    pub fn message(&self) -> String {
        self.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_one_sentence() {
        let error = UserError::permission(
            "enable Screen Recording for ezdit in System Settings → Privacy & Security.",
        );
        let text = error.to_string();
        assert!(text.contains("Screen Recording"));
        assert!(text.starts_with("Permission needed:"));
    }
}
