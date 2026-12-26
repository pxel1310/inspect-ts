#![cfg(unix)]

// Contract for `inspect --merge <REPORT>... [--format text|json]`, exercised
// only through the CLI. Text is the default format. No engine runs, inputs are
// never written, and a successful merge writes nothing to stderr.
// All reports must come from the same target: paths are target-relative and a
// report does not name its target, so this is not checked.
//
// Arguments: `--merge` takes every following argument up to the next one that
// starts with `-`. It excludes --target, --engine, --file, --range, --tool,
// --jar, and --language. Usage errors exit 2 with empty stdout and one line:
//   inspect: --merge requires at least one report file
//   inspect: --merge cannot be combined with <OPTION>
//   inspect: cannot read report '<PATH>': <OS error>
//   inspect: invalid report '<PATH>': <not valid UTF-8 | not valid JSON |
//                                      not an inspect report | unsupported version <N> |
//                                      contradictory results>
// A single-engine report and every input of a merged report must be consistent:
//   a. state and coverage equal their precedence over results; for a merged
//      document, over its inputs too.
//   b. results are not empty and match the scope: one per scope package, or one
//      package-null result when the scope names a file. A merged document has
//      at least one input.
//   c. every finding has a result with the same package whose state is neither
//      clean nor missing. For a merged document, check every result in inputs
//      through the evidence of the merged findings: each evidence engine needs
//      a non-clean, non-missing result of that package, and the finding's
//      package needs one too.
//   d. a result with state findings has a finding, or its coverage is not
//      complete. For a merged document, the evidence must match the input's
//      engine, package, and scope file, and its line must fall in the scope
//      range when the input has one; language findings always carry the selected
//      file and whole-file line (inspect/src/language.rs), so disjoint ranges
//      of one file stay apart. Otherwise a result's coverage must not be
//      complete.
//   e. every result is one of these combinations, from inspect/src/main.rs and
//      inspect/src/language.rs (state, coverage, error, engine_exit):
//        clean    | complete          | null | Some(0)
//        findings | complete, unknown | null | Some(any)
//        partial  | partial, unknown  | null | Some(any)
//        missing  | unknown           | text | null
//        failed   | unknown           | text | null, Some(any)
//      A failure at exit 0 gives failed with Some(0); a signal gives null.
//      Any other combination is contradictory results.
//   f. in a language report (typos, harper, languagetool), every finding with a
//      location names the scope file, and, when the scope has a range, its
//      line is inside that range. A finding in a result other than failed has a
//      location with a line; a failed result's fallback may have none. This
//      holds for single reports and for the evidence of merged documents.
//      Accepted merged output is accepted again and gives the same bytes.
//
//   inspect: reports '<A>' and '<B>' overlap for engine '<NAME>' on package '<P>'
//   inspect: reports '<A>' and '<B>' overlap for engine '<NAME>' on file '<F>'
// One engine is accepted in two inputs only when their scopes do not overlap.
// Scopes overlap when they share a package, or name the same file and either
// range is null or the inclusive ranges intersect. This holds for every input
// of a merged report. <A> and <B> are the two paths as given, in byte order,
// whatever the argument order; <P> is the first shared package in byte order.
//
// JSON: one newline-terminated document.
//   version: 1; kind: "merged" (absent from a single-engine report).
//   state, coverage: the existing precedence over every input.
//   inputs: one entry per engine report, sorted by engine and then scope, each
//     with engine, state, coverage, scope, and results exactly as read.
//   findings: each with engines (sorted), package, severity, rule, message,
//     location, classification, fallback, and evidence. evidence holds every
//     engine's finding exactly as read, related included, in engines order.
//     package, message, location, classification, and fallback are those of the
//     first evidence; severity is the highest (error, warning, info, unknown);
//     rule is the canonical rule.
// A merged document is valid input. Merging it alone gives the same bytes, and
// so does any order or grouping of the same reports.
//
// Findings of different engines merge when file, line, and canonical rule are
// equal, whatever their column or package. Canonical rule: `eslint(x)` is `x`
// and `typescript-eslint(x)` is `@typescript-eslint/x`.
// Decision: other `plugin(rule)` forms are left unchanged, because their ESLint
// names are not verified; they stay apart rather than merge wrongly.
// Two findings of one engine never merge, nor do findings without a location,
// line, or rule, nor fallbacks.
// Decision: when one engine has several findings for a key, another engine's
// finding pairs with the one in the same column; otherwise findings pair in
// ascending column order. Unpaired findings stay alone.
//
// Order: source, then test, then unlocated findings (classification unknown);
// within each by file, line, rule, column, and message, nulls first.
//
// Exit: 0 clean, 1 findings or partial, 3 missing, 4 failed, from the merged
// state. Unwritable output in either format is one stderr line starting with
// `inspect: cannot write report: ` and exit 4, also when stderr is unwritable.
//
// Input files: each report must be a regular file once symlinks are followed,
// and all report files of one run together are at most 64 MiB. A file that
// crosses the total exits 2 with `inspect: cannot read report '<PATH>': reports
// exceed 64 MiB in total`. A JSON output larger than 64 MiB is not written:
// `inspect: cannot write report: larger than 64 MiB`, exit 4. A finding may
// carry extra nested fields 122 arrays deep (the deepest accepted); 123 is not
// an inspect report.
// A FIFO, a device such as /dev/zero, or a symlink to one exits 2 with
// `inspect: cannot read report '<PATH>': not a regular file`. A report larger
// than 64 MiB exits 2 with `inspect: cannot read report '<PATH>': larger than
// 64 MiB`; a report of exactly 64 MiB passes the size check.
// Text removes terminal control characters from report text: ESC, BEL, CR,
// C1 controls such as U+009B, and bidirectional overrides such as U+202E never
// reach the terminal. ESC, BEL, CR, and C1 controls are removed with no
// replacement; U+202E is removed too. Tab stays and newlines still split lines.
// JSON keeps report text exactly. A finding with neither location nor package
// is titled `no location`.
//
// Stderr messages about report content follow the text rule: ESC sequences, C0
// controls except tab, C1 controls, DEL, LF, CR, and the bidirectional controls
// U+061C, U+200E, U+200F, U+202A to U+202E, and U+2066 to U+2069 are removed, so
// an overlap message stays on one line. Report paths as typed on the command
// line are kept.
//
// Text: sections in this order, empty ones omitted, then one total line.
//   Incomplete:            results that are not complete, or partial, missing,
//     <engine> [<package or file>]: <state>, coverage <coverage>[: <error>]
//   Source findings: / Test findings: / Unlocated findings:
//     <file[:line[:column]] or package <p>>: <severity> <rule or -> (<engines>)
//       <message lines, or the fallback's raw lines>
//       <engine>: <its message>      when it differs from the first one
//       also at <file:line:column>, ...   for related locations
//   Total: <n> findings (<e> error, <w> warning, <i> info, <u> unknown); state <state>, coverage <coverage>

mod support;

use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::os::unix::fs::symlink;
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;
use support::{
    finding, install_script, location, make_package, parse_document, run_cli, run_inspect,
    write_file, write_script, Run, Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${MERGE_OUT:-}\"\n\
printf '%s' \"${MERGE_ERR:-}\" >&2\n\
exit \"${MERGE_EXIT:-0}\"\n";

fn envs<'a>(stdout: &'a str, exit: &'a str) -> [(&'static str, &'a str); 3] {
    [
        ("MERGE_OUT", stdout),
        ("MERGE_ERR", ""),
        ("MERGE_EXIT", exit),
    ]
}

fn binary_of(engine: &str) -> &str {
    match engine {
        "vp-lint" => "vp",
        name if name.starts_with("fallow") => "fallow",
        name => name,
    }
}

/// A real single-engine report of one package.
fn report(engine: &str, output: &str, exit: i32) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_script(&target, "", binary_of(engine), FAKE_ENGINE);
    run_inspect(
        &target,
        &["--engine", engine, "--format", "json"],
        envs(output, &exit.to_string()),
    )
    .stdout
}

fn missing_report(engine: &str) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    run_inspect(
        &target,
        &["--engine", engine, "--format", "json"],
        envs("", "0"),
    )
    .stdout
}

/// A real `tsc` report of a workspace whose members each print one diagnostic.
fn workspace_report(members: &[&str]) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
    );
    for member in members {
        let package = format!("apps/{member}");
        make_package(&target.join(&package));
        install_script(&target, &package, "tsc", FAKE_ENGINE);
    }
    run_inspect(
        &target,
        &["--format", "json"],
        envs("src/a.ts(1,1): error TS2322: Bad\n", "2"),
    )
    .stdout
}

fn typos_report(file: &str, range: Option<&str>) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join(file), "A recieve here.\n".repeat(4));
    let tool = scratch.join("tools/typos");
    write_script(&tool, FAKE_ENGINE);
    let raw = "{\"byte_offset\":2,\"corrections\":[\"receive\"],\"line_num\":1,\"path\":\"-\",\"type\":\"typo\",\"typo\":\"recieve\"}\n";
    let mut args = vec![
        "--engine",
        "typos",
        "--file",
        file,
        "--tool",
        tool.to_str().unwrap(),
        "--format",
        "json",
    ];
    if let Some(range) = range {
        args.extend(["--range", range]);
    }
    run_inspect(&target, &args, envs(raw, "2")).stdout
}

/// A directory of report files named `0.json`, `1.json`, and so on.
struct Inputs {
    scratch: Scratch,
    names: Vec<String>,
}

impl Inputs {
    fn new(reports: &[Vec<u8>]) -> Self {
        let scratch = Scratch::new();
        let names: Vec<String> = (0..reports.len()).map(|i| format!("{i}.json")).collect();
        for (name, bytes) in names.iter().zip(reports) {
            write_file(&scratch.join(name), bytes);
        }
        Self { scratch, names }
    }

    fn run(&self, args: &[&str]) -> Run {
        run_cli(&self.scratch.join(""), args, Stdio::piped(), Stdio::piped())
    }

    fn merge_args<'a>(&'a self, format: &'a str) -> Vec<&'a str> {
        let mut args = vec!["--merge"];
        args.extend(self.names.iter().map(String::as_str));
        args.extend(["--format", format]);
        args
    }
}

/// Merges `reports` as JSON and checks the exit code and empty stderr.
fn merge(reports: &[Vec<u8>], exit: i32) -> (Vec<u8>, Value) {
    let inputs = Inputs::new(reports);
    let run = inputs.run(&inputs.merge_args("json"));
    assert_eq!((run.code, run.stderr.as_str()), (Some(exit), ""));
    let document = parse_document(&run);
    assert_eq!(document["version"], json!(1));
    assert_eq!(document["kind"], json!("merged"));
    (run.stdout, document)
}

/// The merged finding expected for `evidence`, listed in engine order.
fn group(severity: &str, rule: Option<&str>, evidence: &[Value]) -> Value {
    let first = &evidence[0];
    let engines: Vec<&Value> = evidence.iter().map(|item| &item["engine"]).collect();
    json!({
        "engines": engines,
        "package": first["package"],
        "severity": severity,
        "rule": rule,
        "message": first["message"],
        "location": first["location"],
        "classification": first["classification"],
        "fallback": first["fallback"],
        "evidence": evidence
    })
}

fn alone(rule: Option<&str>, evidence: Value) -> Value {
    let severity = evidence["severity"].as_str().unwrap().to_string();
    group(&severity, rule, &[evidence])
}

fn lint(
    engine: &str,
    severity: &str,
    rule: Option<&str>,
    message: &str,
    at: (&str, u64, u64),
) -> Value {
    let unit = if engine == "vp-lint" {
        "unknown"
    } else {
        "utf16"
    };
    let classification = if at.0.starts_with("tests/") {
        "test"
    } else {
        "source"
    };
    finding(
        engine,
        Some("."),
        severity,
        rule,
        message,
        location(at.0, Some(at.1), Some(at.2), unit),
        classification,
    )
}

fn input_entry(report: &[u8]) -> Value {
    let value: Value = serde_json::from_slice(report).unwrap();
    json!({
        "engine": value["engine"],
        "state": value["state"],
        "coverage": value["coverage"],
        "scope": value["scope"],
        "results": value["results"]
    })
}

#[test]
fn identical_type_findings_merge_into_one_with_both_engines() {
    let raw = "src/a.ts(1,2): error TS2322: Bad\n  detail\n";
    let (tsc, tsrs) = (report("tsc", raw, 2), report("tsrs", raw, 2));
    let expected_inputs = json!([input_entry(&tsc), input_entry(&tsrs)]);
    let (_, document) = merge(&[tsc, tsrs], 1);
    let evidence = ["tsc", "tsrs"].map(|engine| {
        lint(
            engine,
            "error",
            Some("TS2322"),
            "Bad\n  detail",
            ("src/a.ts", 1, 2),
        )
    });
    assert_eq!(
        document,
        json!({
            "version": 1,
            "kind": "merged",
            "state": "findings",
            "coverage": "complete",
            "inputs": expected_inputs,
            "findings": [group("error", Some("TS2322"), &evidence)]
        })
    );
}

#[test]
fn oxlint_rule_forms_merge_with_eslint_names() {
    let eslint = report(
        "eslint",
        "src/a.ts\n  1:7  warning  Unused x  no-unused-vars\n  2:3  warning  No any  @typescript-eslint/no-explicit-any\n  3:1  warning  Missing key  react/jsx-key\n",
        1,
    );
    let vp = report(
        "vp-lint",
        "src/a.ts:1:1 warning Unused x (eslint(no-unused-vars))\nsrc/a.ts:2:9 warning No any (typescript-eslint(no-explicit-any))\nsrc/a.ts:3:1 warning Missing key (react(jsx-key))\n",
        1,
    );
    let (_, document) = merge(&[eslint, vp], 1);
    let es = |rule, message, line, column| {
        lint(
            "eslint",
            "warning",
            Some(rule),
            message,
            ("src/a.ts", line, column),
        )
    };
    let ox = |rule, message, line, column| {
        lint(
            "vp-lint",
            "warning",
            Some(rule),
            message,
            ("src/a.ts", line, column),
        )
    };
    let any = "@typescript-eslint/no-explicit-any";
    assert_eq!(
        document["findings"],
        json!([
            group(
                "warning",
                Some("no-unused-vars"),
                &[
                    es("no-unused-vars", "Unused x", 1, 7),
                    ox("eslint(no-unused-vars)", "Unused x", 1, 1)
                ]
            ),
            group(
                "warning",
                Some(any),
                &[
                    es(any, "No any", 2, 3),
                    ox("typescript-eslint(no-explicit-any)", "No any", 2, 9)
                ]
            ),
            alone(
                Some("react(jsx-key)"),
                ox("react(jsx-key)", "Missing key", 3, 1)
            ),
            alone(
                Some("react/jsx-key"),
                es("react/jsx-key", "Missing key", 3, 1)
            ),
        ])
    );
}

#[test]
fn a_merged_finding_has_the_highest_severity_and_keeps_each_one() {
    for (first, second) in [("error", "warning"), ("warning", "error")] {
        let eslint = report(
            "eslint",
            &format!("src/a.ts\n  1:1  {first}  From eslint  rule-a\n"),
            1,
        );
        let vp = report(
            "vp-lint",
            &format!("src/a.ts:1:1 {second} From vp (rule-a)\n"),
            1,
        );
        let (_, document) = merge(&[eslint, vp], 1);
        let at = ("src/a.ts", 1, 1);
        assert_eq!(
            document["findings"],
            json!([group(
                "error",
                Some("rule-a"),
                &[
                    lint("eslint", first, Some("rule-a"), "From eslint", at),
                    lint("vp-lint", second, Some("rule-a"), "From vp", at),
                ]
            )]),
            "{first} then {second}"
        );
    }
}

#[test]
fn different_rules_lines_or_files_stay_apart() {
    let eslint = report("eslint", "src/a.ts\n  1:1  error  Same  rule-a\n", 1);
    let vp = report(
        "vp-lint",
        "src/a.ts:1:1 error Same (rule-b)\nsrc/a.ts:2:1 error Same (rule-a)\nsrc/b.ts:1:1 error Same (rule-a)\n",
        1,
    );
    let (_, document) = merge(&[eslint, vp], 1);
    let item = |engine, rule, file, line| {
        alone(
            Some(rule),
            lint(engine, "error", Some(rule), "Same", (file, line, 1)),
        )
    };
    assert_eq!(
        document["findings"],
        json!([
            item("eslint", "rule-a", "src/a.ts", 1),
            item("vp-lint", "rule-b", "src/a.ts", 1),
            item("vp-lint", "rule-a", "src/a.ts", 2),
            item("vp-lint", "rule-a", "src/b.ts", 1),
        ])
    );
}

#[test]
fn findings_of_one_engine_stay_apart_and_pair_by_column_then_order() {
    let eslint = report(
        "eslint",
        "src/a.ts\n  1:3  error  Left  rule-a\n  1:10  error  Right  rule-a\n",
        1,
    );
    let es = |message, column| {
        lint(
            "eslint",
            "error",
            Some("rule-a"),
            message,
            ("src/a.ts", 1, column),
        )
    };
    for (column, pairs_with_right) in [(10, true), (7, false)] {
        let vp = report(
            "vp-lint",
            &format!("src/a.ts:1:{column} error Other (rule-a)\n"),
            1,
        );
        let (_, document) = merge(&[eslint.clone(), vp], 1);
        let other = lint(
            "vp-lint",
            "error",
            Some("rule-a"),
            "Other",
            ("src/a.ts", 1, column),
        );
        let rule = Some("rule-a");
        let expected = if pairs_with_right {
            json!([
                alone(rule, es("Left", 3)),
                group("error", rule, &[es("Right", 10), other]),
            ])
        } else {
            json!([
                group("error", rule, &[es("Left", 3), other]),
                alone(rule, es("Right", 10)),
            ])
        };
        assert_eq!(document["findings"], expected, "vp column {column}");
    }
}

#[test]
fn findings_without_line_rule_or_location_and_fallbacks_never_merge() {
    // Without a line: two engines give the same file and rule.
    let dead = report(
        "fallow-dead-code",
        "{\"kind\":\"dead-code\",\"total_issues\":1,\"unused_files\":[{\"path\":\"src/a.ts\",\"rule\":\"same\"}]}\n",
        1,
    );
    let complexity = report(
        "fallow-complexity",
        "{\"kind\":\"health\",\"findings\":[{\"path\":\"src/a.ts\",\"rule\":\"same\"}]}\n",
        1,
    );
    // Without a rule: the same parsing error at the same place.
    let eslint = report(
        "eslint",
        "src/b.ts\n  4:1  error  Parsing error: Unexpected token\n",
        1,
    );
    let vp = report(
        "vp-lint",
        "  × Parsing error: Unexpected token\n   ╭─[src/b.ts:4:1]\n",
        1,
    );
    // Without a location: identical fallbacks.
    let raw = "error TS18003: No inputs were found.\n";
    let (tsc, tsrs) = (report("tsc", raw, 2), report("tsrs", raw, 2));
    let (_, document) = merge(&[dead, complexity, eslint, vp, tsc, tsrs], 1);
    let found = document["findings"].as_array().unwrap();
    let summary: Vec<(&Value, &Value)> = found
        .iter()
        .map(|item| (&item["engines"], &item["location"]["file"]))
        .collect();
    let (a, b, none) = (json!("src/a.ts"), json!("src/b.ts"), Value::Null);
    let names = [
        json!(["fallow-complexity"]),
        json!(["fallow-dead-code"]),
        json!(["eslint"]),
        json!(["vp-lint"]),
        json!(["tsc"]),
        json!(["tsrs"]),
    ];
    assert_eq!(
        summary,
        [
            (&names[0], &a),
            (&names[1], &a),
            (&names[2], &b),
            (&names[3], &b),
            (&names[4], &none),
            (&names[5], &none),
        ]
    );
    assert_eq!(document["coverage"], json!("unknown"));
    assert_eq!(found[4]["fallback"]["raw"], json!(raw));
}

#[test]
fn reports_of_one_engine_with_disjoint_package_scopes_are_merged() {
    let (a, b) = (workspace_report(&["a"]), workspace_report(&["b"]));
    let item = |member: &str| {
        let package = format!("apps/{member}");
        alone(
            Some("TS2322"),
            finding(
                "tsc",
                Some(&package),
                "error",
                Some("TS2322"),
                "Bad",
                location(&format!("{package}/src/a.ts"), Some(1), Some(1), "utf16"),
                "source",
            ),
        )
    };
    let expected_inputs = json!([input_entry(&a), input_entry(&b)]);
    let (bytes, document) = merge(&[b, a], 1);
    assert_eq!(document["inputs"], expected_inputs);
    assert_eq!(document["findings"], json!([item("a"), item("b")]));

    let (_, document) = merge(&[workspace_report(&["c", "d"]), bytes], 1);
    assert_eq!(
        document["findings"],
        json!([item("a"), item("b"), item("c"), item("d")])
    );
}

#[test]
fn reports_of_one_language_engine_on_different_files_are_merged() {
    let (a, b) = (
        typos_report("docs/a.md", None),
        typos_report("docs/b.md", None),
    );
    let expected_inputs = json!([input_entry(&a), input_entry(&b)]);
    let item = |file| {
        alone(
            Some("typo"),
            finding(
                "typos",
                None,
                "warning",
                Some("typo"),
                "recieve",
                location(file, Some(1), Some(3), "byte"),
                "source",
            ),
        )
    };
    let (_, document) = merge(&[b, a], 1);
    assert_eq!(document["inputs"], expected_inputs);
    assert_eq!(
        document["findings"],
        json!([item("docs/a.md"), item("docs/b.md")])
    );
}

#[test]
fn reports_of_one_engine_on_disjoint_ranges_of_one_file_are_merged() {
    let first = typos_report("docs/a.md", Some("1:2"));
    let second = typos_report("docs/a.md", Some("3:4"));
    let expected_inputs = json!([input_entry(&first), input_entry(&second)]);
    let (_, document) = merge(&[second, first], 1);
    assert_eq!(document["inputs"], expected_inputs);
    let lines: Vec<&Value> = document["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["location"]["line"])
        .collect();
    assert_eq!(json!(lines), json!([1, 3]));
}

#[test]
fn state_coverage_errors_and_exit_follow_the_worst_input() {
    let steps = [
        (report("tsc", "", 0), "clean", "complete", 0),
        (
            report("vp-lint", "src/a.ts:1:1 warning W (rule-a)\n", 1),
            "findings",
            "complete",
            1,
        ),
        (
            report(
                "fallow-dupes",
                "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n",
                0,
            ),
            "partial",
            "partial",
            1,
        ),
        (missing_report("tsrs"), "missing", "unknown", 3),
        (report("eslint", "crash\n", 2), "failed", "unknown", 4),
    ];
    let mut reports = Vec::new();
    for (input, state, coverage, exit) in steps {
        reports.push(input);
        let (_, document) = merge(&reports, exit);
        assert_eq!(
            (&document["state"], &document["coverage"]),
            (&json!(state), &json!(coverage))
        );
        let mut entries: Vec<Value> = reports.iter().map(|r| input_entry(r)).collect();
        entries.sort_by_key(|entry| entry["engine"].as_str().unwrap().to_string());
        assert_eq!(document["inputs"], json!(entries), "{state}");
    }
    // Each state alone keeps its own exit code.
    for (index, exit) in [(2, 1), (3, 3), (4, 4)] {
        merge(&reports[index..=index], exit);
    }
}

#[test]
fn any_order_grouping_or_remerge_gives_the_same_bytes() {
    let eslint = report(
        "eslint",
        "src/a.ts\n  1:3  error  Left  rule-a\n  1:10  error  Right  rule-a\n",
        1,
    );
    let vp = report("vp-lint", "src/a.ts:1:10 warning Other (rule-a)\n", 1);
    let dupes = report(
        "fallow-dupes",
        "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"src/c.ts\",\"start_line\":4,\"start_col\":1},{\"file\":\"src/d.ts\",\"start_line\":9,\"start_col\":1}]}]}\n",
        0,
    );
    let tsc = report("tsc", "error TS18003: No inputs were found.\n", 2);
    let all = [eslint.clone(), vp.clone(), dupes.clone(), tsc.clone()];
    let (bytes, _) = merge(&all, 1);
    let reordered = [tsc.clone(), dupes.clone(), vp.clone(), eslint.clone()];
    assert_eq!(merge(&reordered, 1).0, bytes, "reversed");
    assert_eq!(merge(std::slice::from_ref(&bytes), 1).0, bytes, "remerged");
    let (partial, _) = merge(&[vp, tsc], 1);
    assert_eq!(merge(&[partial, dupes, eslint], 1).0, bytes, "grouped");
}

#[test]
fn source_findings_come_before_test_and_unlocated_ones() {
    let eslint = report(
        "eslint",
        "tests/a.ts\n  1:1  error  T  rule-a\n\nsrc/z.ts\n  9:1  error  Z  rule-a\n  2:1  error  Y  rule-b\n  2:1  error  X  rule-a\n",
        1,
    );
    let tsc = report("tsc", "error TS18003: No inputs were found.\n", 2);
    let (_, document) = merge(&[eslint, tsc], 1);
    let order: Vec<Value> = document["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| json!([item["classification"], item["message"]]))
        .collect();
    assert_eq!(
        json!(order),
        json!([
            ["source", "X"],
            ["source", "Y"],
            ["source", "Z"],
            ["test", "T"],
            ["unknown", "unparsed engine output"],
        ])
    );
}

#[test]
fn text_lists_incomplete_engines_then_source_test_and_unlocated_findings() {
    let eslint = report(
        "eslint",
        "tests/a.test.ts\n  3:1  warning  Unexpected console statement.  no-console\n\nsrc/a.ts\n  1:7  error  'x' is defined but never used.  no-unused-vars\n",
        1,
    );
    let vp = report(
        "vp-lint",
        "src/a.ts:1:7 warning x is declared but never used (eslint(no-unused-vars))\n",
        1,
    );
    let tsc = report(
        "tsc",
        "error TS18003: No inputs were found.\nsrc/b.ts(2,3): error TS2322: Type 'A' is not assignable to type 'B'.\n  Types of property 'x' are incompatible.\n",
        2,
    );
    let dupes = report(
        "fallow-dupes",
        "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"src/c.ts\",\"start_line\":4,\"start_col\":1},{\"file\":\"src/d.ts\",\"start_line\":9,\"start_col\":1}]}]}\n",
        0,
    );
    let inputs = Inputs::new(&[eslint, vp, tsc, dupes, missing_report("tsrs")]);
    let expected = "\
Incomplete:
  tsc [.]: findings, coverage unknown
  tsrs [.]: missing, coverage unknown: missing local engine 'tsrs' under target root
Source findings:
  src/a.ts:1:7: error no-unused-vars (eslint, vp-lint)
    'x' is defined but never used.
    vp-lint: x is declared but never used
  src/b.ts:2:3: error TS2322 (tsc)
    Type 'A' is not assignable to type 'B'.
      Types of property 'x' are incompatible.
  src/c.ts:4:1: warning duplicate-code (fallow-dupes)
    duplicate code
    also at src/d.ts:9:1
Test findings:
  tests/a.test.ts:3:1: warning no-console (eslint)
    Unexpected console statement.
Unlocated findings:
  package .: unknown - (tsc)
    error TS18003: No inputs were found.
Total: 5 findings (2 error, 2 warning, 0 info, 1 unknown); state missing, coverage unknown
";
    let mut default_format = inputs.merge_args("text");
    default_format.truncate(default_format.len() - 2);
    for args in [inputs.merge_args("text"), default_format] {
        let run = inputs.run(&args);
        assert_eq!((run.code, run.stderr.as_str()), (Some(3), ""), "{args:?}");
        assert_eq!(String::from_utf8(run.stdout).unwrap(), expected, "{args:?}");
    }
}

#[test]
fn text_of_a_clean_merge_is_the_total_line() {
    let inputs = Inputs::new(&[report("tsc", "", 0)]);
    let run = inputs.run(&inputs.merge_args("text"));
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        "Total: 0 findings (0 error, 0 warning, 0 info, 0 unknown); state clean, coverage complete\n"
    );
}

fn assert_usage_errors(inputs: &Inputs, cases: &[(Vec<&str>, String)]) {
    let mut mismatches = Vec::new();
    for (args, message) in cases {
        let run = inputs.run(args);
        let expected = format!("inspect: {message}\n");
        if run.code != Some(2) || !run.stdout.is_empty() || run.stderr != expected {
            mismatches.push(format!(
                "{args:?}: exit {:?}, stdout {:?}, stderr {:?}",
                run.code,
                String::from_utf8_lossy(&run.stdout),
                run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn merge_without_a_report_or_with_engine_options_is_a_usage_error() {
    let inputs = Inputs::new(&[report("tsc", "", 0)]);
    let missing = "--merge requires at least one report file".to_string();
    let mut cases = vec![
        (vec!["--merge"], missing.clone()),
        (vec!["--merge", "--format", "json"], missing.clone()),
        (vec!["--format", "json", "--merge"], missing),
    ];
    for (option, value) in [
        ("--target", "."),
        ("--engine", "tsc"),
        ("--file", "a.md"),
        ("--range", "1:2"),
        ("--tool", "/bin/true"),
        ("--jar", "/bin/true"),
        ("--language", "es"),
    ] {
        let message = format!("--merge cannot be combined with {option}");
        cases.push((vec!["--merge", "0.json", option, value], message.clone()));
        cases.push((vec![option, value, "--merge", "0.json"], message));
    }
    assert_usage_errors(&inputs, &cases);
}

#[test]
fn unreadable_or_invalid_reports_are_usage_errors_naming_the_file() {
    let valid = report("tsc", "", 0);
    let inputs = Inputs::new(std::slice::from_ref(&valid));
    let text = String::from_utf8(valid.clone()).unwrap();
    let files: [(&str, Vec<u8>, &str); 7] = [
        ("utf8.json", vec![0xff, 0xfe, b'\n'], "not valid UTF-8"),
        ("text.json", b"not json\n".to_vec(), "not valid JSON"),
        (
            "cut.json",
            valid[..valid.len() / 2].to_vec(),
            "not valid JSON",
        ),
        ("array.json", b"[]\n".to_vec(), "not an inspect report"),
        (
            "other.json",
            b"{\"name\":\"x\"}\n".to_vec(),
            "not an inspect report",
        ),
        (
            "bare.json",
            b"{\"version\":1,\"engine\":\"tsc\"}\n".to_vec(),
            "not an inspect report",
        ),
        (
            "v2.json",
            text.replace("\"version\":1", "\"version\":2").into_bytes(),
            "unsupported version 2",
        ),
    ];
    for (name, bytes, _) in &files {
        write_file(&inputs.scratch.join(name), bytes);
    }
    std::fs::create_dir(inputs.scratch.join("dir.json")).unwrap();
    let mut cases: Vec<(Vec<&str>, String)> = files
        .iter()
        .map(|(name, _, reason)| {
            (
                vec!["--merge", "0.json", name],
                format!("invalid report '{name}': {reason}"),
            )
        })
        .collect();
    cases.push((
        vec!["--merge", "0.json", "absent.json"],
        "cannot read report 'absent.json': No such file or directory (os error 2)".to_string(),
    ));
    cases.push((
        vec!["--merge", "0.json", "dir.json", "--format", "json"],
        "cannot read report 'dir.json': Is a directory (os error 21)".to_string(),
    ));
    assert_usage_errors(&inputs, &cases);
}

/// Both argument orders of `a` and `b` must give the same message.
fn overlap(a: &'static str, b: &'static str, on: &str) -> [(Vec<&'static str>, String); 2] {
    let (first, second) = if a <= b { (a, b) } else { (b, a) };
    let message = format!("reports '{first}' and '{second}' overlap {on}");
    [
        (vec!["--merge", a, b], message.clone()),
        (vec!["--merge", b, a, "--format", "json"], message),
    ]
}

#[test]
fn one_engine_on_a_shared_package_is_a_usage_error() {
    let inputs = Inputs::new(&[
        workspace_report(&["a", "b"]),
        workspace_report(&["b", "c"]),
        workspace_report(&["a", "b", "c"]),
        report("tsc", "", 0),
        report("tsc", "src/a.ts(1,1): error TS2322: Bad\n", 2),
    ]);
    let on = |package: &str| format!("for engine 'tsc' on package '{package}'");
    let cases = [
        overlap("0.json", "1.json", &on("apps/b")),
        overlap("2.json", "1.json", &on("apps/b")),
        overlap("0.json", "2.json", &on("apps/a")),
        overlap("3.json", "4.json", &on(".")),
        overlap("3.json", "3.json", &on(".")),
    ];
    assert_usage_errors(&inputs, &cases.concat());
}

#[test]
fn one_engine_on_intersecting_ranges_of_one_file_is_a_usage_error() {
    let inputs = Inputs::new(&[
        typos_report("docs/a.md", None),
        typos_report("docs/a.md", Some("1:2")),
        typos_report("docs/a.md", Some("2:3")),
        typos_report("docs/a.md", Some("1:4")),
    ]);
    let on = "for engine 'typos' on file 'docs/a.md'";
    let cases = [
        overlap("1.json", "2.json", on),
        overlap("3.json", "2.json", on),
        overlap("0.json", "1.json", on),
        overlap("0.json", "0.json", on),
    ];
    assert_usage_errors(&inputs, &cases.concat());
}

#[test]
fn an_input_of_a_merged_report_overlaps_a_separate_report() {
    let inputs = Inputs::new(&[
        workspace_report(&["a"]),
        workspace_report(&["b"]),
        workspace_report(&["b", "c"]),
    ]);
    let merged = inputs.run(&["--merge", "0.json", "1.json", "--format", "json"]);
    write_file(&inputs.scratch.join("merged.json"), &merged.stdout);
    let cases = overlap(
        "merged.json",
        "2.json",
        "for engine 'tsc' on package 'apps/b'",
    );
    assert_usage_errors(&inputs, &cases);
}

fn full() -> Stdio {
    File::options()
        .write(true)
        .open("/dev/full")
        .unwrap()
        .into()
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_merge_output_is_one_stderr_line_and_exit_4() {
    let inputs = Inputs::new(&[report("tsc", "", 0)]);
    for format in ["json", "text"] {
        let run = run_cli(
            &inputs.scratch.join(""),
            &inputs.merge_args(format),
            full(),
            Stdio::piped(),
        );
        assert_eq!(run.code, Some(4), "{format}: {:?}", run.stderr);
        assert!(
            run.stderr.starts_with("inspect: cannot write report: ")
                && run.stderr.ends_with('\n')
                && run.stderr.matches('\n').count() == 1,
            "{format}: {:?}",
            run.stderr
        );
    }
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_merge_output_and_stderr_still_exit_4() {
    let inputs = Inputs::new(&[report("tsc", "", 0)]);
    let run = run_cli(
        &inputs.scratch.join(""),
        &inputs.merge_args("json"),
        full(),
        full(),
    );
    assert_eq!(run.code, Some(4));
}

#[cfg(target_os = "linux")]
#[test]
fn unwritable_engine_report_and_stderr_still_exit_4() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    make_package(&target);
    install_script(&target, "", "tsc", FAKE_ENGINE);
    let args = ["--target", "target", "--format", "json"];
    let run = run_cli(&scratch.join(""), &args, full(), full());
    assert_eq!(run.code, Some(4));
}

/// Runs a merge while `release` can unblock a blocked reader; a blocked run
/// fails the test after ten seconds instead of hanging it.
fn bounded(dir: &std::path::Path, args: &[&str], release: impl FnOnce() + Send + 'static) -> Run {
    let (sender, receiver) = mpsc::channel();
    let owned: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    let path = dir.to_path_buf();
    std::thread::spawn(move || {
        let refs: Vec<&str> = owned.iter().map(String::as_str).collect();
        let run = run_cli(&path, &refs, Stdio::piped(), Stdio::piped());
        let _ = sender.send(run);
    });
    match receiver.recv_timeout(Duration::from_secs(10)) {
        Ok(run) => run,
        Err(_) => {
            std::thread::spawn(release);
            panic!("merge did not finish within ten seconds");
        }
    }
}

#[test]
fn reports_must_be_regular_files_after_following_symlinks() {
    let scratch = Scratch::new();
    let dir = scratch.join("work");
    let inputs_dir = scratch.join("inputs");
    let valid = report("tsc", "", 0);
    write_file(&dir.join("real.json"), &valid);
    std::fs::create_dir_all(&inputs_dir).unwrap();
    symlink("../work/real.json", inputs_dir.join("link.json")).unwrap();
    symlink("/dev/zero", inputs_dir.join("zero.json")).unwrap();
    let fifo = inputs_dir.join("fifo.json");
    let status = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .unwrap();
    assert!(status.success(), "cannot create a FIFO");
    let mut mismatches = Vec::new();
    for name in ["../inputs/fifo.json", "../inputs/zero.json", "/dev/zero"] {
        let args = ["--merge", "real.json", name, "--format", "json"];
        let unblock = fifo.clone();
        let run = bounded(&dir, &args, move || {
            if let Ok(mut writer) = OpenOptions::new().write(true).open(&unblock) {
                use std::io::Write;
                let _ = writer.write_all(b"{}");
            }
        });
        let message = format!("inspect: cannot read report '{name}': not a regular file\n");
        if run.code != Some(2) || !run.stdout.is_empty() || run.stderr != message {
            mismatches.push(format!(
                "{name}: exit {:?}, stdout {:?}, stderr {:?}",
                run.code,
                String::from_utf8_lossy(&run.stdout),
                run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));

    let args = ["--merge", "../inputs/link.json", "--format", "json"];
    let run = run_cli(&dir, &args, Stdio::piped(), Stdio::piped());
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(parse_document(&run)["state"], json!("clean"));
}

#[cfg(target_os = "linux")]
#[test]
fn reports_are_limited_to_64_mib() {
    const MIB: u64 = 1024 * 1024;
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let over = File::create(dir.join("over.json")).unwrap();
    over.set_len(64 * MIB + 1).unwrap();
    let run = run_cli(
        &dir,
        &["--merge", "over.json", "--format", "json"],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!(
        (
            run.code,
            String::from_utf8(run.stdout).unwrap(),
            run.stderr.as_str()
        ),
        (
            Some(2),
            String::new(),
            "inspect: cannot read report 'over.json': larger than 64 MiB\n"
        )
    );

    let mut exact = report("tsc", "", 0);
    exact.resize(64 * MIB as usize, b' ');
    write_file(&dir.join("exact.json"), &exact);
    let run = run_cli(
        &dir,
        &["--merge", "exact.json", "--format", "json"],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(parse_document(&run)["state"], json!("clean"));
}

#[test]
fn text_strips_terminal_controls_and_json_keeps_them() {
    let escape = "\u{1b}[31m";
    let bidi = "\u{202e}";
    let rule = format!("rule{escape}{bidi}");
    let message = format!("Line1{escape}Red\nLine2\u{07}Bell\u{9b}C1\rCR{bidi}");
    let file = format!("src/a{bidi}b.ts");
    let vp = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let mut value: Value = serde_json::from_slice(&vp).unwrap();
    value["findings"][0]["message"] = json!(message);
    value["findings"][0]["rule"] = json!(rule);
    value["findings"][0]["location"]["file"] = json!(file);
    let modified = format!("{value}\n").into_bytes();

    let missing = missing_report("tsrs");
    let mut value: Value = serde_json::from_slice(&missing).unwrap();
    let package = format!("pkg{bidi}{escape}");
    let error = format!("bad{escape}\u{07}err{bidi}");
    value["scope"]["packages"] = json!([package]);
    value["results"][0]["package"] = json!(package);
    value["results"][0]["error"] = json!(error);
    let broken = format!("{value}\n").into_bytes();
    let inputs = Inputs::new(&[modified, broken]);
    let merged = inputs.run(&inputs.merge_args("json"));
    assert_eq!((merged.code, merged.stderr.as_str()), (Some(3), ""));
    let document = parse_document(&merged);
    assert_eq!(document["findings"][0]["message"], json!(message));
    assert_eq!(document["findings"][0]["rule"], json!(rule));
    assert_eq!(document["findings"][0]["location"]["file"], json!(file));
    assert_eq!(
        document["inputs"][0]["results"][0]["package"],
        json!(package)
    );
    assert_eq!(document["inputs"][0]["results"][0]["error"], json!(error));

    let text = inputs.run(&inputs.merge_args("text"));
    assert_eq!((text.code, text.stderr.as_str()), (Some(3), ""));
    let expected = "\
Incomplete:
  tsrs [pkg]: missing, coverage unknown: baderr
Source findings:
  src/ab.ts:1:1: warning rule (vp-lint)
    Line1Red
    Line2BellC1CR
Total: 1 findings (0 error, 1 warning, 0 info, 0 unknown); state missing, coverage unknown
";
    let rendered = String::from_utf8(text.stdout).unwrap();
    assert_eq!(rendered, expected);
    for forbidden in ['\u{1b}', '\u{07}', '\r', '\u{9b}', '\u{202e}'] {
        assert!(
            !rendered.contains(forbidden),
            "{forbidden:?} in {rendered:?}"
        );
    }
}

#[test]
fn a_finding_without_location_or_package_is_titled_no_location() {
    let vp = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let mut value: Value = serde_json::from_slice(&vp).unwrap();
    value["scope"] = json!({"packages": [], "file": "src/a.ts", "range": null});
    value["results"][0]["package"] = Value::Null;
    value["findings"][0]["package"] = Value::Null;
    value["findings"][0]["location"] = Value::Null;
    value["findings"][0]["classification"] = json!("unknown");
    let inputs = Inputs::new(&[format!("{value}\n").into_bytes()]);
    let run = inputs.run(&inputs.merge_args("text"));
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        "\
Unlocated findings:
  no location: warning rule-a (vp-lint)
    Msg
Total: 1 findings (0 error, 1 warning, 0 info, 0 unknown); state findings, coverage complete
"
    );
}

/// A report with its engine scope and unit package replaced.
fn report_with_package(package: &str) -> Vec<u8> {
    let base = workspace_report(&["a"]);
    let mut value: Value = serde_json::from_slice(&base).unwrap();
    value["scope"]["packages"] = json!([package]);
    for result in value["results"].as_array_mut().unwrap() {
        result["package"] = json!(package);
    }
    for finding in value["findings"].as_array_mut().unwrap() {
        finding["package"] = json!(package);
    }
    format!("{value}\n").into_bytes()
}

/// A typos report of the whole `file`, with its scope and location replaced.
fn report_with_file(file: &str) -> Vec<u8> {
    let base = typos_report("docs/a.md", None);
    let mut value: Value = serde_json::from_slice(&base).unwrap();
    value["scope"]["file"] = json!(file);
    for finding in value["findings"].as_array_mut().unwrap() {
        finding["location"]["file"] = json!(file);
    }
    format!("{value}\n").into_bytes()
}

#[test]
fn overlap_on_a_package_strips_report_controls_and_stays_one_line() {
    let package = "apps/a\u{202e}\u{07}\n\u{1b}[31m\u{9b}\u{7f}\t\u{200e}\u{2066}b";
    let inputs = Inputs::new(&[report_with_package(package), report_with_package(package)]);
    for args in [
        vec!["--merge", "0.json", "1.json"],
        vec!["--merge", "1.json", "0.json", "--format", "json"],
    ] {
        let run = inputs.run(&args);
        assert_eq!(
            (
                run.code,
                String::from_utf8(run.stdout).unwrap(),
                run.stderr.as_str()
            ),
            (
                Some(2),
                String::new(),
                "inspect: reports '0.json' and '1.json' overlap for engine 'tsc' on package 'apps/a\tb'\n"
            ),
            "{args:?}"
        );
    }
}

#[test]
fn overlap_on_a_file_strips_report_controls_and_stays_one_line() {
    let file = "docs/a\u{202e}\u{07}\n\r\u{1b}[2m\u{9b}\u{7f}\u{061c}\u{202c}\u{2069}b.md";
    let inputs = Inputs::new(&[report_with_file(file), report_with_file(file)]);
    let run = inputs.run(&["--merge", "1.json", "0.json"]);
    assert_eq!(
        (
            run.code,
            String::from_utf8(run.stdout).unwrap(),
            run.stderr.as_str()
        ),
        (
            Some(2),
            String::new(),
            "inspect: reports '0.json' and '1.json' overlap for engine 'typos' on file 'docs/ab.md'\n"
        )
    );
}

#[test]
fn text_removes_every_bidirectional_control_and_del() {
    let message = "A\u{061c}\u{200e}\u{200f}\u{202a}\u{202b}\u{202c}\u{202d}\u{202e}\u{2066}\u{2067}\u{2068}\u{2069}\u{7f}\tB\nC";
    let vp = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let mut value: Value = serde_json::from_slice(&vp).unwrap();
    value["findings"][0]["message"] = json!(message);
    let inputs = Inputs::new(&[format!("{value}\n").into_bytes()]);
    let text = inputs.run(&inputs.merge_args("text"));
    assert_eq!((text.code, text.stderr.as_str()), (Some(1), ""));
    let rendered = String::from_utf8(text.stdout).unwrap();
    assert_eq!(
        rendered,
        "\
Source findings:
  src/a.ts:1:1: warning rule-a (vp-lint)
    A\tB
    C
Total: 1 findings (0 error, 1 warning, 0 info, 0 unknown); state findings, coverage complete
"
    );
    for forbidden in [
        '\u{061c}', '\u{200e}', '\u{200f}', '\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}',
        '\u{202e}', '\u{2066}', '\u{2067}', '\u{2068}', '\u{2069}', '\u{7f}', '\u{1b}',
    ] {
        assert!(
            !rendered.contains(forbidden),
            "{forbidden:?} in {rendered:?}"
        );
    }
}

fn as_json(bytes: &[u8]) -> Value {
    serde_json::from_slice(bytes).unwrap()
}

fn as_report(value: &Value) -> Vec<u8> {
    format!("{value}\n").into_bytes()
}

#[test]
fn results_outside_the_table_are_contradictory_in_single_and_merged_reports() {
    let states = ["clean", "findings", "partial", "missing", "failed"];
    let coverages = ["complete", "partial", "unknown"];
    let errors: [Option<&str>; 2] = [None, Some("engine failure note")];
    let levels: [Option<i64>; 3] = [None, Some(0), Some(2)];
    let exits = |state: &str| match state {
        "clean" => 0,
        "findings" | "partial" => 1,
        "missing" => 3,
        _ => 4,
    };
    let allowed = |state: &str, coverage: &str, error: Option<&str>, level: Option<i64>| {
        matches!(
            (state, coverage, error, level),
            ("clean", "complete", None, Some(0))
                | ("findings", "complete" | "unknown", None, Some(_))
                | ("partial", "partial" | "unknown", None, Some(_))
                | ("missing", "unknown", Some(_), None)
                | ("failed", "unknown", Some(_), _)
        )
    };
    let typos = typos_report("docs/a.md", None);
    let base_single: Value = as_json(&typos);
    let mut mismatches = Vec::new();
    for state in states {
        for coverage in coverages {
            for error in errors {
                for level in levels {
                    let expect = allowed(state, coverage, error, level);
                    let mut single = base_single.clone();
                    single["state"] = json!(state);
                    single["coverage"] = json!(coverage);
                    single["results"][0]["state"] = json!(state);
                    single["results"][0]["coverage"] = json!(coverage);
                    single["results"][0]["error"] = json!(error);
                    single["results"][0]["engine_exit"] = json!(level);
                    let completes_findings = state == "findings" && coverage == "complete";
                    if completes_findings {
                        single["findings"] = as_json(&typos)["findings"].clone();
                    } else {
                        single["findings"] = json!([]);
                    }
                    let mut merged = json!({
                        "version": 1,
                        "kind": "merged",
                        "state": state,
                        "coverage": coverage,
                        "inputs": [{
                            "engine": "typos",
                            "state": state,
                            "coverage": coverage,
                            "scope": {"packages": [], "file": "docs/a.md", "range": null},
                            "results": [single["results"][0].clone()]
                        }],
                        "findings": []
                    });
                    if completes_findings {
                        let evidence = as_json(&typos)["findings"][0].clone();
                        merged["findings"] = json!([{
                            "engines": ["typos"],
                            "package": Value::Null,
                            "severity": "warning",
                            "rule": "typo",
                            "message": "recieve",
                            "location": evidence["location"],
                            "classification": "source",
                            "fallback": Value::Null,
                            "evidence": [evidence]
                        }]);
                    }
                    let label = format!("{state}/{coverage}/{error:?}/{level:?}");
                    for (kind, value) in [("single", &single), ("merged", &merged)] {
                        let inputs = Inputs::new(&[as_report(value)]);
                        let run = inputs.run(&inputs.merge_args("json"));
                        let ok = if expect {
                            run.code == Some(exits(state)) && run.stderr.is_empty()
                        } else {
                            run.code == Some(2)
                                && run.stdout.is_empty()
                                && run.stderr
                                    == "inspect: invalid report '0.json': contradictory results\n"
                        };
                        if !ok {
                            mismatches.push(format!(
                                "{kind} {label}: expected {}, exit {:?}, stderr {:?}",
                                if expect { "accepted" } else { "contradictory" },
                                run.code,
                                run.stderr
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn exit_0_requires_every_result_clean_complete_without_error_or_findings() {
    let typos = typos_report("docs/a.md", None);
    let base: Value = as_json(&typos);
    let states = ["clean", "findings", "partial", "missing", "failed"];
    let coverages = ["complete", "partial", "unknown"];
    let levels: [Option<i64>; 3] = [None, Some(0), Some(2)];
    let mut errors_found = Vec::new();
    for state in states {
        for coverage in coverages {
            for error in [None, Some("note")] {
                for level in levels {
                    let mut single = base.clone();
                    single["state"] = json!(state);
                    single["coverage"] = json!(coverage);
                    single["results"][0]["state"] = json!(state);
                    single["results"][0]["coverage"] = json!(coverage);
                    single["results"][0]["error"] = json!(error);
                    single["results"][0]["engine_exit"] = json!(level);
                    single["findings"] = if state == "findings" && coverage == "complete" {
                        base["findings"].clone()
                    } else {
                        json!([])
                    };
                    let inputs = Inputs::new(&[as_report(&single)]);
                    let run = inputs.run(&inputs.merge_args("json"));
                    let has_findings = !single["findings"].as_array().unwrap().is_empty();
                    let all_clean = state == "clean"
                        && coverage == "complete"
                        && error.is_none()
                        && level == Some(0)
                        && !has_findings;
                    if run.code == Some(0) && !all_clean {
                        errors_found
                            .push(format!("{state}/{coverage}/{error:?}/{level:?} exited 0"));
                    }
                    if all_clean && run.code != Some(0) {
                        errors_found.push(format!(
                            "{state}/{coverage}/{error:?}/{level:?} exited {:?}",
                            run.code
                        ));
                    }
                }
            }
        }
    }
    assert!(errors_found.is_empty(), "\n{}", errors_found.join("\n"));
}

#[test]
fn merged_language_inputs_need_evidence_on_their_own_file_and_range() {
    let a = typos_report("docs/a.md", None);
    let b = typos_report("docs/b.md", None);
    let (_, merged) = merge(&[a, b], 1);
    let file_of = |item: &Value| {
        item["evidence"][0]["location"]["file"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let mut mismatches = Vec::new();
    for drop_file in ["docs/a.md", "docs/b.md"] {
        let mut v = merged.clone();
        v["findings"] = json!(v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|item| file_of(item) != drop_file)
            .cloned()
            .collect::<Vec<_>>());
        let inputs = Inputs::new(&[as_report(&v)]);
        let run = inputs.run(&inputs.merge_args("json"));
        if run.code != Some(2)
            || !run
                .stderr
                .ends_with("invalid report '0.json': contradictory results\n")
        {
            mismatches.push(format!(
                "missing {drop_file}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
    }

    let first = typos_report("docs/a.md", Some("1:2"));
    let second = typos_report("docs/a.md", Some("3:4"));
    let (_, merged) = merge(&[first, second], 1);
    let mut v = merged.clone();
    v["findings"] = json!([v["findings"][0].clone()]);
    let inputs = Inputs::new(&[as_report(&v)]);
    let run = inputs.run(&inputs.merge_args("json"));
    if run.code != Some(2) || !run.stderr.ends_with("contradictory results\n") {
        mismatches.push(format!(
            "missing range: exit {:?}, stderr {:?}",
            run.code, run.stderr
        ));
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));

    let first = typos_report("docs/a.md", Some("1:2"));
    let second = typos_report("docs/a.md", Some("3:4"));
    merge(&[first, second], 1);
}

/// Asserts that each report file is rejected as contradictory.
fn assert_contradictory(inputs: &Inputs, names: &[&str]) {
    let mut mismatches = Vec::new();
    for name in names {
        let run = inputs.run(&["--merge", name, "--format", "json"]);
        let expected = format!("inspect: invalid report '{name}': contradictory results\n");
        if run.code != Some(2) || !run.stdout.is_empty() || run.stderr != expected {
            mismatches.push(format!(
                "{name}: exit {:?}, stdout {:?}, stderr {:?}",
                run.code,
                String::from_utf8_lossy(&run.stdout),
                run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

/// A merged document made of a clean tsc run and one typos finding.
fn merged_pair() -> (Vec<u8>, Value) {
    let clean = report("tsc", "", 0);
    let typos = typos_report("docs/a.md", None);
    let (_, document) = merge(&[clean, typos], 1);
    let bytes = as_report(&document);
    (bytes, document)
}

#[test]
fn reports_must_be_consistent_in_state_and_coverage() {
    let inputs = Inputs::new(&[]);
    let dir = &inputs.scratch;

    // The two reported cases.
    let mut v = as_json(&report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2));
    v["state"] = json!("clean");
    v["coverage"] = json!("complete");
    write_file(&dir.join("reported-finding.json"), as_report(&v));
    let mut v = as_json(&report("tsc", "", 0));
    v["results"][0]["state"] = json!("failed");
    v["results"][0]["coverage"] = json!("unknown");
    v["results"][0]["error"] = json!("engine 'tsc' failed (exit 2)");
    write_file(&dir.join("reported-results.json"), as_report(&v));

    let mut v = as_json(&report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2));
    v["state"] = json!("clean");
    write_file(&dir.join("state-below-results.json"), as_report(&v));
    let mut v = as_json(&report("tsc", "", 0));
    v["coverage"] = json!("partial");
    write_file(&dir.join("coverage-above-results.json"), as_report(&v));

    let (_, merged) = merged_pair();
    let mut v = merged.clone();
    v["state"] = json!("clean");
    write_file(&dir.join("merged-state.json"), as_report(&v));
    let mut v = merged.clone();
    v["coverage"] = json!("partial");
    write_file(&dir.join("merged-coverage.json"), as_report(&v));

    assert_contradictory(
        &inputs,
        &[
            "reported-finding.json",
            "reported-results.json",
            "state-below-results.json",
            "coverage-above-results.json",
            "merged-state.json",
            "merged-coverage.json",
        ],
    );
}

#[test]
fn reports_must_be_consistent_between_results_and_scope() {
    let inputs = Inputs::new(&[]);
    let dir = &inputs.scratch;

    let mut v = as_json(&report("tsc", "", 0));
    v["results"] = json!([]);
    write_file(&dir.join("no-results.json"), as_report(&v));
    let mut v = as_json(&report("tsc", "", 0));
    v["scope"]["packages"] = json!([".", "apps/other"]);
    write_file(&dir.join("missing-package.json"), as_report(&v));
    let mut v = as_json(&report("tsc", "", 0));
    v["results"][0]["package"] = json!("apps/other");
    write_file(&dir.join("wrong-package.json"), as_report(&v));
    let mut v = as_json(&typos_report("docs/a.md", None));
    v["scope"]["file"] = Value::Null;
    write_file(&dir.join("file-with-null.json"), as_report(&v));

    let (_, merged) = merged_pair();
    let mut v = merged;
    v["inputs"] = json!([]);
    write_file(&dir.join("merged-no-inputs.json"), as_report(&v));

    assert_contradictory(
        &inputs,
        &[
            "no-results.json",
            "missing-package.json",
            "wrong-package.json",
            "file-with-null.json",
            "merged-no-inputs.json",
        ],
    );
}

#[test]
fn findings_must_belong_to_a_non_clean_result_of_their_package() {
    let inputs = Inputs::new(&[]);
    let dir = &inputs.scratch;

    let mut v = as_json(&report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2));
    v["findings"][0]["package"] = json!("apps/other");
    write_file(&dir.join("orphan.json"), as_report(&v));
    let mut v = as_json(&report("tsc", "", 0));
    v["state"] = json!("findings");
    v["findings"] =
        as_json(&report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2))["findings"].clone();
    write_file(&dir.join("clean-result.json"), as_report(&v));
    let mut v = as_json(&missing_report("tsrs"));
    let finding =
        as_json(&report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2))["findings"][0].clone();
    v["findings"] = json!([finding]);
    write_file(&dir.join("missing-result.json"), as_report(&v));

    let (_, merged) = merged_pair();
    let mut v = merged.clone();
    for item in v["findings"].as_array_mut().unwrap() {
        item["package"] = json!("apps/other");
        for evidence in item["evidence"].as_array_mut().unwrap() {
            evidence["package"] = json!("apps/other");
        }
    }
    write_file(&dir.join("merged-orphan.json"), as_report(&v));
    let tsc = report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2);
    let typos = typos_report("docs/a.md", None);
    let (_, mut v) = merge(&[tsc, typos], 1);
    for input in v["inputs"].as_array_mut().unwrap() {
        if input["engine"] == json!("tsc") {
            input["state"] = json!("clean");
            input["coverage"] = json!("complete");
            input["results"][0]["state"] = json!("clean");
        }
    }
    write_file(&dir.join("merged-clean-result.json"), as_report(&v));

    assert_contradictory(
        &inputs,
        &[
            "orphan.json",
            "clean-result.json",
            "missing-result.json",
            "merged-orphan.json",
            "merged-clean-result.json",
        ],
    );
}

#[test]
fn findings_results_need_a_finding_unless_coverage_is_incomplete() {
    let inputs = Inputs::new(&[]);
    let dir = &inputs.scratch;

    let mut v = as_json(&report("tsc", "", 0));
    v["state"] = json!("findings");
    v["results"][0]["state"] = json!("findings");
    v["results"][0]["coverage"] = json!("complete");
    write_file(&dir.join("empty-findings.json"), as_report(&v));

    let (_, merged) = merged_pair();
    let mut v = merged;
    v["findings"] = json!([]);
    write_file(&dir.join("merged-no-findings.json"), as_report(&v));

    assert_contradictory(&inputs, &["empty-findings.json", "merged-no-findings.json"]);
}

#[test]
fn every_state_and_coverage_the_cli_emits_is_accepted() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join("package.json"),
        "{\"private\":true,\"workspaces\":[\"apps/*\"]}\n",
    );
    make_package(&target.join("apps/a"));
    make_package(&target.join("apps/b"));
    install_script(&target, "apps/a", "tsc", FAKE_ENGINE);
    let mixed = run_inspect(&target, &["--format", "json"], envs("", "0")).stdout;

    let mut cases: Vec<(&str, Vec<u8>, i32)> = vec![
        ("clean-complete", report("tsc", "", 0), 0),
        (
            "findings-complete",
            report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2),
            1,
        ),
        (
            "findings-unknown",
            report("tsc", "error TS9999: no location\n", 1),
            1,
        ),
        (
            "partial-partial",
            report(
                "fallow-dupes",
                "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n",
                0,
            ),
            1,
        ),
        (
            "partial-unknown",
            report(
                "fallow-dead-code",
                "{\"kind\":\"dead-code\",\"total_issues\":0,\"unused_files\":[{\"path\":\"src/a.ts\"}]}\n",
                0,
            ),
            1,
        ),
        ("missing-unknown", missing_report("tsrs"), 3),
        ("failed-unknown", report("eslint", "crash\n", 2), 4),
        ("language-findings", typos_report("docs/a.md", None), 1),
        ("mixed-packages", mixed, 3),
    ];
    let scratch2 = Scratch::new();
    let d = scratch2.join("target");
    write_file(&d.join("docs/a.md"), "recieve\n");
    let tool = scratch2.join("tools/typos");
    write_script(&tool, FAKE_ENGINE);
    let failed = run_inspect(
        &d,
        &[
            "--engine",
            "typos",
            "--file",
            "docs/a.md",
            "--tool",
            tool.to_str().unwrap(),
            "--format",
            "json",
        ],
        envs("crash\n", "2"),
    )
    .stdout;
    cases.push(("language-failed", failed, 4));
    let partial_language = {
        let scratch3 = Scratch::new();
        let t = scratch3.join("target");
        write_file(&t.join("docs/a.md"), "es es\n");
        let java = scratch3.join("tools/java");
        let jar = scratch3.join("tools/tool.jar");
        write_script(&java, FAKE_ENGINE);
        write_file(&jar, "jar");
        let raw = "{\"warnings\":{\"incompleteResults\":true},\"matches\":[{\"offset\":0,\"length\":5,\"message\":\"repeat\",\"rule\":{\"id\":\"SPANISH_WORD_REPEAT_RULE\"}}]}\n";
        run_inspect(
            &t,
            &[
                "--engine",
                "languagetool",
                "--file",
                "docs/a.md",
                "--tool",
                java.to_str().unwrap(),
                "--jar",
                jar.to_str().unwrap(),
                "--format",
                "json",
            ],
            envs(raw, "0"),
        )
        .stdout
    };
    cases.push(("language-partial", partial_language, 1));

    let mut mismatches = Vec::new();
    for (name, bytes, exit) in &cases {
        let inputs = Inputs::new(std::slice::from_ref(bytes));
        let run = inputs.run(&inputs.merge_args("json"));
        if run.code != Some(*exit) || !run.stderr.is_empty() {
            mismatches.push(format!(
                "{name}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
            continue;
        }
        let document = parse_document(&run);
        let merged = as_report(&document);
        write_file(&inputs.scratch.join("merged.json"), &merged);
        let again = inputs.run(&["--merge", "merged.json", "--format", "json"]);
        if again.code != Some(*exit) || !again.stderr.is_empty() || again.stdout != merged {
            mismatches.push(format!(
                "{name} remerged: exit {:?}, stderr {:?}",
                again.code, again.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn language_findings_outside_the_scope_file_or_range_are_contradictory() {
    let inputs = Inputs::new(&[]);
    let dir = &inputs.scratch;
    let valid = typos_report("docs/a.md", Some("2:2"));
    let mut v = as_json(&valid);
    v["findings"][0]["location"]["line"] = json!(3);
    write_file(&dir.join("outside-range.json"), as_report(&v));
    let mut v = as_json(&valid);
    v["findings"][0]["location"]["file"] = json!("docs/b.md");
    write_file(&dir.join("outside-file.json"), as_report(&v));
    let mut v = as_json(&valid);
    v["findings"][0]["location"] = Value::Null;
    write_file(&dir.join("no-location.json"), as_report(&v));
    let mut v = as_json(&valid);
    v["findings"][0]["location"]["line"] = Value::Null;
    write_file(&dir.join("no-line.json"), as_report(&v));

    // The same locations in merged evidence.
    let typos = typos_report("docs/a.md", Some("2:2"));
    let vp = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let (_, merged) = merge(&[typos, vp], 1);
    let mut v = merged.clone();
    for item in v["findings"].as_array_mut().unwrap() {
        for evidence in item["evidence"].as_array_mut().unwrap() {
            if evidence["engine"] == json!("typos") {
                evidence["location"]["line"] = json!(3);
            }
        }
    }
    write_file(&dir.join("merged-range.json"), as_report(&v));
    let mut v = merged.clone();
    for item in v["findings"].as_array_mut().unwrap() {
        for evidence in item["evidence"].as_array_mut().unwrap() {
            if evidence["engine"] == json!("typos") {
                evidence["location"]["file"] = json!("docs/b.md");
            }
        }
    }
    write_file(&dir.join("merged-file.json"), as_report(&v));
    let mut v = merged;
    for item in v["findings"].as_array_mut().unwrap() {
        for evidence in item["evidence"].as_array_mut().unwrap() {
            if evidence["engine"] == json!("typos") {
                evidence["location"] = Value::Null;
            }
        }
    }
    write_file(&dir.join("merged-no-location.json"), as_report(&v));

    let mut mismatches = Vec::new();
    for name in [
        "outside-range.json",
        "outside-file.json",
        "no-location.json",
        "no-line.json",
        "merged-range.json",
        "merged-file.json",
        "merged-no-location.json",
    ] {
        let run = inputs.run(&["--merge", name, "--format", "json"]);
        let expected = format!("inspect: invalid report '{name}': contradictory results\n");
        if run.code != Some(2) || !run.stdout.is_empty() || run.stderr != expected {
            mismatches.push(format!(
                "{name}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}

#[test]
fn a_failed_language_engine_without_location_stays_accepted() {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(&target.join("docs/a.md"), "recieve\n");
    let tool = scratch.join("tools/typos");
    write_script(&tool, FAKE_ENGINE);
    let failed = run_inspect(
        &target,
        &[
            "--engine",
            "typos",
            "--file",
            "docs/a.md",
            "--tool",
            tool.to_str().unwrap(),
            "--format",
            "json",
        ],
        envs("crash line one\nline two\n", "2"),
    )
    .stdout;
    let (run, _) = merge(std::slice::from_ref(&failed), 4);
    assert!(!run.is_empty());
    let clean = report("tsc", "", 0);
    let inputs = Inputs::new(&[failed, clean]);
    let run = inputs.run(&inputs.merge_args("json"));
    assert_eq!((run.code, run.stderr.as_str()), (Some(4), ""));
}

/// Merges `reports`; returns the exit code and bytes unless rejected as invalid.
fn merge_accepted(reports: &[Vec<u8>]) -> Option<(i32, Vec<u8>)> {
    let inputs = Inputs::new(reports);
    let run = inputs.run(&inputs.merge_args("json"));
    if run.code == Some(2) {
        assert!(
            run.stderr.starts_with("inspect: reports '")
                && run.stderr.contains(" overlap for engine "),
            "exit 2 only for an overlap: {:?}",
            run.stderr
        );
        return None;
    }
    assert_eq!(run.stderr, "", "unexpected stderr for exit {:?}", run.code);
    let first = parse_document(&run);
    let merged = as_report(&first);
    write_file(&inputs.scratch.join("once.json"), &merged);
    let again = inputs.run(&["--merge", "once.json", "--format", "json"]);
    assert_eq!(
        again.stderr, "",
        "merged output rejected for exit {:?}",
        run.code
    );
    assert_eq!(again.code, run.code, "re-merged exit differs");
    assert_eq!(again.stdout, merged, "re-merged bytes differ");
    Some((run.code.unwrap(), merged))
}

#[test]
fn accepted_merged_output_is_accepted_again_with_the_same_bytes() {
    let workspace_a = workspace_report(&["a"]);
    let workspace_b = workspace_report(&["b"]);
    let reports = vec![
        report("tsc", "", 0),
        report("tsc", "src/a.ts(1,2): error TS2322: Bad\n", 2),
        report("tsc", "error TS9999: unlocated\n", 1),
        report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2),
        report("eslint", "src/a.ts\n  1:2  warning  Unused  rule-a\n", 1),
        report("vp-lint", "src/a.ts:1:1 warning Unused (rule-a)\n", 1),
        report(
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[{\"instances\":[{\"file\":\"src/a.ts\",\"start_line\":1,\"start_col\":0},{\"file\":\"src/b.ts\",\"start_line\":2,\"start_col\":0}]}]}\n",
            0,
        ),
        report(
            "fallow-dead-code",
            "{\"kind\":\"dead-code\",\"total_issues\":1,\"unused_exports\":[{\"path\":\"src/a.ts\",\"line\":2,\"col\":3}]}\n",
            0,
        ),
        report(
            "fallow-complexity",
            "{\"kind\":\"health\",\"findings\":[{\"path\":\"src/a.ts\",\"line\":4,\"column\":5,\"effective_severity\":\"error\",\"name\":\"huge\"}]}\n",
            0,
        ),
        report(
            "fallow-dupes",
            "{\"kind\":\"dupes\",\"clone_groups\":[],\"workspace_diagnostics\":[{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}]}\n",
            0,
        ),
        report("eslint", "crash\n", 2),
        typos_report("docs/a.md", None),
        typos_report("docs/b.md", None),
        typos_report("docs/a.md", Some("1:2")),
        typos_report("docs/a.md", Some("3:4")),
        missing_report("tsrs"),
        workspace_a,
        workspace_b,
    ];
    let scopes: Vec<Value> = reports.iter().map(|bytes| as_json(bytes)).collect();
    let overlaps = |left: &Value, right: &Value| -> bool {
        if left["engine"] != right["engine"] {
            return false;
        }
        let packages = |value: &Value| -> Vec<String> {
            value["scope"]["packages"]
                .as_array()
                .unwrap()
                .iter()
                .map(|item| item.as_str().unwrap().to_string())
                .collect()
        };
        if packages(left)
            .iter()
            .any(|package| packages(right).contains(package))
        {
            return true;
        }
        let file = left["scope"]["file"].as_str();
        if file.is_none() || file != right["scope"]["file"].as_str() {
            return false;
        }
        let range = |value: &Value| -> Option<(u64, u64)> {
            let range = &value["scope"]["range"];
            if range.is_null() {
                return None;
            }
            Some((
                range["start"].as_u64().unwrap(),
                range["end"].as_u64().unwrap(),
            ))
        };
        match (range(left), range(right)) {
            (Some((a, b)), Some((c, d))) => a <= d && c <= b,
            _ => true,
        }
    };
    let mut accepted = 0;
    for (index, bytes) in reports.iter().enumerate() {
        assert!(
            merge_accepted(std::slice::from_ref(bytes)).is_some(),
            "single report {index} rejected"
        );
        accepted += 1;
        for (offset, other) in reports[index + 1..].iter().enumerate() {
            let result = merge_accepted(&[bytes.clone(), other.clone()]);
            let expected_overlap = overlaps(&scopes[index], &scopes[index + 1 + offset]);
            assert_eq!(
                result.is_none(),
                expected_overlap,
                "pair {index},{} expected overlap {expected_overlap}",
                index + 1 + offset
            );
            if result.is_some() {
                accepted += 1;
            }
        }
    }
    assert!(accepted > 50, "only {accepted} reports were accepted");
}

#[test]
fn report_files_together_must_fit_in_64_mib() {
    const MIB: usize = 1024 * 1024;
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let valid = report("tsc", "", 0);
    let mut padded = valid.clone();
    padded.resize(34 * MIB, b' ');
    write_file(&dir.join("0.json"), &padded);
    write_file(&dir.join("1.json"), &padded);
    let run = run_cli(
        &dir,
        &["--merge", "0.json", "1.json", "--format", "json"],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!(
        (
            run.code,
            String::from_utf8(run.stdout).unwrap(),
            run.stderr.as_str()
        ),
        (
            Some(2),
            String::new(),
            "inspect: cannot read report '1.json': reports exceed 64 MiB in total\n"
        )
    );
}

#[test]
fn a_json_report_larger_than_64_mib_is_not_written() {
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let base = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let mut value = as_json(&base);
    value["findings"][0]["message"] = json!("x".repeat(34 * 1024 * 1024));
    let bytes = as_report(&value);
    assert!(bytes.len() < 64 * 1024 * 1024);
    write_file(&dir.join("big.json"), &bytes);
    let run = run_cli(
        &dir,
        &["--merge", "big.json", "--format", "json"],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!(
        (
            run.code,
            String::from_utf8(run.stdout).unwrap(),
            run.stderr.as_str()
        ),
        (
            Some(4),
            String::new(),
            "inspect: cannot write report: larger than 64 MiB\n"
        )
    );
}

#[test]
fn finding_nesting_boundary_is_122_extra_arrays() {
    let base = report("vp-lint", "src/a.ts:1:1 warning Msg (rule-a)\n", 1);
    let mut mismatches = Vec::new();
    for (deep, accepted) in [(122u32, true), (123u32, false)] {
        let mut value = as_json(&base);
        let mut nested = json!([]);
        for _ in 1..deep {
            nested = json!([nested]);
        }
        value["findings"][0]["extra"] = nested;
        let scratch = Scratch::new();
        let dir = scratch.join("");
        write_file(&dir.join("deep.json"), as_report(&value));
        let run = run_cli(
            &dir,
            &["--merge", "deep.json", "--format", "json"],
            Stdio::piped(),
            Stdio::piped(),
        );
        let expected_code = if accepted { Some(1) } else { Some(2) };
        let expected_stderr = if accepted {
            ""
        } else {
            "inspect: invalid report 'deep.json': not an inspect report\n"
        };
        if run.code != expected_code || run.stderr != expected_stderr {
            mismatches.push(format!(
                "depth {deep}: exit {:?}, stderr {:?}",
                run.code, run.stderr
            ));
        }
    }
    assert!(mismatches.is_empty(), "\n{}", mismatches.join("\n"));
}
