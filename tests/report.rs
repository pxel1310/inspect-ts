#![cfg(unix)]

// Contract for `--format json` (version 1), exercised only through the CLI:
// stdout is exactly one newline-terminated JSON document. Stderr diagnostics and
// exit codes keep their existing text-mode values. The document has:
// - version: 1; engine: selected engine; state: clean, findings, partial,
//   missing, or failed (precedence failed > missing > partial > findings > clean);
//   coverage: complete, partial, or unknown (precedence unknown > partial > complete).
// - scope: packages (sorted package paths for package engines, [] for language
//   engines), file (selected target-relative file or null), and range ({start,end}
//   or null).
// - results: one entry per package sorted by package path, or one package-null
//   entry for a language engine, with state, coverage, engine_exit, and error
//   (null or the inspect diagnostic suffix shown on stderr).
// - findings: sorted by package, location.file, line, column, severity, rule,
//   message, then fallback.raw, with nulls first. Each finding has engine,
//   package, severity (error, warning, info, or unknown), rule (string or null),
//   message, location (null or {file, line, column, column_unit}),
//   classification (test, source, or unknown), and fallback (null or {reason,
//   raw} with exact engine text). Location files are target-relative. Column
//   units are utf16 for tsc, tsrs, eslint, and LanguageTool; byte for Typos;
//   scalar for Harper; and unknown for vp-lint, vp-fmt, and Fallow.
// Engine mappings: tsc and tsrs parse `path(line,column): error TSxxxx: message`;
// eslint parses file headers with `line:column  severity  message  rule` lines;
// vp-lint parses `path:line:column severity message (rule)`;
// vp-fmt parses one existing file per line as `path` or `path (duration)`, with rule
// format, message "file is not formatted", and null line and column; Fallow issue arrays
// default to warning and rule/message duplicate-code/"duplicate code" (dupes),
// the issue array key in kebab and spaced form (dead-code), or complexity/"complexity finding"
// (complexity); Typos uses rule typo and the misspelled text as message with
// column byte_offset + 1; Harper uses lint rule/message; LanguageTool uses
// rule.id/message and defaults severity to warning. Test classification applies
// to a test, tests, or __tests__ path segment or a .test/.spec stem suffix.
// Unparsed engine output becomes an unknown-severity fallback finding and makes
// coverage unknown. An engine that closes stdin before consuming input fails
// with "stdin closed before input was consumed".
// A dupes clone group is one finding; `related` lists its other readable locations.
// ESLint headers follow a blank line or start the output, and name a file with an extension.

mod support;

use serde_json::{json, Value};
use std::path::Path;
use support::{
    fallback_finding, install_script, make_package, parse_document, result, run_inspect,
    write_file, write_script, Run, Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${REPORT_STDOUT:-}\"\n\
printf '%s' \"${REPORT_STDERR:-}\" >&2\n\
exit \"${REPORT_EXIT:-0}\"\n";

fn install_fake_engine(target: &Path, package_rel: &str, engine: &str) {
    install_script(target, package_rel, engine, FAKE_ENGINE);
}

fn install_output_engine(target: &Path, package_rel: &str, engine: &str, output: &str, exit: i32) {
    let body = format!("#!/bin/sh\ncat >/dev/null\nprintf '%s' '{output}'\nexit {exit}\n");
    install_script(target, package_rel, engine, &body);
}

fn run_raw(
    scratch: &Scratch,
    target: &Path,
    args: &[&str],
    raw_stdout: &str,
    raw_stderr: &str,
    raw_exit: i32,
) -> Run {
    let _ = scratch;
    run_inspect(
        target,
        args,
        [
            ("REPORT_STDOUT", raw_stdout),
            ("REPORT_STDERR", raw_stderr),
            ("REPORT_EXIT", &raw_exit.to_string()),
        ],
    )
}

fn run_report(
    scratch: &Scratch,
    target: &Path,
    args: &[&str],
    raw_stdout: &str,
    raw_stderr: &str,
    raw_exit: i32,
) -> (Run, Value) {
    let run = run_raw(scratch, target, args, raw_stdout, raw_stderr, raw_exit);
    let report = parse_document(&run);
    (run, report)
}

fn finding(
    engine: &str,
    package: Option<&str>,
    severity: &str,
    rule: Option<&str>,
    message: &str,
    location: Option<(&str, u64, u64, &str)>,
    classification: &str,
) -> Value {
    let location = location.map_or(Value::Null, |(file, line, column, unit)| {
        support::location(file, Some(line), Some(column), unit)
    });
    support::finding(
        engine,
        package,
        severity,
        rule,
        message,
        location,
        classification,
    )
}

#[test]
fn json_is_versioned_single_document_and_text_default_is_preserved() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_fake_engine(&target, "", "tsc");

    for args in [&[][..], &["--format", "text"][..]] {
        let run = run_raw(&scratch, &target, args, "", "", 0);
        assert_eq!(run.code, Some(0));
        assert_eq!(run.stdout, b". [tsc]: clean\n");
        assert_eq!(run.stderr, "");
    }

    let (run, report) = run_report(&scratch, &target, &["--format", "json"], "", "", 0);
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stderr, "");
    assert_eq!(report["version"], json!(1));
    assert_eq!(report["engine"], json!("tsc"));
    assert_eq!(report["state"], json!("clean"));
    assert_eq!(report["coverage"], json!("complete"));
    assert_eq!(
        report["scope"],
        json!({"packages": ["."], "file": null, "range": null})
    );
    assert_eq!(
        report["results"],
        json!([result(Some("."), "clean", "complete", Some(0), None)])
    );
    assert_eq!(report["findings"], json!([]));

    let diagnostic = "src/a.ts(1,2): error TS2322: Type 'string' is not assignable.\n";
    let text = run_raw(&scratch, &target, &[], diagnostic, "", 1);
    assert_eq!(text.code, Some(1));
    assert_eq!(
        text.stdout,
        format!(". [tsc]: diagnostics (exit 1)\n{diagnostic}").into_bytes()
    );
    assert_eq!(text.stderr, "");

    let (json_run, json_report) =
        run_report(&scratch, &target, &["--format", "json"], diagnostic, "", 1);
    assert_eq!(json_run.code, Some(1));
    assert_eq!(json_run.stderr, "");
    assert_eq!(json_report["state"], json!("findings"));
    assert_eq!(json_report["coverage"], json!("complete"));
    assert_eq!(json_report["findings"].as_array().unwrap().len(), 1);
}

#[test]
fn invalid_format_is_a_usage_error_with_no_report() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let cases: [(&[&str], &str); 4] = [
        (
            &["--format", "yaml"],
            "inspect: invalid --format 'yaml' (expected text or json)\n",
        ),
        (
            &["--format", "JSON"],
            "inspect: invalid --format 'JSON' (expected text or json)\n",
        ),
        (
            &["--format", ""],
            "inspect: invalid --format '' (expected text or json)\n",
        ),
        (&["--format"], "inspect: --format requires text or json\n"),
    ];
    for (args, expected_stderr) in cases {
        let run = run_raw(&scratch, &target, args, "", "", 0);
        assert_eq!(run.code, Some(2), "{args:?}");
        assert_eq!(run.stdout, b"", "{args:?}");
        assert_eq!(run.stderr, expected_stderr, "{args:?}");
    }
}

struct EngineCase {
    engine: &'static str,
    binary: &'static str,
    raw: &'static str,
    stderr: &'static str,
    engine_exit: i32,
    cli_exit: i32,
    expected: Value,
}

#[test]
fn engine_families_emit_normalized_versioned_findings() {
    let cases = vec![
        EngineCase {
            engine: "tsc", binary: "tsc", stderr: "tsc note\n", engine_exit: 1, cli_exit: 1,
            raw: "./src/a.ts(1,2): error TS2322: Type 'string' is not assignable to type 'number'.\n",
            expected: finding("tsc", Some("."), "error", Some("TS2322"), "Type 'string' is not assignable to type 'number'.", Some(("src/a.ts", 1, 2, "utf16")), "source"),
        },
        EngineCase {
            engine: "tsrs", binary: "tsrs", stderr: "", engine_exit: 2, cli_exit: 1,
            raw: "src/a.test.ts(2,4): error TS2339: Property 'x' does not exist.\n",
            expected: finding("tsrs", Some("."), "error", Some("TS2339"), "Property 'x' does not exist.", Some(("src/a.test.ts", 2, 4, "utf16")), "test"),
        },
        EngineCase {
            engine: "eslint", binary: "eslint", stderr: "", engine_exit: 0, cli_exit: 1,
            raw: "src/a.ts\n  1:2  warning  Unexpected any  @typescript-eslint/no-explicit-any\n\n\u{2716} 1 problem (0 errors, 1 warning)\n",
            expected: finding("eslint", Some("."), "warning", Some("@typescript-eslint/no-explicit-any"), "Unexpected any", Some(("src/a.ts", 1, 2, "utf16")), "source"),
        },
        EngineCase {
            engine: "vp-lint", binary: "vp", stderr: "", engine_exit: 0, cli_exit: 1,
            raw: "src/a.test.ts:2:5 warning unusedVar (no-unused-vars)\n",
            expected: finding("vp-lint", Some("."), "warning", Some("no-unused-vars"), "unusedVar", Some(("src/a.test.ts", 2, 5, "unknown")), "test"),
        },
        EngineCase {
            engine: "fallow-dupes", binary: "fallow", stderr: "", engine_exit: 0, cli_exit: 1,
            raw: "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"path\":\"src/a.ts\",\"line\":1,\"column\":2}]}]}\n",
            expected: finding("fallow-dupes", Some("."), "warning", Some("duplicate-code"), "duplicate code", Some(("src/a.ts", 1, 2, "unknown")), "source"),
        },
        EngineCase {
            engine: "fallow-dead-code", binary: "fallow", stderr: "", engine_exit: 0, cli_exit: 1,
            raw: "{\"kind\":\"dead-code\",\"total_issues\":1,\"unused_exports\":[{\"path\":\"src/a.ts\",\"line\":2,\"column\":3}]}\n",
            expected: finding("fallow-dead-code", Some("."), "warning", Some("unused-exports"), "unused exports", Some(("src/a.ts", 2, 3, "unknown")), "source"),
        },
        EngineCase {
            engine: "fallow-complexity", binary: "fallow", stderr: "", engine_exit: 0, cli_exit: 1,
            raw: "{\"kind\":\"health\",\"findings\":[{\"path\":\"src/a.ts\",\"line\":4,\"column\":5}]}\n",
            expected: finding("fallow-complexity", Some("."), "warning", Some("complexity"), "complexity finding", Some(("src/a.ts", 4, 5, "unknown")), "source"),
        },
        EngineCase {
            engine: "typos", binary: "typos", stderr: "", engine_exit: 2, cli_exit: 1,
            raw: "{\"byte_offset\":2,\"corrections\":[\"receive\"],\"line_num\":1,\"path\":\"-\",\"type\":\"typo\",\"typo\":\"recieve\"}\n",
            expected: finding("typos", None, "warning", Some("typo"), "recieve", Some(("docs/note.md", 1, 3, "byte")), "source"),
        },
        EngineCase {
            engine: "harper", binary: "harper", stderr: "harper note\n", engine_exit: 1, cli_exit: 1,
            raw: "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"rule\":\"SpellCheck\",\"span\":{\"char_start\":2,\"char_end\":9},\"line\":1,\"column\":3,\"message\":\"recieve\"}]}]\n",
            expected: finding("harper", None, "warning", Some("SpellCheck"), "recieve", Some(("docs/note.md", 1, 3, "scalar")), "source"),
        },
        EngineCase {
            engine: "languagetool", binary: "languagetool", stderr: "java note\n", engine_exit: 0, cli_exit: 1,
            raw: "{\"warnings\":{\"incompleteResults\":false},\"matches\":[{\"offset\":2,\"length\":7,\"message\":\"Posible error\",\"rule\":{\"id\":\"SPANISH_WORD_REPEAT_RULE\"}}]}\n",
            expected: finding("languagetool", None, "warning", Some("SPANISH_WORD_REPEAT_RULE"), "Posible error", Some(("docs/note.md", 1, 3, "utf16")), "source"),
        },
    ];

    for case in cases {
        let scratch = Scratch::new();
        let target = scratch.join("target");
        make_package(&target);
        write_file(&target.join("docs/note.md"), "A recieve here.\n");
        write_file(&target.join("src/a.ts"), "const x = 1;\n");
        let language = matches!(case.engine, "typos" | "harper" | "languagetool");
        let mut args: Vec<String> = Vec::new();
        if language {
            let tool = scratch.join("tools/tool");
            write_script(&tool, FAKE_ENGINE);
            args.extend(
                ["--engine", case.engine, "--file", "docs/note.md"]
                    .iter()
                    .map(|v| v.to_string()),
            );
            args.push("--tool".to_string());
            args.push(tool.to_str().unwrap().to_string());
            if case.engine == "languagetool" {
                let jar = scratch.join("tools/tool.jar");
                write_file(&jar, "jar");
                args.push("--jar".to_string());
                args.push(jar.to_str().unwrap().to_string());
            }
        } else {
            install_fake_engine(&target, "", case.binary);
            args.extend(["--engine", case.engine].iter().map(|v| v.to_string()));
        }
        args.extend(["--format", "json"].iter().map(|v| v.to_string()));
        let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();

        let (run, report) = run_report(
            &scratch,
            &target,
            &arg_refs,
            case.raw,
            case.stderr,
            case.engine_exit,
        );
        assert_eq!(run.code, Some(case.cli_exit), "{}", case.engine);
        assert_eq!(run.stderr, case.stderr, "{}", case.engine);
        assert_eq!(report["version"], json!(1), "{}", case.engine);
        assert_eq!(report["engine"], json!(case.engine));
        assert_eq!(report["state"], json!("findings"), "{}", case.engine);
        assert_eq!(report["coverage"], json!("complete"), "{}", case.engine);
        let expected_scope = if language {
            json!({"packages": [], "file": "docs/note.md", "range": null})
        } else {
            json!({"packages": ["."], "file": null, "range": null})
        };
        assert_eq!(report["scope"], expected_scope, "{}", case.engine);
        let result_package = if language { None } else { Some(".") };
        assert_eq!(
            report["results"],
            json!([result(
                result_package,
                "findings",
                "complete",
                Some(case.engine_exit as i64),
                None
            )]),
            "{}",
            case.engine
        );
        assert_eq!(
            report["findings"],
            json!([case.expected]),
            "{}",
            case.engine
        );
    }
}

#[test]
fn workspace_scope_is_explicit_and_findings_sort_deterministically() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\",\"libs/*\"]}\n",
    );
    make_package(&target.join("apps/api"));
    make_package(&target.join("libs/core"));
    install_output_engine(
        &target,
        "apps/api",
        "tsc",
        "src/b.ts(2,1): error TS1001: second\nsrc/a.ts(10,2): error TS1002: first\n",
        1,
    );
    install_output_engine(
        &target,
        "libs/core",
        "tsc",
        "src/index.ts(3,3): error TS1003: core\n",
        1,
    );

    let (run, report) = run_report(
        &scratch,
        &target,
        &["--engine", "tsc", "--format", "json"],
        "",
        "",
        0,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(report["version"], json!(1));
    assert_eq!(report["engine"], json!("tsc"));
    assert_eq!(report["state"], json!("findings"));
    assert_eq!(report["coverage"], json!("complete"));
    assert_eq!(
        report["scope"],
        json!({"packages": ["apps/api", "libs/core"], "file": null, "range": null})
    );
    assert_eq!(
        report["results"],
        json!([
            result(Some("apps/api"), "findings", "complete", Some(1), None),
            result(Some("libs/core"), "findings", "complete", Some(1), None)
        ])
    );
    assert_eq!(
        report["findings"],
        json!([
            finding(
                "tsc",
                Some("apps/api"),
                "error",
                Some("TS1002"),
                "first",
                Some(("apps/api/src/a.ts", 10, 2, "utf16")),
                "source"
            ),
            finding(
                "tsc",
                Some("apps/api"),
                "error",
                Some("TS1001"),
                "second",
                Some(("apps/api/src/b.ts", 2, 1, "utf16")),
                "source"
            ),
            finding(
                "tsc",
                Some("libs/core"),
                "error",
                Some("TS1003"),
                "core",
                Some(("libs/core/src/index.ts", 3, 3, "utf16")),
                "source"
            )
        ])
    );
}

#[test]
fn classification_and_finding_order_cover_test_paths() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_fake_engine(&target, "", "vp");
    let raw = concat!(
        "tests/helper.ts:3:4 warning helperMsg (rule-helper)\n",
        "src/a.ts:5:6 warning sourceMsg (rule-source)\n",
        "src/a.test.ts:1:2 error testMsg (rule-test)\n",
        "src/__tests__/unit.ts:2:1 warning unitMsg (rule-unit)\n"
    );

    let (run, report) = run_report(
        &scratch,
        &target,
        &["--engine", "vp-lint", "--format", "json"],
        raw,
        "",
        0,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(report["state"], json!("findings"));
    assert_eq!(report["coverage"], json!("complete"));
    assert_eq!(
        report["findings"],
        json!([
            finding(
                "vp-lint",
                Some("."),
                "warning",
                Some("rule-unit"),
                "unitMsg",
                Some(("src/__tests__/unit.ts", 2, 1, "unknown")),
                "test"
            ),
            finding(
                "vp-lint",
                Some("."),
                "error",
                Some("rule-test"),
                "testMsg",
                Some(("src/a.test.ts", 1, 2, "unknown")),
                "test"
            ),
            finding(
                "vp-lint",
                Some("."),
                "warning",
                Some("rule-source"),
                "sourceMsg",
                Some(("src/a.ts", 5, 6, "unknown")),
                "source"
            ),
            finding(
                "vp-lint",
                Some("."),
                "warning",
                Some("rule-helper"),
                "helperMsg",
                Some(("tests/helper.ts", 3, 4, "unknown")),
                "test"
            )
        ])
    );
}

fn unformatted(package: &str, file: &str, classification: &str) -> Value {
    support::finding(
        "vp-fmt",
        Some(package),
        "warning",
        Some("format"),
        "file is not formatted",
        support::location(file, None, None, "unknown"),
        classification,
    )
}

#[test]
fn vp_fmt_reports_each_unformatted_file_relative_to_the_target() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"workspaces\":[\"apps/*\"]}\n",
    );
    make_package(&target.join("apps/api"));
    install_fake_engine(&target, "", "vp");
    for file in [
        "scripts/pool sizing.test.mjs",
        "deploy/migrate.cjs",
        ".prettierrc",
        "src/plain.ts",
    ] {
        write_file(&target.join("apps/api").join(file), "{}\n");
    }
    let raw = "Checking formatting...\n\nscripts/pool sizing.test.mjs (1.2s)\ndeploy/migrate.cjs (0ms)\n.prettierrc (3ms)\nsrc/plain.ts\n\nFormat issues found in above 4 files. Run without `--check` to fix.\nFinished in 110ms on 2110 files using 14 threads.\n";
    let args = ["--engine", "vp-fmt", "--format", "json"];
    let (run, report) = run_report(&scratch, &target, &args, raw, "", 1);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    support::assert_single_report(
        &report,
        "vp-fmt",
        "findings",
        "complete",
        result(Some("apps/api"), "findings", "complete", Some(1), None),
        vec![
            unformatted("apps/api", "apps/api/.prettierrc", "source"),
            unformatted("apps/api", "apps/api/deploy/migrate.cjs", "source"),
            unformatted("apps/api", "apps/api/scripts/pool sizing.test.mjs", "test"),
            unformatted("apps/api", "apps/api/src/plain.ts", "source"),
        ],
    );
}

#[test]
fn vp_fmt_keeps_unrecognized_lines_and_failed_output_as_fallback() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_fake_engine(&target, "", "vp");
    let args = ["--engine", "vp-fmt", "--format", "json"];

    write_file(&target.join("src/a.ts"), "const a = 1\n");
    write_file(&scratch.join("outside.ts"), "const b = 1\n");
    let raw = "src/a.ts (0ms)\nunexpected notice\n../outside.ts (0ms)\n";
    let (run, report) = run_report(&scratch, &target, &args, raw, "", 1);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    support::assert_single_report(
        &report,
        "vp-fmt",
        "findings",
        "unknown",
        result(Some("."), "findings", "unknown", Some(1), None),
        vec![
            fallback_finding("vp-fmt", Some("."), "../outside.ts (0ms)\n"),
            fallback_finding("vp-fmt", Some("."), "unexpected notice\n"),
            unformatted(".", "src/a.ts", "source"),
        ],
    );

    let raw = "Checking formatting...\n";
    let (run, report) = run_report(&scratch, &target, &args, raw, "", 1);
    let error = "engine 'vp-fmt' failed (exit 1)";
    assert_eq!(run.code, Some(4));
    assert_eq!(run.stderr, format!("inspect: package '.': {error}\n"));
    support::assert_single_report(
        &report,
        "vp-fmt",
        "failed",
        "unknown",
        result(Some("."), "failed", "unknown", Some(1), Some(error)),
        vec![fallback_finding("vp-fmt", Some("."), raw)],
    );
}

#[test]
fn language_scope_records_explicit_file_and_range() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("docs/guide.md"),
        "line one\nsecond an an\nthird\n",
    );
    let tool = scratch.join("tools/harper");
    write_script(&tool, FAKE_ENGINE);
    let raw = "[{\"file\":\"<stdin>\",\"lint_count\":1,\"lints\":[{\"rule\":\"RepeatedWords\",\"span\":{\"char_start\":0,\"char_end\":2},\"line\":1,\"column\":2,\"message\":\"repeat\"}]}]\n";

    let args = [
        "--engine",
        "harper",
        "--file",
        "docs/guide.md",
        "--range",
        "2:2",
        "--tool",
        tool.to_str().unwrap(),
        "--format",
        "json",
    ];
    let (run, report) = run_report(&scratch, &target, &args, raw, "", 1);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(
        report["scope"],
        json!({"packages": [], "file": "docs/guide.md", "range": {"start": 2, "end": 2}})
    );
    assert_eq!(
        report["results"],
        json!([result(None, "findings", "complete", Some(1), None)])
    );
    assert_eq!(
        report["findings"],
        json!([finding(
            "harper",
            None,
            "warning",
            Some("RepeatedWords"),
            "repeat",
            Some(("docs/guide.md", 2, 2, "scalar")),
            "source"
        )])
    );
}

#[test]
fn unparsed_findings_and_failed_engines_are_never_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_fake_engine(&target, "", "tsc");
    let unparsed = "error TS9999: no location here\n";
    let (run, report) = run_report(&scratch, &target, &["--format", "json"], unparsed, "", 1);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(report["state"], json!("findings"));
    assert_eq!(report["coverage"], json!("unknown"));
    assert_eq!(
        report["results"],
        json!([result(Some("."), "findings", "unknown", Some(1), None)])
    );
    assert_eq!(
        report["findings"],
        json!([fallback_finding("tsc", Some("."), unparsed)])
    );

    let failed = Scratch::new();
    let failed_target = failed.join("target");
    make_package(&failed_target);
    install_fake_engine(&failed_target, "", "eslint");
    let raw = "fatal config detail\n";
    let (run, report) = run_report(
        &failed,
        &failed_target,
        &["--engine", "eslint", "--format", "json"],
        raw,
        "eslint crash\n",
        2,
    );
    assert_eq!(run.code, Some(4));
    assert_eq!(
        run.stderr,
        "inspect: package '.': engine 'eslint' failed (exit 2)\neslint crash\n"
    );
    assert_eq!(report["state"], json!("failed"));
    assert_eq!(report["coverage"], json!("unknown"));
    assert_eq!(
        report["results"],
        json!([result(
            Some("."),
            "failed",
            "unknown",
            Some(2),
            Some("engine 'eslint' failed (exit 2)")
        )])
    );
    assert_eq!(
        report["findings"],
        json!([fallback_finding("eslint", Some("."), raw)])
    );
}

#[test]
fn missing_and_partial_engines_are_reported_as_not_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    let (run, report) = run_report(&scratch, &target, &["--format", "json"], "", "", 0);
    assert_eq!(run.code, Some(3));
    assert_eq!(
        run.stderr,
        "inspect: package '.': missing local engine 'tsc' under target root\n"
    );
    assert_eq!(report["state"], json!("missing"));
    assert_eq!(report["coverage"], json!("unknown"));
    assert_eq!(
        report["results"],
        json!([result(
            Some("."),
            "missing",
            "unknown",
            None,
            Some("missing local engine 'tsc' under target root")
        )])
    );
    assert_eq!(report["findings"], json!([]));

    let partial = Scratch::new();
    let partial_target = partial.join("target");
    make_package(&partial_target);
    install_fake_engine(&partial_target, "", "fallow");
    let degraded = "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n";
    let (run, report) = run_report(
        &partial,
        &partial_target,
        &["--engine", "fallow-dupes", "--format", "json"],
        degraded,
        "",
        0,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(report["state"], json!("partial"));
    assert_eq!(report["coverage"], json!("partial"));
    assert_eq!(
        report["results"],
        json!([result(Some("."), "partial", "partial", Some(0), None)])
    );
    assert_eq!(report["findings"], json!([]));

    let language = Scratch::new();
    let language_target = language.join("target");
    write_file(&language_target.join("docs/note.md"), "es es\n");
    let java = language.join("tools/java");
    let jar = language.join("tools/tool.jar");
    write_script(&java, FAKE_ENGINE);
    write_file(&jar, "jar");
    let raw = "{\"warnings\":{\"incompleteResults\":true},\"matches\":[{\"offset\":0,\"length\":5,\"message\":\"repeat\",\"rule\":{\"id\":\"SPANISH_WORD_REPEAT_RULE\"}}]}\n";
    let args = [
        "--engine",
        "languagetool",
        "--file",
        "docs/note.md",
        "--tool",
        java.to_str().unwrap(),
        "--jar",
        jar.to_str().unwrap(),
        "--format",
        "json",
    ];
    let (run, report) = run_report(&language, &language_target, &args, raw, "info\n", 0);
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "info\n");
    assert_eq!(report["state"], json!("partial"));
    assert_eq!(report["coverage"], json!("partial"));
    assert_eq!(
        report["results"],
        json!([result(None, "partial", "partial", Some(0), None)])
    );
    assert_eq!(
        report["findings"],
        json!([finding(
            "languagetool",
            None,
            "warning",
            Some("SPANISH_WORD_REPEAT_RULE"),
            "repeat",
            Some(("docs/note.md", 1, 1, "utf16")),
            "source"
        )])
    );
}

#[test]
fn early_stdin_closure_does_not_report_false_clean() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    write_file(&target.join("docs/big.md"), "recieve ".repeat(300_000));
    let tool = scratch.join("tools/typos");
    write_script(&tool, "#!/bin/sh\nexec 0<&-\nexit 0\n");
    let base_args = [
        "--engine",
        "typos",
        "--file",
        "docs/big.md",
        "--tool",
        tool.to_str().unwrap(),
    ];
    let diagnostic = "inspect: file 'docs/big.md': engine 'typos' failed (exit 0: stdin closed before input was consumed)\n";

    let text = run_raw(&scratch, &target, &base_args, "", "", 0);
    assert_eq!(text.code, Some(4));
    assert_eq!(text.stdout, b"");
    assert_eq!(text.stderr, diagnostic);

    let mut json_args = base_args.to_vec();
    json_args.extend(["--format", "json"]);
    let (run, report) = run_report(&scratch, &target, &json_args, "", "", 0);
    assert_eq!(run.code, Some(4));
    assert_eq!(run.stderr, diagnostic);
    assert_eq!(report["state"], json!("failed"));
    assert_eq!(report["coverage"], json!("unknown"));
    assert_eq!(
        report["results"],
        json!([result(
            None,
            "failed",
            "unknown",
            Some(0),
            Some("engine 'typos' failed (exit 0: stdin closed before input was consumed)")
        )])
    );
    assert_eq!(report["findings"], json!([]));
}

fn report_once(engine: &str, binary: &str, raw: &str, exit: i32) -> Value {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_fake_engine(&target, "", binary);
    let args = ["--engine", engine, "--format", "json"];
    let (run, report) = run_report(&scratch, &target, &args, raw, "", exit);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""), "{raw:?}");
    report
}

#[test]
fn fallow_dupes_group_is_one_finding_with_related_instances() {
    let raw = concat!(
        r#"{"kind":"dupes","clone_groups":[{"instances":["#,
        r#"{"file":"src/a.test.ts","start_line":1,"start_col":1},"#,
        r#"{"file":"src/b.ts","start_line":2,"start_col":1},"#,
        r#"{"file":"tests/c.ts","start_line":3,"start_col":1}]}]}"#,
        "\n"
    );
    let at =
        |file, line| json!({"file": file, "line": line, "column": 1, "column_unit": "unknown"});
    let first = Some(("src/a.test.ts", 1, 1, "unknown"));
    let (rule, message) = (Some("duplicate-code"), "duplicate code");
    let mut group = finding(
        "fallow-dupes",
        Some("."),
        "warning",
        rule,
        message,
        first,
        "source",
    );
    group["related"] = json!([at("src/b.ts", 2), at("tests/c.ts", 3)]);
    let report = report_once("fallow-dupes", "fallow", raw, 0);
    assert_eq!(report["coverage"], json!("complete"));
    assert_eq!(report["findings"], json!([group]));
}

#[test]
fn eslint_message_continuations_are_fallback_and_never_become_files() {
    let (one, two) = (
        "  1:2  error  First  rule-a\n",
        "  3:4  error  Second  rule-b\n",
    );
    let text = "second line of the message  some-rule\n";
    let prose = "This is prose about the run.\n";
    let all = ["src/a.ts:1:2", "src/a.ts:3:4", "src/b.ts:1:2"];
    let cases: [(String, &[&str], &[&str]); 2] = [
        (
            format!("src/a.ts\n{one}{text}{two}\nsrc/b.ts\n{one}"),
            &all,
            &[text],
        ),
        (
            format!("src/a.ts\n{one}\n{prose}{two}"),
            &all[..1],
            &[two, prose],
        ),
    ];
    let mut mismatches = Vec::new();
    for (raw, places, fallback) in cases {
        let report = report_once("eslint", "eslint", &raw, 1);
        let (mut found, mut kept) = (Vec::new(), Vec::new());
        for item in report["findings"].as_array().unwrap() {
            let at = &item["location"];
            match (item["fallback"]["raw"].as_str(), at["file"].as_str()) {
                (Some(line), _) => kept.push(line.to_string()),
                (None, file) => {
                    found.push(format!("{}:{}:{}", file.unwrap(), at["line"], at["column"]))
                }
            }
        }
        if report["coverage"] != json!("unknown") || found != places || kept != fallback {
            mismatches.push(format!(
                "{raw:?}: {} {found:?} {kept:?}",
                report["coverage"]
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
