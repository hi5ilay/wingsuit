//! Wingsuit's engine: everything except the window.
//!
//! The flow is `instant` (no model needed) -> `agent` (model + tools) ->
//! `safety` (may this run?) -> `computer` (do it) -> `memory` (learn from it).

pub mod action;
pub mod agent;
pub mod apps;
pub mod computer;
pub mod download;
#[cfg(windows)]
pub mod engine;
pub mod instant;
pub mod llm;
pub mod memory;
pub mod safety;
#[cfg(windows)]
pub mod windows_pc;
