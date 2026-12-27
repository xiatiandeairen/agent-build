//! Decisions only: argument parsing, config parsing, slot naming, git status parsing,
//! result bundle reading (JSON), path rewriting and output formatting. No IO, no clock, no processes,
//! so every rule here is tested without git or Xcode.
pub mod args;
pub mod builds;
pub mod cargo;
pub mod cargo_out;
pub mod config;
pub mod container;
pub mod json;
pub mod layout;
pub mod macho;
pub mod output;
pub mod project;
pub mod refusal;
pub mod report;
pub mod route;
pub mod slot;
pub mod slots;
pub mod status;
pub mod switch;
pub mod xcresult;
