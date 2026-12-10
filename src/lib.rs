//! Doppelstate's deterministic API simulation engine.
//!
//! The crate is intentionally local-only: specifications and traces are JSON
//! data, and replay does not require a network service.

pub mod compare;
pub mod diff;
mod duplicates;
pub mod engine;
pub mod replay;
pub mod spec;
pub mod trace;
