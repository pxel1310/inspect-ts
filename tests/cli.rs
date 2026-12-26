#![cfg(unix)]

use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

static NEXT_SCRATCH: AtomicU64 = AtomicU64::new(0);
static TEST_LOCK: Mutex<()> = Mutex::new(());

const HELP: &str = r#"inspect - read-only TypeScript/Node diagnostics with local engines

Usage:
  inspect --target <DIR> [--engine <tsc|tsrs|eslint|vp-lint|vp-fmt|fallow-dupes|fallow-dead-code|fallow-complexity|typos|harper|languagetool>] [--tool <PATH>] [--format <text|json>]
  inspect --target <DIR> --engine typos --file <REL> [--range <START:END>] --tool <PATH> [--format <text|json>]
  inspect --target <DIR> --engine harper --file <REL> [--range <START:END>] --tool <PATH> [--format <text|json>]
  inspect --target <DIR> --engine languagetool --file <REL> [--range <START:END>] --tool <JAVA> --jar <JAR> [--language <CODE>] [--format <text|json>]
  inspect --merge <REPORT>... [--baseline <REPORT>] [--format <text|json>]
  inspect --all --target <DIR> [--tools <DIR>] [--file <REL> --language <en|es>]... [--state <DIR>] [--save-baseline] [--format <text|json>]

Options:
  --target <DIR>   Trusted project package or workspace root to inspect
  --engine <NAME>  Local engine: tsc (default), tsrs, eslint, vp-lint,
                   vp-fmt, fallow-dupes, fallow-dead-code, fallow-complexity,
                   typos, harper, or languagetool
  --tool <PATH>    Absolute trusted executable for Fallow or language engines;
                   for languagetool, the explicit Java executable
  --file <REL>     Target-relative selected input for a language engine
  --range <START:END>  1-based inclusive line range for a language engine
  --jar <PATH>     Absolute trusted LanguageTool JAR for languagetool
  --language <CODE>  LanguageTool language code (default es)
  --format <text|json>  Output format: text (default) or one versioned JSON report
  --merge <REPORT>...  Merge version 1 JSON report files; runs no engine
  --baseline <REPORT>  Report to compare against; needs --merge
  --all            Run every applicable engine and merge their reports
  --tools <DIR>    Absolute trusted tools directory for --all
  --state <DIR>    Absolute state directory outside target for --all
                   (created with mode 0700 by --save-baseline)
  --save-baseline  Save the baseline under --state; needs --state
  -h, --help       Show this help and exit

Trust boundary:
  The target is trusted project code. inspect runs only local engine binaries
  found in <package>/node_modules/.bin or an ancestor up to the target root, or
  an explicit absolute --tool with a Fallow or language engine. Language engines
  read only the selected target-relative file and send selected content through
  stdin. It never searches PATH, downloads binaries, edits files, or applies fixes.

Discovery:
  A target without workspace declarations is one package when it has
  package.json and tsconfig.json. Workspace roots declare members with package.json
  "workspaces" (array or {"packages": [...]}) or pnpm-workspace.yaml
  "packages:". Patterns support literal segments, "*", "**", and "!exclude"
  entries. Only member packages with package.json and tsconfig.json are
  inspected; node_modules, .git, and hidden directories are skipped.

Engines:
  tsc and tsrs type-check each package with local tsconfig.json.
  eslint runs local eslint .; vp-lint runs local vp lint . in each package.
  vp-lint requires local node_modules/.bin/vp; a missing binary reports the
  missing local engine 'vp' (exit 3), not an unsupported --engine option.
  Lint engines keep existing rules and never fix. Exit 0 warnings are findings;
  informational stderr and vp-lint zero-summary/timing output are clean. Exit 1
  is findings only with diagnostic stdout; empty or config/SyntaxError output
  is a failure. Empty vp-lint exit 0 stdout is accepted as clean.
  vp-fmt runs local vp fmt --check . in each package, from the same binary as
  vp-lint, and never writes. Each unformatted file is a warning with the rule
  format. Exit 0 with empty stdout or only the success summary is clean; other
  exit 0 or 1 output that names no unformatted file is a failure.
  Fallow engines run local fallow dupes, dead-code, or health --complexity with
  --format json --fail-on-issues --no-cache --root . --quiet in each package.
  Reports must be valid UTF-8 JSON of the expected kind with clone_groups,
  total_issues (unsigned), or findings. Invalid, empty, or error-envelope
  reports and exit 1 with zero issues fail (exit 4). A dead-code report with
  total_issues 0 and a nonempty or unreadable known issue array is partial
  (exit 1). Original streams are forwarded.
  Valid non-empty issues at exit 0 or 1 are findings (exit 1). Degrading
  workspace diagnostics mark results partial (exit 1) without hiding issues;
  no-source-files-analyzed is an engine failure (exit 4). --tool accepts only
  an absolute trusted executable for a Fallow or language engine; Fallow skips
  local .bin lookup.
  Language engines inspect one target-relative regular file with containment.
  Typos runs --isolated --format json - over stdin and rewrites paths and line
  numbers to the selected file; byte offsets stay line-local UTF-8 bytes and
  must fit the selected line bytes.
  Harper runs lint --quiet --format json with explicit /dev/null dictionary
  paths; JSON line and Unicode scalar spans are rebased to the selected range
  and must fit that range.
  LanguageTool runs explicit Java with -jar <JAR> -l <CODE> --json - over stdin;
  UTF-16 match offsets are rebased, context offsets stay excerpt-local, and
  warnings.incompleteResults marks partial coverage. Markdown/text documents
  default to the whole file; TypeScript/JavaScript sources require --range for
  explicit comment or visible-string selection. Invalid, empty, contradictory,
  or incomplete reports fail or mark partial (exit 4 or 1) and are never
  reported clean.

Report:
  --format json writes one JSON document to stdout with version 1, engine,
  state, coverage, scope, per-package results, and normalized findings.
  Engine stdout is replaced by the report; stderr diagnostics and exit codes
  are unchanged, except that a report that cannot be written exits 4. Default
  --format text preserves existing output.

Merge:
  --merge reads reports written by --format json, merged ones included, needs
  no --target, and cannot be combined with options that run an engine. All
  reports must come from the same target, since their paths are relative to it.
  Findings of different engines with the same file, line, and rule become one
  that keeps each engine's evidence. The same engine is accepted twice only
  when the scopes do not overlap. It exits 0 when clean, 1 with findings or
  partial coverage, 2 for a usage error or invalid report, 3 when an engine is
  missing, and 4 when an engine failed or the output could not be written.
  --baseline takes one single-engine or merged report, once. Findings match by
  engine, package, rule, file, message, and sorted related files, ignoring
  line and column. Existing findings alone exit 0 with complete coverage; new
  or unbaselined findings or incomplete coverage exit 1, while missing and
  failed engines keep 3 and 4. All report files together are at most 64 MiB.

All:
  --all runs tsc for each package; tsrs never runs. eslint, vp-lint, vp-fmt,
  fallow-dupes, fallow-dead-code, and fallow-complexity run where their binary
  resolves, or fallow from <tools>/fallow. For each --file document, typos
  runs always, harper for --language en, and languagetool for --language es
  with system Java and <tools>/languagetool/languagetool-commandline.jar.
  Engines that do not run are listed as not run without changing the exit;
  package engines without a binary and language engines with no matching
  document (listed once as "no document selected") stay not run. A requested
  document whose language tool, --tools, or Java is unavailable is a missing
  result (exit 3) naming the cause, including an unusable JAVA_HOME. Declared
  eslint or vite-plus with no local binary is missing (exit 3). Java comes
  from JAVA_HOME or absolute PATH entries outside the target; no other engine
  searches PATH. --all cannot be combined with --engine, --tool, --jar,
  --range, --merge, or --baseline.
  With --state, a missing state directory is created by --save-baseline with
  mode 0700; a missing baseline reports "No baseline saved for this target."
  and JSON "baseline": null. --save-baseline replaces the baseline atomically
  after a run without missing or failed engines; successful output is the
  plain merged result plus "Baseline saved: <path>" (or JSON
  "baseline_saved": true). A saved baseline exits 0 with complete coverage
  and 1 otherwise.

Exit codes:
  0  all inspected packages or the selected language input are clean and complete
  1  an engine reported type diagnostics, lint findings, formatting findings,
     Fallow findings, language findings, or partial coverage
  2  usage, target, discovery, or selected-input error
  3  a required local or language engine/tool is missing
  4  an engine failed (spawn error, outside-target binary, invalid report, no
     analysis, or other exit), or a JSON report, an --all or --merge text
     report, or a requested baseline could not be written

Examples:
  inspect --target .
  inspect --target /path/to/workspace --engine tsrs
  inspect --target . --engine eslint
  inspect --target . --engine vp-lint
  inspect --target . --engine vp-fmt
  inspect --target . --engine fallow-dupes
  inspect --target . --engine fallow-dead-code --tool /opt/fallow
  inspect --target . --engine fallow-complexity
  inspect --target . --engine typos --file src/a.ts --range 4:6 --tool /opt/typos
  inspect --target . --engine harper --file docs/guide.md --tool /opt/harper-cli
  inspect --target . --engine languagetool --file docs/es.md --tool /opt/jdk/bin/java --jar /opt/languagetool-commandline.jar --language es
  inspect --all --target .
  inspect --all --target . --tools ~/.local/opt/inspect-tools --state ~/.local/state/inspect --format json
"#;

struct Scratch {
    path: PathBuf,
    _guard: MutexGuard<'static, ()>,
}

impl Scratch {
    fn new() -> Self {
        let guard = TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let id = NEXT_SCRATCH.fetch_add(1, Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!(
            "inspect-ts-node-test-{}-{}",
            std::process::id(),
            id
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self {
            path,
            _guard: guard,
        }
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

#[derive(Debug, PartialEq, Eq)]
struct Invocation {
    cwd: String,
    args: Vec<String>,
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    invocations: Vec<Invocation>,
}

fn write_file(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

fn make_package(dir: &Path) {
    write_file(&dir.join("package.json"), "{}\n");
    write_file(&dir.join("tsconfig.json"), "{}\n");
}

fn write_script(script: &Path, body: &str) {
    write_file(script, body);
    let mut perms = fs::metadata(script).unwrap().permissions();
    perms.set_mode(0o755);
    fs::set_permissions(script, perms).unwrap();
}

fn write_fake_engine(script: &Path) {
    write_script(
        script,
        "#!/bin/sh\n\
         {\n\
           printf 'cwd=%s\\n' \"$(pwd -P)\"\n\
           for arg in \"$@\"; do\n\
             printf 'arg=%s\\n' \"$arg\"\n\
           done\n\
         } >> \"$INSPECT_TEST_LOG\"\n\
         buildinfo=''\n\
         want=0\n\
         for arg in \"$@\"; do\n\
           if [ \"$want\" = 1 ]; then\n\
             buildinfo=\"$arg\"\n\
             want=0\n\
           fi\n\
           if [ \"$arg\" = \"--tsBuildInfoFile\" ]; then\n\
             want=1\n\
           fi\n\
           if [ \"$arg\" = \"--incremental\" ]; then incremental=1; fi\n\
         done\n\
         if [ -n \"$buildinfo\" ] && [ \"$incremental\" != 1 ]; then\n\
           printf 'error TS5069: Option tsBuildInfoFile requires incremental or composite.\\n'\n\
           exit 1\n\
         fi\n\
         if [ -n \"$buildinfo\" ]; then\n\
           mkdir -p \"$(dirname \"$buildinfo\")\" || exit 91\n\
           printf 'buildinfo' > \"$buildinfo\" || exit 92\n\
         fi\n\
         printf '%s' \"${INSPECT_FAKE_STDOUT:-}\"\n\
         printf '%s' \"${INSPECT_FAKE_STDERR:-}\" >&2\n\
         exit \"${INSPECT_FAKE_EXIT:-0}\"\n",
    );
}

fn install_engine(target: &Path, package_rel: &str, engine: &str) {
    let base = if package_rel.is_empty() {
        target.to_path_buf()
    } else {
        target.join(package_rel)
    };
    let script = base.join("node_modules/.bin").join(engine);
    write_fake_engine(&script);
}

fn parse_invocations(log: &str) -> Vec<Invocation> {
    let mut out = Vec::new();
    let mut current: Option<Invocation> = None;
    for line in log.lines() {
        if let Some(rest) = line.strip_prefix("cwd=") {
            if let Some(inv) = current.take() {
                out.push(inv);
            }
            current = Some(Invocation {
                cwd: rest.to_string(),
                args: Vec::new(),
            });
        } else if let Some(rest) = line.strip_prefix("arg=") {
            current
                .as_mut()
                .expect("arg before cwd")
                .args
                .push(rest.to_string());
        }
    }
    if let Some(inv) = current.take() {
        out.push(inv);
    }
    out
}

fn snapshot(path: &Path) -> Option<Vec<(String, Vec<u8>)>> {
    if !path.exists() {
        return None;
    }
    fn walk(root: &Path, dir: &Path, entries: &mut Vec<(String, Vec<u8>)>) {
        let mut children: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        children.sort();
        for child in children {
            let rel = child
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let metadata = fs::symlink_metadata(&child).unwrap();
            if metadata.is_dir() {
                entries.push((format!("{rel}/"), Vec::new()));
                walk(root, &child, entries);
            } else {
                entries.push((rel, fs::read(&child).unwrap()));
            }
        }
    }
    let mut entries = Vec::new();
    walk(path, path, &mut entries);
    Some(entries)
}

fn run_inspect(
    scratch: &Scratch,
    target: &Path,
    extra_args: &[&str],
    fake_stdout: &str,
    fake_stderr: &str,
    fake_exit: i32,
) -> Run {
    let log = scratch.join("engine.log");
    let _ = fs::remove_file(&log);
    let before = snapshot(target);
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_inspect"));
    cmd.arg("--target").arg(target);
    for arg in extra_args {
        cmd.arg(arg);
    }
    cmd.env("INSPECT_TEST_LOG", &log)
        .env("INSPECT_FAKE_STDOUT", fake_stdout)
        .env("INSPECT_FAKE_STDERR", fake_stderr)
        .env("INSPECT_FAKE_EXIT", fake_exit.to_string());
    let output = cmd.output().unwrap();
    let after = snapshot(target);
    assert_eq!(before, after, "inspect changed the target tree");
    let log_text = fs::read_to_string(&log).unwrap_or_default();
    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        invocations: parse_invocations(&log_text),
    }
}

fn assert_tsc_args(inv: &Invocation, target: &Path) {
    assert_eq!(
        inv.args[..7],
        [
            "-p".to_string(),
            "tsconfig.json".to_string(),
            "--noEmit".to_string(),
            "--pretty".to_string(),
            "false".to_string(),
            "--incremental".to_string(),
            "--tsBuildInfoFile".to_string(),
        ]
    );
    assert_eq!(inv.args.len(), 8);
    let build_info = PathBuf::from(&inv.args[7]);
    let canonical_target = fs::canonicalize(target).unwrap();
    assert!(
        !build_info.starts_with(&canonical_target),
        "build info path must stay outside target: {}",
        build_info.display()
    );
    assert!(build_info
        .parent()
        .and_then(|p| p.file_name())
        .and_then(OsStr::to_str)
        .is_some_and(|name| name.starts_with("inspect-ts-node-")));
    assert!(!build_info.exists());
    assert!(!build_info.parent().unwrap().exists());
}

#[test]
fn help_is_exact() {
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--help")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), HELP);
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
}

#[test]
fn unwritable_streams_do_not_change_the_exit_code() {
    let full = || fs::File::options().write(true).open("/dev/full").unwrap();
    let help = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--help")
        .stdout(full())
        .output()
        .unwrap();
    assert_eq!(help.status.code(), Some(0));
    assert_eq!(String::from_utf8(help.stderr).unwrap(), "");

    let scratch = Scratch::new();
    let empty = scratch.join("empty");
    fs::create_dir_all(&empty).unwrap();
    let package = scratch.join("package");
    make_package(&package);
    write_file(&package.join("docs/note.txt"), "text\n");
    let cases: [(&str, &Path, &[&str], i32); 3] = [
        ("discovery error", &empty, &[], 2),
        ("text diagnostic", &package, &[], 3),
        (
            "language input error",
            &package,
            &["--engine", "typos", "--file", "docs/missing.txt"],
            2,
        ),
    ];
    for (name, target, args, code) in cases {
        let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
            .arg("--target")
            .arg(target)
            .args(args)
            .stderr(full())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(code), "{name}");
        assert_eq!(String::from_utf8(output.stdout).unwrap(), "", "{name}");
    }
}

#[test]
fn build_info_directory_is_private() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        "#!/bin/sh\n\
         for arg in \"$@\"; do last=\"$arg\"; done\n\
         ls -ld \"$(dirname \"$last\")\" | cut -c1-10\n",
    );

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, ". [tsc]: clean\ndrwx------\n");
    assert_eq!(run.stderr, "");
}

#[test]
fn clean_package_uses_local_tsc_and_temp_build_info() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, ". [tsc]: clean\n");
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_eq!(
        run.invocations[0].cwd,
        fs::canonicalize(&target).unwrap().to_string_lossy()
    );
    assert_tsc_args(&run.invocations[0], &target);
}

#[test]
fn tsc_exit_one_is_a_diagnostic_with_exact_streams() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");

    let run = run_inspect(
        &scratch,
        &target,
        &[],
        "error TS2322: Type 'string' is not assignable.\n",
        "engine note\n",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        ". [tsc]: diagnostics (exit 1)\nerror TS2322: Type 'string' is not assignable.\n"
    );
    assert_eq!(run.stderr, "engine note\n");
    assert_eq!(run.invocations.len(), 1);
    assert_tsc_args(&run.invocations[0], &target);
}

#[test]
fn tsrs_is_opt_in_and_exit_two_is_a_diagnostic() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");
    install_engine(&target, "", "tsrs");

    let tsc_run = run_inspect(&scratch, &target, &[], "error TS2339\n", "", 1);
    assert_eq!(tsc_run.code, Some(1));
    assert_eq!(
        tsc_run.stdout,
        ". [tsc]: diagnostics (exit 1)\nerror TS2339\n"
    );
    assert_eq!(tsc_run.stderr, "");

    let tsrs_run = run_inspect(
        &scratch,
        &target,
        &["--engine", "tsrs"],
        "error rs: type mismatch\n",
        "",
        2,
    );
    assert_eq!(tsrs_run.code, Some(1));
    assert_eq!(
        tsrs_run.stdout,
        ". [tsrs]: diagnostics (exit 2)\nerror rs: type mismatch\n"
    );
    assert_eq!(tsrs_run.stderr, "");
    assert_eq!(tsrs_run.invocations.len(), 1);
    assert_tsc_args(&tsrs_run.invocations[0], &target);
}

#[test]
fn missing_engine_is_distinct_from_diagnostics_and_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);

    let missing = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(missing.code, Some(3));
    assert_eq!(missing.stdout, "");
    assert_eq!(
        missing.stderr,
        "inspect: package '.': missing local engine 'tsc' under target root\n"
    );
    assert!(missing.invocations.is_empty());

    install_engine(&target, "", "tsc");
    let missing_tsrs = run_inspect(&scratch, &target, &["--engine", "tsrs"], "", "", 0);
    assert_eq!(missing_tsrs.code, Some(3));
    assert_eq!(missing_tsrs.stdout, "");
    assert_eq!(
        missing_tsrs.stderr,
        "inspect: package '.': missing local engine 'tsrs' under target root\n"
    );
    assert!(missing_tsrs.invocations.is_empty());
}

#[test]
fn unexpected_engine_exit_is_an_engine_error() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 2);
    assert_eq!(run.code, Some(4));
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "inspect: package '.': engine 'tsc' failed (exit 2)\n"
    );
    assert_eq!(run.invocations.len(), 1);
    assert_tsc_args(&run.invocations[0], &target);
}

#[test]
fn package_json_workspaces_support_globs_excludes_and_spaces() {
    let scratch = Scratch::new();
    let target = scratch.join("workspace root with space");
    write_file(
        &target.join("package.json"),
        "{\n  \"private\": true,\n  \"workspaces\": [\"apps/*\", \"packages/*\", \"!packages/ignored\"]\n}\n",
    );
    make_package(&target.join("apps/api"));
    make_package(&target.join("packages/my lib"));
    make_package(&target.join("packages/ignored"));
    write_file(&target.join("packages/no-ts/package.json"), "{}\n");
    write_file(&target.join("packages/no-pkg/tsconfig.json"), "{}\n");
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        run.stdout,
        "apps/api [tsc]: clean\npackages/my lib [tsc]: clean\n"
    );
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 2);
    let canonical = fs::canonicalize(&target).unwrap();
    let cwds: Vec<String> = run.invocations.iter().map(|i| i.cwd.clone()).collect();
    assert_eq!(
        cwds,
        vec![
            canonical.join("apps/api").to_string_lossy().into_owned(),
            canonical
                .join("packages/my lib")
                .to_string_lossy()
                .into_owned(),
        ]
    );
    for inv in &run.invocations {
        assert_tsc_args(inv, &target);
    }
}

#[test]
fn pnpm_and_object_workspaces_support_globstar_and_local_binaries() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\n  \"workspaces\": { \"packages\": [\"libs/*\"] }\n}\n",
    );
    write_file(
        &target.join("pnpm-workspace.yaml"),
        "# workspace members\npackages:\n  - 'apps/**'\n  - \"!apps/nested/skip\"\n",
    );
    make_package(&target.join("apps/nested/api"));
    make_package(&target.join("apps/nested/skip"));
    make_package(&target.join("apps/.hidden"));
    make_package(&target.join("apps/nested/node_modules/inside"));
    make_package(&target.join("libs/core"));
    install_engine(&target, "", "tsc");
    install_engine(&target, "libs/core", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        run.stdout,
        "apps/nested/api [tsc]: clean\nlibs/core [tsc]: clean\n"
    );
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 2);
    let canonical = fs::canonicalize(&target).unwrap();
    let cwds: Vec<String> = run.invocations.iter().map(|i| i.cwd.clone()).collect();
    assert_eq!(
        cwds,
        vec![
            canonical
                .join("apps/nested/api")
                .to_string_lossy()
                .into_owned(),
            canonical.join("libs/core").to_string_lossy().into_owned(),
        ]
    );
    for inv in &run.invocations {
        assert_tsc_args(inv, &target);
    }
}

#[test]
fn usage_and_discovery_errors_are_distinct() {
    let scratch = Scratch::new();
    let empty = scratch.join("empty");
    fs::create_dir_all(&empty).unwrap();

    let no_target = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .output()
        .unwrap();
    assert_eq!(no_target.status.code(), Some(2));
    assert_eq!(String::from_utf8(no_target.stdout).unwrap(), "");
    assert_eq!(
        String::from_utf8(no_target.stderr).unwrap(),
        "inspect: missing required --target <DIR>\n"
    );

    let bad_engine = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&empty)
        .arg("--engine")
        .arg("other")
        .output()
        .unwrap();
    assert_eq!(bad_engine.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(bad_engine.stderr).unwrap(),
        "inspect: unsupported engine 'other' (expected tsc, tsrs, eslint, vp-lint, vp-fmt, fallow-dupes, fallow-dead-code, fallow-complexity, typos, harper, or languagetool)\n"
    );

    let unknown = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--bogus")
        .output()
        .unwrap();
    assert_eq!(unknown.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(unknown.stderr).unwrap(),
        "inspect: unknown option '--bogus'\n"
    );

    let missing_path = scratch.join("does-not-exist");
    let missing = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&missing_path)
        .output()
        .unwrap();
    assert_eq!(missing.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(missing.stderr).unwrap(),
        format!(
            "inspect: target directory not found: '{}'\n",
            missing_path.display()
        )
    );

    let no_packages = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&empty)
        .output()
        .unwrap();
    assert_eq!(no_packages.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(no_packages.stderr).unwrap(),
        "inspect: no inspectable packages found under target (need package.json and tsconfig.json)\n"
    );
}

#[test]
fn temp_dir_inside_target_is_not_used() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");
    let inside_tmp = target.join("tmp");
    fs::create_dir_all(&inside_tmp).unwrap();
    let log = scratch.join("engine.log");
    let before = snapshot(&target);
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&target)
        .env("INSPECT_TEST_LOG", &log)
        .env("INSPECT_FAKE_STDOUT", "")
        .env("INSPECT_FAKE_STDERR", "")
        .env("INSPECT_FAKE_EXIT", "0")
        .env("TMPDIR", &inside_tmp)
        .output()
        .unwrap();
    let after = snapshot(&target);
    assert_eq!(before, after, "inspect changed the target tree");
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "inspect: package '.': engine 'tsc' failed (cannot create temporary build info directory: system temporary directory is inside target root)\n"
    );
    assert!(!log.exists());
}

#[test]
fn relative_tmpdir_is_canonicalized_before_engine_runs() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");

    let caller = scratch.join("caller");
    let relative_tmp = caller.join("reltmp");
    fs::create_dir_all(&relative_tmp).unwrap();
    let log = scratch.join("relative-engine.log");
    let before = snapshot(&target);
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .current_dir(&caller)
        .arg("--target")
        .arg(&target)
        .env("INSPECT_TEST_LOG", &log)
        .env("INSPECT_FAKE_STDOUT", "")
        .env("INSPECT_FAKE_STDERR", "")
        .env("INSPECT_FAKE_EXIT", "0")
        .env("TMPDIR", "reltmp")
        .output()
        .unwrap();
    let after = snapshot(&target);
    assert_eq!(before, after, "inspect changed the target tree");
    assert_eq!(output.status.code(), Some(0));
    assert_eq!(
        String::from_utf8(output.stdout).unwrap(),
        ". [tsc]: clean\n"
    );
    assert_eq!(String::from_utf8(output.stderr).unwrap(), "");
    let invocations = parse_invocations(&fs::read_to_string(&log).unwrap());
    assert_eq!(invocations.len(), 1);
    assert_tsc_args(&invocations[0], &target);
    assert!(Path::new(&invocations[0].args[7]).is_absolute());
    assert!(!target.join("reltmp").exists());

    let missing_log = scratch.join("missing-engine.log");
    let before = snapshot(&target);
    let missing = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .current_dir(&caller)
        .arg("--target")
        .arg(&target)
        .env("INSPECT_TEST_LOG", &missing_log)
        .env("TMPDIR", "missing-reltmp")
        .output()
        .unwrap();
    let after = snapshot(&target);
    assert_eq!(
        before, after,
        "inspect changed the target tree on temp failure"
    );
    assert_eq!(missing.status.code(), Some(4));
    assert_eq!(String::from_utf8(missing.stdout).unwrap(), "");
    let missing_stderr = String::from_utf8(missing.stderr).unwrap();
    assert!(
        missing_stderr.starts_with(
            "inspect: package '.': engine 'tsc' failed (cannot create temporary build info directory: "
        ),
        "stderr was: {missing_stderr}"
    );
    assert!(!missing_log.exists());
}

#[test]
fn tsc_exit_two_with_ts_diagnostics_is_a_diagnostic() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_file(
        &target.join("src/index.ts"),
        "const value: number = 'wrong';\n",
    );
    install_engine(&target, "", "tsc");

    let run = run_inspect(
        &scratch,
        &target,
        &[],
        "src/index.ts(1,7): error TS2322: Type 'string' is not assignable to type 'number'.\n",
        "",
        2,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        ". [tsc]: diagnostics (exit 2)\nsrc/index.ts(1,7): error TS2322: Type 'string' is not assignable to type 'number'.\n"
    );
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_tsc_args(&run.invocations[0], &target);
}

#[test]
fn workspace_exclude_root_does_not_prune_members() {
    let scratch = Scratch::new();
    for (case, patterns) in [
        ("members", "[\"apps/*\", \"!.\"]"),
        ("root-and-members", "[\".\", \"apps/*\", \"!.\"]"),
    ] {
        let target = scratch.join(case);
        write_file(
            &target.join("package.json"),
            &format!("{{\"workspaces\":{patterns}}}\n"),
        );
        write_file(&target.join("tsconfig.json"), "{}\n");
        make_package(&target.join("apps/api"));
        install_engine(&target, "", "tsc");

        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        assert_eq!(run.code, Some(0), "case {case}");
        assert_eq!(run.stdout, "apps/api [tsc]: clean\n", "case {case}");
        assert_eq!(run.stderr, "", "case {case}");
        assert_eq!(run.invocations.len(), 1, "case {case}");
        assert_eq!(
            run.invocations[0].cwd,
            fs::canonicalize(&target)
                .unwrap()
                .join("apps/api")
                .to_string_lossy(),
            "case {case}"
        );
    }
}

#[test]
fn absolute_workspace_pattern_is_rejected_before_engine_runs() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"workspaces\":[\"/tmp/outside\"]}\n",
    );
    make_package(&target.join("tmp/outside"));
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(2));
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        "inspect: workspace pattern must be relative to target root: '/tmp/outside'\n"
    );
    assert!(run.invocations.is_empty());
}

#[test]
fn pnpm_nested_packages_key_does_not_shadow_top_level() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("package.json"), "{}\n");
    write_file(
        &target.join("pnpm-workspace.yaml"),
        "tooling:\n  packages:\n    - 'nested/*'\npackages:\n  - 'apps/*'\n",
    );
    make_package(&target.join("nested/thing"));
    make_package(&target.join("apps/api"));
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, "apps/api [tsc]: clean\n");
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_eq!(
        run.invocations[0].cwd,
        fs::canonicalize(&target)
            .unwrap()
            .join("apps/api")
            .to_string_lossy()
    );
}

#[test]
fn pnpm_settings_without_packages_key_do_not_declare_members() {
    let scratch = Scratch::new();
    let settings = "# install settings\nallowBuilds:\n  esbuild: true\noverrides:\n  packages: 1.0.0\nonlyBuiltDependencies:\n  - esbuild\ncatalogs:\n  react18:\n    react: ^18.0.0\n";
    for (case, yaml, manifest, member, expected) in [
        ("settings", settings, "{}\n", ".", ". [tsc]: clean\n"),
        (
            "comments",
            "# no settings\n",
            "{}\n",
            ".",
            ". [tsc]: clean\n",
        ),
        ("empty", "", "{}\n", ".", ". [tsc]: clean\n"),
        (
            "package-json-members",
            settings,
            "{\"workspaces\":[\"apps/*\"]}\n",
            "apps/api",
            "apps/api [tsc]: clean\n",
        ),
    ] {
        let target = scratch.join(case);
        make_package(&target);
        write_file(&target.join("package.json"), manifest);
        write_file(&target.join("pnpm-workspace.yaml"), yaml);
        make_package(&target.join("apps/api"));
        install_engine(&target, "", "tsc");

        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        assert_eq!(run.stderr, "", "case {case}");
        assert_eq!(run.stdout, expected, "case {case}");
        assert_eq!(run.code, Some(0), "case {case}");
        assert_eq!(run.invocations.len(), 1, "case {case}");
        assert_eq!(
            Path::new(&run.invocations[0].cwd),
            fs::canonicalize(target.join(member)).unwrap(),
            "case {case}"
        );
    }
}

#[test]
fn pnpm_quoted_or_spaced_packages_key_declares_members() {
    let scratch = Scratch::new();
    for (case, key) in [
        ("double-quoted", "\"packages\":"),
        ("single-quoted", "'packages':"),
        ("spaced", "packages :"),
    ] {
        let target = scratch.join(case);
        make_package(&target);
        write_file(
            &target.join("pnpm-workspace.yaml"),
            &format!("{key}\n  - 'apps/*'\n"),
        );
        make_package(&target.join("apps/api"));
        install_engine(&target, "", "tsc");

        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        assert_eq!(run.stderr, "", "case {case}");
        assert_eq!(run.stdout, "apps/api [tsc]: clean\n", "case {case}");
        assert_eq!(run.code, Some(0), "case {case}");
        assert_eq!(run.invocations.len(), 1, "case {case}");
    }
}

#[test]
fn pnpm_empty_or_malformed_packages_key_is_rejected() {
    let scratch = Scratch::new();
    let no_packages =
        "no inspectable packages found under target (need package.json and tsconfig.json)";
    for (case, yaml, reason) in [
        ("empty", "packages:\n", None),
        (
            "empty-before-settings",
            "packages:\nallowBuilds:\n  esbuild: true\n",
            None,
        ),
        (
            "inline",
            "packages: ['apps/*']\n",
            Some("line 1: only a block list is supported"),
        ),
        (
            "mapping",
            "packages:\n  apps: true\n",
            Some("line 2: expected a list item"),
        ),
    ] {
        let target = scratch.join(case);
        make_package(&target);
        let pnpm_workspace = target.join("pnpm-workspace.yaml");
        write_file(&pnpm_workspace, yaml);
        install_engine(&target, "", "tsc");

        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        let expected = match reason {
            None => format!("inspect: {no_packages}\n"),
            Some(reason) => format!(
                "inspect: invalid '{}' {reason}\n",
                fs::canonicalize(&pnpm_workspace).unwrap().display()
            ),
        };
        assert_eq!(run.stderr, expected, "case {case}");
        assert_eq!(run.stdout, "", "case {case}");
        assert_eq!(run.code, Some(2), "case {case}");
        assert!(run.invocations.is_empty(), "case {case}");
    }
}

#[test]
fn escaping_manifest_symlinks_are_rejected() {
    let scratch = Scratch::new();
    let outside = scratch.join("outside.json");
    write_file(&outside, "{}\n");
    for manifest in ["package.json", "tsconfig.json"] {
        let target = scratch.join(format!("target-{}", manifest.replace('.', "-")));
        if manifest == "package.json" {
            fs::create_dir_all(&target).unwrap();
            symlink(&outside, target.join("package.json")).unwrap();
            write_file(&target.join("tsconfig.json"), "{}\n");
        } else {
            write_file(&target.join("package.json"), "{}\n");
            symlink(&outside, target.join("tsconfig.json")).unwrap();
        }
        install_engine(&target, "", "tsc");

        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        assert_eq!(run.code, Some(2), "manifest {manifest}");
        assert_eq!(run.stdout, "", "manifest {manifest}");
        assert_eq!(
            run.stderr,
            format!(
                "inspect: package manifest resolves outside target root: '{}'\n",
                fs::canonicalize(&target).unwrap().join(manifest).display()
            ),
            "manifest {manifest}"
        );
        assert!(run.invocations.is_empty(), "manifest {manifest}");
    }
}

#[test]
fn root_workspace_files_are_validated_before_reading() {
    let scratch = Scratch::new();
    let outside = scratch.join("outside-workspace");
    fs::create_dir_all(&outside).unwrap();
    write_file(
        &outside.join("package.json"),
        "{\"workspaces\":[\"apps/*\"]}\n",
    );
    write_file(
        &outside.join("pnpm-workspace.yaml"),
        "packages:\n  - 'apps/*'\n",
    );

    let package_case = scratch.join("root-package-symlink");
    fs::create_dir_all(&package_case).unwrap();
    symlink(
        outside.join("package.json"),
        package_case.join("package.json"),
    )
    .unwrap();
    make_package(&package_case.join("apps/api"));
    install_engine(&package_case, "", "tsc");
    let run = run_inspect(&scratch, &package_case, &[], "", "", 0);
    assert_eq!(run.code, Some(2));
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        format!(
            "inspect: package manifest resolves outside target root: '{}'\n",
            fs::canonicalize(&package_case)
                .unwrap()
                .join("package.json")
                .display()
        )
    );
    assert!(run.invocations.is_empty());

    let pnpm_case = scratch.join("root-pnpm-symlink");
    write_file(&pnpm_case.join("package.json"), "{}\n");
    symlink(
        outside.join("pnpm-workspace.yaml"),
        pnpm_case.join("pnpm-workspace.yaml"),
    )
    .unwrap();
    make_package(&pnpm_case.join("apps/api"));
    install_engine(&pnpm_case, "", "tsc");
    let run = run_inspect(&scratch, &pnpm_case, &[], "", "", 0);
    assert_eq!(run.code, Some(2));
    assert_eq!(run.stdout, "");
    assert_eq!(
        run.stderr,
        format!(
            "inspect: pnpm-workspace.yaml resolves outside target root: '{}'\n",
            fs::canonicalize(&pnpm_case)
                .unwrap()
                .join("pnpm-workspace.yaml")
                .display()
        )
    );
    assert!(run.invocations.is_empty());

    let internal_case = scratch.join("root-pnpm-internal");
    write_file(&internal_case.join("package.json"), "{}\n");
    write_file(
        &internal_case.join("config/workspaces.yaml"),
        "packages:\n  - 'apps/*'\n",
    );
    symlink(
        internal_case.join("config/workspaces.yaml"),
        internal_case.join("pnpm-workspace.yaml"),
    )
    .unwrap();
    make_package(&internal_case.join("apps/api"));
    install_engine(&internal_case, "", "tsc");
    let run = run_inspect(&scratch, &internal_case, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, "apps/api [tsc]: clean\n");
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
}

#[test]
fn json_decodes_valid_surrogate_pairs_in_metadata_and_workspaces() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"description\":\"rocket \\ud83d\\ude80\",\"workspaces\":[\"apps/\\ud83d\\ude80 app\"]}\n",
    );
    make_package(&target.join("apps/🚀 app"));
    install_engine(&target, "", "tsc");

    let run = run_inspect(&scratch, &target, &[], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, "apps/🚀 app [tsc]: clean\n");
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_eq!(
        run.invocations[0].cwd,
        fs::canonicalize(&target)
            .unwrap()
            .join("apps/🚀 app")
            .to_string_lossy()
    );
}

#[test]
fn json_rejects_unpaired_and_malformed_surrogates() {
    let scratch = Scratch::new();
    let cases = [
        ("\"\\ud83d\"", "unpaired high surrogate"),
        ("\"\\ude80\"", "unpaired low surrogate"),
        ("\"\\ud83d\\u0041\"", "invalid low surrogate"),
        ("\"\\ud83d\\ude8\"", "invalid unicode escape 'de8\"'"),
        ("\"\\ud83d\\udeG0\"", "invalid unicode escape 'deG0'"),
    ];
    for (index, (metadata, error)) in cases.iter().enumerate() {
        let target = scratch.join(format!("target-{index}"));
        write_file(
            &target.join("package.json"),
            &format!("{{\"description\":{metadata}}}\n"),
        );
        write_file(&target.join("tsconfig.json"), "{}\n");
        install_engine(&target, "", "tsc");
        let run = run_inspect(&scratch, &target, &[], "", "", 0);
        assert_eq!(run.code, Some(2), "metadata {metadata}");
        assert_eq!(run.stdout, "", "metadata {metadata}");
        assert_eq!(
            run.stderr,
            format!(
                "inspect: cannot parse '{}': {error}\n",
                fs::canonicalize(&target)
                    .unwrap()
                    .join("package.json")
                    .display()
            ),
            "metadata {metadata}"
        );
        assert!(run.invocations.is_empty(), "metadata {metadata}");
    }
}

#[test]
fn eslint_clean_package_runs_local_binary_per_package() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");

    let run = run_inspect(&scratch, &target, &["--engine", "eslint"], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, ". [eslint]: clean\n");
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_eq!(
        run.invocations[0].cwd,
        fs::canonicalize(&target).unwrap().to_string_lossy()
    );
    assert_eq!(run.invocations[0].args, vec![".".to_string()]);
}

#[test]
fn eslint_warnings_with_exit_zero_are_findings_and_preserve_text() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");
    let warnings = "src/a.ts\n  1:2  warning  Unexpected any  @typescript-eslint/no-explicit-any\n\n\u{2716} 1 problem (0 errors, 1 warning)\n";

    let run = run_inspect(&scratch, &target, &["--engine", "eslint"], warnings, "", 0);
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        format!(". [eslint]: findings (exit 0)\n{warnings}")
    );
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
}

#[test]
fn eslint_exit_one_is_findings_and_forwards_stderr() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");
    let errors = "src/a.ts\n  2:3  error  Disallowed call  no-restricted-syntax\n";

    let run = run_inspect(
        &scratch,
        &target,
        &["--engine", "eslint"],
        errors,
        "eslint note\n",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        format!(". [eslint]: findings (exit 1)\n{errors}")
    );
    assert_eq!(run.stderr, "eslint note\n");
}

#[test]
fn vp_lint_invokes_local_vp_with_lint_dot_per_package() {
    let scratch = Scratch::new();
    let target = scratch.join("workspace");
    write_file(
        &target.join("package.json"),
        "{\"workspaces\":[\"apps/*\"]}\n",
    );
    make_package(&target.join("apps/one"));
    make_package(&target.join("apps/two"));
    install_engine(&target, "", "vp");

    let run = run_inspect(&scratch, &target, &["--engine", "vp-lint"], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        run.stdout,
        "apps/one [vp-lint]: clean\napps/two [vp-lint]: clean\n"
    );
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 2);
    let canonical = fs::canonicalize(&target).unwrap();
    let cwds: Vec<String> = run.invocations.iter().map(|i| i.cwd.clone()).collect();
    assert_eq!(
        cwds,
        vec![
            canonical.join("apps/one").to_string_lossy().into_owned(),
            canonical.join("apps/two").to_string_lossy().into_owned(),
        ]
    );
    for inv in &run.invocations {
        assert_eq!(inv.args, vec!["lint".to_string(), ".".to_string()]);
    }
}

#[test]
fn vp_lint_warnings_with_exit_zero_are_findings_not_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");

    let warning = "src/a.ts:1:2 warning unusedVar (no-unused-vars)\n";
    let run = run_inspect(&scratch, &target, &["--engine", "vp-lint"], warning, "", 0);
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        format!(". [vp-lint]: findings (exit 0)\n{warning}")
    );
    assert_eq!(run.stderr, "");

    let exit_one = run_inspect(&scratch, &target, &["--engine", "vp-lint"], warning, "", 1);
    assert_eq!(exit_one.code, Some(1));
    assert_eq!(
        exit_one.stdout,
        format!(". [vp-lint]: findings (exit 1)\n{warning}")
    );
    assert_eq!(exit_one.stderr, "");
}

#[test]
fn vp_lint_recognizes_clean_summary_timing_ansi_and_plural_forms() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    let cases = [
        (
            "Found 0 warnings and 0 errors.\nFinished in 5ms on 1 file with 90 rules.\n",
            "",
        ),
        (
            "\u{1b}[1mFound 0 warnings and 0 errors.\u{1b}[0m\n\u{1b}[2mFinished in 12ms on 3 files with 90 rules using 4 threads.\u{1b}[0m\n",
            "vite-plus: loaded config\n",
        ),
        (
            "Found 0 warnings and 0 errors.\nFinished in 1.2s on 2 files with 90 rules (8 threads).\n",
            "",
        ),
    ];
    for (stdout, stderr) in cases {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "vp-lint"],
            stdout,
            stderr,
            0,
        );
        assert_eq!(run.code, Some(0), "stdout {stdout:?}");
        assert_eq!(
            run.stdout,
            format!(". [vp-lint]: clean\n{stdout}"),
            "stdout {stdout:?}"
        );
        assert_eq!(run.stderr, stderr, "stdout {stdout:?}");
    }
}

#[test]
fn vp_lint_clean_summary_does_not_mask_preceding_findings() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");

    let outputs = [
        "src/a.ts:1:1 warning unexpected var\nFound 0 warnings and 0 errors.\nFinished in 5ms on 1 file with 90 rules.\n",
        "src/a.ts:1:1 warning unexpected var\nFound 1 warning and 0 errors.\nFinished in 5ms on 1 file with 90 rules.\n",
    ];
    for output in outputs {
        let run = run_inspect(&scratch, &target, &["--engine", "vp-lint"], output, "", 0);
        assert_eq!(run.code, Some(1), "output {output:?}");
        assert_eq!(
            run.stdout,
            format!(". [vp-lint]: findings (exit 0)\n{output}"),
            "output {output:?}"
        );
        assert_eq!(run.stderr, "", "output {output:?}");
    }
}

#[test]
fn eslint_exit_zero_informational_stderr_is_clean_but_warnings_still_findings() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");
    let info = "(node:12345) ExperimentalWarning: Strip Types is an experimental feature\n";

    let clean = run_inspect(&scratch, &target, &["--engine", "eslint"], "", info, 0);
    assert_eq!(clean.code, Some(0));
    assert_eq!(clean.stdout, ". [eslint]: clean\n");
    assert_eq!(clean.stderr, info);

    let warnings = "src/a.ts\n  1:2  warning  Unexpected any  @typescript-eslint/no-explicit-any\n";
    let findings = run_inspect(
        &scratch,
        &target,
        &["--engine", "eslint"],
        warnings,
        info,
        0,
    );
    assert_eq!(findings.code, Some(1));
    assert_eq!(
        findings.stdout,
        format!(". [eslint]: findings (exit 0)\n{warnings}")
    );
    assert_eq!(findings.stderr, info);
}

#[test]
fn exit_one_empty_and_stderr_only_errors_are_engine_failures() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");
    install_engine(&target, "", "vp");

    let cases = [
        ("eslint", "", "", "inspect: package '.': engine 'eslint' failed (exit 1)\n"),
        (
            "eslint",
            "",
            "SyntaxError: Cannot use import statement outside a module\n",
            "inspect: package '.': engine 'eslint' failed (exit 1)\nSyntaxError: Cannot use import statement outside a module\n",
        ),
        (
            "vp-lint",
            "",
            "Error: Failed to parse oxlint configuration: invalid JSON\n",
            "inspect: package '.': engine 'vp-lint' failed (exit 1)\nError: Failed to parse oxlint configuration: invalid JSON\n",
        ),
        (
            "vp-lint",
            "",
            "vite-plus: loaded config\n",
            "inspect: package '.': engine 'vp-lint' failed (exit 1)\nvite-plus: loaded config\n",
        ),
    ];
    for (engine, stdout, stderr, expected_stderr) in cases {
        let run = run_inspect(&scratch, &target, &["--engine", engine], stdout, stderr, 1);
        assert_eq!(run.code, Some(4), "engine {engine} stderr {stderr:?}");
        assert_eq!(run.stdout, stdout, "engine {engine} stderr {stderr:?}");
        assert_eq!(
            run.stderr, expected_stderr,
            "engine {engine} stderr {stderr:?}"
        );
    }

    let vp_failure_text = "Error: Failed to parse oxlint configuration: invalid JSON\n";
    let finding = "src/a.ts:1:1 error unexpected var\n";
    let contradictory = run_inspect(
        &scratch,
        &target,
        &["--engine", "vp-lint"],
        finding,
        vp_failure_text,
        1,
    );
    assert_eq!(contradictory.code, Some(4));
    assert_eq!(contradictory.stdout, finding);
    assert_eq!(
        contradictory.stderr,
        format!("inspect: package '.': engine 'vp-lint' failed (exit 1)\n{vp_failure_text}")
    );

    let clean_summary =
        "Found 0 warnings and 0 errors.\nFinished in 5ms on 1 file with 90 rules.\n";
    let exit_zero_failure = run_inspect(
        &scratch,
        &target,
        &["--engine", "vp-lint"],
        clean_summary,
        vp_failure_text,
        0,
    );
    assert_eq!(exit_zero_failure.code, Some(4));
    assert_eq!(exit_zero_failure.stdout, clean_summary);
    assert_eq!(
        exit_zero_failure.stderr,
        format!("inspect: package '.': engine 'vp-lint' failed (exit 0)\n{vp_failure_text}")
    );

    let actual_finding = run_inspect(
        &scratch,
        &target,
        &["--engine", "vp-lint"],
        finding,
        "vite-plus: loaded config\n",
        1,
    );
    assert_eq!(actual_finding.code, Some(1));
    assert_eq!(
        actual_finding.stdout,
        format!(". [vp-lint]: findings (exit 1)\n{finding}")
    );
    assert_eq!(actual_finding.stderr, "vite-plus: loaded config\n");
}

#[test]
fn lint_missing_and_failed_engines_are_distinct_and_contained() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);

    let missing_eslint = run_inspect(&scratch, &target, &["--engine", "eslint"], "", "", 0);
    assert_eq!(missing_eslint.code, Some(3));
    assert_eq!(missing_eslint.stdout, "");
    assert_eq!(
        missing_eslint.stderr,
        "inspect: package '.': missing local engine 'eslint' under target root\n"
    );
    assert!(missing_eslint.invocations.is_empty());

    let missing_vp = run_inspect(&scratch, &target, &["--engine", "vp-lint"], "", "", 0);
    assert_eq!(missing_vp.code, Some(3));
    assert_eq!(missing_vp.stdout, "");
    assert_eq!(
        missing_vp.stderr,
        "inspect: package '.': missing local engine 'vp' under target root\n"
    );
    assert!(missing_vp.invocations.is_empty());

    install_engine(&target, "", "eslint");
    install_engine(&target, "", "vp");
    let failed = run_inspect(
        &scratch,
        &target,
        &["--engine", "eslint"],
        "fatal config detail\n",
        "eslint crash\n",
        2,
    );
    assert_eq!(failed.code, Some(4));
    assert_eq!(failed.stdout, "fatal config detail\n");
    assert_eq!(
        failed.stderr,
        "inspect: package '.': engine 'eslint' failed (exit 2)\neslint crash\n"
    );

    let failed_vp = run_inspect(&scratch, &target, &["--engine", "vp-lint"], "", "", 2);
    assert_eq!(failed_vp.code, Some(4));
    assert_eq!(failed_vp.stdout, "");
    assert_eq!(
        failed_vp.stderr,
        "inspect: package '.': engine 'vp-lint' failed (exit 2)\n"
    );

    let outside = scratch.join("outside-eslint");
    write_file(&outside, "#!/bin/sh\nexit 0\n");
    let other = scratch.join("outside-target");
    make_package(&other);
    fs::create_dir_all(other.join("node_modules/.bin")).unwrap();
    symlink(&outside, other.join("node_modules/.bin/eslint")).unwrap();
    let escaped = run_inspect(&scratch, &other, &["--engine", "eslint"], "", "", 0);
    assert_eq!(escaped.code, Some(4));
    assert_eq!(escaped.stdout, "");
    assert_eq!(
        escaped.stderr,
        "inspect: package '.': engine 'eslint' resolves outside target root\n"
    );
    assert!(escaped.invocations.is_empty());
}

const VP_FMT_NOTE: &str = "note: You are running `vp fmt` as a Vite+ built-in command.\n";

#[test]
fn vp_fmt_runs_only_the_read_only_check_per_package() {
    let scratch = Scratch::new();
    let target = scratch.join("workspace");
    write_file(
        &target.join("package.json"),
        "{\"workspaces\":[\"apps/*\"]}\n",
    );
    make_package(&target.join("apps/one"));
    make_package(&target.join("apps/two"));
    install_engine(&target, "", "vp");

    let run = run_inspect(&scratch, &target, &["--engine", "vp-fmt"], "", "", 0);
    assert_eq!(run.code, Some(0), "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "apps/one [vp-fmt]: clean\napps/two [vp-fmt]: clean\n"
    );
    assert_eq!(run.stderr, "");
    let canonical = fs::canonicalize(&target).unwrap();
    let expected: Vec<Invocation> = ["apps/one", "apps/two"]
        .iter()
        .map(|package| Invocation {
            cwd: canonical.join(package).to_string_lossy().into_owned(),
            args: vec!["fmt".to_string(), "--check".to_string(), ".".to_string()],
        })
        .collect();
    assert_eq!(run.invocations, expected);
}

#[test]
fn vp_fmt_success_summary_and_informational_stderr_are_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    for stdout in [
        "",
        "Checking formatting...\n\nAll matched files use the correct format.\nFinished in 109ms on 376 files using 14 threads.\n",
        "Checking formatting...\n\n\u{1b}[32mAll matched files use the correct format.\u{1b}[0m\nFinished in 1.2s on 1 file using 1 thread.\n",
    ] {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "vp-fmt"],
            stdout,
            VP_FMT_NOTE,
            0,
        );
        assert_eq!(run.code, Some(0), "stdout {stdout:?}: {}", run.stderr);
        assert_eq!(run.stdout, format!(". [vp-fmt]: clean\n{stdout}"));
        assert_eq!(run.stderr, VP_FMT_NOTE, "stdout {stdout:?}");
    }
}

#[test]
fn vp_fmt_unformatted_files_are_findings_at_exit_zero_or_one() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    write_file(&target.join("src/a.ts"), "const a = 1\n");
    let stdout = "Checking formatting...\n\nsrc/a.ts (0ms)\n\nFormat issues found in above 1 file. Run without `--check` to fix.\nFinished in 110ms on 2 files using 14 threads.\n";
    for exit in [0, 1] {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "vp-fmt"],
            stdout,
            VP_FMT_NOTE,
            exit,
        );
        assert_eq!(run.code, Some(1), "exit {exit}: {}", run.stderr);
        assert_eq!(
            run.stdout,
            format!(". [vp-fmt]: findings (exit {exit})\n{stdout}")
        );
        assert_eq!(run.stderr, VP_FMT_NOTE, "exit {exit}");
    }
}

#[test]
fn vp_fmt_output_without_unformatted_files_is_a_failure() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);

    let missing = run_inspect(&scratch, &target, &["--engine", "vp-fmt"], "", "", 0);
    assert_eq!(missing.code, Some(3), "{}", missing.stderr);
    assert_eq!(missing.stdout, "");
    assert_eq!(
        missing.stderr,
        "inspect: package '.': missing local engine 'vp' under target root\n"
    );
    assert!(missing.invocations.is_empty());

    install_engine(&target, "", "vp");
    write_file(&target.join("src/a.ts"), "const a = 1\n");
    let clean = "Checking formatting...\n\nAll matched files use the correct format.\nFinished in 1ms on 1 file using 1 thread.\n";
    let files = "Checking formatting...\n\nsrc/a.ts (0ms)\n";
    let cases = [
        ("", "", 1),
        ("", "Failed to load configuration file.\n", 1),
        ("Checking formatting...\n", "", 1),
        ("Invalid option in vite.config.ts\n", "", 1),
        (clean, "", 1),
        (files, "Error: worker crashed\n", 1),
        (files, "", 2),
        ("", "unknown option\n", 2),
        ("Checking formatting...\n", "", 0),
        ("unexpected output\n", "", 0),
        (clean, "Error: worker crashed\n", 0),
    ];
    for (stdout, stderr, exit) in cases {
        let case = format!("stdout {stdout:?} stderr {stderr:?} exit {exit}");
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "vp-fmt"],
            stdout,
            stderr,
            exit,
        );
        assert_eq!(run.code, Some(4), "{case}");
        assert_eq!(run.stdout, stdout, "{case}");
        assert_eq!(
            run.stderr,
            format!("inspect: package '.': engine 'vp-fmt' failed (exit {exit})\n{stderr}"),
            "{case}"
        );
    }
}

#[test]
fn vp_fmt_rejects_configuration_failures() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    write_file(&target.join("a.ts"), "const a = 1\n");
    for (stdout, stderr, exit) in [
        ("", "Failed to load configuration file.\n", 0),
        ("a.ts\n", "Failed to load configuration file.\n", 1),
        ("Failed to load configuration (12ms)\n", "", 1),
    ] {
        let case = format!("stdout {stdout:?} stderr {stderr:?} exit {exit}");
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "vp-fmt"],
            stdout,
            stderr,
            exit,
        );
        assert_eq!(run.code, Some(4), "{case}");
        assert_eq!(run.stdout, stdout, "{case}");
        assert_eq!(
            run.stderr,
            format!("inspect: package '.': engine 'vp-fmt' failed (exit {exit})\n{stderr}"),
            "{case}"
        );
    }
}

#[test]
fn vp_fmt_matches_whole_failure_words_on_stderr() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    let summary = "Checking formatting...\n\nAll matched files use the correct format.\nFinished in 1ms on 1 file using 1 thread.\n";
    let args = ["--engine", "vp-fmt"];
    let info = "info: cache invalidated\ninfo: failover disabled\n";
    for stdout in ["", summary] {
        let run = run_inspect(&scratch, &target, &args, stdout, info, 0);
        assert_eq!(run.code, Some(0), "stdout {stdout:?}: {}", run.stderr);
        assert_eq!(run.stdout, format!(". [vp-fmt]: clean\n{stdout}"));
        assert_eq!(run.stderr, info, "stdout {stdout:?}");
    }
    for stderr in [
        "invalid config\n",
        "vp: cannot read vite.config.ts\n",
        "Can't open file\n",
        "Config file not found.\n",
        "Request timed out\n",
        "Uncaught AggregateError: load\n",
    ] {
        let run = run_inspect(&scratch, &target, &args, summary, stderr, 0);
        assert_eq!(run.code, Some(4), "{stderr:?}");
        assert_eq!(run.stdout, summary, "{stderr:?}");
        assert_eq!(
            run.stderr,
            format!("inspect: package '.': engine 'vp-fmt' failed (exit 0)\n{stderr}")
        );
    }
}

#[test]
fn vp_fmt_accepts_existing_files_without_durations() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    for name in ["my file.ts", ".prettierrc"] {
        write_file(&target.join(name), "{}\n");
        let stdout = format!("{name}\n");
        let run = run_inspect(&scratch, &target, &["--engine", "vp-fmt"], &stdout, "", 1);
        assert_eq!(run.code, Some(1), "{name}: {}", run.stderr);
        assert_eq!(
            run.stdout,
            format!(". [vp-fmt]: findings (exit 1)\n{stdout}")
        );
        assert_eq!(run.stderr, "", "{name}");
    }
}

#[test]
fn fallow_engines_pass_native_json_flags_and_forward_clean_output() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let common = [
        "--format",
        "json",
        "--fail-on-issues",
        "--no-cache",
        "--root",
        ".",
        "--quiet",
    ];
    let cases: [(&str, Vec<&str>, &str); 3] = [
        (
            "fallow-dupes",
            std::iter::once("dupes").chain(common).collect(),
            "{\"kind\":\"dupes\",\"clone_groups\":[]}\n",
        ),
        (
            "fallow-dead-code",
            std::iter::once("dead-code").chain(common).collect(),
            "{\"kind\":\"dead-code\",\"total_issues\":0}\n",
        ),
        (
            "fallow-complexity",
            std::iter::once("health")
                .chain(std::iter::once("--complexity"))
                .chain(common)
                .collect(),
            "{\"kind\":\"health\",\"findings\":[]}\n",
        ),
    ];
    let cwd = fs::canonicalize(&target)
        .unwrap()
        .to_string_lossy()
        .into_owned();
    for (engine, expected_args, json) in cases {
        let run = run_inspect(&scratch, &target, &["--engine", engine], json, "", 0);
        assert_eq!(run.code, Some(0), "{engine}");
        assert_eq!(
            run.stdout,
            format!(". [{engine}]: clean\n{json}"),
            "{engine}"
        );
        assert_eq!(run.stderr, "", "{engine}");
        assert_eq!(run.invocations.len(), 1, "{engine}");
        assert_eq!(run.invocations[0].args, expected_args, "{engine}");
        assert_eq!(run.invocations[0].cwd, cwd, "{engine}");
    }
}

#[test]
fn fallow_exit_one_with_json_findings_preserves_streams() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let json = "{\"kind\":\"dead-code\",\"total_issues\":1,\"unused_exports\":[{\"path\":\"src/a.ts\",\"line\":3}]}\n";
    let gate = "[X] Exit code 1: gate error-severity-findings failed.\n";

    let run = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dead-code"],
        json,
        gate,
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(
        run.stdout,
        format!(". [fallow-dead-code]: findings (exit 1)\n{json}")
    );
    assert_eq!(run.stderr, gate);
    assert_eq!(run.invocations.len(), 1);
}

#[test]
fn fallow_failures_and_empty_exit_one_are_engine_failures() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");

    let failed = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dupes"],
        "fatal config detail\n",
        "fallow crash\n",
        2,
    );
    assert_eq!(failed.code, Some(4));
    assert_eq!(failed.stdout, "fatal config detail\n");
    assert_eq!(
        failed.stderr,
        "inspect: package '.': engine 'fallow-dupes' failed (exit 2)\nfallow crash\n"
    );
    assert_eq!(failed.invocations.len(), 1);

    let empty = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dupes"],
        "",
        "gate only\n",
        1,
    );
    assert_eq!(empty.code, Some(4));
    assert_eq!(empty.stdout, "");
    assert_eq!(
        empty.stderr,
        "inspect: package '.': engine 'fallow-dupes' failed (exit 1: Fallow stdout is empty)\ngate only\n"
    );
}

#[test]
fn fallow_rejects_invalid_json_schema_and_contradictions_as_failures() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let cases: &[(&str, &str, &str, i32, &str)] = &[
        ("fallow-dupes", "", "", 0, "Fallow stdout is empty"),
        ("fallow-dupes", "  \n\t\n", "", 0, "Fallow stdout is empty"),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\"\n",
            "",
            0,
            "invalid Fallow JSON",
        ),
        (
            "fallow-dupes",
            "[1]\n",
            "",
            0,
            "Fallow report is not a JSON object",
        ),
        (
            "fallow-dupes",
            "{\"clone_groups\":[]}\n",
            "",
            0,
            "missing Fallow kind",
        ),
        (
            "fallow-dupes",
            "{\"kind\":1,\"clone_groups\":[]}\n",
            "",
            0,
            "invalid Fallow kind",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dead-code\",\"clone_groups\":[]}\n",
            "",
            0,
            "unexpected Fallow kind 'dead-code'",
        ),
        (
            "fallow-dupes",
            "{\"error\":\"boom\"}\n",
            "",
            0,
            "Fallow error envelope",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"error\":\"boom\"}\n",
            "",
            0,
            "Fallow error envelope",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\"}\n",
            "",
            0,
            "missing or invalid Fallow field 'clone_groups'",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":{}}\n",
            "",
            0,
            "missing or invalid Fallow field 'clone_groups'",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\"}\n",
            "",
            0,
            "missing or invalid Fallow field 'total_issues'",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":\"1\"}\n",
            "",
            0,
            "missing or invalid Fallow field 'total_issues'",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":-1}\n",
            "",
            0,
            "missing or invalid Fallow field 'total_issues'",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":1.5}\n",
            "",
            0,
            "missing or invalid Fallow field 'total_issues'",
        ),
        (
            "fallow-complexity",
            "{\"kind\":\"health\"}\n",
            "",
            0,
            "missing or invalid Fallow field 'findings'",
        ),
        (
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":{}}\n",
            "",
            0,
            "missing or invalid Fallow field 'findings'",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":{}}\n",
            "",
            0,
            "missing or invalid Fallow field 'workspace_diagnostics'",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[1]}\n",
            "",
            0,
            "invalid Fallow workspace diagnostic",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{}]}\n",
            "",
            0,
            "invalid Fallow workspace diagnostic",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"kind\":\"x\",\"degrades_analysis\":\"yes\"}]}\n",
            "",
            0,
            "invalid Fallow workspace diagnostic",
        ),
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[]}\n",
            "gate\n",
            1,
            "exit 1 with zero Fallow issues",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":0}\n",
            "gate\n",
            1,
            "exit 1 with zero Fallow issues",
        ),
        (
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":[]}\n",
            "gate\n",
            1,
            "exit 1 with zero Fallow issues",
        ),
        (
            "fallow-dupes",
            "",
            "Error: stderr only\n",
            1,
            "Fallow stdout is empty",
        ),
    ];
    for (engine, payload, original_stderr, exit, reason) in cases {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", engine],
            payload,
            original_stderr,
            *exit,
        );
        assert_eq!(run.code, Some(4), "{engine} payload={payload:?}");
        assert_eq!(run.stdout, *payload, "{engine} payload={payload:?}");
        assert_eq!(
            run.stderr,
            format!(
                "inspect: package '.': engine '{engine}' failed (exit {exit}: {reason})\n{original_stderr}"
            ),
            "{engine} payload={payload:?}"
        );
        assert_eq!(run.invocations.len(), 1, "{engine} payload={payload:?}");
    }
}

#[test]
fn fallow_rejects_invalid_utf8_and_preserves_raw_bytes() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let script = target.join("node_modules/.bin/fallow");
    write_script(
        &script,
        "#!/bin/sh\nprintf '\\377'\nprintf 'bad utf8\\n' >&2\nexit 0\n",
    );
    let before = snapshot(&target);
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&target)
        .arg("--engine")
        .arg("fallow-dupes")
        .output()
        .unwrap();
    assert_eq!(snapshot(&target), before, "inspect changed the target tree");
    assert_eq!(output.status.code(), Some(4));
    assert_eq!(output.stdout, vec![0xff]);
    assert_eq!(
        output.stderr,
        b"inspect: package '.': engine 'fallow-dupes' failed (exit 0: Fallow stdout is not valid UTF-8)\nbad utf8\n"
    );
}

#[test]
fn fallow_signal_is_engine_failure_and_preserves_streams() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let script = target.join("node_modules/.bin/fallow");
    let payload = "{\"kind\":\"dupes\",\"clone_groups\":[]}\n";
    write_script(
        &script,
        &format!(
            "#!/bin/sh\nprintf '%s' '{payload}'\nprintf 'signal note\\n' >&2\nkill -TERM $$\n"
        ),
    );
    let run = run_inspect(&scratch, &target, &["--engine", "fallow-dupes"], "", "", 0);
    assert_eq!(run.code, Some(4));
    assert_eq!(run.stdout, payload);
    assert_eq!(
        run.stderr,
        "inspect: package '.': engine 'fallow-dupes' failed (terminated by signal)\nsignal note\n"
    );
}

#[test]
fn fallow_valid_issues_at_exit_zero_or_one_are_findings() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let cases = [
        (
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[]}]}\n",
        ),
        (
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":1}\n",
        ),
        (
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":[{\"path\":\"src/a.ts\"}]}\n",
        ),
    ];
    for (engine, payload) in cases {
        for exit in [0, 1] {
            let original_stderr = if exit == 1 { "gate\n" } else { "" };
            let run = run_inspect(
                &scratch,
                &target,
                &["--engine", engine],
                payload,
                original_stderr,
                exit,
            );
            assert_eq!(run.code, Some(1), "{engine} exit={exit}");
            assert_eq!(
                run.stdout,
                format!(". [{engine}]: findings (exit {exit})\n{payload}"),
                "{engine} exit={exit}"
            );
            assert_eq!(run.stderr, original_stderr, "{engine} exit={exit}");
        }
    }
}

#[test]
fn fallow_diagnostics_mark_partial_results_and_no_analysis_fails() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let missing = "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n";
    let parse = "{\"kind\":\"dead-code\",\"total_issues\":0,\"workspace_diagnostics\":[{\"path\":\"src/a.ts\",\"kind\":\"source-parse-degraded\",\"degrades_analysis\":true}]}\n";
    let missing_flag = "{\"kind\":\"health\",\"findings\":[],\"workspace_diagnostics\":[{\"kind\":\"node-modules-missing\"}]}\n";
    let non_degrading = "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\".\",\"kind\":\"boundaries-not-configured\"}]}\n";
    let partial_issues = "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[]}],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n";
    let partial_parse_issues = "{\"kind\":\"dead-code\",\"total_issues\":2,\"workspace_diagnostics\":[{\"path\":\"src/a.ts\",\"kind\":\"source-parse-degraded\",\"degrades_analysis\":true}]}\n";

    for (engine, payload) in [
        ("fallow-dupes", missing),
        ("fallow-dead-code", parse),
        ("fallow-complexity", missing_flag),
    ] {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", engine],
            payload,
            "diag note\n",
            0,
        );
        assert_eq!(run.code, Some(1), "{engine}");
        assert_eq!(
            run.stdout,
            format!(". [{engine}]: partial (degraded coverage)\n{payload}"),
            "{engine}"
        );
        assert_eq!(run.stderr, "diag note\n", "{engine}");
    }

    let clean = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dupes"],
        non_degrading,
        "",
        0,
    );
    assert_eq!(clean.code, Some(0));
    assert_eq!(
        clean.stdout,
        format!(". [fallow-dupes]: clean\n{non_degrading}")
    );

    let findings_zero = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dupes"],
        partial_issues,
        "",
        0,
    );
    assert_eq!(findings_zero.code, Some(1));
    assert_eq!(
        findings_zero.stdout,
        format!(
            ". [fallow-dupes]: findings (exit 0), partial (degraded coverage)\n{partial_issues}"
        )
    );

    let findings_one = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dead-code"],
        partial_parse_issues,
        "gate\n",
        1,
    );
    assert_eq!(findings_one.code, Some(1));
    assert_eq!(
        findings_one.stdout,
        format!(
            ". [fallow-dead-code]: findings (exit 1), partial (degraded coverage)\n{partial_parse_issues}"
        )
    );
    assert_eq!(findings_one.stderr, "gate\n");

    for payload in [
        "{\"kind\":\"health\",\"findings\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true},{\"path\":\".\",\"kind\":\"no-source-files-analyzed\",\"degrades_analysis\":true}]}\n",
        "{\"kind\":\"health\",\"findings\":[],\"workspace_diagnostics\":[{\"kind\":\"no-source-files-analyzed\"}]}\n",
    ] {
        let run = run_inspect(
            &scratch,
            &target,
            &["--engine", "fallow-complexity"],
            payload,
            "no src\n",
            0,
        );
        assert_eq!(run.code, Some(4), "payload={payload:?}");
        assert_eq!(run.stdout, payload, "payload={payload:?}");
        assert_eq!(
            run.stderr,
            "inspect: package '.': engine 'fallow-complexity' failed (exit 0: no source files analyzed)\nno src\n",
            "payload={payload:?}"
        );
    }
}

#[test]
fn fallow_missing_is_exit_three_without_path_and_local_symlink_is_contained() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let path_bin = scratch.join("pathbin");
    write_fake_engine(&path_bin.join("fallow"));
    let before = snapshot(&target);
    let output = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&target)
        .arg("--engine")
        .arg("fallow-dupes")
        .env("PATH", &path_bin)
        .output()
        .unwrap();
    assert_eq!(snapshot(&target), before);
    assert_eq!(output.status.code(), Some(3));
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "");
    assert_eq!(
        String::from_utf8(output.stderr).unwrap(),
        "inspect: package '.': missing local engine 'fallow' under target root\n"
    );

    let outside = scratch.join("outside-fallow");
    write_fake_engine(&outside);
    let bin_dir = target.join("node_modules/.bin");
    fs::create_dir_all(&bin_dir).unwrap();
    symlink(&outside, bin_dir.join("fallow")).unwrap();
    let escaped = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-complexity"],
        "",
        "",
        0,
    );
    assert_eq!(escaped.code, Some(4));
    assert_eq!(escaped.stdout, "");
    assert_eq!(
        escaped.stderr,
        "inspect: package '.': engine 'fallow-complexity' resolves outside target root\n"
    );
    assert!(escaped.invocations.is_empty());
}

#[test]
fn fallow_tool_requires_absolute_path_and_fallow_engine() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let tool = scratch.join("tools/fallow");
    write_fake_engine(&tool);
    let tool_arg = tool.to_str().unwrap();
    let json = "{\"kind\":\"health\",\"findings\":[]}\n";

    let run = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-complexity", "--tool", tool_arg],
        json,
        "",
        0,
    );
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stdout, format!(". [fallow-complexity]: clean\n{json}"));
    assert_eq!(run.stderr, "");
    assert_eq!(run.invocations.len(), 1);
    assert_eq!(run.invocations[0].args[0], "health");

    let relative = run_inspect(
        &scratch,
        &target,
        &["--engine", "fallow-dead-code", "--tool", "relative/fallow"],
        "",
        "",
        0,
    );
    assert_eq!(relative.code, Some(2));
    assert_eq!(relative.stdout, "");
    assert_eq!(
        relative.stderr,
        "inspect: --tool requires an absolute path: 'relative/fallow'\n"
    );
    assert!(relative.invocations.is_empty());

    for engine in ["tsc", "tsrs", "eslint", "vp-lint", "vp-fmt"] {
        let rejected = run_inspect(
            &scratch,
            &target,
            &["--engine", engine, "--tool", tool_arg],
            "",
            "",
            0,
        );
        assert_eq!(rejected.code, Some(2), "{engine}");
        assert_eq!(rejected.stdout, "", "{engine}");
        assert_eq!(
            rejected.stderr,
            format!("inspect: --tool is only supported with fallow or language engines (got '{engine}')\n"),
            "{engine}"
        );
        assert!(rejected.invocations.is_empty(), "{engine}");
    }

    let missing_arg = Command::new(env!("CARGO_BIN_EXE_inspect"))
        .arg("--target")
        .arg(&target)
        .arg("--engine")
        .arg("fallow-dupes")
        .arg("--tool")
        .output()
        .unwrap();
    assert_eq!(missing_arg.status.code(), Some(2));
    assert_eq!(
        String::from_utf8(missing_arg.stderr).unwrap(),
        "inspect: --tool requires an absolute executable path\n"
    );

    let missing_path = scratch.join("no-such-fallow");
    let missing = run_inspect(
        &scratch,
        &target,
        &[
            "--engine",
            "fallow-dupes",
            "--tool",
            missing_path.to_str().unwrap(),
        ],
        "",
        "",
        0,
    );
    assert_eq!(missing.code, Some(2));
    assert_eq!(
        missing.stderr,
        format!("inspect: --tool not found: '{}'\n", missing_path.display())
    );
}

#[test]
fn readme_documents_usage_conventions_and_trust_boundary() {
    let readme = include_str!("../README.md");
    for needle in [
        "inspect --target",
        "--engine tsrs",
        "node_modules/.bin",
        "node_modules/.bin/tsrs",
        "pnpm store paths",
        "pnpm-workspace.yaml",
        "Exit codes",
        "--incremental --tsBuildInfoFile",
        "`tsc` exit 0 is clean, exit 1 is diagnostics, and exit 2 is diagnostics when stdout or stderr contains TS diagnostics",
        "system temporary directory",
        "--engine <tsc|tsrs|eslint|vp-lint|vp-fmt|fallow-dupes|fallow-dead-code|fallow-complexity>",
        "eslint .",
        "vp lint .",
        "vp fmt --check .",
        "fallow dupes",
        "fallow dead-code",
        "fallow health --complexity",
        "--format json",
        "--fail-on-issues",
        "--no-cache",
        "--root .",
        "--tool <PATH>",
        "absolute trusted executable",
        "findings (exit 0)",
        "Lint engines keep existing rules, never fix",
        "`--engine vp-lint` requires",
        "Found 0 warnings and 0 errors.",
        "ExperimentalWarning",
        "SyntaxError",
        "Empty `vp-lint` output at exit 0 is accepted as clean",
        "valid UTF-8 JSON",
        "clone_groups",
        "total_issues",
        "workspace_diagnostics",
        "partial (degraded coverage)",
        "findings (exit 0), partial (degraded coverage)",
        "source-parse-degraded",
        "no-source-files-analyzed",
        "no source files analyzed",
    ] {
        assert!(
            readme.contains(needle),
            "README.md is missing required documentation: {needle}"
        );
    }
}
