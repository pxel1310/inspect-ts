use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

// A process forked while a script is open for writing inherits that descriptor
// until it execs, and running the script then fails with "Text file busy".
static SCRIPT_LOCK: Mutex<()> = Mutex::new(());

fn script_lock() -> MutexGuard<'static, ()> {
    SCRIPT_LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Scratch {
    path: PathBuf,
}

impl Scratch {
    pub fn new() -> Self {
        for _ in 0..1000 {
            let id = NEXT_SCRATCH.fetch_add(1, Ordering::SeqCst);
            let path = std::env::temp_dir().join(format!(
                "inspect-report-test-{}-{}",
                std::process::id(),
                id
            ));
            match fs::DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Self { path },
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => {
                    panic!(
                        "cannot create scratch directory {}: {error}",
                        path.display()
                    )
                }
            }
        }
        panic!("could not allocate a unique scratch directory");
    }

    pub fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub struct Run {
    pub code: Option<i32>,
    #[allow(dead_code)]
    pub stdout: Vec<u8>,
    pub stderr: String,
}

pub fn write_file(path: &Path, contents: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

pub fn make_package(dir: &Path) {
    write_file(&dir.join("package.json"), "{}\n");
    write_file(&dir.join("tsconfig.json"), "{}\n");
}

pub fn write_script(script: &Path, body: &str) {
    let _lock = script_lock();
    write_file(script, body);
    let mut perms = fs::metadata(script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(script, perms).unwrap();
}

#[allow(dead_code)]
pub fn install_script(target: &Path, package_rel: &str, binary: &str, body: &str) {
    let base = if package_rel.is_empty() {
        target.to_path_buf()
    } else {
        target.join(package_rel)
    };
    write_script(&base.join("node_modules/.bin").join(binary), body);
}

fn snapshot(path: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            let rel = entry
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            if fs::symlink_metadata(&entry).unwrap().is_dir() {
                out.push((format!("{rel}/"), Vec::new()));
                walk(root, &entry, out);
            } else {
                out.push((rel, fs::read(&entry).unwrap()));
            }
        }
    }
    let mut out = Vec::new();
    if path.exists() {
        walk(path, path, &mut out);
    }
    out
}

/// Runs the CLI on `target` and asserts that the target tree is unchanged.
pub fn run_inspect(target: &Path, args: &[&str], envs: [(&str, &str); 3]) -> Run {
    run_inspect_to(target, args, envs, Stdio::piped())
}

/// `run_inspect` with the CLI's stdout sent to `stdout`; `Run::stdout` is empty
/// unless it is a pipe.
pub fn run_inspect_to(target: &Path, args: &[&str], envs: [(&str, &str); 3], stdout: Stdio) -> Run {
    let before = snapshot(target);
    let mut command = Command::new(env!("CARGO_BIN_EXE_inspect"));
    command
        .arg("--target")
        .arg(target)
        .args(args)
        .envs(envs)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(Stdio::piped());
    // Release the lock before waiting so that CLI runs stay parallel.
    let child = {
        let _lock = script_lock();
        command.spawn().unwrap()
    };
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        before,
        snapshot(target),
        "inspect changed the target tree for {args:?}"
    );
    Run {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// Runs the CLI on `target` with arbitrary environment variables and asserts
/// that the target tree is unchanged.
#[allow(dead_code)]
pub fn run_inspect_envs(target: &Path, args: &[&str], envs: &[(&str, &str)]) -> Run {
    run_inspect_envs_cwd(target, None, args, envs)
}

/// Like `run_inspect_envs`, with an explicit working directory for the CLI.
#[allow(dead_code)]
pub fn run_inspect_envs_cwd(
    target: &Path,
    cwd: Option<&Path>,
    args: &[&str],
    envs: &[(&str, &str)],
) -> Run {
    let before = snapshot(target);
    let mut command = Command::new(env!("CARGO_BIN_EXE_inspect"));
    command
        .arg("--target")
        .arg(target)
        .args(args)
        .envs(envs.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    // Release the lock before waiting so that CLI runs stay parallel.
    let child = {
        let _lock = script_lock();
        command.spawn().unwrap()
    };
    let output = child.wait_with_output().unwrap();
    assert_eq!(
        before,
        snapshot(target),
        "inspect changed the target tree for {args:?}"
    );
    Run {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// Runs the CLI in `dir`, without `--target`, and asserts that `dir` is unchanged.
/// `Run::stdout` and `Run::stderr` are empty unless that stream is a pipe.
#[allow(dead_code)]
pub fn run_cli(dir: &Path, args: &[&str], stdout: Stdio, stderr: Stdio) -> Run {
    let before = snapshot(dir);
    let mut command = Command::new(env!("CARGO_BIN_EXE_inspect"));
    command
        .args(args)
        .current_dir(dir)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr);
    let child = {
        let _lock = script_lock();
        command.spawn().unwrap()
    };
    let output = child.wait_with_output().unwrap();
    assert_eq!(before, snapshot(dir), "inspect changed {args:?} inputs");
    Run {
        code: output.status.code(),
        stdout: output.stdout,
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

pub fn parse_document(run: &Run) -> Value {
    assert!(
        !run.stdout.is_empty(),
        "no JSON report (exit {:?}, stderr {:?})",
        run.code,
        run.stderr
    );
    assert!(run.stdout.ends_with(b"\n"), "report must end with newline");
    let mut documents = serde_json::Deserializer::from_slice(&run.stdout).into_iter::<Value>();
    let report = match documents.next() {
        Some(Ok(value)) => value,
        Some(Err(error)) => panic!(
            "invalid report JSON: {error}; exit {:?}; stderr {:?}",
            run.code, run.stderr
        ),
        None => panic!(
            "no JSON report; exit {:?}; stderr {:?}",
            run.code, run.stderr
        ),
    };
    assert!(
        documents.next().is_none(),
        "stdout must contain exactly one JSON document"
    );
    report
}

#[allow(dead_code)]
pub fn location(file: &str, line: Option<u64>, column: Option<u64>, unit: &str) -> Value {
    json!({"file": file, "line": line, "column": column, "column_unit": unit})
}

#[allow(dead_code)]
pub fn result(
    package: Option<&str>,
    state: &str,
    coverage: &str,
    engine_exit: Option<i64>,
    error: Option<&str>,
) -> Value {
    json!({
        "package": package,
        "state": state,
        "coverage": coverage,
        "engine_exit": engine_exit,
        "error": error
    })
}

/// A structured finding, which has no fallback.
pub fn finding(
    engine: &str,
    package: Option<&str>,
    severity: &str,
    rule: Option<&str>,
    message: &str,
    finding_location: Value,
    classification: &str,
) -> Value {
    json!({
        "engine": engine,
        "package": package,
        "severity": severity,
        "rule": rule,
        "message": message,
        "location": finding_location,
        "classification": classification,
        "fallback": null
    })
}

#[allow(dead_code)]
pub fn fallback_finding(engine: &str, package: Option<&str>, raw: &str) -> Value {
    let mut value = finding(
        engine,
        package,
        "unknown",
        None,
        "unparsed engine output",
        Value::Null,
        "unknown",
    );
    value["fallback"] = json!({"reason": "unparsed", "raw": raw});
    value
}

#[allow(dead_code)]
pub fn assert_single_report(
    report: &Value,
    engine: &str,
    state: &str,
    coverage: &str,
    expected_result: Value,
    expected_findings: Vec<Value>,
) {
    assert_eq!(report["version"], json!(1), "{engine}");
    assert_eq!(report["engine"], json!(engine));
    assert_eq!(report["state"], json!(state), "{engine}");
    assert_eq!(report["coverage"], json!(coverage), "{engine}");
    assert_eq!(report["results"], json!([expected_result]), "{engine}");
    assert_eq!(report["findings"], json!(expected_findings), "{engine}");
}

pub mod all;
