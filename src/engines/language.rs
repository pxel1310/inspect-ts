//! Language engines: Typos, Harper, and LanguageTool on one selected file.

use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;

use super::{error_outcome, resolve_explicit_file};
use crate::report::{
    enforce_findings_coverage, fallback_findings, AdapterOutcome, Coverage, Finding, LineRange,
    Location, State, UnitResult,
};

pub struct Options {
    pub file: Option<OsString>,
    pub range: Option<OsString>,
    pub tool: Option<OsString>,
    pub jar: Option<OsString>,
    pub language: Option<OsString>,
}

pub struct LanguageOutcome {
    pub outcome: AdapterOutcome,
    pub file: String,
    pub range: Option<LineRange>,
}

/// The selected part of the file, and what is needed to map engine positions back to it.
struct Selection<'a> {
    file: &'a str,
    /// The whole file.
    content: &'a str,
    /// The text sent to the engine.
    snippet: &'a str,
    start_line: u64,
    line_count: u64,
    /// The selected lines without line endings.
    lines: Vec<&'a [u8]>,
    /// Characters and UTF-16 units before the selection.
    prefix_chars: u64,
    prefix_utf16: u64,
    /// Characters and UTF-16 units in the selection.
    chars: u64,
    utf16: u64,
    /// The explicit `--range`; `None` selects the whole file.
    range: Option<LineRange>,
}

impl Selection<'_> {
    /// The line and UTF-16 column just after the last line of an explicit range.
    fn range_end(&self) -> Option<(u64, u64)> {
        let (_, end_line) = self.range?;
        let last = std::str::from_utf8(self.lines.last()?).ok()?;
        let column = u64::try_from(last.encode_utf16().count())
            .ok()?
            .checked_add(1)?;
        Some((end_line, column))
    }
}

struct Report {
    state: String,
    machine_state: State,
    coverage: Coverage,
    findings: Vec<Finding>,
    output: Option<String>,
    exit: i32,
}

/// How document errors and the tool path are handled.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum RunMode {
    /// A document error ends the run.
    Single,
    /// A document error is a failed result, and the Java path stays as given.
    All,
}

/// Runs a language engine on one file. An `Err` is a usage or input error.
pub(crate) fn run(
    root: &Path,
    engine: &str,
    options: Options,
    mode: RunMode,
) -> Result<LanguageOutcome, String> {
    let mut running = run_inner(root, engine, options, mode)?;
    enforce_findings_coverage(&mut running.outcome.unit);
    Ok(running)
}

/// Reports a language engine that failed before it produced output.
fn failed_outcome(file: &str, range: Option<LineRange>, error: String) -> LanguageOutcome {
    LanguageOutcome {
        outcome: error_outcome(None, &format!("file '{file}'"), State::Failed, error),
        file: file.to_string(),
        range,
    }
}

/// Reports a language engine that ran and failed, and keeps its output.
fn failed_run_outcome(
    engine: &str,
    selection: &Selection,
    output: Output,
    reason: &str,
) -> LanguageOutcome {
    let error = format!("engine '{engine}' failed ({reason})");
    let mut failed = failed_outcome(selection.file, selection.range, error);
    failed.outcome.unit.engine_exit = output.status.code().map(i64::from);
    failed.outcome.unit.findings = fallback_findings(engine, None, &output.stdout);
    failed.outcome.text_stdout = output.stdout;
    failed.outcome.text_stderr = output.stderr;
    failed
}

fn success_outcome(
    file: &str,
    range: Option<LineRange>,
    report: Report,
    code: i32,
    raw_stderr: Vec<u8>,
) -> LanguageOutcome {
    let text_stdout = report.output.map(String::into_bytes).unwrap_or_default();
    LanguageOutcome {
        outcome: AdapterOutcome {
            unit: UnitResult {
                package: None,
                state: report.machine_state,
                coverage: report.coverage,
                engine_exit: Some(i64::from(code)),
                error: None,
                findings: report.findings,
            },
            exit_code: report.exit,
            text_diagnostic: None,
            text_status: Some(report.state),
            text_stdout,
            text_stderr: raw_stderr,
            text_newline_if_missing: false,
        },
        file: file.to_string(),
        range,
    }
}

fn document_error(mode: RunMode, file: &str, error: String) -> Result<LanguageOutcome, String> {
    match mode {
        RunMode::Single => Err(error),
        RunMode::All => Ok(failed_outcome(file, None, error)),
    }
}

fn run_inner(
    root: &Path,
    engine: &str,
    options: Options,
    mode: RunMode,
) -> Result<LanguageOutcome, String> {
    if engine != "languagetool" && options.jar.is_some() {
        return Err("--jar is only supported with --engine languagetool".to_string());
    }
    if engine != "languagetool" && options.language.is_some() {
        return Err("--language is only supported with --engine languagetool".to_string());
    }
    let file_raw = options
        .file
        .as_ref()
        .ok_or_else(|| format!("--engine {engine} requires --file <REL>"))?;
    let (file, resolved) = match resolve_file(root, file_raw) {
        Ok(resolved) => resolved,
        Err(error) => {
            let display = file_raw.to_string_lossy();
            return document_error(mode, &display, error);
        }
    };
    run_document(engine, root, options, mode, &file, &resolved)
        .or_else(|error| document_error(mode, &file, error))
}

fn run_document(
    engine: &str,
    root: &Path,
    options: Options,
    mode: RunMode,
    file: &str,
    resolved: &Path,
) -> Result<LanguageOutcome, String> {
    let extension = resolved
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default();
    let code_file = matches!(
        extension.as_str(),
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
    );
    let doc_file = matches!(extension.as_str(), "md" | "markdown" | "txt");
    if !code_file && !doc_file {
        let label = if extension.is_empty() {
            "(none)".to_string()
        } else {
            format!(".{extension}")
        };
        return Err(format!(
            "unsupported --file extension '{label}' (supported: TypeScript/JavaScript source or Markdown/text document)"
        ));
    }
    if code_file && options.range.is_none() {
        return Err(format!(
            "--file '{file}' requires --range <START:END> for TypeScript/JavaScript sources"
        ));
    }
    let content = read_document(file, resolved)?;
    let selection = select(file, &content, options.range.as_ref())?;

    let preserve_tool_path = mode == RunMode::All && engine == "languagetool";
    let outside_root = preserve_tool_path.then_some(root);
    let tool = resolve_tool(options.tool.as_ref(), "--tool", engine, outside_root)?;
    let args = engine_args(engine, &options)?;

    let (output, stdin_error) = match spawn_tool(&tool, &args, selection.snippet) {
        Ok(result) => result,
        Err(reason) => {
            let error = format!("engine '{engine}' failed ({reason})");
            return Ok(failed_outcome(file, selection.range, error));
        }
    };
    let Some(code) = output.status.code() else {
        return Ok(failed_run_outcome(
            engine,
            &selection,
            output,
            "terminated by signal",
        ));
    };
    let parsed = match (stdin_error, engine) {
        (Some(reason), _) => Err(reason),
        (None, "typos") => parse_typos(&output.stdout, &output.stderr, code, &selection),
        (None, "harper") => parse_harper(&output.stdout, &output.stderr, code, &selection),
        (None, "languagetool") => {
            parse_languagetool(&output.stdout, &output.stderr, code, &selection)
        }
        _ => unreachable!(),
    };
    Ok(match parsed {
        Ok(report) => success_outcome(file, selection.range, report, code, output.stderr),
        Err(reason) => {
            let reason = format!("exit {code}: {reason}");
            failed_run_outcome(engine, &selection, output, &reason)
        }
    })
}

/// Builds the engine arguments and validates `--jar` and `--language`.
fn engine_args(engine: &str, options: &Options) -> Result<Vec<OsString>, String> {
    let args: &[&str] = match engine {
        "typos" => &["--isolated", "--format", "json", "-"],
        "harper" => &[
            "--no-color",
            "lint",
            "--quiet",
            "--format",
            "json",
            "--user-dict-path",
            "/dev/null",
            "--file-dict-path",
            "/dev/null",
        ],
        "languagetool" => {
            let jar = resolve_tool(options.jar.as_ref(), "--jar", engine, None)?.exec_path;
            let language = match &options.language {
                Some(raw) => raw
                    .to_str()
                    .ok_or_else(|| "invalid --language".to_string())?,
                None => "es",
            };
            if language.is_empty()
                || language.starts_with('-')
                || !language
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
            {
                return Err(format!("invalid --language '{language}'"));
            }
            return Ok(vec![
                "-jar".into(),
                jar.into_os_string(),
                "-l".into(),
                language.into(),
                "--json".into(),
                "-".into(),
            ]);
        }
        _ => return Err(format!("unsupported language engine '{engine}'")),
    };
    Ok(args.iter().map(OsString::from).collect())
}

/// Selects the lines of `raw_range`, or the whole file without a range.
fn select<'a>(
    file: &'a str,
    content: &'a str,
    raw_range: Option<&OsString>,
) -> Result<Selection<'a>, String> {
    let lines = line_bounds(content);
    let (start_line, end_line) = match raw_range {
        Some(raw) => {
            let raw = raw
                .to_str()
                .ok_or_else(|| "invalid --range (expected UTF-8 START:END)".to_string())?;
            parse_range(raw, lines.len())?
        }
        None => (1, lines.len().max(1)),
    };
    let (start_byte, end_byte, selected_lines) = if raw_range.is_some() {
        (
            lines[start_line - 1].0,
            lines[end_line - 1].1,
            end_line - start_line + 1,
        )
    } else {
        (0, content.len(), lines.len())
    };
    let prefix_chars = u64::try_from(content[..start_byte].chars().count())
        .map_err(|_| "selected file exceeds supported offset range".to_string())?;
    let prefix_utf16 = u64::try_from(content[..start_byte].encode_utf16().count())
        .map_err(|_| "selected file exceeds supported offset range".to_string())?;
    let snippet = &content[start_byte..end_byte];
    let selected_chars = u64::try_from(snippet.chars().count())
        .map_err(|_| "selected file exceeds supported offset range".to_string())?;
    let selected_utf16 = u64::try_from(snippet.encode_utf16().count())
        .map_err(|_| "selected file exceeds supported offset range".to_string())?;
    let start_line = u64::try_from(start_line)
        .map_err(|_| "selected file exceeds supported line range".to_string())?;
    let selected_lines = u64::try_from(selected_lines)
        .map_err(|_| "selected file exceeds supported line range".to_string())?;
    Ok(Selection {
        file,
        content,
        snippet,
        start_line,
        line_count: selected_lines,
        lines: selected_line_bytes(snippet),
        prefix_chars,
        prefix_utf16,
        chars: selected_chars,
        utf16: selected_utf16,
        range: raw_range.map(|_| (start_line, start_line + selected_lines - 1)),
    })
}

pub(crate) fn read_document(display: &str, resolved: &Path) -> Result<String, String> {
    let bytes =
        fs::read(resolved).map_err(|error| format!("cannot read --file '{display}': {error}"))?;
    String::from_utf8(bytes).map_err(|_| format!("--file is not valid UTF-8: '{display}'"))
}

pub(crate) fn resolve_file(root: &Path, raw: &OsString) -> Result<(String, PathBuf), String> {
    let raw = raw
        .to_str()
        .ok_or_else(|| "--file requires a UTF-8 target-relative path".to_string())?;
    let path = Path::new(raw);
    if path.is_absolute() {
        return Err(format!("--file must not be absolute: '{raw}'"));
    }
    if path
        .components()
        .any(|part| matches!(part, Component::ParentDir))
    {
        return Err(format!("--file must not contain '..': '{raw}'"));
    }
    let normalized: PathBuf = path
        .components()
        .filter_map(|part| match part {
            Component::Normal(value) => Some(value),
            _ => None,
        })
        .collect();
    if normalized.as_os_str().is_empty() {
        return Err(format!("--file must name a file: '{raw}'"));
    }
    let display = normalized
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let joined = root.join(&normalized);
    match fs::symlink_metadata(&joined) {
        Ok(_) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(format!("--file not found: '{display}'"))
        }
        Err(error) => return Err(format!("cannot access --file '{display}': {error}")),
    }
    let resolved = fs::canonicalize(&joined)
        .map_err(|error| format!("cannot resolve --file '{display}': {error}"))?;
    if !resolved.starts_with(root) {
        return Err(format!("--file resolves outside target root: '{display}'"));
    }
    if !resolved.is_file() {
        return Err(format!("--file is not a file: '{display}'"));
    }
    Ok((display, resolved))
}

fn line_bounds(text: &str) -> Vec<(usize, usize)> {
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, byte) in text.bytes().enumerate() {
        if byte == b'\n' {
            lines.push((start, index + 1));
            start = index + 1;
        }
    }
    if start < text.len() {
        lines.push((start, text.len()));
    }
    lines
}

fn selected_line_bytes(text: &str) -> Vec<&[u8]> {
    let bytes = text.as_bytes();
    let mut lines = Vec::new();
    let mut start = 0;
    for index in 0..bytes.len() {
        if bytes[index] == b'\n' {
            let mut end = index;
            if end > start && bytes[end - 1] == b'\r' {
                end -= 1;
            }
            lines.push(&bytes[start..end]);
            start = index + 1;
        }
    }
    if start < bytes.len() {
        let mut end = bytes.len();
        if end > start && bytes[end - 1] == b'\r' {
            end -= 1;
        }
        lines.push(&bytes[start..end]);
    }
    lines
}

fn parse_range(raw: &str, line_count: usize) -> Result<(usize, usize), String> {
    let parsed = raw.split_once(':').and_then(|(start, end)| {
        if start.is_empty()
            || end.is_empty()
            || end.contains(':')
            || !start.bytes().all(|byte| byte.is_ascii_digit())
            || !end.bytes().all(|byte| byte.is_ascii_digit())
        {
            return None;
        }
        let start = start.parse::<usize>().ok()?;
        let end = end.parse::<usize>().ok()?;
        Some((start, end))
    });
    match parsed {
        Some((start, end)) if start >= 1 && end >= start && end <= line_count => Ok((start, end)),
        _ => Err(format!(
            "invalid --range '{raw}' (expected 1-based inclusive START:END within {line_count} lines)"
        )),
    }
}

struct ResolvedTool {
    /// Canonical file that passed the checks.
    exec_path: PathBuf,
    /// Path to pass as `argv[0]` instead of `exec_path`.
    arg0: Option<PathBuf>,
}

/// Resolves an explicit tool path to its canonical file.
///
/// With `outside_root`, the canonical file must be outside that canonical root,
/// and `arg0` keeps the unresolved path so the tool runs under its own name.
fn resolve_tool(
    raw: Option<&OsString>,
    flag: &str,
    engine: &str,
    outside_root: Option<&Path>,
) -> Result<ResolvedTool, String> {
    let value = raw.ok_or_else(|| format!("--engine {engine} requires {flag} <PATH>"))?;
    let path = PathBuf::from(value);
    let resolved = resolve_explicit_file(&path, flag)?;
    if let Some(root) = outside_root {
        if resolved.starts_with(root) {
            return Err(format!(
                "{flag} must be outside the target: '{}'",
                path.display()
            ));
        }
        return Ok(ResolvedTool {
            exec_path: resolved,
            arg0: Some(path),
        });
    }
    Ok(ResolvedTool {
        exec_path: resolved,
        arg0: None,
    })
}

fn spawn_tool(
    tool: &ResolvedTool,
    args: &[OsString],
    input: &str,
) -> Result<(Output, Option<String>), String> {
    // Run the checked file itself: a symlink could be redirected after the check.
    let mut command = Command::new(&tool.exec_path);
    #[cfg(unix)]
    if let Some(arg0) = &tool.arg0 {
        command.arg0(arg0);
    }
    let mut child = command
        .args(args)
        .current_dir("/")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot start: {error}"))?;
    let Some(mut stdin) = child.stdin.take() else {
        return Err("cannot send input to engine".to_string());
    };
    let data = input.as_bytes();
    let (output, write_result) = std::thread::scope(|scope| {
        let writer = scope.spawn(move || {
            stdin.write_all(data)?;
            stdin.flush()
        });
        let output = child.wait_with_output();
        let written = writer.join();
        (output, written)
    });
    let output = output.map_err(|error| format!("cannot collect output: {error}"))?;
    let write_result = match write_result {
        Ok(result) => result,
        Err(_) => return Err("cannot send input to engine".to_string()),
    };
    let stdin_error = match write_result {
        Ok(()) => None,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            Some("stdin closed before input was consumed".to_string())
        }
        Err(error) => Some(format!("cannot send input to engine: {error}")),
    };
    Ok((output, stdin_error))
}

fn has_error_line(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr).lines().any(|line| {
        let line = line.trim_start().to_ascii_lowercase();
        line.starts_with("error:") || line.starts_with("error ") || line.starts_with("fatal:")
    })
}

fn parse_typos(
    stdout: &[u8],
    stderr: &[u8],
    code: i32,
    selection: &Selection,
) -> Result<Report, String> {
    match code {
        0 => {
            if !stdout.is_empty() {
                return Err("unexpected Typos output on clean exit".to_string());
            }
            if has_error_line(stderr) {
                return Err("error output on clean exit".to_string());
            }
            Ok(Report {
                state: "clean".to_string(),
                machine_state: State::Clean,
                coverage: Coverage::Complete,
                findings: Vec::new(),
                output: None,
                exit: 0,
            })
        }
        2 => {
            let text = std::str::from_utf8(stdout)
                .map_err(|_| "Typos stdout is not valid UTF-8".to_string())?;
            if text.trim().is_empty() {
                return Err("exit 2 with no Typos findings".to_string());
            }
            let mut findings = String::new();
            let mut parsed_findings = Vec::new();
            for raw in text.lines() {
                if raw.trim().is_empty() {
                    continue;
                }
                let mut value: Value =
                    serde_json::from_str(raw).map_err(|_| "invalid Typos JSON".to_string())?;
                let object = value
                    .as_object_mut()
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                if object.get("type").and_then(Value::as_str) != Some("typo")
                    || object.get("path").and_then(Value::as_str).is_none()
                    || object.get("byte_offset").and_then(Value::as_u64).is_none()
                    || !object
                        .get("typo")
                        .and_then(Value::as_str)
                        .is_some_and(|typo| !typo.is_empty())
                    || !object
                        .get("corrections")
                        .and_then(Value::as_array)
                        .is_some_and(|items| items.iter().all(Value::is_string))
                {
                    return Err("invalid Typos finding".to_string());
                }
                let line = object
                    .get("line_num")
                    .and_then(Value::as_u64)
                    .filter(|line| *line >= 1 && *line <= selection.line_count)
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                let byte_offset = object
                    .get("byte_offset")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                let typo = object
                    .get("typo")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "invalid Typos finding".to_string())?
                    .to_string();
                let typo_len =
                    u64::try_from(typo.len()).map_err(|_| "invalid Typos finding".to_string())?;
                let line_len = selection
                    .lines
                    .get(
                        usize::try_from(line - 1)
                            .map_err(|_| "invalid Typos finding".to_string())?,
                    )
                    .and_then(|bytes| u64::try_from(bytes.len()).ok())
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                let typo_end = byte_offset
                    .checked_add(typo_len)
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                if typo_end > line_len {
                    return Err("invalid Typos finding".to_string());
                }
                let rebased_line = line
                    .checked_add(selection.start_line - 1)
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                let column = byte_offset
                    .checked_add(1)
                    .ok_or_else(|| "invalid Typos finding".to_string())?;
                object.insert(
                    "path".to_string(),
                    Value::String(selection.file.to_string()),
                );
                object.insert("line_num".to_string(), Value::from(rebased_line));
                let serialized =
                    serde_json::to_string(&value).map_err(|_| "invalid Typos JSON".to_string())?;
                findings.push_str(&serialized);
                findings.push('\n');
                parsed_findings.push(Finding::new(
                    "typos",
                    None,
                    "warning",
                    Some("typo"),
                    &typo,
                    Some(Location {
                        file: selection.file.to_string(),
                        line: Some(rebased_line),
                        column: Some(column),
                        column_unit: "byte",
                    }),
                ));
            }
            if findings.is_empty() {
                return Err("exit 2 with no Typos findings".to_string());
            }
            Ok(Report {
                state: "findings (exit 2)".to_string(),
                machine_state: State::Findings,
                coverage: Coverage::Complete,
                findings: parsed_findings,
                output: Some(findings),
                exit: 1,
            })
        }
        _ => Err("unexpected exit code".to_string()),
    }
}

fn parse_harper(
    stdout: &[u8],
    stderr: &[u8],
    code: i32,
    selection: &Selection,
) -> Result<Report, String> {
    let mut value: Value =
        serde_json::from_slice(stdout).map_err(|_| "invalid Harper JSON".to_string())?;
    let array = value
        .as_array_mut()
        .ok_or_else(|| "invalid Harper report".to_string())?;
    if array.len() != 1 {
        return Err("invalid Harper report".to_string());
    }
    let document = array[0]
        .as_object_mut()
        .ok_or_else(|| "invalid Harper report".to_string())?;
    if document.get("file").and_then(Value::as_str).is_none() {
        return Err("invalid Harper report".to_string());
    }
    let count = document
        .get("lint_count")
        .and_then(Value::as_u64)
        .ok_or_else(|| "invalid Harper report".to_string())?;
    let lints = document
        .get_mut("lints")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "invalid Harper report".to_string())?;
    if count != lints.len() as u64 {
        return Err("Harper lint_count does not match lints".to_string());
    }
    if code != 0 && code != 1 {
        return Err("unexpected exit code".to_string());
    }
    match (code, count) {
        (0, 0) => {
            if has_error_line(stderr) {
                return Err("error output on clean exit".to_string());
            }
            document.insert(
                "file".to_string(),
                Value::String(selection.file.to_string()),
            );
            Ok(Report {
                state: "clean".to_string(),
                machine_state: State::Clean,
                coverage: Coverage::Complete,
                findings: Vec::new(),
                output: Some(harper_output(&value)?),
                exit: 0,
            })
        }
        (1, 0) => Err("exit 1 with no Harper lints".to_string()),
        (0, _) => Err("exit 0 with Harper lints".to_string()),
        (1, _) => {
            let mut parsed_findings = Vec::new();
            for lint in lints.iter_mut() {
                let object = lint
                    .as_object_mut()
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let line = object
                    .get("line")
                    .and_then(Value::as_u64)
                    .filter(|line| *line >= 1 && *line <= selection.line_count)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let column = object
                    .get("column")
                    .and_then(Value::as_u64)
                    .filter(|col| *col >= 1)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let rule = object
                    .get("rule")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                let message = object
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let span = object
                    .get_mut("span")
                    .and_then(Value::as_object_mut)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let start = span
                    .get("char_start")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let end = span
                    .get("char_end")
                    .and_then(Value::as_u64)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                if start > end || end > selection.chars {
                    return Err("invalid Harper lint".to_string());
                }
                let rebased_start = start
                    .checked_add(selection.prefix_chars)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let rebased_end = end
                    .checked_add(selection.prefix_chars)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                let rebased_line = line
                    .checked_add(selection.start_line - 1)
                    .ok_or_else(|| "invalid Harper lint".to_string())?;
                span.insert("char_start".to_string(), Value::from(rebased_start));
                span.insert("char_end".to_string(), Value::from(rebased_end));
                object.insert("line".to_string(), Value::from(rebased_line));
                parsed_findings.push(Finding::new(
                    "harper",
                    None,
                    "warning",
                    rule.as_deref(),
                    &message,
                    Some(Location {
                        file: selection.file.to_string(),
                        line: Some(rebased_line),
                        column: Some(column),
                        column_unit: "scalar",
                    }),
                ));
            }
            document.insert(
                "file".to_string(),
                Value::String(selection.file.to_string()),
            );
            Ok(Report {
                state: "findings (exit 1)".to_string(),
                machine_state: State::Findings,
                coverage: Coverage::Complete,
                findings: parsed_findings,
                output: Some(harper_output(&value)?),
                exit: 1,
            })
        }
        _ => Err("unexpected exit code".to_string()),
    }
}

fn harper_output(value: &Value) -> Result<String, String> {
    let mut output = serde_json::to_string(value).map_err(|_| "invalid Harper JSON".to_string())?;
    output.push('\n');
    Ok(output)
}

fn parse_languagetool(
    stdout: &[u8],
    stderr: &[u8],
    code: i32,
    selection: &Selection,
) -> Result<Report, String> {
    if code != 0 {
        return Err("unexpected exit code".to_string());
    }
    let mut value: Value =
        serde_json::from_slice(stdout).map_err(|_| "invalid LanguageTool JSON".to_string())?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| "invalid LanguageTool report".to_string())?;
    let incomplete = object
        .get("warnings")
        .and_then(Value::as_object)
        .and_then(|warnings| warnings.get("incompleteResults"))
        .and_then(Value::as_bool)
        .ok_or_else(|| "LanguageTool report is missing warnings.incompleteResults".to_string())?;
    let matches = object
        .get_mut("matches")
        .and_then(Value::as_array_mut)
        .ok_or_else(|| "LanguageTool report is missing matches".to_string())?;
    let range_end = selection.range_end();
    let mut parsed_findings = Vec::new();
    for item in matches.iter_mut() {
        let match_object = item
            .as_object_mut()
            .ok_or_else(|| "invalid LanguageTool match".to_string())?;
        let offset = match_object
            .get("offset")
            .and_then(Value::as_u64)
            .ok_or_else(|| "invalid LanguageTool match".to_string())?;
        let length = match_object
            .get("length")
            .and_then(Value::as_u64)
            .ok_or_else(|| "invalid LanguageTool match".to_string())?;
        let end = offset
            .checked_add(length)
            .ok_or_else(|| "invalid LanguageTool match".to_string())?;
        if end > selection.utf16 {
            return Err("invalid LanguageTool match".to_string());
        }
        let rebased_offset = offset
            .checked_add(selection.prefix_utf16)
            .ok_or_else(|| "invalid LanguageTool match".to_string())?;
        match_object.insert("offset".to_string(), Value::from(rebased_offset));
        if let Some(context) = match_object.get_mut("context") {
            let context = context
                .as_object_mut()
                .ok_or_else(|| "invalid LanguageTool match".to_string())?;
            let context_text = context
                .get("text")
                .and_then(Value::as_str)
                .ok_or_else(|| "invalid LanguageTool match".to_string())?;
            let context_offset = context
                .get("offset")
                .and_then(Value::as_u64)
                .ok_or_else(|| "invalid LanguageTool match".to_string())?;
            let context_length = context
                .get("length")
                .and_then(Value::as_u64)
                .ok_or_else(|| "invalid LanguageTool match".to_string())?;
            let context_end = context_offset
                .checked_add(context_length)
                .ok_or_else(|| "invalid LanguageTool match".to_string())?;
            let context_utf16 = u64::try_from(context_text.encode_utf16().count())
                .map_err(|_| "invalid LanguageTool match".to_string())?;
            if context_end > context_utf16 {
                return Err("invalid LanguageTool match".to_string());
            }
        }
        let message = match_object
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let rule = match_object
            .get("rule")
            .and_then(Value::as_object)
            .and_then(|rule| rule.get("id"))
            .and_then(Value::as_str)
            .map(str::to_string);
        // The match ends at the range end, so place it on the last selected
        // line; merge validation rejects findings outside the selected range.
        let position = match range_end {
            Some(end) if offset == selection.utf16 => Some(end),
            _ => utf16_location(selection.content, rebased_offset),
        };
        let location = position.map(|(line, column)| Location {
            file: selection.file.to_string(),
            line: Some(line),
            column: Some(column),
            column_unit: "utf16",
        });
        parsed_findings.push(Finding::new(
            "languagetool",
            None,
            "warning",
            rule.as_deref(),
            &message,
            location,
        ));
    }
    let findings = !matches.is_empty();
    let (state, machine_state, coverage, exit) = match (findings, incomplete) {
        (true, true) => (
            "findings (exit 0), partial (incomplete results)",
            State::Partial,
            Coverage::Partial,
            1,
        ),
        (true, false) => ("findings (exit 0)", State::Findings, Coverage::Complete, 1),
        (false, true) => (
            "partial (incomplete results)",
            State::Partial,
            Coverage::Partial,
            1,
        ),
        (false, false) => {
            if has_error_line(stderr) {
                return Err("error output on clean exit".to_string());
            }
            ("clean", State::Clean, Coverage::Complete, 0)
        }
    };
    let mut output =
        serde_json::to_string(&value).map_err(|_| "invalid LanguageTool JSON".to_string())?;
    output.push('\n');
    Ok(Report {
        state: state.to_string(),
        machine_state,
        coverage,
        findings: parsed_findings,
        output: Some(output),
        exit,
    })
}

fn utf16_location(content: &str, offset: u64) -> Option<LineRange> {
    if offset == 0 {
        return Some((1, 1));
    }
    let mut line = 1u64;
    let mut column = 1u64;
    let mut position = 0u64;
    for ch in content.chars() {
        let length = u64::try_from(ch.len_utf16()).ok()?;
        if position + length > offset {
            return Some((line, column));
        }
        position += length;
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += length;
        }
        if position == offset {
            return Some((line, column));
        }
    }
    if position == offset {
        Some((line, column))
    } else {
        None
    }
}
