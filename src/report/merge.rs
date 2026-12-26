//! Merges version 1 JSON reports: reads them into validated types, keeps each
//! engine's finding as read, and recomputes the merged findings from them.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fs;
use std::io::{self, Read};

use serde_json::{json, Value};

use super::baseline::{self, Comparison, Status};
use super::normalize::strip_ansi;
use super::{Coverage, LineRange, State};
use crate::cli::output::{warn, write_report};

/// A report is held in memory several times over, so its size is bounded.
pub(crate) const MAX_REPORT_BYTES: u64 = 64 * 1024 * 1024;
pub(crate) const MAX_REPORT_MIB: u64 = MAX_REPORT_BYTES / (1024 * 1024);

// The parser reads 127 levels, and a merged report adds levels around these values.
const MAX_INPUT_DEPTH: usize = 125;
const MAX_EVIDENCE_DEPTH: usize = 123;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Severity {
    Error,
    Warning,
    Info,
    Unknown,
}

impl Severity {
    const ALL: [Self; 4] = [Self::Error, Self::Warning, Self::Info, Self::Unknown];

    fn name(self) -> &'static str {
        ["error", "warning", "info", "unknown"][self as usize]
    }
}

// The order of the variants is the order of the text sections.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Classification {
    Source,
    Test,
    Unknown,
}

pub(crate) struct Position {
    pub(crate) file: String,
    pub(crate) line: Option<u64>,
    pub(crate) column: Option<u64>,
}

pub(crate) struct Evidence {
    pub(crate) engine: String,
    severity: Severity,
    /// The canonical rule.
    pub(crate) rule: Option<String>,
    pub(crate) message: String,
    pub(crate) package: Option<String>,
    pub(crate) location: Option<Position>,
    pub(crate) classification: Classification,
    pub(crate) fallback_raw: Option<String>,
    pub(crate) related: Vec<Position>,
    /// The finding exactly as read.
    raw: Value,
    /// `raw` serialized, to order findings that are otherwise equal.
    pub(crate) text: String,
    /// Baseline comparison status, assigned when `--baseline` is given.
    pub(crate) status: Option<Status>,
}

impl Evidence {
    fn line(&self) -> Option<u64> {
        self.location.as_ref().and_then(|location| location.line)
    }

    fn column(&self) -> Option<u64> {
        self.location.as_ref().and_then(|location| location.column)
    }

    /// The file, line, and rule that findings of different engines share.
    fn merge_key(&self) -> Option<(String, u64, String)> {
        if self.fallback_raw.is_some() {
            return None;
        }
        let file = self.location.as_ref()?.file.clone();
        Some((file, self.line()?, self.rule.clone()?))
    }
}

/// One merged finding: at most one finding per engine, sorted by engine.
struct Group {
    evidence: Vec<Evidence>,
}

impl Group {
    fn first(&self) -> &Evidence {
        &self.evidence[0]
    }

    fn severity(&self) -> Severity {
        self.evidence
            .iter()
            .map(|item| item.severity)
            .min()
            .unwrap_or(Severity::Unknown)
    }

    fn engines(&self) -> Vec<&str> {
        self.evidence
            .iter()
            .map(|item| item.engine.as_str())
            .collect()
    }

    fn order(&self, other: &Self) -> std::cmp::Ordering {
        fn key(group: &Group) -> impl Ord + '_ {
            let first = group.first();
            (
                first.classification,
                first.location.as_ref().map(|location| &location.file),
                first.line(),
                &first.rule,
                first.column(),
                &first.message,
            )
        }
        fn texts(group: &Group) -> impl Iterator<Item = &str> {
            group.evidence.iter().map(|item| item.text.as_str())
        }
        key(self)
            .cmp(&key(other))
            .then_with(|| texts(self).cmp(texts(other)))
    }

    fn status(&self) -> Option<Status> {
        if self.evidence.iter().all(|item| item.status.is_none()) {
            return None;
        }
        if self
            .evidence
            .iter()
            .any(|item| item.status == Some(Status::New))
        {
            return Some(Status::New);
        }
        if self
            .evidence
            .iter()
            .any(|item| item.status == Some(Status::Existing))
        {
            return Some(Status::Existing);
        }
        Some(Status::Unbaselined)
    }

    fn to_json(&self) -> Value {
        let first = self.first();
        let evidence: Vec<Value> = self.evidence.iter().map(evidence_to_json).collect();
        let mut value = json!({
            "engines": self.engines(),
            "package": first.package,
            "severity": self.severity().name(),
            "rule": first.rule,
            "message": first.message,
            "location": first.raw["location"],
            "classification": first.raw["classification"],
            "fallback": first.raw["fallback"],
            "evidence": evidence
        });
        if let Some(status) = self.status() {
            value["status"] = Value::String(status.name().to_string());
        }
        value
    }
}

fn evidence_to_json(item: &Evidence) -> Value {
    let mut raw = item.raw.clone();
    if let Some(status) = item.status {
        if let Some(object) = raw.as_object_mut() {
            object.insert(
                "status".to_string(),
                Value::String(status.name().to_string()),
            );
        }
    }
    raw
}

pub(crate) struct Scope {
    packages: Vec<String>,
    pub(crate) file: Option<String>,
    pub(crate) range: Option<LineRange>,
}

pub(crate) struct UnitSummary {
    pub(crate) package: Option<String>,
    state: State,
    pub(crate) coverage: Coverage,
    error: Option<String>,
    engine_exit: Option<i64>,
}

/// One engine report: a single report, or an entry of a merged report's `inputs`.
pub(crate) struct Input {
    pub(crate) engine: String,
    state: State,
    coverage: Coverage,
    pub(crate) scope: Scope,
    pub(crate) results: Vec<UnitSummary>,
    /// The fields written to `inputs`, exactly as read.
    raw: Value,
    /// The path of the report file that holds this input.
    path: String,
}

pub(crate) struct BaselineData {
    inputs: Vec<Input>,
    evidence: Vec<Evidence>,
    incomplete: Vec<BaselineIncomplete>,
}

struct BaselineIncomplete {
    engine: String,
    package: Option<String>,
    file: Option<String>,
    state: State,
    coverage: Coverage,
    engine_exit: Option<i64>,
    error: Option<String>,
}

impl BaselineIncomplete {
    fn to_json(&self) -> Value {
        json!({
            "engine": &self.engine,
            "package": &self.package,
            "file": &self.file,
            "state": self.state.name(),
            "coverage": self.coverage.name(),
            "engine_exit": self.engine_exit,
            "error": &self.error
        })
    }
}

struct Merged {
    state: State,
    coverage: Coverage,
    inputs: Vec<Input>,
    findings: Vec<Group>,
    comparison: Option<Comparison>,
    baseline_incomplete: Vec<BaselineIncomplete>,
}

pub(crate) struct Extras<'a> {
    pub(crate) not_run: Option<&'a [Value]>,
    pub(crate) baseline_null: bool,
    pub(crate) baseline_saved_path: Option<&'a str>,
}

pub(crate) struct MemoryMerge {
    merged: Merged,
}

impl MemoryMerge {
    pub(crate) fn state(&self) -> State {
        self.merged.state
    }

    pub(crate) fn coverage(&self) -> Coverage {
        self.merged.coverage
    }

    pub(crate) fn exit_code(&self) -> i32 {
        merge_exit_code(&self.merged)
    }

    pub(crate) fn plain_json(&self) -> String {
        let mut text = to_json(&self.merged).to_string();
        text.push('\n');
        text
    }

    pub(crate) fn render_json(&self, extras: &Extras) -> String {
        let mut document = to_json(&self.merged);
        if let Some(entries) = extras.not_run {
            document["not_run"] = Value::Array(entries.to_vec());
        }
        if extras.baseline_null {
            document["baseline"] = Value::Null;
        }
        if extras.baseline_saved_path.is_some() {
            document["baseline_saved"] = json!(true);
        }
        document.to_string() + "\n"
    }

    pub(crate) fn render_text(&self, extras: &Extras) -> String {
        to_text_with(&self.merged, extras)
    }
}

/// Runs `--merge` and returns the exit code. An `Err` is an unusable report file.
pub(crate) fn run(
    paths: &[OsString],
    baseline_path: Option<&OsString>,
    json_format: bool,
    engines: &[&str],
) -> Result<i32, String> {
    let merged = load(paths, baseline_path, engines)?;
    let exit_code = merge_exit_code(&merged);
    let output = if json_format {
        to_json(&merged).to_string() + "\n"
    } else {
        to_text(&merged)
    };
    Ok(emit_output(&output, json_format, exit_code))
}

pub(crate) fn emit_output(output: &str, json_format: bool, exit_code: i32) -> i32 {
    if json_format && output.len() as u64 > MAX_REPORT_BYTES {
        warn(&format!(
            "cannot write report: larger than {} MiB",
            MAX_REPORT_MIB
        ));
        return 4;
    }
    write_report(output, exit_code)
}

fn merge_exit_code(merged: &Merged) -> i32 {
    if merged.comparison.is_some() {
        match merged.state {
            State::Failed => 4,
            State::Missing => 3,
            _ => {
                let uncovered = merged
                    .findings
                    .iter()
                    .any(|group| matches!(group.status(), Some(Status::New | Status::Unbaselined)));
                if uncovered || merged.coverage != Coverage::Complete {
                    1
                } else {
                    0
                }
            }
        }
    } else {
        match merged.state {
            State::Clean => 0,
            State::Findings | State::Partial => 1,
            State::Missing => 3,
            State::Failed => 4,
        }
    }
}

fn load(
    paths: &[OsString],
    baseline_path: Option<&OsString>,
    engines: &[&str],
) -> Result<Merged, String> {
    let mut total_bytes = 0u64;
    let paths: Vec<&OsString> = paths.iter().collect();
    let (inputs, mut evidence) = load_reports(paths, engines, &mut total_bytes)?;
    let baseline = match baseline_path {
        Some(path) => {
            let (baseline_inputs, baseline_evidence) =
                load_reports(vec![path], engines, &mut total_bytes)?;
            Some(make_baseline_data(baseline_inputs, baseline_evidence))
        }
        None => None,
    };
    let (comparison, baseline_incomplete) = match baseline {
        Some(data) => {
            let BaselineData {
                inputs: baseline_inputs,
                evidence: baseline_evidence,
                incomplete,
            } = data;
            let comparison =
                baseline::compare(&inputs, &mut evidence, &baseline_inputs, baseline_evidence);
            (Some(comparison), incomplete)
        }
        None => (None, Vec::new()),
    };
    Ok(make_merged(
        inputs,
        evidence,
        comparison,
        baseline_incomplete,
    ))
}

pub(crate) fn parse_baseline(
    bytes: &[u8],
    label: &str,
    engines: &[&str],
) -> Result<BaselineData, String> {
    let mut inputs = Vec::new();
    let mut evidence = Vec::new();
    match parse_report(bytes, label, engines, &mut inputs, &mut evidence) {
        Ok(()) => {}
        Err(ReportError::Invalid(reason)) => return Err(reason),
        Err(ReportError::Overlap(message)) => return Err(message),
    }
    check_overlap(&inputs)?;
    Ok(make_baseline_data(inputs, evidence))
}

fn make_baseline_data(inputs: Vec<Input>, evidence: Vec<Evidence>) -> BaselineData {
    let incomplete = baseline_incomplete(&inputs);
    BaselineData {
        inputs,
        evidence,
        incomplete,
    }
}

fn baseline_incomplete(inputs: &[Input]) -> Vec<BaselineIncomplete> {
    let mut entries = Vec::new();
    for input in inputs {
        for result in &input.results {
            if result.coverage == Coverage::Complete
                && !matches!(
                    result.state,
                    State::Partial | State::Missing | State::Failed
                )
            {
                continue;
            }
            entries.push(BaselineIncomplete {
                engine: input.engine.clone(),
                package: result.package.clone(),
                file: input.scope.file.clone(),
                state: result.state,
                coverage: result.coverage,
                engine_exit: result.engine_exit,
                error: result.error.clone(),
            });
        }
    }
    entries.sort_by(|left, right| {
        (
            left.engine.as_str(),
            &left.package,
            &left.file,
            left.state,
            left.coverage,
            left.engine_exit,
            &left.error,
        )
            .cmp(&(
                right.engine.as_str(),
                &right.package,
                &right.file,
                right.state,
                right.coverage,
                right.engine_exit,
                &right.error,
            ))
    });
    entries
}

pub(crate) fn merge_in_memory(
    reports: Vec<Vec<u8>>,
    baseline: Option<BaselineData>,
    engines: &[&str],
) -> Result<MemoryMerge, String> {
    let mut inputs = Vec::new();
    let mut evidence = Vec::new();
    let mut total_bytes = 0u64;
    for (index, bytes) in reports.iter().enumerate() {
        total_bytes = total_bytes.saturating_add(bytes.len() as u64);
        if total_bytes > MAX_REPORT_BYTES {
            return Err(format!("reports exceed {} MiB in total", MAX_REPORT_MIB));
        }
        let label = format!("report {}", index + 1);
        match parse_report(bytes, &label, engines, &mut inputs, &mut evidence) {
            Ok(()) => {}
            Err(ReportError::Invalid(reason)) => {
                return Err(format!("invalid report '{label}': {reason}"))
            }
            Err(ReportError::Overlap(message)) => return Err(message),
        }
    }
    check_overlap(&inputs)?;
    let (comparison, baseline_incomplete) = match baseline {
        Some(data) => {
            let BaselineData {
                inputs: baseline_inputs,
                evidence: baseline_evidence,
                incomplete,
            } = data;
            let comparison =
                baseline::compare(&inputs, &mut evidence, &baseline_inputs, baseline_evidence);
            (Some(comparison), incomplete)
        }
        None => (None, Vec::new()),
    };
    Ok(MemoryMerge {
        merged: make_merged(inputs, evidence, comparison, baseline_incomplete),
    })
}

fn make_merged(
    mut inputs: Vec<Input>,
    evidence: Vec<Evidence>,
    comparison: Option<Comparison>,
    baseline_incomplete: Vec<BaselineIncomplete>,
) -> Merged {
    inputs.sort_by_cached_key(|input| {
        let scope = &input.scope;
        (
            input.engine.clone(),
            scope.packages.clone(),
            scope.file.clone(),
            scope.range,
            input.raw.to_string(),
        )
    });
    Merged {
        state: inputs
            .iter()
            .map(|input| input.state)
            .max()
            .unwrap_or(State::Clean),
        coverage: inputs
            .iter()
            .map(|input| input.coverage)
            .max()
            .unwrap_or(Coverage::Complete),
        inputs,
        findings: merge_findings(evidence),
        comparison,
        baseline_incomplete,
    }
}

fn load_reports(
    mut paths: Vec<&OsString>,
    engines: &[&str],
    total_bytes: &mut u64,
) -> Result<(Vec<Input>, Vec<Evidence>), String> {
    // Byte order makes overlap messages independent of the argument order.
    paths.sort();
    let mut inputs = Vec::new();
    let mut evidence = Vec::new();
    for path in paths {
        let name = path.to_string_lossy().into_owned();
        let bytes = read(path, total_bytes)
            .map_err(|error| format!("cannot read report '{name}': {error}"))?;
        if let Err(error) = parse_report(&bytes, &name, engines, &mut inputs, &mut evidence) {
            return Err(match error {
                ReportError::Invalid(reason) => format!("invalid report '{name}': {reason}"),
                ReportError::Overlap(message) => message,
            });
        }
    }
    check_overlap(&inputs)?;
    Ok((inputs, evidence))
}

fn too_large() -> io::Error {
    io::Error::other(format!("larger than {} MiB", MAX_REPORT_MIB))
}

fn too_many() -> io::Error {
    io::Error::other(format!("reports exceed {} MiB in total", MAX_REPORT_MIB))
}

fn read(path: &OsString, total: &mut u64) -> io::Result<Vec<u8>> {
    let metadata = fs::metadata(path)?;
    // Opening a FIFO or reading a device can block or never end.
    if !metadata.is_file() && !metadata.is_dir() {
        return Err(io::Error::other("not a regular file"));
    }
    if metadata.is_file() && metadata.len() > MAX_REPORT_BYTES {
        return Err(too_large());
    }
    let remaining = MAX_REPORT_BYTES - *total;
    if metadata.is_file() && metadata.len() > remaining {
        return Err(too_many());
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(remaining + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > remaining {
        if *total == 0 && bytes.len() as u64 > MAX_REPORT_BYTES {
            return Err(too_large());
        }
        return Err(too_many());
    }
    *total += bytes.len() as u64;
    Ok(bytes)
}

enum Problem {
    Shape,
    Contradictory,
    Overlap(String),
}

enum ReportError {
    Invalid(String),
    Overlap(String),
}

fn parse_report(
    bytes: &[u8],
    path: &str,
    engines: &[&str],
    inputs: &mut Vec<Input>,
    evidence: &mut Vec<Evidence>,
) -> Result<(), ReportError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| ReportError::Invalid("not valid UTF-8".to_string()))?;
    let mut document: Value = serde_json::from_str(text)
        .map_err(|_| ReportError::Invalid("not valid JSON".to_string()))?;
    if let Some(version) = document.get("version").and_then(Value::as_u64) {
        if version != 1 {
            return Err(ReportError::Invalid(format!(
                "unsupported version {version}"
            )));
        }
    }
    parse_document(&mut document, path, engines, inputs, evidence).map_err(
        |problem| match problem {
            Problem::Shape => ReportError::Invalid("not an inspect report".to_string()),
            Problem::Contradictory => ReportError::Invalid("contradictory results".to_string()),
            Problem::Overlap(message) => ReportError::Overlap(message),
        },
    )
}

fn parse_document(
    document: &mut Value,
    path: &str,
    engines: &[&str],
    inputs: &mut Vec<Input>,
    evidence: &mut Vec<Evidence>,
) -> Result<(), Problem> {
    if document.get("version").and_then(Value::as_u64) != Some(1) {
        return Err(Problem::Shape);
    }
    let findings = match document.get_mut("findings").map(Value::take) {
        Some(Value::Array(findings)) => findings,
        _ => return Err(Problem::Shape),
    };
    match document.get("kind") {
        None => {
            let input = parse_input(document, path, engines).ok_or(Problem::Shape)?;
            let parsed: Vec<Evidence> = findings
                .into_iter()
                .map(parse_evidence)
                .collect::<Option<_>>()
                .ok_or(Problem::Shape)?;
            if parsed.iter().any(|item| item.engine != input.engine) {
                return Err(Problem::Shape);
            }
            let groups: Vec<(Option<String>, Vec<Evidence>)> = parsed
                .into_iter()
                .map(|item| (item.package.clone(), vec![item]))
                .collect();
            if !validate_input(&input) || !validate_findings(std::slice::from_ref(&input), &groups)
            {
                return Err(Problem::Contradictory);
            }
            inputs.push(input);
            for (_, group) in groups {
                evidence.extend(group);
            }
        }
        Some(kind) if kind.as_str() == Some("merged") => {
            let state = document
                .get("state")
                .and_then(Value::as_str)
                .and_then(State::parse)
                .ok_or(Problem::Shape)?;
            let coverage = document
                .get("coverage")
                .and_then(Value::as_str)
                .and_then(Coverage::parse)
                .ok_or(Problem::Shape)?;
            let entries = document
                .get("inputs")
                .and_then(Value::as_array)
                .ok_or(Problem::Shape)?;
            if entries.is_empty() {
                return Err(Problem::Contradictory);
            }
            let mut parsed_inputs = Vec::with_capacity(entries.len());
            let mut names = BTreeSet::new();
            for entry in entries {
                let input = parse_input(entry, path, engines).ok_or(Problem::Shape)?;
                if !validate_input(&input) {
                    return Err(Problem::Contradictory);
                }
                names.insert(input.engine.clone());
                parsed_inputs.push(input);
            }
            let expected_state = parsed_inputs
                .iter()
                .map(|input| input.state)
                .max()
                .ok_or(Problem::Contradictory)?;
            let expected_coverage = parsed_inputs
                .iter()
                .map(|input| input.coverage)
                .max()
                .ok_or(Problem::Contradictory)?;
            if state != expected_state || coverage != expected_coverage {
                return Err(Problem::Contradictory);
            }
            let mut groups = Vec::with_capacity(findings.len());
            for mut finding in findings {
                let summary = check_merged_fields(&finding).ok_or(Problem::Shape)?;
                let Value::Array(items) = finding
                    .get_mut("evidence")
                    .map(Value::take)
                    .unwrap_or(Value::Null)
                else {
                    return Err(Problem::Shape);
                };
                if items.is_empty() {
                    return Err(Problem::Shape);
                }
                let group: Vec<Evidence> = items
                    .into_iter()
                    .map(|mut raw| {
                        if let Some(object) = raw.as_object_mut() {
                            object.remove("status");
                        }
                        parse_evidence(raw)
                    })
                    .collect::<Option<_>>()
                    .ok_or(Problem::Shape)?;
                if group.iter().any(|item| !names.contains(&item.engine)) {
                    return Err(Problem::Shape);
                }
                groups.push((summary.package, group));
            }
            if let Err(message) = check_overlap(&parsed_inputs) {
                return Err(Problem::Overlap(message));
            }
            if !validate_findings(&parsed_inputs, &groups) {
                return Err(Problem::Contradictory);
            }
            inputs.extend(parsed_inputs);
            for (_, group) in groups {
                evidence.extend(group);
            }
        }
        Some(_) => return Err(Problem::Shape),
    }
    Ok(())
}

/// Checks state and coverage precedence over results, and that results match the scope.
fn validate_input(input: &Input) -> bool {
    if input.results.is_empty() {
        return false;
    }
    if !input.results.iter().all(result_in_table) {
        return false;
    }
    if input.scope.range.is_some() && input.scope.file.is_none() {
        return false;
    }
    let mut expected: HashMap<Option<&str>, usize> = HashMap::new();
    match (input.scope.packages.is_empty(), input.scope.file.is_some()) {
        (false, false) => {
            for package in &input.scope.packages {
                *expected.entry(Some(package.as_str())).or_default() += 1;
            }
        }
        (true, true) => {
            expected.insert(None, 1);
        }
        _ => return false,
    }
    let mut actual: HashMap<Option<&str>, usize> = HashMap::new();
    for result in &input.results {
        *actual.entry(result.package.as_deref()).or_default() += 1;
    }
    if actual != expected {
        return false;
    }
    let Some(expected_state) = input.results.iter().map(|result| result.state).max() else {
        return false;
    };
    let Some(expected_coverage) = input.results.iter().map(|result| result.coverage).max() else {
        return false;
    };
    input.state == expected_state && input.coverage == expected_coverage
}

/// Checks the closed table of result combinations that the engine adapters emit.
fn result_in_table(result: &UnitSummary) -> bool {
    match result.state {
        State::Clean => {
            result.coverage == Coverage::Complete
                && result.error.is_none()
                && result.engine_exit == Some(0)
        }
        State::Findings => {
            matches!(result.coverage, Coverage::Complete | Coverage::Unknown)
                && result.error.is_none()
                && result.engine_exit.is_some()
        }
        State::Partial => {
            matches!(result.coverage, Coverage::Partial | Coverage::Unknown)
                && result.error.is_none()
                && result.engine_exit.is_some()
        }
        State::Missing => {
            result.coverage == Coverage::Unknown
                && result.error.is_some()
                && result.engine_exit.is_none()
        }
        State::Failed => result.coverage == Coverage::Unknown && result.error.is_some(),
    }
}

fn is_language_engine(name: &str) -> bool {
    matches!(name, "typos" | "harper" | "languagetool")
}

/// The indices of an input and of one of its results.
type Owner = (usize, usize);

/// The results that cover one file for a language engine.
#[derive(Default)]
struct FileOwners {
    whole: Option<Owner>,
    /// Sorted by start line.
    ranges: Vec<(LineRange, Owner)>,
}

#[derive(Default)]
pub(crate) struct Owners {
    direct: HashMap<(String, Option<String>), Owner>,
    language: HashMap<(String, Option<String>, String), FileOwners>,
    failed: HashMap<String, Owner>,
    packages: HashSet<Option<String>>,
}

impl Owners {
    pub(crate) fn new(inputs: &[Input]) -> Self {
        let mut owners = Owners::default();
        for (input, input_index) in inputs.iter().zip(0..) {
            for (result, result_index) in input.results.iter().zip(0..) {
                let owner = (input_index, result_index);
                if !matches!(result.state, State::Clean | State::Missing) {
                    owners.packages.insert(result.package.clone());
                }
                if !is_language_engine(&input.engine) {
                    let key = (input.engine.clone(), result.package.clone());
                    owners.direct.insert(key, owner);
                    continue;
                }
                if result.state == State::Failed {
                    owners.failed.entry(input.engine.clone()).or_insert(owner);
                }
                if let Some(file) = &input.scope.file {
                    let key = (input.engine.clone(), result.package.clone(), file.clone());
                    let entry = owners.language.entry(key).or_default();
                    if let Some(range) = input.scope.range {
                        entry.ranges.push((range, owner));
                    } else {
                        entry.whole = Some(owner);
                    }
                }
            }
        }
        for file in owners.language.values_mut() {
            file.ranges.sort_by_key(|((start, _), _)| *start);
        }
        owners
    }

    pub(crate) fn find_owner(&self, item: &Evidence) -> Option<Owner> {
        if !is_language_engine(&item.engine) {
            let key = (item.engine.clone(), item.package.clone());
            return self.direct.get(&key).copied();
        }
        let failed = self.failed.get(&item.engine).copied();
        let Some((location, line)) = item
            .location
            .as_ref()
            .and_then(|location| Some((location, location.line?)))
        else {
            return failed.filter(|_| item.fallback_raw.is_some());
        };
        let (engine, package, file) = (&item.engine, &item.package, &location.file);
        let key = (engine.clone(), package.clone(), file.clone());
        let owners = self.language.get(&key)?;
        if owners.whole.is_some() {
            return owners.whole;
        }
        let index = owners
            .ranges
            .partition_point(|((start, _), _)| *start <= line);
        let ((start, end), owner) = owners.ranges.get(index.checked_sub(1)?)?;
        (*start <= line && line <= *end).then_some(*owner)
    }
}

fn validate_findings(inputs: &[Input], groups: &[(Option<String>, Vec<Evidence>)]) -> bool {
    let owners = Owners::new(inputs);
    let mut owned = HashSet::new();
    for (summary_package, group) in groups {
        for item in group {
            let Some(owner) = owners.find_owner(item) else {
                return false;
            };
            let state = inputs[owner.0].results[owner.1].state;
            if matches!(state, State::Clean | State::Missing) {
                return false;
            }
            owned.insert(owner);
        }
        if !owners.packages.contains(summary_package) {
            return false;
        }
    }
    inputs.iter().enumerate().all(|(input, value)| {
        value.results.iter().enumerate().all(|(result, unit)| {
            unit.state != State::Findings
                || unit.coverage != Coverage::Complete
                || owned.contains(&(input, result))
        })
    })
}

fn parse_input(value: &Value, path: &str, engines: &[&str]) -> Option<Input> {
    let engine = value.get("engine")?.as_str()?;
    if !engines.contains(&engine) {
        return None;
    }
    let scope = value.get("scope")?;
    let packages = scope
        .get("packages")?
        .as_array()?
        .iter()
        .map(|package| package.as_str().map(str::to_string))
        .collect::<Option<Vec<_>>>()?;
    let range = nullable(scope.get("range")?, |range| {
        let start = range.get("start")?.as_u64()?;
        let end = range.get("end")?.as_u64()?;
        (start <= end).then_some((start, end))
    })?;
    let results = value
        .get("results")?
        .as_array()?
        .iter()
        .map(|unit| {
            Some(UnitSummary {
                package: nullable(unit.get("package")?, string)?,
                state: State::parse(unit.get("state")?.as_str()?)?,
                coverage: Coverage::parse(unit.get("coverage")?.as_str()?)?,
                error: nullable(unit.get("error")?, string)?,
                engine_exit: nullable(unit.get("engine_exit")?, Value::as_i64)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    if depth(value.get("results")?).max(depth(scope)) >= MAX_INPUT_DEPTH {
        return None;
    }
    Some(Input {
        engine: engine.to_string(),
        state: State::parse(value.get("state")?.as_str()?)?,
        coverage: Coverage::parse(value.get("coverage")?.as_str()?)?,
        scope: Scope {
            packages,
            file: nullable(scope.get("file")?, string)?,
            range,
        },
        results,
        raw: json!({
            "engine": engine,
            "state": value["state"],
            "coverage": value["coverage"],
            "scope": scope,
            "results": value["results"]
        }),
        path: path.to_string(),
    })
}

fn nullable<T>(value: &Value, parse: impl FnOnce(&Value) -> Option<T>) -> Option<Option<T>> {
    if value.is_null() {
        Some(None)
    } else {
        parse(value).map(Some)
    }
}

fn string(value: &Value) -> Option<String> {
    value.as_str().map(str::to_string)
}

fn position(value: &Value) -> Option<Position> {
    let unit = value.get("column_unit")?.as_str()?;
    if !["utf16", "byte", "scalar", "unknown"].contains(&unit) {
        return None;
    }
    Some(Position {
        file: string(value.get("file")?)?,
        line: nullable(value.get("line")?, Value::as_u64)?,
        column: nullable(value.get("column")?, Value::as_u64)?,
    })
}

/// The fields that a finding and a merged finding share.
struct Common {
    severity: Severity,
    rule: Option<String>,
    message: String,
    package: Option<String>,
    location: Option<Position>,
    classification: Classification,
    fallback_raw: Option<String>,
}

fn parse_common(value: &Value) -> Option<Common> {
    let severity = value.get("severity")?.as_str()?;
    Some(Common {
        severity: Severity::ALL
            .into_iter()
            .find(|known| known.name() == severity)?,
        rule: nullable(value.get("rule")?, string)?,
        message: string(value.get("message")?)?,
        package: nullable(value.get("package")?, string)?,
        location: nullable(value.get("location")?, position)?,
        classification: match value.get("classification")?.as_str()? {
            "source" => Classification::Source,
            "test" => Classification::Test,
            "unknown" => Classification::Unknown,
            _ => return None,
        },
        fallback_raw: nullable(value.get("fallback")?, |fallback| {
            fallback.get("reason")?.as_str()?;
            string(fallback.get("raw")?)
        })?,
    })
}

fn check_merged_fields(finding: &Value) -> Option<Common> {
    for engine in finding.get("engines")?.as_array()? {
        engine.as_str()?;
    }
    parse_common(finding)
}

/// Counts the levels of nested arrays and objects.
fn depth(value: &Value) -> usize {
    match value {
        Value::Array(items) => 1 + items.iter().map(depth).max().unwrap_or(0),
        Value::Object(fields) => 1 + fields.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

fn parse_evidence(raw: Value) -> Option<Evidence> {
    if depth(&raw) > MAX_EVIDENCE_DEPTH {
        return None;
    }
    let common = parse_common(&raw)?;
    let related = match raw.get("related") {
        None => Vec::new(),
        Some(related) => related
            .as_array()?
            .iter()
            .map(position)
            .collect::<Option<Vec<_>>>()?,
    };
    Some(Evidence {
        engine: string(raw.get("engine")?)?,
        severity: common.severity,
        rule: common.rule.map(canonical_rule),
        message: common.message,
        package: common.package,
        location: common.location,
        classification: common.classification,
        fallback_raw: common.fallback_raw,
        related,
        text: raw.to_string(),
        raw,
        status: None,
    })
}

/// Maps the two verified oxlint `plugin(rule)` forms to their ESLint names.
fn canonical_rule(rule: String) -> String {
    for (plugin, prefix) in [
        ("eslint(", ""),
        ("typescript-eslint(", "@typescript-eslint/"),
    ] {
        let name = rule
            .strip_prefix(plugin)
            .and_then(|rest| rest.strip_suffix(')'));
        if let Some(name) = name.filter(|name| !name.is_empty()) {
            return format!("{prefix}{name}");
        }
    }
    rule
}

/// An engine and a package or file of its scope.
type EngineScope<'a> = (&'a str, &'a str);

/// Fast no-overlap test for many disjoint ranges; overlaps use the exact loop below.
fn has_overlap(inputs: &[Input]) -> bool {
    let mut packages: HashSet<EngineScope> = HashSet::new();
    let mut files: HashMap<EngineScope, Vec<Option<LineRange>>> = HashMap::new();
    for input in inputs {
        let engine = input.engine.as_str();
        let mut own: Vec<&str> = input.scope.packages.iter().map(String::as_str).collect();
        own.sort_unstable();
        if own.windows(2).any(|pair| pair[0] == pair[1]) {
            return true;
        }
        for package in &own {
            if packages.contains(&(engine, package)) {
                return true;
            }
        }
        for package in own {
            packages.insert((engine, package));
        }
        if let Some(file) = input.scope.file.as_deref() {
            files
                .entry((engine, file))
                .or_default()
                .push(input.scope.range);
        }
    }
    for ranges in files.into_values() {
        if ranges.len() < 2 {
            continue;
        }
        if ranges.iter().any(Option::is_none) {
            return true;
        }
        let mut some: Vec<LineRange> = ranges.into_iter().flatten().collect();
        some.sort_unstable();
        if some.windows(2).any(|pair| pair[1].0 <= pair[0].1) {
            return true;
        }
    }
    false
}

/// Rejects two inputs of one engine that share a package or selected lines.
fn check_overlap(inputs: &[Input]) -> Result<(), String> {
    if !has_overlap(inputs) {
        return Ok(());
    }
    let mut packages: BTreeMap<EngineScope, &str> = BTreeMap::new();
    let mut files: BTreeMap<EngineScope, Vec<(Option<LineRange>, &str)>> = BTreeMap::new();
    // `inputs` follow the byte order of their paths, so the earlier path is first.
    for input in inputs {
        let engine = input.engine.as_str();
        let mut own: Vec<&str> = input.scope.packages.iter().map(String::as_str).collect();
        own.sort_unstable();
        for package in &own {
            if let Some(first) = packages.get(&(engine, package)) {
                return Err(format!(
                    "reports '{first}' and '{}' overlap for engine '{engine}' on package '{}'",
                    input.path,
                    clean_report_text(package)
                ));
            }
        }
        for package in own {
            packages.insert((engine, package), &input.path);
        }
        let Some(file) = input.scope.file.as_deref() else {
            continue;
        };
        let seen = files.entry((engine, file)).or_default();
        let range = input.scope.range;
        let overlapping = seen.iter().find(|(other, _)| match (range, other) {
            (Some((start, end)), Some((from, to))) => start <= *to && *from <= end,
            _ => true,
        });
        if let Some((_, first)) = overlapping {
            return Err(format!(
                "reports '{first}' and '{}' overlap for engine '{engine}' on file '{}'",
                input.path,
                clean_report_text(file)
            ));
        }
        seen.push((range, &input.path));
    }
    Ok(())
}

fn merge_findings(evidence: Vec<Evidence>) -> Vec<Group> {
    let mut keyed: BTreeMap<_, BTreeMap<String, Vec<Evidence>>> = BTreeMap::new();
    let mut findings = Vec::new();
    for item in evidence {
        match item.merge_key() {
            Some(key) => keyed
                .entry(key)
                .or_default()
                .entry(item.engine.clone())
                .or_default()
                .push(item),
            None => findings.push(Group {
                evidence: vec![item],
            }),
        }
    }
    for engines in keyed.into_values() {
        findings.extend(pair_by_column(engines.into_values()));
    }
    findings.sort_by(Group::order);
    findings
}

/// Pairs the findings that share a key, one engine at a time in name order.
///
/// A finding joins the group that has its column. The rest join the remaining
/// groups in ascending column order, and unpaired findings start new groups.
fn pair_by_column(engines: impl Iterator<Item = Vec<Evidence>>) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::new();
    for mut items in engines {
        items
            .sort_by(|left, right| (left.column(), &left.text).cmp(&(right.column(), &right.text)));
        let mut ordered: Vec<usize> = (0..groups.len()).collect();
        ordered.sort_by_key(|&index| groups[index].first().column());
        let mut by_column: BTreeMap<Option<u64>, VecDeque<usize>> = BTreeMap::new();
        for &index in &ordered {
            for member in &groups[index].evidence {
                by_column
                    .entry(member.column())
                    .or_default()
                    .push_back(index);
            }
        }
        let mut claimed = vec![false; groups.len()];
        let targets: Vec<Option<usize>> = items
            .iter()
            .map(|item| {
                let queue = by_column.get_mut(&item.column())?;
                let index = std::iter::from_fn(|| queue.pop_front()).find(|&i| !claimed[i])?;
                claimed[index] = true;
                Some(index)
            })
            .collect();
        let mut free = ordered.into_iter().filter(|&index| !claimed[index]);
        let mut added = Vec::new();
        for (item, target) in items.into_iter().zip(targets) {
            match target.or_else(|| free.next()) {
                Some(index) => groups[index].evidence.push(item),
                None => added.push(Group {
                    evidence: vec![item],
                }),
            }
        }
        groups.extend(added);
    }
    groups
}

fn to_json(merged: &Merged) -> Value {
    let inputs: Vec<&Value> = merged.inputs.iter().map(|input| &input.raw).collect();
    let findings: Vec<Value> = merged.findings.iter().map(Group::to_json).collect();
    let mut document = json!({
        "version": 1,
        "kind": "merged",
        "state": merged.state.name(),
        "coverage": merged.coverage.name(),
        "inputs": inputs,
        "findings": findings
    });
    if let Some(comparison) = &merged.comparison {
        let mut baseline = json!({
            "resolved": comparison.resolved.iter().map(evidence_to_json).collect::<Vec<_>>(),
            "unverified": comparison.unverified.iter().map(evidence_to_json).collect::<Vec<_>>()
        });
        if !merged.baseline_incomplete.is_empty() {
            baseline["incomplete"] = Value::Array(
                merged
                    .baseline_incomplete
                    .iter()
                    .map(BaselineIncomplete::to_json)
                    .collect(),
            );
        }
        document["baseline"] = baseline;
    }
    document
}

fn is_bidi_control(ch: char) -> bool {
    matches!(
        ch,
        '\u{061C}'
            | '\u{200E}'
            | '\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

/// Removes ANSI sequences, control characters and bidirectional controls from
/// report text. Tabs stay.
fn clean_report_text(text: &str) -> String {
    strip_ansi(text)
        .chars()
        .filter(|ch| *ch == '\t' || (!ch.is_control() && !is_bidi_control(*ch)))
        .collect()
}

/// Appends one line without control or bidirectional characters, which report text could carry.
fn push_line(out: &mut String, line: &str) {
    out.push_str(&clean_report_text(line));
    out.push('\n');
}

fn push_incomplete(out: &mut String, merged: &Merged) {
    let mut incomplete = Vec::new();
    for input in &merged.inputs {
        for unit in &input.results {
            if unit.coverage == Coverage::Complete
                && !matches!(unit.state, State::Partial | State::Missing | State::Failed)
            {
                continue;
            }
            let scope = unit.package.as_ref().or(input.scope.file.as_ref());
            let mut line = format!(
                "  {} [{}]: {}, coverage {}",
                input.engine,
                scope.map_or("-", String::as_str),
                unit.state.name(),
                unit.coverage.name()
            );
            if let Some(error) = &unit.error {
                line = format!("{line}: {error}");
            }
            incomplete.push(line);
        }
    }
    if !incomplete.is_empty() {
        push_line(out, "Incomplete:");
        for line in incomplete {
            push_line(out, &line);
        }
    }
}

fn push_not_run(out: &mut String, entries: &[Value]) {
    if entries.is_empty() {
        return;
    }
    let mut groups: BTreeMap<(String, String), BTreeSet<Option<String>>> = BTreeMap::new();
    for entry in entries {
        let engine = entry
            .get("engine")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let reason = entry
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let scope = entry
            .get("package")
            .and_then(Value::as_str)
            .or_else(|| entry.get("file").and_then(Value::as_str))
            .map(str::to_string);
        groups.entry((engine, reason)).or_default().insert(scope);
    }
    push_line(out, "Not run:");
    for ((engine, reason), scopes) in groups {
        let names: Vec<String> = scopes.into_iter().flatten().collect();
        if names.is_empty() {
            push_line(out, &format!("  {engine}: {reason}"));
        } else {
            push_line(out, &format!("  {engine} [{}]: {reason}", names.join(", ")));
        }
    }
}

fn push_baseline_incomplete(out: &mut String, entries: &[BaselineIncomplete]) {
    if entries.is_empty() {
        return;
    }
    push_line(out, "Baseline incomplete:");
    for entry in entries {
        let scope = entry.package.as_ref().or(entry.file.as_ref());
        let mut line = format!(
            "  {} [{}]: {}, coverage {}",
            entry.engine,
            scope.map_or("-", String::as_str),
            entry.state.name(),
            entry.coverage.name()
        );
        if let Some(error) = &entry.error {
            line = format!("{line}: {error}");
        }
        push_line(out, &line);
    }
}

fn push_plain_sections(out: &mut String, merged: &Merged) {
    let mut section = None;
    for group in &merged.findings {
        let classification = group.first().classification;
        if section.replace(classification) != Some(classification) {
            let title = match classification {
                Classification::Source => "Source findings:",
                Classification::Test => "Test findings:",
                Classification::Unknown => "Unlocated findings:",
            };
            push_line(out, title);
        }
        push_finding(out, group);
    }
}

fn push_comparison_sections(out: &mut String, merged: &Merged, comparison: &Comparison) {
    let fresh: Vec<&Group> = merged
        .findings
        .iter()
        .filter(|group| matches!(group.status(), Some(Status::New | Status::Unbaselined)))
        .collect();
    let existing: Vec<&Group> = merged
        .findings
        .iter()
        .filter(|group| group.status() == Some(Status::Existing))
        .collect();
    if !fresh.is_empty() {
        push_line(out, "New and unbaselined findings:");
        for group in fresh {
            let status = group.status().unwrap_or(Status::New);
            push_finding_status(out, group, Some(status.name()));
        }
    }
    if !existing.is_empty() {
        push_line(out, "Existing findings:");
        let count = |severity| {
            existing
                .iter()
                .filter(|group| group.severity() == severity)
                .count()
        };
        let counts: Vec<String> = Severity::ALL
            .into_iter()
            .map(|severity| format!("{} {}", count(severity), severity.name()))
            .collect();
        push_line(
            out,
            &format!(
                "  {} ({} existing findings)",
                counts.join(", "),
                existing.len()
            ),
        );
    }
    if !comparison.resolved.is_empty() {
        push_line(out, "Resolved baseline findings:");
        for item in &comparison.resolved {
            push_baseline_finding(out, item);
        }
    }
    if !comparison.unverified.is_empty() {
        push_line(out, "Unverified baseline findings:");
        for item in &comparison.unverified {
            push_baseline_finding(out, item);
        }
    }
}

fn push_total(out: &mut String, merged: &Merged) {
    if let Some(comparison) = &merged.comparison {
        let count = |status| {
            merged
                .findings
                .iter()
                .filter(|group| group.status() == Some(status))
                .count()
        };
        push_line(
            out,
            &format!(
                "Total: {} findings ({} new, {} existing, {} unbaselined); state {}, coverage {}; baseline {} resolved, {} unverified",
                merged.findings.len(),
                count(Status::New),
                count(Status::Existing),
                count(Status::Unbaselined),
                merged.state.name(),
                merged.coverage.name(),
                comparison.resolved.len(),
                comparison.unverified.len()
            ),
        );
        return;
    }
    let count = |severity| {
        merged
            .findings
            .iter()
            .filter(|group| group.severity() == severity)
            .count()
    };
    let counts: Vec<String> = Severity::ALL
        .into_iter()
        .map(|severity| format!("{} {}", count(severity), severity.name()))
        .collect();
    push_line(
        out,
        &format!(
            "Total: {} findings ({}); state {}, coverage {}",
            merged.findings.len(),
            counts.join(", "),
            merged.state.name(),
            merged.coverage.name()
        ),
    );
}

fn to_text_with(merged: &Merged, extras: &Extras) -> String {
    let mut out = String::new();
    if let Some(entries) = extras.not_run {
        push_not_run(&mut out, entries);
    }
    push_incomplete(&mut out, merged);
    push_baseline_incomplete(&mut out, &merged.baseline_incomplete);
    if let Some(comparison) = &merged.comparison {
        push_comparison_sections(&mut out, merged, comparison);
    } else {
        push_plain_sections(&mut out, merged);
    }
    if extras.baseline_null {
        push_line(&mut out, "No baseline saved for this target.");
    }
    push_total(&mut out, merged);
    if let Some(path) = extras.baseline_saved_path {
        push_line(&mut out, &format!("Baseline saved: {path}"));
    }
    out
}

fn to_text(merged: &Merged) -> String {
    to_text_with(
        merged,
        &Extras {
            not_run: None,
            baseline_null: false,
            baseline_saved_path: None,
        },
    )
}

fn format_position(position: &Position) -> String {
    let mut text = position.file.clone();
    if let Some(line) = position.line {
        text.push_str(&format!(":{line}"));
        if let Some(column) = position.column {
            text.push_str(&format!(":{column}"));
        }
    }
    text
}

fn push_finding(out: &mut String, group: &Group) {
    push_finding_status(out, group, None);
}

fn push_headline(
    out: &mut String,
    location: Option<&Position>,
    package: Option<&str>,
    severity: &str,
    rule: Option<&str>,
    engines: &str,
    suffix: Option<&str>,
) {
    let place = match (location, package) {
        (Some(location), _) => format_position(location),
        (None, Some(package)) => format!("package {package}"),
        (None, None) => "no location".to_string(),
    };
    let suffix = suffix
        .map(|status| format!(" [{status}]"))
        .unwrap_or_default();
    push_line(
        out,
        &format!(
            "  {place}: {severity} {} ({engines}){suffix}",
            rule.unwrap_or("-")
        ),
    );
}

fn push_message(out: &mut String, message: &str) {
    for line in message.lines() {
        push_line(out, &format!("    {line}"));
    }
}

fn push_related<'a>(out: &mut String, positions: impl Iterator<Item = &'a Position>) {
    let mut related: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    for position in positions {
        let text = format_position(position);
        if seen.insert(text.clone()) {
            related.push(text);
        }
    }
    if !related.is_empty() {
        push_line(out, &format!("    also at {}", related.join(", ")));
    }
}

fn push_finding_status(out: &mut String, group: &Group, suffix: Option<&str>) {
    let first = group.first();
    push_headline(
        out,
        first.location.as_ref(),
        first.package.as_deref(),
        group.severity().name(),
        first.rule.as_deref(),
        &group.engines().join(", "),
        suffix,
    );
    let message = first.fallback_raw.as_ref().unwrap_or(&first.message);
    push_message(out, message);
    for other in &group.evidence[1..] {
        if other.message != first.message {
            for (index, line) in other.message.lines().enumerate() {
                let label = match index {
                    0 => format!("{}: ", other.engine),
                    _ => "  ".to_string(),
                };
                push_line(out, &format!("    {label}{line}"));
            }
        }
    }
    if group
        .evidence
        .iter()
        .any(|item| item.status != group.evidence[0].status)
    {
        let statuses: Vec<String> = group
            .evidence
            .iter()
            .map(|item| {
                format!(
                    "{} {}",
                    item.engine,
                    item.status.map(Status::name).unwrap_or("unknown")
                )
            })
            .collect();
        push_line(out, &format!("    status: {}", statuses.join(", ")));
    }
    push_related(out, group.evidence.iter().flat_map(|item| &item.related));
}

fn push_baseline_finding(out: &mut String, item: &Evidence) {
    push_headline(
        out,
        item.location.as_ref(),
        item.package.as_deref(),
        item.severity.name(),
        item.rule.as_deref(),
        &item.engine,
        None,
    );
    let message = item.fallback_raw.as_ref().unwrap_or(&item.message);
    push_message(out, message);
    push_related(out, item.related.iter());
}
