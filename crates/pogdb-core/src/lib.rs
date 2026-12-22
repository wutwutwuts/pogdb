//! Core types, paths and configuration for pogdb.
//!
//! This crate is the bottom of the dependency graph: no runtime, no I/O beyond
//! resolving the pogdb home directory and (de)serializing `config.toml`.

pub mod config;
pub mod error;
pub mod paths;

pub use config::Config;
pub use error::{PogdbError, Result};
pub use paths::PogdbPaths;
