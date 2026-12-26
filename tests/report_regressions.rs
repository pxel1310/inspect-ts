#![cfg(unix)]

// Regression contract for T7 public `--format json` reports (version 1):
// - Fallow dupes instances keep `file`, `start_line`, and zero-based
//   `start_col` as an unknown-unit location, with test/source classification.
// - Fallow dead-code reads known issue arrays only (`unused_files`,
//   `unused_dependencies`, `unused_exports`, ...), ignores `next_steps` and
//   unknown arrays, and keeps partial locations as
//   `{file, line: null|number, column: null|number, column_unit: "unknown"}`.
//   Mismatched `total_issues` or non-object known-array entries keep the exact
//   native report as an unknown-severity fallback finding and force unknown
//   coverage instead of dropping evidence.
// - ESLint ANSI-prefixed indented issues parse under their file header.
//   Compact, arbitrary, or header-only nonempty output becomes fallback
//   findings with unknown coverage.
// - Type diagnostics from stderr join stdout diagnostics; empty diagnostic
//   streams at tsc exit 1 or tsrs exit 2 still report unknown coverage.
// - Workspace absolute and `..` diagnostic paths resolve to target-relative
//   files; paths escaping the target become fallback findings.
// - Fallow complexity reads `effective_severity` and `name`; type paths may
//   contain parentheses; vp-lint graphical `× ...` plus `╭─[file:line:col]`
//   pairs parse into findings, while unfamiliar output stays fallback.
// - A dupes clone group is one finding; `related` lists its other readable
//   instances, and it is `test` only when every instance is in a test.
// - ESLint headers follow a blank line or start the output, and name a file
//   with an extension; other unindented lines are fallback.
// Every test checks exact CLI exit code, exact stderr, one JSON stdout document,
// and an unchanged target snapshot.

mod support;

use serde_json::{json, Value};
use std::fs;
use std::path::Path;
use support::{
    assert_single_report, fallback_finding, finding, install_script, location, make_package,
    parse_document, result, run_inspect, write_file, Run, Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${REGR_OUT:-}\"\n\
printf '%s' \"${REGR_ERR:-}\" >&2\n\
exit \"${REGR_EXIT:-0}\"\n";

fn install_engine(target: &Path, package_rel: &str, binary: &str) {
    install_script(target, package_rel, binary, FAKE_ENGINE);
}

fn run_report(
    target: &Path,
    args: &[&str],
    raw_stdout: &str,
    raw_stderr: &str,
    raw_exit: i32,
) -> (Run, Value) {
    let run = run_inspect(
        target,
        args,
        [
            ("REGR_OUT", raw_stdout),
            ("REGR_ERR", raw_stderr),
            ("REGR_EXIT", &raw_exit.to_string()),
        ],
    );
    let report = parse_document(&run);
    (run, report)
}

#[test]
fn b1_fallow_dupes_instances_keep_native_file_start_line_and_zero_based_start_col() {
    let cases = [
        (
            "src/a.ts",
            3,
            0,
            "source",
            "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"src/a.ts\",\"start_line\":3,\"start_col\":0}]}]}\n",
        ),
        (
            "src/a.test.ts",
            7,
            4,
            "test",
            "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"src/a.test.ts\",\"start_line\":7,\"start_col\":4}]}]}\n",
        ),
    ];
    for (file, line, column, classification, raw) in cases {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        install_engine(&target, "", "fallow");
        let (run, report) = run_report(
            &target,
            &["--engine", "fallow-dupes", "--format", "json"],
            raw,
            "",
            0,
        );
        assert_eq!(run.code, Some(1));
        assert_eq!(run.stderr, "");
        assert_single_report(
            &report,
            "fallow-dupes",
            "findings",
            "complete",
            result(Some("."), "findings", "complete", Some(0), None),
            vec![finding(
                "fallow-dupes",
                Some("."),
                "warning",
                Some("duplicate-code"),
                "duplicate code",
                location(file, Some(line), Some(column), "unknown"),
                classification,
            )],
        );
    }
}

#[test]
fn b2_fallow_dead_code_known_arrays_only_and_partial_locations() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let raw = concat!(
        "{\"kind\":\"dead-code\",\"total_issues\":2,",
        "\"unused_files\":[{\"path\":\"tests/unused.ts\"}],",
        "\"unused_dependencies\":[{\"path\":\"src/a.ts\",\"line\":12}],",
        "\"next_steps\":[{\"path\":\"src/ignored.ts\",\"line\":1,\"column\":1,\"message\":\"not a finding\"}],",
        "\"future_unknown\":[{\"path\":\"src/also-ignored.ts\"}]}\n"
    );
    let (run, report) = run_report(
        &target,
        &["--engine", "fallow-dead-code", "--format", "json"],
        raw,
        "",
        0,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "fallow-dead-code",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(0), None),
        vec![
            finding(
                "fallow-dead-code",
                Some("."),
                "warning",
                Some("unused-dependencies"),
                "unused dependencies",
                location("src/a.ts", Some(12), None, "unknown"),
                "source",
            ),
            finding(
                "fallow-dead-code",
                Some("."),
                "warning",
                Some("unused-files"),
                "unused files",
                location("tests/unused.ts", None, None, "unknown"),
                "test",
            ),
        ],
    );
}

#[test]
fn b2_fallow_dead_code_mismatched_or_string_entries_keep_fallback_and_unknown_coverage() {
    let cases = [
        (
            "mismatch",
            concat!(
                "{\"kind\":\"dead-code\",\"total_issues\":5,",
                "\"unused_exports\":[{\"path\":\"src/a.ts\",\"line\":3}]}\n"
            ),
        ),
        (
            "string-entry",
            concat!(
                "{\"kind\":\"dead-code\",\"total_issues\":2,",
                "\"unused_exports\":[{\"path\":\"src/a.ts\",\"line\":3},\"stale-string\"]}\n"
            ),
        ),
    ];
    for (name, raw) in cases {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        install_engine(&target, "", "fallow");
        let (run, report) = run_report(
            &target,
            &["--engine", "fallow-dead-code", "--format", "json"],
            raw,
            "",
            0,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(run.stderr, "", "{name}");
        assert_single_report(
            &report,
            "fallow-dead-code",
            "findings",
            "unknown",
            result(Some("."), "findings", "unknown", Some(0), None),
            vec![
                fallback_finding("fallow-dead-code", Some("."), raw),
                finding(
                    "fallow-dead-code",
                    Some("."),
                    "warning",
                    Some("unused-exports"),
                    "unused exports",
                    location("src/a.ts", Some(3), None, "unknown"),
                    "source",
                ),
            ],
        );
    }
}

#[test]
fn b3_eslint_ansi_indented_issue_parses_and_unparsed_output_is_preserved() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "eslint");
    let ansi = "src/a.ts\n\u{1b}[2m  1:2\u{1b}[22m  error  Boom  no-boom\n";
    let (run, report) = run_report(
        &target,
        &["--engine", "eslint", "--format", "json"],
        ansi,
        "",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "eslint",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(1), None),
        vec![finding(
            "eslint",
            Some("."),
            "error",
            Some("no-boom"),
            "Boom",
            location("src/a.ts", Some(1), Some(2), "utf16"),
            "source",
        )],
    );

    for raw in [
        "src/a.ts:1:2: error Boom (no-boom)\n",
        "some arbitrary eslint text\n",
        "src/a.ts\n",
    ] {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        install_engine(&target, "", "eslint");
        let (run, report) = run_report(
            &target,
            &["--engine", "eslint", "--format", "json"],
            raw,
            "",
            0,
        );
        assert_eq!(run.code, Some(1), "{raw:?}");
        assert_eq!(run.stderr, "", "{raw:?}");
        assert_single_report(
            &report,
            "eslint",
            "findings",
            "unknown",
            result(Some("."), "findings", "unknown", Some(0), None),
            vec![fallback_finding("eslint", Some("."), raw)],
        );
    }
}

#[test]
fn b4_type_diagnostics_include_stderr_and_empty_diagnostic_streams_are_unknown() {
    let mixed_stdout = "src/a.ts(1,2): error TS2339: No prop\n";
    let mixed_stderr = "src/b.ts(3,4): error TS2322: Bad\n";
    let stderr_only = "src/b.ts(3,4): error TS2322: Bad\n";
    let cases = [
        (
            "tsc-stderr-only",
            "tsc",
            "",
            stderr_only,
            2,
            "complete",
            vec![finding(
                "tsc",
                Some("."),
                "error",
                Some("TS2322"),
                "Bad",
                location("src/b.ts", Some(3), Some(4), "utf16"),
                "source",
            )],
        ),
        (
            "tsc-mixed",
            "tsc",
            mixed_stdout,
            mixed_stderr,
            1,
            "complete",
            vec![
                finding(
                    "tsc",
                    Some("."),
                    "error",
                    Some("TS2339"),
                    "No prop",
                    location("src/a.ts", Some(1), Some(2), "utf16"),
                    "source",
                ),
                finding(
                    "tsc",
                    Some("."),
                    "error",
                    Some("TS2322"),
                    "Bad",
                    location("src/b.ts", Some(3), Some(4), "utf16"),
                    "source",
                ),
            ],
        ),
        (
            "tsc-empty-diagnostic",
            "tsc",
            "",
            "",
            1,
            "unknown",
            Vec::new(),
        ),
        (
            "tsrs-empty-diagnostic",
            "tsrs",
            "",
            "",
            2,
            "unknown",
            Vec::new(),
        ),
    ];
    for (name, engine, stdout, stderr, engine_exit, coverage, expected_findings) in cases {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        install_engine(&target, "", engine);
        let (run, report) = run_report(
            &target,
            &["--engine", engine, "--format", "json"],
            stdout,
            stderr,
            engine_exit,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(run.stderr, stderr, "{name}");
        assert_single_report(
            &report,
            engine,
            "findings",
            coverage,
            result(
                Some("."),
                "findings",
                coverage,
                Some(i64::from(engine_exit)),
                None,
            ),
            expected_findings,
        );
    }
}

#[test]
fn b5_workspace_paths_resolve_target_relative_and_escape_becomes_fallback() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
    );
    make_package(&target.join("apps/api"));
    write_file(
        &target.join("packages/shared/src/lib.ts"),
        "export const shared = 1;\n",
    );
    write_file(
        &target.join("packages/shared/src/other.ts"),
        "export const other = 2;\n",
    );
    install_engine(&target, "apps/api", "tsc");
    let canonical = fs::canonicalize(&target).unwrap();
    let sibling = format!("{}/packages/shared/src/lib.ts", canonical.display());
    let escape = "../../../outside/secret.ts(6,7): error TS1003: beyond target\n";
    let raw = format!(
        "{sibling}(2,3): error TS1001: sibling absolute\n\
../../packages/shared/src/other.ts(4,5): error TS1002: sibling relative\n\
{escape}"
    );
    let (run, report) = run_report(
        &target,
        &["--engine", "tsc", "--format", "json"],
        &raw,
        "",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(
        report["scope"],
        json!({"packages": ["apps/api"], "file": null, "range": null})
    );
    assert_single_report(
        &report,
        "tsc",
        "findings",
        "unknown",
        result(Some("apps/api"), "findings", "unknown", Some(1), None),
        vec![
            fallback_finding("tsc", Some("apps/api"), escape),
            finding(
                "tsc",
                Some("apps/api"),
                "error",
                Some("TS1001"),
                "sibling absolute",
                location("packages/shared/src/lib.ts", Some(2), Some(3), "utf16"),
                "source",
            ),
            finding(
                "tsc",
                Some("apps/api"),
                "error",
                Some("TS1002"),
                "sibling relative",
                location("packages/shared/src/other.ts", Some(4), Some(5), "utf16"),
                "source",
            ),
        ],
    );
}

#[test]
fn a1_fallow_complexity_uses_effective_severity_and_name() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "fallow");
    let raw = concat!(
        "{\"kind\":\"health\",\"findings\":[",
        "{\"path\":\"src/a.ts\",\"line\":4,\"column\":5,",
        "\"effective_severity\":\"error\",\"name\":\"hugeFunction\"}]}\n"
    );
    let (run, report) = run_report(
        &target,
        &["--engine", "fallow-complexity", "--format", "json"],
        raw,
        "",
        0,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "fallow-complexity",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(0), None),
        vec![finding(
            "fallow-complexity",
            Some("."),
            "error",
            Some("complexity"),
            "hugeFunction",
            location("src/a.ts", Some(4), Some(5), "unknown"),
            "source",
        )],
    );
}

#[test]
fn a2_type_diagnostic_path_with_parentheses_parses() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "tsc");
    let raw = "src/(auth)/login.ts(10,5): error TS2322: Bad\n";
    let (run, report) = run_report(&target, &["--format", "json"], raw, "", 1);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "tsc",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(1), None),
        vec![finding(
            "tsc",
            Some("."),
            "error",
            Some("TS2322"),
            "Bad",
            location("src/(auth)/login.ts", Some(10), Some(5), "utf16"),
            "source",
        )],
    );
}

#[test]
fn a3_vp_graphical_structured_output_parses_and_unfamiliar_output_is_preserved() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    let graphical = "  × eslint(no-unused-vars): Variable 'x' is declared but never used.\n   ╭─[src/a.ts:1:7]\n";
    let (run, report) = run_report(
        &target,
        &["--engine", "vp-lint", "--format", "json"],
        graphical,
        "",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "vp-lint",
        "findings",
        "complete",
        result(Some("."), "findings", "complete", Some(1), None),
        vec![finding(
            "vp-lint",
            Some("."),
            "error",
            Some("eslint(no-unused-vars)"),
            "Variable 'x' is declared but never used.",
            location("src/a.ts", Some(1), Some(7), "unknown"),
            "source",
        )],
    );

    let unfamiliar = "unfamiliar vp output line\n";
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", "vp");
    let (run, report) = run_report(
        &target,
        &["--engine", "vp-lint", "--format", "json"],
        unfamiliar,
        "",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "vp-lint",
        "findings",
        "unknown",
        result(Some("."), "findings", "unknown", Some(1), None),
        vec![fallback_finding("vp-lint", Some("."), unfamiliar)],
    );
}

fn run_once(engine: &str, binary: &str, raw: &str, exit: i32) -> Value {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_engine(&target, "", binary);
    let args = ["--engine", engine, "--format", "json"];
    let (run, report) = run_report(&target, &args, raw, "", exit);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{raw:?}");
    report
}

#[test]
fn r3_001_dupes_related_instances_in_tests_only_and_beside_an_escaping_one() {
    let all_tests = concat!(
        r#"{"kind":"dupes","clone_groups":[{"instances":["#,
        r#"{"file":"src/a.test.ts","start_line":1,"start_col":1},"#,
        r#"{"file":"tests/b.ts","start_line":2,"start_col":1}]}]}"#,
        "\n"
    );
    let escaping = concat!(
        r#"{"kind":"dupes","clone_groups":[{"instances":["#,
        r#"{"file":"src/a.ts","start_line":1,"start_col":1},"#,
        r#"{"file":"../outside.ts","start_line":2,"start_col":1},"#,
        r#"{"file":"src/b.ts","start_line":3,"start_col":1}]}]}"#,
        "\n"
    );
    let cases = [
        (
            all_tests,
            "src/a.test.ts",
            ("tests/b.ts", 2),
            "test",
            "complete",
        ),
        (escaping, "src/a.ts", ("src/b.ts", 3), "source", "unknown"),
    ];
    let mut mismatches = Vec::new();
    for (raw, first, (other, line), classification, coverage) in cases {
        let mut group = finding(
            "fallow-dupes",
            Some("."),
            "warning",
            Some("duplicate-code"),
            "duplicate code",
            location(first, Some(1), Some(1), "unknown"),
            classification,
        );
        group["related"] = json!([location(other, Some(line), Some(1), "unknown")]);
        let expected = if coverage == "unknown" {
            json!([fallback_finding("fallow-dupes", Some("."), raw), group])
        } else {
            json!([group])
        };
        let report = run_once("fallow-dupes", "fallow", raw, 0);
        if report["coverage"] != json!(coverage) || report["findings"] != expected {
            mismatches.push(format!(
                "{first}: {} {}",
                report["coverage"], report["findings"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

/// Returns coverage, `file:line:column` of each structured finding, and fallback text.
fn eslint_summary(raw: &str) -> (Value, Vec<String>, Vec<String>) {
    let report = run_once("eslint", "eslint", raw, 1);
    let (mut found, mut kept) = (Vec::new(), Vec::new());
    for item in report["findings"].as_array().unwrap() {
        let at = &item["location"];
        match item["fallback"]["raw"].as_str() {
            Some(line) => kept.push(line.to_string()),
            None => found.push(format!(
                "{}:{}:{}",
                at["file"].as_str().unwrap(),
                at["line"],
                at["column"]
            )),
        }
    }
    (report["coverage"].clone(), found, kept)
}

#[test]
fn r3_002_eslint_filename_like_continuation_is_not_a_header() {
    let (one, two) = (
        "  1:2  error  First  rule-a\n",
        "  3:4  error  Second  rule-b\n",
    );
    let raw = format!("src/a.ts\n{one}config.json\n{two}\nsrc/b.ts\n{one}");
    let (coverage, found, kept) = eslint_summary(&raw);
    assert_eq!(
        (coverage, found, kept),
        (
            json!("unknown"),
            ["src/a.ts:1:2", "src/a.ts:3:4", "src/b.ts:1:2"]
                .map(String::from)
                .to_vec(),
            vec!["config.json\n".to_string()]
        )
    );

    let mut mismatches = Vec::new();
    for prose in ["And so on...\n", "Prefer another form, e.g. this\n"] {
        let actual = eslint_summary(&format!("src/a.ts\n{one}\n{prose}{two}"));
        let expected = (
            json!("unknown"),
            vec!["src/a.ts:1:2".to_string()],
            vec![two.to_string(), prose.to_string()],
        );
        if actual != expected {
            mismatches.push(format!("{prose:?}: {actual:?}"));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn r3_002_eslint_headers_with_spaces_and_parentheses_stay_complete() {
    let raw = concat!(
        "my app/(auth)/log in.ts\n  1:2  error  First  rule-a\n\n",
        "src/other (copy).ts\n  3:4  error  Second  rule-b\n\n",
        "src/.eslintrc.cjs\n  5:6  error  Third  rule-c\n\n",
        "src/a.b.ts\n  7:8  error  Fourth  rule-d\n\n",
        "src/types.d.ts\n  9:1  error  Fifth  rule-e\n\n",
        "\u{2716} 5 problems (5 errors, 0 warnings)\n"
    );
    let places = [
        "my app/(auth)/log in.ts:1:2",
        "src/.eslintrc.cjs:5:6",
        "src/a.b.ts:7:8",
        "src/other (copy).ts:3:4",
        "src/types.d.ts:9:1",
    ];
    assert_eq!(
        eslint_summary(raw),
        (
            json!("complete"),
            places.map(String::from).to_vec(),
            Vec::new()
        )
    );
}
