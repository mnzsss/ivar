//! The seam to each harness's usage importer.

use std::io;

use super::{claude_code, codex};
use crate::domain::context::usage::{Declaration, Harness, Parsed};

pub use codex::usage::identity as codex_identity;

/// Parse one log file of `harness`.
pub fn parse(harness: Harness, lines: impl Iterator<Item = io::Result<String>>) -> Parsed {
    match harness {
        Harness::ClaudeCode => claude_code::usage::parse(lines),
        Harness::Codex => codex::usage::parse(lines),
    }
}

/// What the importer of `harness` reads and what it cannot.
#[must_use]
pub const fn declaration(harness: Harness) -> Declaration {
    match harness {
        Harness::ClaudeCode => claude_code::usage::DECLARATION,
        Harness::Codex => codex::usage::DECLARATION,
    }
}

/// The hook output the log of `harness` shows before the main agent's first
/// request. Empty when the harness's log does not carry it.
pub fn hook_output_before_first_request(
    harness: Harness,
    lines: impl Iterator<Item = io::Result<String>>,
) -> String {
    match harness {
        Harness::ClaudeCode => claude_code::usage::hook_output_before_first_request(lines),
        Harness::Codex => String::new(),
    }
}
