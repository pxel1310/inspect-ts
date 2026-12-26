//! Fallow engines: duplicate code, dead code, and complexity reports.

use std::path::Path;
use std::process::Command;

use serde_json::Value;

use super::{describe_exit, failed_package_outcome, failed_run_outcome, Engine};
use crate::report::normalize::fallow_findings;
use crate::report::{AdapterOutcome, Coverage, State, UnitResult};
use crate::workspace::Package;

const REPORT_ARGS: [&str; 7] = [
    "--format",
    "json",
    "--fail-on-issues",
    "--no-cache",
    "--root",
    ".",
    "--quiet",
];

/// Analyzes one package with a Fallow report command.
pub(super) fn run(root: &Path, package: &Package, binary: &Path, engine: Engine) -> AdapterOutcome {
    let subcommand: &[&str] = match engine {
        Engine::FallowDupes => &["dupes"],
        Engine::FallowDeadCode => &["dead-code"],
        Engine::FallowComplexity => &["health", "--complexity"],
        _ => unreachable!(),
    };
    let output = Command::new(binary)
        .current_dir(&package.dir)
        .args(subcommand)
        .args(REPORT_ARGS)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let reason = format!("failed (cannot start: {error})");
            return failed_package_outcome(&package.rel, engine, &reason);
        }
    };

    let code = match output.status.code() {
        Some(code @ (0 | 1)) => code,
        other => {
            return failed_run_outcome(&package.rel, engine, output, &describe_exit(other));
        }
    };
    let validated = validate_fallow_report(engine, &output.stdout).and_then(|(report, value)| {
        if code == 1 && report.issues == 0 {
            Err("exit 1 with zero Fallow issues".to_string())
        } else if report.no_source {
            Err("no source files analyzed".to_string())
        } else {
            Ok((report, value))
        }
    });
    let (report, value) = match validated {
        Ok(validated) => validated,
        Err(reason) => {
            let reason = format!("exit {code}: {reason}");
            return failed_run_outcome(&package.rel, engine, output, &reason);
        }
    };
    let entries = fallow_findings(engine.name(), &value, root, &package.rel, &output.stdout);
    // A report that counts no issues yet lists some is neither clean nor a failure.
    let findings = report.issues > 0;
    let partial = report.degraded || (!findings && entries.uncertain);
    let (state, status) = match (findings, partial) {
        (true, true) => (
            State::Partial,
            format!("findings (exit {code}), partial (degraded coverage)"),
        ),
        (true, false) => (State::Findings, format!("findings (exit {code})")),
        (false, true) => (State::Partial, "partial (degraded coverage)".to_string()),
        (false, false) => (State::Clean, "clean".to_string()),
    };
    let exit_code = i32::from(findings || partial);
    let coverage = if entries.uncertain {
        Coverage::Unknown
    } else if partial {
        Coverage::Partial
    } else {
        Coverage::Complete
    };
    AdapterOutcome {
        unit: UnitResult {
            package: Some(package.rel.clone()),
            state,
            coverage,
            engine_exit: Some(i64::from(code)),
            error: None,
            findings: entries.findings,
        },
        exit_code,
        text_diagnostic: None,
        text_status: Some(status),
        text_stdout: output.stdout,
        text_stderr: output.stderr,
        text_newline_if_missing: false,
    }
}

struct FallowReport {
    issues: u64,
    degraded: bool,
    no_source: bool,
}

fn validate_fallow_report(engine: Engine, bytes: &[u8]) -> Result<(FallowReport, Value), String> {
    let text =
        std::str::from_utf8(bytes).map_err(|_| "Fallow stdout is not valid UTF-8".to_string())?;
    if text.trim().is_empty() {
        return Err("Fallow stdout is empty".to_string());
    }
    let value: Value = serde_json::from_str(text).map_err(|_| "invalid Fallow JSON".to_string())?;
    let object = value
        .as_object()
        .ok_or_else(|| "Fallow report is not a JSON object".to_string())?;
    if object.contains_key("error") {
        return Err("Fallow error envelope".to_string());
    }
    let kind = match object.get("kind") {
        None => return Err("missing Fallow kind".to_string()),
        Some(Value::String(kind)) => kind.as_str(),
        Some(_) => return Err("invalid Fallow kind".to_string()),
    };
    let expected = match engine {
        Engine::FallowDupes => "dupes",
        Engine::FallowDeadCode => "dead-code",
        Engine::FallowComplexity => "health",
        _ => unreachable!(),
    };
    if kind != expected {
        return Err(format!("unexpected Fallow kind '{kind}'"));
    }
    let issues = match engine {
        Engine::FallowDupes => match object.get("clone_groups") {
            Some(Value::Array(items)) => items.len() as u64,
            _ => {
                return Err("missing or invalid Fallow field 'clone_groups'".to_string());
            }
        },
        Engine::FallowDeadCode => match object.get("total_issues").and_then(Value::as_u64) {
            Some(count) => count,
            None => {
                return Err("missing or invalid Fallow field 'total_issues'".to_string());
            }
        },
        Engine::FallowComplexity => match object.get("findings") {
            Some(Value::Array(items)) => items.len() as u64,
            _ => return Err("missing or invalid Fallow field 'findings'".to_string()),
        },
        _ => unreachable!(),
    };
    let mut degraded = false;
    let mut no_source = false;
    if let Some(diagnostics) = object.get("workspace_diagnostics") {
        let diagnostics = diagnostics
            .as_array()
            .ok_or_else(|| "missing or invalid Fallow field 'workspace_diagnostics'".to_string())?;
        for diagnostic in diagnostics {
            let diagnostic = diagnostic
                .as_object()
                .ok_or_else(|| "invalid Fallow workspace diagnostic".to_string())?;
            let kind = match diagnostic.get("kind") {
                Some(Value::String(kind)) => kind.as_str(),
                _ => return Err("invalid Fallow workspace diagnostic".to_string()),
            };
            let degrades = match diagnostic.get("degrades_analysis") {
                None => matches!(
                    kind,
                    "node-modules-missing" | "source-parse-degraded" | "no-source-files-analyzed"
                ),
                Some(Value::Bool(flag)) => *flag,
                Some(_) => return Err("invalid Fallow workspace diagnostic".to_string()),
            };
            if kind == "no-source-files-analyzed" {
                no_source = true;
            }
            if degrades {
                degraded = true;
            }
        }
    }
    Ok((
        FallowReport {
            issues,
            degraded,
            no_source,
        },
        value,
    ))
}
