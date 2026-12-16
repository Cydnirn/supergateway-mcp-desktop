//! The one secret this app touches: the OAuth approval PIN.
//!
//! Rules (CONTRACTS invariant 2 and 3):
//! - Read only on an explicit click, never at startup, never for health.
//! - Never enters a `Debug` output, a log line, or a panic message.
//! - Held in memory only while revealed.

use std::fmt;
use std::path::PathBuf;

pub const PIN_PATH: &str = "/home/cydnirn/mcp-gateway/secrets/approve-pin";

/// How long a revealed PIN stays on screen. Long enough to type on a phone,
/// short enough that leaving the window open does not leave it exposed.
pub const REVEAL_SECS: u64 = 30;

/// A PIN that can be displayed but not accidentally printed.
#[derive(Clone, PartialEq, Eq)]
pub struct Pin(String);

impl Pin {
    /// Reads the PIN file. Returns `Err` with a human message; never includes
    /// file contents.
    pub fn load(path: &str) -> Result<Self, String> {
        let path = PathBuf::from(path);
        let meta = std::fs::metadata(&path)
            .map_err(|e| format!("cannot stat {}: {e}", path.display()))?;

        // A world-readable PIN file is worth saying out loud.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = meta.permissions().mode() & 0o777;
            if mode & 0o077 != 0 {
                return Err(format!(
                    "{} is mode {:o}; expected 600. Refusing to display a world-readable PIN.",
                    path.display(),
                    mode
                ));
            }
        }

        let raw = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(format!("{} is empty", path.display()));
        }
        Ok(Self(trimmed.to_string()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Redacted: a stray `{:?}` on a struct holding this must not leak it.
impl fmt::Debug for Pin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Pin(<redacted>)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_is_redacted() {
        let p = Pin("SUPERSECRET".into());
        let shown = format!("{p:?}");
        assert!(!shown.contains("SUPERSECRET"), "leaked: {shown}");
        assert!(shown.contains("redacted"));
    }

    #[test]
    fn display_is_available_to_the_reveal_handler() {
        let p = Pin("abc123".into());
        assert_eq!(p.as_str(), "abc123");
    }

    #[test]
    fn missing_file_is_an_error_not_a_panic() {
        let e = Pin::load("/nonexistent/pin").unwrap_err();
        assert!(e.contains("cannot stat"), "{e}");
    }
}
