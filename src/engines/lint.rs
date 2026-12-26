//! Lint engines: `eslint` and `vp lint`.

use std::path::Path;
use std::process::Command;

use super::{describe_exit, failed_package_outcome, failed_run_outcome, Engine};
use crate::report::normalize::{
    is_vp_timing_line, is_vp_zero_summary, parse_eslint_findings, parse_vp_findings, strip_ansi,
};
use crate::report::{AdapterOutcome, Coverage, State, UnitResult};
use crate::workspace::Package;

/// Lints one package with `eslint` or `vp lint`.
pub(super) fn run(root: &Path, package: &Package, binary: &Path, engine: Engine) -> AdapterOutcome {
    let args: &[&str] = match engine {
        Engine::Eslint => &["."],
        Engine::VpLint => &["lint", "."],
        _ => unreachable!(),
    };
    let output = Command::new(binary)
        .current_dir(&package.dir)
        .args(args)
        .output();
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let reason = format!("failed (cannot start: {error})");
            return failed_package_outcome(&package.rel, engine, &reason);
        }
    };

    let exit_code = output.status.code();
    let stdout_visible = has_visible_text(&output.stdout);
    let failure_text = has_failure_text(&output.stderr);
    let vp_clean = engine == Engine::VpLint && is_vp_clean_output(&output.stdout);
    let clean = exit_code == Some(0) && !failure_text && (!stdout_visible || vp_clean);
    let findings =
        matches!(exit_code, Some(0) | Some(1)) && !failure_text && stdout_visible && !vp_clean;
    if clean {
        AdapterOutcome {
            unit: UnitResult {
                package: Some(package.rel.clone()),
                state: State::Clean,
                coverage: Coverage::Complete,
                engine_exit: Some(0),
                error: None,
                findings: Vec::new(),
            },
            exit_code: 0,
            text_diagnostic: None,
            text_status: Some("clean".to_string()),
            text_stdout: output.stdout,
            text_stderr: output.stderr,
            text_newline_if_missing: true,
        }
    } else if findings {
        let code = exit_code.unwrap_or_default();
        let (extracted, unparsed) = if engine == Engine::VpLint {
            parse_vp_findings(engine.name(), root, &package.rel, &output.stdout)
        } else {
            parse_eslint_findings(engine.name(), root, &package.rel, &output.stdout)
        };
        AdapterOutcome {
            unit: UnitResult {
                package: Some(package.rel.clone()),
                state: State::Findings,
                coverage: if unparsed {
                    Coverage::Unknown
                } else {
                    Coverage::Complete
                },
                engine_exit: Some(i64::from(code)),
                error: None,
                findings: extracted,
            },
            exit_code: 1,
            text_diagnostic: None,
            text_status: Some(format!("findings (exit {code})")),
            text_stdout: output.stdout,
            text_stderr: output.stderr,
            text_newline_if_missing: true,
        }
    } else {
        failed_run_outcome(&package.rel, engine, output, &describe_exit(exit_code))
    }
}

fn has_visible_text(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    !strip_ansi(&text).trim().is_empty()
}

fn is_vp_clean_output(stdout: &[u8]) -> bool {
    let text = String::from_utf8_lossy(stdout);
    let stripped = strip_ansi(&text);
    let mut saw_line = false;
    let mut saw_zero_summary = false;
    for raw in stripped.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        saw_line = true;
        if is_vp_zero_summary(line) {
            saw_zero_summary = true;
        } else if !is_vp_timing_line(line) {
            return false;
        }
    }
    saw_line && saw_zero_summary
}

fn has_failure_text(bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    let stripped = strip_ansi(&text);
    stripped.lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        lower.starts_with("error:")
            || lower.starts_with("syntaxerror:")
            || lower.starts_with("typeerror:")
            || lower.starts_with("referenceerror:")
            || lower.starts_with("rangeerror:")
            || lower.starts_with("failed to parse")
            || lower.contains("failed to parse oxlint configuration")
            || lower.contains("cannot use import statement outside a module")
    })
}
