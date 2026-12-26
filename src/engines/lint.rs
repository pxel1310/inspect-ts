//! Lint and format check engines: `eslint`, `vp lint`, and `vp fmt --check`.

use std::path::Path;
use std::process::Command;

use super::{describe_exit, failed_package_outcome, failed_run_outcome, Engine};
use crate::report::normalize::{
    is_vp_fmt_clean_summary, is_vp_fmt_progress_line, is_vp_timing_line, is_vp_zero_summary,
    parse_eslint_findings, parse_vp_findings, parse_vp_fmt_findings, strip_ansi,
};
use crate::report::{AdapterOutcome, Coverage, State, UnitResult};
use crate::workspace::Package;

/// Checks one package with `eslint`, `vp lint`, or `vp fmt --check`.
pub(super) fn run(root: &Path, package: &Package, binary: &Path, engine: Engine) -> AdapterOutcome {
    let args: &[&str] = match engine {
        Engine::Eslint => &["."],
        Engine::VpLint => &["lint", "."],
        Engine::VpFmt => &["fmt", "--check", "."],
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
    let failure_text = has_failure_text(&output.stderr)
        || (engine == Engine::VpFmt && has_fmt_failure_text(&output.stderr));
    let vp_clean = match engine {
        Engine::VpLint => is_vp_clean_output(&output.stdout, is_vp_zero_summary, is_vp_timing_line),
        Engine::VpFmt => is_vp_clean_output(
            &output.stdout,
            is_vp_fmt_clean_summary,
            is_vp_fmt_progress_line,
        ),
        _ => false,
    };
    let clean = exit_code == Some(0) && !failure_text && (!stdout_visible || vp_clean);
    let has_findings =
        matches!(exit_code, Some(0) | Some(1)) && !failure_text && stdout_visible && !vp_clean;
    let parsed = has_findings
        .then(|| {
            let parse = match engine {
                Engine::VpLint => parse_vp_findings,
                Engine::VpFmt => parse_vp_fmt_findings,
                _ => parse_eslint_findings,
            };
            parse(engine.name(), root, &package.rel, &output.stdout)
        })
        // Format check output that names no unformatted file is an engine error.
        .filter(|(findings, _)| {
            engine != Engine::VpFmt || findings.iter().any(|finding| finding.location.is_some())
        });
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
    } else if let Some((findings, unparsed)) = parsed {
        let code = exit_code.unwrap_or_default();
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
                findings,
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

/// Whether stdout has a success summary and otherwise only progress lines.
fn is_vp_clean_output(
    stdout: &[u8],
    is_summary: fn(&str) -> bool,
    is_progress: fn(&str) -> bool,
) -> bool {
    let text = String::from_utf8_lossy(stdout);
    let stripped = strip_ansi(&text);
    let mut saw_summary = false;
    for raw in stripped.lines() {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if is_summary(line) {
            saw_summary = true;
        } else if !is_progress(line) {
            return false;
        }
    }
    saw_summary
}

/// Whether `vp fmt` stderr describes a problem on any line other than a `note:`.
///
/// `vp fmt --check` reports unformatted files on stdout, so its stderr can be
/// read more strictly than lint stderr.
fn has_fmt_failure_text(bytes: &[u8]) -> bool {
    const FAILURES: [&str; 17] = [
        "errors",
        "fail",
        "fails",
        "failed",
        "failure",
        "failures",
        "fatal",
        "panicked",
        "cannot",
        "can t",
        "could not",
        "unable to",
        "invalid",
        "unknown",
        "unexpected",
        "not found",
        "timed out",
    ];
    let text = String::from_utf8_lossy(bytes);
    strip_ansi(&text).lines().any(|line| {
        let lower = line.trim().to_ascii_lowercase();
        let words: Vec<&str> = lower
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .filter(|word| !word.is_empty())
            .collect();
        let padded = format!(" {} ", words.join(" "));
        !lower.starts_with("note:")
            && (FAILURES.iter().any(|failure| padded.contains(&format!(" {failure} ")))
                // `error` and JavaScript error names, such as `AggregateError`.
                || words.iter().any(|word| word.ends_with("error")))
    })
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
