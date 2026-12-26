//! Parses engine output into normalized findings.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::{classify_file, fallback_finding, target_relative_file, Finding, Location};

// Issue keys of the Fallow 3.59.1 `dead-code` report, from its arrays and `summary` counts.
const DEAD_CODE_ISSUE_ARRAYS: &[&str] = &[
    "unused_files",
    "unused_exports",
    "unused_types",
    "private_type_leaks",
    "deprecated_exports_in_use",
    "unused_dependencies",
    "unused_dev_dependencies",
    "unused_optional_dependencies",
    "unused_enum_members",
    "unused_class_members",
    "unused_namespace_members",
    "unused_store_members",
    "unprovided_injects",
    "unrendered_components",
    "unused_component_props",
    "absent_component_props",
    "unused_component_emits",
    "unused_component_inputs",
    "unused_component_outputs",
    "unused_svelte_events",
    "unused_effect_layers",
    "unused_tagged_errors",
    "unproduced_catch_tags",
    "unused_server_actions",
    "unused_load_data_keys",
    "unresolved_imports",
    "unlisted_dependencies",
    "unlisted_binaries",
    "duplicate_exports",
    "duplicate_export_aliases",
    "type_only_dependencies",
    "test_only_dependencies",
    "dev_dependencies_in_production",
    "circular_dependencies",
    "re_export_cycles",
    "package_cycles",
    "boundary_violations",
    "boundary_coverage_violations",
    "boundary_call_violations",
    "policy_violations",
    "stale_suppressions",
    "unused_catalog_entries",
    "empty_catalog_groups",
    "unresolved_catalog_references",
    "unused_dependency_overrides",
    "misconfigured_dependency_overrides",
    "invalid_client_exports",
    "mixed_client_server_barrels",
    "misplaced_directives",
    "route_collisions",
    "dynamic_segment_name_conflicts",
];

/// Collects the outcome of parsed engine output.
///
/// Every nonblank line becomes part of a structured finding, is dropped as
/// recognized noise, or is kept verbatim as a fallback finding.
struct Collector<'a> {
    engine: &'a str,
    root: &'a Path,
    package: &'a str,
    findings: Vec<Finding>,
    unparsed: bool,
}

impl<'a> Collector<'a> {
    fn new(engine: &'a str, root: &'a Path, package: &'a str) -> Self {
        Self {
            engine,
            root,
            package,
            findings: Vec::new(),
            unparsed: false,
        }
    }

    fn resolve(&self, path: &str) -> Option<String> {
        target_relative_file(self.root, self.package, path)
    }

    fn accept(&mut self, diagnostic: Diagnostic, location: Location) {
        self.findings.push(Finding::new(
            self.engine,
            Some(self.package),
            &diagnostic.severity,
            diagnostic.rule.as_deref(),
            &diagnostic.message,
            Some(location),
        ));
    }

    fn keep(&mut self, raw: &str) {
        self.unparsed = true;
        self.findings.push(fallback_finding(
            self.engine,
            Some(self.package),
            raw.to_string(),
        ));
    }

    fn finish(self) -> (Vec<Finding>, bool) {
        (self.findings, self.unparsed)
    }
}

struct Diagnostic {
    severity: String,
    rule: Option<String>,
    message: String,
}

fn location(file: String, line: u64, column: u64, column_unit: &'static str) -> Location {
    Location {
        file,
        line: Some(line),
        column: Some(column),
        column_unit,
    }
}

/// Yields each line as a pair: verbatim, and without ANSI codes and line ending.
fn plain_lines(text: &str) -> impl Iterator<Item = (&str, String)> {
    text.split_inclusive('\n')
        .map(|raw| (raw, strip_ansi(raw.trim_end_matches(['\n', '\r']))))
}

/// Parses `tsc` or `tsrs` output.
///
/// Indented lines directly after a parsed diagnostic continue its message.
/// Every other unparsed stdout line is kept. On stderr, only TypeScript
/// diagnostics and their indented lines are kept; other lines are
/// informational.
pub fn parse_type_findings(
    engine: &str,
    root: &Path,
    package: &str,
    stdout: &[u8],
    stderr: &[u8],
) -> (Vec<Finding>, bool) {
    let mut out = Collector::new(engine, root, package);
    for (bytes, is_stderr) in [(stdout, false), (stderr, true)] {
        let mut in_diagnostic = false;
        // Set while the last finding is a parsed diagnostic that can still continue.
        let mut open = false;
        for (raw, plain) in plain_lines(&String::from_utf8_lossy(bytes)) {
            if plain.trim().is_empty() {
                open = false;
                continue;
            }
            let indented = plain.starts_with(char::is_whitespace);
            if let Some(finding) = out.findings.last_mut().filter(|_| open && indented) {
                finding.message.push('\n');
                finding.message.push_str(&plain);
                continue;
            }
            if let Some((diagnostic, location)) = parse_type_line(&out, &plain) {
                out.accept(diagnostic, location);
                (in_diagnostic, open) = (true, true);
                continue;
            }
            open = false;
            in_diagnostic = (in_diagnostic && indented) || has_ts_code(&plain);
            if !is_stderr || in_diagnostic {
                out.keep(raw);
            }
        }
    }
    out.finish()
}

fn has_ts_code(line: &str) -> bool {
    ["error TS", "warning TS", "info TS"].iter().any(|marker| {
        line.match_indices(marker).any(|(index, _)| {
            line[index + marker.len()..].starts_with(|ch: char| ch.is_ascii_digit())
        })
    })
}

// Paths can contain parentheses, so every "(" is tried as the start of the position.
fn parse_type_line(out: &Collector, line: &str) -> Option<(Diagnostic, Location)> {
    line.match_indices('(')
        .find_map(|(open, _)| parse_type_at(out, line, open))
}

fn parse_type_at(out: &Collector, line: &str, open: usize) -> Option<(Diagnostic, Location)> {
    let path = line[..open].trim();
    if path.is_empty() {
        return None;
    }
    let (position, rest) = line[open + 1..].split_once("): ")?;
    let (line_text, column_text) = position.split_once(',')?;
    let line_number = parse_number(line_text)?;
    let column = parse_number(column_text)?;
    let (severity, rest) = take_token(rest)?;
    let severity = parse_severity(severity)?;
    let (rule, message) = rest.split_once(": ")?;
    let rule = rule.trim();
    let message = message.trim();
    if rule.is_empty() || message.is_empty() || rule.contains(char::is_whitespace) {
        return None;
    }
    Some((
        Diagnostic {
            severity,
            rule: Some(rule.to_string()),
            message: message.to_string(),
        },
        location(out.resolve(path)?, line_number, column, "utf16"),
    ))
}

fn parse_number(text: &str) -> Option<u64> {
    text.bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| text.parse().ok())
        .flatten()
}

fn parse_severity(token: &str) -> Option<String> {
    let severity = token.to_ascii_lowercase();
    matches!(severity.as_str(), "error" | "warning" | "info").then_some(severity)
}

struct Header<'a> {
    raw: &'a str,
    file: Option<String>,
    // Set once the header is consumed, by an issue or by the fallback.
    consumed: bool,
}

fn release_header(out: &mut Collector, header: Option<Header>) {
    if let Some(header) = header.filter(|header| !header.consumed) {
        out.keep(header.raw);
    }
}

/// Parses ESLint stylish output.
pub fn parse_eslint_findings(
    engine: &str,
    root: &Path,
    package: &str,
    stdout: &[u8],
) -> (Vec<Finding>, bool) {
    let mut out = Collector::new(engine, root, package);
    let text = String::from_utf8_lossy(stdout);
    let mut header: Option<Header> = None;
    // ESLint separates files with a blank line, so only a line after one can name a file.
    let mut after_blank = true;
    for (raw, plain) in plain_lines(&text) {
        let trimmed = plain.trim();
        let starts_block = std::mem::replace(&mut after_blank, trimmed.is_empty());
        if trimmed.is_empty() || is_eslint_footer(trimmed) {
            continue;
        }
        if !plain.starts_with(char::is_whitespace) {
            if !starts_block {
                out.keep(raw);
                continue;
            }
            release_header(&mut out, header.take());
            if !has_file_extension(trimmed) {
                out.keep(raw);
                continue;
            }
            let file = out.resolve(trimmed);
            let consumed = file.is_none();
            if consumed {
                out.keep(raw);
            }
            header = Some(Header {
                raw,
                file,
                consumed,
            });
            continue;
        }
        let file = header.as_ref().and_then(|header| header.file.clone());
        match (file, parse_eslint_issue(trimmed)) {
            (Some(file), Some((diagnostic, line, column))) => {
                out.accept(diagnostic, location(file, line, column, "utf16"));
                if let Some(header) = header.as_mut() {
                    header.consumed = true;
                }
            }
            _ => out.keep(raw),
        }
    }
    release_header(&mut out, header);
    out.finish()
}

fn has_file_extension(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|ext| !ext.is_empty() && ext.chars().all(|ch| ch.is_ascii_alphanumeric()))
}

// Only the exact footer shapes are noise; an issue line starts with `line:column`.
fn is_eslint_footer(line: &str) -> bool {
    if let Some(summary) = line.strip_prefix("✖ ") {
        return strip_count(summary, "problem")
            .is_some_and(|rest| rest.starts_with(" (") && rest.ends_with(')'));
    }
    strip_count(line, "error").and_then(|rest| strip_count(rest.strip_prefix(" and ")?, "warning"))
        == Some(" potentially fixable with the `--fix` option.")
}

/// Strips a leading `<number> <noun>` or `<number> <noun>s`.
fn strip_count<'a>(text: &'a str, noun: &str) -> Option<&'a str> {
    let (count, rest) = text.split_once(' ')?;
    parse_number(count)?;
    let rest = rest.strip_prefix(noun)?;
    Some(rest.strip_prefix('s').unwrap_or(rest))
}

fn parse_eslint_issue(line: &str) -> Option<(Diagnostic, u64, u64)> {
    let (position, rest) = take_token(line)?;
    let (line_text, column_text) = position.split_once(':')?;
    let line_number = parse_number(line_text).filter(|value| *value >= 1)?;
    let column = parse_number(column_text).filter(|value| *value >= 1)?;
    let (severity, rest) = take_token(rest)?;
    let severity = parse_severity(severity)?;
    let (message, rule) = split_eslint_rule(rest.trim());
    if message.is_empty() {
        return None;
    }
    let diagnostic = Diagnostic {
        severity,
        rule: rule.map(str::to_string),
        message: message.to_string(),
    };
    Some((diagnostic, line_number, column))
}

/// Splits the trailing rule column off an ESLint stylish message.
///
/// ESLint reports parsing errors without a rule ID, so they keep the full text.
fn split_eslint_rule(text: &str) -> (&str, Option<&str>) {
    if !text.starts_with("Parsing error:") {
        if let Some((message, rule)) = text.rsplit_once("  ") {
            if is_rule_id(rule) {
                return (message.trim_end(), Some(rule));
            }
        }
    }
    (text, None)
}

fn is_rule_id(token: &str) -> bool {
    token.starts_with(|ch: char| ch.is_ascii_alphabetic() || ch == '@')
        && token
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || "-_/@.".contains(ch))
        && !token.ends_with('.')
}

struct PendingGraphic<'a> {
    diagnostic: Diagnostic,
    raw: &'a str,
}

fn release_graphic(out: &mut Collector, pending: Option<PendingGraphic>) {
    if let Some(pending) = pending {
        out.keep(pending.raw);
    }
}

/// Parses compact and graphical `vp lint` output.
pub fn parse_vp_findings(
    engine: &str,
    root: &Path,
    package: &str,
    stdout: &[u8],
) -> (Vec<Finding>, bool) {
    let mut out = Collector::new(engine, root, package);
    let text = String::from_utf8_lossy(stdout);
    let mut pending: Option<PendingGraphic> = None;
    let mut in_graphical = false;
    for (raw, plain) in plain_lines(&text) {
        let trimmed = plain.trim();
        if trimmed.is_empty()
            || is_vp_zero_summary(trimmed)
            || is_vp_timing_line(trimmed)
            || is_vp_summary_line(trimmed)
        {
            continue;
        }
        if let Some(diagnostic) = parse_vp_graphic_header(trimmed) {
            release_graphic(
                &mut out,
                pending.replace(PendingGraphic { diagnostic, raw }),
            );
            in_graphical = false;
            continue;
        }
        if pending.is_some() {
            let frame = parse_vp_frame(trimmed)
                .and_then(|(file, line, column)| Some((out.resolve(file)?, line, column)));
            if let Some((file, line, column)) = frame {
                if let Some(pending) = pending.take() {
                    out.accept(pending.diagnostic, location(file, line, column, "unknown"));
                    in_graphical = true;
                    continue;
                }
            }
        }
        if in_graphical && is_vp_graphical_continuation(trimmed) {
            continue;
        }
        release_graphic(&mut out, pending.take());
        in_graphical = false;
        let issue = parse_vp_issue(trimmed).and_then(|(diagnostic, file, line, column)| {
            Some((
                diagnostic,
                location(out.resolve(file)?, line, column, "unknown"),
            ))
        });
        match issue {
            Some((diagnostic, location)) => out.accept(diagnostic, location),
            None => out.keep(raw),
        }
    }
    release_graphic(&mut out, pending);
    out.finish()
}

fn is_vp_summary_line(line: &str) -> bool {
    if line.starts_with("Found ") {
        return line.contains("warning") || line.contains("error") || line.contains("problem");
    }
    let Some(rest) = line.strip_prefix(['✖', '×', '✔']) else {
        return false;
    };
    let rest = rest.trim_start();
    let tail = rest.trim_start_matches(|ch: char| ch.is_ascii_digit());
    if tail.len() == rest.len() {
        return false;
    }
    let tail = tail.trim_start();
    tail.starts_with("problem") || tail.starts_with("warning") || tail.starts_with("error")
}

fn parse_vp_graphic_header(line: &str) -> Option<Diagnostic> {
    let (severity, rest) = if let Some(rest) = line.strip_prefix(['×', '✖']) {
        ("error", rest)
    } else {
        ("warning", line.strip_prefix('⚠')?)
    };
    let rest = rest.trim();
    // A rule code is one token, such as `eslint(no-unused-vars)`; "Parsing error" is not.
    let (rule, message) = match rest.split_once(": ") {
        Some((rule, message)) if !rule.is_empty() && !rule.contains(char::is_whitespace) => {
            (Some(rule.to_string()), message.trim())
        }
        _ => (None, rest),
    };
    if message.is_empty() {
        return None;
    }
    Some(Diagnostic {
        severity: severity.to_string(),
        rule,
        message: message.to_string(),
    })
}

fn parse_vp_frame(line: &str) -> Option<(&str, u64, u64)> {
    let inner = line.strip_prefix("╭─[")?.strip_suffix(']')?;
    let (file_line, column_text) = inner.rsplit_once(':')?;
    let (file, line_text) = file_line.rsplit_once(':')?;
    if file.is_empty() {
        return None;
    }
    Some((file, line_text.parse().ok()?, column_text.parse().ok()?))
}

fn is_vp_graphical_continuation(line: &str) -> bool {
    line.starts_with(['╰', '·', '┬', '─', '├', '│'])
        || line.starts_with("help:")
        || line.starts_with("note:")
        || line.starts_with("hint:")
        || (line.starts_with(|ch: char| ch.is_ascii_digit()) && line.contains('│'))
}

fn parse_vp_issue(line: &str) -> Option<(Diagnostic, &str, u64, u64)> {
    let (file, rest) = line.split_once(':')?;
    if file.is_empty() {
        return None;
    }
    let (line_text, rest) = rest.split_once(':')?;
    let line_number = parse_number(line_text).filter(|value| *value >= 1)?;
    let column_end = rest.find(|ch: char| !ch.is_ascii_digit())?;
    let column = parse_number(&rest[..column_end]).filter(|value| *value >= 1)?;
    let after_column = &rest[column_end..];
    if !after_column.starts_with(char::is_whitespace) {
        return None;
    }
    let (severity, rest) = take_token(after_column)?;
    let severity = parse_severity(severity)?;
    let rest = rest.trim();
    let (message, rule) = rest
        .strip_suffix(')')
        .and_then(|body| body.rsplit_once(" ("))
        .filter(|(message, rule)| !message.trim().is_empty() && !rule.is_empty())
        .map_or((rest, None), |(message, rule)| {
            (message.trim_end(), Some(rule.to_string()))
        });
    if message.is_empty() {
        return None;
    }
    let diagnostic = Diagnostic {
        severity,
        rule,
        message: message.to_string(),
    };
    Some((diagnostic, file, line_number, column))
}

/// Parses `vp fmt --check` output, which names one unformatted file per line.
///
/// Reads file metadata under `root`, which must be canonical.
pub fn parse_vp_fmt_findings(
    engine: &str,
    root: &Path,
    package: &str,
    stdout: &[u8],
) -> (Vec<Finding>, bool) {
    let mut out = Collector::new(engine, root, package);
    for (raw, plain) in plain_lines(&String::from_utf8_lossy(stdout)) {
        let line = plain.trim();
        if line.is_empty() || is_vp_fmt_progress_line(line) || is_vp_fmt_issue_summary(line) {
            continue;
        }
        match parse_vp_fmt_file(&out, line) {
            Some(file) => out.accept(
                Diagnostic {
                    severity: "warning".to_string(),
                    rule: Some("format".to_string()),
                    message: "file is not formatted".to_string(),
                },
                Location {
                    file,
                    line: None,
                    column: None,
                    column_unit: "unknown",
                },
            ),
            None => out.keep(raw),
        }
    }
    out.finish()
}

/// Reads the file of a `<path>` or `<path> (<duration>)` line.
///
/// Error messages can have the same shape, so only a file that exists inside
/// the target is accepted.
fn parse_vp_fmt_file(out: &Collector, line: &str) -> Option<String> {
    let timed = line
        .strip_suffix("s)")
        .and_then(|rest| rest.rsplit_once(" ("))
        .filter(|(_, duration)| {
            let number = duration.strip_suffix('m').unwrap_or(duration);
            number.starts_with(|ch: char| ch.is_ascii_digit()) && number.parse::<f64>().is_ok()
        })
        .map(|(path, _)| path);
    timed.into_iter().chain([line]).find_map(|path| {
        let file = out.resolve(path)?;
        let resolved = fs::canonicalize(out.root.join(&file)).ok()?;
        (resolved.starts_with(out.root) && resolved.is_file()).then_some(file)
    })
}

fn is_vp_fmt_issue_summary(line: &str) -> bool {
    line.strip_prefix("Format issues found in above ")
        .and_then(|rest| strip_count(rest, "file"))
        == Some(". Run without `--check` to fix.")
}

pub(crate) fn is_vp_fmt_clean_summary(line: &str) -> bool {
    line == "All matched files use the correct format."
}

pub(crate) fn is_vp_fmt_progress_line(line: &str) -> bool {
    line == "Checking formatting..." || is_vp_timing_line(line)
}

pub struct FallowEntries {
    pub findings: Vec<Finding>,
    /// Whether the report lists something that `findings` does not represent.
    pub uncertain: bool,
}

/// Reads the issue entries of a validated Fallow report.
///
/// Each entry is one finding at its first readable location, with the other
/// readable locations in `related`. A location without a readable,
/// target-contained path makes the result uncertain, as does a dead-code count
/// that differs from `total_issues`. An uncertain result includes the exact
/// native report as a fallback finding.
pub fn fallow_findings(
    engine: &str,
    report: &Value,
    root: &Path,
    package: &str,
    raw_stdout: &[u8],
) -> FallowEntries {
    let keys: &[&str] = match engine {
        "fallow-dupes" => &["clone_groups"],
        "fallow-dead-code" => DEAD_CODE_ISSUE_ARRAYS,
        _ => &["findings"],
    };
    let mut findings = Vec::new();
    let mut uncertain = false;
    let mut listed = 0u64;
    for key in keys {
        let Some(value) = report.get(key) else {
            continue;
        };
        let Some(items) = value.as_array() else {
            uncertain = true;
            continue;
        };
        for item in items {
            listed += 1;
            let places: Vec<Option<(Location, &Value)>> = fallow_places(engine, item)
                .into_iter()
                .map(|(entry, path, position)| {
                    let file = target_relative_file(root, package, path?)?;
                    Some((fallow_location(file, position), entry))
                })
                .collect();
            uncertain |= places.is_empty() || places.iter().any(Option::is_none);
            let mut places = places.into_iter().flatten();
            let Some((first, entry)) = places.next() else {
                continue;
            };
            let mut finding = fallow_finding(engine, package, key, entry, item, first);
            for (other, _) in places {
                if classify_file(&other.file) == "source" {
                    finding.classification = "source".to_string();
                }
                finding.related.push(other);
            }
            findings.push(finding);
        }
    }
    if engine == "fallow-dead-code" {
        uncertain |= report.get("total_issues").and_then(Value::as_u64) != Some(listed);
    }
    if uncertain {
        findings.push(fallback_finding(
            engine,
            Some(package),
            String::from_utf8_lossy(raw_stdout).into_owned(),
        ));
    }
    FallowEntries {
        findings,
        uncertain,
    }
}

const PATH_KEYS: &[&str] = &["path", "file", "filename"];

/// Lists the locations of one report item as entry, path, and line and column source.
///
/// Clone groups list `instances`. A dead-code item without a path of its own
/// lists nested objects or plain `files`; its line and column belong to the
/// first file.
fn fallow_places<'a>(
    engine: &str,
    item: &'a Value,
) -> Vec<(&'a Value, Option<&'a str>, &'a Value)> {
    let nested: &[&str] = match engine {
        "fallow-dupes" => &["instances"],
        "fallow-dead-code" if json_text(item, PATH_KEYS).is_none() => {
            &["imported_from", "locations", "edges", "files"]
        }
        _ => &[],
    };
    let list = nested
        .iter()
        .find_map(|key| Some((*key, item.get(key)?.as_array()?)));
    match list {
        Some(("files", files)) => files
            .iter()
            .enumerate()
            .map(|(index, file)| {
                let position = if index == 0 { item } else { &Value::Null };
                (file, file.as_str(), position)
            })
            .collect(),
        Some((_, entries)) => entries
            .iter()
            .map(|entry| (entry, json_text(entry, PATH_KEYS), entry))
            .collect(),
        None if engine == "fallow-dupes" => Vec::new(),
        None => vec![(item, json_text(item, PATH_KEYS), item)],
    }
}

fn fallow_location(file: String, position: &Value) -> Location {
    Location {
        file,
        line: json_u64(position, &["line", "line_num", "start_line"]),
        column: json_u64(
            position,
            &[
                "column",
                "col",
                "start_col",
                "start_column",
                "column_number",
            ],
        ),
        column_unit: "unknown",
    }
}

/// Builds a finding from the entry's own fields, then the item's, then defaults.
fn fallow_finding(
    engine: &str,
    package: &str,
    key: &str,
    entry: &Value,
    item: &Value,
    location: Location,
) -> Finding {
    let text = |keys: &[&str]| json_text(entry, keys).or_else(|| json_text(item, keys));
    let severity = text(&["effective_severity", "severity"])
        .map(str::to_ascii_lowercase)
        .filter(|value| matches!(value.as_str(), "error" | "warning" | "info" | "unknown"))
        .unwrap_or_else(|| "warning".to_string());
    let (rule, message, message_keys): (_, _, &[&str]) = match engine {
        "fallow-dupes" => (
            "duplicate-code".to_string(),
            "duplicate code".to_string(),
            &["message", "name"],
        ),
        "fallow-dead-code" => {
            let kind = key.replace('_', " ");
            let message = match text(&["package_name", "export_name"]) {
                Some(name) => format!("{kind}: {name}"),
                None => kind,
            };
            (key.replace('_', "-"), message, &["message"])
        }
        _ => (
            "complexity".to_string(),
            "complexity finding".to_string(),
            &["message", "name"],
        ),
    };
    Finding::new(
        engine,
        Some(package),
        &severity,
        Some(text(&["rule", "code"]).unwrap_or(&rule)),
        text(message_keys).unwrap_or(&message),
        Some(location),
    )
}

fn json_text<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a str> {
    let object = value.as_object()?;
    keys.iter()
        .filter_map(|key| object.get(*key).and_then(Value::as_str))
        .find(|text| !text.is_empty())
}

fn json_u64(value: &Value, keys: &[&str]) -> Option<u64> {
    let object = value.as_object()?;
    keys.iter()
        .find_map(|key| object.get(*key).and_then(Value::as_u64))
}

fn take_token(text: &str) -> Option<(&str, &str)> {
    let text = text.trim_start();
    if text.is_empty() {
        return None;
    }
    let end = text.find(char::is_whitespace).unwrap_or(text.len());
    Some((&text[..end], text[end..].trim_start()))
}

/// Removes ANSI escape sequences.
pub(crate) fn strip_ansi(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
                for next in chars.by_ref() {
                    if ('@'..='~').contains(&next) {
                        break;
                    }
                }
            } else {
                let _ = chars.next();
            }
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn is_vp_zero_summary(line: &str) -> bool {
    let line = line.trim().trim_end_matches('.').trim_end();
    line.eq_ignore_ascii_case("Found 0 warnings and 0 errors")
}

pub(crate) fn is_vp_timing_line(line: &str) -> bool {
    let line = line.trim();
    if !line.starts_with("Finished in ") {
        return false;
    }
    let lower = line.to_ascii_lowercase();
    lower.contains(" on ") && (lower.contains(" file") || lower.contains(" thread"))
}
