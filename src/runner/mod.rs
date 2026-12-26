//! Execution modes: one engine, or every applicable engine.

pub(crate) mod all;

use std::ffi::OsString;
use std::path::Path;

use crate::cli::args::Format;
use crate::cli::output::{emit_json_stderr, emit_text, write_report};
use crate::engines::language::{self, RunMode};
use crate::engines::{
    failed_package_outcome, missing_package_outcome, resolve_engine, resolve_explicit_file,
    run_package_engine, Engine, Resolution,
};
use crate::report::ReportData;
use crate::workspace;

/// Options of a run with one engine.
pub(crate) struct SingleOptions {
    pub(crate) engine: Engine,
    pub(crate) tool: Option<OsString>,
    pub(crate) file: Option<OsString>,
    pub(crate) range: Option<OsString>,
    pub(crate) jar: Option<OsString>,
    pub(crate) language: Option<OsString>,
    pub(crate) format: Format,
}

/// Runs one engine and returns the exit code. An `Err` is a usage or input error.
pub(crate) fn run_single(root: &Path, options: SingleOptions) -> Result<i32, String> {
    if options.engine.is_language() {
        run_language_file(root, options)
    } else {
        run_packages(root, options)
    }
}

fn run_language_file(root: &Path, options: SingleOptions) -> Result<i32, String> {
    let engine = options.engine.name();
    let running = language::run(
        root,
        engine,
        language::Options {
            file: options.file,
            range: options.range,
            tool: options.tool,
            jar: options.jar,
            language: options.language,
        },
        RunMode::Single,
    )?;
    let exit_code = running.outcome.exit_code;
    if options.format == Format::Text {
        emit_text(&running.outcome, &running.file, engine);
        return Ok(exit_code);
    }
    emit_json_stderr(&running.outcome);
    let mut report = ReportData::new(engine, Vec::new(), Some(running.file), running.range);
    report.units.push(running.outcome.unit);
    Ok(write_report(&report.render_json(), exit_code))
}

fn run_packages(root: &Path, options: SingleOptions) -> Result<i32, String> {
    let engine = options.engine;
    for (flag, value) in [
        ("--file", &options.file),
        ("--range", &options.range),
        ("--jar", &options.jar),
        ("--language", &options.language),
    ] {
        if value.is_some() {
            return Err(format!("{flag} is only supported with a language engine"));
        }
    }
    let tool = match &options.tool {
        Some(_) if !engine.is_fallow() => {
            return Err(format!(
                "--tool is only supported with fallow or language engines (got '{}')",
                engine.name()
            ))
        }
        Some(path) => Some(resolve_explicit_file(Path::new(path), "--tool")?),
        None => None,
    };

    let packages = workspace::discover(root)?;
    let scope = packages.iter().map(|package| package.rel.clone()).collect();
    let mut report = ReportData::new(engine.name(), scope, None, None);
    let mut worst = 0;
    for package in &packages {
        let resolution = match &tool {
            Some(tool) => Resolution::Found(tool.clone()),
            None => resolve_engine(root, &package.dir, engine.binary()),
        };
        let outcome = match resolution {
            Resolution::Missing => missing_package_outcome(&package.rel, engine.binary()),
            Resolution::Invalid(reason) => failed_package_outcome(&package.rel, engine, &reason),
            Resolution::Found(binary) => run_package_engine(root, package, engine, &binary),
        };
        worst = worst.max(outcome.exit_code);
        match options.format {
            Format::Text => emit_text(&outcome, &package.rel, engine.name()),
            Format::Json => {
                emit_json_stderr(&outcome);
                report.units.push(outcome.unit);
            }
        }
    }
    Ok(match options.format {
        Format::Text => worst,
        Format::Json => write_report(&report.render_json(), worst),
    })
}
