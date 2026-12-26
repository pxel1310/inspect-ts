//! Command line: argument parsing, dispatch, and output streams.

pub(crate) mod args;
pub(crate) mod output;

use std::path::Path;

use crate::engines::{Engine, ENGINES};
use crate::report::merge;
use crate::runner;
use crate::workspace::resolve_target;
use args::{Format, Invocation};

/// Runs the CLI on the process arguments and returns the exit code.
pub(crate) fn run() -> i32 {
    dispatch().unwrap_or_else(|message| {
        output::warn(&message);
        2
    })
}

/// Runs the requested mode. An `Err` is a usage or input error.
fn dispatch() -> Result<i32, String> {
    let engines = ENGINES.map(Engine::name);
    match args::parse(std::env::args_os().skip(1))? {
        Invocation::Help => {
            output::write_text(args::HELP);
            Ok(0)
        }
        Invocation::All { target, options } => {
            let root = resolve_target(Path::new(&target))?;
            runner::all::run(&root, options, &engines)
        }
        Invocation::Merge {
            reports,
            baseline,
            format,
        } => merge::run(
            &reports,
            baseline.as_ref(),
            format == Format::Json,
            &engines,
        ),
        Invocation::Single { target, options } => {
            let root = resolve_target(Path::new(&target))?;
            runner::run_single(&root, options)
        }
    }
}
