//! testwise: the engine behind the `testwise` command. The binary in `main.rs` is a thin shell around it,
//! and the integration tests drive the same code.

pub mod classfile;
pub mod client;
pub mod config;
pub mod daemon;
pub mod engine;
pub mod file_hashes;
pub mod fingerprint;
pub mod gradle;
pub mod home;
pub mod index;
pub mod junit;
pub mod model;
pub mod protocol;
pub mod queue;
pub mod results;
pub mod runner;
pub mod select;
pub mod source_scan;
pub mod state;
pub mod store;
pub mod summary;
pub mod util;
pub mod verify;
