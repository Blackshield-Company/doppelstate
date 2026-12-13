//! Doppelstate's deterministic API simulation engine.
//!
//! The crate is intentionally local-only: specifications and traces are JSON
//! data, and replay does not require a network service.

pub mod capture;
pub mod compare;
pub mod diff;
mod duplicates;
pub mod engine;
pub mod har;
mod hash;
pub mod lint;
mod query;
pub mod replay;
pub mod server;
pub mod spec;
pub mod trace;
mod validation;
