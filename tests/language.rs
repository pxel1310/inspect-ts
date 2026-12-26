#![cfg(unix)]

use serde_json::json;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);

struct Scratch {
    path: PathBuf,
}

impl Scratch {
    fn new() -> Self {
        let id = NEXT_SCRATCH.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "inspect-language-test-{}-{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn join(&self, rel: impl AsRef<Path>) -> PathBuf {
        self.path.join(rel)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    args: Vec<String>,
    cwd: String,
    stdin: Vec<u8>,
}

fn write_file(path: &Path, contents: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

fn write_script(path: &Path, body: &str) {
    write_file(path, body);
    let mut perms = fs::metadata(path).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).unwrap();
}

fn write_fake_tool(path: &Path) {
    write_script(
        path,
        "#!/bin/sh\n\
         {\n\
           printf 'cwd=%s\\n' \"$(pwd -P)\"\n\
           for arg in \"$@\"; do printf 'arg=%s\\n' \"$arg\"; done\n\
         } >> \"$LANG_TEST_LOG\"\n\
         cat > \"$LANG_TEST_STDIN\"\n\
         if [ \"${LANG_FAKE_RAW_FF:-}\" = 1 ]; then\n\
           printf '\\377'\n\
         else\n\
           printf '%s' \"${LANG_FAKE_STDOUT:-}\"\n\
         fi\n\
         printf '%s' \"${LANG_FAKE_STDERR:-}\" >&2\n\
         exit \"${LANG_FAKE_EXIT:-0}\"\n",
    );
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
            let metadata = fs::symlink_metadata(&entry).unwrap();
            if metadata.file_type().is_symlink() {
                let target = fs::read_link(&entry).unwrap();
                out.push((rel, target.as_os_str().as_bytes().to_vec()));
            } else if metadata.is_dir() {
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

fn parse_log(log: &str) -> (String, Vec<String>) {
    let mut cwd = String::new();
    let mut args = Vec::new();
    for line in log.lines() {
        if let Some(value) = line.strip_prefix("cwd=") {
            cwd = value.to_string();
        } else if let Some(value) = line.strip_prefix("arg=") {
            args.push(value.to_string());
        }
    }
    (cwd, args)
}

fn run_language(
    scratch: &Scratch,
    target: &Path,
    extra_args: &[&OsStr],
    fake_stdout: &str,
    fake_stderr: &str,
    fake_exit: i32,
) -> Run {
    let log = scratch.join("tool.log");
    let stdin = scratch.join("tool.stdin");
    let _ = fs::remove_file(&log);
    let _ = fs::remove_file(&stdin);
    let before = snapshot(target);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_inspect"));
    cmd.arg("--target").arg(target);
    for arg in extra_args {
        cmd.arg(arg);
    }
    cmd.env("LANG_TEST_LOG", &log)
        .env("LANG_TEST_STDIN", &stdin)
        .env("LANG_FAKE_STDOUT", fake_stdout)
        .env("LANG_FAKE_STDERR", fake_stderr)
        .env("LANG_FAKE_EXIT", fake_exit.to_string());
    let output = cmd.output().unwrap();
    let after = snapshot(target);
    assert_eq!(before, after, "language engine changed the target tree");
    let log_text = fs::read_to_string(&log).unwrap_or_default();
    let (cwd, args) = parse_log(&log_text);
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        args,
        cwd,
        stdin: fs::read(&stdin).unwrap_or_default(),
    }
}

fn run_args(
    scratch: &Scratch,
    target: &Path,
    args: &[&str],
    fake_stdout: &str,
    fake_stderr: &str,
    fake_exit: i32,
) -> Run {
    let args: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    run_language(scratch, target, &args, fake_stdout, fake_stderr, fake_exit)
}

fn json_line(value: &serde_json::Value) -> String {
    format!("{}\n", serde_json::to_string(value).unwrap())
}

fn utf16_slice(text: &str, offset: usize, length: usize) -> String {
    let units: Vec<u16> = text.encode_utf16().collect();
    String::from_utf16(&units[offset..offset + length]).unwrap()
}

#[test]
fn help_and_readme_cover_language_adapters() {
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let help = String::from_utf8(output.stdout).unwrap();
    for needle in [
        "--engine <tsc|tsrs|eslint|vp-lint|vp-fmt|fallow-dupes|fallow-dead-code|fallow-complexity|typos|harper|languagetool>",
        "--file <REL>",
        "--range <START:END>",
        "--jar <PATH>",
        "--language <CODE>",
        "Typos runs --isolated --format json - over stdin",
        "Harper runs lint --quiet --format json",
        "LanguageTool runs explicit Java with -jar <JAR> -l <CODE> --json -",
        "TypeScript/JavaScript sources require --range",
    ] {
        assert!(help.contains(needle), "help is missing: {needle}");
    }
    let readme = include_str!("../README.md");
    for needle in [
        "Language prose engines",
        "--engine typos",
        "--engine harper",
        "--engine languagetool",
        "--file <REL>",
        "--range <START:END>",
        "--jar <PATH>",
        "--language <CODE>",
        ".md",
        ".markdown",
        ".txt",
        "UTF-8",
        "UTF-16",
        "byte offset",
        "incompleteResults",
        "`0`",
        "`1`",
        "`2`",
        "`4`",
        "never searches `PATH`",
        "downloads",
    ] {
        assert!(readme.contains(needle), "README is missing: {needle}");
    }
}

#[test]
fn typos_rebases_ts_range_and_keeps_offsets_without_scanning_code() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    let source = target.join("src/a.ts");
    write_file(
        &source,
        "const first = \"recieve\";\n// recieve here\nconst last = \"ok\";\n",
    );
    let tool = scratch.join("tools/typos");
    write_fake_tool(&tool);
    let stdout = "{\"type\":\"typo\",\"path\":\"-\",\"line_num\":1,\"byte_offset\":3,\"typo\":\"recieve\",\"corrections\":[\"receive\"]}\n{\"type\":\"typo\",\"path\":\"-\",\"line_num\":1,\"byte_offset\":11,\"typo\":\"here\",\"corrections\":[\"her\"]}\n";
    let run = run_language(
        &scratch,
        &target,
        &[
            OsStr::new("--engine"),
            OsStr::new("typos"),
            OsStr::new("--file"),
            OsStr::new("src/a.ts"),
            OsStr::new("--range"),
            OsStr::new("2:2"),
            OsStr::new("--tool"),
            tool.as_os_str(),
        ],
        stdout,
        "info\n",
        2,
    );
    assert_eq!(run.code, Some(1));
    let expected = format!(
        "src/a.ts [typos]: findings (exit 2)\n{}{}",
        json_line(&json!({
            "type": "typo", "path": "src/a.ts", "line_num": 2, "byte_offset": 3,
            "typo": "recieve", "corrections": ["receive"]
        })),
        json_line(&json!({
            "type": "typo", "path": "src/a.ts", "line_num": 2, "byte_offset": 11,
            "typo": "here", "corrections": ["her"]
        }))
    );
    assert_eq!(run.stdout, expected);
    assert_eq!(run.stderr, "info\n");
    assert_eq!(
        run.args,
        ["--isolated", "--format", "json", "-"],
        "Typos must receive fixed args and stdin only"
    );
    assert_eq!(run.cwd, "/");
    assert_eq!(run.stdin, b"// recieve here\n");
}

#[test]
fn typos_clean_docs_and_failures_are_distinct() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/note.md"), "A recieve here.\n");
    let tool = scratch.join("tools/typos");
    write_fake_tool(&tool);
    let tool_arg = tool.as_os_str();
    let base: Vec<&OsStr> = vec![
        OsStr::new("--engine"),
        OsStr::new("typos"),
        OsStr::new("--file"),
        OsStr::new("docs/note.md"),
        OsStr::new("--tool"),
        tool_arg,
    ];

    let clean = run_language(&scratch, &target, &base, "", "note\n", 0);
    assert_eq!(clean.code, Some(0));
    assert_eq!(clean.stdout, "docs/note.md [typos]: clean\n");
    assert_eq!(clean.stderr, "note\n");
    assert_eq!(clean.stdin, b"A recieve here.\n");
    assert_eq!(clean.args, ["--isolated", "--format", "json", "-"]);

    let invalid = run_language(&scratch, &target, &base, "not json\n", "raw-stderr\n", 2);
    assert_eq!(invalid.code, Some(4));
    assert_eq!(invalid.stdout, "not json\n");
    assert_eq!(
        invalid.stderr,
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 2: invalid Typos JSON)\nraw-stderr\n"
    );

    let empty_findings = run_language(&scratch, &target, &base, "", "", 2);
    assert_eq!(empty_findings.code, Some(4));
    assert_eq!(empty_findings.stdout, "");
    assert_eq!(
        empty_findings.stderr,
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 2: exit 2 with no Typos findings)\n"
    );

    let bad_schema = run_language(
        &scratch,
        &target,
        &base,
        "{\"type\":\"typo\",\"path\":\"-\",\"line_num\":0,\"byte_offset\":0,\"typo\":\"x\",\"corrections\":[]}\n",
        "",
        2,
    );
    assert_eq!(bad_schema.code, Some(4));
    assert_eq!(
        bad_schema.stderr,
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 2: invalid Typos finding)\n"
    );

    let out_on_clean = run_language(&scratch, &target, &base, "\n", "", 0);
    assert_eq!(out_on_clean.code, Some(4));
    assert_eq!(
        out_on_clean.stderr,
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 0: unexpected Typos output on clean exit)\n"
    );

    let clean_error = run_language(&scratch, &target, &base, "", "error: broken\n", 0);
    assert_eq!(clean_error.code, Some(4));
    assert_eq!(clean_error.stdout, "");
    assert_eq!(
        clean_error.stderr,
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 0: error output on clean exit)\nerror: broken\n"
    );

    let log = scratch.join("tool.log");
    let stdin = scratch.join("tool.stdin");
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_inspect"));
    cmd.arg("--target")
        .arg(&target)
        .args(["--engine", "typos", "--file", "docs/note.md", "--tool"])
        .arg(&tool)
        .env("LANG_TEST_LOG", &log)
        .env("LANG_TEST_STDIN", &stdin)
        .env("LANG_FAKE_RAW_FF", "1")
        .env("LANG_FAKE_EXIT", "2");
    let raw = cmd.output().unwrap();
    assert_eq!(raw.status.code(), Some(4));
    assert_eq!(raw.stdout, b"\xff");
    assert_eq!(
        String::from_utf8(raw.stderr).unwrap(),
        "inspect: file 'docs/note.md': engine 'typos' failed (exit 2: Typos stdout is not valid UTF-8)\n"
    );
}

#[test]
fn typos_validates_line_local_byte_offsets_against_crlf_astral_lines() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("src/u.ts"), "// first\r\n// 😀 recieve\r\n");
    let tool = scratch.join("tools/typos");
    write_fake_tool(&tool);
    let tool_arg = tool.as_os_str();
    let base: Vec<&OsStr> = vec![
        OsStr::new("--engine"),
        OsStr::new("typos"),
        OsStr::new("--file"),
        OsStr::new("src/u.ts"),
        OsStr::new("--range"),
        OsStr::new("2:2"),
        OsStr::new("--tool"),
        tool_arg,
    ];
    let good = "{\"type\":\"typo\",\"path\":\"-\",\"line_num\":1,\"byte_offset\":8,\"typo\":\"recieve\",\"corrections\":[\"receive\"]}\n";
    let run = run_language(&scratch, &target, &base, good, "info\n", 2);
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        format!(
            "src/u.ts [typos]: findings (exit 2)\n{}",
            json_line(&json!({
                "type": "typo", "path": "src/u.ts", "line_num": 2, "byte_offset": 8,
                "typo": "recieve", "corrections": ["receive"]
            }))
        )
    );
    assert_eq!(run.stderr, "info\n");
    assert_eq!(run.stdin, "// 😀 recieve\r\n".as_bytes());

    for bad_offset in [9u64, u64::MAX] {
        let bad = format!(
            "{{\"type\":\"typo\",\"path\":\"-\",\"line_num\":1,\"byte_offset\":{bad_offset},\"typo\":\"recieve\",\"corrections\":[\"receive\"]}}\n"
        );
        let invalid = run_language(&scratch, &target, &base, &bad, "raw\n", 2);
        assert_eq!(invalid.code, Some(4), "{bad_offset}");
        assert_eq!(invalid.stdout, bad, "{bad_offset}");
        assert_eq!(
            invalid.stderr,
            "inspect: file 'src/u.ts': engine 'typos' failed (exit 2: invalid Typos finding)\nraw\n",
            "{bad_offset}"
        );
    }
}

#[test]
fn language_inputs_reject_traversal_absolute_symlinks_ranges_and_missing_tools() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("src/a.ts"), "const a = 1;\nconst b = 2;\n");
    write_file(&target.join("docs/note.md"), "A note.\n");
    write_file(&target.join("docs/dash.md"), "-w --write-changes\n");
    write_file(&target.join("docs/data.json"), "{}\n");
    let outside = scratch.join("outside.md");
    write_file(&outside, "outside recieve\n");
    fs::create_dir_all(target.join("docs")).unwrap();
    symlink(&outside, target.join("docs/link.md")).unwrap();
    let tool = scratch.join("tools/typos");
    write_fake_tool(&tool);
    let jar = scratch.join("tools/language.jar");
    write_file(&jar, "jar");
    let tool_s = tool.to_str().unwrap();
    let jar_s = jar.to_str().unwrap();

    let cases: Vec<(Vec<&str>, Option<i32>, &str)> = vec![
        (
            vec!["--engine", "typos", "--tool", tool_s],
            Some(2),
            "inspect: --engine typos requires --file <REL>\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "/etc/passwd", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --file must not be absolute: '/etc/passwd'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "../outside.md", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --file must not contain '..': '../outside.md'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/link.md", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --file resolves outside target root: 'docs/link.md'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/missing.md", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --file not found: 'docs/missing.md'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/data.json", "--tool", tool_s,
            ],
            Some(2),
            "inspect: unsupported --file extension '.json' (supported: TypeScript/JavaScript source or Markdown/text document)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --file 'src/a.ts' requires --range <START:END> for TypeScript/JavaScript sources\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "0:1", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range '0:1' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "2:1", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range '2:1' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "1:3", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range '1:3' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "x:1", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range 'x:1' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "+1:2", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range '+1:2' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "src/a.ts", "--range", "1:+2", "--tool", tool_s,
            ],
            Some(2),
            "inspect: invalid --range '1:+2' (expected 1-based inclusive START:END within 2 lines)\n",
        ),
        (
            vec!["--engine", "typos", "--file", "docs/note.md"],
            Some(2),
            "inspect: --engine typos requires --tool <PATH>\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/note.md", "--tool", "relative/typos",
            ],
            Some(2),
            "inspect: --tool requires an absolute path: 'relative/typos'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/note.md", "--tool", "/no/such/typos",
            ],
            Some(2),
            "inspect: --tool not found: '/no/such/typos'\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/note.md", "--tool", tool_s,
                "--jar", jar_s,
            ],
            Some(2),
            "inspect: --jar is only supported with --engine languagetool\n",
        ),
        (
            vec![
                "--engine", "typos", "--file", "docs/note.md", "--tool", tool_s,
                "--language", "es",
            ],
            Some(2),
            "inspect: --language is only supported with --engine languagetool\n",
        ),
        (
            vec![
                "--engine", "languagetool", "--file", "docs/note.md", "--tool", tool_s,
            ],
            Some(2),
            "inspect: --engine languagetool requires --jar <PATH>\n",
        ),
        (
            vec![
                "--engine", "languagetool", "--file", "docs/note.md", "--tool", tool_s,
                "--jar", "relative.jar",
            ],
            Some(2),
            "inspect: --jar requires an absolute path: 'relative.jar'\n",
        ),
        (
            vec![
                "--engine", "languagetool", "--file", "docs/note.md", "--tool", tool_s,
                "--jar", jar_s, "--language", "-l",
            ],
            Some(2),
            "inspect: invalid --language '-l'\n",
        ),
        (
            vec![
                "--engine", "languagetool", "--file", "docs/note.md", "--jar", jar_s,
            ],
            Some(2),
            "inspect: --engine languagetool requires --tool <PATH>\n",
        ),
    ];
    for (args, code, stderr) in cases {
        let run = run_args(&scratch, &target, &args, "", "", 0);
        assert_eq!(run.code, code, "{args:?}");
        assert_eq!(run.stdout, "", "{args:?}");
        assert_eq!(run.stderr, stderr, "{args:?}");
        assert!(run.args.is_empty(), "{args:?} started a tool");
    }

    let dash = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "typos",
            "--file",
            "docs/dash.md",
            "--tool",
            tool_s,
        ],
        "",
        "",
        0,
    );
    assert_eq!(dash.code, Some(0));
    assert_eq!(dash.stdout, "docs/dash.md [typos]: clean\n");
    assert_eq!(dash.args, ["--isolated", "--format", "json", "-"]);
    assert_eq!(dash.stdin, b"-w --write-changes\n");
}

#[test]
fn harper_rebases_unicode_char_spans_and_accepts_clean_reports() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("docs/guide.md"),
        "line one 😀\nsecond an an\nthird\n",
    );
    let tool = scratch.join("tools/harper-cli");
    write_fake_tool(&tool);
    let tool_s = tool.to_str().unwrap();
    let report = json!([{
        "file": "<stdin>",
        "lint_count": 1,
        "lints": [{
            "rule": "RepeatedWords",
            "kind": "Repetition",
            "span": {"char_start": 7, "char_end": 12},
            "line": 1,
            "column": 8,
            "message": "Did you mean to repeat this word?",
            "priority": 128,
            "suggestions": ["Replace with: “an”"],
            "matched_text": "an an"
        }]
    }]);
    let run = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "harper",
            "--file",
            "docs/guide.md",
            "--range",
            "2:2",
            "--tool",
            tool_s,
        ],
        &serde_json::to_string(&report).unwrap(),
        "Error: Lints were found\n",
        1,
    );
    assert_eq!(run.code, Some(1));
    let expected = json!([{
        "file": "docs/guide.md",
        "lint_count": 1,
        "lints": [{
            "rule": "RepeatedWords",
            "kind": "Repetition",
            "span": {"char_start": 18, "char_end": 23},
            "line": 2,
            "column": 8,
            "message": "Did you mean to repeat this word?",
            "priority": 128,
            "suggestions": ["Replace with: “an”"],
            "matched_text": "an an"
        }]
    }]);
    assert_eq!(
        run.stdout,
        format!(
            "docs/guide.md [harper]: findings (exit 1)\n{}",
            json_line(&expected)
        )
    );
    assert_eq!(run.stderr, "Error: Lints were found\n");
    assert_eq!(
        run.args,
        [
            "--no-color",
            "lint",
            "--quiet",
            "--format",
            "json",
            "--user-dict-path",
            "/dev/null",
            "--file-dict-path",
            "/dev/null"
        ]
    );
    assert_eq!(run.cwd, "/");
    assert_eq!(run.stdin, b"second an an\n");

    let clean_report = json!([{"file": "<stdin>", "lint_count": 0, "lints": []}]);
    let clean = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "harper",
            "--file",
            "docs/guide.md",
            "--range",
            "1:1",
            "--tool",
            tool_s,
        ],
        &serde_json::to_string(&clean_report).unwrap(),
        "Note: Using user dictionary at /dev/null\n",
        0,
    );
    assert_eq!(clean.code, Some(0));
    assert_eq!(
        clean.stdout,
        format!(
            "docs/guide.md [harper]: clean\n{}",
            json_line(&json!([{"file": "docs/guide.md", "lint_count": 0, "lints": []}]))
        )
    );
    assert_eq!(clean.stderr, "Note: Using user dictionary at /dev/null\n");
    assert_eq!(clean.stdin, b"line one \xf0\x9f\x98\x80\n");

    write_file(
        &target.join("docs/crlf.md"),
        "line one 😀\r\nsecond an an\r\n",
    );
    let crlf = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "harper",
            "--file",
            "docs/crlf.md",
            "--range",
            "2:2",
            "--tool",
            tool_s,
        ],
        &serde_json::to_string(&report).unwrap(),
        "Error: Lints were found\n",
        1,
    );
    assert_eq!(crlf.code, Some(1));
    let crlf_expected = json!([{
        "file": "docs/crlf.md",
        "lint_count": 1,
        "lints": [{
            "rule": "RepeatedWords",
            "kind": "Repetition",
            "span": {"char_start": 19, "char_end": 24},
            "line": 2,
            "column": 8,
            "message": "Did you mean to repeat this word?",
            "priority": 128,
            "suggestions": ["Replace with: “an”"],
            "matched_text": "an an"
        }]
    }]);
    assert_eq!(
        crlf.stdout,
        format!(
            "docs/crlf.md [harper]: findings (exit 1)\n{}",
            json_line(&crlf_expected)
        )
    );
    assert_eq!(crlf.stdin, b"second an an\r\n");
}

#[test]
fn harper_rejects_malformed_or_contradictory_reports() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/note.md"), "This is an an test.\n");
    let tool = scratch.join("tools/harper-cli");
    write_fake_tool(&tool);
    let tool_s = tool.to_str().unwrap();
    let base = [
        "--engine",
        "harper",
        "--file",
        "docs/note.md",
        "--tool",
        tool_s,
    ];
    let cases: Vec<(&str, i32, &str)> = vec![
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: Harper lint_count does not match lints)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":0,\"lints\":[]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: exit 1 with no Harper lints)\n",
        ),
        (
            "not json",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: invalid Harper JSON)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"line\":2,\"column\":1,\"span\":{\"char_start\":0,\"char_end\":2}}]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: invalid Harper lint)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"line\":1,\"column\":1,\"span\":{\"char_start\":0,\"char_end\":2}}]}]",
            0,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 0: exit 0 with Harper lints)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":0,\"lints\":[]}]",
            2,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 2: unexpected exit code)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"line\":1,\"column\":1,\"span\":{\"char_start\":0,\"char_end\":999}}]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: invalid Harper lint)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"line\":1,\"column\":1,\"span\":{\"char_start\":18446744073709551615,\"char_end\":18446744073709551615}}]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: invalid Harper lint)\n",
        ),
        (
            "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"line\":1,\"column\":1,\"span\":{\"char_start\":3,\"char_end\":2}}]}]",
            1,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 1: invalid Harper lint)\n",
        ),
        (
            "",
            0,
            "inspect: file 'docs/note.md': engine 'harper' failed (exit 0: invalid Harper JSON)\n",
        ),
    ];
    for (stdout, exit, stderr) in cases {
        let run = run_args(&scratch, &target, &base, stdout, "engine stderr\n", exit);
        assert_eq!(run.code, Some(4), "{stdout}");
        assert_eq!(run.stdout, stdout, "{stdout}");
        assert_eq!(run.stderr, format!("{stderr}engine stderr\n"), "{stdout}");
    }
}

#[test]
fn languagetool_rebases_utf16_offsets_and_reports_incomplete_results() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/es.md"), "😀é\n\nes es\n");
    let java = scratch.join("tools/java");
    write_fake_tool(&java);
    let jar = scratch.join("tools/languagetool-commandline.jar");
    write_file(&jar, "jar");
    let java_s = java.to_str().unwrap();
    let jar_s = jar.to_str().unwrap();
    let report = json!({
        "software": {"name": "LanguageTool", "version": "6.8"},
        "warnings": {"incompleteResults": false},
        "language": {"code": "es"},
        "matches": [{
            "message": "Posible error: repetición de una palabra",
            "offset": 0,
            "length": 5,
            "context": {"text": "es es ", "offset": 0, "length": 5},
            "sentence": "es es",
            "replacements": [{"value": "es"}],
            "rule": {"id": "SPANISH_WORD_REPEAT_RULE"}
        }],
        "sentenceRanges": [],
        "extendedSentenceRanges": []
    });
    let run = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "languagetool",
            "--file",
            "docs/es.md",
            "--range",
            "3:3",
            "--tool",
            java_s,
            "--jar",
            jar_s,
        ],
        &serde_json::to_string(&report).unwrap(),
        "Expected text language: Spanish\nWorking on STDIN...\n",
        0,
    );
    assert_eq!(run.code, Some(1));
    let mut expected_report = report.clone();
    expected_report["matches"][0]["offset"] = json!(5);
    assert_eq!(
        run.stdout,
        format!(
            "docs/es.md [languagetool]: findings (exit 0)\n{}",
            json_line(&expected_report)
        )
    );
    let output_json: serde_json::Value =
        serde_json::from_str(run.stdout.lines().nth(1).expect("language tool JSON line")).unwrap();
    let full = "😀é\n\nes es\n";
    let context_text = output_json["matches"][0]["context"]["text"]
        .as_str()
        .unwrap();
    assert_eq!(
        utf16_slice(full, 5, 5),
        utf16_slice(context_text, 0, 5),
        "rebased match must address the full document and excerpt context stays local"
    );
    assert_eq!(output_json["matches"][0]["context"]["offset"], json!(0));
    assert_eq!(
        run.stderr,
        "Expected text language: Spanish\nWorking on STDIN...\n"
    );
    assert_eq!(
        run.args,
        ["-jar", jar_s, "-l", "es", "--json", "-"],
        "LanguageTool must use the explicit Java and JAR paths"
    );
    assert_eq!(run.cwd, "/");
    assert_eq!(run.stdin, b"es es\n");

    let clean_report = json!({
        "software": {"name": "LanguageTool"},
        "warnings": {"incompleteResults": false},
        "language": {"code": "es"},
        "matches": [],
        "sentenceRanges": [],
        "extendedSentenceRanges": []
    });
    let clean = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "languagetool",
            "--file",
            "docs/es.md",
            "--range",
            "1:1",
            "--tool",
            java_s,
            "--jar",
            jar_s,
            "--language",
            "es",
        ],
        &serde_json::to_string(&clean_report).unwrap(),
        "info\n",
        0,
    );
    assert_eq!(clean.code, Some(0));
    let clean_expected = json!({
        "software": {"name": "LanguageTool"},
        "warnings": {"incompleteResults": false},
        "language": {"code": "es"},
        "matches": [],
        "sentenceRanges": [],
        "extendedSentenceRanges": []
    });
    assert_eq!(
        clean.stdout,
        format!(
            "docs/es.md [languagetool]: clean\n{}",
            json_line(&clean_expected)
        )
    );
    assert_eq!(clean.stderr, "info\n");
    assert_eq!(clean.stdin, "😀é\n".as_bytes());

    let partial_empty = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "languagetool",
            "--file",
            "docs/es.md",
            "--tool",
            java_s,
            "--jar",
            jar_s,
        ],
        "{\"warnings\":{\"incompleteResults\":true},\"matches\":[]}",
        "",
        0,
    );
    assert_eq!(partial_empty.code, Some(1));
    assert_eq!(
        partial_empty.stdout,
        format!(
            "docs/es.md [languagetool]: partial (incomplete results)\n{}",
            json_line(&json!({"warnings": {"incompleteResults": true}, "matches": []}))
        )
    );
    assert_eq!(partial_empty.stdin, "😀é\n\nes es\n".as_bytes());
    assert_eq!(
        partial_empty.args,
        ["-jar", jar_s, "-l", "es", "--json", "-"]
    );

    let partial_findings = run_args(
        &scratch,
        &target,
        &[
            "--engine",
            "languagetool",
            "--file",
            "docs/es.md",
            "--tool",
            java_s,
            "--jar",
            jar_s,
        ],
        "{\"warnings\":{\"incompleteResults\":true},\"matches\":[{\"offset\":0,\"length\":5,\"context\":{\"text\":\"es es \",\"offset\":0,\"length\":5}}]}",
        "",
        0,
    );
    assert_eq!(partial_findings.code, Some(1));
    assert!(partial_findings.stdout.starts_with(
        "docs/es.md [languagetool]: findings (exit 0), partial (incomplete results)\n"
    ));
    let partial_expected = json!({
        "warnings": {"incompleteResults": true},
        "matches": [{
            "offset": 0,
            "length": 5,
            "context": {"text": "es es ", "offset": 0, "length": 5}
        }]
    });
    assert_eq!(
        partial_findings.stdout,
        format!(
            "docs/es.md [languagetool]: findings (exit 0), partial (incomplete results)\n{}",
            json_line(&partial_expected)
        )
    );
}

#[test]
fn languagetool_keeps_context_offsets_for_lf_crlf_astral_and_long_excerpts() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    let selected_line = format!("{}es es{}", "x".repeat(17), "y".repeat(36));
    let excerpt = format!("{}es es{}", "x".repeat(17), "y".repeat(31));
    assert_eq!(excerpt.encode_utf16().count(), 53);
    let prefix_lf = format!("{}\n", "😀".repeat(25));
    let prefix_crlf = format!("{}a\r\n", "😀".repeat(24));
    assert_eq!(prefix_lf.encode_utf16().count(), 51);
    assert_eq!(prefix_crlf.encode_utf16().count(), 51);
    write_file(
        &target.join("docs/lf.md"),
        format!("{prefix_lf}{selected_line}\n"),
    );
    write_file(
        &target.join("docs/crlf.md"),
        format!("{prefix_crlf}{selected_line}\r\n"),
    );
    let java = scratch.join("tools/java");
    write_fake_tool(&java);
    let jar = scratch.join("tools/languagetool-commandline.jar");
    write_file(&jar, "jar");
    let java_s = java.to_str().unwrap();
    let jar_s = jar.to_str().unwrap();
    let report = json!({
        "warnings": {"incompleteResults": false},
        "matches": [{
            "offset": 17,
            "length": 5,
            "context": {"text": excerpt, "offset": 17, "length": 5}
        }]
    });
    for (name, prefix, ending) in [
        ("docs/lf.md", &prefix_lf, "\n"),
        ("docs/crlf.md", &prefix_crlf, "\r\n"),
    ] {
        let mut expected = report.clone();
        expected["matches"][0]["offset"] = json!(68);
        let run = run_args(
            &scratch,
            &target,
            &[
                "--engine",
                "languagetool",
                "--file",
                name,
                "--range",
                "2:2",
                "--tool",
                java_s,
                "--jar",
                jar_s,
            ],
            &serde_json::to_string(&report).unwrap(),
            "info\n",
            0,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(
            run.stdout,
            format!(
                "{name} [languagetool]: findings (exit 0)\n{}",
                json_line(&expected)
            ),
            "{name}"
        );
        assert_eq!(
            run.stdin,
            format!("{selected_line}{ending}").as_bytes(),
            "{name}"
        );
        let full = format!("{prefix}{selected_line}{ending}");
        let output: serde_json::Value =
            serde_json::from_str(run.stdout.lines().nth(1).expect("language tool JSON line"))
                .unwrap();
        let match_json = &output["matches"][0];
        assert_eq!(match_json["offset"], json!(68), "{name}");
        assert_eq!(match_json["context"]["offset"], json!(17), "{name}");
        let context_text = match_json["context"]["text"].as_str().unwrap();
        assert_eq!(utf16_slice(&full, 68, 5), "es es", "{name}");
        assert_eq!(utf16_slice(context_text, 17, 5), "es es", "{name}");
    }
}

#[test]
fn languagetool_rejects_failures_and_missing_coverage_fields() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/es.md"), "es es\n");
    let java = scratch.join("tools/java");
    write_fake_tool(&java);
    let jar = scratch.join("tools/languagetool-commandline.jar");
    write_file(&jar, "jar");
    let java_s = java.to_str().unwrap();
    let jar_s = jar.to_str().unwrap();
    let base = [
        "--engine",
        "languagetool",
        "--file",
        "docs/es.md",
        "--tool",
        java_s,
        "--jar",
        jar_s,
    ];
    let cases: Vec<(&str, i32, &str)> = vec![
        (
            "{\"matches\":[]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: LanguageTool report is missing warnings.incompleteResults)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false}}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: LanguageTool report is missing matches)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":0}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":99,\"length\":1}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "not json",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool JSON)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[]}",
            1,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 1: unexpected exit code)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":0,\"length\":5,\"context\":{\"text\":\"es es \",\"offset\":0,\"length\":7}}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":0,\"length\":5,\"context\":{\"text\":\"es es \",\"offset\":5,\"length\":2}}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":0,\"length\":5,\"context\":{\"text\":\"es es \",\"offset\":18446744073709551615,\"length\":1}}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":18446744073709551615,\"length\":1}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":0,\"length\":5,\"context\":{\"offset\":0}}]}",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool match)\n",
        ),
        (
            "",
            0,
            "inspect: file 'docs/es.md': engine 'languagetool' failed (exit 0: invalid LanguageTool JSON)\n",
        ),
    ];
    for (stdout, exit, stderr) in cases {
        let run = run_args(&scratch, &target, &base, stdout, "java stderr\n", exit);
        assert_eq!(run.code, Some(4), "{stdout}");
        assert_eq!(run.stdout, stdout, "{stdout}");
        assert_eq!(run.stderr, format!("{stderr}java stderr\n"), "{stdout}");
    }
}
