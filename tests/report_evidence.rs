#![cfg(unix)]

// Evidence regressions for T7 version 1 JSON reports and unchanged text mode:
// - R1: contradictory Fallow dead-code count/shape reports are partial in both
//   modes, exit 1, keep the exact native report as fallback, and keep readable
//   entries; clean empty-array reports stay clean.
// - R2: ESLint and graphical vp-lint preserve double spaces inside messages
//   and do not invent a rule for parsing errors.
// - R3: tsc stderr diagnostics and escaped/non-located TS errors remain
//   fallback with unknown coverage; informational stderr keeps prior coverage.
// - R4: Fallow entries outside the target or non-object entries become
//   fallback with unknown coverage; valid entries remain findings.
// - R5 and the conservation test: self-contained output blocks declare their
//   exact structured findings and unparsed lines. Every ordered pair, all
//   blocks, and all blocks reversed must yield exactly those findings, keep
//   each unparsed line verbatim in fallback.raw, keep parsed and noise lines
//   out of it, and report unknown coverage only when a line is unparsed.
// Every case checks exact CLI exit, exact stderr, one newline-terminated JSON
// document (or exact text output for text-mode cases), and unchanged target.

mod support;

use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use support::{
    assert_single_report, install_script, location, make_package, parse_document, run_inspect, Run,
    Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${EVID_OUT:-}\"\n\
printf '%s' \"${EVID_ERR:-}\" >&2\n\
exit \"${EVID_EXIT:-0}\"\n";

// Reusing one target lets the combinatorial test write each fake engine once.
struct Target {
    _scratch: Scratch,
    path: PathBuf,
}

impl Target {
    fn new(binary: &str) -> Self {
        let scratch = Scratch::new();
        let path = scratch.join("target");
        make_package(&path);
        install_script(&path, "", binary, FAKE_ENGINE);
        Self {
            _scratch: scratch,
            path,
        }
    }

    fn execute(&self, args: &[&str], raw_stdout: &str, raw_stderr: &str, raw_exit: i32) -> Run {
        run_inspect(
            &self.path,
            args,
            [
                ("EVID_OUT", raw_stdout),
                ("EVID_ERR", raw_stderr),
                ("EVID_EXIT", &raw_exit.to_string()),
            ],
        )
    }
}

fn execute(binary: &str, args: &[&str], raw_stdout: &str, raw_stderr: &str, raw_exit: i32) -> Run {
    Target::new(binary).execute(args, raw_stdout, raw_stderr, raw_exit)
}

fn run_report(
    binary: &str,
    args: &[&str],
    raw_stdout: &str,
    raw_stderr: &str,
    raw_exit: i32,
) -> (Run, Value) {
    let run = execute(binary, args, raw_stdout, raw_stderr, raw_exit);
    let report = parse_document(&run);
    (run, report)
}

fn result(state: &str, coverage: &str, engine_exit: Option<i64>) -> Value {
    support::result(Some("."), state, coverage, engine_exit, None)
}

fn finding(
    engine: &str,
    severity: &str,
    rule: Option<&str>,
    message: &str,
    finding_location: Value,
    classification: &str,
) -> Value {
    support::finding(
        engine,
        Some("."),
        severity,
        rule,
        message,
        finding_location,
        classification,
    )
}

fn fallback_finding(engine: &str, raw: &str) -> Value {
    support::fallback_finding(engine, Some("."), raw)
}

fn fallback_lines(report: &Value) -> Vec<&str> {
    report["findings"]
        .as_array()
        .expect("findings array")
        .iter()
        .filter_map(|finding| finding["fallback"]["raw"].as_str())
        .flat_map(|raw| raw.split_inclusive('\n'))
        .map(|line| line.trim_end_matches('\n'))
        .collect()
}

#[test]
fn r1_contradictory_fallow_dead_code_is_partial_in_text_and_json() {
    let cases = [
        (
            "string-array",
            "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":\"oops\"}\n",
            vec![fallback_finding(
                "fallow-dead-code",
                "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":\"oops\"}\n",
            )],
        ),
        (
            "readable-with-zero-count",
            "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":[{\"path\":\"src/a.ts\"}]}\n",
            vec![
                fallback_finding(
                    "fallow-dead-code",
                    "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":[{\"path\":\"src/a.ts\"}]}\n",
                ),
                finding(
                    "fallow-dead-code",
                    "warning",
                    Some("unused-files"),
                    "unused files",
                    location("src/a.ts", None, None, "unknown"),
                    "source"),
            ],
        ),
    ];
    for (name, raw, expected_findings) in cases {
        let text = execute("fallow", &["--engine", "fallow-dead-code"], raw, "", 0);
        assert_eq!(text.code, Some(1), "text {name}");
        assert_eq!(text.stderr, "", "text {name}");
        assert_eq!(
            String::from_utf8(text.stdout).unwrap(),
            format!(". [fallow-dead-code]: partial (degraded coverage)\n{raw}"),
            "text {name}"
        );

        let (run, report) = run_report(
            "fallow",
            &["--engine", "fallow-dead-code", "--format", "json"],
            raw,
            "",
            0,
        );
        assert_eq!(run.code, Some(1), "json {name}");
        assert_eq!(run.stderr, "", "json {name}");
        assert_single_report(
            &report,
            "fallow-dead-code",
            "partial",
            "unknown",
            result("partial", "unknown", Some(0)),
            expected_findings,
        );
    }
}

#[test]
fn controls_stay_clean_complete_or_keep_informational_stderr_coverage() {
    let raw = "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":[]}\n";
    let text = execute("fallow", &["--engine", "fallow-dead-code"], raw, "", 0);
    assert_eq!(text.code, Some(0));
    assert_eq!(text.stderr, "");
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        format!(". [fallow-dead-code]: clean\n{raw}")
    );
    let (run, report) = run_report(
        "fallow",
        &["--engine", "fallow-dead-code", "--format", "json"],
        raw,
        "",
        0,
    );
    assert_eq!(run.code, Some(0));
    assert_eq!(run.stderr, "");
    assert_single_report(
        &report,
        "fallow-dead-code",
        "clean",
        "complete",
        result("clean", "complete", Some(0)),
        Vec::new(),
    );

    let stdout = "src/a.ts(1,2): error TS2322: Bad\n";
    let stderr = "tsc note\n";
    let (run, report) = run_report(
        "tsc",
        &["--engine", "tsc", "--format", "json"],
        stdout,
        stderr,
        2,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, stderr);
    assert_single_report(
        &report,
        "tsc",
        "findings",
        "complete",
        result("findings", "complete", Some(2)),
        vec![finding(
            "tsc",
            "error",
            Some("TS2322"),
            "Bad",
            location("src/a.ts", Some(1), Some(2), "utf16"),
            "source",
        )],
    );
}

#[test]
fn r2_eslint_and_vp_double_space_messages_and_null_parsing_rules() {
    let eslint_cases = [
        (
            "quoted-double-space",
            "  1:5  error  Expected '  ' before token  no-multi-spaces",
            "Expected '  ' before token",
            Some("no-multi-spaces"),
            1,
            5,
            "error",
        ),
        (
            "parsing-error-double-space",
            "  2:1  error  Parsing error: Unexpected  token",
            "Parsing error: Unexpected  token",
            None,
            2,
            1,
            "error",
        ),
        (
            "plugin-rule",
            "  3:4  warning  Unused value  @typescript-eslint/no-unused-vars",
            "Unused value",
            Some("@typescript-eslint/no-unused-vars"),
            3,
            4,
            "warning",
        ),
        (
            "padded-message",
            "  4:2  warning  Padded  message   @typescript-eslint/no-unused-vars",
            "Padded  message",
            Some("@typescript-eslint/no-unused-vars"),
            4,
            2,
            "warning",
        ),
    ];
    for (name, issue, message, rule, line, column, want_severity) in eslint_cases {
        let raw = format!("src/a.ts\n{issue}\n");
        let (run, report) = run_report(
            "eslint",
            &["--engine", "eslint", "--format", "json"],
            &raw,
            "",
            1,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(run.stderr, "", "{name}");
        assert_single_report(
            &report,
            "eslint",
            "findings",
            "complete",
            result("findings", "complete", Some(1)),
            vec![finding(
                "eslint",
                want_severity,
                rule,
                message,
                location("src/a.ts", Some(line), Some(column), "utf16"),
                "source",
            )],
        );
    }

    let raw = "  ⚠ Parsing error: Unexpected token\n   ╭─[src/a.ts:1:7]\n";
    let (run, report) = run_report(
        "vp",
        &["--engine", "vp-lint", "--format", "json"],
        raw,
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
        result("findings", "complete", Some(1)),
        vec![finding(
            "vp-lint",
            "warning",
            None,
            "Parsing error: Unexpected token",
            location("src/a.ts", Some(1), Some(7), "unknown"),
            "source",
        )],
    );
}

#[test]
fn r3_type_stderr_fallbacks_and_informational_control() {
    let stderr_no_input = "error TS18003: No inputs were found in config file 'tsconfig.json'.\n";
    let stderr_extra = "error TS18003: Extra stderr error.\n";
    let stderr_escape = "../outside.ts(1,1): error TS2322: Escaped on stderr.\n";
    let stdout_valid = "src/a.ts(1,2): error TS2322: Bad\n";
    let cases = [
        (
            "non-located-stderr",
            "",
            stderr_no_input,
            "unknown",
            vec![fallback_finding("tsc", stderr_no_input)],
        ),
        (
            "mixed-parsed-and-unlocated-stderr",
            stdout_valid,
            stderr_extra,
            "unknown",
            vec![
                fallback_finding("tsc", stderr_extra),
                finding(
                    "tsc",
                    "error",
                    Some("TS2322"),
                    "Bad",
                    location("src/a.ts", Some(1), Some(2), "utf16"),
                    "source",
                ),
            ],
        ),
        (
            "escaped-stderr",
            "",
            stderr_escape,
            "unknown",
            vec![fallback_finding("tsc", stderr_escape)],
        ),
    ];
    for (name, stdout, stderr, coverage, expected_findings) in cases {
        let (run, report) = run_report(
            "tsc",
            &["--engine", "tsc", "--format", "json"],
            stdout,
            stderr,
            2,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(run.stderr, stderr, "{name}");
        assert_single_report(
            &report,
            "tsc",
            "findings",
            coverage,
            result("findings", coverage, Some(2)),
            expected_findings,
        );
    }
}

#[test]
fn r4_fallow_outside_paths_and_bad_entries_are_fallbacks() {
    let valid_mix = "{\"kind\":\"health\",\"findings\":[{\"path\":\"src/a.ts\",\"line\":4,\"column\":5,\"effective_severity\":\"error\",\"name\":\"validFn\"},\"bad-entry\"]}\n";
    let cases = [
        (
            "dupes-outside-instance",
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"../outside.ts\",\"start_line\":1,\"start_col\":0}]}]}\n",
            vec![fallback_finding(
                "fallow-dupes",
                "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"../outside.ts\",\"start_line\":1,\"start_col\":0}]}]}\n",
            )],
        ),
        (
            "complexity-outside-path",
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":[{\"path\":\"../outside.ts\",\"line\":4,\"column\":5,\"effective_severity\":\"error\",\"name\":\"escaped\"}]}\n",
            vec![fallback_finding(
                "fallow-complexity",
                "{\"kind\":\"health\",\"findings\":[{\"path\":\"../outside.ts\",\"line\":4,\"column\":5,\"effective_severity\":\"error\",\"name\":\"escaped\"}]}\n",
            )],
        ),
        (
            "complexity-string-entry",
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":[\"bad-entry\"]}\n",
            vec![fallback_finding(
                "fallow-complexity",
                "{\"kind\":\"health\",\"findings\":[\"bad-entry\"]}\n",
            )],
        ),
        (
            "complexity-valid-plus-bad",
            "fallow-complexity",
            valid_mix,
            vec![
                fallback_finding("fallow-complexity", valid_mix),
                finding(
                    "fallow-complexity",
                    "error",
                    Some("complexity"),
                    "validFn",
                    location("src/a.ts", Some(4), Some(5), "unknown"),
                    "source"),
            ],
        ),
    ];
    for (name, engine, raw, expected_findings) in cases {
        let (run, report) = run_report(
            "fallow",
            &["--engine", engine, "--format", "json"],
            raw,
            "",
            0,
        );
        assert_eq!(run.code, Some(1), "{name}");
        assert_eq!(run.stderr, "", "{name}");
        assert_single_report(
            &report,
            engine,
            "findings",
            "unknown",
            result("findings", "unknown", Some(0)),
            expected_findings,
        );
    }
}

#[test]
fn r5_eslint_escaped_header_and_issue_are_both_conserved() {
    let raw = "../outside.ts\n  1:2  error  Escape boom  no-escape\n";
    let (run, report) = run_report(
        "eslint",
        &["--engine", "eslint", "--format", "json"],
        raw,
        "",
        1,
    );
    assert_eq!(run.code, Some(1));
    assert_eq!(run.stderr, "");
    assert_eq!(report["state"], json!("findings"));
    assert_eq!(report["coverage"], json!("unknown"));
    assert_eq!(
        report["results"],
        json!([result("findings", "unknown", Some(1))])
    );
    let conserved = fallback_lines(&report);
    for line in raw.lines() {
        assert!(
            conserved.contains(&line),
            "line {line:?} is not in any fallback.raw: {conserved:?}"
        );
    }
    let findings = report["findings"].as_array().unwrap();
    assert!(findings
        .iter()
        .all(|finding| !finding["fallback"].is_null()));
}

struct Expected {
    severity: &'static str,
    rule: Option<&'static str>,
    message: &'static str,
    file: &'static str,
    line: u64,
    column: u64,
}

// Every nonblank line of `raw` that is not in `unparsed` belongs to a structured
// finding or is recognized noise, so it must stay out of every fallback.raw.
struct Block {
    name: &'static str,
    raw: &'static str,
    structured: Vec<Expected>,
    unparsed: Vec<&'static str>,
    // Whether the block can take the stderr position of a tsc or tsrs pair.
    on_stderr: bool,
}

fn nonblank(raw: &str) -> impl Iterator<Item = &str> {
    raw.split_inclusive('\n')
        .map(|line| line.trim_end_matches('\n'))
        .filter(|line| !line.trim().is_empty())
}

fn parsed(name: &'static str, raw: &'static str, structured: Vec<Expected>) -> Block {
    Block {
        name,
        raw,
        structured,
        unparsed: Vec::new(),
        on_stderr: true,
    }
}

fn unparsed(name: &'static str, raw: &'static str) -> Block {
    Block {
        name,
        raw,
        structured: Vec::new(),
        unparsed: nonblank(raw).collect(),
        on_stderr: true,
    }
}

fn expected(
    severity: &'static str,
    rule: Option<&'static str>,
    message: &'static str,
    file: &'static str,
    line: u64,
    column: u64,
) -> Expected {
    Expected {
        severity,
        rule,
        message,
        file,
        line,
        column,
    }
}

fn type_blocks() -> Vec<Block> {
    let stdout_only = |block: Block| Block {
        on_stderr: false,
        ..block
    };
    vec![
        parsed(
            "plain",
            "src/plain.ts(1,2): error TS2322: Plain message\n",
            vec![expected("error", Some("TS2322"), "Plain message", "src/plain.ts", 1, 2)],
        ),
        parsed(
            "parentheses",
            "src/(auth)/paren.ts(10,5): error TS2339: Paren message\n",
            vec![expected("error", Some("TS2339"), "Paren message", "src/(auth)/paren.ts", 10, 5)],
        ),
        unparsed("escaping", "../escaping.ts(3,4): error TS2304: Escaping message\n"),
        unparsed("locationless", "error TS18003: Locationless message.\n"),
        stdout_only(unparsed("unknown", "mystery type line\r\n")),
        stdout_only(parsed(
            "continuation",
            "src/cont.ts(5,6): error TS2345: Continued message\n  Type 'A' is not assignable to type 'B'.\n",
            vec![expected("error", Some("TS2345"), "Continued message\n  Type 'A' is not assignable to type 'B'.", "src/cont.ts", 5, 6)],
        )),
        stdout_only(unparsed("summary", "\nFound 3 errors in 2 files.\n")),
    ]
}

fn eslint_blocks() -> Vec<Block> {
    vec![
        parsed(
            "one-issue",
            "src/one.ts\n  1:2  error  One boom  no-one\n\n",
            vec![expected("error", Some("no-one"), "One boom", "src/one.ts", 1, 2)],
        ),
        parsed(
            "two-issues",
            "src/two.ts\n  3:4  error  First of two  no-first\n  5:6  warning  Second of two  no-second\n\n",
            vec![
                expected("error", Some("no-first"), "First of two", "src/two.ts", 3, 4),
                expected("warning", Some("no-second"), "Second of two", "src/two.ts", 5, 6),
            ],
        ),
        parsed(
            "ansi-header",
            "\u{1b}[4msrc/ansi.ts\u{1b}[24m\n\u{1b}[2m  7:8\u{1b}[22m  error  Ansi boom  no-ansi\n\n",
            vec![expected("error", Some("no-ansi"), "Ansi boom", "src/ansi.ts", 7, 8)],
        ),
        unparsed("header-only", "src/empty.ts\n\n"),
        unparsed("escaping", "../escaping.ts\n  9:1  error  Escape boom  no-escape\n\n"),
        unparsed("unknown", "mystery eslint line\r\n\n"),
        parsed(
            "parsing-error",
            "src/broken.ts\n  4:1  error  Parsing error: Unexpected token x\n\n",
            vec![expected("error", None, "Parsing error: Unexpected token x", "src/broken.ts", 4, 1)],
        ),
        parsed(
            "summary-noise",
            "✖ 2 problems (1 error, 1 warning)\n  1 error and 0 warnings potentially fixable with the `--fix` option.\n\n",
            Vec::new(),
        ),
    ]
}

// Each graphical frame closes with a different length so that lines stay unique.
fn vp_blocks() -> Vec<Block> {
    vec![
        parsed(
            "compact",
            "src/compact.ts:1:2 warning Compact message (no-compact)\n",
            vec![expected("warning", Some("no-compact"), "Compact message", "src/compact.ts", 1, 2)],
        ),
        parsed(
            "graphical-cross",
            concat!(
                "  × eslint(no-cross): Cross message\n",
                "   ╭─[src/cross.ts:2:3]\n",
                " 2 │ const cross = 1;\n",
                "   ·       ──┬──\n",
                "   ╰────\n",
                "  help: Remove cross\n",
            ),
            vec![expected("error", Some("eslint(no-cross)"), "Cross message", "src/cross.ts", 2, 3)],
        ),
        parsed(
            "graphical-warn",
            "  ⚠ eslint(no-warn): Warn message\n   ╭─[src/warn.ts:4:5]\n 4 │ const warn = 1;\n   ╰─────\n",
            vec![expected("warning", Some("eslint(no-warn)"), "Warn message", "src/warn.ts", 4, 5)],
        ),
        parsed(
            "graphical-parsing-error",
            "  ⚠ Parsing error: Unexpected token p\n   ╭─[src/parse.ts:6:7]\n 6 │ const = 1;\n   ╰──────\n",
            vec![expected("warning", None, "Parsing error: Unexpected token p", "src/parse.ts", 6, 7)],
        ),
        unparsed(
            "escaping-frame",
            concat!(
                "  × eslint(no-escape): Escape message\n",
                "   ╭─[../escaping.ts:8:9]\n",
                " 8 │ const escape = 1;\n",
                "   ╰───────\n",
                "  help: Remove escape\n",
            ),
        ),
        unparsed("frameless-header", "  × eslint(no-frame): Frameless message\n"),
        unparsed("unknown", "mystery vp line\r\n"),
        parsed(
            "summary-noise",
            "Found 2 warnings and 1 error.\nFinished in 5ms on 3 files with 90 rules using 4 threads.\n",
            Vec::new(),
        ),
    ]
}

// Returns one description per broken property of a single run.
fn check_run(run: &Run, report: &Value, stderr: &str, blocks: &[&Block]) -> Vec<String> {
    let mut problems = Vec::new();
    if run.code != Some(1) {
        problems.push(format!("CLI exit {:?}", run.code));
    }
    if run.stderr != stderr {
        problems.push("stderr not forwarded exactly".to_string());
    }
    if report["state"] != json!("findings") {
        problems.push(format!("state {}", report["state"]));
    }
    let findings = report["findings"].as_array().expect("findings array");
    let mut actual: Vec<String> = findings
        .iter()
        .filter(|finding| finding["fallback"].is_null())
        .map(|finding| {
            let location = &finding["location"];
            json!([
                finding["severity"],
                finding["rule"],
                finding["message"],
                location["file"],
                location["line"],
                location["column"]
            ])
            .to_string()
        })
        .collect();
    for block in blocks {
        for wanted in &block.structured {
            let key = json!([
                wanted.severity,
                wanted.rule,
                wanted.message,
                wanted.file,
                wanted.line,
                wanted.column
            ])
            .to_string();
            match actual.iter().position(|found| *found == key) {
                Some(index) => {
                    actual.remove(index);
                }
                None => problems.push(format!("missing structured ({}) {key}", block.name)),
            }
        }
    }
    problems.extend(actual.iter().map(|key| format!("extra structured {key}")));
    let conserved = fallback_lines(report);
    for block in blocks {
        for line in nonblank(block.raw) {
            let wanted = block.unparsed.contains(&line);
            if wanted && !conserved.contains(&line) {
                problems.push(format!("lost line ({}) {line:?}", block.name));
            }
            if !wanted && conserved.contains(&line) {
                problems.push(format!(
                    "parsed or noise line in fallback ({}) {line:?}",
                    block.name
                ));
            }
        }
    }
    let unknown = blocks.iter().any(|block| !block.unparsed.is_empty());
    let structured = blocks.iter().any(|block| !block.structured.is_empty());
    let coverage = &report["coverage"];
    if unknown && *coverage != json!("unknown") {
        problems.push(format!("coverage {coverage}, expected unknown"));
    }
    if !unknown && structured && *coverage != json!("complete") {
        problems.push(format!("coverage {coverage}, expected complete"));
    }
    if findings.is_empty() && *coverage == json!("complete") {
        problems.push("empty findings with complete coverage".to_string());
    }
    problems
}

#[test]
fn conservation_holds_for_every_block_combination() {
    let engines = [
        ("tsc", "tsc", 1, true, type_blocks()),
        ("tsrs", "tsrs", 2, true, type_blocks()),
        ("eslint", "eslint", 1, false, eslint_blocks()),
        ("vp-lint", "vp", 1, false, vp_blocks()),
    ];
    let mut failures: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (engine, binary, engine_exit, splits_streams, blocks) in &engines {
        let mut lines: Vec<&str> = blocks
            .iter()
            .flat_map(|block| nonblank(block.raw))
            .collect();
        let total = lines.len();
        lines.sort_unstable();
        lines.dedup();
        assert_eq!(lines.len(), total, "{engine}: block lines must be unique");

        // No ordered pair is skipped: every block starts its own diagnostic, so
        // no concatenation changes what an earlier or later line means.
        let mut combinations: Vec<(Vec<&Block>, bool)> = Vec::new();
        for (first_index, first) in blocks.iter().enumerate() {
            for (second_index, second) in blocks.iter().enumerate() {
                if first_index == second_index {
                    continue;
                }
                combinations.push((vec![first, second], false));
                if *splits_streams && second.on_stderr {
                    combinations.push((vec![first, second], true));
                }
            }
        }
        combinations.push((blocks.iter().collect(), false));
        combinations.push((blocks.iter().rev().collect(), false));

        let target = Target::new(binary);
        let args = ["--engine", engine, "--format", "json"];
        for (selected, split) in combinations {
            let (stdout, stderr) = if split {
                (selected[0].raw.to_string(), selected[1].raw.to_string())
            } else {
                (
                    selected.iter().map(|block| block.raw).collect(),
                    String::new(),
                )
            };
            let run = target.execute(&args, &stdout, &stderr, *engine_exit);
            let report = parse_document(&run);
            let names: Vec<&str> = selected.iter().map(|block| block.name).collect();
            let streams = if split { "stdout|stderr" } else { "stdout" };
            let label = format!("[{} @{streams}]", names.join(" + "));
            for problem in check_run(&run, &report, &stderr, &selected) {
                failures
                    .entry(format!("{engine}: {problem}"))
                    .or_default()
                    .push(label.clone());
            }
        }
    }
    let listing: Vec<String> = failures
        .iter()
        .map(|(problem, combos)| format!("{problem} ({}): {}", combos.len(), combos.join(" ")))
        .collect();
    assert!(listing.is_empty(), "\n{}\n", listing.join("\n"));
}
