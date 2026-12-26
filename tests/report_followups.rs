#![cfg(unix)]

// Follow-up contract for `--format json` reports (version 1):
// - ESLint: an indented line that parses as an issue is an issue, whatever its
//   message says. Only real footers (`✖ N problems (…)` and `N errors and M
//   warnings potentially fixable with the `--fix` option.`) are noise. Any
//   other line that mentions `--fix` follows the normal rules.
// - Fallow dead-code: an entry without its own rule or message takes them from
//   the report array key (`unused_files`: `unused-files`, `unused files`).
//   The default message ends in `: <name>` for a `package_name` or
//   `export_name`. An entry without a top-level path is one finding at its
//   first readable nested location (`imported_from`, `locations`, `edges`, or
//   else `files`), with the others in `related`.
// - tsc and tsrs: indented lines directly after a parsed diagnostic on the same
//   stream join its message with "\n", without ANSI codes and CR. A blank or
//   unindented line ends the diagnostic.
// - A failed engine's nonblank stdout is one fallback finding with the exact text.
// - A report that cannot be written is one stderr line and exit 4.
// - tsc and tsrs exit 0 stays clean whatever stdout says.
// - A language finding is located on a line of the selected range. A match
//   that starts at the end of the selection after its final line ending is on
//   the last selected line, at the UTF-16 column just after that line's text
//   before CR or LF. Without a range the location is unchanged. Typos and
//   Harper only accept a line between 1 and the selected line count, so their
//   findings stay inside the range; Harper spans may end at the selection end.

mod support;

use serde_json::{json, Value};
use std::path::Path;
use support::{
    assert_single_report, fallback_finding, finding, install_script, location, make_package,
    parse_document, result, run_inspect, write_file, write_script, Run, Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${FOLLOW_OUT:-}\"\n\
printf '%s' \"${FOLLOW_ERR:-}\" >&2\n\
exit \"${FOLLOW_EXIT:-0}\"\n";

fn run_report(engine: &str, binary: &str, stdout: &str, stderr: &str, exit: i32) -> (Run, Value) {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_script(&target, "", binary, FAKE_ENGINE);
    let run = run_inspect(
        &target,
        &["--engine", engine, "--format", "json"],
        [
            ("FOLLOW_OUT", stdout),
            ("FOLLOW_ERR", stderr),
            ("FOLLOW_EXIT", &exit.to_string()),
        ],
    );
    let report = parse_document(&run);
    (run, report)
}

fn issue(
    engine: &str,
    severity: &str,
    rule: &str,
    message: &str,
    at: (&str, u64, u64, &str),
) -> Value {
    finding(
        engine,
        Some("."),
        severity,
        Some(rule),
        message,
        location(at.0, Some(at.1), Some(at.2), at.3),
        "source",
    )
}

/// Describes how a run differs from a findings report with exactly `expected`.
fn mismatch(
    name: &str,
    run: &Run,
    report: &Value,
    stderr: &str,
    coverage: &str,
    expected: Vec<Value>,
) -> Option<String> {
    let expected = Value::Array(expected);
    let same = run.code == Some(1)
        && run.stderr == stderr
        && report["state"] == json!("findings")
        && report["coverage"] == json!(coverage)
        && report["findings"] == expected;
    (!same).then(|| {
        format!(
            "{name}: exit {:?}, stderr {:?}, coverage {}\n  actual   {}\n  expected {coverage} {expected}",
            run.code, run.stderr, report["coverage"], report["findings"]
        )
    })
}

#[test]
fn eslint_issues_that_mention_fix_or_summaries_are_not_footers() {
    let messages = [
        "Run with the --fix option",
        "This is fixable by --fix",
        "✖ 1 problem (1 error, 0 warnings)",
        "2 errors and 0 warnings potentially fixable with the `--fix` option.",
    ];
    let footers = [
        "✖ 2 problems (2 errors, 0 warnings)\n  2 errors and 0 warnings potentially fixable with the `--fix` option.\n",
        "✖ 2 problems (1 error, 1 warning)\n  1 error and 1 warning potentially fixable with the `--fix` option.\n",
    ];
    let mut mismatches = Vec::new();
    for message in messages {
        for footer in footers {
            let raw = format!(
                "src/a.ts\n  1:2  error  {message}  rule-a\n  3:4  error  Second  rule-b\n\n{footer}"
            );
            let (run, report) = run_report("eslint", "eslint", &raw, "", 1);
            let at = |line, column| ("src/a.ts", line, column, "utf16");
            mismatches.extend(mismatch(
                message,
                &run,
                &report,
                "",
                "complete",
                vec![
                    issue("eslint", "error", "rule-a", message, at(1, 2)),
                    issue("eslint", "error", "rule-b", "Second", at(3, 4)),
                ],
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn fallow_dead_code_entries_take_rule_and_message_from_their_array_key() {
    let raw = concat!(
        r#"{"kind":"dead-code","total_issues":6,"#,
        r#""unused_files":[{"path":"src/a.ts"}],"#,
        r#""circular_dependencies":[{"path":"src/b.ts"}],"#,
        r#""unused_dev_dependencies":[{"path":"src/c.ts"}],"#,
        r#""boundary_violations":[{"path":"src/d.ts","rule":"own-rule"},"#,
        r#"{"path":"src/e.ts","message":"own message"},"#,
        r#"{"path":"src/f.ts","rule":"own-rule","message":"own message"}]}"#,
        "\n"
    );
    let entry = |file, rule, message| {
        finding(
            "fallow-dead-code",
            Some("."),
            "warning",
            Some(rule),
            message,
            location(file, None, None, "unknown"),
            "source",
        )
    };
    let (run, report) = run_report("fallow-dead-code", "fallow", raw, "", 0);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "fallow-dead-code",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(0), None),
        vec![
            entry("src/a.ts", "unused-files", "unused files"),
            entry("src/b.ts", "circular-dependencies", "circular dependencies"),
            entry(
                "src/c.ts",
                "unused-dev-dependencies",
                "unused dev dependencies",
            ),
            entry("src/d.ts", "own-rule", "boundary violations"),
            entry("src/e.ts", "boundary-violations", "own message"),
            entry("src/f.ts", "own-rule", "own message"),
        ],
    );
}

#[test]
fn type_diagnostics_keep_their_indented_continuation_lines() {
    let raw = concat!(
        "src/a.ts(1,2): error TS2322: Type 'A' is not assignable to type 'B'.\n",
        "  Types of property 'x' are incompatible.\n",
        "\u{1b}[2m    Type 'string' is not assignable to type 'number'.\u{1b}[22m\r\n",
        "src/b.ts(3,4): error TS2345: Argument of type 'C' is not assignable.\r\n",
        "  Property 'y' is missing in type 'C'.\r\n",
        "    'y' is declared here.\r\n",
    );
    let first = "Type 'A' is not assignable to type 'B'.\n  Types of property 'x' are incompatible.\n    Type 'string' is not assignable to type 'number'.";
    let second = "Argument of type 'C' is not assignable.\n  Property 'y' is missing in type 'C'.\n    'y' is declared here.";
    let mut mismatches = Vec::new();
    for (engine, exit) in [("tsc", 2), ("tsrs", 2)] {
        for (stream, stdout, stderr) in [("stdout", raw, ""), ("stderr", "", raw)] {
            let (run, report) = run_report(engine, engine, stdout, stderr, exit);
            mismatches.extend(mismatch(
                &format!("{engine} {stream}"),
                &run,
                &report,
                stderr,
                "complete",
                vec![
                    issue(
                        engine,
                        "error",
                        "TS2322",
                        first,
                        ("src/a.ts", 1, 2, "utf16"),
                    ),
                    issue(
                        engine,
                        "error",
                        "TS2345",
                        second,
                        ("src/b.ts", 3, 4, "utf16"),
                    ),
                ],
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn blank_and_unindented_lines_end_a_type_diagnostic() {
    let head = "src/a.ts(1,2): error TS2322: Head\n  detail\n";
    let cases = [
        ("blank", "\n  stray\n", vec!["  stray\n"]),
        ("whitespace-only", "   \n  stray\n", vec!["  stray\n"]),
        (
            "unindented",
            "prose\n  stray\n",
            vec!["  stray\n", "prose\n"],
        ),
    ];
    let mut mismatches = Vec::new();
    for (name, tail, fallback) in cases {
        let (run, report) = run_report("tsc", "tsc", &format!("{head}{tail}"), "", 2);
        let mut expected: Vec<Value> = fallback
            .iter()
            .map(|line| fallback_finding("tsc", Some("."), line))
            .collect();
        expected.push(issue(
            "tsc",
            "error",
            "TS2322",
            "Head\n  detail",
            ("src/a.ts", 1, 2, "utf16"),
        ));
        mismatches.extend(mismatch(name, &run, &report, "", "unknown", expected));
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn indented_lines_without_a_parsed_diagnostic_stay_fallback() {
    let orphan = "  orphan\n";
    let (run, report) = run_report("tsc", "tsc", orphan, "", 1);
    let expected = vec![fallback_finding("tsc", Some("."), orphan)];
    assert_eq!(
        mismatch("orphan", &run, &report, "", "unknown", expected),
        None
    );

    let (head, detail) = (
        "../outside.ts(1,1): error TS2322: Escaped\n",
        "  detail of escaped\n",
    );
    let raw = format!("{head}{detail}");
    for (stdout, stderr) in [(raw.as_str(), ""), ("", raw.as_str())] {
        let (run, report) = run_report("tsc", "tsc", stdout, stderr, 2);
        let expected = vec![
            fallback_finding("tsc", Some("."), detail),
            fallback_finding("tsc", Some("."), head),
        ];
        assert_eq!(
            mismatch("escaped", &run, &report, stderr, "unknown", expected),
            None
        );
    }
}

fn assert_failed_stdout_is_whole(engine: &str, binary: &str, raw: &str, findings: &[&str]) {
    let (run, report) = run_report(engine, binary, raw, "engine note\n", 2);
    let error = format!("engine '{engine}' failed (exit 2)");
    assert_eq!(run.code, Some(4));
    assert_eq!(
        run.stderr,
        format!("inspect: package '.': {error}\nengine note\n")
    );
    assert_single_report(
        &report,
        engine,
        "failed",
        "unknown",
        result(Some("."), "failed", "unknown", Some(2), Some(&error)),
        findings
            .iter()
            .map(|text| fallback_finding(engine, Some("."), text))
            .collect(),
    );
}

#[test]
fn failed_eslint_stdout_is_one_fallback_in_original_order() {
    let raw = "\nOops! Something went wrong! :(\n\nTypeError: boom\n    at second (b.js:2:2)\n    at first (a.js:1:1)\n";
    assert_failed_stdout_is_whole("eslint", "eslint", raw, &[raw]);
}

#[test]
fn failed_fallow_error_envelope_is_one_fallback_in_original_order() {
    let raw = "{\n  \"error\": true,\n  \"message\": \"invalid config\",\n  \"exit_code\": 2\n}\n";
    assert_failed_stdout_is_whole("fallow-dead-code", "fallow", raw, &[raw]);
}

#[test]
fn failed_engine_with_blank_stdout_has_no_fallback() {
    assert_failed_stdout_is_whole("eslint", "eslint", "\n  \n", &[]);
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_json_report_is_one_stderr_line_and_exit_4() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_file(&target.join("docs/note.md"), "fine\n");
    install_script(&target, "", "tsc", FAKE_ENGINE);
    let typos = scratch.join("tools/typos");
    write_script(&typos, FAKE_ENGINE);
    let language = [
        "--engine",
        "typos",
        "--file",
        "docs/note.md",
        "--tool",
        typos.to_str().unwrap(),
    ];
    let diagnostic = "src/a.ts(1,2): error TS2322: Bad\n";
    let cases: [(&str, &[&str], &str, &str); 3] = [
        ("clean package", &[], "", "0"),
        ("findings package", &[], diagnostic, "1"),
        ("clean language", &language, "", "0"),
    ];
    let mut mismatches = Vec::new();
    for (name, args, stdout, exit) in cases {
        let mut args = args.to_vec();
        args.extend(["--format", "json"]);
        let full = std::fs::File::options()
            .write(true)
            .open(Path::new("/dev/full"))
            .unwrap();
        let run = support::run_inspect_to(
            &target,
            &args,
            [
                ("FOLLOW_OUT", stdout),
                ("FOLLOW_ERR", ""),
                ("FOLLOW_EXIT", exit),
            ],
            full.into(),
        );
        let one_line = run.stderr.starts_with("inspect: cannot write report: ")
            && run.stderr.ends_with('\n')
            && run.stderr.matches('\n').count() == 1;
        if run.code != Some(4) || !one_line {
            mismatches.push(format!(
                "{name}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn type_engines_at_exit_0_stay_clean_with_stdout_text() {
    for engine in ["tsc", "tsrs"] {
        let raw = "Files: 1\nsrc/a.ts(1,2): error TS2322: Ignored at exit 0\n";
        let (run, report) = run_report(engine, engine, raw, "", 0);
        assert_eq!(run.code, Some(0), "{engine}");
        assert_eq!(run.stderr, "", "{engine}");
        assert_single_report(
            &report,
            engine,
            "clean",
            "complete",
            result(Some("."), "clean", "complete", Some(0), None),
            Vec::new(),
        );
    }
}

#[test]
fn eslint_lines_that_mention_fix_outside_the_footer_shapes_are_kept() {
    let footer = "✖ 2 problems (2 errors, 0 warnings)\n  1 error and 0 warnings potentially fixable with the `--fix` option.\n";
    let mut mismatches = Vec::new();
    for line in [
        "Run it again with the --fix option.\n",
        "  Run it again with the --fix option.\n",
        "Some of these are fixable with `--fix`.  rule-a\n",
    ] {
        let raw = format!(
            "src/a.ts\n  1:2  error  Wrong call.\n{line}  3:4  error  Second  rule-b\n\n{footer}"
        );
        let (run, report) = run_report("eslint", "eslint", &raw, "", 1);
        let first = finding(
            "eslint",
            Some("."),
            "error",
            None,
            "Wrong call.",
            location("src/a.ts", Some(1), Some(2), "utf16"),
            "source",
        );
        mismatches.extend(mismatch(
            line,
            &run,
            &report,
            "",
            "unknown",
            vec![
                fallback_finding("eslint", Some("."), line),
                first,
                issue(
                    "eslint",
                    "error",
                    "rule-b",
                    "Second",
                    ("src/a.ts", 3, 4, "utf16"),
                ),
            ],
        ));
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

type Place = (&'static str, Option<u64>, Option<u64>);

fn dead_code(
    rule: &str,
    message: &str,
    classification: &str,
    first: Place,
    related: &[Place],
) -> Value {
    let at = |(file, line, column): Place| location(file, line, column, "unknown");
    let mut value = finding(
        "fallow-dead-code",
        Some("."),
        "error",
        Some(rule),
        message,
        at(first),
        classification,
    );
    if !related.is_empty() {
        value["related"] = related.iter().map(|place| at(*place)).collect();
    }
    value
}

fn assert_dead_code(raw: &str, coverage: &str, expected: Vec<Value>) {
    let (run, report) = run_report("fallow-dead-code", "fallow", raw, "", 1);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "fallow-dead-code",
        "findings",
        coverage,
        result(Some("."), "findings", coverage, Some(1), None),
        expected,
    );
}

// Trimmed from real Fallow 3.59.1 `dead-code` output.
#[test]
fn fallow_entries_with_nested_locations_are_one_finding_each() {
    let raw = concat!(
        r#"{"kind":"dead-code","version":"3.59.1","total_issues":5,"#,
        r#""unlisted_dependencies":[{"package_name":"left-pad","imported_from":["#,
        r#"{"path":"src/index.ts","line":1,"col":7},{"path":"src/other.ts","line":1,"col":7}],"#,
        r#""effective_severity":"error"}],"#,
        r#""duplicate_exports":[{"export_name":"shared","locations":["#,
        r#"{"path":"src/one.ts","line":2,"col":13},{"path":"src/two.ts","line":2,"col":13}],"#,
        r#""effective_severity":"error"}],"#,
        r#""circular_dependencies":[{"files":["src/a.ts","src/b.ts"],"length":2,"line":1,"col":9,"#,
        r#""edges":[{"path":"src/a.ts","line":1,"col":9},{"path":"src/b.ts","line":3,"col":4}],"#,
        r#""effective_severity":"error"}],"#,
        // A re-export cycle's line and col belong to its first file (real Fallow 3.59.1).
        r#""re_export_cycles":[{"files":["src/barrel-a.ts","src/barrel-b.ts"],"kind":"multi-node","#,
        r#""line":1,"col":0,"effective_severity":"error"}],"#,
        r#""package_cycles":[{"packages":["@syn/p","@syn/q"],"#,
        r#""package_roots":["packages/p","packages/q"],"length":2,"edges":["#,
        r#"{"from_package":"@syn/p","to_package":"@syn/q","path":"packages/p/src/index.ts","#,
        r#""target_path":"packages/q/src/index.ts","line":1,"col":9},"#,
        r#"{"from_package":"@syn/q","to_package":"@syn/p","path":"packages/q/src/index.ts","#,
        r#""target_path":"packages/p/src/index.ts","line":2,"col":5}],"#,
        r#""effective_severity":"error"}]}"#,
        "\n"
    );
    assert_dead_code(
        raw,
        "complete",
        vec![
            dead_code(
                "package-cycles",
                "package cycles",
                "source",
                ("packages/p/src/index.ts", Some(1), Some(9)),
                &[("packages/q/src/index.ts", Some(2), Some(5))],
            ),
            dead_code(
                "circular-dependencies",
                "circular dependencies",
                "source",
                ("src/a.ts", Some(1), Some(9)),
                &[("src/b.ts", Some(3), Some(4))],
            ),
            dead_code(
                "re-export-cycles",
                "re export cycles",
                "source",
                ("src/barrel-a.ts", Some(1), Some(0)),
                &[("src/barrel-b.ts", None, None)],
            ),
            dead_code(
                "unlisted-dependencies",
                "unlisted dependencies: left-pad",
                "source",
                ("src/index.ts", Some(1), Some(7)),
                &[("src/other.ts", Some(1), Some(7))],
            ),
            dead_code(
                "duplicate-exports",
                "duplicate exports: shared",
                "source",
                ("src/one.ts", Some(2), Some(13)),
                &[("src/two.ts", Some(2), Some(13))],
            ),
        ],
    );
}

#[test]
fn fallow_nested_locations_keep_readable_ones_beside_the_native_report() {
    let raw = concat!(
        r#"{"kind":"dead-code","total_issues":3,"#,
        r#""duplicate_exports":[{"export_name":"shared","locations":["#,
        r#"{"path":"../outside.ts","line":1,"col":0},{"path":"tests/one.ts","line":2,"col":13},"#,
        r#"{"line":3,"col":0},{"path":"src/two.ts","line":4,"col":13}],"#,
        r#""effective_severity":"error"}],"#,
        r#""circular_dependencies":[{"files":["src/c.ts","../outside.ts"],"length":2,"#,
        r#""line":1,"col":9,"edges":[{"path":"src/c.ts","line":1,"col":9},"#,
        r#"{"path":"../outside.ts","line":1,"col":9}],"effective_severity":"error"}],"#,
        r#""unlisted_dependencies":[{"package_name":"left-pad","imported_from":["#,
        r#"{"path":"../outside.ts","line":1,"col":7}],"effective_severity":"error"}]}"#,
        "\n"
    );
    assert_dead_code(
        raw,
        "unknown",
        vec![
            fallback_finding("fallow-dead-code", Some("."), raw),
            dead_code(
                "circular-dependencies",
                "circular dependencies",
                "source",
                ("src/c.ts", Some(1), Some(9)),
                &[],
            ),
            dead_code(
                "duplicate-exports",
                "duplicate exports: shared",
                "source",
                ("tests/one.ts", Some(2), Some(13)),
                &[("src/two.ts", Some(4), Some(13))],
            ),
        ],
    );
}

#[test]
fn fallow_entries_with_a_path_name_their_package_or_export() {
    let raw = concat!(
        r#"{"kind":"dead-code","total_issues":3,"#,
        r#""unused_exports":[{"path":"src/one.ts","export_name":"shared","line":2,"col":13,"#,
        r#""effective_severity":"error"},"#,
        r#"{"path":"src/two.ts","export_name":"shared","message":"own message","line":2,"col":13,"#,
        r#""effective_severity":"error"}],"#,
        r#""unused_dependencies":[{"package_name":"unused-dep","location":"dependencies","#,
        r#""path":"package.json","line":1,"effective_severity":"error"}]}"#,
        "\n"
    );
    assert_dead_code(
        raw,
        "complete",
        vec![
            dead_code(
                "unused-dependencies",
                "unused dependencies: unused-dep",
                "source",
                ("package.json", Some(1), None),
                &[],
            ),
            dead_code(
                "unused-exports",
                "unused exports: shared",
                "source",
                ("src/one.ts", Some(2), Some(13)),
                &[],
            ),
            dead_code(
                "unused-exports",
                "own message",
                "source",
                ("src/two.ts", Some(2), Some(13)),
                &[],
            ),
        ],
    );
}

#[test]
fn eslint_symbol_lines_other_than_the_problem_summary_are_kept() {
    let mut mismatches = Vec::new();
    for line in [
        "✖ Custom formatter note\n",
        "✔ All files checked\n",
        "✖ 2 problems in a custom formatter\n",
    ] {
        for footer in [
            "✖ 1 problem (1 error, 0 warnings)\n",
            "✖ 3 problems (2 errors, 1 warning)\n",
        ] {
            let raw = format!(
                "src/a.ts\n  1:2  error  First  rule-a\n{line}  3:4  error  Second  rule-b\n\n{footer}"
            );
            let (run, report) = run_report("eslint", "eslint", &raw, "", 1);
            let at = |line, column| ("src/a.ts", line, column, "utf16");
            mismatches.extend(mismatch(
                &format!("{line:?} before {footer:?}"),
                &run,
                &report,
                "",
                "unknown",
                vec![
                    fallback_finding("eslint", Some("."), line),
                    issue("eslint", "error", "rule-a", "First", at(1, 2)),
                    issue("eslint", "error", "rule-b", "Second", at(3, 4)),
                ],
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

/// Runs a language engine on `docs/a.md` holding `content`.
fn run_language(
    engine: &str,
    content: &str,
    range: Option<&str>,
    raw: &str,
    exit: i32,
) -> (Run, Value) {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/a.md"), content);
    let tool = scratch.join("tools/tool");
    write_script(&tool, FAKE_ENGINE);
    let mut args = vec![
        "--engine",
        engine,
        "--file",
        "docs/a.md",
        "--tool",
        tool.to_str().unwrap(),
        "--format",
        "json",
    ];
    let jar = scratch.join("tools/tool.jar");
    if engine == "languagetool" {
        write_file(&jar, "jar");
        args.extend(["--jar", jar.to_str().unwrap()]);
    }
    if let Some(range) = range {
        args.extend(["--range", range]);
    }
    let run = run_inspect(
        &target,
        &args,
        [
            ("FOLLOW_OUT", raw),
            ("FOLLOW_ERR", ""),
            ("FOLLOW_EXIT", &exit.to_string()),
        ],
    );
    let report = parse_document(&run);
    (run, report)
}

fn language_match(offset: u64, length: u64) -> String {
    format!("{{\"warnings\":{{\"incompleteResults\":false}},\"matches\":[{{\"offset\":{offset},\"length\":{length},\"message\":\"At end\",\"rule\":{{\"id\":\"END_RULE\"}}}}]}}\n")
}

#[test]
fn languagetool_match_at_selection_end_stays_on_the_last_selected_line() {
    let cases: [(&str, &str, &str, u64, u64, u64); 7] = [
        (
            "lf",
            "alpha recieve\nsecond recieve\nthird recieve\n",
            "2:2",
            15,
            2,
            15,
        ),
        (
            "crlf",
            "hello recieve\r\nsecond recieve\r\nthird recieve\r\n",
            "2:2",
            16,
            2,
            15,
        ),
        (
            "last line with ending",
            "hello recieve\r\nsecond recieve\r\nthird recieve\r\n",
            "3:3",
            15,
            3,
            14,
        ),
        (
            "last line without ending",
            "hello recieve\r\nsecond recieve",
            "2:2",
            14,
            2,
            15,
        ),
        (
            "range ending last line",
            "first\nlast recieve\n",
            "1:2",
            19,
            2,
            13,
        ),
        (
            "multibyte",
            "uno\ncaf\u{00e9} recieve\r\nthird\n",
            "2:2",
            14,
            2,
            13,
        ),
        ("astral", "uno\n\u{1f600} x\r\nthird\n", "2:2", 6, 2, 5),
    ];
    let mut mismatches = Vec::new();
    for (name, content, range, offset, line, column) in cases {
        let raw = language_match(offset, 0);
        let (run, report) = run_language("languagetool", content, Some(range), &raw, 0);
        let expected = location("docs/a.md", Some(line), Some(column), "utf16");
        if run.code != Some(1)
            || !run.stderr.is_empty()
            || report["findings"][0]["location"] != expected
        {
            mismatches.push(format!(
                "{name}: exit {:?}, location {} expected {expected}",
                run.code, report["findings"][0]["location"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn languagetool_without_range_keeps_its_location() {
    let raw = language_match(4, 0);
    let (run, report) = run_language("languagetool", "a\nb\n", None, &raw, 0);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(report["scope"]["range"], Value::Null);
    assert_eq!(
        report["findings"][0]["location"],
        location("docs/a.md", Some(3), Some(1), "utf16")
    );
}

#[test]
fn harper_span_ending_at_the_selection_end_stays_on_the_selected_line() {
    let raw = "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"rule\":\"SpellCheck\",\"span\":{\"char_start\":13,\"char_end\":15},\"line\":1,\"column\":14,\"message\":\"at end\"}]}]\n";
    let (run, report) = run_language("harper", "second recieve\n", Some("1:1"), raw, 1);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(
        report["findings"][0]["location"],
        location("docs/a.md", Some(1), Some(14), "scalar")
    );
    assert_eq!(report["findings"][0]["location"]["line"], json!(1));
}
