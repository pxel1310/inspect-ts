//! Command-line arguments and the help text.

use std::ffi::OsString;

use crate::engines::Engine;
use crate::runner::{all, SingleOptions};

pub(crate) const HELP: &str = r#"inspect - read-only TypeScript/Node diagnostics with local engines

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

// Options that select or run an engine, so `--merge` rejects them.
const ENGINE_OPTIONS: [&str; 7] = [
    "--target",
    "--engine",
    "--file",
    "--range",
    "--tool",
    "--jar",
    "--language",
];

// Options that `--all` rejects.
const ALL_CONFLICTS: [&str; 6] = [
    "--engine",
    "--tool",
    "--range",
    "--jar",
    "--merge",
    "--baseline",
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Text,
    Json,
}

/// One validated combination of options.
pub(crate) enum Invocation {
    Help,
    All {
        target: OsString,
        options: all::Options,
    },
    Merge {
        reports: Vec<OsString>,
        baseline: Option<OsString>,
        format: Format,
    },
    Single {
        target: OsString,
        options: SingleOptions,
    },
}

/// Parses the arguments after the program name.
///
/// `--help` takes effect as soon as it is read, before later arguments are checked.
pub(crate) fn parse(args: impl Iterator<Item = OsString>) -> Result<Invocation, String> {
    let mut args = args.peekable();
    let mut target = None;
    let mut engine = Engine::Tsc;
    let mut tool = None;
    let mut range = None;
    let mut jar = None;
    let mut format = Format::Text;
    let mut reports: Option<Vec<OsString>> = None;
    let mut baseline = None;
    let mut engine_option = None;
    let mut all = false;
    let mut all_conflict = None;
    let mut tools = None;
    let mut state = None;
    let mut save_baseline = false;
    let mut files = Vec::new();
    let mut languages = Vec::new();
    while let Some(arg) = args.next() {
        engine_option = engine_option.or(ENGINE_OPTIONS.into_iter().find(|name| arg == *name));
        all_conflict = all_conflict.or(ALL_CONFLICTS.into_iter().find(|name| arg == *name));
        let mut value = |missing: &str| args.next().ok_or_else(|| missing.to_string());
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(Invocation::Help),
            Some("--target") => target = Some(value("--target requires a directory")?),
            Some("--all") => all = true,
            Some("--tools") => tools = Some(value("--tools requires a directory")?),
            Some("--state") => state = Some(value("--state requires a directory")?),
            Some("--save-baseline") => save_baseline = true,
            Some("--engine") => {
                let name = value("--engine requires tsc, tsrs, eslint, vp-lint, vp-fmt, fallow-dupes, fallow-dead-code, fallow-complexity, typos, harper, or languagetool")?;
                engine = name.to_str().and_then(Engine::parse).ok_or_else(|| {
                    format!(
                        "unsupported engine '{}' (expected tsc, tsrs, eslint, vp-lint, vp-fmt, fallow-dupes, fallow-dead-code, fallow-complexity, typos, harper, or languagetool)",
                        name.to_string_lossy()
                    )
                })?;
            }
            Some("--tool") => tool = Some(value("--tool requires an absolute executable path")?),
            Some("--file") => files.push(value("--file requires a target-relative file path")?),
            Some("--range") => range = Some(value("--range requires START:END")?),
            Some("--jar") => jar = Some(value("--jar requires an absolute JAR path")?),
            Some("--language") => languages.push(value("--language requires a language code")?),
            Some("--merge") => {
                let reports = reports.get_or_insert_with(Vec::new);
                while let Some(path) = args.next_if(|arg| !arg.as_encoded_bytes().starts_with(b"-"))
                {
                    reports.push(path);
                }
            }
            Some("--baseline") => {
                let report = value("--baseline requires a report file")?;
                if baseline.replace(report).is_some() {
                    return Err("--baseline may be given only once".to_string());
                }
            }
            Some("--format") => {
                let name = value("--format requires text or json")?;
                format = match name.to_str() {
                    Some("text") => Format::Text,
                    Some("json") => Format::Json,
                    _ => {
                        return Err(format!(
                            "invalid --format '{}' (expected text or json)",
                            name.to_string_lossy()
                        ))
                    }
                };
            }
            Some(other) if !other.starts_with('-') => {
                return Err(format!("unexpected argument '{other}'"))
            }
            _ => return Err(format!("unknown option '{}'", arg.to_string_lossy())),
        }
    }

    let missing_target = || "missing required --target <DIR>".to_string();
    if all {
        if let Some(option) = all_conflict {
            return Err(format!("--all cannot be combined with {option}"));
        }
        return Ok(Invocation::All {
            target: target.ok_or_else(missing_target)?,
            options: all::Options {
                tools,
                state,
                save_baseline,
                files,
                languages,
                json_format: format == Format::Json,
            },
        });
    }
    if tools.is_some() || state.is_some() || save_baseline {
        return Err(
            "--tools, --state, and --save-baseline are only supported with --all".to_string(),
        );
    }
    if let Some(reports) = reports {
        if let Some(option) = engine_option {
            return Err(format!("--merge cannot be combined with {option}"));
        }
        if reports.is_empty() {
            return Err("--merge requires at least one report file".to_string());
        }
        return Ok(Invocation::Merge {
            reports,
            baseline,
            format,
        });
    }
    if baseline.is_some() {
        return Err("--baseline is only supported with --merge".to_string());
    }
    Ok(Invocation::Single {
        target: target.ok_or_else(missing_target)?,
        options: SingleOptions {
            engine,
            tool,
            // Only `--all` accepts repeated documents; here the last value wins.
            file: files.pop(),
            range,
            jar,
            language: languages.pop(),
            format,
        },
    })
}
