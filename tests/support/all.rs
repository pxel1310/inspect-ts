#![allow(dead_code)]

use super::{
    make_package, run_cli, run_inspect, run_inspect_envs, write_file, write_script, Run, Scratch,
};
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub fn sh_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

pub fn log_block(read_stdin: bool) -> String {
    let stdin = if read_stdin {
        "    if [ \"${ALL_LOG_STDIN:-0}\" = 1 ]; then\n      printf 'stdin<<'\n      cat\n      printf '>>\\n'\n    fi\n"
    } else {
        ""
    };
    format!(
        "if [ -n \"${{ALL_LOG:-}}\" ]; then\n  {{\n    printf 'call|bin=%s|cwd=%s|args=' \"$0\" \"$(pwd -P)\"\n    for arg in \"$@\"; do printf '|%s' \"$arg\"; done\n    printf '\\n'\n{stdin}  }} >> \"$ALL_LOG\"\nfi\n"
    )
}

pub fn assert_valid_shell(script: &str, label: &str) {
    let _lock = super::script_lock();
    let mut child = Command::new("sh")
        .arg("-n")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("sh -n must start");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{label} script is not valid shell: {}\n{script}",
        String::from_utf8_lossy(&output.stderr)
    );
}

pub fn run_script(path: &Path, args: &[&str]) -> std::process::Output {
    let _lock = super::script_lock();
    Command::new(path).args(args).output().unwrap()
}

pub fn directory_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".inspect-write-probe-{}", std::process::id()));
    match fs::write(&probe, "probe") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn fixed_script(out: &str, err: &str, code: i32, read_stdin: bool) -> String {
    let script = format!(
        "#!/bin/sh\n{}\nprintf '%s' {}\nprintf '%s' {} >&2\nexit {code}\n",
        log_block(read_stdin),
        sh_quote(out),
        sh_quote(err)
    );
    assert_valid_shell(&script, "fixed");
    script
}

pub fn env_script(read_stdin: bool) -> String {
    let script = format!(
        "#!/bin/sh\n{}\nprintf '%s' \"${{ALL_FAKE_OUT:-}}\"\nprintf '%s' \"${{ALL_FAKE_ERR:-}}\" >&2\nexit \"${{ALL_FAKE_EXIT:-0}}\"\n",
        log_block(read_stdin)
    );
    assert_valid_shell(&script, "env");
    script
}

pub fn fallow_script() -> String {
    let case = r#"case "$1" in
  dupes) if [ -n "${ALL_DUPES_OUT:-}" ]; then printf '%s' "$ALL_DUPES_OUT"; else printf '%s' '{"kind":"dupes","clone_groups":[]}'; fi ;;
  dead-code) if [ -n "${ALL_DEAD_OUT:-}" ]; then printf '%s' "$ALL_DEAD_OUT"; else printf '%s' '{"kind":"dead-code","total_issues":0}'; fi ;;
  health) if [ -n "${ALL_HEALTH_OUT:-}" ]; then printf '%s' "$ALL_HEALTH_OUT"; else printf '%s' '{"kind":"health","findings":[]}'; fi ;;
esac
printf '%s' "${ALL_FAKE_ERR:-}" >&2
exit "${ALL_FAKE_EXIT:-0}"
"#;
    let script = format!("#!/bin/sh\n{}{case}", log_block(false));
    assert_valid_shell(&script, "fallow");
    script
}

pub const HARPER_CLEAN: &str = "[{\"file\":\"<stdin>\",\"lint_count\":0,\"lints\":[]}]\n";
pub const LT_CLEAN: &str = "{\"warnings\":{\"incompleteResults\":false},\"matches\":[]}\n";

#[derive(Debug)]
pub struct Call {
    pub bin: String,
    pub cwd: String,
    pub args: Vec<String>,
}

pub fn read_calls(log: &Path) -> Vec<Call> {
    let text = fs::read_to_string(log).unwrap_or_default();
    text.lines()
        .filter_map(|line| {
            let mut parts = line.strip_prefix("call|")?.split('|');
            let bin = parts.next()?.strip_prefix("bin=")?.to_string();
            let cwd = parts.next()?.strip_prefix("cwd=")?.to_string();
            (parts.next()? == "args=").then(|| Call {
                bin,
                cwd,
                args: parts.map(str::to_string).collect(),
            })
        })
        .collect()
}

pub fn split_args(line: &str) -> Vec<&str> {
    line.split_whitespace().collect()
}

pub fn assert_command(calls: &[Call], bin: &Path, cwd: &Path, line: &str) {
    let args = split_args(line);
    assert_called(calls, bin, cwd, &args);
}

pub fn canonical_text(path: &Path) -> String {
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    path.to_string_lossy().into_owned()
}

pub fn calls_for<'a>(calls: &'a [Call], bin: &Path, cwd: &Path) -> Vec<&'a Call> {
    let bin = canonical_text(bin);
    let cwd = canonical_text(cwd);
    calls
        .iter()
        .filter(|call| canonical_text(Path::new(&call.bin)) == bin && call.cwd == cwd)
        .collect()
}

pub fn assert_called(calls: &[Call], bin: &Path, cwd: &Path, args: &[&str]) {
    let expected: Vec<String> = args.iter().map(|arg| (*arg).to_string()).collect();
    let matching = calls_for(calls, bin, cwd)
        .iter()
        .filter(|c| c.args == expected)
        .count();
    assert_eq!(
        matching, 1,
        "expected one call {bin:?} in {cwd:?} with {expected:?}; calls: {calls:?}"
    );
}

pub fn state_entries(root: &Path) -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        entries.sort();
        for entry in entries {
            if fs::symlink_metadata(&entry).unwrap().is_dir() {
                walk(&entry, out);
            } else {
                out.push(entry);
            }
        }
    }
    let mut out = Vec::new();
    if root.exists() {
        walk(root, &mut out);
    }
    out
}

pub fn baseline_file(state: &Path) -> PathBuf {
    let mut files = state_entries(state);
    assert_eq!(
        files.len(),
        1,
        "expected one baseline file under {}: {files:?}",
        state.display()
    );
    files.pop().unwrap()
}

pub fn single_engine_report(engine: &str, out: &str, err: &str, exit: i32) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let binary = match engine {
        "vp-lint" => "vp",
        name if name.starts_with("fallow") => "fallow",
        name => name,
    };
    write_script(
        &target.join("node_modules/.bin").join(binary),
        &env_script(false),
    );
    let exit_text = exit.to_string();
    let run = run_inspect(
        &target,
        &["--engine", engine, "--format", "json"],
        [
            ("ALL_FAKE_OUT", out),
            ("ALL_FAKE_ERR", err),
            ("ALL_FAKE_EXIT", &exit_text),
        ],
    );
    assert_ne!(run.code, Some(2), "fixture report failed: {}", run.stderr);
    run.stdout
}

pub fn missing_report(engine: &str) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let run = run_inspect_envs(
        &target,
        &split_args(&format!("--engine {engine} --format json")),
        &[],
    );
    assert_eq!(run.code, Some(3), "fixture missing report: {}", run.stderr);
    run.stdout
}

pub fn as_report(value: &Value) -> Vec<u8> {
    format!("{value}\n").into_bytes()
}

pub fn finding_envs(raw: &str) -> [(&str, &str); 3] {
    [
        ("ALL_FAKE_OUT", raw),
        ("ALL_FAKE_ERR", ""),
        ("ALL_FAKE_EXIT", "2"),
    ]
}

pub fn baseline_fixture(script: &str) -> (Scratch, PathBuf, PathBuf) {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(&target.join("node_modules/.bin/tsc"), script);
    let state = scratch.join("state");
    fs::create_dir_all(&state).unwrap();
    (scratch, target, state)
}

pub fn run_state(
    target: &Path,
    state: &Path,
    save: bool,
    format: &str,
    envs: &[(&str, &str)],
) -> Run {
    let mut args = vec!["--all", "--state", state.to_str().unwrap()];
    if save {
        args.push("--save-baseline");
    }
    if !format.is_empty() {
        args.extend(["--format", format]);
    }
    run_inspect_envs(target, &args, envs)
}

pub fn cli(dir: &Path, args: &[&str]) -> Run {
    run_cli(dir, args, Stdio::piped(), Stdio::piped())
}

pub fn assert_run(run: &Run, code: i32) {
    assert_eq!(run.code, Some(code), "stderr: {:?}", run.stderr);
    assert_eq!(run.stderr, "", "stderr: {:?}", run.stderr);
}

pub fn assert_empty_stdout(run: &Run) {
    assert!(
        run.stdout.is_empty(),
        "{:?}",
        String::from_utf8_lossy(&run.stdout)
    );
}

pub fn text_of(run: &Run) -> String {
    String::from_utf8(run.stdout.clone()).unwrap()
}

pub fn mode(path: &Path) -> u32 {
    fs::symlink_metadata(path).unwrap().permissions().mode() & 0o777
}

pub fn saved_baseline(raw: &str) -> (Scratch, PathBuf, PathBuf, PathBuf) {
    let (scratch, target, state) = baseline_fixture(&env_script(false));
    let env = finding_envs(raw);
    let save = run_state(&target, &state, true, "json", &env);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    (scratch, target, state, file)
}

pub fn merge_with_baseline(inputs: &[Vec<u8>], baseline: &[u8], format: &str) -> Run {
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let names: Vec<String> = (0..inputs.len()).map(|i| format!("{i}.json")).collect();
    for (name, bytes) in names.iter().zip(inputs) {
        write_file(&dir.join(name), bytes);
    }
    write_file(&dir.join("baseline.json"), baseline);
    let mut plain = vec!["--merge".to_string()];
    plain.extend(names.iter().cloned());
    plain.extend(["--format".to_string(), "json".to_string()]);
    let refs: Vec<&str> = plain.iter().map(String::as_str).collect();
    let preflight = cli(&dir, &refs);
    assert_ne!(
        preflight.code,
        Some(2),
        "fixture input rejected: {:?}",
        preflight.stderr
    );
    let base = cli(&dir, &["--merge", "baseline.json", "--format", "json"]);
    assert_ne!(
        base.code,
        Some(2),
        "fixture baseline rejected: {:?}",
        base.stderr
    );
    let mut args = vec!["--merge".to_string()];
    args.extend(names);
    args.extend([
        "--baseline".to_string(),
        "baseline.json".to_string(),
        "--format".to_string(),
        format.to_string(),
    ]);
    let refs: Vec<&str> = args.iter().map(String::as_str).collect();
    cli(&dir, &refs)
}
