//! Writes to stdout and stderr without panicking when a stream is closed or full.

use std::io::{self, Write};

use crate::report::AdapterOutcome;

/// Writes all of `bytes` to stdout.
pub(crate) fn write_stdout(bytes: &[u8]) -> io::Result<()> {
    let mut out = io::stdout().lock();
    out.write_all(bytes)?;
    out.flush()
}

/// Writes `text` to stdout and ignores write errors, so they do not change the exit code.
pub(crate) fn write_text(text: &str) {
    let _ = write_stdout(text.as_bytes());
}

/// Writes one `inspect:` line to stderr and ignores write errors.
pub(crate) fn warn(message: &str) {
    let _ = writeln!(io::stderr().lock(), "inspect: {message}");
}

/// Writes a report to stdout and returns `exit_code`, or 4 after reporting that the write failed.
pub(crate) fn write_report(text: &str, exit_code: i32) -> i32 {
    match write_stdout(text.as_bytes()) {
        Ok(()) => exit_code,
        Err(error) => {
            warn(&format!("cannot write report: {error}"));
            4
        }
    }
}

/// Writes the outcome of one package or file in text format.
pub(crate) fn emit_text(outcome: &AdapterOutcome, label: &str, engine: &str) {
    if let Some(diagnostic) = &outcome.text_diagnostic {
        warn(diagnostic);
    }
    if let Some(status) = &outcome.text_status {
        write_text(&format!("{label} [{engine}]: {status}\n"));
    }
    forward_stdout(&outcome.text_stdout, outcome.text_newline_if_missing);
    forward_stderr(&outcome.text_stderr);
}

/// Writes the stderr part of an outcome whose stdout is replaced by a JSON report.
pub(crate) fn emit_json_stderr(outcome: &AdapterOutcome) {
    if let Some(diagnostic) = &outcome.text_diagnostic {
        warn(diagnostic);
    }
    forward_stderr(&outcome.text_stderr);
}

fn forward_stdout(bytes: &[u8], newline_if_missing: bool) {
    if bytes.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(bytes);
    if newline_if_missing && !bytes.ends_with(b"\n") {
        let _ = out.write_all(b"\n");
    }
    let _ = out.flush();
}

fn forward_stderr(bytes: &[u8]) {
    if !bytes.is_empty() {
        let mut err = io::stderr().lock();
        let _ = err.write_all(bytes);
        let _ = err.flush();
    }
}
