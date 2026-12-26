//! Engine adapters: each runs one local engine and returns a normalized outcome.

mod fallow;
pub(crate) mod language;
mod lint;
mod types;

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Output;

use crate::report::{
    enforce_findings_coverage, fallback_findings, AdapterOutcome, Coverage, State, UnitResult,
};
use crate::workspace::Package;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Engine {
    Tsc,
    Tsrs,
    Eslint,
    VpLint,
    VpFmt,
    FallowDupes,
    FallowDeadCode,
    FallowComplexity,
    Typos,
    Harper,
    LanguageTool,
}

impl Engine {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        ENGINES.into_iter().find(|engine| engine.name() == name)
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Engine::Tsc => "tsc",
            Engine::Tsrs => "tsrs",
            Engine::Eslint => "eslint",
            Engine::VpLint => "vp-lint",
            Engine::VpFmt => "vp-fmt",
            Engine::FallowDupes => "fallow-dupes",
            Engine::FallowDeadCode => "fallow-dead-code",
            Engine::FallowComplexity => "fallow-complexity",
            Engine::Typos => "typos",
            Engine::Harper => "harper",
            Engine::LanguageTool => "languagetool",
        }
    }

    pub(crate) fn binary(self) -> &'static str {
        match self {
            Engine::VpLint | Engine::VpFmt => "vp",
            Engine::FallowDupes | Engine::FallowDeadCode | Engine::FallowComplexity => "fallow",
            other => other.name(),
        }
    }

    pub(crate) fn is_fallow(self) -> bool {
        matches!(
            self,
            Engine::FallowDupes | Engine::FallowDeadCode | Engine::FallowComplexity
        )
    }

    pub(crate) fn is_language(self) -> bool {
        matches!(self, Engine::Typos | Engine::Harper | Engine::LanguageTool)
    }
}

pub(crate) const ENGINES: [Engine; 11] = [
    Engine::Tsc,
    Engine::Tsrs,
    Engine::Eslint,
    Engine::VpLint,
    Engine::VpFmt,
    Engine::FallowDupes,
    Engine::FallowDeadCode,
    Engine::FallowComplexity,
    Engine::Typos,
    Engine::Harper,
    Engine::LanguageTool,
];

pub(crate) enum Resolution {
    Found(PathBuf),
    Missing,
    Invalid(String),
}

/// Finds `engine` in the nearest `node_modules/.bin`, from the package up to `root`.
pub(crate) fn resolve_engine(root: &Path, package_dir: &Path, engine: &str) -> Resolution {
    let mut current = Some(package_dir);
    while let Some(dir) = current {
        let candidate = dir.join("node_modules").join(".bin").join(engine);
        if fs::symlink_metadata(&candidate).is_ok() {
            let resolved = match fs::canonicalize(&candidate) {
                Ok(path) => path,
                Err(error) => return Resolution::Invalid(format!("cannot be resolved: {error}")),
            };
            if !resolved.starts_with(root) {
                return Resolution::Invalid("resolves outside target root".to_string());
            }
            if !resolved.is_file() {
                return Resolution::Invalid("is not a file".to_string());
            }
            return Resolution::Found(resolved);
        }
        if dir == root {
            break;
        }
        current = dir.parent();
    }
    Resolution::Missing
}

/// Resolves the absolute path given with `flag` to its canonical file.
pub(crate) fn resolve_explicit_file(path: &Path, flag: &str) -> Result<PathBuf, String> {
    if !path.is_absolute() {
        return Err(format!(
            "{flag} requires an absolute path: '{}'",
            path.display()
        ));
    }
    let resolved = fs::canonicalize(path).map_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            format!("{flag} not found: '{}'", path.display())
        } else {
            format!("cannot access {flag} '{}': {error}", path.display())
        }
    })?;
    if !resolved.is_file() {
        return Err(format!("{flag} is not a file: '{}'", path.display()));
    }
    Ok(resolved)
}

/// Runs a package engine; language engines use [`language::run`] instead.
pub(crate) fn run_package_engine(
    root: &Path,
    package: &Package,
    engine: Engine,
    binary: &Path,
) -> AdapterOutcome {
    let mut outcome = match engine {
        Engine::Tsc | Engine::Tsrs => types::run(root, package, binary, engine),
        Engine::Eslint | Engine::VpLint | Engine::VpFmt => lint::run(root, package, binary, engine),
        Engine::FallowDupes | Engine::FallowDeadCode | Engine::FallowComplexity => {
            fallow::run(root, package, binary, engine)
        }
        Engine::Typos | Engine::Harper | Engine::LanguageTool => unreachable!(),
    };
    enforce_findings_coverage(&mut outcome.unit);
    outcome
}

pub(crate) fn missing_package_outcome(package: &str, binary: &str) -> AdapterOutcome {
    error_outcome(
        Some(package),
        &format!("package '{package}'"),
        State::Missing,
        format!("missing local engine '{binary}' under target root"),
    )
}

pub(crate) fn missing_language_outcome(file: &str, error: &str) -> AdapterOutcome {
    error_outcome(
        None,
        &format!("file '{file}'"),
        State::Missing,
        error.to_string(),
    )
}

/// Reports a package engine that failed before it produced output.
pub(crate) fn failed_package_outcome(
    package: &str,
    engine: Engine,
    reason: &str,
) -> AdapterOutcome {
    error_outcome(
        Some(package),
        &format!("package '{package}'"),
        State::Failed,
        format!("engine '{}' {reason}", engine.name()),
    )
}

/// Reports a package engine that ran and failed, and keeps its output.
fn failed_run_outcome(
    package: &str,
    engine: Engine,
    output: Output,
    reason: &str,
) -> AdapterOutcome {
    let mut outcome = failed_package_outcome(package, engine, &format!("failed ({reason})"));
    outcome.unit.engine_exit = output.status.code().map(i64::from);
    outcome.unit.findings = fallback_findings(engine.name(), Some(package), &output.stdout);
    outcome.text_newline_if_missing = !engine.is_fallow();
    outcome.text_stdout = output.stdout;
    outcome.text_stderr = output.stderr;
    outcome
}

/// Describes how an engine process ended, for a failure message.
fn describe_exit(code: Option<i32>) -> String {
    code.map_or_else(
        || "terminated by signal".to_string(),
        |code| format!("exit {code}"),
    )
}

/// Builds the outcome of a missing or failed engine without output.
fn error_outcome(
    package: Option<&str>,
    label: &str,
    state: State,
    error: String,
) -> AdapterOutcome {
    AdapterOutcome {
        exit_code: if state == State::Missing { 3 } else { 4 },
        text_diagnostic: Some(format!("{label}: {error}")),
        text_status: None,
        text_stdout: Vec::new(),
        text_stderr: Vec::new(),
        text_newline_if_missing: false,
        unit: UnitResult {
            package: package.map(str::to_string),
            state,
            coverage: Coverage::Unknown,
            engine_exit: None,
            error: Some(error),
            findings: Vec::new(),
        },
    }
}
