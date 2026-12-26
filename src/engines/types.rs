//! Type-check engines: `tsc` and `tsrs`.

use std::fs;
use std::io;
#[cfg(unix)]
use std::os::unix::fs::DirBuilderExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use super::{describe_exit, failed_package_outcome, failed_run_outcome, Engine};
use crate::report::normalize::parse_type_findings;
use crate::report::{AdapterOutcome, Coverage, State, UnitResult};
use crate::workspace::Package;

/// Type-checks one package with `tsc` or `tsrs`.
pub(super) fn run(root: &Path, package: &Package, binary: &Path, engine: Engine) -> AdapterOutcome {
    let temp_dir = match create_temp_dir(root) {
        Ok(dir) => dir,
        Err(error) => {
            let reason = format!("failed (cannot create temporary build info directory: {error})");
            return failed_package_outcome(&package.rel, engine, &reason);
        }
    };
    let build_info = temp_dir.join("tsconfig.tsbuildinfo");
    let output = Command::new(binary)
        .current_dir(&package.dir)
        .args([
            "-p",
            "tsconfig.json",
            "--noEmit",
            "--pretty",
            "false",
            "--incremental",
            "--tsBuildInfoFile",
        ])
        .arg(&build_info)
        .output();
    let _ = fs::remove_dir_all(&temp_dir);
    let output = match output {
        Ok(output) => output,
        Err(error) => {
            let reason = format!("failed (cannot start: {error})");
            return failed_package_outcome(&package.rel, engine, &reason);
        }
    };

    let exit_code = output.status.code();
    let is_diagnostic = match (engine, exit_code) {
        (Engine::Tsc, Some(1)) => true,
        (Engine::Tsc, Some(2)) => has_ts_diagnostics(&output.stdout, &output.stderr),
        (Engine::Tsrs, Some(2)) => true,
        _ => false,
    };
    if exit_code == Some(0) {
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
    } else if is_diagnostic {
        let code = exit_code.unwrap_or_default();
        let (findings, unparsed) = parse_type_findings(
            engine.name(),
            root,
            &package.rel,
            &output.stdout,
            &output.stderr,
        );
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
            text_status: Some(format!("diagnostics (exit {code})")),
            text_stdout: output.stdout,
            text_stderr: output.stderr,
            text_newline_if_missing: true,
        }
    } else {
        failed_run_outcome(&package.rel, engine, output, &describe_exit(exit_code))
    }
}

/// Creates a private directory outside `root` for the build info file.
fn create_temp_dir(root: &Path) -> io::Result<PathBuf> {
    let base = std::env::temp_dir();
    let canonical_base = fs::canonicalize(&base).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "cannot resolve system temporary directory '{}': {error}",
                base.display()
            ),
        )
    })?;
    if canonical_base.starts_with(root) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "system temporary directory is inside target root",
        ));
    }
    let mut builder = fs::DirBuilder::new();
    // The system temporary directory is shared, so only the owner gets access.
    #[cfg(unix)]
    builder.mode(0o700);
    let pid = std::process::id();
    for attempt in 0..100u32 {
        let dir = canonical_base.join(format!("inspect-ts-node-{pid}-{attempt}"));
        match builder.create(&dir) {
            Ok(()) => return Ok(dir),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a temporary directory",
    ))
}

fn has_ts_diagnostics(stdout: &[u8], stderr: &[u8]) -> bool {
    [stdout, stderr].iter().any(|stream| {
        let text = String::from_utf8_lossy(stream);
        let mut rest: &str = &text;
        while let Some(index) = rest.find("error TS") {
            let after = &rest[index + "error TS".len()..];
            if after.chars().next().is_some_and(|ch| ch.is_ascii_digit()) {
                return true;
            }
            rest = after;
        }
        false
    })
}
