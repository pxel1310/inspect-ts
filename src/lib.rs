//! Read-only TypeScript/Node diagnostics with local engines.
//!
//! `inspect` runs the engines that a trusted project already has, normalizes
//! their output into one versioned report, and never edits the project.

pub mod cli;
pub mod engines;
pub mod report;
pub mod runner;
pub mod workspace;

/// Runs the CLI on the process arguments and returns the exit code.
pub fn run() -> i32 {
    cli::run()
}
