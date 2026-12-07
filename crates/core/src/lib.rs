//! Domain types and rules for Leafshutter.
//!
//! This crate decides what a visitor may see. It has no database, HTTP or
//! other I/O dependencies, so its rules can be tested exhaustively. Anything
//! that needs a clock or randomness takes it as an argument.

pub mod accounts;
pub mod capture;
pub mod counts;
pub mod ids;
pub mod links;
pub mod media_type;
pub mod metadata;
pub mod permissions;
pub mod releases;
pub mod schedule;
pub mod search;
pub mod second_factor;
pub mod slug;
pub mod snippets;
pub mod sort_key;
pub mod svg;
pub mod tags;
pub mod tokens;
pub mod visibility;

/// The version of Leafshutter, shared by every crate in the workspace.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
