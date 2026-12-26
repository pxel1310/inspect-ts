#![cfg(unix)]

// Contract for `inspect --merge <REPORT>... --baseline <REPORT>`, exercised
// only through the CLI. Without `--baseline`, output stays byte-identical.
//
// Arguments: `--baseline <REPORT>` takes one report file, needs `--merge`,
// and may be given once. Errors exit 2 with empty stdout and one stderr line:
//   inspect: --baseline requires a report file
//   inspect: --baseline is only supported with --merge
//   inspect: --baseline may be given only once
//   inspect: --merge cannot be combined with <OPTION>
//   inspect: cannot read report '<PATH>': <OS error>
//   inspect: invalid report '<PATH>': <not valid UTF-8 | not valid JSON |
//                                      not an inspect report | unsupported version <N> |
//                                      contradictory results>
// A baseline may have the same engine or scopes as the inputs.
//
// Matching is per evidence item, as a multiset on engine, package, canonical
// rule, file (null without a location), message (fallback raw text for
// fallbacks), and the sorted multiset of `related` files, ignoring every line
// and column. Among equal items, pair the same line first, then in ascending
// (line, column, serialized text) order. A leftover current item is the later
// one in that order.
// An unmatched current item is `new` when the baseline has a complete result
// for that engine and package, or a complete result for that engine and file
// whose scope names the whole file (no range) or the same range; otherwise it
// is `unbaselined`. A matched item is `existing`, even when the baseline was
// incomplete.
// An unmatched baseline item is `resolved` when the current run has a complete
// result for that engine and package, or for that engine and file whose scope
// names the whole file or the same range; otherwise `unverified`.
//
// JSON with a baseline keeps every plain merged field and adds:
//   findings[].status: "new", "existing", or "unbaselined"
//   findings[].evidence[].status: the status of that engine's item
//   baseline: {"resolved": [<evidence as read, "status": "resolved">],
//              "unverified": [<evidence as read, "status": "unverified">]}
// A merged finding is `new` if any evidence is `new`, else `existing` if any
// evidence is `existing`, else `unbaselined`. The top-level `state` and
// `coverage` describe the run. The comparison fields (`status`, `baseline`)
// are ignored when a report is read again by --merge or --baseline and are
// recomputed; the `status` field of an evidence item in a merged input is
// dropped on read, never kept as extra data.
//
// Exit: 3 for a missing engine and 4 for a failed engine, as without a
// baseline. Otherwise 0 when every finding is `existing` and coverage is
// complete, even with findings; 1 with any `new` or `unbaselined` finding or
// coverage that is not complete. Resolved and unverified findings never
// change the exit code.
//
// Text: incomplete engines first (as without a baseline), then:
//   New and unbaselined findings:
//     <plain finding, headline ending " [new]" or " [unbaselined]">
//   Existing findings:
//     <e> error, <w> warning, <i> info, <u> unknown (<n> existing findings)
//   Resolved baseline findings:
//     <baseline finding: place: severity rule (engine), message, related>
//   Unverified baseline findings:
//     <same layout>
// The new and unbaselined section keeps plain order (source, test, unlocated,
// then file, line, rule, column, message), with both statuses interleaved.
// Resolved and unverified use that same plain order, in text and JSON, not the
// order of the baseline report. Empty sections are omitted. When a finding's
// evidence has more than one status, one line follows its messages:
//   <indent>status: <engine> <status>, <engine> <status>
// in evidence order. The last line is:
//   Total: <n> findings (<new> new, <existing> existing, <unbaselined> unbaselined); state <state>, coverage <coverage>; baseline <resolved> resolved, <unverified> unverified
// Text strips terminal controls from report text as plain merge does.

mod support;

use serde_json::{json, Value};
use std::process::Stdio;
use support::{
    install_script, location, make_package, parse_document, run_cli, run_inspect, write_file,
    write_script, Run, Scratch,
};

const FAKE_ENGINE: &str = "#!/bin/sh\n\
cat >/dev/null\n\
printf '%s' \"${BASE_OUT:-}\"\n\
printf '%s' \"${BASE_ERR:-}\" >&2\n\
exit \"${BASE_EXIT:-0}\"\n";

fn envs<'a>(stdout: &'a str, exit: &'a str) -> [(&'static str, &'a str); 3] {
    [("BASE_OUT", stdout), ("BASE_ERR", ""), ("BASE_EXIT", exit)]
}

fn binary_of(engine: &str) -> &str {
    match engine {
        "vp-lint" => "vp",
        name if name.starts_with("fallow") => "fallow",
        name => name,
    }
}

fn engine_report(engine: &str, output: &str, exit: i32) -> Vec<u8> {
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

fn typos_report(file: &str, range: Option<&str>, typo: &str, exit: i32) -> Vec<u8> {
    let scratch = Scratch::new();
    let target = scratch.join("target");
    write_file(
        &target.join(file),
        "A recieve here.\nsecond recieve\nthird recieve\nfourth recieve\n",
    );
    let tool = scratch.join("tools/typos");
    write_script(&tool, FAKE_ENGINE);
    let raw = if exit == 0 {
        String::new()
    } else {
        format!(
            "{{\"byte_offset\":2,\"corrections\":[\"receive\"],\"line_num\":1,\"path\":\"-\",\"type\":\"typo\",\"typo\":\"{typo}\"}}\n"
        )
    };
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
    run_inspect(&target, &args, envs(&raw, &exit.to_string())).stdout
}

fn merge_with(inputs: &[Vec<u8>], baseline: Option<&[u8]>, format: &str) -> Run {
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let mut names = Vec::new();
    for (index, bytes) in inputs.iter().enumerate() {
        let name = format!("{index}.json");
        write_file(&dir.join(&name), bytes);
        names.push(name);
    }
    if let Some(bytes) = baseline {
        write_file(&dir.join("baseline.json"), bytes);
        let mut plain_inputs = vec!["--merge".to_string()];
        plain_inputs.extend(names.iter().cloned());
        plain_inputs.extend(["--format".to_string(), "json".to_string()]);
        let refs: Vec<&str> = plain_inputs.iter().map(String::as_str).collect();
        let preflight = run_cli(&dir, &refs, Stdio::piped(), Stdio::piped());
        assert_ne!(
            preflight.code,
            Some(2),
            "fixture inputs rejected by plain --merge: exit {:?}, stderr {:?}",
            preflight.code,
            preflight.stderr
        );
        let base_preflight = run_cli(
            &dir,
            &["--merge", "baseline.json", "--format", "json"],
            Stdio::piped(),
            Stdio::piped(),
        );
        assert_ne!(
            base_preflight.code,
            Some(2),
            "fixture baseline rejected by plain --merge: exit {:?}, stderr {:?}",
            base_preflight.code,
            base_preflight.stderr
        );
    }
    let mut args = vec!["--merge".to_string()];
    args.extend(names);
    if baseline.is_some() {
        args.extend(["--baseline".to_string(), "baseline.json".to_string()]);
    }
    args.extend(["--format".to_string(), format.to_string()]);
    let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
    run_cli(&dir, &arg_refs, Stdio::piped(), Stdio::piped())
}

fn merged_json(inputs: &[Vec<u8>], baseline: &[u8]) -> (Run, Value) {
    let run = merge_with(inputs, Some(baseline), "json");
    let report = if run.code == Some(2) && run.stdout.is_empty() {
        Value::Null
    } else {
        parse_document(&run)
    };
    (run, report)
}

fn status_of<'a>(report: &'a Value, message: &str) -> &'a Value {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["message"] == json!(message))
        .map(|item| &item["status"])
        .unwrap_or(&Value::Null)
}

fn as_report(value: &Value) -> Vec<u8> {
    format!("{value}\n").into_bytes()
}

/// Plain merge without a baseline; asserts the expected exit code.
fn merge(inputs: &[Vec<u8>], exit: i32) -> (Run, Value) {
    let run = merge_with(inputs, None, "json");
    assert_eq!((run.code, run.stderr.as_str()), (Some(exit), ""));
    let report = parse_document(&run);
    (run, report)
}

fn evidence_status<'a>(report: &'a Value, message: &str, engine: &str) -> &'a Value {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["message"] == json!(message))
        .flat_map(|item| item["evidence"].as_array().unwrap())
        .find(|item| item["engine"] == json!(engine))
        .map(|item| &item["status"])
        .unwrap_or(&Value::Null)
}

fn baseline_status<'a>(report: &'a Value, engine: &str, message: &str) -> &'a Value {
    for section in ["resolved", "unverified"] {
        for item in report["baseline"][section].as_array().unwrap() {
            if item["engine"] == json!(engine) && item["message"] == json!(message) {
                return &item["status"];
            }
        }
    }
    &Value::Null
}

fn tsc_at(line: u64, message: &str) -> Vec<u8> {
    engine_report(
        "tsc",
        &format!("src/a.ts({line},2): error TS2322: {message}\n"),
        2,
    )
}

#[test]
fn without_baseline_output_is_unchanged() {
    let input = tsc_at(1, "Bad");
    let json = merge_with(std::slice::from_ref(&input), None, "json");
    assert_eq!((json.code, json.stderr.as_str()), (Some(1), ""));
    let text = String::from_utf8(json.stdout.clone()).unwrap();
    assert!(!text.contains("baseline"));
    assert!(!text.contains("status"));
    let document = parse_document(&json);
    assert!(document.get("baseline").is_none());
    assert!(document["findings"][0].get("status").is_none());
    assert!(document["findings"][0]["evidence"][0]
        .get("status")
        .is_none());

    let rendered = merge_with(std::slice::from_ref(&input), None, "text");
    assert_eq!((rendered.code, rendered.stderr.as_str()), (Some(1), ""));
    assert_eq!(
        String::from_utf8(rendered.stdout).unwrap(),
        "Source findings:\n  src/a.ts:1:2: error TS2322 (tsc)\n    Bad\nTotal: 1 findings (1 error, 0 warning, 0 info, 0 unknown); state findings, coverage complete\n"
    );
}

#[test]
fn baseline_usage_and_report_errors() {
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let valid = tsc_at(1, "Bad");
    write_file(&dir.join("0.json"), &valid);
    write_file(&dir.join("base.json"), &valid);
    write_file(&dir.join("text.json"), b"not json\n");
    let cases: Vec<(Vec<&str>, String)> =
        vec![
        (
            vec!["--merge", "0.json", "--baseline"],
            "inspect: --baseline requires a report file\n".to_string(),
        ),
        (
            vec!["--baseline", "base.json"],
            "inspect: --baseline is only supported with --merge\n".to_string(),
        ),
        (
            vec!["--baseline", "base.json", "--format", "json"],
            "inspect: --baseline is only supported with --merge\n".to_string(),
        ),
        (
            vec![
                "--merge",
                "0.json",
                "--baseline",
                "base.json",
                "--baseline",
                "0.json",
            ],
            "inspect: --baseline may be given only once\n".to_string(),
        ),
        (
            vec!["--merge", "0.json", "--baseline", "absent.json"],
            "inspect: cannot read report 'absent.json': No such file or directory (os error 2)\n"
                .to_string(),
        ),
        (
            vec!["--merge", "0.json", "--baseline", "text.json"],
            "inspect: invalid report 'text.json': not valid JSON\n".to_string(),
        ),
        (
            vec!["--merge", "0.json", "--baseline", "base.json", "--target", "."],
            "inspect: --merge cannot be combined with --target\n".to_string(),
        ),
        (
            vec!["--merge", "0.json", "--baseline", "base.json", "extra"],
            "inspect: unexpected argument 'extra'\n".to_string(),
        ),
        (
            vec!["--merge", "0.json", "--baseline", "base.json", "1.json"],
            "inspect: unexpected argument '1.json'\n".to_string(),
        ),
    ];
    let mut mismatches = Vec::new();
    for (args, expected) in cases {
        let run = run_cli(&dir, &args, Stdio::piped(), Stdio::piped());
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
fn line_shift_is_existing_and_exits_zero() {
    let baseline = tsc_at(1, "Bad");
    let current = tsc_at(5, "Bad");
    let (run, report) = merged_json(std::slice::from_ref(&current), &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""), "{report}");
    assert_eq!(report["state"], json!("findings"));
    assert_eq!(report["coverage"], json!("complete"));
    assert_eq!(status_of(&report, "Bad"), &json!("existing"));
    assert_eq!(evidence_status(&report, "Bad", "tsc"), &json!("existing"));
    assert_eq!(
        report["baseline"],
        json!({"resolved": [], "unverified": []})
    );
    let text = merge_with(&[current], Some(&baseline), "text");
    assert_eq!((text.code, text.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        "Existing findings:\n  1 error, 0 warning, 0 info, 0 unknown (1 existing findings)\nTotal: 1 findings (0 new, 1 existing, 0 unbaselined); state findings, coverage complete; baseline 0 resolved, 0 unverified\n"
    );
}

#[test]
fn new_resolved_moved_and_changed_messages() {
    let baseline = engine_report(
        "eslint",
        "src/a.ts\n  1:2  error  One  rule-a\n\nsrc/b.ts\n  2:2  error  Two  rule-b\n",
        1,
    );
    let current = engine_report(
        "eslint",
        "src/a.ts\n  1:9  error  One  rule-a\n  3:1  error  Changed  rule-a\n\nsrc/c.ts\n  7:1  error  One  rule-a\n",
        1,
    );
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "One"), &json!("existing"));
    assert_eq!(status_of(&report, "Changed"), &json!("new"));
    assert_eq!(
        report["baseline"]["resolved"],
        json!([{
            "engine": "eslint", "package": ".", "severity": "error",
            "rule": "rule-b", "message": "Two",
            "location": location("src/b.ts", Some(2), Some(2), "utf16"),
            "classification": "source", "fallback": null,
            "status": "resolved"
        }])
    );
    assert_eq!(report["baseline"]["unverified"], json!([]));
    assert_eq!(
        baseline_status(&report, "eslint", "Two"),
        &json!("resolved")
    );
    let moved = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["location"]["file"] == json!("src/c.ts"))
        .unwrap();
    assert_eq!(moved["status"], json!("new"));
}

#[test]
fn three_against_two_duplicates_pair_same_line_then_order() {
    let baseline = engine_report(
        "vp-lint",
        "src/a.ts:2:1 warning Same (rule-a)\nsrc/a.ts:5:1 warning Same (rule-a)\n",
        1,
    );
    let three = engine_report(
        "vp-lint",
        "src/a.ts:2:1 warning Same (rule-a)\nsrc/a.ts:5:1 warning Same (rule-a)\nsrc/a.ts:9:1 warning Same (rule-a)\n",
        1,
    );
    let (run, report) = merged_json(&[three], &baseline);
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (Some(1), ""),
        "three against two"
    );
    let statuses: Vec<(&Value, &Value)> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| (&item["location"]["line"], &item["evidence"][0]["status"]))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (&json!(2), &json!("existing")),
            (&json!(5), &json!("existing")),
            (&json!(9), &json!("new")),
        ]
    );

    // The same-line pair wins over line order; the other current item pairs
    // with the lower remaining baseline line.
    let baseline = engine_report(
        "vp-lint",
        "src/a.ts:5:1 warning Same (rule-a)\nsrc/a.ts:9:1 warning Same (rule-a)\n",
        1,
    );
    let current = engine_report(
        "vp-lint",
        "src/a.ts:2:1 warning Same (rule-a)\nsrc/a.ts:9:1 warning Same (rule-a)\n",
        1,
    );
    let (_, report) = merged_json(&[current], &baseline);
    let statuses: Vec<(&Value, &Value)> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| (&item["location"]["line"], &item["status"]))
        .collect();
    assert_eq!(
        statuses,
        vec![
            (&json!(2), &json!("existing")),
            (&json!(9), &json!("existing"))
        ]
    );
}

#[test]
fn engine_added_removed_and_package_added_use_coverage() {
    let baseline = workspace_report(&["a"]);
    let current = workspace_report(&["a", "b"]);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    let by_package = |package: &str| {
        report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["package"] == json!(package))
            .unwrap()
    };
    assert_eq!(by_package("apps/a")["status"], json!("existing"));
    assert_eq!(by_package("apps/b")["status"], json!("unbaselined"));

    // Added engine.
    let baseline = engine_report("tsc", "", 0);
    let current = engine_report("eslint", "src/a.ts\n  1:1  error  Bad  rule-a\n", 1);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "Bad"), &json!("unbaselined"));

    // Removed engine.
    let baseline = tsc_at(1, "Bad");
    let current = engine_report("eslint", "", 0);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(baseline_status(&report, "tsc", "Bad"), &json!("unverified"));
}

#[test]
fn incomplete_missing_and_failed_runs_on_either_side() {
    let partial = |line: u64| {
        engine_report(
            "fallow-dupes",
            &format!(
                "{{\"kind\":\"dupes\",\"clone_groups\":[{{\"instances\":[{{\"file\":\"src/a.ts\",\"start_line\":{line},\"start_col\":0}}]}}],\"workspace_diagnostics\":[{{\"path\":\"node_modules\",\"kind\":\"node-modules-missing\",\"degrades_analysis\":true}}]}}\n"
            ),
            0,
        )
    };
    // Matched items stay existing even when the baseline was incomplete, and
    // incomplete current coverage still exits 1.
    let (run, report) = merged_json(&[partial(2)], &partial(1));
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "duplicate code"), &json!("existing"));
    assert_eq!(report["coverage"], json!("partial"));

    // Unmatched current item against an incomplete baseline is unbaselined,
    // and the unmatched baseline item is unverified because current is partial.
    let baseline = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let mut incomplete_baseline = serde_json::from_slice::<Value>(&baseline).unwrap();
    incomplete_baseline["results"][0]["coverage"] = json!("partial");
    incomplete_baseline["coverage"] = json!("partial");
    incomplete_baseline["results"][0]["state"] = json!("partial");
    incomplete_baseline["state"] = json!("partial");
    let incomplete_baseline = format!("{incomplete_baseline}\n").into_bytes();
    let current = engine_report("eslint", "src/a.ts\n  1:1  error  New  rule-a\n", 1);
    let mut incomplete_current: Value = serde_json::from_slice(&current).unwrap();
    incomplete_current["results"][0]["coverage"] = json!("partial");
    incomplete_current["coverage"] = json!("partial");
    incomplete_current["results"][0]["state"] = json!("partial");
    incomplete_current["state"] = json!("partial");
    let incomplete_current = format!("{incomplete_current}\n").into_bytes();
    let (run, report) = merged_json(&[incomplete_current], &incomplete_baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "New"), &json!("unbaselined"));
    assert_eq!(
        baseline_status(&report, "eslint", "Old"),
        &json!("unverified")
    );

    // Missing and failed current runs keep exits 3 and 4, with baseline
    // findings unverified.
    let baseline = engine_report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2);
    let (run, report) = merged_json(&[missing_report("tsrs")], &baseline);
    assert_eq!(run.code, Some(3), "{report}");
    assert_eq!(report["state"], json!("missing"));
    assert_eq!(
        baseline_status(&report, "tsrs", "Bad"),
        &json!("unverified")
    );

    // A current finding against a missing baseline result is unbaselined.
    let baseline = missing_report("tsrs");
    let current = engine_report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!(run.code, Some(1), "{report}");
    assert_eq!(status_of(&report, "Bad"), &json!("unbaselined"));

    // A current finding against a failed baseline result is unbaselined.
    let baseline = engine_report("eslint", "crash\n", 2);
    let current = engine_report("eslint", "src/a.ts\n  1:1  error  Bad  rule-a\n", 1);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!(run.code, Some(1), "{report}");
    assert_eq!(status_of(&report, "Bad"), &json!("unbaselined"));

    // A current failed run keeps exit 4, with baseline findings unverified.
    let current_failed = engine_report("eslint", "crash\n", 2);
    let baseline = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let (run, report) = merged_json(&[current_failed], &baseline);
    assert_eq!(run.code, Some(4), "{report}");
    assert_eq!(
        baseline_status(&report, "eslint", "Old"),
        &json!("unverified")
    );
}

#[test]
fn language_whole_file_and_ranges_control_new_and_unbaselined() {
    let baseline_whole = typos_report("docs/a.md", None, "recieve", 2);
    let current_range = typos_report("docs/a.md", Some("2:2"), "other", 2);
    let (run, report) = merged_json(&[current_range], &baseline_whole);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "other"), &json!("new"));

    let baseline_range = typos_report("docs/a.md", Some("2:2"), "recieve", 2);
    let current_other_range = typos_report("docs/a.md", Some("3:4"), "other", 2);
    let (run, report) = merged_json(&[current_other_range], &baseline_range);
    assert_eq!(run.code, Some(1));
    assert_eq!(status_of(&report, "other"), &json!("unbaselined"));

    let current_whole_other = typos_report("docs/a.md", None, "other", 2);
    let (run, report) = merged_json(&[current_whole_other], &baseline_range);
    assert_eq!(run.code, Some(1));
    assert_eq!(status_of(&report, "other"), &json!("unbaselined"));

    // Resolved when current complete coverage covers the same range or the
    // whole file; unverified when current only covers a different range.
    let current_same_clean = typos_report("docs/a.md", Some("2:2"), "recieve", 0);
    let (run, report) = merged_json(std::slice::from_ref(&current_same_clean), &baseline_range);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        baseline_status(&report, "typos", "recieve"),
        &json!("resolved")
    );
    let current_whole_clean = typos_report("docs/a.md", None, "recieve", 0);
    let (run, report) = merged_json(&[current_whole_clean], &baseline_range);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        baseline_status(&report, "typos", "recieve"),
        &json!("resolved")
    );
    let current_other_clean = typos_report("docs/a.md", Some("3:4"), "recieve", 0);
    let (run, report) = merged_json(&[current_other_clean], &baseline_range);
    assert_eq!(run.code, Some(0));
    assert_eq!(
        baseline_status(&report, "typos", "recieve"),
        &json!("unverified")
    );
}

#[test]
fn mixed_statuses_in_one_merged_finding() {
    let baseline = tsc_at(1, "Bad");
    let tsc = tsc_at(1, "Bad");
    let tsrs = engine_report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2);
    let (run, report) = merged_json(&[tsc, tsrs], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(0), ""));
    assert_eq!(report["findings"].as_array().unwrap().len(), 1);
    assert_eq!(report["findings"][0]["status"], json!("existing"));
    assert_eq!(evidence_status(&report, "Bad", "tsc"), &json!("existing"));
    assert_eq!(
        evidence_status(&report, "Bad", "tsrs"),
        &json!("unbaselined")
    );

    // New wins over unbaselined when there is no existing evidence.
    let baseline = engine_report("tsc", "", 0);
    let tsc = tsc_at(1, "Bad");
    let tsrs = engine_report("tsrs", "src/a.ts(1,2): error TS2322: Bad\n", 2);
    let (run, report) = merged_json(&[tsc, tsrs], &baseline);
    assert_eq!(run.code, Some(1));
    assert_eq!(report["findings"][0]["status"], json!("new"));
    assert_eq!(evidence_status(&report, "Bad", "tsc"), &json!("new"));
    assert_eq!(
        evidence_status(&report, "Bad", "tsrs"),
        &json!("unbaselined")
    );
}

#[test]
fn order_independence_and_baseline_position_give_the_same_bytes() {
    let baseline = engine_report("eslint", "src/a.ts\n  1:2  error  One  rule-a\n", 1);
    let tsc = tsc_at(1, "Bad");
    let typos = typos_report("docs/a.md", None, "recieve", 2);
    let first = merge_with(&[tsc.clone(), typos.clone()], Some(&baseline), "json");
    let scratch = Scratch::new();
    let dir = scratch.join("");
    write_file(&dir.join("a.json"), &typos);
    write_file(&dir.join("b.json"), &tsc);
    write_file(&dir.join("base.json"), &baseline);
    let second = run_cli(
        &dir,
        &[
            "--baseline",
            "base.json",
            "--merge",
            "a.json",
            "b.json",
            "--format",
            "json",
        ],
        Stdio::piped(),
        Stdio::piped(),
    );
    assert_eq!((first.code, first.stderr.as_str()), (Some(1), ""));
    assert_eq!(first.code, second.code);
    assert_eq!(first.stdout, second.stdout);
    assert_eq!(first.stderr, second.stderr);
    let report = parse_document(&first);
    assert_eq!(status_of(&report, "Bad"), &json!("unbaselined"));
    assert_eq!(status_of(&report, "recieve"), &json!("unbaselined"));
    assert_eq!(
        baseline_status(&report, "eslint", "One"),
        &json!("unverified")
    );
}

#[test]
fn text_strips_controls_and_json_keeps_them() {
    let baseline = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let current = engine_report(
        "eslint",
        "src/a.ts\n  1:1  error  New\u{202e}Msg\u{07}  rule-a\n",
        1,
    );
    let mut base_value: Value = serde_json::from_slice(&baseline).unwrap();
    base_value["findings"][0]["message"] = json!("Old\u{202e}\u{1b}[31mMsg\u{9b}");
    let baseline = format!("{base_value}\n").into_bytes();
    let (run, report) = merged_json(std::slice::from_ref(&current), &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(status_of(&report, "New\u{202e}Msg\u{07}"), &json!("new"));
    assert_eq!(
        report["baseline"]["resolved"][0]["message"],
        json!("Old\u{202e}\u{1b}[31mMsg\u{9b}")
    );
    let text = merge_with(&[current], Some(&baseline), "text");
    assert_eq!((text.code, text.stderr.as_str()), (Some(1), ""));
    let rendered = String::from_utf8(text.stdout).unwrap();
    for forbidden in ['\u{202e}', '\u{1b}', '\u{07}', '\u{9b}'] {
        assert!(
            !rendered.contains(forbidden),
            "{forbidden:?} in {rendered:?}"
        );
    }
    assert!(rendered.contains("NewMsg"), "{rendered:?}");
    assert!(rendered.contains("OldMsg"), "{rendered:?}");
}

#[test]
fn first_adoption_and_only_existing_findings_exit_zero() {
    // First adoption with old findings not in the baseline.
    let baseline = engine_report("tsc", "", 0);
    let current = tsc_at(1, "Bad");
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!(run.code, Some(1));
    assert_eq!(status_of(&report, "Bad"), &json!("new"));

    // Old findings all still present: existing alone exits 0.
    let baseline = tsc_at(1, "Bad");
    let current = tsc_at(7, "Bad");
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!(run.code, Some(0));
    assert_eq!(status_of(&report, "Bad"), &json!("existing"));

    // A run with one existing and one resolved old finding exits 0.
    let baseline = engine_report(
        "eslint",
        "src/a.ts\n  1:1  error  Keep  rule-a\n  2:1  error  Gone  rule-b\n",
        1,
    );
    let current = engine_report("eslint", "src/a.ts\n  1:1  error  Keep  rule-a\n", 1);
    let (run, report) = merged_json(&[current], &baseline);
    assert_eq!(run.code, Some(0));
    assert_eq!(status_of(&report, "Keep"), &json!("existing"));
    assert_eq!(
        baseline_status(&report, "eslint", "Gone"),
        &json!("resolved")
    );
}

#[test]
fn comparison_fields_are_ignored_when_a_report_is_read_again() {
    let baseline = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let current = engine_report("eslint", "src/a.ts\n  1:1  error  New  rule-a\n", 1);
    let with_baseline = merge_with(std::slice::from_ref(&current), Some(&baseline), "json");
    assert_eq!(with_baseline.code, Some(1));
    let compared = parse_document(&with_baseline);
    assert_eq!(compared["findings"][0]["status"], json!("new"));

    // Merging a compared report alone without a baseline matches merging the
    // plain report.
    let compared_bytes = with_baseline.stdout.clone();
    let merged_again = merge_with(&[compared_bytes], None, "json");
    let plain = merge_with(std::slice::from_ref(&current), None, "json");
    assert_eq!(merged_again.code, plain.code);
    assert_eq!(merged_again.stdout, plain.stdout);

    // Feeding the compared report back as an input recomputes the same
    // comparison from its evidence.
    let recomputed = merge_with(
        std::slice::from_ref(&with_baseline.stdout),
        Some(&baseline),
        "json",
    );
    assert_eq!(recomputed.code, with_baseline.code);
    assert_eq!(recomputed.stdout, with_baseline.stdout);
    // As a baseline it is read too, ignoring its comparison fields.
    let as_baseline = merge_with(&[current], Some(&with_baseline.stdout), "json");
    assert_eq!(
        (as_baseline.code, as_baseline.stderr.as_str()),
        (Some(0), "")
    );
}

#[test]
fn baseline_text_renders_sections_and_total() {
    let baseline = engine_report(
        "eslint",
        "src/a.ts\n  1:1  error  Keep  rule-a\n  2:1  error  Gone  rule-b\n",
        1,
    );
    let current = engine_report(
        "eslint",
        "src/a.ts\n  1:1  error  Keep  rule-a\n  3:1  error  NewOne  rule-c\n",
        1,
    );
    let run = merge_with(&[current], Some(&baseline), "text");
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(
        String::from_utf8(run.stdout).unwrap(),
        "\
New and unbaselined findings:
  src/a.ts:3:1: error rule-c (eslint) [new]
    NewOne
Existing findings:
  1 error, 0 warning, 0 info, 0 unknown (1 existing findings)
Resolved baseline findings:
  src/a.ts:2:1: error rule-b (eslint)
    Gone
Total: 2 findings (1 new, 1 existing, 0 unbaselined); state findings, coverage complete; baseline 1 resolved, 0 unverified
"
    );
}

#[test]
fn report_files_of_one_run_together_stay_within_64_mib() {
    const MIB: usize = 1024 * 1024;
    let scratch = Scratch::new();
    let dir = scratch.join("");
    let valid = engine_report("tsc", "", 0);
    let mut padded = valid.clone();
    padded.resize(34 * MIB, b' ');
    write_file(&dir.join("0.json"), &padded);
    write_file(&dir.join("baseline.json"), &padded);
    let run = run_cli(
        &dir,
        &[
            "--merge",
            "0.json",
            "--baseline",
            "baseline.json",
            "--format",
            "json",
        ],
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
            "inspect: cannot read report 'baseline.json': reports exceed 64 MiB in total\n"
        )
    );
}

#[test]
fn related_files_and_package_are_part_of_the_match_key() {
    let dupes = |instances: &str| {
        engine_report(
            "fallow-dupes",
            &format!("{{\"kind\":\"dupes\",\"clone_groups\":[{{\"instances\":[{instances}]}}]}}\n"),
            0,
        )
    };
    let ab = dupes("{\"file\":\"src/a.ts\",\"start_line\":1,\"start_col\":0},{\"file\":\"src/b.ts\",\"start_line\":2,\"start_col\":0}");
    let ac = dupes("{\"file\":\"src/a.ts\",\"start_line\":1,\"start_col\":0},{\"file\":\"src/c.ts\",\"start_line\":2,\"start_col\":0}");
    let (run, report) = merged_json(&[ac], &ab);
    assert_eq!(run.code, Some(1));
    assert_eq!(status_of(&report, "duplicate code"), &json!("new"));
    assert_eq!(
        baseline_status(&report, "fallow-dupes", "duplicate code"),
        &json!("resolved")
    );
    assert_eq!(
        report["baseline"]["resolved"][0]["related"],
        json!([location("src/b.ts", Some(2), Some(0), "unknown")])
    );

    let ab2 = dupes("{\"file\":\"src/a.ts\",\"start_line\":1,\"start_col\":0},{\"file\":\"src/b.ts\",\"start_line\":9,\"start_col\":0}");
    let (run, report) = merged_json(&[ab2], &ab);
    assert_eq!(run.code, Some(0));
    assert_eq!(status_of(&report, "duplicate code"), &json!("existing"));

    // Locationless fallback moved from packages apps/a to apps/b.
    let mut baseline: Value = serde_json::from_slice(&workspace_report(&["a"])).unwrap();
    baseline["results"][0]["state"] = json!("findings");
    baseline["results"][0]["coverage"] = json!("unknown");
    baseline["state"] = json!("findings");
    baseline["coverage"] = json!("unknown");
    baseline["findings"] = json!([{
        "engine": "tsc", "package": "apps/a", "severity": "unknown", "rule": null,
        "message": "unparsed engine output", "location": null, "classification": "unknown",
        "fallback": {"reason": "unparsed", "raw": "error TS9999: no location\n"}
    }]);
    let mut current: Value = serde_json::from_slice(&workspace_report(&["b"])).unwrap();
    current["results"][0]["state"] = json!("findings");
    current["results"][0]["coverage"] = json!("unknown");
    current["state"] = json!("findings");
    current["coverage"] = json!("unknown");
    current["findings"] = json!([{
        "engine": "tsc", "package": "apps/b", "severity": "unknown", "rule": null,
        "message": "unparsed engine output", "location": null, "classification": "unknown",
        "fallback": {"reason": "unparsed", "raw": "error TS9999: no location\n"}
    }]);
    let (run, report) = merged_json(&[as_report(&current)], &as_report(&baseline));
    assert_eq!(run.code, Some(1));
    assert_eq!(
        status_of(&report, "unparsed engine output"),
        &json!("unbaselined")
    );
    assert_eq!(
        baseline_status(&report, "tsc", "unparsed engine output"),
        &json!("unverified")
    );
}

#[test]
fn existing_and_new_evidence_makes_a_new_finding_and_text_names_engines() {
    let baseline_eslint = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let baseline_vp = engine_report("vp-lint", "", 0);
    let (_, baseline) = merge(&[baseline_eslint, baseline_vp], 1);
    let baseline = as_report(&baseline);
    let current_eslint = engine_report("eslint", "src/a.ts\n  1:1  error  Old  rule-a\n", 1);
    let current_vp = engine_report("vp-lint", "src/a.ts:1:9 error NewVp (rule-a)\n", 1);
    let (run, report) = merged_json(&[current_eslint.clone(), current_vp.clone()], &baseline);
    assert_eq!((run.code, run.stderr.as_str()), (Some(1), ""));
    assert_eq!(report["findings"][0]["status"], json!("new"));
    assert_eq!(
        evidence_status(&report, "Old", "eslint"),
        &json!("existing")
    );
    assert_eq!(evidence_status(&report, "Old", "vp-lint"), &json!("new"));
    let text = merge_with(&[current_eslint, current_vp], Some(&baseline), "text");
    assert_eq!((text.code, text.stderr.as_str()), (Some(1), ""));
    assert_eq!(
        String::from_utf8(text.stdout).unwrap(),
        "\
New and unbaselined findings:
  src/a.ts:1:1: error rule-a (eslint, vp-lint) [new]
    Old
    vp-lint: NewVp
    status: eslint existing, vp-lint new
Total: 1 findings (1 new, 0 existing, 0 unbaselined); state findings, coverage complete; baseline 0 resolved, 0 unverified
"
    );
}

#[test]
fn sections_keep_plain_order_with_interleaved_statuses_and_sorted_baseline() {
    let baseline = engine_report("eslint", "", 0);
    let current_typos = typos_report("docs/a.md", None, "recieve", 2);
    let current_eslint = engine_report(
        "eslint",
        "tests/a.test.ts\n  1:1  error  TestMsg  rule-t\n\nsrc/a.ts\n  1:1  error  SourceMsg  rule-s\n",
        1,
    );
    let (run, report) = merged_json(&[current_typos.clone(), current_eslint.clone()], &baseline);
    assert_eq!(run.code, Some(1));
    let order: Vec<(&Value, &Value)> = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| (&item["message"], &item["status"]))
        .collect();
    assert_eq!(
        order,
        vec![
            (&json!("recieve"), &json!("unbaselined")),
            (&json!("SourceMsg"), &json!("new")),
            (&json!("TestMsg"), &json!("new")),
        ]
    );
    let text = merge_with(
        &[current_typos, current_eslint.clone()],
        Some(&baseline),
        "text",
    );
    assert_eq!((text.code, text.stderr.as_str()), (Some(1), ""));
    let rendered = String::from_utf8(text.stdout).unwrap();
    let docs = rendered.find("docs/a.md:1:3").unwrap();
    let source = rendered.find("src/a.ts:1:1").unwrap();
    let test = rendered.find("tests/a.test.ts:1:1").unwrap();
    assert!(docs < source && source < test, "{rendered}");

    let mut base: Value = serde_json::from_slice(&engine_report(
        "eslint",
        "src/z.ts\n  2:1  error  SourceOld  rule-z\n\ntests/a.test.ts\n  1:1  error  TestOld  rule-t\n",
        1,
    ))
    .unwrap();
    let findings = base["findings"].as_array().unwrap().clone();
    base["findings"] = json!([findings[1].clone(), findings[0].clone()]);
    let baseline = format!("{base}\n").into_bytes();
    let clean = engine_report("eslint", "", 0);
    let (run, report) = merged_json(std::slice::from_ref(&clean), &baseline);
    assert_eq!(run.code, Some(0));
    let resolved: Vec<&Value> = report["baseline"]["resolved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["message"])
        .collect();
    assert_eq!(resolved, vec![&json!("SourceOld"), &json!("TestOld")]);
    let text = merge_with(&[clean], Some(&baseline), "text");
    let rendered = String::from_utf8(text.stdout).unwrap();
    let source = rendered.find("SourceOld").unwrap();
    let test = rendered.find("TestOld").unwrap();
    assert!(source < test, "{rendered}");
}
