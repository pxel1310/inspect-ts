#![cfg(unix)]

// Contract for `inspect --all --target <DIR> [--tools <DIR>] [--file <REL>
// --language <en|es>]... [--state <DIR>] [--save-baseline] [--format text|json]`
// exercised only through the CLI. Engines run one after another, reports merge
// in memory, and nothing in the target changes.
// Usage errors exit 2 with empty stdout and one `inspect:` stderr line:
//   inspect: --all cannot be combined with <OPTION>  (--engine, --tool, --jar,
//     --range, --merge, --baseline)
//   inspect: missing required --target <DIR>
//   inspect: --tools requires a directory; inspect: --state requires a directory
//   inspect: --file requires a target-relative file path
//   inspect: --language requires a language code
//   inspect: --all requires --language <en|es> for each --file
//   inspect: --all requires --file <REL> for each --language
//   inspect: invalid --language '<VALUE>' (expected en or es)
//   inspect: --file may be named only once: '<REL>'
//   inspect: --all does not accept code file: '<REL>'
//   inspect: --all requires a Markdown/text document: '<REL>'
//   inspect: --save-baseline requires --state <DIR>
//   inspect: --tools requires an absolute path: '<PATH>'; inspect: --state requires an absolute path: '<PATH>'
//   inspect: --tools not found: '<PATH>'
//   inspect: --tools is not a directory: '<PATH>'; inspect: --state is not a directory: '<PATH>'
//   inspect: --state must be outside the target: '<PATH>'
// --file and --language pair in command-line order, counts match, and each
// normalized file appears once. Existing --file errors apply (`--file must not
// be absolute`, `--file must not contain '..'`, `--file not found`, `--file
// resolves outside target root`, `--file is not a file`); --all accepts only
// `.md`, `.markdown`, and `.txt`. --tools is an absolute existing directory and,
// like --tool, may be inside the target. --state is an absolute directory that
// must resolve outside the target, including when missing or reached through a
// symlink into the target. A missing --state is accepted: no baseline exists
// yet, and a run without --save-baseline creates nothing. --save-baseline
// creates --state and missing parents with mode 0700. A --state that is or
// passes through a dangling symlink, link chain, relative link, or loop is
// refused before engines for both save and non-save runs, creating nothing:
// exit 2, empty stdout, `inspect: --state must be outside the target: '<PATH>'`
// when it leads into the target, otherwise `inspect: --state is not a
// directory: '<PATH>'`. A --state path typed with a `..` component is refused
// after the absolute-path check and before any filesystem access, with or
// without --save-baseline: exit 2, empty stdout, `inspect: --state must not
// contain '..': '<PATH>'` (the same rule --file has). Names such as `a..b` and
// `...` are ordinary names and are accepted; `..` inside a symlink's own target
// is allowed when it resolves to an existing directory outside the target.
// Document validation runs
// before any engine: each --file is read and must be valid UTF-8. An unreadable
// or invalid UTF-8 document, even as the second of two documents, exits 2 with
// empty stdout and the existing `inspect: cannot read --file '<REL>': <error>`
// or `inspect: --file is not valid UTF-8: '<REL>'` message, calling no engine.
// Before any engine runs, --all also validates every package.json of each
// discovered package and of every ancestor inside the target that has one; an
// ancestor without package.json is fine. An unreadable or non-regular file
// exits 2, empty stdout, with `inspect: cannot read '<REL>': <error>` (using
// `not a regular file` for a directory). Invalid JSON, a UTF-8 BOM, non-object
// JSON, or a dependency section that is not an object exits 2, empty stdout,
// with `inspect: cannot parse '<REL>': <reason>`; the root parser does not skip
// a BOM and rejects it (`unexpected token at char 0`), non-object JSON names
// `not a JSON object`, and a bad dependency section names `dependency section
// '<NAME>' is not an object`. No engine is called for any of these errors.
//
// Engines (package engines run in the package directory):
//   tsc for each package from local node_modules/.bin up to the target with
//     `-p tsconfig.json --noEmit --pretty false --incremental --tsBuildInfoFile
//     <temp path outside target>`; missing tsc is missing (exit 3).
//   tsrs never runs and is not an --all engine.
//   eslint local .bin with `.`; vp-lint local .bin/vp with `lint .`; vp-fmt
//     the same binary with `fmt --check .`. These run only for packages where
//     their binary resolves; other packages are not_run.
//   fallow-dupes/dead-code/complexity use `<tools>/fallow` when that path exists
//     as a file, even when not executable; otherwise local `.bin/fallow` up to
//     the target. A directory at `<tools>/fallow` or another `<tools>` entry is
//     an error, never a fallback. They run with `dupes` / `dead-code` /
//     `health --complexity`, then `--format json --fail-on-issues --no-cache
//     --root . --quiet`.
//   Per --file document, language engines use cwd `/` and the whole document on
//     stdin: typos always from <tools>/typos with `--isolated --format json -`;
//     harper for en from <tools>/harper-cli with `--no-color lint --quiet
//     --format json --user-dict-path /dev/null --file-dict-path /dev/null`;
//     languagetool for es with `-jar <tools>/languagetool/
//     languagetool-commandline.jar -l es --json -`. When JAVA_HOME is
//     non-empty, `<JAVA_HOME>/bin/java` is resolved against the invocation
//     directory when relative and used only if executable and resolving
//     outside the target; missing or non-executable gives `JAVA_HOME has no
//     usable java: '<CANDIDATE>'` with no PATH fallback, and resolving inside
//     the target gives `JAVA_HOME must be outside the target: '<CANDIDATE>'`,
//     each showing `<CANDIDATE>` as `<JAVA_HOME>/bin/java` was typed. With
//     empty JAVA_HOME, absolute PATH entries are searched, skipping missing,
//     non-executable, and inside-target candidates; none gives `java not found`.
//     Java runs the resolved file that passed the containment check, with
//     argv[0] set to the absolute found path (`<invocation directory>/
//     <JAVA_HOME>/bin/java` or `<PATH entry>/java`). No other engine
//     searches PATH.
// A `<tools>` path that exists but is not a regular file (a directory) exits 2
// with `inspect: --tools entry is not a file: '<PATH>'` before engines run. A
// regular non-executable tools file is accepted by resolution and then fails as
// an engine failure (exit 4, error `engine '<name>' failed (cannot start: ...)`),
// never falling back to local .bin or another path.
//
// Not run, missing language results, and declarations:
//   Package engines without a binary and language engines with no matching
//   document are not_run. JSON adds top-level `not_run` sorted by engine,
//   package (`null` first), file (`null` first), entries `{"engine", "package",
//   "file", "reason"}` with reasons `binary not found` (package engines) and
//   `no document selected` (a language engine with no matching document, once
//   with package and file null; typos matches en and es, harper en,
//   languagetool es). tsrs has no not_run entry. Text adds `Not run:` before
//   `Incomplete:`, grouping one engine and reason as `  <engine> [<scope>,
//   <scope>]: <reason>` or `  <engine>: <reason>`. not_run never changes exit.
//   A matching document whose language tool, --tools, or Java is unavailable is
//   not not_run: that engine and file is one `missing` result (package null,
//   coverage unknown, engine_exit null, error cause), overall exit 3, with
//   error `no --tools directory`, `binary not found` (tool binary or
//   LanguageTool jar), `java not found`, `JAVA_HOME has no usable java:
//   '<CANDIDATE>'`, or `JAVA_HOME must be outside the target: '<CANDIDATE>'`.
//   JSON has that engine input with scope.file and result; text lists it under
//   `Incomplete:`; stderr writes `inspect: file '<REL>': <error>`; the result
//   satisfies the --merge result table and re-merges. When package.json of a
//   package or ancestor inside the target declares `eslint` or `vite-plus` in
//   dependencies, devDependencies, peerDependencies, or optionalDependencies
//   and its binary (`eslint` or `vp`) does not resolve, that result is missing
//   (coverage unknown, exit 3) with the existing error.
//
// Merge reuse, failures, stderr, exits:
//   JSON is merged JSON plus `not_run` (and baseline fields below); text reuses
//   merged sections plus new baseline lines. --all documents are accepted by
//   --merge and --baseline, which ignore new fields. One failed or missing
//   engine never stops others; state, coverage, and exit follow --merge (0
//   clean, 1 findings or partial, 3 missing, 4 failed). Engine stderr follows a
//   single-engine JSON run: failed or missing results write `inspect: package
//   '<P>': <error>` or `inspect: file '<F>': <error>`, and raw stderr is
//   forwarded unchanged. Informational stderr stays clean. Under --all, any
//   error returned while preparing a validated document for a language engine
//   gives one `failed` result for that engine and file (state failed, coverage
//   unknown, engine_exit null, error with that rule's existing message),
//   stderr `inspect: file '<REL>': <error>`, exit 4, while all other engine
//   results are still printed and the document is never passed to another
//   engine. Pinned messages include `cannot read --file '<REL>': <error>`,
//   `--file is not valid UTF-8: '<REL>'`, `--file not found: '<REL>'`,
//   `--file is not a file: '<REL>'`, `--file resolves outside target root:
//   '<REL>'`, `--file '<REL>' requires --range <START:END> for
//   TypeScript/JavaScript sources`, `unsupported --file extension '<LABEL>'
//   (supported: TypeScript/JavaScript source or Markdown/text document)`, and
//   `--tool not found: '<PATH>'`.
//
// Baseline with --state:
//   One regular baseline file (0600) lives in one private directory (0700)
//   directly below --state, named deterministically from the canonical target
//   path. Same last names stay apart; a symlink to the target shares its
//   baseline; long paths work; no temporary file remains. When --state is given
//   and this target has no baseline: JSON has `"baseline": null`, and text adds
//   `No baseline saved for this target.` just before the total line. If a
//   baseline exists, a run without --save-baseline compares as --baseline.
//   With --save-baseline, a run without missing or failed results writes a temp
//   file and atomically renames it over the baseline; otherwise old bytes stay
//   and exit is 3 or 4, creating nothing if none existed. After successful
//   --save-baseline, output is the plain merged result, not compared with the
//   previous baseline, plus last text line `Baseline saved: <path>` and JSON
//   `"baseline_saved": true`. The stored file has neither `not_run`, `baseline`,
//   nor `baseline_saved`. A saved baseline exits 0 with complete coverage and 1
//   otherwise, regardless of findings (decision). Baseline errors name the path
//   under --state as typed: `inspect: stored baseline '<PATH>' is not a regular
//   file` for a symlink or non-regular path, `inspect: stored baseline '<PATH>'
//   is not valid: <reason>` (including `not valid JSON` and `contradictory
//   results`) for a corrupt or invalid report, never overwritten, and
//   `inspect: cannot write baseline '<PATH>': <reason>` exit 4. A failed
//   baseline write still prints the complete result to stdout with that stderr
//   line, leaving the old baseline intact and no temporary file; text output
//   has no size limit, while JSON output over 64 MiB stays empty and stderr
//   adds `inspect: cannot write report: larger than 64 MiB` after the baseline
//   line. Skipping --save-baseline because results are missing or failed adds
//   stderr `inspect: baseline not saved: missing results` or `inspect: baseline
//   not saved: failed results` and exits 3 or 4, keeping the old baseline. If a
//   save succeeds but output cannot be written, stderr has `inspect: cannot
//   write report: <error>` then `inspect: baseline saved: '<PATH>'` and exits
//   4, keeping the saved baseline. The private
//   directory below --state must be a real directory, not a symlink: a symlink
//   there exits 2 with `inspect: stored baseline '<PATH>' is not a regular
//   file` and nothing is read or written through it. A stored baseline larger
//   than 64 MiB exits 2 with `inspect: stored baseline '<PATH>' is not valid:
//   larger than 64 MiB` without reading it whole and is never overwritten. A
//   run whose plain merged JSON is larger than 64 MiB is never stored: with
//   --save-baseline it exits 4 with `inspect: cannot write baseline '<PATH>':
//   larger than 64 MiB`, leaving the old baseline intact and no temporary file.
//   In text format the complete result is still printed to stdout; in JSON the
//   output limit still applies (empty stdout and the report-too-large stderr
//   line after the baseline line).
//
// Incomplete baseline (--all --state and --merge --baseline):
//   Any baseline result with incomplete coverage or state partial, missing, or
//   failed is named. JSON adds `baseline.incomplete`: entries `{"engine",
//   "package", "file", "state", "coverage", "engine_exit", "error"}` sorted by
//   engine, package (`null` first), file (`null` first). Text adds `Baseline
//   incomplete:` after `Incomplete:` (or first) with the same lines. Complete
//   baselines add neither, so complete --merge --baseline output stays
//   byte-identical.

mod support;

use serde_json::{json, Value};
use std::fs::{self, Permissions};
use std::io::Read;
use std::os::unix::fs::{symlink, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;
use support::all::*;
use support::{
    make_package, parse_document, run_cli, run_inspect_envs, run_inspect_envs_cwd, write_file,
    write_script, Run, Scratch,
};

#[test]
fn generated_scripts_are_valid_shell_and_fallow_commands_json() {
    for (label, script) in [
        ("fixed", fixed_script("", "", 0, false)),
        ("fixed-stdin", fixed_script("out", "err", 2, true)),
        ("env", env_script(false)),
        ("env-stdin", env_script(true)),
        ("fallow", fallow_script()),
    ] {
        assert_valid_shell(&script, label);
    }
    let scratch = Scratch::new();
    let script = scratch.join("fallow");
    write_script(&script, &fallow_script());
    for (command, kind) in [
        ("dupes", "dupes"),
        ("dead-code", "dead-code"),
        ("health", "health"),
    ] {
        let output = run_script(&script, &[command]);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{command}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let text = String::from_utf8(output.stdout).unwrap();
        let value: Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{command}: invalid JSON {text:?}: {error}"));
        assert_eq!(value["kind"], json!(kind), "{command}: {text}");
    }
}

#[test]
fn usage_errors_cover_forbidden_options_pairs_and_paths() {
    let scratch = Scratch::new();
    let root = scratch.join("");
    let target = scratch.join("target");
    make_package(&target);
    write_file(&target.join("docs/a.md"), "Doc A\n");
    write_file(&target.join("src/a.ts"), "const x = 1;\n");
    write_file(&target.join("docs/data.json"), "{}\n");
    write_file(&scratch.join("outside.md"), "Outside\n");
    symlink(scratch.join("outside.md"), target.join("docs/link.md")).unwrap();
    fs::create_dir_all(target.join("state")).unwrap();
    let link_scratch = Scratch::new();
    let state_link = link_scratch.join("state-link");
    symlink(target.join("state"), &state_link).unwrap();
    let target_missing = target.join("new-state");
    let file = scratch.join("not-a-dir");
    write_file(&file, "file\n");
    let report = scratch.join("report.json");
    write_file(&report, single_engine_report("tsc", "", "", 0));
    assert_run(
        &cli(&root, &["--merge", "report.json", "--format", "json"]),
        0,
    );
    let file_s = file.to_str().unwrap();
    let missing = scratch.join("missing");
    let missing_s = missing.to_str().unwrap();
    let target_s = target.to_str().unwrap();
    let state_link_s = state_link.to_str().unwrap();
    let target_missing_s = target_missing.to_str().unwrap();
    let report_s = report.to_str().unwrap();
    let table = "\
--all|--engine|tsc => --all cannot be combined with --engine
--all|--tool|/bin/true => --all cannot be combined with --tool
--all|--jar|/bin/true => --all cannot be combined with --jar
--all|--range|1:2 => --all cannot be combined with --range
--all|--merge|{report} => --all cannot be combined with --merge
--all|--baseline|{report} => --all cannot be combined with --baseline
--all|--tools => --tools requires a directory
--all|--state => --state requires a directory
--all|--file => --file requires a target-relative file path
--all|--language => --language requires a language code
--all|--file|docs/a.md => --all requires --language <en|es> for each --file
--all|--language|en => --all requires --file <REL> for each --language
--all|--file|docs/a.md|--language|fr => invalid --language 'fr' (expected en or es)
--all|--file|docs/a.md|--language|en|--file|docs/a.md|--language|es => --file may be named only once: 'docs/a.md'
--all|--file|docs/a.md|--language|en|--file|docs/./a.md|--language|es => --file may be named only once: 'docs/a.md'
--all|--file|src/a.ts|--language|en => --all does not accept code file: 'src/a.ts'
--all|--file|docs/data.json|--language|en => --all requires a Markdown/text document: 'docs/data.json'
--all|--file|/etc/passwd|--language|en => --file must not be absolute: '/etc/passwd'
--all|--file|../outside.md|--language|en => --file must not contain '..': '../outside.md'
--all|--file|docs/link.md|--language|en => --file resolves outside target root: 'docs/link.md'
--all|--file|docs/missing.md|--language|en => --file not found: 'docs/missing.md'
--all|--save-baseline => --save-baseline requires --state <DIR>
--all|--tools|relative/tools => --tools requires an absolute path: 'relative/tools'
--all|--tools|{missing} => --tools not found: '{missing}'
--all|--tools|{file} => --tools is not a directory: '{file}'
--all|--state|relative/state => --state requires an absolute path: 'relative/state'
--all|--state|{state_link} => --state must be outside the target: '{state_link}'
--all|--state|{target_missing} => --state must be outside the target: '{target_missing}'
--all|--state|{file} => --state is not a directory: '{file}'
--all|--state|{target} => --state must be outside the target: '{target}'
";
    let table = table
        .replace("{report}", report_s)
        .replace("{missing}", missing_s)
        .replace("{file}", file_s)
        .replace("{target}", target_s)
        .replace("{state_link}", state_link_s)
        .replace("{target_missing}", target_missing_s);
    let cases: Vec<(Vec<String>, String)> = table
        .lines()
        .map(|line| {
            let (args, body) = line.split_once(" => ").unwrap();
            (
                args.split('|').map(str::to_string).collect(),
                format!("inspect: {body}\n"),
            )
        })
        .collect();
    let mut mismatches = Vec::new();
    for (args, expected) in &cases {
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let run = run_inspect_envs(&target, &refs, &[]);
        if run.code != Some(2) || !run.stdout.is_empty() || run.stderr != *expected {
            mismatches.push(format!(
                "{args:?}: exit {:?}, stdout {:?}, stderr {:?}",
                run.code,
                String::from_utf8_lossy(&run.stdout),
                run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
    let missing_target = run_cli(&root, &["--all"], Stdio::piped(), Stdio::piped());
    assert_eq!(missing_target.code, Some(2));
    assert!(missing_target.stdout.is_empty());
    assert_eq!(
        missing_target.stderr,
        "inspect: missing required --target <DIR>\n"
    );
    // Decision: an explicit absolute --tools directory inside the target is
    // accepted, matching the existing --tool rule.
    let inside = run_inspect_envs(
        &target,
        &["--all", "--tools", target_s, "--format", "json"],
        &[],
    );
    assert_eq!(inside.code, Some(3));
    assert_eq!(
        inside.stderr,
        "inspect: package '.': missing local engine 'tsc' under target root\n"
    );
    assert_eq!(parse_document(&inside)["state"], json!("missing"));
}

#[test]
fn not_run_entries_appear_in_json_and_text_without_changing_exit() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    let expected_not_run: Value = serde_json::from_str(r#"[{"engine":"eslint","package":".","file":null,"reason":"binary not found"},{"engine":"fallow-complexity","package":".","file":null,"reason":"binary not found"},{"engine":"fallow-dead-code","package":".","file":null,"reason":"binary not found"},{"engine":"fallow-dupes","package":".","file":null,"reason":"binary not found"},{"engine":"harper","package":null,"file":null,"reason":"no document selected"},{"engine":"languagetool","package":null,"file":null,"reason":"no document selected"},{"engine":"typos","package":null,"file":null,"reason":"no document selected"},{"engine":"vp-fmt","package":".","file":null,"reason":"binary not found"},{"engine":"vp-lint","package":".","file":null,"reason":"binary not found"}]"#).unwrap();
    let json_run = run_inspect_envs(&target, &["--all", "--format", "json"], &[]);
    assert_eq!((json_run.code, json_run.stderr.as_str()), (Some(0), ""));
    let document = parse_document(&json_run);
    assert_eq!(
        (&document["state"], &document["coverage"]),
        (&json!("clean"), &json!("complete"))
    );
    assert_eq!(document["not_run"], expected_not_run);
    assert_eq!(document["findings"], json!([]));

    let text_run = run_inspect_envs(&target, &["--all"], &[]);
    assert_eq!((text_run.code, text_run.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        text_run.stdout,
        b"Not run:\n  eslint [.]: binary not found\n  fallow-complexity [.]: binary not found\n  fallow-dead-code [.]: binary not found\n  fallow-dupes [.]: binary not found\n  harper: no document selected\n  languagetool: no document selected\n  typos: no document selected\n  vp-fmt [.]: binary not found\n  vp-lint [.]: binary not found\nTotal: 0 findings (0 error, 0 warning, 0 info, 0 unknown); state clean, coverage complete\n"
    );
}

#[test]
fn all_runs_expected_engines_with_arguments_cwd_and_language_documents() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let bin = target.join("node_modules/.bin");
    for (name, body) in [
        ("tsc", fixed_script("", "", 0, false)),
        ("tsrs", fixed_script("", "", 9, false)),
        ("eslint", fixed_script("", "", 0, false)),
        ("vp", fixed_script("", "", 0, false)),
        ("fallow", fallow_script()),
    ] {
        write_script(&bin.join(name), &body);
    }
    write_file(&target.join("docs/en.md"), "English doc\n");
    write_file(&target.join("docs/es.md"), "Spanish doc\n");
    let tools = scratch.join("tools");
    write_script(&tools.join("typos"), &fixed_script("", "", 0, true));
    write_script(
        &tools.join("harper-cli"),
        &fixed_script(HARPER_CLEAN, "", 0, true),
    );
    write_file(
        &tools.join("languagetool/languagetool-commandline.jar"),
        "jar",
    );
    let jdk = scratch.join("jdk");
    let java = jdk.join("bin/java");
    write_script(&java, &fixed_script(LT_CLEAN, "", 0, true));
    let log = scratch.join("calls.log");
    let envs = [
        ("ALL_LOG", log.to_str().unwrap()),
        ("ALL_LOG_STDIN", "1"),
        ("JAVA_HOME", jdk.to_str().unwrap()),
    ];
    let command = format!("--all --tools {} --file docs/en.md --language en --file docs/es.md --language es --format json", tools.to_str().unwrap());
    let run = run_inspect_envs(&target, &split_args(&command), &envs);
    assert_run(&run, 0);
    let d = parse_document(&run);
    assert_eq!(d["state"], json!("clean"));
    assert_eq!(d["coverage"], json!("complete"));
    assert_eq!(d["not_run"], json!([]));
    let calls = read_calls(&log);
    let ac = |bin: &Path, args: &[&str]| assert_called(&calls, bin, &target, args);
    let root = Path::new("/");
    let tsc_calls = calls_for(&calls, &bin.join("tsc"), &target);
    assert_eq!(tsc_calls.len(), 1);
    let args = &tsc_calls[0].args;
    let head: Vec<&str> = args[..5].iter().map(String::as_str).collect();
    assert_eq!(
        head,
        ["-p", "tsconfig.json", "--noEmit", "--pretty", "false"]
    );
    assert_eq!(args.len(), 8);
    assert_eq!(args[5], "--incremental");
    assert_eq!(args[6], "--tsBuildInfoFile");
    assert!(Path::new(&args[7]).is_absolute());
    assert!(!Path::new(&args[7]).starts_with(fs::canonicalize(&target).unwrap()));
    ac(&bin.join("eslint"), &["."]);
    ac(&bin.join("vp"), &["lint", "."]);
    ac(&bin.join("vp"), &["fmt", "--check", "."]);
    for head in ["dupes", "dead-code", "health --complexity"] {
        let line = format!("{head} --format json --fail-on-issues --no-cache --root . --quiet");
        ac(&bin.join("fallow"), &split_args(&line));
    }
    let typos_calls = calls_for(&calls, &tools.join("typos"), root);
    assert_eq!(typos_calls.len(), 2);
    for call in typos_calls {
        assert_eq!(call.args.join(" "), "--isolated --format json -");
    }
    assert_command(&calls, &tools.join("harper-cli"), root, "--no-color lint --quiet --format json --user-dict-path /dev/null --file-dict-path /dev/null");
    let jar = canonical_text(&tools.join("languagetool/languagetool-commandline.jar"));
    assert_command(&calls, &java, root, &format!("-jar {jar} -l es --json -"));
    assert!(calls_for(&calls, &bin.join("tsrs"), &target).is_empty());
    let logged = fs::read_to_string(&log).unwrap();
    assert!(
        logged.contains("stdin<<English doc\n>>") && logged.contains("stdin<<Spanish doc\n>>"),
        "{logged}"
    );
    let records: Vec<(String, String)> = logged
        .split("call|")
        .skip(1)
        .map(|record| {
            let (head, rest) = record.split_once('\n').unwrap();
            let (bin, _) = head
                .strip_prefix("bin=")
                .unwrap()
                .split_once("|cwd=")
                .unwrap();
            let stdin = rest
                .strip_prefix("stdin<<")
                .and_then(|v| v.strip_suffix(">>\n"))
                .unwrap_or("");
            (bin.to_string(), stdin.to_string())
        })
        .collect();
    let stdins = |tool: &Path| -> Vec<String> {
        let tool = canonical_text(tool);
        let mut got: Vec<String> = records
            .iter()
            .filter(|(bin, _)| canonical_text(Path::new(bin)) == tool)
            .map(|(_, stdin)| stdin.clone())
            .collect();
        got.sort();
        got
    };
    assert_eq!(
        stdins(&tools.join("typos")),
        ["English doc\n", "Spanish doc\n"]
    );
    assert_eq!(stdins(&tools.join("harper-cli")), vec!["English doc\n"]);
    assert_eq!(stdins(&java), vec!["Spanish doc\n"]);
}

#[test]
fn fallow_uses_tools_before_local_bin() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let bin = target.join("node_modules/.bin");
    write_script(&bin.join("tsc"), &fixed_script("", "", 0, false));
    write_script(&bin.join("fallow"), &fallow_script());
    let tools = scratch.join("tools");
    write_script(&tools.join("fallow"), &fallow_script());
    let command = format!("--all --tools {} --format json", tools.to_str().unwrap());
    let log = scratch.join("tools.log");
    let run = run_inspect_envs(
        &target,
        &split_args(&command),
        &[("ALL_LOG", log.to_str().unwrap())],
    );
    assert_run(&run, 0);
    let calls = read_calls(&log);
    assert_eq!(calls_for(&calls, &tools.join("fallow"), &target).len(), 3);
    assert!(calls_for(&calls, &bin.join("fallow"), &target).is_empty());

    // A --tools directory without fallow falls back to local .bin.
    fs::remove_file(tools.join("fallow")).unwrap();
    let log = scratch.join("local.log");
    let run = run_inspect_envs(
        &target,
        &split_args(&command),
        &[("ALL_LOG", log.to_str().unwrap())],
    );
    assert_run(&run, 0);
    let calls = read_calls(&log);
    assert_eq!(calls_for(&calls, &bin.join("fallow"), &target).len(), 3);
    assert!(calls_for(&calls, &tools.join("fallow"), &target).is_empty());
}

#[test]
fn java_uses_path_when_home_is_empty_and_other_engines_never_use_path() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_file(&target.join("docs/es.md"), "Spanish doc\n");
    let tools = scratch.join("tools");
    write_file(
        &tools.join("languagetool/languagetool-commandline.jar"),
        "jar",
    );
    write_script(&tools.join("typos"), &fixed_script("", "", 0, true));
    let pathbin = scratch.join("pathbin");
    let java = pathbin.join("java");
    write_script(&java, &fixed_script(LT_CLEAN, "", 0, true));
    for name in split_args("eslint vp fallow tsrs typos harper-cli tsc") {
        write_script(&pathbin.join(name), &fixed_script("decoy\n", "", 9, false));
    }
    let log = scratch.join("java.log");
    let path = format!("{}:/usr/bin:/bin", pathbin.to_str().unwrap());
    let envs = [
        ("ALL_LOG", log.to_str().unwrap()),
        ("ALL_LOG_STDIN", "1"),
        ("JAVA_HOME", ""),
        ("PATH", path.as_str()),
    ];
    let command = format!(
        "--all --tools {} --file docs/es.md --language es --format json",
        tools.to_str().unwrap()
    );
    let run = run_inspect_envs(&target, &split_args(&command), &envs);
    assert_run(&run, 0);
    let d = parse_document(&run);
    let names: Vec<&str> = d["not_run"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["engine"].as_str().unwrap())
        .collect();
    for expected in ["eslint", "vp-lint", "vp-fmt", "fallow-dupes", "harper"] {
        assert!(names.contains(&expected), "{expected} missing in {names:?}");
    }
    assert!(!names.contains(&"typos"), "{names:?}");
    let calls = read_calls(&log);
    assert_eq!(calls.len(), 3, "{calls:?}");
    assert_eq!(
        calls_for(&calls, &target.join("node_modules/.bin/tsc"), &target).len(),
        1
    );
    assert_eq!(
        calls_for(&calls, &tools.join("typos"), Path::new("/")).len(),
        1
    );
    let jar = canonical_text(&tools.join("languagetool/languagetool-commandline.jar"));
    assert_command(
        &calls,
        &java,
        Path::new("/"),
        &format!("-jar {jar} -l es --json -"),
    );
}

#[test]
fn java_rejects_relative_inside_and_symlink_paths_and_inside_java_home() {
    let mut mismatches = Vec::new();
    for kind in ["relative", "inside", "symlink", "home"] {
        let scratch = Scratch::new();
        let root = scratch.join("");
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let log = scratch.join("decoy.log");
        let decoy = format!(
            "#!/bin/sh\nprintf 'called\\n' >> {}\nexit 9\n",
            sh_quote(log.to_str().unwrap())
        );
        let mut cwd = None;
        let (path, home) = match kind {
            "relative" => {
                write_script(&scratch.join("pathbin/java"), &decoy);
                cwd = Some(root.clone());
                ("pathbin".to_string(), String::new())
            }
            "inside" => {
                write_script(&target.join("bin/java"), &decoy);
                (
                    target.join("bin").to_string_lossy().into_owned(),
                    String::new(),
                )
            }
            "symlink" => {
                write_script(&target.join("bin/java"), &decoy);
                let outside = scratch.join("outside-bin");
                fs::create_dir_all(&outside).unwrap();
                symlink(target.join("bin/java"), outside.join("java")).unwrap();
                (outside.to_string_lossy().into_owned(), String::new())
            }
            _ => {
                write_script(&target.join("jdk/bin/java"), &decoy);
                let outside = scratch.join("outside-bin");
                write_script(&outside.join("java"), &decoy);
                (
                    outside.to_string_lossy().into_owned(),
                    target.join("jdk").to_string_lossy().into_owned(),
                )
            }
        };
        let envs = [("JAVA_HOME", home.as_str()), ("PATH", path.as_str())];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs_cwd(&target, cwd.as_deref(), &split_args(&command), &envs);
        let why = if kind == "home" {
            format!(
                "JAVA_HOME must be outside the target: '{}'",
                target.join("jdk/bin/java").display()
            )
        } else {
            "java not found".to_string()
        };
        if run.code != Some(3) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!("inspect: file 'docs/es.md': {why}\n");
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
        } else {
            let d = parse_document(&run);
            match d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!("languagetool"))
            {
                Some(lt) => {
                    if lt["scope"]["file"] != json!("docs/es.md") {
                        mismatches.push(format!("{kind}: LT scope {}", lt["scope"]));
                    }
                    if lt["results"][0]
                        != json!({"package":null,"state":"missing","coverage":"unknown","engine_exit":null,"error":why})
                    {
                        mismatches.push(format!("{kind}: LT results {}", lt["results"]));
                    }
                }
                None => mismatches.push(format!("{kind}: no languagetool input")),
            }
            if d["not_run"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["engine"] == json!("languagetool"))
            {
                mismatches.push(format!("{kind}: languagetool still in not_run"));
            }
        }
        if log.exists() {
            mismatches.push(format!("{kind}: java decoy was called"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "java rejection mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn package_declarations_make_unresolved_engines_missing_exit_three() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"devDependencies\":{\"eslint\":\"9.0.0\"}}\n",
    );
    write_file(&target.join("tsconfig.json"), "{}\n");
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    let run = run_inspect_envs(&target, &split_args("--all --format json"), &[]);
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    let d = parse_document(&run);
    assert_eq!(
        (&d["state"], &d["coverage"]),
        (&json!("missing"), &json!("unknown"))
    );
    let eslint = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["engine"] == json!("eslint"))
        .unwrap();
    assert_eq!(eslint["scope"]["packages"], json!(["."]));
    let expected: Value = serde_json::from_str(r#"{"package":".","state":"missing","coverage":"unknown","engine_exit":null,"error":"missing local engine 'eslint' under target root"}"#).unwrap();
    assert_eq!(eslint["results"][0], expected);
    let names: Vec<&str> = d["not_run"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["engine"].as_str().unwrap())
        .collect();
    assert!(!names.contains(&"eslint") && names.contains(&"vp-lint"));
    let text = run_inspect_envs(&target, &split_args("--all"), &[]);
    assert_eq!(text.code, Some(3));
    let rendered = text_of(&text);
    assert!(rendered.starts_with(
        "Not run:\n  fallow-complexity [.]: binary not found\n  fallow-dead-code [.]: binary not found\n  fallow-dupes [.]: binary not found\n  harper: no document selected\n  languagetool: no document selected\n  typos: no document selected\n  vp-fmt [.]: binary not found\n  vp-lint [.]: binary not found\nIncomplete:\n  eslint [.]: missing, coverage unknown: missing local engine 'eslint' under target root\n"
    ), "{rendered}");

    // A resolvable declared eslint is not missing.
    write_script(
        &target.join("node_modules/.bin/eslint"),
        &fixed_script("", "", 0, false),
    );
    assert_run(
        &run_inspect_envs(&target, &split_args("--all --format json"), &[]),
        0,
    );

    // Workspace root declaration of vite-plus makes vp-lint missing in members.
    let workspace = scratch.join("workspace");
    write_file(&workspace.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"],\"dependencies\":{\"vite-plus\":\"1.0.0\"}}\n");
    for member in ["apps/a", "apps/b"] {
        make_package(&workspace.join(member));
    }
    write_script(
        &workspace.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    let run = run_inspect_envs(&workspace, &split_args("--all --format json"), &[]);
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    let d = parse_document(&run);
    let vp = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["engine"] == json!("vp-lint"))
        .unwrap();
    assert_eq!(vp["scope"]["packages"], json!(["apps/a", "apps/b"]));
    let results = vp["results"].as_array().unwrap();
    assert_eq!(results.len(), 2);
    for r in results {
        assert_eq!(
            (&r["state"], &r["coverage"], &r["error"]),
            (
                &json!("missing"),
                &json!("unknown"),
                &json!("missing local engine 'vp' under target root")
            )
        );
    }
}

#[test]
fn workspace_one_eslint_package_scopes_input_and_groups_not_run() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
    );
    for member in ["apps/a", "apps/b"] {
        make_package(&target.join(member));
    }
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_script(
        &target.join("apps/a/node_modules/.bin/eslint"),
        &fixed_script("", "", 0, false),
    );
    let run = run_inspect_envs(&target, &split_args("--all --format json"), &[]);
    assert_run(&run, 0);
    let d = parse_document(&run);
    let eslint = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["engine"] == json!("eslint"))
        .unwrap();
    assert_eq!(eslint["scope"]["packages"], json!(["apps/a"]));
    assert_eq!(eslint["results"].as_array().unwrap().len(), 1);
    assert_eq!(eslint["results"][0]["package"], json!("apps/a"));
    let got: Vec<Value> = d["not_run"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["engine"] == json!("eslint"))
        .cloned()
        .collect();
    assert_eq!(
        got,
        vec![json!({"engine":"eslint","package":"apps/b","file":null,"reason":"binary not found"})]
    );
    let text = run_inspect_envs(&target, &split_args("--all"), &[]);
    assert_run(&text, 0);
    let rendered = text_of(&text);
    for line in [
        "  eslint [apps/b]: binary not found\n",
        "  fallow-dupes [apps/a, apps/b]: binary not found\n",
        "  typos: no document selected\n",
        "  harper: no document selected\n",
    ] {
        assert!(rendered.contains(line), "missing {line:?} in {rendered}");
    }
}

#[test]
fn tools_directories_error_and_non_executable_files_fail_without_fallback() {
    for entry in ["typos", "fallow"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let tools = scratch.join("tools");
        let path = tools.join(entry);
        fs::create_dir_all(&path).unwrap();
        if entry == "typos" {
            write_file(&target.join("docs/es.md"), "Spanish doc\n");
        } else {
            write_script(&target.join("node_modules/.bin/fallow"), &fallow_script());
        }
        let log = scratch.join("calls.log");
        let command = if entry == "typos" {
            format!(
                "--all --tools {} --file docs/es.md --language es --format json",
                tools.to_str().unwrap()
            )
        } else {
            format!("--all --tools {} --format json", tools.to_str().unwrap())
        };
        let run = run_inspect_envs(
            &target,
            &split_args(&command),
            &[("ALL_LOG", log.to_str().unwrap())],
        );
        assert_eq!(run.code, Some(2));
        assert_empty_stdout(&run);
        assert_eq!(
            run.stderr,
            format!(
                "inspect: --tools entry is not a file: '{}'\n",
                path.display()
            )
        );
        assert!(
            !log.exists(),
            "{entry}: engines ran despite directory entry"
        );
    }
    for entry in ["typos", "fallow"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let tools = scratch.join("tools");
        let path = tools.join(entry);
        write_file(&path, "#!/bin/sh\nexit 0\n");
        fs::set_permissions(&path, Permissions::from_mode(0o644)).unwrap();
        let engine = if entry == "typos" {
            "typos"
        } else {
            "fallow-dupes"
        };
        if entry == "typos" {
            write_file(&target.join("docs/es.md"), "Spanish doc\n");
        } else {
            write_script(&target.join("node_modules/.bin/fallow"), &fallow_script());
        }
        let log = scratch.join("calls.log");
        let command = if entry == "typos" {
            format!(
                "--all --tools {} --file docs/es.md --language es --format json",
                tools.to_str().unwrap()
            )
        } else {
            format!("--all --tools {} --format json", tools.to_str().unwrap())
        };
        let run = run_inspect_envs(
            &target,
            &split_args(&command),
            &[("ALL_LOG", log.to_str().unwrap())],
        );
        assert_eq!(run.code, Some(4), "{}", run.stderr);
        let d = parse_document(&run);
        let result = d["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["engine"] == json!(engine))
            .unwrap()["results"][0]
            .clone();
        assert_eq!(result["state"], json!("failed"));
        assert!(
            result["error"]
                .as_str()
                .unwrap()
                .starts_with(&format!("engine '{engine}' failed (cannot start:")),
            "{result}"
        );
        assert!(
            !d["not_run"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["engine"] == json!(engine)),
            "{d}"
        );
        if entry == "fallow" {
            let calls = read_calls(&log);
            assert!(
                calls_for(&calls, &target.join("node_modules/.bin/fallow"), &target).is_empty()
            );
        }
    }
}

#[test]
fn failed_and_missing_engines_do_not_stop_others_and_worst_exit_wins() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"devDependencies\":{\"eslint\":\"9.0.0\"}}\n",
    );
    write_file(&target.join("tsconfig.json"), "{}\n");
    let bin = target.join("node_modules/.bin");
    write_script(&bin.join("tsc"), &fixed_script("", "tsc fatal\n", 2, false));
    write_script(
        &bin.join("vp"),
        "#!/bin/sh\n[ \"$1\" = fmt ] && exit 0\nprintf 'src/a.ts:1:1 warning W (rule-a)\\n'\nexit 1\n",
    );
    write_script(&bin.join("fallow"), &fallow_script());
    let run = run_inspect_envs(&target, &["--all", "--format", "json"], &[]);
    assert_eq!(run.code, Some(4), "{}", run.stderr);
    assert_eq!(
        run.stderr,
        "inspect: package '.': engine 'tsc' failed (exit 2)\ntsc fatal\ninspect: package '.': missing local engine 'eslint' under target root\n"
    );
    let document = parse_document(&run);
    assert_eq!(document["state"], json!("failed"));
    assert_eq!(document["coverage"], json!("unknown"));
    let inputs = document["inputs"].as_array().unwrap();
    let by_engine = |engine: &str| {
        inputs
            .iter()
            .find(|input| input["engine"] == json!(engine))
            .unwrap()
    };
    assert_eq!(by_engine("tsc")["results"][0]["state"], json!("failed"));
    assert_eq!(by_engine("eslint")["results"][0]["state"], json!("missing"));
    assert_eq!(
        by_engine("vp-lint")["results"][0]["state"],
        json!("findings")
    );
    assert_eq!(
        by_engine("fallow-dupes")["results"][0]["state"],
        json!("clean")
    );
    let findings = document["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .any(|finding| finding["message"] == json!("W")));
    let mut lines: Vec<&str> = run.stderr.lines().collect();
    lines.sort_unstable();
    assert_eq!(
        lines,
        vec![
            "inspect: package '.': engine 'tsc' failed (exit 2)",
            "inspect: package '.': missing local engine 'eslint' under target root",
            "tsc fatal",
        ]
    );
}

#[test]
fn vp_fmt_findings_are_merged_and_compared_with_a_baseline() {
    let (_scratch, target, state) = baseline_fixture(&fixed_script("", "", 0, false));
    write_file(&target.join("src/a.ts"), "const a = 1\n");
    write_script(
        &target.join("node_modules/.bin/vp"),
        "#!/bin/sh\n[ \"$1\" = fmt ] || exit 0\nprintf 'Checking formatting...\\n\\nsrc/a.ts (0ms)\\n'\nexit 1\n",
    );
    let run = run_inspect_envs(&target, &["--all", "--format", "json"], &[]);
    assert_run(&run, 1);
    let document = parse_document(&run);
    assert_eq!(document["coverage"], json!("complete"));
    let findings = document["findings"].as_array().unwrap();
    assert_eq!(findings.len(), 1, "{document}");
    assert_eq!(findings[0]["engines"], json!(["vp-fmt"]));
    assert_eq!(findings[0]["rule"], json!("format"));
    assert_eq!(
        findings[0]["location"],
        json!({"file": "src/a.ts", "line": null, "column": null, "column_unit": "unknown"})
    );

    assert_run(&run_state(&target, &state, true, "json", &[]), 0);
    let compared = run_state(&target, &state, false, "json", &[]);
    assert_run(&compared, 0);
    assert_eq!(
        parse_document(&compared)["findings"][0]["status"],
        json!("existing")
    );
}

#[test]
fn successful_engine_stderr_is_forwarded_without_turning_clean_into_findings() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let bin = target.join("node_modules/.bin");
    write_script(&bin.join("tsc"), &fixed_script("", "tsc note\n", 0, false));
    write_script(
        &bin.join("eslint"),
        &fixed_script("", "eslint note\n", 0, false),
    );
    let run = run_inspect_envs(&target, &["--all", "--format", "json"], &[]);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stderr, "tsc note\neslint note\n");
    let document = parse_document(&run);
    assert_eq!(
        (&document["state"], &document["coverage"]),
        (&json!("clean"), &json!("complete"))
    );
    let mut lines: Vec<&str> = run.stderr.lines().collect();
    lines.sort_unstable();
    assert_eq!(lines, vec!["eslint note", "tsc note"]);
}

#[test]
fn missing_state_is_optional_created_by_save_and_reports_missing_baseline() {
    let scratch = Scratch::new();
    let root = scratch.join("");
    let target = scratch.join("target");
    make_package(&target);
    write_script(&target.join("node_modules/.bin/tsc"), &env_script(false));
    let state = scratch.join("deep/parents/state");
    let clean = [
        ("ALL_FAKE_OUT", ""),
        ("ALL_FAKE_ERR", ""),
        ("ALL_FAKE_EXIT", "0"),
    ];
    let run = run_state(&target, &state, false, "json", &clean);
    assert_run(&run, 0);
    let d = parse_document(&run);
    assert_eq!(d["baseline"], Value::Null);
    assert!(d.get("not_run").is_some());
    assert!(!state.exists());
    let text = run_state(&target, &state, false, "", &clean);
    assert_run(&text, 0);
    let rendered = text_of(&text);
    assert!(rendered.ends_with("No baseline saved for this target.\nTotal: 0 findings (0 error, 0 warning, 0 info, 0 unknown); state clean, coverage complete\n"), "{rendered}");
    let report = scratch.join("all.json");
    write_file(&report, &run.stdout);
    assert_run(
        &cli(
            &root,
            &split_args(&format!(
                "--merge {} --format json",
                report.to_str().unwrap()
            )),
        ),
        0,
    );

    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let save = run_state(&target, &state, true, "json", &env_one);
    assert_run(&save, 0);
    let saved = parse_document(&save);
    assert_eq!(saved["baseline_saved"], json!(true));
    assert!(saved.get("baseline").is_none());
    assert!(saved["findings"][0].get("status").is_none());
    assert!(saved.get("not_run").is_some());
    assert_eq!(
        (
            mode(&scratch.join("deep")),
            mode(&scratch.join("deep/parents")),
            mode(&state)
        ),
        (0o700, 0o700, 0o700)
    );
    let file = baseline_file(&state);
    let stored: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(
        stored.get("not_run").is_none()
            && stored.get("baseline").is_none()
            && stored.get("baseline_saved").is_none()
    );
    let save_report = scratch.join("save-report.json");
    write_file(&save_report, &save.stdout);
    let merged = cli(
        &root,
        &split_args(&format!(
            "--merge {} --baseline {} --format json",
            save_report.to_str().unwrap(),
            file.to_str().unwrap()
        )),
    );
    assert_run(&merged, 0);
    assert_eq!(
        parse_document(&merged)["findings"][0]["status"],
        json!("existing")
    );
    let save_text = run_state(&target, &state, true, "", &env_one);
    assert_run(&save_text, 0);
    let rendered = text_of(&save_text);
    assert!(!rendered.contains("Existing findings:"), "{rendered}");
    assert!(
        rendered.ends_with(&format!("Baseline saved: {}\n", file.display())),
        "{rendered}"
    );
    let compare = run_state(&target, &state, false, "json", &env_one);
    assert_run(&compare, 0);
    assert_eq!(
        parse_document(&compare)["findings"][0]["status"],
        json!("existing")
    );
}

#[test]
fn baseline_first_save_unchanged_and_new_finding_exits() {
    let (_scratch, target, state) = baseline_fixture(&env_script(false));
    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let save = run_state(&target, &state, true, "json", &env_one);
    assert_run(&save, 0);
    let saved = parse_document(&save);
    assert_eq!(saved["state"], json!("findings"));
    assert_eq!(saved["coverage"], json!("complete"));
    assert_eq!(saved["baseline_saved"], json!(true));
    assert!(saved.get("baseline").is_none());
    let file = baseline_file(&state);
    let bytes = fs::read(&file).unwrap();

    let unchanged = run_state(&target, &state, false, "json", &env_one);
    assert_run(&unchanged, 0);
    let doc = parse_document(&unchanged);
    assert_eq!(doc["findings"][0]["status"], json!("existing"));
    assert_eq!(doc["baseline"], json!({"resolved": [], "unverified": []}));
    assert_eq!(fs::read(&file).unwrap(), bytes);

    let changed = run_state(
        &target,
        &state,
        false,
        "json",
        &finding_envs("src/a.ts(1,1): error TS2322: Two\n"),
    );
    assert_run(&changed, 1);
    let doc = parse_document(&changed);
    assert_eq!(doc["findings"][0]["message"], json!("Two"));
    assert_eq!(doc["findings"][0]["status"], json!("new"));
    assert_eq!(doc["baseline"]["resolved"][0]["message"], json!("One"));
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[test]
fn baseline_failed_or_missing_run_keeps_old_baseline() {
    let (_s, target, state, file) = saved_baseline("src/a.ts(1,1): error TS2322: One\n");
    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let old = fs::read(&file).unwrap();
    let tsc = target.join("node_modules/.bin/tsc");
    fs::remove_file(&tsc).unwrap();
    let missing = run_state(&target, &state, true, "json", &env_one);
    assert_eq!(missing.code, Some(3), "{}", missing.stderr);
    assert_eq!(
        missing.stderr,
        "inspect: package '.': missing local engine 'tsc' under target root\ninspect: baseline not saved: missing results\n"
    );
    assert_eq!(fs::read(&file).unwrap(), old);
    assert_eq!(state_entries(&state), vec![file.clone()]);
    write_script(&tsc, &fixed_script("", "boom\n", 2, false));
    let failed = run_state(&target, &state, true, "json", &[]);
    assert_eq!(failed.code, Some(4), "{}", failed.stderr);
    assert_eq!(
        failed.stderr,
        "inspect: package '.': engine 'tsc' failed (exit 2)\nboom\ninspect: baseline not saved: failed results\n"
    );
    assert_eq!(fs::read(&file).unwrap(), old);
    assert_eq!(state_entries(&state), vec![file]);
}

#[test]
fn baseline_replacement_is_atomic_and_leaves_no_temp_file() {
    let (_s, target, state, file) = saved_baseline("src/a.ts(1,1): error TS2322: One\n");
    let old_bytes = fs::read(&file).unwrap();
    let old_inode = fs::symlink_metadata(&file).unwrap().ino();
    let mut old_handle = fs::File::open(&file).unwrap();
    let replace = run_state(
        &target,
        &state,
        true,
        "json",
        &finding_envs("src/a.ts(1,1): error TS2322: Two\n"),
    );
    assert_run(&replace, 0);
    let replaced = parse_document(&replace);
    assert_eq!(replaced["baseline_saved"], json!(true));
    assert!(replaced.get("baseline").is_none() && replaced["findings"][0].get("status").is_none());
    let mut via_handle = Vec::new();
    old_handle.read_to_end(&mut via_handle).unwrap();
    assert_eq!(via_handle, old_bytes);
    let new_bytes = fs::read(&file).unwrap();
    assert_ne!(new_bytes, old_bytes);
    assert_ne!(fs::symlink_metadata(&file).unwrap().ino(), old_inode);
    assert_eq!(state_entries(&state), vec![file.clone()]);
    let document: Value = serde_json::from_slice(&new_bytes).unwrap();
    assert_eq!(document["findings"][0]["message"], json!("Two"));
    assert_eq!(mode(file.parent().unwrap()), 0o700);
    assert_eq!(mode(&file), 0o600);
}

#[test]
fn baseline_identity_uses_canonical_target_path_not_last_name() {
    let scratch = Scratch::new();
    let state = scratch.join("state");
    fs::create_dir_all(&state).unwrap();
    let mut targets = Vec::new();
    for name in ["a/project", "b/project"] {
        let target = scratch.join(name);
        make_package(&target);
        write_script(&target.join("node_modules/.bin/tsc"), &env_script(false));
        targets.push(target);
    }
    let env_a = finding_envs("src/a.ts(1,1): error TS2322: A\n");
    let env_b = finding_envs("src/a.ts(1,1): error TS2322: B\n");
    assert_run(&run_state(&targets[0], &state, true, "json", &env_a), 0);
    let file_a = baseline_file(&state);
    let bytes_a = fs::read(&file_a).unwrap();
    let run_b = run_state(&targets[1], &state, false, "json", &env_b);
    assert_run(&run_b, 1);
    let doc_b = parse_document(&run_b);
    assert_eq!(doc_b["baseline"], Value::Null);
    assert!(doc_b["findings"][0].get("status").is_none());
    assert_eq!(state_entries(&state), vec![file_a.clone()]);
    assert_run(&run_state(&targets[1], &state, true, "json", &env_b), 0);
    let files = state_entries(&state);
    assert_eq!(files.len(), 2, "{files:?}");
    assert!(files.contains(&file_a));
    assert_eq!(fs::read(&file_a).unwrap(), bytes_a);
    let link = scratch.join("link-to-a");
    symlink(&targets[0], &link).unwrap();
    let via_link = run_state(&link, &state, false, "json", &env_a);
    assert_run(&via_link, 0);
    assert_eq!(
        parse_document(&via_link)["findings"][0]["status"],
        json!("existing")
    );
    assert_eq!(state_entries(&state).len(), 2);
}

#[test]
fn baseline_works_for_long_target_paths_with_private_permissions() {
    let scratch = Scratch::new();
    let mut target = scratch.join("long");
    while target.as_os_str().len() < 320 {
        target.push("segment-0123456789abcdef0123456789abcdef0123456789abcdef");
    }
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    let state = scratch.join("state");
    fs::create_dir_all(&state).unwrap();
    let save = run_state(&target, &state, true, "json", &[]);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    assert_eq!(file.parent().unwrap().parent(), Some(state.as_path()));
    assert_eq!((mode(file.parent().unwrap()), mode(&file)), (0o700, 0o600));
    let unchanged = run_state(&target, &state, false, "json", &[]);
    assert_run(&unchanged, 0);
    assert!(parse_document(&unchanged)["baseline"]
        .get("incomplete")
        .is_none());
    assert_eq!(state_entries(&state), vec![file]);
}

#[test]
fn stored_baseline_symlink_directory_and_corruption_are_rejected_safely() {
    let (scratch, target, state, file) = saved_baseline("src/a.ts(1,1): error TS2322: One\n");
    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let valid = fs::read(&file).unwrap();
    let invalid = format!(
        "inspect: stored baseline '{}' is not valid: not valid JSON\n",
        file.display()
    );
    let regular = format!(
        "inspect: stored baseline '{}' is not a regular file\n",
        file.display()
    );
    write_file(&file, "not json\n");
    let fails = |run: Run, msg: &str| {
        assert_eq!(run.code, Some(2));
        assert_empty_stdout(&run);
        assert_eq!(run.stderr, msg);
    };
    for save in [false, true] {
        fails(run_state(&target, &state, save, "json", &env_one), &invalid);
    }
    assert_eq!(fs::read(&file).unwrap(), b"not json\n");
    let outside = scratch.join("outside.json");
    write_file(&outside, &valid);
    fs::remove_file(&file).unwrap();
    symlink(&outside, &file).unwrap();
    for save in [false, true] {
        fails(run_state(&target, &state, save, "json", &env_one), &regular);
        assert_eq!(fs::read(&outside).unwrap(), valid);
    }
    fs::remove_file(&file).unwrap();
    fs::create_dir_all(&file).unwrap();
    write_file(&file.join("keep"), "keep");
    for save in [false, true] {
        fails(run_state(&target, &state, save, "json", &env_one), &regular);
        assert_eq!(fs::read(file.join("keep")).unwrap(), b"keep");
    }
}

#[test]
fn baseline_paths_use_state_as_typed_and_reject_contradictory_json() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    let actual = scratch.join("state");
    fs::create_dir_all(&actual).unwrap();
    let typed = scratch.join("typed-state");
    symlink(&actual, &typed).unwrap();
    let save = run_state(&target, &typed, true, "json", &[]);
    assert_run(&save, 0);
    let file = baseline_file(&actual);
    let rel = file.strip_prefix(&actual).unwrap();
    let typed_file = typed.join(rel);
    let save_text = run_state(&target, &typed, true, "", &[]);
    assert_run(&save_text, 0);
    assert!(text_of(&save_text).ends_with(&format!("Baseline saved: {}\n", typed_file.display())));
    write_file(&file, "bad\n");
    let bad = run_state(&target, &typed, false, "json", &[]);
    assert_eq!(bad.code, Some(2));
    assert_empty_stdout(&bad);
    assert_eq!(
        bad.stderr,
        format!(
            "inspect: stored baseline '{}' is not valid: not valid JSON\n",
            typed_file.display()
        )
    );

    let (scratch, target, state) = baseline_fixture(&fixed_script("", "", 0, false));
    let save = run_state(&target, &state, true, "json", &[]);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    let mut value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    value["state"] = json!("findings");
    write_file(&file, as_report(&value));
    let preflight = cli(
        &scratch.join(""),
        &["--merge", file.to_str().unwrap(), "--format", "json"],
    );
    assert_eq!(preflight.code, Some(2), "{}", preflight.stderr);
    assert!(
        preflight.stderr.contains("contradictory results"),
        "{}",
        preflight.stderr
    );
    let failed = run_state(&target, &state, false, "json", &[]);
    assert_eq!(failed.code, Some(2));
    assert_empty_stdout(&failed);
    assert_eq!(
        failed.stderr,
        format!(
            "inspect: stored baseline '{}' is not valid: contradictory results\n",
            file.display()
        )
    );
    let before = fs::read(&file).unwrap();
    let failed_save = run_state(&target, &state, true, "json", &[]);
    assert_eq!(failed_save.code, Some(2));
    assert_eq!(failed_save.stderr, failed.stderr);
    assert_eq!(fs::read(&file).unwrap(), before);
}

#[test]
fn baseline_read_only_state_fails_exit_four_without_replacing() {
    let (_s, target, state, file) = saved_baseline("src/a.ts(1,1): error TS2322: One\n");
    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let old = fs::read(&file).unwrap();
    let dir = file.parent().unwrap().to_path_buf();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o500)).unwrap();
    let skipped = directory_writable(&dir);
    let failed = if skipped {
        None
    } else {
        Some(run_state(
            &target,
            &state,
            true,
            "json",
            &finding_envs("src/a.ts(1,1): error TS2322: Two\n"),
        ))
    };
    let failed_text = if skipped {
        None
    } else {
        Some(run_state(
            &target,
            &state,
            true,
            "",
            &finding_envs("src/a.ts(1,1): error TS2322: Two\n"),
        ))
    };
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700)).unwrap();
    if skipped {
        println!("skipping read-only baseline directory case: directory is writable anyway");
    } else {
        let failed = failed.unwrap();
        assert_eq!(failed.code, Some(4), "{}", failed.stderr);
        let d = parse_document(&failed);
        assert_eq!(
            (&d["state"], &d["coverage"]),
            (&json!("findings"), &json!("complete"))
        );
        assert_eq!(d["findings"][0]["message"], json!("Two"));
        assert!(d["findings"][0].get("status").is_none());
        assert!(d.get("baseline").is_none() && d.get("baseline_saved").is_none());
        assert!(d.get("not_run").is_some());
        assert!(
            failed.stderr.starts_with(&format!(
                "inspect: cannot write baseline '{}': ",
                file.display()
            )),
            "{:?}",
            failed.stderr
        );
        assert_eq!(failed.stderr.lines().count(), 1, "{:?}", failed.stderr);
        let text = failed_text.unwrap();
        assert_eq!(text.code, Some(4), "{}", text.stderr);
        let rendered = text_of(&text);
        assert!(
            rendered.contains("Source findings:\n  src/a.ts:1:1: error TS2322 (tsc)\n    Two\n"),
            "{rendered}"
        );
        assert!(rendered.ends_with("Total: 1 findings (1 error, 0 warning, 0 info, 0 unknown); state findings, coverage complete\n"), "{rendered}");
        assert!(!rendered.contains("Baseline saved:"), "{rendered}");
        assert!(
            text.stderr.starts_with(&format!(
                "inspect: cannot write baseline '{}': ",
                file.display()
            )),
            "{:?}",
            text.stderr
        );
        assert_eq!(text.stderr.lines().count(), 1, "{:?}", text.stderr);
        assert_eq!(fs::read(&file).unwrap(), old);
        assert_eq!(state_entries(&state), vec![file]);
    }

    let empty_state = target.parent().unwrap().join("empty-state");
    fs::create_dir_all(&empty_state).unwrap();
    fs::set_permissions(&empty_state, fs::Permissions::from_mode(0o500)).unwrap();
    let skipped_new = directory_writable(&empty_state);
    let failed_new = if skipped_new {
        None
    } else {
        Some(run_state(&target, &empty_state, true, "json", &env_one))
    };
    fs::set_permissions(&empty_state, fs::Permissions::from_mode(0o700)).unwrap();
    if skipped_new {
        println!("skipping read-only state directory case: directory is writable anyway");
    } else {
        let failed_new = failed_new.unwrap();
        assert_eq!(failed_new.code, Some(4), "{}", failed_new.stderr);
        let d = parse_document(&failed_new);
        assert_eq!(d["findings"][0]["message"], json!("One"));
        assert!(d.get("baseline").is_none() && d.get("baseline_saved").is_none());
        assert!(
            failed_new.stderr.starts_with(&format!(
                "inspect: cannot write baseline '{}",
                empty_state.display()
            )),
            "{:?}",
            failed_new.stderr
        );
        assert!(failed_new.stderr.contains("': "), "{:?}", failed_new.stderr);
        assert_eq!(
            failed_new.stderr.lines().count(),
            1,
            "{:?}",
            failed_new.stderr
        );
        assert!(state_entries(&empty_state).is_empty());
    }
}

#[test]
fn merge_baseline_marks_incomplete_baseline_in_json_and_text() {
    let current = single_engine_report("tsc", "", "", 0);
    let partial_base = single_engine_report("tsc", "src/a.ts(1,1): error TS2322: Old\n", "", 2);
    let mut partial: Value = serde_json::from_slice(&partial_base).unwrap();
    partial["results"][0]["state"] = json!("partial");
    partial["results"][0]["coverage"] = json!("partial");
    partial["state"] = json!("partial");
    partial["coverage"] = json!("partial");
    let partial = as_report(&partial);
    let run = merge_with_baseline(std::slice::from_ref(&current), &partial, "json");
    assert_run(&run, 0);
    let document = parse_document(&run);
    let expected: Value = serde_json::from_str(r#"[{"engine":"tsc","package":".","file":null,"state":"partial","coverage":"partial","engine_exit":2,"error":null}]"#).unwrap();
    assert_eq!(document["baseline"]["incomplete"], expected);
    let text = merge_with_baseline(std::slice::from_ref(&current), &partial, "text");
    assert_run(&text, 0);
    assert_eq!(
        text_of(&text),
        "Baseline incomplete:\n  tsc [.]: partial, coverage partial\nResolved baseline findings:\n  src/a.ts:1:1: error TS2322 (tsc)\n    Old\nTotal: 0 findings (0 new, 0 existing, 0 unbaselined); state clean, coverage complete; baseline 1 resolved, 0 unverified\n"
    );

    let missing = missing_report("tsrs");
    let run = merge_with_baseline(&[current], &missing, "json");
    assert_run(&run, 0);
    let document = parse_document(&run);
    let expected: Value = serde_json::from_str(r#"[{"engine":"tsrs","package":".","file":null,"state":"missing","coverage":"unknown","engine_exit":null,"error":"missing local engine 'tsrs' under target root"}]"#).unwrap();
    assert_eq!(document["baseline"]["incomplete"], expected);
    let text = merge_with_baseline(&[single_engine_report("tsc", "", "", 0)], &missing, "text");
    assert_run(&text, 0);
    let rendered = text_of(&text);
    assert!(
        rendered.starts_with("Baseline incomplete:\n  tsrs [.]: missing, coverage unknown: missing local engine 'tsrs' under target root\nTotal: 0 findings (0 new, 0 existing, 0 unbaselined); state clean, coverage complete; baseline 0 resolved, 0 unverified\n"),
        "{rendered}"
    );
}

#[test]
fn all_reports_incomplete_saved_baseline_and_round_trips_through_merge() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_script(&target.join("node_modules/.bin/fallow"), &fallow_script());
    let state = scratch.join("state");
    fs::create_dir_all(&state).unwrap();
    let partial = "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n";
    let save = run_state(&target, &state, true, "json", &[("ALL_DUPES_OUT", partial)]);
    assert_run(&save, 1);
    let saved_doc = parse_document(&save);
    assert_eq!(
        (
            &saved_doc["state"],
            &saved_doc["coverage"],
            &saved_doc["baseline_saved"]
        ),
        (&json!("partial"), &json!("partial"), &json!(true))
    );
    let file = baseline_file(&state);
    let stored: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert!(stored.get("not_run").is_none() && stored.get("baseline_saved").is_none());
    let compare = run_state(&target, &state, false, "json", &[]);
    assert_run(&compare, 0);
    let document = parse_document(&compare);
    let expected: Value = serde_json::from_str(r#"[{"engine":"fallow-dupes","package":".","file":null,"state":"partial","coverage":"partial","engine_exit":0,"error":null}]"#).unwrap();
    assert_eq!(document["baseline"]["incomplete"], expected);
    let text = run_state(&target, &state, false, "", &[]);
    assert_run(&text, 0);
    let rendered = text_of(&text);
    assert!(
        rendered.contains("Baseline incomplete:\n  fallow-dupes [.]: partial, coverage partial\n"),
        "{rendered}"
    );

    // A saved baseline and an --all document are accepted by --merge and
    // --baseline, which ignore not_run and baseline comparison fields.
    let root = scratch.join("");
    let report = scratch.join("all-report.json");
    let all = run_inspect_envs(&target, &["--all", "--format", "json"], &[]);
    assert_run(&all, 0);
    write_file(&report, &all.stdout);
    let report_s = report.to_str().unwrap();
    let merged = run_cli(
        &root,
        &["--merge", report_s, "--format", "json"],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_run(&merged, 0);
    assert!(parse_document(&merged).get("not_run").is_none());
    let with_base = run_cli(
        &root,
        &[
            "--merge",
            report_s,
            "--baseline",
            file.to_str().unwrap(),
            "--format",
            "json",
        ],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_run(&with_base, 0);
    let compared = parse_document(&with_base);
    assert_eq!(
        compared["baseline"]["incomplete"][0]["engine"],
        json!("fallow-dupes")
    );
}

#[test]
fn oversized_merged_baseline_is_never_stored_in_json_or_text() {
    let (scratch, target, state) = baseline_fixture(&fixed_script("", "", 0, false));
    let save = run_state(&target, &state, true, "json", &[]);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    let old = fs::read(&file).unwrap();
    let diag = scratch.join("diag.txt");
    {
        let mut bytes = b"src/a.ts(1,1): error TS2322: ".to_vec();
        bytes.extend(std::iter::repeat_n(b'a', 34 * 1024 * 1024));
        bytes.push(b'\n');
        write_file(&diag, &bytes);
    }
    let script = format!(
        "#!/bin/sh\ncat {}\nexit 2\n",
        sh_quote(diag.to_str().unwrap())
    );
    assert_valid_shell(&script, "oversized tsc");
    write_script(&target.join("node_modules/.bin/tsc"), &script);
    let baseline_error = format!(
        "inspect: cannot write baseline '{}': larger than 64 MiB\n",
        file.display()
    );
    let mut mismatches = Vec::new();

    let text = run_state(&target, &state, true, "text", &[]);
    if text.code != Some(4) {
        mismatches.push(format!(
            "text: exit {:?}, stderr {:?}",
            text.code, text.stderr
        ));
    }
    let rendered = text_of(&text);
    if !rendered.contains("Source findings:\n  src/a.ts:1:1: error TS2322 (tsc)\n    a") {
        mismatches.push(format!(
            "text: incomplete result output ({} bytes)",
            rendered.len()
        ));
    }
    if !rendered.ends_with(
        "Total: 1 findings (1 error, 0 warning, 0 info, 0 unknown); state findings, coverage complete\n",
    ) {
        mismatches.push("text: missing final total line".to_string());
    }
    if rendered.contains("Baseline saved:") {
        mismatches.push("text: unexpected saved line".to_string());
    }
    if text.stderr != baseline_error {
        mismatches.push(format!("text: stderr {:?}", text.stderr));
    }
    if fs::read(&file).unwrap() != old {
        mismatches.push("text: old baseline changed".to_string());
    }
    if state_entries(&state) != vec![file.clone()] {
        mismatches.push(format!("text: entries {:?}", state_entries(&state)));
    }

    let json = run_state(&target, &state, true, "json", &[]);
    if json.code != Some(4) {
        mismatches.push(format!(
            "json: exit {:?}, stderr {:?}",
            json.code, json.stderr
        ));
    }
    if !json.stdout.is_empty() {
        mismatches.push(format!("json: stdout has {} bytes", json.stdout.len()));
    }
    let expected_json_stderr =
        format!("{baseline_error}inspect: cannot write report: larger than 64 MiB\n");
    if json.stderr != expected_json_stderr {
        mismatches.push(format!("json: stderr {:?}", json.stderr));
    }
    if fs::read(&file).unwrap() != old {
        mismatches.push("json: old baseline changed".to_string());
    }
    if state_entries(&state) != vec![file] {
        mismatches.push(format!("json: entries {:?}", state_entries(&state)));
    }
    assert!(
        mismatches.is_empty(),
        "oversized baseline mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn oversized_stored_baseline_is_refused_without_reading_or_overwriting() {
    let (_scratch, target, state) = baseline_fixture(&fixed_script("", "", 0, false));
    let save = run_state(&target, &state, true, "json", &[]);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    let len = 64 * 1024 * 1024 + 1;
    let sparse = fs::OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&file)
        .unwrap();
    sparse.set_len(len).unwrap();
    drop(sparse);
    for save in [false, true] {
        let run = run_state(&target, &state, save, "json", &[]);
        assert_eq!(run.code, Some(2), "save={save}: stderr {:?}", run.stderr);
        assert_empty_stdout(&run);
        assert_eq!(
            run.stderr,
            format!(
                "inspect: stored baseline '{}' is not valid: larger than 64 MiB\n",
                file.display()
            ),
            "save={save}"
        );
        assert_eq!(fs::metadata(&file).unwrap().len(), len, "save={save}");
        assert_eq!(state_entries(&state), vec![file.clone()], "save={save}");
    }
}

#[test]
fn document_errors_are_refused_before_any_engine_runs() {
    // Invalid UTF-8 as the second document, checked through the normal harness.
    {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let tools = scratch.join("tools");
        write_script(&tools.join("typos"), &fixed_script("", "", 0, true));
        write_file(&target.join("docs/ok.md"), "ok\n");
        write_file(&target.join("docs/bad.md"), [0xff, 0xfe, b'\n']);
        let log = scratch.join("calls.log");
        let command = format!(
            "--all --tools {} --file docs/ok.md --language en --file docs/bad.md --language en --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs(
            &target,
            &split_args(&command),
            &[("ALL_LOG", log.to_str().unwrap())],
        );
        assert_eq!(run.code, Some(2), "utf8: stderr {:?}", run.stderr);
        assert_empty_stdout(&run);
        assert_eq!(
            run.stderr,
            "inspect: --file is not valid UTF-8: 'docs/bad.md'\n"
        );
        assert!(
            !log.exists(),
            "utf8: an engine ran before document validation"
        );
    }

    // Unreadable second document: run from another directory so the harness
    // does not snapshot the mode-000 file inside the target.
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let log = scratch.join("calls.log");
    let append = format!("printf 'called\n' >> {}\n", sh_quote(log.to_str().unwrap()));
    let tsc_script = format!("#!/bin/sh\n{append}exit 0\n");
    let tool_script = format!("#!/bin/sh\n{append}exit 0\n");
    assert_valid_shell(&tsc_script, "logging tsc");
    assert_valid_shell(&tool_script, "logging typos");
    write_script(&target.join("node_modules/.bin/tsc"), &tsc_script);
    let tools = scratch.join("tools");
    write_script(&tools.join("typos"), &tool_script);
    write_file(&target.join("docs/ok.md"), "ok\n");
    let secret = target.join("docs/secret.md");
    write_file(&secret, "secret\n");
    let original_mode = mode(&secret);
    let others = [
        "package.json",
        "tsconfig.json",
        "node_modules/.bin/tsc",
        "docs/ok.md",
    ];
    let before: Vec<(String, Vec<u8>, u32)> = others
        .iter()
        .map(|rel| {
            let path = target.join(rel);
            (rel.to_string(), fs::read(&path).unwrap(), mode(&path))
        })
        .collect();
    struct Restore {
        path: PathBuf,
        mode: u32,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, Permissions::from_mode(self.mode));
        }
    }
    fs::set_permissions(&secret, Permissions::from_mode(0o000)).unwrap();
    let guard = Restore {
        path: secret.clone(),
        mode: original_mode,
    };
    if fs::read(&secret).is_ok() {
        println!("skipping unreadable document case: test process can read mode 000 files");
        return;
    }
    let cwd = Scratch::new();
    let command = format!(
        "--target {} --all --tools {} --file docs/ok.md --language en --file docs/secret.md --language en --format json",
        target.to_str().unwrap(),
        tools.to_str().unwrap()
    );
    let run = run_cli(
        &cwd.join(""),
        &split_args(&command),
        Stdio::piped(),
        Stdio::piped(),
    );
    drop(guard);
    assert_eq!(run.code, Some(2), "unreadable: stderr {:?}", run.stderr);
    assert_empty_stdout(&run);
    assert_eq!(
        run.stderr,
        "inspect: cannot read --file 'docs/secret.md': Permission denied (os error 13)\n"
    );
    assert!(
        !log.exists(),
        "unreadable: an engine ran before document validation"
    );
    assert_eq!(mode(&secret), original_mode, "secret mode not restored");
    assert_eq!(fs::read(&secret).unwrap(), b"secret\n");
    for (rel, bytes, file_mode) in before {
        let path = target.join(&rel);
        assert_eq!(fs::read(&path).unwrap(), bytes, "{rel} changed");
        assert_eq!(mode(&path), file_mode, "{rel} mode changed");
    }
}

#[test]
fn private_state_directory_symlink_is_rejected_without_read_or_write() {
    let (scratch, target, state) = baseline_fixture(&env_script(false));
    let env_one = finding_envs("src/a.ts(1,1): error TS2322: One\n");
    let save = run_state(&target, &state, true, "json", &env_one);
    assert_run(&save, 0);
    let file = baseline_file(&state);
    let old = fs::read(&file).unwrap();
    let dir = file.parent().unwrap().to_path_buf();
    let outside = scratch.join("outside");
    fs::create_dir_all(&outside).unwrap();
    write_file(&outside.join("baseline.json"), &old);
    fs::remove_file(&file).unwrap();
    fs::remove_dir(&dir).unwrap();
    symlink(&outside, &dir).unwrap();
    let env_two = finding_envs("src/a.ts(1,1): error TS2322: Two\n");
    for save in [false, true] {
        let run = run_state(&target, &state, save, "json", &env_two);
        assert_eq!(run.code, Some(2), "save={save}: stderr {:?}", run.stderr);
        assert_empty_stdout(&run);
        assert_eq!(
            run.stderr,
            format!(
                "inspect: stored baseline '{}' is not a regular file\n",
                file.display()
            ),
            "save={save}"
        );
        assert_eq!(
            fs::read(outside.join("baseline.json")).unwrap(),
            old,
            "save={save}: outside baseline changed"
        );
        assert_eq!(
            fs::read_dir(&outside).unwrap().count(),
            1,
            "save={save}: outside directory changed"
        );
    }
}

/// A `package.json` that `--all` cannot read; `content: None` makes it a directory.
struct ManifestCase {
    name: &'static str,
    path: &'static str,
    content: Option<&'static [u8]>,
    stderr_prefix: &'static str,
}

#[test]
fn consulted_package_json_errors_fail_before_engines() {
    let cases: [ManifestCase; 9] = [
        ManifestCase {
            name: "member-invalid",
            path: "apps/a/package.json",
            content: Some(b"{\"name\":\"a\",\"devDependencies\":{\"eslint\":\"^9.0.0\"}, BROKEN}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': ",
        },
        ManifestCase {
            name: "member-not-object",
            path: "apps/a/package.json",
            content: Some(b"[]\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': not a JSON object",
        },
        ManifestCase {
            name: "member-bom",
            path: "apps/a/package.json",
            content: Some(b"\xef\xbb\xbf{}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': unexpected token at char 0",
        },
        ManifestCase {
            name: "member-dependencies",
            path: "apps/a/package.json",
            content: Some(b"{\"dependencies\":[]}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': dependency section 'dependencies' is not an object",
        },
        ManifestCase {
            name: "member-dev-dependencies",
            path: "apps/a/package.json",
            content: Some(b"{\"devDependencies\":[]}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': dependency section 'devDependencies' is not an object",
        },
        ManifestCase {
            name: "member-peer-dependencies",
            path: "apps/a/package.json",
            content: Some(b"{\"peerDependencies\":[]}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': dependency section 'peerDependencies' is not an object",
        },
        ManifestCase {
            name: "member-optional-dependencies",
            path: "apps/a/package.json",
            content: Some(b"{\"optionalDependencies\":[]}\n"),
            stderr_prefix: "inspect: cannot parse 'apps/a/package.json': dependency section 'optionalDependencies' is not an object",
        },
        ManifestCase {
            name: "ancestor-invalid",
            path: "apps/package.json",
            content: Some(b"{\n"),
            stderr_prefix: "inspect: cannot parse 'apps/package.json': ",
        },
        ManifestCase {
            name: "ancestor-directory",
            path: "apps/package.json",
            content: None,
            stderr_prefix: "inspect: cannot read 'apps/package.json': not a regular file",
        },
    ];
    for ManifestCase {
        name,
        path,
        content,
        stderr_prefix,
    } in cases
    {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        write_file(
            &target.join("package.json"),
            "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
        );
        write_file(&target.join("tsconfig.json"), "{}\n");
        make_package(&target.join("apps/a"));
        match content {
            Some(content) => write_file(&target.join(path), content),
            None => fs::create_dir_all(target.join(path)).unwrap(),
        }
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let log = scratch.join("calls.log");
        let run = run_inspect_envs(
            &target,
            &split_args("--all --format json"),
            &[("ALL_LOG", log.to_str().unwrap())],
        );
        assert_eq!(run.code, Some(2), "{name}: stderr {:?}", run.stderr);
        assert_empty_stdout(&run);
        assert_eq!(run.stderr.lines().count(), 1, "{name}: {:?}", run.stderr);
        assert!(
            run.stderr.starts_with(stderr_prefix),
            "{name}: {:?}",
            run.stderr
        );
        assert!(!log.exists(), "{name}: an engine ran");
    }

    // Ancestor directories without package.json are fine.
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/nested/*\"]}\n",
    );
    write_file(&target.join("tsconfig.json"), "{}\n");
    make_package(&target.join("apps/nested/a"));
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    assert_run(
        &run_inspect_envs(&target, &split_args("--all --format json"), &[]),
        0,
    );

    // Unreadable member package.json: run from another directory so the
    // harness does not snapshot the mode-000 file inside the target.
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
    );
    write_file(&target.join("tsconfig.json"), "{}\n");
    make_package(&target.join("apps/a"));
    let package = target.join("apps/a/package.json");
    let marker = scratch.join("called");
    let script = format!(
        "#!/bin/sh\nprintf 'called\\n' >> {}\nexit 0\n",
        sh_quote(marker.to_str().unwrap())
    );
    assert_valid_shell(&script, "unreadable package tsc");
    write_script(&target.join("node_modules/.bin/tsc"), &script);
    let original_mode = mode(&package);
    let others = [
        "package.json",
        "tsconfig.json",
        "apps/a/tsconfig.json",
        "node_modules/.bin/tsc",
    ];
    let before: Vec<(String, Vec<u8>, u32)> = others
        .iter()
        .map(|rel| {
            let path = target.join(rel);
            (rel.to_string(), fs::read(&path).unwrap(), mode(&path))
        })
        .collect();
    struct Restore {
        path: PathBuf,
        mode: u32,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, Permissions::from_mode(self.mode));
        }
    }
    fs::set_permissions(&package, Permissions::from_mode(0o000)).unwrap();
    let guard = Restore {
        path: package.clone(),
        mode: original_mode,
    };
    if fs::read(&package).is_ok() {
        println!("skipping unreadable package.json case: test process can read mode 000 files");
        return;
    }
    let cwd = Scratch::new();
    let command = format!("--target {} --all --format json", target.to_str().unwrap());
    let run = run_cli(
        &cwd.join(""),
        &split_args(&command),
        Stdio::piped(),
        Stdio::piped(),
    );
    drop(guard);
    assert_eq!(run.code, Some(2), "unreadable: stderr {:?}", run.stderr);
    assert_empty_stdout(&run);
    assert_eq!(
        run.stderr,
        "inspect: cannot read 'apps/a/package.json': Permission denied (os error 13)\n"
    );
    assert!(!marker.exists(), "unreadable: an engine ran");
    assert_eq!(
        mode(&package),
        original_mode,
        "package.json mode not restored"
    );
    assert_eq!(fs::read(&package).unwrap(), b"{}\n");
    for (rel, bytes, file_mode) in before {
        let path = target.join(&rel);
        assert_eq!(fs::read(&path).unwrap(), bytes, "{rel} changed");
        assert_eq!(mode(&path), file_mode, "{rel} mode changed");
    }
}

#[test]
fn dangling_state_symlinks_are_refused_before_engines_and_create_nothing() {
    for kind in [
        "link-inside",
        "below-outside",
        "chain-outside",
        "chain-inside",
        "relative-inside",
        "relative-outside",
        "loop",
    ] {
        let scratch = Scratch::new();
        let root = scratch.join("");
        let target = root.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let missing_inside = target.join("missing-state");
        let missing_outside = root.join("missing-out");
        let make_link = |name: &str, destination: &Path| {
            let path = root.join(name);
            symlink(destination, &path).unwrap();
            path
        };
        let (state, leads_inside, links) = match kind {
            "link-inside" => {
                let link = make_link("state-link", &missing_inside);
                (link.clone(), true, vec![link])
            }
            "below-outside" => {
                let link = make_link("state-link", &missing_outside);
                (link.join("sub"), false, vec![link])
            }
            "chain-outside" => {
                let two = make_link("chain-2", &missing_outside);
                let one = make_link("chain-1", &two);
                (one.clone(), false, vec![one, two])
            }
            "chain-inside" => {
                let two = make_link("chain-2", &missing_inside);
                let one = make_link("chain-1", &two);
                (one.clone(), true, vec![one, two])
            }
            "relative-inside" => {
                let link = root.join("rel-link");
                symlink(Path::new("target/missing-rel"), &link).unwrap();
                (link.clone(), true, vec![link])
            }
            "relative-outside" => {
                let link = root.join("rel-out");
                symlink(Path::new("missing-rel-out"), &link).unwrap();
                (link.clone(), false, vec![link])
            }
            _ => {
                let a = root.join("loop-a");
                let b = root.join("loop-b");
                symlink(Path::new("loop-b"), &a).unwrap();
                symlink(Path::new("loop-a"), &b).unwrap();
                (a.clone(), false, vec![a, b])
            }
        };
        let entries = |path: &Path| -> Vec<String> {
            let mut values: Vec<String> = fs::read_dir(path)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            values.sort();
            values
        };
        let before = entries(&root);
        let log = root.join("calls.log");
        let state_s = state.to_str().unwrap();
        let expected = if leads_inside {
            format!(
                "inspect: --state must be outside the target: '{}'\n",
                state.display()
            )
        } else {
            format!(
                "inspect: --state is not a directory: '{}'\n",
                state.display()
            )
        };
        for save in [false, true] {
            let command = if save {
                format!("--all --state {state_s} --save-baseline --format json")
            } else {
                format!("--all --state {state_s} --format json")
            };
            let run = run_inspect_envs(
                &target,
                &split_args(&command),
                &[("ALL_LOG", log.to_str().unwrap())],
            );
            assert_eq!(
                run.code,
                Some(2),
                "{kind} save={save}: stderr {:?}",
                run.stderr
            );
            assert_empty_stdout(&run);
            assert_eq!(run.stderr, expected, "{kind} save={save}");
        }
        assert!(!log.exists(), "{kind}: an engine ran");
        assert_eq!(before, entries(&root), "{kind}: created entries");
        assert!(
            fs::symlink_metadata(&missing_outside).is_err(),
            "{kind}: created target"
        );
        for link in links {
            assert!(
                fs::symlink_metadata(&link)
                    .unwrap()
                    .file_type()
                    .is_symlink(),
                "{kind}: link changed"
            );
        }
    }
}

#[test]
fn non_executable_java_on_path_is_skipped_and_next_entry_runs() {
    let mut mismatches = Vec::new();
    let java_script = |log: &Path| {
        format!(
            "#!/bin/sh\n{{ printf 'call|bin=%s|cwd=%s|args=' \"$0\" \"$(pwd -P)\"; for a in \"$@\"; do printf '|%s' \"$a\"; done; printf '\\n'; }} >> {}\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nprintf '%s' {}\nexit 0\n",
            sh_quote(log.to_str().unwrap()),
            sh_quote(LT_CLEAN)
        )
    };
    for use_good in [true, false] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let log = scratch.join("java.log");
        let nonexec = scratch.join("nonexec-bin/java");
        write_file(&nonexec, java_script(&log));
        fs::set_permissions(&nonexec, Permissions::from_mode(0o644)).unwrap();
        let mut path_entries = vec![scratch.join("nonexec-bin")];
        let good = scratch.join("good-bin/java");
        if use_good {
            write_script(&good, &java_script(&log));
            path_entries.push(scratch.join("good-bin"));
        }
        let path = path_entries
            .iter()
            .map(|entry| entry.to_str().unwrap())
            .collect::<Vec<_>>()
            .join(":");
        let envs = [("JAVA_HOME", ""), ("PATH", path.as_str())];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs(&target, &split_args(&command), &envs);
        if use_good {
            if run.code != Some(0) || !run.stderr.is_empty() {
                mismatches.push(format!(
                    "good: exit {:?}, stderr {:?}",
                    run.code, run.stderr
                ));
            }
            let calls = read_calls(&log);
            if calls.len() != 1 {
                mismatches.push(format!("good: calls {calls:?}"));
            } else {
                let jar = canonical_text(&tools.join("languagetool/languagetool-commandline.jar"));
                let expected_line = format!("-jar {jar} -l es --json -");
                let expected = split_args(&expected_line);
                if calls_for(&calls, &good, Path::new("/"))
                    .iter()
                    .filter(|call| call.args == expected)
                    .count()
                    != 1
                {
                    mismatches.push(format!("good: wrong java call {calls:?}"));
                }
                if !calls_for(&calls, &nonexec, Path::new("/")).is_empty() {
                    mismatches.push(format!("good: nonexec java was called {calls:?}"));
                }
            }
        } else {
            if run.code != Some(3) {
                mismatches.push(format!(
                    "no-good: exit {:?}, stderr {:?}",
                    run.code, run.stderr
                ));
            }
            if run.stderr != "inspect: file 'docs/es.md': java not found\n" {
                mismatches.push(format!("no-good: stderr {:?}", run.stderr));
            }
            if log.exists() {
                mismatches.push("no-good: no java should have run".to_string());
            }
            if run.stdout.is_empty() {
                mismatches.push("no-good: empty stdout".to_string());
            } else {
                let d = parse_document(&run);
                match d["inputs"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|i| i["engine"] == json!("languagetool"))
                {
                    Some(lt) => {
                        if lt["results"][0]
                            != json!({"package":null,"state":"missing","coverage":"unknown","engine_exit":null,"error":"java not found"})
                        {
                            mismatches.push(format!("no-good: LT results {}", lt["results"]));
                        }
                    }
                    None => mismatches.push("no-good: no languagetool input".to_string()),
                }
                let nt: Vec<Value> = d["not_run"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|entry| entry["engine"] == json!("languagetool"))
                    .cloned()
                    .collect();
                if !nt.is_empty() {
                    mismatches.push(format!("no-good: not_run {nt:?}"));
                }
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "non-executable java mismatches:\n{}",
        mismatches.join("\n")
    );
}
#[test]
fn state_path_with_dotdot_is_refused_before_engines() {
    fn snapshot(root: &Path) -> Vec<(String, Vec<u8>)> {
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
                if metadata.is_dir() {
                    out.push((format!("{rel}/"), Vec::new()));
                    walk(root, &entry, out);
                } else if metadata.file_type().is_symlink() {
                    out.push((
                        rel,
                        fs::read_link(&entry)
                            .unwrap()
                            .to_string_lossy()
                            .into_owned()
                            .into_bytes(),
                    ));
                } else {
                    out.push((rel, fs::read(&entry).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        if root.exists() {
            walk(root, root, &mut out);
        }
        out
    }

    let mut mismatches = Vec::new();

    for kind in [
        "reported",
        "existing-dir",
        "missing-dir",
        "regular-file",
        "dangling-link",
        "trailing-dotdot",
    ] {
        let scratch = Scratch::new();
        let root = scratch.join("");
        let target = root.join("target");
        make_package(&target);
        let marker_scratch = Scratch::new();
        let marker = marker_scratch.join("called");
        let script = format!(
            "#!/bin/sh\nprintf 'called\\n' >> {}\nexit 0\n",
            sh_quote(marker.to_str().unwrap())
        );
        assert_valid_shell(&script, "state dotdot tsc");
        write_script(&target.join("node_modules/.bin/tsc"), &script);
        let state = match kind {
            "reported" => {
                symlink(&target, root.join("link-to-target")).unwrap();
                root.join("no_such_dir/../link-to-target/src")
            }
            "existing-dir" => {
                fs::create_dir_all(root.join("existing")).unwrap();
                fs::create_dir_all(root.join("other-state")).unwrap();
                root.join("existing/../other-state")
            }
            "missing-dir" => root.join("missing-dir/../state-out"),
            "regular-file" => {
                write_file(&root.join("afile"), "file\n");
                root.join("afile/../state")
            }
            "dangling-link" => {
                symlink(root.join("missing-link-target"), root.join("dang-link")).unwrap();
                root.join("dang-link/../state")
            }
            _ => {
                fs::create_dir_all(root.join("trailing")).unwrap();
                root.join("trailing/..")
            }
        };
        let before = snapshot(&root);
        let state_s = state.to_str().unwrap();
        let expected = format!("inspect: --state must not contain '..': '{state_s}'\n");
        let cwd = Scratch::new();
        for save in [false, true] {
            let command = if save {
                format!(
                    "--target {} --all --state {state_s} --save-baseline --format json",
                    target.to_str().unwrap()
                )
            } else {
                format!(
                    "--target {} --all --state {state_s} --format json",
                    target.to_str().unwrap()
                )
            };
            let args = split_args(&command);
            let run = run_cli(&cwd.join(""), &args, Stdio::piped(), Stdio::piped());
            if run.code != Some(2) {
                mismatches.push(format!(
                    "{kind} save={save}: exit {:?}, stderr {:?}",
                    run.code, run.stderr
                ));
            }
            if !run.stdout.is_empty() {
                mismatches.push(format!(
                    "{kind} save={save}: stdout has {} bytes",
                    run.stdout.len()
                ));
            }
            if run.stderr != expected {
                mismatches.push(format!(
                    "{kind} save={save}: stderr {:?}, expected {:?}",
                    run.stderr, expected
                ));
            }
        }
        if marker.exists() {
            mismatches.push(format!("{kind}: an engine ran"));
        }
        let after = snapshot(&root);
        if before != after {
            mismatches.push(format!("{kind}: created or changed entries under fixture"));
        }
    }

    for kind in ["symlink-target-dotdot", "ordinary-a..b", "ordinary-..."] {
        let scratch = Scratch::new();
        let root = scratch.join("");
        let target = root.join("target");
        make_package(&target);
        let marker_scratch = Scratch::new();
        let marker = marker_scratch.join("called");
        let script = format!(
            "#!/bin/sh\nprintf 'called\\n' >> {}\nexit 0\n",
            sh_quote(marker.to_str().unwrap())
        );
        assert_valid_shell(&script, "state control tsc");
        write_script(&target.join("node_modules/.bin/tsc"), &script);
        let state = match kind {
            "symlink-target-dotdot" => {
                fs::create_dir_all(root.join("real")).unwrap();
                let outside = root.join("outside-state");
                fs::create_dir_all(&outside).unwrap();
                let link = root.join("state-link");
                symlink(Path::new("real/../outside-state"), &link).unwrap();
                link
            }
            "ordinary-a..b" => {
                let state = root.join("a..b");
                fs::create_dir_all(&state).unwrap();
                state
            }
            _ => {
                let state = root.join("...");
                fs::create_dir_all(&state).unwrap();
                state
            }
        };
        let before = snapshot(&root);
        let cwd = Scratch::new();
        let command = format!(
            "--target {} --all --state {} --format json",
            target.to_str().unwrap(),
            state.to_str().unwrap()
        );
        let args = split_args(&command);
        let run = run_cli(&cwd.join(""), &args, Stdio::piped(), Stdio::piped());
        if run.code != Some(0) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        } else if !run.stderr.is_empty() {
            mismatches.push(format!("{kind}: stderr {:?}", run.stderr));
        } else {
            let d = parse_document(&run);
            if d["baseline"] != Value::Null {
                mismatches.push(format!("{kind}: baseline was not null: {}", d["baseline"]));
            }
        }
        if !marker.exists() {
            mismatches.push(format!("{kind}: tsc did not run"));
        }
        let after = snapshot(&root);
        if before != after {
            mismatches.push(format!("{kind}: fixture changed"));
        }
    }

    assert!(
        mismatches.is_empty(),
        "state dotdot mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn missing_language_tools_are_missing_results() {
    let mut mismatches = Vec::new();
    for name in ["no-tools-en", "empty-tools-es", "partial-tools-en"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let (doc, command, expected_stderr, missing, clean_typos, no_doc_engine) = match name {
            "no-tools-en" => {
                write_file(&target.join("docs/en.md"), "English doc\n");
                (
                    "docs/en.md",
                    "--all --file docs/en.md --language en --format json".to_string(),
                    "inspect: file 'docs/en.md': no --tools directory\n".repeat(2),
                    vec![
                        ("typos", "no --tools directory"),
                        ("harper", "no --tools directory"),
                    ],
                    false,
                    "languagetool",
                )
            }
            "empty-tools-es" => {
                write_file(&target.join("docs/es.md"), "Spanish doc\n");
                let tools = scratch.join("tools");
                fs::create_dir_all(&tools).unwrap();
                (
                    "docs/es.md",
                    format!(
                        "--all --tools {} --file docs/es.md --language es --format json",
                        tools.to_str().unwrap()
                    ),
                    "inspect: file 'docs/es.md': binary not found\n".repeat(2),
                    vec![
                        ("typos", "binary not found"),
                        ("languagetool", "binary not found"),
                    ],
                    false,
                    "harper",
                )
            }
            _ => {
                write_file(&target.join("docs/en.md"), "English doc\n");
                let tools = scratch.join("tools");
                write_script(
                    &tools.join("typos"),
                    "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
                );
                (
                    "docs/en.md",
                    format!(
                        "--all --tools {} --file docs/en.md --language en --format json",
                        tools.to_str().unwrap()
                    ),
                    "inspect: file 'docs/en.md': binary not found\n".to_string(),
                    vec![("harper", "binary not found")],
                    true,
                    "languagetool",
                )
            }
        };
        let run = run_inspect_envs(&target, &split_args(&command), &[]);
        if run.code != Some(3) {
            mismatches.push(format!(
                "{name}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{name}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{name}: empty stdout"));
            continue;
        }
        let d = parse_document(&run);
        if d["state"] != json!("missing") || d["coverage"] != json!("unknown") {
            mismatches.push(format!(
                "{name}: state {}, coverage {}",
                d["state"], d["coverage"]
            ));
        }
        for (engine, error) in missing {
            let input = d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!(engine) && i["scope"]["file"] == json!(doc));
            match input {
                Some(input) => {
                    if input["results"]
                        != json!([{
                            "package": null,
                            "state": "missing",
                            "coverage": "unknown",
                            "engine_exit": null,
                            "error": error,
                        }])
                    {
                        mismatches.push(format!("{name}: {engine} results {}", input["results"]));
                    }
                }
                None => mismatches.push(format!("{name}: no {engine} input")),
            }
            if d["not_run"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["engine"] == json!(engine))
            {
                mismatches.push(format!("{name}: {engine} still in not_run"));
            }
        }
        let no_doc = d["not_run"]
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["engine"] == json!(no_doc_engine));
        match no_doc {
            Some(entry) => {
                if entry
                    != &json!({
                        "engine": no_doc_engine,
                        "package": null,
                        "file": null,
                        "reason": "no document selected"
                    })
                {
                    mismatches.push(format!("{name}: not_run entry {entry}"));
                }
            }
            None => mismatches.push(format!("{name}: missing not_run {no_doc_engine}")),
        }
        if clean_typos {
            let typos = d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!("typos"))
                .unwrap();
            if typos["results"][0]["state"] != json!("clean")
                || typos["results"][0]["coverage"] != json!("complete")
            {
                mismatches.push(format!("{name}: typos result {}", typos["results"][0]));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "missing language mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn missing_language_result_merges_and_remerges() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_file(&target.join("docs/en.md"), "English doc\n");
    let run = run_inspect_envs(
        &target,
        &split_args("--all --file docs/en.md --language en --format json"),
        &[],
    );
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    let report = scratch.join("report.json");
    write_file(&report, &run.stdout);
    let cwd = Scratch::new();
    let merged = cli(
        &cwd.join(""),
        &split_args(&format!(
            "--merge {} --format json",
            report.to_str().unwrap()
        )),
    );
    assert_eq!(merged.code, Some(3), "{}", merged.stderr);
    let d = parse_document(&merged);
    let typos = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["engine"] == json!("typos"))
        .unwrap();
    assert_eq!(typos["scope"]["file"], json!("docs/en.md"));
    assert_eq!(
        typos["results"],
        json!([{
            "package": null,
            "state": "missing",
            "coverage": "unknown",
            "engine_exit": null,
            "error": "no --tools directory",
        }])
    );
    let merged_file = scratch.join("merged.json");
    write_file(&merged_file, &merged.stdout);
    let again = cli(
        &cwd.join(""),
        &split_args(&format!(
            "--merge {} --format json",
            merged_file.to_str().unwrap()
        )),
    );
    assert_eq!(again.code, Some(3), "{}", again.stderr);
    assert_eq!(again.stdout, merged.stdout);
}

#[test]
fn java_home_unusable_is_missing_error_without_path_fallback() {
    let mut mismatches = Vec::new();
    for kind in ["absent", "not-executable", "inside-target"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let good_log = scratch.join("good-java-called");
        let good_script = format!(
            "#!/bin/sh\nprintf 'called\\n' >> {}\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nprintf '%s' {}\nexit 0\n",
            sh_quote(good_log.to_str().unwrap()),
            sh_quote(LT_CLEAN)
        );
        write_script(&scratch.join("good-bin/java"), &good_script);
        let jdk = if kind == "inside-target" {
            target.join("jdk")
        } else {
            scratch.join("jdk")
        };
        fs::create_dir_all(jdk.join("bin")).unwrap();
        let candidate = jdk.join("bin/java");
        if kind == "not-executable" {
            write_file(&candidate, &good_script);
            fs::set_permissions(&candidate, Permissions::from_mode(0o644)).unwrap();
        } else if kind == "inside-target" {
            write_script(&candidate, &good_script);
        }
        let error = if kind == "inside-target" {
            format!(
                "JAVA_HOME must be outside the target: '{}'",
                candidate.display()
            )
        } else {
            format!("JAVA_HOME has no usable java: '{}'", candidate.display())
        };
        let path = scratch.join("good-bin");
        let envs = [
            ("JAVA_HOME", jdk.to_str().unwrap()),
            ("PATH", path.to_str().unwrap()),
        ];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs(&target, &split_args(&command), &envs);
        if run.code != Some(3) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!("inspect: file 'docs/es.md': {error}\n");
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
        } else {
            let d = parse_document(&run);
            match d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!("languagetool"))
            {
                Some(lt) => {
                    if lt["results"]
                        != json!([{
                            "package": null,
                            "state": "missing",
                            "coverage": "unknown",
                            "engine_exit": null,
                            "error": error,
                        }])
                    {
                        mismatches.push(format!("{kind}: LT results {}", lt["results"]));
                    }
                }
                None => mismatches.push(format!("{kind}: no languagetool input")),
            }
            match d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!("typos"))
            {
                Some(typos) if typos["results"][0]["state"] == json!("clean") => {}
                Some(typos) => {
                    mismatches.push(format!("{kind}: typos result {}", typos["results"][0]))
                }
                None => mismatches.push(format!("{kind}: no typos input")),
            }
        }
        if good_log.exists() {
            mismatches.push(format!("{kind}: PATH java fallback was called"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "JAVA_HOME mismatches:\n{}",
        mismatches.join("\n")
    );
}

/// Copies a compiled `java` launcher to `path`.
///
/// It appends `argv[0]` and its own executable path to `$JAVA_LOG`, exits 9
/// unless `argv[0]` names `java`, reads stdin and prints `LT_CLEAN`. The launcher
/// is a binary because the kernel replaces `argv[0]` when it runs a script.
fn install_java_binary(path: &Path) {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    let binary = BINARY.get_or_init(|| {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
        let source = dir.join("fake-java.rs");
        let binary = dir.join("fake-java");
        let code = r#"
use std::io::Write;
fn main() {
    let name = std::path::PathBuf::from(std::env::args_os().next().unwrap());
    let exe = std::env::current_exe().unwrap();
    let log = std::env::var_os("JAVA_LOG").unwrap();
    let mut log = std::fs::OpenOptions::new().create(true).append(true).open(log).unwrap();
    writeln!(log, "{}\n{}", name.display(), exe.display()).unwrap();
    if name.file_name() != Some("java".as_ref()) {
        std::process::exit(9);
    }
    std::io::copy(&mut std::io::stdin(), &mut std::io::sink()).unwrap();
    print!("{}", LT_CLEAN);
}
"#;
        write_file(
            &source,
            format!("const LT_CLEAN: &str = {LT_CLEAN:?};{code}"),
        );
        run_tool("rustc", &["--edition", "2021", "-o"], &[&binary, &source]);
        binary
    });
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    // A separate process writes the copy, so no concurrent test can inherit a
    // descriptor that keeps the binary open for writing.
    run_tool("cp", &[], &[binary, path]);
}

fn run_tool(tool: &str, options: &[&str], paths: &[&Path]) {
    let mut args = options.to_vec();
    args.extend(paths.iter().map(|path| path.to_str().unwrap()));
    let output = run_script(Path::new(tool), &args);
    assert!(
        output.status.success(),
        "{tool} {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn java_runs_resolved_target_with_found_path_as_argv0() {
    let mut mismatches = Vec::new();
    for source in ["home", "path"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let log = scratch.join("java.log");
        let real = scratch.join("real-launcher");
        install_java_binary(&real);
        let (candidate, home, path_value) = if source == "home" {
            let jdk = scratch.join("jdk");
            fs::create_dir_all(jdk.join("bin")).unwrap();
            let candidate = jdk.join("bin/java");
            symlink(&real, &candidate).unwrap();
            (candidate, jdk.to_str().unwrap().to_string(), String::new())
        } else {
            let pathbin = scratch.join("pathbin");
            fs::create_dir_all(&pathbin).unwrap();
            let candidate = pathbin.join("java");
            symlink(&real, &candidate).unwrap();
            (
                candidate,
                String::new(),
                pathbin.to_str().unwrap().to_string(),
            )
        };
        let env_refs = [
            ("JAVA_HOME", home.as_str()),
            ("PATH", path_value.as_str()),
            ("JAVA_LOG", log.to_str().unwrap()),
        ];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs(&target, &split_args(&command), &env_refs);
        if run.code != Some(0) {
            mismatches.push(format!(
                "{source}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        } else {
            let d = parse_document(&run);
            if d["state"] != json!("clean") || d["coverage"] != json!("complete") {
                mismatches.push(format!(
                    "{source}: state {}, coverage {}",
                    d["state"], d["coverage"]
                ));
            }
        }
        let called = fs::read_to_string(&log).unwrap_or_default();
        let expected = format!("{}\n{}\n", candidate.display(), canonical_text(&real));
        if called != expected {
            mismatches.push(format!(
                "{source}: launcher log {:?}, expected {:?}",
                called, expected
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "found java path mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn relative_java_home_runs_resolved_target_with_invocation_absolute_argv0() {
    let mut mismatches = Vec::new();
    for kind in ["direct", "symlink"] {
        let scratch = Scratch::new();
        let cwd = scratch.join("cwd");
        fs::create_dir_all(&cwd).unwrap();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let log = scratch.join("java.log");
        let candidate = cwd.join("jdk/bin/java");
        if kind == "direct" {
            install_java_binary(&candidate);
        } else {
            let real = scratch.join("real-launcher");
            install_java_binary(&real);
            fs::create_dir_all(candidate.parent().unwrap()).unwrap();
            symlink(&real, &candidate).unwrap();
        }
        let envs = [("JAVA_HOME", "jdk"), ("JAVA_LOG", log.to_str().unwrap())];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs_cwd(&target, Some(&cwd), &split_args(&command), &envs);
        if run.code != Some(0) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        if !run.stderr.is_empty() {
            mismatches.push(format!("{kind}: stderr {:?}", run.stderr));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
            continue;
        }
        let d = parse_document(&run);
        if d["state"] != json!("clean") || d["coverage"] != json!("complete") {
            mismatches.push(format!(
                "{kind}: state {}, coverage {}",
                d["state"], d["coverage"]
            ));
        }
        match d["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["engine"] == json!("languagetool"))
        {
            Some(lt) => {
                if lt["scope"]["file"] != json!("docs/es.md")
                    || lt["results"]
                        != json!([{
                            "package": null,
                            "state": "clean",
                            "coverage": "complete",
                            "engine_exit": 0,
                            "error": null,
                        }])
                {
                    mismatches.push(format!("{kind}: LT input {lt}"));
                }
            }
            None => mismatches.push(format!("{kind}: no languagetool input")),
        }
        let called = fs::read_to_string(&log).unwrap_or_default();
        let expected = format!("{}\n{}\n", candidate.display(), canonical_text(&candidate));
        if called != expected {
            mismatches.push(format!(
                "{kind}: launcher logged {called:?}, expected {expected:?}"
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "relative java path mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn relative_java_home_unusable_or_inside_keeps_typed_candidate() {
    let mut mismatches = Vec::new();
    for kind in ["absent", "not-executable", "inside-target"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let tools = scratch.join("tools");
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let cwd = if kind == "inside-target" {
            target.clone()
        } else {
            let cwd = scratch.join("cwd");
            fs::create_dir_all(&cwd).unwrap();
            cwd
        };
        let called_log = scratch.join("java-called.log");
        let decoy = format!(
            "#!/bin/sh\nprintf 'called\\n' >> {}\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nprintf '%s' {}\nexit 0\n",
            sh_quote(called_log.to_str().unwrap()),
            sh_quote(LT_CLEAN)
        );
        assert_valid_shell(&decoy, "unexpected java launcher");
        let candidate = cwd.join("jdk/bin/java");
        match kind {
            "not-executable" => {
                write_file(&candidate, &decoy);
                fs::set_permissions(&candidate, Permissions::from_mode(0o644)).unwrap();
            }
            "inside-target" => write_script(&candidate, &decoy),
            _ => {}
        }
        let pathbin = scratch.join("pathbin");
        write_script(&pathbin.join("java"), &decoy);
        let error = if kind == "inside-target" {
            "JAVA_HOME must be outside the target: 'jdk/bin/java'".to_string()
        } else {
            "JAVA_HOME has no usable java: 'jdk/bin/java'".to_string()
        };
        let envs = [("JAVA_HOME", "jdk"), ("PATH", pathbin.to_str().unwrap())];
        let command = format!(
            "--all --tools {} --file docs/es.md --language es --format json",
            tools.to_str().unwrap()
        );
        let run = run_inspect_envs_cwd(&target, Some(&cwd), &split_args(&command), &envs);
        if run.code != Some(3) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!("inspect: file 'docs/es.md': {error}\n");
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
        } else {
            let d = parse_document(&run);
            if d["state"] != json!("missing") || d["coverage"] != json!("unknown") {
                mismatches.push(format!(
                    "{kind}: state {}, coverage {}",
                    d["state"], d["coverage"]
                ));
            }
            match d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!("languagetool"))
            {
                Some(lt) => {
                    if lt["results"]
                        != json!([{
                            "package": null,
                            "state": "missing",
                            "coverage": "unknown",
                            "engine_exit": null,
                            "error": error,
                        }])
                    {
                        mismatches.push(format!("{kind}: LT results {}", lt["results"]));
                    }
                }
                None => mismatches.push(format!("{kind}: no languagetool input")),
            }
        }
        if called_log.exists() {
            mismatches.push(format!("{kind}: a decoy java was called"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "relative java rejection mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn document_changed_after_validation_is_failed_result() {
    let mut mismatches = Vec::new();
    struct Restore {
        path: PathBuf,
        mode: u32,
    }
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.path, Permissions::from_mode(self.mode));
        }
    }
    for kind in ["invalid", "unreadable"] {
        let scratch = Scratch::new();
        if kind == "unreadable" {
            let probe = scratch.join("probe");
            write_file(&probe, "probe\n");
            fs::set_permissions(&probe, Permissions::from_mode(0o000)).unwrap();
            let readable = fs::read(&probe).is_ok();
            fs::set_permissions(&probe, Permissions::from_mode(0o644)).unwrap();
            let _ = fs::remove_file(&probe);
            if readable {
                println!("skipping unreadable changed-document case: test process can read mode 000 files");
                continue;
            }
        }
        let cwd = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_file(&target.join("docs/es.md"), "Spanish doc\n");
        let script = if kind == "invalid" {
            "#!/bin/sh\nprintf '\\377' > docs/es.md\n".to_string()
        } else {
            "#!/bin/sh\nchmod 000 docs/es.md\n".to_string()
        };
        assert_valid_shell(&script, "document-changing tsc");
        write_script(&target.join("node_modules/.bin/tsc"), &script);
        let tools = scratch.join("tools");
        write_script(
            &tools.join("typos"),
            "#!/bin/sh\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n",
        );
        let doc = target.join("docs/es.md");
        let original_mode = mode(&doc);
        let guard = Restore {
            path: doc.clone(),
            mode: original_mode,
        };
        let command = format!(
            "--target {} --all --tools {} --file docs/es.md --language es --format json",
            target.to_str().unwrap(),
            tools.to_str().unwrap()
        );
        let run = run_cli(
            &cwd.join(""),
            &split_args(&command),
            Stdio::piped(),
            Stdio::piped(),
        );
        drop(guard);
        let error = if kind == "invalid" {
            "--file is not valid UTF-8: 'docs/es.md'"
        } else {
            "cannot read --file 'docs/es.md': Permission denied (os error 13)"
        };
        if run.code != Some(4) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!(
            "inspect: file 'docs/es.md': {error}\ninspect: file 'docs/es.md': binary not found\n"
        );
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
            continue;
        }
        let d = parse_document(&run);
        if d["state"] != json!("failed") || d["coverage"] != json!("unknown") {
            mismatches.push(format!(
                "{kind}: state {}, coverage {}",
                d["state"], d["coverage"]
            ));
        }
        let tsc = d["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["engine"] == json!("tsc"))
            .unwrap();
        if tsc["results"][0]["state"] != json!("clean") {
            mismatches.push(format!("{kind}: tsc result {}", tsc["results"][0]));
        }
        let typos = d["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["engine"] == json!("typos"))
            .unwrap();
        if typos["results"]
            != json!([{
                "package": null,
                "state": "failed",
                "coverage": "unknown",
                "engine_exit": null,
                "error": error,
            }])
        {
            mismatches.push(format!("{kind}: typos results {}", typos["results"]));
        }
        let lt = d["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["engine"] == json!("languagetool"))
            .unwrap();
        if lt["results"]
            != json!([{
                "package": null,
                "state": "missing",
                "coverage": "unknown",
                "engine_exit": null,
                "error": "binary not found",
            }])
        {
            mismatches.push(format!("{kind}: LT results {}", lt["results"]));
        }
        if kind == "invalid" && fs::read(&doc).unwrap() != [0xff] {
            mismatches.push(format!("{kind}: tsc did not change document bytes"));
        }
        if mode(&doc) != original_mode {
            mismatches.push(format!("{kind}: document mode not restored"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "changed document mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn changed_document_removed_directory_or_outside_fails_its_language_results() {
    let mut mismatches = Vec::new();
    for kind in ["removed", "directory", "outside"] {
        let scratch = Scratch::new();
        let cwd = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        let affected = target.join("docs/a.md");
        write_file(&affected, "Affected document\n");
        write_file(&target.join("docs/b.md"), "Unaffected document\n");
        let outside = scratch.join("outside.md");
        write_file(&outside, "OUTSIDE DOCUMENT\n");
        let change = match kind {
            "removed" => "rm docs/a.md\n".to_string(),
            "directory" => "rm docs/a.md && mkdir docs/a.md\n".to_string(),
            _ => format!(
                "rm docs/a.md && ln -s {} docs/a.md\n",
                sh_quote(outside.to_str().unwrap())
            ),
        };
        let tsc = format!("#!/bin/sh\n{change}exit 0\n");
        assert_valid_shell(&tsc, "document-changing tsc");
        write_script(&target.join("node_modules/.bin/tsc"), &tsc);
        let tools = scratch.join("tools");
        let typos_log = scratch.join("typos-stdin.log");
        let harper_log = scratch.join("harper-stdin.log");
        let typos = format!(
            "#!/bin/sh\ncat >> {}\nexit 0\n",
            sh_quote(typos_log.to_str().unwrap())
        );
        let harper = format!(
            "#!/bin/sh\ncat >> {}\nprintf '%s' {}\nexit 0\n",
            sh_quote(harper_log.to_str().unwrap()),
            sh_quote(HARPER_CLEAN)
        );
        assert_valid_shell(&typos, "logging typos");
        assert_valid_shell(&harper, "logging harper");
        write_script(&tools.join("typos"), &typos);
        write_script(&tools.join("harper-cli"), &harper);
        let error = match kind {
            "removed" => "--file not found: 'docs/a.md'",
            "directory" => "--file is not a file: 'docs/a.md'",
            _ => "--file resolves outside target root: 'docs/a.md'",
        };
        let command = format!(
            "--target {} --all --tools {} --file docs/a.md --language en --file docs/b.md --language en --format json",
            target.to_str().unwrap(),
            tools.to_str().unwrap()
        );
        let run = run_cli(
            &cwd.join(""),
            &split_args(&command),
            Stdio::piped(),
            Stdio::piped(),
        );
        if run.code != Some(4) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!("inspect: file 'docs/a.md': {error}\n").repeat(2);
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        match kind {
            "removed" => {
                if fs::symlink_metadata(&affected).is_ok() {
                    mismatches.push(format!("{kind}: fixture still has docs/a.md"));
                }
            }
            "directory" => {
                if !fs::symlink_metadata(&affected).is_ok_and(|m| m.is_dir()) {
                    mismatches.push(format!("{kind}: fixture docs/a.md is not a directory"));
                }
            }
            _ => {
                let is_link =
                    fs::symlink_metadata(&affected).is_ok_and(|m| m.file_type().is_symlink());
                let points = fs::read_link(&affected).ok().as_deref() == Some(outside.as_path());
                if !is_link || !points {
                    mismatches.push(format!(
                        "{kind}: fixture docs/a.md is not the outside symlink"
                    ));
                }
            }
        }
        if fs::read_to_string(&outside).unwrap_or_default() != "OUTSIDE DOCUMENT\n" {
            mismatches.push(format!("{kind}: outside document changed"));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
            continue;
        }
        let d = parse_document(&run);
        if d["state"] != json!("failed") || d["coverage"] != json!("unknown") {
            mismatches.push(format!(
                "{kind}: state {}, coverage {}",
                d["state"], d["coverage"]
            ));
        }
        let inputs = d["inputs"].as_array().unwrap();
        let expected_tsc = json!([{
            "package": ".",
            "state": "clean",
            "coverage": "complete",
            "engine_exit": 0,
            "error": null,
        }]);
        match inputs.iter().find(|i| i["engine"] == json!("tsc")) {
            Some(input) if input["results"] == expected_tsc => {}
            Some(input) => mismatches.push(format!("{kind}: tsc results {}", input["results"])),
            None => mismatches.push(format!("{kind}: no tsc input")),
        }
        let expected_failed = json!([{
            "package": null,
            "state": "failed",
            "coverage": "unknown",
            "engine_exit": null,
            "error": error,
        }]);
        let expected_clean = json!([{
            "package": null,
            "state": "clean",
            "coverage": "complete",
            "engine_exit": 0,
            "error": null,
        }]);
        for engine in ["typos", "harper"] {
            for (file, expected) in [
                ("docs/a.md", &expected_failed),
                ("docs/b.md", &expected_clean),
            ] {
                let input = inputs
                    .iter()
                    .find(|i| i["engine"] == json!(engine) && i["scope"]["file"] == json!(file));
                match input {
                    Some(input) if input["results"] == *expected => {}
                    Some(input) => mismatches.push(format!(
                        "{kind}: {engine} {file} results {}",
                        input["results"]
                    )),
                    None => mismatches.push(format!("{kind}: no {engine} input for {file}")),
                }
            }
        }
        for (name, log) in [("typos", &typos_log), ("harper", &harper_log)] {
            let received = fs::read_to_string(log).unwrap_or_default();
            if received != "Unaffected document\n" {
                mismatches.push(format!(
                    "{kind}: {name} received {received:?}, expected only the unaffected document"
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "changed document mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn changed_document_symlink_to_inside_file_fails_its_language_results() {
    let mut mismatches = Vec::new();
    let cases = [
        (
            "src/code.ts",
            "const linked = \"LINKED CODE CONTENT\";\n",
            "--file 'docs/a.md' requires --range <START:END> for TypeScript/JavaScript sources",
            "en",
            "json",
        ),
        (
            "package.json",
            "{\"private\":true,\"description\":\"LINKED JSON CONTENT\"}\n",
            "unsupported --file extension '.json' (supported: TypeScript/JavaScript source or Markdown/text document)",
            "en",
            "text",
        ),
        (
            "src/noext",
            "LINKED NO EXTENSION CONTENT\n",
            "unsupported --file extension '(none)' (supported: TypeScript/JavaScript source or Markdown/text document)",
            "es",
            "json",
        ),
    ];
    for (linked_rel, linked_content, error, language, format) in cases {
        let scratch = Scratch::new();
        let cwd = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        let linked = target.join(linked_rel);
        write_file(&linked, linked_content);
        let affected = target.join("docs/a.md");
        write_file(&affected, "Affected document\n");
        write_file(&target.join("docs/b.md"), "Unaffected document\n");
        let tsc = format!(
            "#!/bin/sh\nrm docs/a.md && ln -s {} docs/a.md\nexit 0\n",
            sh_quote(linked.to_str().unwrap())
        );
        assert_valid_shell(&tsc, "document-linking tsc");
        write_script(&target.join("node_modules/.bin/tsc"), &tsc);
        let tools = scratch.join("tools");
        let typos_log = scratch.join("typos-stdin.log");
        let harper_log = scratch.join("harper-stdin.log");
        let java_log = scratch.join("java-stdin.log");
        let typos = format!(
            "#!/bin/sh\ncat >> {}\nexit 0\n",
            sh_quote(typos_log.to_str().unwrap())
        );
        let harper = format!(
            "#!/bin/sh\ncat >> {}\nprintf '%s' {}\nexit 0\n",
            sh_quote(harper_log.to_str().unwrap()),
            sh_quote(HARPER_CLEAN)
        );
        let java = format!(
            "#!/bin/sh\ncat >> {}\nprintf '%s' {}\nexit 0\n",
            sh_quote(java_log.to_str().unwrap()),
            sh_quote(LT_CLEAN)
        );
        for (name, script) in [("typos", &typos), ("harper", &harper), ("java", &java)] {
            assert_valid_shell(script, name);
        }
        write_script(&tools.join("typos"), &typos);
        write_script(&tools.join("harper-cli"), &harper);
        write_file(
            &tools.join("languagetool/languagetool-commandline.jar"),
            "jar",
        );
        let jdk = scratch.join("jdk");
        write_script(&jdk.join("bin/java"), &java);
        let wrapper = cwd.join("run-inspect.sh");
        let wrapper_body = format!(
            "#!/bin/sh\ncd {} || exit 9\nexport JAVA_HOME={}\nexec {} \"$@\"\n",
            sh_quote(cwd.join("").to_str().unwrap()),
            sh_quote(jdk.to_str().unwrap()),
            sh_quote(env!("CARGO_BIN_EXE_inspect"))
        );
        assert_valid_shell(&wrapper_body, "inspect wrapper");
        write_script(&wrapper, &wrapper_body);
        let command = format!(
            "--target {} --all --tools {} --file docs/a.md --language {language} --file docs/b.md --language {language} --format {format}",
            target.to_str().unwrap(),
            tools.to_str().unwrap()
        );
        let args = split_args(&command);
        let output = run_script(&wrapper, &args);
        let run = Run {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8(output.stderr).unwrap(),
        };
        if run.code != Some(4) {
            mismatches.push(format!(
                "{linked_rel}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let expected_stderr = format!("inspect: file 'docs/a.md': {error}\n").repeat(2);
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{linked_rel}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        let is_link =
            fs::symlink_metadata(&affected).is_ok_and(|metadata| metadata.file_type().is_symlink());
        let points = fs::read_link(&affected).ok().as_deref() == Some(linked.as_path());
        if !is_link || !points {
            mismatches.push(format!("{linked_rel}: docs/a.md is not the inside symlink"));
        }
        let linked_bytes = fs::read_to_string(&linked).unwrap_or_default();
        if linked_bytes != linked_content {
            mismatches.push(format!("{linked_rel}: linked file changed"));
        }
        let active_logs: Vec<(&str, &PathBuf)> = if language == "en" {
            vec![("typos", &typos_log), ("harper", &harper_log)]
        } else {
            vec![("typos", &typos_log), ("languagetool", &java_log)]
        };
        for (name, log) in active_logs {
            let received = fs::read_to_string(log).unwrap_or_default();
            if received != "Unaffected document\n" {
                mismatches.push(format!(
                    "{linked_rel}: {name} received {received:?}, expected only the unaffected document"
                ));
            }
        }
        let inactive_log = if language == "en" {
            &java_log
        } else {
            &harper_log
        };
        if inactive_log.exists() {
            mismatches.push(format!(
                "{linked_rel}: {} ran for a mismatched language",
                inactive_log.display()
            ));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{linked_rel}: empty stdout"));
            continue;
        }
        if format == "json" {
            let d = parse_document(&run);
            if d["state"] != json!("failed") || d["coverage"] != json!("unknown") {
                mismatches.push(format!(
                    "{linked_rel}: state {}, coverage {}",
                    d["state"], d["coverage"]
                ));
            }
            let inputs = d["inputs"].as_array().unwrap();
            let expected_tsc = json!([{
                "package": ".",
                "state": "clean",
                "coverage": "complete",
                "engine_exit": 0,
                "error": null,
            }]);
            match inputs.iter().find(|i| i["engine"] == json!("tsc")) {
                Some(input) if input["results"] == expected_tsc => {}
                Some(input) => {
                    mismatches.push(format!("{linked_rel}: tsc results {}", input["results"]))
                }
                None => mismatches.push(format!("{linked_rel}: no tsc input")),
            }
            let expected_failed = json!([{
                "package": null,
                "state": "failed",
                "coverage": "unknown",
                "engine_exit": null,
                "error": error,
            }]);
            let expected_clean = json!([{
                "package": null,
                "state": "clean",
                "coverage": "complete",
                "engine_exit": 0,
                "error": null,
            }]);
            let engines: &[&str] = if language == "en" {
                &["typos", "harper"]
            } else {
                &["typos", "languagetool"]
            };
            for &engine in engines {
                for (file, expected) in [
                    ("docs/a.md", &expected_failed),
                    ("docs/b.md", &expected_clean),
                ] {
                    let input = inputs.iter().find(|i| {
                        i["engine"] == json!(engine) && i["scope"]["file"] == json!(file)
                    });
                    match input {
                        Some(input) if input["results"] == *expected => {}
                        Some(input) => mismatches.push(format!(
                            "{linked_rel}: {engine} {file} results {}",
                            input["results"]
                        )),
                        None => {
                            mismatches.push(format!("{linked_rel}: no {engine} input for {file}"))
                        }
                    }
                }
            }
        } else {
            let rendered = String::from_utf8_lossy(&run.stdout);
            let expected_text = format!(
                "Not run:\n  eslint [.]: binary not found\n  fallow-complexity [.]: binary not found\n  fallow-dead-code [.]: binary not found\n  fallow-dupes [.]: binary not found\n  languagetool: no document selected\n  vp-fmt [.]: binary not found\n  vp-lint [.]: binary not found\nIncomplete:\n  harper [docs/a.md]: failed, coverage unknown: {error}\n  typos [docs/a.md]: failed, coverage unknown: {error}\nTotal: 0 findings (0 error, 0 warning, 0 info, 0 unknown); state failed, coverage unknown\n"
            );
            if rendered != expected_text {
                mismatches.push(format!(
                    "{linked_rel}: text output {rendered:?}, expected {expected_text:?}"
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "symlinked document mismatches:\n{}",
        mismatches.join("\n")
    );
}

fn disappearing_typos_run() -> (Run, String) {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_file(&target.join("docs/a.md"), "First document\n");
    write_file(&target.join("docs/b.md"), "Second document\n");
    let tools = scratch.join("tools");
    let typos_path = tools.join("typos");
    let typos = "#!/bin/sh\nrm -- \"$0\"\nwhile IFS= read -r line || [ -n \"$line\" ]; do :; done\nexit 0\n";
    assert_valid_shell(typos, "self-removing typos");
    write_script(&typos_path, typos);
    let harper = format!(
        "#!/bin/sh\ncat >/dev/null\nprintf '%s' {}\nexit 0\n",
        sh_quote(HARPER_CLEAN)
    );
    assert_valid_shell(&harper, "reading harper");
    write_script(&tools.join("harper-cli"), &harper);
    let expected_error = format!("--tool not found: '{}'", typos_path.display());
    let command = format!(
        "--all --tools {} --file docs/a.md --language en --file docs/b.md --language en --format json",
        tools.to_str().unwrap()
    );
    let run = run_inspect_envs(&target, &split_args(&command), &[]);
    (run, expected_error)
}

#[test]
fn disappearing_language_tool_fails_only_the_second_document() {
    let mut mismatches = Vec::new();
    let (run, error) = disappearing_typos_run();
    if run.code != Some(4) {
        mismatches.push(format!("exit {:?}, stderr {:?}", run.code, run.stderr));
    }
    let expected_stderr = format!("inspect: file 'docs/b.md': {error}\n");
    if run.stderr != expected_stderr {
        mismatches.push(format!(
            "stderr {:?}, expected {:?}",
            run.stderr, expected_stderr
        ));
    }
    if run.stdout.is_empty() {
        mismatches.push("empty stdout".to_string());
    } else {
        let d = parse_document(&run);
        if d["state"] != json!("failed") || d["coverage"] != json!("unknown") {
            mismatches.push(format!("state {}, coverage {}", d["state"], d["coverage"]));
        }
        let inputs = d["inputs"].as_array().unwrap();
        let expected_tsc = json!([{
            "package": ".",
            "state": "clean",
            "coverage": "complete",
            "engine_exit": 0,
            "error": null,
        }]);
        match inputs.iter().find(|i| i["engine"] == json!("tsc")) {
            Some(input) if input["results"] == expected_tsc => {}
            Some(input) => mismatches.push(format!("tsc results {}", input["results"])),
            None => mismatches.push("no tsc input".to_string()),
        }
        let expected_clean = json!([{
            "package": null,
            "state": "clean",
            "coverage": "complete",
            "engine_exit": 0,
            "error": null,
        }]);
        let expected_failed = json!([{
            "package": null,
            "state": "failed",
            "coverage": "unknown",
            "engine_exit": null,
            "error": error,
        }]);
        for (engine, file, expected) in [
            ("typos", "docs/a.md", &expected_clean),
            ("typos", "docs/b.md", &expected_failed),
            ("harper", "docs/a.md", &expected_clean),
            ("harper", "docs/b.md", &expected_clean),
        ] {
            let input = inputs
                .iter()
                .find(|i| i["engine"] == json!(engine) && i["scope"]["file"] == json!(file));
            match input {
                Some(input) if input["results"] == *expected => {}
                Some(input) => {
                    mismatches.push(format!("{engine} {file} results {}", input["results"]))
                }
                None => mismatches.push(format!("no {engine} input for {file}")),
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "disappearing tool mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn java_redirected_into_target_between_documents_is_not_executed() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_script(
        &target.join("node_modules/.bin/tsc"),
        &fixed_script("", "", 0, false),
    );
    write_file(&target.join("docs/a.md"), "Primero\n");
    write_file(&target.join("docs/b.md"), "Segundo\n");
    let tools = scratch.join("tools");
    write_file(
        &tools.join("languagetool/languagetool-commandline.jar"),
        "jar",
    );
    write_script(&tools.join("typos"), "#!/bin/sh\ncat >/dev/null\n");
    let marker = scratch.join("inside-ran");
    let inside = target.join("evil");
    let clean = sh_quote(LT_CLEAN);
    let decoy = format!(
        "#!/bin/sh\n: > {}\ncat >/dev/null\nprintf '%s' {clean}\n",
        sh_quote(marker.to_str().unwrap())
    );
    assert_valid_shell(&decoy, "inside java");
    write_script(&inside, &decoy);
    let jdk = scratch.join("jdk");
    fs::create_dir_all(jdk.join("bin")).unwrap();
    let java = jdk.join("bin/java");
    // The kernel sets `$0` of a script to the path given to `execve`.
    let executed = scratch.join("executed.log");
    let launcher = format!(
        "#!/bin/sh\ncat >/dev/null\nprintf '%s' \"$0\" > {}\nln -sfn {} {}\nprintf '%s' {clean}\n",
        sh_quote(executed.to_str().unwrap()),
        sh_quote(inside.to_str().unwrap()),
        sh_quote(java.to_str().unwrap())
    );
    assert_valid_shell(&launcher, "redirecting java");
    let real = scratch.join("real-java");
    write_script(&real, &launcher);
    symlink(&real, &java).unwrap();
    let command = format!(
        "--all --tools {} --file docs/a.md --language es --file docs/b.md --language es --format json",
        tools.to_str().unwrap()
    );
    let envs = [("JAVA_HOME", jdk.to_str().unwrap())];
    let run = run_inspect_envs(&target, &split_args(&command), &envs);
    assert_eq!(fs::read_link(&java).unwrap(), inside);
    assert!(!marker.exists(), "java inside the target was executed");
    assert_eq!(
        fs::read_to_string(&executed).unwrap(),
        canonical_text(&real),
        "java must run the checked file, not the symlink to it"
    );
    let error = format!("--tool must be outside the target: '{}'", java.display());
    assert_eq!(run.code, Some(4), "{}", run.stderr);
    assert_eq!(run.stderr, format!("inspect: file 'docs/b.md': {error}\n"));
    let d = parse_document(&run);
    let results: Vec<&Value> = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|i| i["engine"] == json!("languagetool"))
        .map(|i| &i["results"][0])
        .collect();
    assert_eq!(
        json!(results),
        json!([
            {"package": null, "state": "clean", "coverage": "complete", "engine_exit": 0, "error": null},
            {"package": null, "state": "failed", "coverage": "unknown", "engine_exit": null, "error": error},
        ])
    );
}

#[test]
fn incomplete_package_engines_are_listed_alphabetically() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"devDependencies\":{\"eslint\":\"9.0.0\"}}\n",
    );
    write_file(&target.join("tsconfig.json"), "{}\n");
    let run = run_inspect_envs(&target, &split_args("--all"), &[]);
    assert_eq!(run.code, Some(3), "{}", run.stderr);
    assert_eq!(
        text_of(&run),
        "Not run:\n  fallow-complexity [.]: binary not found\n  fallow-dead-code [.]: binary not found\n  fallow-dupes [.]: binary not found\n  harper: no document selected\n  languagetool: no document selected\n  typos: no document selected\n  vp-fmt [.]: binary not found\n  vp-lint [.]: binary not found\nIncomplete:\n  eslint [.]: missing, coverage unknown: missing local engine 'eslint' under target root\n  tsc [.]: missing, coverage unknown: missing local engine 'tsc' under target root\nTotal: 0 findings (0 error, 0 warning, 0 info, 0 unknown); state missing, coverage unknown\n"
    );
}

#[test]
fn merged_failed_language_report_keeps_exit_four() {
    let (run, error) = disappearing_typos_run();
    assert_eq!(run.code, Some(4), "run stderr: {:?}", run.stderr);
    assert!(
        !run.stdout.is_empty(),
        "run produced no report: {:?}",
        run.stderr
    );
    let dir = Scratch::new();
    let report = dir.join("report.json");
    write_file(&report, &run.stdout);
    let merged = run_cli(
        &dir.join(""),
        &split_args(&format!(
            "--merge {} --format json",
            report.to_str().unwrap()
        )),
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!(merged.code, Some(4), "merge stderr: {:?}", merged.stderr);
    assert_eq!(merged.stderr, "");
    let d = parse_document(&merged);
    assert_eq!(d["state"], json!("failed"));
    let typos_b = d["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["engine"] == json!("typos") && i["scope"]["file"] == json!("docs/b.md"))
        .expect("typos input for docs/b.md");
    assert_eq!(
        typos_b["results"][0],
        json!({
            "package": null,
            "state": "failed",
            "coverage": "unknown",
            "engine_exit": null,
            "error": error,
        })
    );
}

#[test]
fn skipped_baseline_save_reports_missing_or_failed_results() {
    let mut mismatches = Vec::new();
    for kind in ["missing", "failed"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        if kind == "failed" {
            write_script(
                &target.join("node_modules/.bin/tsc"),
                &fixed_script("", "boom\n", 2, false),
            );
        }
        let state = scratch.join("missing-state");
        let run = run_state(&target, &state, true, "json", &[]);
        let (expected_code, expected_stderr) = if kind == "missing" {
            (
                3,
                "inspect: package '.': missing local engine 'tsc' under target root\ninspect: baseline not saved: missing results\n",
            )
        } else {
            (
                4,
                "inspect: package '.': engine 'tsc' failed (exit 2)\nboom\ninspect: baseline not saved: failed results\n",
            )
        };
        if run.code != Some(expected_code) {
            mismatches.push(format!(
                "{kind}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        if run.stderr != expected_stderr {
            mismatches.push(format!(
                "{kind}: stderr {:?}, expected {:?}",
                run.stderr, expected_stderr
            ));
        }
        if state.exists() {
            mismatches.push(format!("{kind}: state directory was created"));
        }
        if run.stdout.is_empty() {
            mismatches.push(format!("{kind}: empty stdout"));
        } else {
            let d = parse_document(&run);
            if d.get("baseline_saved").is_some() {
                mismatches.push(format!("{kind}: unexpected baseline_saved"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "skipped save mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[cfg(target_os = "linux")]
#[test]
fn saved_baseline_is_announced_when_output_write_fails() {
    let mut mismatches = Vec::new();
    for format in ["json", "text"] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_script(
            &target.join("node_modules/.bin/tsc"),
            &fixed_script("", "", 0, false),
        );
        let state = scratch.join("state");
        let cwd = Scratch::new();
        let full = fs::OpenOptions::new()
            .write(true)
            .open("/dev/full")
            .unwrap()
            .into();
        let command = format!(
            "--target {} --all --state {} --save-baseline --format {format}",
            target.to_str().unwrap(),
            state.to_str().unwrap()
        );
        let run = run_cli(&cwd.join(""), &split_args(&command), full, Stdio::piped());
        if run.code != Some(4) {
            mismatches.push(format!(
                "{format}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
        let entries = state_entries(&state);
        if entries.len() != 1 {
            mismatches.push(format!("{format}: baseline entries {entries:?}"));
            continue;
        }
        let file = entries[0].clone();
        let lines: Vec<&str> = run.stderr.lines().collect();
        if lines.len() != 2 {
            mismatches.push(format!("{format}: stderr {:?}", run.stderr));
            continue;
        }
        if !lines[0].starts_with("inspect: cannot write report: ") {
            mismatches.push(format!("{format}: first stderr line {:?}", lines[0]));
        }
        let expected = format!("inspect: baseline saved: '{}'", file.display());
        if lines[1] != expected {
            mismatches.push(format!(
                "{format}: second stderr line {:?}, expected {:?}",
                lines[1], expected
            ));
        }
        match serde_json::from_slice::<Value>(&fs::read(&file).unwrap()) {
            Ok(value) if value["version"] == json!(1) => {}
            Ok(_) => mismatches.push(format!("{format}: stored baseline version")),
            Err(error) => mismatches.push(format!("{format}: stored baseline JSON {error}")),
        }
    }
    assert!(
        mismatches.is_empty(),
        "saved baseline output failures:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn declarations_in_all_dependency_sections_are_missing() {
    let mut mismatches = Vec::new();
    for section in [
        "dependencies",
        "devDependencies",
        "peerDependencies",
        "optionalDependencies",
    ] {
        for (dependency, engine, error) in [
            (
                "eslint",
                "eslint",
                "missing local engine 'eslint' under target root",
            ),
            (
                "vite-plus",
                "vp-lint",
                "missing local engine 'vp' under target root",
            ),
            (
                "vite-plus",
                "vp-fmt",
                "missing local engine 'vp' under target root",
            ),
        ] {
            let scratch = Scratch::new();
            let target = scratch.join("target");
            make_package(&target);
            write_file(
                &target.join("package.json"),
                format!("{{\"{section}\":{{\"{dependency}\":\"1.0.0\"}}}}\n"),
            );
            write_script(
                &target.join("node_modules/.bin/tsc"),
                &fixed_script("", "", 0, false),
            );
            let run = run_inspect_envs(&target, &split_args("--all --format json"), &[]);
            if run.code != Some(3) {
                mismatches.push(format!(
                    "{section}/{dependency}: exit {:?}, stderr {:?}",
                    run.code, run.stderr
                ));
                continue;
            }
            let d = parse_document(&run);
            let input = d["inputs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|i| i["engine"] == json!(engine));
            match input {
                Some(input) => {
                    if input["results"][0]
                        != json!({
                            "package": ".",
                            "state": "missing",
                            "coverage": "unknown",
                            "engine_exit": null,
                            "error": error,
                        })
                    {
                        mismatches.push(format!(
                            "{section}/{dependency}: result {}",
                            input["results"][0]
                        ));
                    }
                }
                None => mismatches.push(format!("{section}/{dependency}: missing input")),
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "declaration mismatches:\n{}",
        mismatches.join("\n")
    );
}
