//! `--all`: runs every applicable engine and merges their reports in memory.

use std::collections::{HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};

use crate::cli::output::{emit_json_stderr, warn};
use crate::engines::language::{self, RunMode};
use crate::engines::{
    failed_package_outcome, missing_language_outcome, missing_package_outcome, resolve_engine,
    run_package_engine, Engine, Resolution,
};
use crate::report::merge::{self, BaselineData, Extras};
use crate::report::{AdapterOutcome, Coverage, ReportData, State, UnitResult};
use crate::workspace::{self, Package};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

pub struct Options {
    pub tools: Option<OsString>,
    pub state: Option<OsString>,
    pub save_baseline: bool,
    pub files: Vec<OsString>,
    pub languages: Vec<OsString>,
    pub json_format: bool,
}

struct Doc {
    display: String,
    language: String,
}

struct StatePaths {
    typed: PathBuf,
    actual: PathBuf,
}

struct BaselinePaths {
    actual_dir: PathBuf,
    actual_file: PathBuf,
    typed_file: PathBuf,
}

struct NotRunEntry {
    engine: String,
    package: Option<String>,
    file: Option<String>,
    reason: String,
}

impl NotRunEntry {
    fn to_json(&self) -> Value {
        json!({
            "engine": &self.engine,
            "package": &self.package,
            "file": &self.file,
            "reason": &self.reason
        })
    }
}

/// Runs `--all` and returns the exit code. An `Err` is a usage or input error.
pub(crate) fn run(root: &Path, options: Options, engines: &[&str]) -> Result<i32, String> {
    let tools = validate_tools(options.tools.as_ref())?;
    let state = validate_state(options.state.as_ref(), root)?;
    if options.save_baseline && state.is_none() {
        return Err("--save-baseline requires --state <DIR>".to_string());
    }
    let docs = validate_docs(root, &options.files, &options.languages)?;
    let baseline = match &state {
        Some(state) => {
            let paths = baseline_paths(state, root);
            let existing = load_stored_baseline(
                &paths.actual_dir,
                &paths.actual_file,
                &paths.typed_file,
                engines,
            )?;
            Some((paths, existing))
        }
        None => None,
    };
    let packages = workspace::discover(root)?;
    let manifests = workspace::load_all_manifests(root, &packages)?;
    let mut reports = Vec::new();
    let mut not_run = Vec::new();
    run_package_engines(
        Engine::Tsc,
        root,
        &packages,
        |package| resolve_engine(root, &package.dir, "tsc"),
        |_package| true,
        &mut reports,
        &mut not_run,
    );
    for (engine, dependency) in [
        (Engine::Eslint, "eslint"),
        (Engine::VpLint, "vite-plus"),
        (Engine::VpFmt, "vite-plus"),
    ] {
        run_package_engines(
            engine,
            root,
            &packages,
            |package| resolve_engine(root, &package.dir, engine.binary()),
            |package| manifests.declares(root, &package.dir, dependency),
            &mut reports,
            &mut not_run,
        );
    }
    let tools_fallow = tools.as_deref().and_then(|dir| {
        let path = dir.join("fallow");
        fs::metadata(&path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|_| path)
    });
    for engine in [
        Engine::FallowDupes,
        Engine::FallowDeadCode,
        Engine::FallowComplexity,
    ] {
        run_package_engines(
            engine,
            root,
            &packages,
            |package| match &tools_fallow {
                Some(path) => Resolution::Found(path.clone()),
                None => resolve_engine(root, &package.dir, "fallow"),
            },
            |_package| false,
            &mut reports,
            &mut not_run,
        );
    }
    for engine in ["typos", "harper", "languagetool"] {
        run_language(
            engine,
            root,
            &docs,
            tools.as_deref(),
            &mut reports,
            &mut not_run,
        )?;
    }
    not_run.sort_by(|left, right| {
        (
            left.engine.as_str(),
            &left.package,
            &left.file,
            &left.reason,
        )
            .cmp(&(
                right.engine.as_str(),
                &right.package,
                &right.file,
                &right.reason,
            ))
    });
    let not_run_values: Vec<Value> = not_run.iter().map(NotRunEntry::to_json).collect();
    let total_report_bytes = reports.iter().fold(0u64, |total, report| {
        total.saturating_add(report.len() as u64)
    });
    if total_report_bytes > merge::MAX_REPORT_BYTES {
        warn(&format!(
            "reports exceed {} MiB in total",
            merge::MAX_REPORT_MIB
        ));
        return Ok(4);
    }
    let mut saved_path: Option<String> = None;
    let mut baseline_null = false;
    let (memory, exit_code) = match baseline {
        Some((paths, existing)) => {
            if options.save_baseline {
                let memory = merge::merge_in_memory(reports, None, engines)?;
                match memory.state() {
                    State::Failed => {
                        warn("baseline not saved: failed results");
                        (memory, 4)
                    }
                    State::Missing => {
                        warn("baseline not saved: missing results");
                        (memory, 3)
                    }
                    State::Clean | State::Findings | State::Partial => {
                        let stored = memory.plain_json();
                        let write_failed = if stored.len() as u64 > merge::MAX_REPORT_BYTES {
                            warn(&format!(
                                "cannot write baseline '{}': larger than {} MiB",
                                paths.typed_file.display(),
                                merge::MAX_REPORT_MIB
                            ));
                            true
                        } else if let Err(error) = write_baseline_atomic(
                            &paths.actual_dir,
                            &paths.actual_file,
                            stored.as_bytes(),
                        ) {
                            warn(&format!(
                                "cannot write baseline '{}': {error}",
                                paths.typed_file.display()
                            ));
                            true
                        } else {
                            false
                        };
                        if write_failed {
                            (memory, 4)
                        } else {
                            saved_path = Some(paths.typed_file.to_string_lossy().into_owned());
                            let code = if memory.coverage() == Coverage::Complete {
                                0
                            } else {
                                1
                            };
                            (memory, code)
                        }
                    }
                }
            } else if let Some(baseline_data) = existing {
                let memory = merge::merge_in_memory(reports, Some(baseline_data), engines)?;
                let code = memory.exit_code();
                (memory, code)
            } else {
                baseline_null = true;
                let memory = merge::merge_in_memory(reports, None, engines)?;
                let code = memory.exit_code();
                (memory, code)
            }
        }
        None => {
            let memory = merge::merge_in_memory(reports, None, engines)?;
            let code = memory.exit_code();
            (memory, code)
        }
    };
    let extras = Extras {
        not_run: Some(&not_run_values),
        baseline_null,
        baseline_saved_path: saved_path.as_deref(),
    };
    let output = if options.json_format {
        memory.render_json(&extras)
    } else {
        memory.render_text(&extras)
    };
    let result = merge::emit_output(&output, options.json_format, exit_code);
    if result == 4 {
        if let Some(path) = &saved_path {
            warn(&format!("baseline saved: '{path}'"));
        }
    }
    Ok(result)
}

fn validate_tools(raw: Option<&OsString>) -> Result<Option<PathBuf>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let path = PathBuf::from(raw);
    if !path.is_absolute() {
        return Err(format!(
            "--tools requires an absolute path: '{}'",
            path.display()
        ));
    }
    match fs::metadata(&path) {
        Ok(metadata) => {
            if !metadata.is_dir() {
                return Err(format!("--tools is not a directory: '{}'", path.display()));
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(format!("--tools not found: '{}'", path.display()));
        }
        Err(error) => {
            return Err(format!(
                "cannot access --tools '{}': {error}",
                path.display()
            ));
        }
    }
    for entry in [
        "fallow",
        "typos",
        "harper-cli",
        "languagetool/languagetool-commandline.jar",
    ] {
        let candidate = path.join(entry);
        match fs::metadata(&candidate) {
            Ok(metadata) => {
                if !metadata.is_file() {
                    return Err(format!(
                        "--tools entry is not a file: '{}'",
                        candidate.display()
                    ));
                }
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => {
                return Err(format!(
                    "cannot access --tools entry '{}': {error}",
                    candidate.display()
                ));
            }
        }
    }
    Ok(Some(path))
}

fn validate_state(raw: Option<&OsString>, root: &Path) -> Result<Option<StatePaths>, String> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    let typed = PathBuf::from(raw);
    if !typed.is_absolute() {
        return Err(format!(
            "--state requires an absolute path: '{}'",
            typed.display()
        ));
    }
    if typed
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        return Err(format!(
            "--state must not contain '..': '{}'",
            typed.display()
        ));
    }
    match resolve_state_path(&typed, root) {
        Ok(actual) => Ok(Some(StatePaths { typed, actual })),
        Err(StatePathError::InsideTarget) => Err(format!(
            "--state must be outside the target: '{}'",
            typed.display()
        )),
        Err(StatePathError::NotDirectory) => {
            Err(format!("--state is not a directory: '{}'", typed.display()))
        }
    }
}

enum StatePathError {
    InsideTarget,
    NotDirectory,
}

#[derive(Clone)]
enum PathStep {
    Normal(OsString),
    Parent,
}

fn path_steps(path: &Path) -> Vec<PathStep> {
    use std::path::Component;
    path.components()
        .filter_map(|component| match component {
            Component::Normal(name) => Some(PathStep::Normal(name.to_os_string())),
            Component::ParentDir => Some(PathStep::Parent),
            _ => None,
        })
        .collect()
}

fn resolve_state_path(typed: &Path, root: &Path) -> Result<PathBuf, StatePathError> {
    let mut work: VecDeque<(PathStep, bool)> = path_steps(typed)
        .into_iter()
        .map(|step| (step, false))
        .collect();
    let mut current = PathBuf::from("/");
    let mut symlinks = 0usize;
    while let Some((step, from_symlink)) = work.pop_front() {
        match step {
            PathStep::Parent => {
                current.pop();
            }
            PathStep::Normal(name) => {
                let candidate = current.join(&name);
                match fs::symlink_metadata(&candidate) {
                    Ok(metadata) if metadata.file_type().is_symlink() => {
                        symlinks += 1;
                        if symlinks > 40 {
                            return Err(StatePathError::NotDirectory);
                        }
                        let target =
                            fs::read_link(&candidate).map_err(|_| StatePathError::NotDirectory)?;
                        if target.is_absolute() {
                            current = PathBuf::from("/");
                        }
                        for step in path_steps(&target).into_iter().rev() {
                            work.push_front((step, true));
                        }
                    }
                    Ok(metadata) if metadata.is_dir() => {
                        current = candidate;
                    }
                    Ok(_) => return Err(StatePathError::NotDirectory),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {
                        current.push(name);
                        if from_symlink {
                            return Err(if current.starts_with(root) {
                                StatePathError::InsideTarget
                            } else {
                                StatePathError::NotDirectory
                            });
                        }
                        for (step, _) in work {
                            match step {
                                PathStep::Normal(name) => current.push(name),
                                PathStep::Parent => return Err(StatePathError::NotDirectory),
                            }
                        }
                        if current.starts_with(root) {
                            return Err(StatePathError::InsideTarget);
                        }
                        return Ok(current);
                    }
                    Err(_) => return Err(StatePathError::NotDirectory),
                }
            }
        }
    }
    if current.starts_with(root) {
        return Err(StatePathError::InsideTarget);
    }
    Ok(current)
}

fn validate_docs(
    root: &Path,
    files: &[OsString],
    languages: &[OsString],
) -> Result<Vec<Doc>, String> {
    if files.len() > languages.len() {
        return Err("--all requires --language <en|es> for each --file".to_string());
    }
    if languages.len() > files.len() {
        return Err("--all requires --file <REL> for each --language".to_string());
    }
    let mut parsed_languages = Vec::new();
    for raw in languages {
        let value = match raw.to_str() {
            Some(value) => value,
            None => {
                return Err(format!(
                    "invalid --language '{}' (expected en or es)",
                    raw.to_string_lossy()
                ))
            }
        };
        if value != "en" && value != "es" {
            return Err(format!("invalid --language '{value}' (expected en or es)"));
        }
        parsed_languages.push(value.to_string());
    }
    let mut docs = Vec::new();
    let mut seen = HashSet::new();
    for (raw, language) in files.iter().zip(parsed_languages) {
        let (display, resolved) = language::resolve_file(root, raw)?;
        let extension = resolved
            .extension()
            .and_then(OsStr::to_str)
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        if matches!(
            extension.as_str(),
            "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs"
        ) {
            return Err(format!("--all does not accept code file: '{display}'"));
        }
        if !matches!(extension.as_str(), "md" | "markdown" | "txt") {
            return Err(format!(
                "--all requires a Markdown/text document: '{display}'"
            ));
        }
        if !seen.insert(display.clone()) {
            return Err(format!("--file may be named only once: '{display}'"));
        }
        language::read_document(&display, &resolved)?;
        docs.push(Doc { display, language });
    }
    Ok(docs)
}

fn record(outcome: AdapterOutcome, units: &mut Vec<UnitResult>) {
    emit_json_stderr(&outcome);
    units.push(outcome.unit);
}

fn run_package_engines(
    engine: Engine,
    root: &Path,
    packages: &[Package],
    mut resolve: impl FnMut(&Package) -> Resolution,
    mut missing_result: impl FnMut(&Package) -> bool,
    reports: &mut Vec<Vec<u8>>,
    not_run: &mut Vec<NotRunEntry>,
) {
    let mut units = Vec::new();
    let mut included = Vec::new();
    for package in packages {
        match resolve(package) {
            Resolution::Found(binary) => {
                let outcome = run_package_engine(root, package, engine, &binary);
                record(outcome, &mut units);
                included.push(package.rel.clone());
            }
            Resolution::Invalid(reason) => {
                let outcome = failed_package_outcome(&package.rel, engine, &reason);
                record(outcome, &mut units);
                included.push(package.rel.clone());
            }
            Resolution::Missing if missing_result(package) => {
                let outcome = missing_package_outcome(&package.rel, engine.binary());
                record(outcome, &mut units);
                included.push(package.rel.clone());
            }
            Resolution::Missing => not_run.push(NotRunEntry {
                engine: engine.name().to_string(),
                package: Some(package.rel.clone()),
                file: None,
                reason: "binary not found".to_string(),
            }),
        }
    }
    if !units.is_empty() {
        let mut report = ReportData::new(engine.name(), included, None, None);
        report.units = units;
        reports.push(report.render_json().into_bytes());
    }
}

struct LanguageTool {
    tool: PathBuf,
    jar: Option<PathBuf>,
}

fn resolve_language_tool(
    engine: &str,
    root: &Path,
    tools: Option<&Path>,
) -> Result<LanguageTool, String> {
    match engine {
        "typos" | "harper" => {
            let Some(dir) = tools else {
                return Err("no --tools directory".to_string());
            };
            let name = if engine == "typos" {
                "typos"
            } else {
                "harper-cli"
            };
            let candidate = dir.join(name);
            if fs::metadata(&candidate).is_ok_and(|metadata| metadata.is_file()) {
                Ok(LanguageTool {
                    tool: candidate,
                    jar: None,
                })
            } else {
                Err("binary not found".to_string())
            }
        }
        "languagetool" => {
            let Some(dir) = tools else {
                return Err("no --tools directory".to_string());
            };
            let jar = dir
                .join("languagetool")
                .join("languagetool-commandline.jar");
            if !fs::metadata(&jar).is_ok_and(|metadata| metadata.is_file()) {
                return Err("binary not found".to_string());
            }
            let tool = resolve_java(root)?;
            Ok(LanguageTool {
                tool,
                jar: Some(jar),
            })
        }
        _ => unreachable!(),
    }
}

enum JavaCheck {
    Usable,
    Unusable,
    InsideTarget,
}

fn check_java(root: &Path, candidate: &Path) -> JavaCheck {
    let Ok(metadata) = fs::metadata(candidate) else {
        return JavaCheck::Unusable;
    };
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return JavaCheck::Unusable;
    }
    let Ok(resolved) = fs::canonicalize(candidate) else {
        return JavaCheck::Unusable;
    };
    if resolved.starts_with(root) {
        return JavaCheck::InsideTarget;
    }
    JavaCheck::Usable
}

fn resolve_java(root: &Path) -> Result<PathBuf, String> {
    match std::env::var_os("JAVA_HOME").filter(|value| !value.is_empty()) {
        Some(home) => {
            let typed = PathBuf::from(home).join("bin/java");
            let candidate = if typed.is_absolute() {
                typed.clone()
            } else {
                match std::env::current_dir() {
                    Ok(cwd) => cwd.join(&typed),
                    Err(_) => {
                        return Err(format!(
                            "JAVA_HOME has no usable java: '{}'",
                            typed.display()
                        ))
                    }
                }
            };
            match check_java(root, &candidate) {
                JavaCheck::Usable => Ok(candidate),
                JavaCheck::Unusable => Err(format!(
                    "JAVA_HOME has no usable java: '{}'",
                    typed.display()
                )),
                JavaCheck::InsideTarget => Err(format!(
                    "JAVA_HOME must be outside the target: '{}'",
                    typed.display()
                )),
            }
        }
        None => {
            let path = std::env::var_os("PATH").ok_or_else(|| "java not found".to_string())?;
            for entry in std::env::split_paths(&path) {
                if !entry.is_absolute() {
                    continue;
                }
                let candidate = entry.join("java");
                if matches!(check_java(root, &candidate), JavaCheck::Usable) {
                    return Ok(candidate);
                }
            }
            Err("java not found".to_string())
        }
    }
}

fn run_language(
    engine: &str,
    root: &Path,
    docs: &[Doc],
    tools: Option<&Path>,
    reports: &mut Vec<Vec<u8>>,
    not_run: &mut Vec<NotRunEntry>,
) -> Result<(), String> {
    let matching: Vec<&Doc> = docs
        .iter()
        .filter(|doc| match engine {
            "typos" => true,
            "harper" => doc.language == "en",
            "languagetool" => doc.language == "es",
            _ => false,
        })
        .collect();
    if matching.is_empty() {
        not_run.push(NotRunEntry {
            engine: engine.to_string(),
            package: None,
            file: None,
            reason: "no document selected".to_string(),
        });
        return Ok(());
    }
    let tool = match resolve_language_tool(engine, root, tools) {
        Ok(tool) => tool,
        Err(reason) => {
            for doc in &matching {
                let outcome = missing_language_outcome(&doc.display, &reason);
                emit_json_stderr(&outcome);
                let mut report =
                    ReportData::new(engine, Vec::new(), Some(doc.display.clone()), None);
                report.units.push(outcome.unit);
                reports.push(report.render_json().into_bytes());
            }
            return Ok(());
        }
    };
    for doc in matching {
        let options = language::Options {
            file: Some(OsString::from(&doc.display)),
            range: None,
            tool: Some(tool.tool.clone().into_os_string()),
            jar: tool.jar.as_ref().map(|path| path.clone().into_os_string()),
            language: (engine == "languagetool").then(|| OsString::from("es")),
        };
        let running = language::run(root, engine, options, RunMode::All)?;
        emit_json_stderr(&running.outcome);
        let mut report = ReportData::new(engine, Vec::new(), Some(doc.display.clone()), None);
        report.units.push(running.outcome.unit);
        reports.push(report.render_json().into_bytes());
    }
    Ok(())
}

fn baseline_paths(state: &StatePaths, root: &Path) -> BaselinePaths {
    let dir_name = baseline_dir_name(root);
    let actual_dir = state.actual.join(&dir_name);
    let typed_dir = state.typed.join(&dir_name);
    BaselinePaths {
        actual_file: actual_dir.join("baseline.json"),
        typed_file: typed_dir.join("baseline.json"),
        actual_dir,
    }
}

fn baseline_dir_name(root: &Path) -> String {
    let basename = root.file_name().and_then(OsStr::to_str).unwrap_or("target");
    let readable: String = basename
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        .take(24)
        .collect();
    let readable = if readable.is_empty() {
        "target".to_string()
    } else {
        readable
    };
    let hash = fnv1a_128(root.as_os_str().as_bytes());
    // The readable prefix helps an operator identify the target; the canonical
    // path hash keeps targets with the same last name in separate private directories.
    format!("{readable}-{hash:032x}")
}

fn fnv1a_128(bytes: &[u8]) -> u128 {
    let mut hash: u128 = 0x6c62272e07bb014262b821756295c58d;
    for byte in bytes {
        hash ^= u128::from(*byte);
        hash = hash.wrapping_mul(0x0000000001000000000000000000013b);
    }
    hash
}

fn load_stored_baseline(
    actual_dir: &Path,
    actual_file: &Path,
    typed_file: &Path,
    engines: &[&str],
) -> Result<Option<BaselineData>, String> {
    match fs::symlink_metadata(actual_dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "stored baseline '{}' is not valid: {error}",
                typed_file.display()
            ))
        }
        Ok(metadata) if !metadata.is_dir() => {
            return Err(format!(
                "stored baseline '{}' is not a regular file",
                typed_file.display()
            ))
        }
        Ok(_) => {}
    }
    match fs::symlink_metadata(actual_file) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!(
            "stored baseline '{}' is not valid: {error}",
            typed_file.display()
        )),
        Ok(metadata) if !metadata.is_file() => Err(format!(
            "stored baseline '{}' is not a regular file",
            typed_file.display()
        )),
        Ok(metadata) => {
            let too_large = || {
                format!(
                    "stored baseline '{}' is not valid: larger than {} MiB",
                    typed_file.display(),
                    merge::MAX_REPORT_MIB
                )
            };
            if metadata.len() > merge::MAX_REPORT_BYTES {
                return Err(too_large());
            }
            let mut bytes = Vec::new();
            fs::File::open(actual_file)
                .map_err(|error| {
                    format!(
                        "stored baseline '{}' is not valid: {error}",
                        typed_file.display()
                    )
                })?
                .take(merge::MAX_REPORT_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| {
                    format!(
                        "stored baseline '{}' is not valid: {error}",
                        typed_file.display()
                    )
                })?;
            if bytes.len() as u64 > merge::MAX_REPORT_BYTES {
                return Err(too_large());
            }
            let label = typed_file.to_string_lossy().into_owned();
            let data = merge::parse_baseline(&bytes, &label, engines).map_err(|reason| {
                format!(
                    "stored baseline '{}' is not valid: {reason}",
                    typed_file.display()
                )
            })?;
            Ok(Some(data))
        }
    }
}

fn ensure_private_dirs(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => {
            if metadata.is_dir() {
                return Ok(());
            }
            return Err(io::Error::other("not a directory"));
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            ensure_private_dirs(parent)?;
        }
    }
    let created = match fs::DirBuilder::new().mode(0o700).create(path) {
        Ok(()) => true,
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => false,
        Err(error) => return Err(error),
    };
    if created {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
        Ok(())
    } else {
        let metadata = fs::symlink_metadata(path)?;
        if metadata.is_dir() {
            Ok(())
        } else {
            Err(io::Error::other("not a directory"))
        }
    }
}

fn write_baseline_atomic(private_dir: &Path, target: &Path, bytes: &[u8]) -> io::Result<()> {
    ensure_private_dirs(private_dir)?;
    let pid = std::process::id();
    let (mut file, temp) = loop {
        let counter = NEXT_TEMP.fetch_add(1, Ordering::SeqCst);
        let path = private_dir.join(format!(".baseline-{pid}-{counter}.tmp"));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(file) => break (file, path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    };
    let write_result = (|| -> io::Result<()> {
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    drop(file);
    if let Err(error) = write_result {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    if let Err(error) = fs::rename(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    // The rename already replaced the baseline, so a failed directory sync cannot undo it.
    let _ = fs::File::open(private_dir).and_then(|dir| dir.sync_all());
    Ok(())
}
