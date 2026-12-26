//! Version 1 report model: findings, unit results, and the single-engine JSON report.

pub(crate) mod baseline;
pub(crate) mod merge;
pub(crate) mod normalize;

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

/// First and last selected line, 1-based and inclusive.
pub type LineRange = (u64, u64);

#[derive(Clone, Debug)]
pub struct Location {
    pub file: String,
    pub line: Option<u64>,
    pub column: Option<u64>,
    pub column_unit: &'static str,
}

#[derive(Clone, Debug)]
pub struct Fallback {
    pub reason: String,
    pub raw: String,
}

#[derive(Clone, Debug)]
pub struct Finding {
    pub engine: String,
    pub package: Option<String>,
    pub severity: String,
    pub rule: Option<String>,
    pub message: String,
    pub location: Option<Location>,
    pub classification: String,
    pub fallback: Option<Fallback>,
    pub related: Vec<Location>,
}

impl Location {
    fn to_json(&self) -> Value {
        json!({
            "file": self.file,
            "line": self.line,
            "column": self.column,
            "column_unit": self.column_unit
        })
    }
}

impl Finding {
    /// Builds a finding classified by its location, without fallback or related locations.
    pub fn new(
        engine: &str,
        package: Option<&str>,
        severity: &str,
        rule: Option<&str>,
        message: &str,
        location: Option<Location>,
    ) -> Self {
        let classification = location
            .as_ref()
            .map_or("unknown", |location| classify_file(&location.file));
        Self {
            engine: engine.to_string(),
            package: package.map(str::to_string),
            severity: severity.to_string(),
            rule: rule.map(str::to_string),
            message: message.to_string(),
            location,
            classification: classification.to_string(),
            fallback: None,
            related: Vec::new(),
        }
    }

    fn to_json(&self) -> Value {
        let location = self.location.as_ref().map(Location::to_json);
        let fallback = self.fallback.as_ref().map(|fallback| {
            json!({
                "reason": fallback.reason,
                "raw": fallback.raw
            })
        });
        let mut value = json!({
            "engine": self.engine,
            "package": self.package,
            "severity": self.severity,
            "rule": self.rule,
            "message": self.message,
            "location": location,
            "classification": self.classification,
            "fallback": fallback
        });
        if !self.related.is_empty() {
            value["related"] = self.related.iter().map(Location::to_json).collect();
        }
        value
    }
}

pub fn classify_file(file: &str) -> &'static str {
    let segments: Vec<String> = file
        .replace('\\', "/")
        .split('/')
        .map(|segment| segment.to_ascii_lowercase())
        .collect();
    if segments
        .iter()
        .any(|segment| matches!(segment.as_str(), "test" | "tests" | "__tests__"))
    {
        return "test";
    }
    if let Some(name) = segments.last() {
        if let Some(index) = name.rfind('.') {
            let stem = &name[..index];
            if stem.ends_with(".test") || stem.ends_with(".spec") {
                return "test";
            }
        }
    }
    "source"
}

pub fn target_relative_file(root: &Path, package_rel: &str, raw: &str) -> Option<String> {
    let cleaned = raw.trim().replace('\\', "/");
    if cleaned.is_empty() {
        return None;
    }
    let candidate = if Path::new(&cleaned).is_absolute() {
        PathBuf::from(&cleaned)
    } else {
        let base = if package_rel == "." {
            root.to_path_buf()
        } else {
            root.join(package_rel)
        };
        base.join(&cleaned)
    };
    let normalized_root = lexical_normalize(root);
    let normalized_candidate = lexical_normalize(&candidate);
    let rel = normalized_candidate.strip_prefix(&normalized_root).ok()?;
    let file = rel.to_string_lossy().replace('\\', "/");
    if file.is_empty() || file == "." {
        return None;
    }
    Some(file)
}

fn lexical_normalize(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => out.push(prefix.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                let _ = out.pop();
            }
            Component::Normal(part) => out.push(part),
        }
    }
    out
}

pub fn fallback_finding(engine: &str, package: Option<&str>, raw: String) -> Finding {
    Finding {
        fallback: Some(Fallback {
            reason: "unparsed".to_string(),
            raw,
        }),
        ..Finding::new(
            engine,
            package,
            "unknown",
            None,
            "unparsed engine output",
            None,
        )
    }
}

/// Keeps the whole output of a failed engine as one fallback finding, so that
/// sorting findings cannot reorder its lines.
pub fn fallback_findings(engine: &str, package: Option<&str>, raw: &[u8]) -> Vec<Finding> {
    let text = String::from_utf8_lossy(raw);
    if text.trim().is_empty() {
        return Vec::new();
    }
    vec![fallback_finding(engine, package, text.into_owned())]
}

// Variants are in precedence order, so the maximum of several values wins.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Clean,
    Findings,
    Partial,
    Missing,
    Failed,
}

impl State {
    pub fn name(self) -> &'static str {
        ["clean", "findings", "partial", "missing", "failed"][self as usize]
    }

    pub fn parse(name: &str) -> Option<Self> {
        [
            Self::Clean,
            Self::Findings,
            Self::Partial,
            Self::Missing,
            Self::Failed,
        ]
        .into_iter()
        .find(|state| state.name() == name)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Coverage {
    Complete,
    Partial,
    Unknown,
}

impl Coverage {
    pub fn name(self) -> &'static str {
        ["complete", "partial", "unknown"][self as usize]
    }

    pub fn parse(name: &str) -> Option<Self> {
        [Self::Complete, Self::Partial, Self::Unknown]
            .into_iter()
            .find(|coverage| coverage.name() == name)
    }
}

#[derive(Clone, Debug)]
pub struct UnitResult {
    pub package: Option<String>,
    pub state: State,
    pub coverage: Coverage,
    pub engine_exit: Option<i64>,
    pub error: Option<String>,
    pub findings: Vec<Finding>,
}

impl UnitResult {
    fn to_json(&self) -> Value {
        json!({
            "package": self.package,
            "state": self.state.name(),
            "coverage": self.coverage.name(),
            "engine_exit": self.engine_exit,
            "error": self.error
        })
    }
}

pub struct AdapterOutcome {
    pub unit: UnitResult,
    pub exit_code: i32,
    pub text_diagnostic: Option<String>,
    pub text_status: Option<String>,
    pub text_stdout: Vec<u8>,
    pub text_stderr: Vec<u8>,
    pub text_newline_if_missing: bool,
}

pub fn enforce_findings_coverage(unit: &mut UnitResult) {
    if unit.state == State::Findings
        && unit.findings.is_empty()
        && unit.coverage == Coverage::Complete
    {
        unit.coverage = Coverage::Unknown;
    }
}

pub struct ReportData {
    pub engine: String,
    pub scope_packages: Vec<String>,
    pub scope_file: Option<String>,
    pub scope_range: Option<LineRange>,
    pub units: Vec<UnitResult>,
}

impl ReportData {
    pub fn new(
        engine: &str,
        scope_packages: Vec<String>,
        scope_file: Option<String>,
        scope_range: Option<LineRange>,
    ) -> Self {
        Self {
            engine: engine.to_string(),
            scope_packages,
            scope_file,
            scope_range,
            units: Vec::new(),
        }
    }

    pub fn render_json(&self) -> String {
        let mut text = self.to_json().to_string();
        text.push('\n');
        text
    }

    fn to_json(&self) -> Value {
        let state = self.units.iter().map(|unit| unit.state).max();
        let coverage = self.units.iter().map(|unit| unit.coverage).max();
        let mut units: Vec<&UnitResult> = self.units.iter().collect();
        units.sort_by(|left, right| left.package.cmp(&right.package));
        let results: Vec<Value> = units.iter().map(|unit| unit.to_json()).collect();
        let mut findings: Vec<&Finding> = self
            .units
            .iter()
            .flat_map(|unit| unit.findings.iter())
            .collect();
        findings.sort_by(|left, right| finding_key(left).cmp(&finding_key(right)));
        let findings: Vec<Value> = findings.iter().map(|finding| finding.to_json()).collect();
        let range = self
            .scope_range
            .map(|(start, end)| json!({"start": start, "end": end}));
        json!({
            "version": 1,
            "engine": self.engine,
            "state": state.unwrap_or(State::Clean).name(),
            "coverage": coverage.unwrap_or(Coverage::Complete).name(),
            "scope": {
                "packages": self.scope_packages,
                "file": self.scope_file,
                "range": range
            },
            "results": results,
            "findings": findings
        })
    }
}

fn finding_key(finding: &Finding) -> impl Ord + '_ {
    (
        finding.package.as_deref(),
        finding
            .location
            .as_ref()
            .map(|location| location.file.as_str()),
        finding.location.as_ref().and_then(|location| location.line),
        finding
            .location
            .as_ref()
            .and_then(|location| location.column),
        finding.severity.as_str(),
        finding.rule.as_deref(),
        finding.message.as_str(),
        finding
            .fallback
            .as_ref()
            .map(|fallback| fallback.raw.as_str()),
    )
}
