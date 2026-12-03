//! Domain types and rules for Leafshutter.
//!
//! This crate decides what a visitor may see. It has no database, HTTP or
//! other I/O dependencies, so its rules can be tested exhaustively. Anything
//! that needs a clock or randomness takes it as an argument.

/// The version of Leafshutter, shared by every crate in the workspace.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_is_set() {
        assert!(!VERSION.is_empty());
    }
}
