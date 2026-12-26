# inspect

`inspect` is a read-only command-line tool that reports type, lint, formatting, code quality, and prose findings for TypeScript and Node.js projects. It runs the engines you already have installed, reports their results with consistent states and exit codes, and never writes to the target or applies fixes.

## Key capabilities

- **Types:** `tsc` (the default and the reference) and `tsrs`.
- **Lint:** `eslint` and `vp-lint`, with the project's own rules.
- **Formatting:** `vp-fmt` lists unformatted files without rewriting them.
- **Code quality:** Fallow checks for duplicates, dead code, and complexity (`fallow-dupes`, `fallow-dead-code`, and `fallow-complexity`).
- **Prose:** `typos`, `harper`, and `languagetool` on a file you select.
- **Combined runs:** `--all` runs every applicable engine except the opt-in `tsrs` and merges the reports.
- **Reports for scripts and CI:** versioned JSON, baseline comparison, and documented [exit codes](#exit-codes).
- **Workspaces:** package discovery from `package.json` `workspaces` and `pnpm-workspace.yaml`.

Missing, failed, or incomplete engine runs are never reported as clean.

## Installation

You need a stable Rust toolchain with Cargo and a Unix-like system. Install from GitHub:

```bash
cargo install --git https://github.com/pxel1310/inspect-ts
```

Or, from the root of a local clone, build the release binary at `target/release/inspect`:

```bash
cargo build --release
```

The examples below expect `inspect` on your `PATH`.

`inspect` doesn't install engines. Project engines must be installed under the target, and language engines need explicit trusted paths. See [Trust boundary and read-only behavior](#trust-boundary-and-read-only-behavior) before you inspect a project.

## Quick path

1. Check the types of a project with the default engine, `tsc`:

   ```bash
   inspect --target /path/to/project
   ```

2. Opt into the Rust engine for a workspace:

   ```bash
   inspect --target /path/to/workspace --engine tsrs
   ```

3. Opt into a local lint or formatting check engine for a package or workspace:

   ```bash
   inspect --target /path/to/project --engine eslint
   inspect --target /path/to/workspace --engine vp-lint
   inspect --target /path/to/workspace --engine vp-fmt
   ```

4. Opt into a Fallow quality engine for duplicates, dead code, or complexity:

   ```bash
   inspect --target /path/to/project --engine fallow-dupes
   inspect --target /path/to/project --engine fallow-dead-code --tool /opt/fallow
   inspect --target /path/to/workspace --engine fallow-complexity
   ```

5. Check selected prose in a document or explicit source range:

   ```bash
   inspect --target /path/to/project --engine typos --file src/a.ts --range 4:6 --tool /opt/typos
   inspect --target /path/to/project --engine harper --file docs/guide.md --tool /opt/harper-cli
   inspect --target /path/to/project --engine languagetool --file docs/es.md --tool /opt/jdk/bin/java --jar /opt/languagetool-commandline.jar --language es
   ```

6. Read the reported status and exit code. The default engine is `tsc`; every other engine runs only when selected.

7. Emit the versioned JSON report:

   ```bash
   inspect --target /path/to/project --format json
   ```

## Options and output

```text
inspect --target <DIR> [--engine <tsc|tsrs|eslint|vp-lint|vp-fmt|fallow-dupes|fallow-dead-code|fallow-complexity>] [--tool <PATH>] [--format <text|json>]
inspect --target <DIR> --engine <typos|harper|languagetool> --file <REL> [--range <START:END>] [--tool <PATH>] [--jar <PATH>] [--language <CODE>] [--format <text|json>]
inspect --merge <REPORT>... [--baseline <REPORT>] [--format <text|json>]
inspect --all --target <DIR> [--tools <DIR>] [--file <REL> --language <en|es>]... [--state <DIR>] [--save-baseline] [--format <text|json>]
```

`--target` is required and names the trusted package or workspace root. `--help` prints usage and exit codes. `--format text` is the default and preserves existing text output; `--format json` selects the versioned report. `--tool` takes an absolute trusted executable for a Fallow engine or language engine and skips local `.bin` lookup; relative paths, missing files, and use with another engine are usage errors (exit 2).

For each package, type engines run with `-p tsconfig.json --noEmit --pretty false --incremental --tsBuildInfoFile <path>` in the package directory. It prints a status line to stdout, forwards the engine stdout after that line, and forwards engine stderr to stderr.

Lint engines run in each package directory with existing rules and no fixes: `eslint` runs its local binary as `eslint .`, and `vp-lint` runs the local `vp` binary as `vp lint .`. `--engine vp-lint` requires the local `node_modules/.bin/vp` binary; when that binary is missing, `inspect` reports the missing local engine `vp` with exit 3 rather than rejecting the engine option. Lint engines keep existing rules, never fix, and forward original stdout and stderr unchanged.

At exit 0, `eslint` is clean when stdout has no visible output; informational stderr such as a Node `ExperimentalWarning` does not turn a clean run into findings, and warnings on stdout remain findings. `vp-lint` is clean when stdout is empty or contains only its zero summary (`Found 0 warnings and 0 errors.`) and timing line, with ANSI codes, plural files, or threads accepted; findings before that summary are never masked. Empty `vp-lint` output at exit 0 is accepted as clean, so suppressed output cannot be distinguished from a clean run. Exit 1 is findings only when stdout has diagnostic output and stderr has no failure text; empty exit 1, stderr-only errors, and `Error:` or `SyntaxError:` output are engine failures. Contradictory failure output is not accepted as findings or clean.

`vp-fmt` checks formatting with the same local `vp` binary, as `vp fmt --check .` in each package directory. It never passes `--write`. At exit 0 it is clean when stdout is empty or contains only `Checking formatting...`, `All matched files use the correct format.`, and the timing line; informational stderr is forwarded and stays clean. Output that names at least one unformatted file at exit 0 or 1 is findings. Everything else is an engine failure (exit 4): exit 1 without an unformatted file, unexpected stdout at exit 0, failure text on stderr, and any other exit status. A stderr line that does not start with `note:` is failure text when it contains a word such as `error`, `failed`, `cannot`, `invalid`, or `not found`. A missing `vp` binary exits 3.

Fallow engines run in each package directory with native machine JSON and no cache. `fallow-dead-code` runs `fallow dead-code --format json --fail-on-issues --no-cache --root . --quiet`, `fallow-dupes` runs `fallow dupes` with the same flags, and `fallow-complexity` runs `fallow health --complexity` with the same flags. `inspect` validates each report as valid UTF-8 JSON before classifying it. When it classifies a report, it forwards the original Fallow stdout and stderr unchanged after its status line; on failure it writes a diagnostic to stderr and still forwards both original streams. Required fields are `kind` equal to `dupes` with a `clone_groups` array, `dead-code` with a `total_issues` unsigned integer, or `health` with a `findings` array. Missing or whitespace stdout, invalid UTF-8, malformed or truncated JSON, a non-object report, wrong kind, missing or invalid required fields, error envelopes, contradictory exit 1 with zero issues, signals, and other exit statuses are engine failures (exit 4). Valid non-empty issues at Fallow exit 0 or 1 are findings (`findings (exit 0)` or `findings (exit 1)`) and return CLI exit 1. The native JSON keeps file locations and Fallow's own diagnostics. Without `--tool`, `inspect` resolves `node_modules/.bin/fallow` from the package directory up to the target root. `--tool <PATH>` supplies an absolute trusted executable for a Fallow engine and skips local `.bin` lookup.

Fallow reports can carry `workspace_diagnostics` that degrade coverage, such as `node-modules-missing`, `source-parse-degraded`, or `no-source-files-analyzed`. A degrading diagnostic with no issues reports `partial (degraded coverage)` and returns CLI exit 1. A degrading diagnostic with issues reports `findings (exit N), partial (degraded coverage)` and returns CLI exit 1 without hiding the issues. Diagnostics that do not degrade analysis, such as `boundaries-not-configured`, leave a clean report as `clean`. A `no-source-files-analyzed` diagnostic is outright no analysis: it returns exit 4 with `no source files analyzed` and still forwards the original streams. A `dead-code` report that counts `total_issues` as 0 but has entries in a known issue array, or has a known issue field that is not an array, contradicts itself. `inspect` reports it as `partial (degraded coverage)` with CLI exit 1 and forwards the report. Only a complete, consistent report with no issues and no degrading diagnostics reports `clean` with exit 0.

Language prose engines inspect one selected target-relative file and write no target files. `--file <REL>` must be a relative path inside the target; absolute paths, `..`, and symlinks that resolve outside the target are usage errors (exit 2). Supported documents are `.md`, `.markdown`, and `.txt`; they check the whole file unless `--range <START:END>` selects lines. TypeScript and JavaScript sources (`.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`) require `--range` so comments and visible strings are selected explicitly; `inspect` does not scan all code as prose. Ranges are 1-based inclusive line numbers within the file; `START` and `END` accept ASCII digits only, so signed forms such as `+1:2` are rejected. Unsupported extensions, invalid ranges, non-UTF-8 files, invalid tool or JAR paths, and missing language options are usage errors (exit 2).

Language engines send only the selected UTF-8 text through stdin with fixed arguments. Typos runs `typos --isolated --format json -`, validates every JSON line, replaces `path` with the selected target-relative file, and rebases `line_num`; `byte_offset` stays a line-local byte offset and must fit the selected line bytes. Harper runs `harper-cli --no-color lint --quiet --format json --user-dict-path /dev/null --file-dict-path /dev/null`, validates the one-document JSON array, replaces `file`, rebases `line`, and adds the original leading Unicode scalar count to `span.char_start` and `span.char_end`; `span` must fit the selected Unicode scalar range, `column` stays a 1-based Unicode scalar column, and checked arithmetic rejects overflow. LanguageTool runs explicit Java as `java -jar <JAR> -l <CODE> --json -`; `--tool` must name Java and `--jar` must name the JAR, both absolute trusted paths. `--language` defaults to `es` and accepts ASCII letters, digits, and hyphens. LanguageTool JSON `offset` and `length` use UTF-16 code units; `inspect` adds the original leading UTF-16 count to match `offset` while preserving lengths. `context.offset` and `context.length` are excerpt-local within `context.text` (also UTF-16 code units), are not rebased, and are checked for bounds and overflow when context is present. Validated JSON is written compactly after rebasing; engine stderr is forwarded unchanged.

Typos exit 0 with empty stdout is `clean`; exit 2 with valid non-empty typo JSON lines is `findings (exit 2)` and CLI exit 1. Empty exit 2 output, invalid UTF-8 or JSON, invalid fields, output on exit 0, error text on a clean run, and other exit statuses are engine failures (exit 4). Harper exit 0 with a valid zero-lint report is `clean`; exit 1 with matching non-empty lints is `findings (exit 1)` and CLI exit 1. Invalid JSON, schema mismatches, out-of-range or overflowing spans, contradictory exit codes, and other exit statuses are failures (exit 4). LanguageTool exit 0 with a valid report and no matches is `clean`; matches are `findings (exit 0)` and CLI exit 1. `warnings.incompleteResults` true marks `partial (incomplete results)` or `findings (exit 0), partial (incomplete results)` and returns CLI exit 1 without hiding findings. Missing `warnings.incompleteResults` or `matches`, invalid or overflowing UTF-16 match/context offsets, malformed JSON, and nonzero exits are failures (exit 4). On failure, `inspect` writes its diagnostic to stderr and still forwards original engine stdout and stderr, so an unavailable or incomplete engine never reports false clean.

```text
apps/api [tsc]: clean
apps/api [tsc]: diagnostics (exit 1)
error TS2322: Type 'string' is not assignable.
apps/api [eslint]: findings (exit 0)
apps/api [fallow-dead-code]: findings (exit 1)
{"kind":"dead-code","total_issues":1}
apps/api [fallow-dupes]: findings (exit 0), partial (degraded coverage)
{"kind":"dupes","clone_groups":[{"instances":[]}]}
src/a.ts [typos]: findings (exit 2)
{"byte_offset":8,"corrections":["receive"],"line_num":4,"path":"src/a.ts","type":"typo","typo":"recieve"}
docs/es.md [languagetool]: partial (incomplete results)
{"matches":[],"warnings":{"incompleteResults":true}}
```

The status records the engine exit code, so `tsc` diagnostics (exit 1, or exit 2 with TS diagnostics) and `tsrs` diagnostics (exit 2) all return CLI exit 1. Lint and formatting findings, including those at exit 0, also return CLI exit 1 and never report `clean`. Fallow findings and partial Fallow coverage return CLI exit 1 with the native JSON on stdout and any gate explanation on stderr. Keep `tsc` as the reference when comparing results across packages or engines.

## JSON report

Pass `--format json` to replace engine stdout with one newline-terminated JSON document on stdout. Default `--format text` and no option keep existing text output. Stderr diagnostics and exit codes keep their meanings, with one addition: a JSON report, an `--all` or `--merge` text report, or a requested baseline that cannot be written exits 4. For a report, `inspect` prints one `inspect: cannot write report: <reason>` line to stderr. That includes a report piped into a command that closes the pipe early, because the report was not delivered. A single-engine `--format text` run ignores stdout write errors, so a closed pipe keeps its existing behavior. The single-engine report is read-only: it never writes a baseline or changes the target. `--all --save-baseline` writes only the stored baseline under `--state`.

Version 1 fields:

| Field | Meaning |
| --- | --- |
| `version` | `1`. |
| `engine` | Selected engine name. One engine runs per invocation. |
| `state` | `clean`, `findings`, `partial`, `missing`, or `failed`; precedence is `failed` > `missing` > `partial` > `findings` > `clean`. |
| `coverage` | `complete`, `partial`, or `unknown`; unknown wins. Missing, failed, and unparsed engine output are never clean. |
| `scope` | `packages` sorted package paths (`[]` for language engines), `file` selected target-relative file or null, and `range` `{start,end}` or null. |
| `results` | One entry per package, or one package-null entry for a language engine, with `package`, `state`, `coverage`, `engine_exit`, and `error`. |
| `findings` | Deterministically sorted normalized findings. |

Each finding carries `engine`, `package`, `severity` (`error`, `warning`, `info`, or `unknown`), `rule`, `message`, `location`, `classification`, and `fallback`. Locations are target-relative with `file`, `line`, `column`, and `column_unit`: `utf16` for TypeScript, ESLint, and LanguageTool; `byte` for Typos; `scalar` for Harper; and `unknown` for vp-lint, vp-fmt, and Fallow. `line` and `column` are null when the engine does not report them. Native column values are preserved: Fallow keeps `start_col` as reported, including zero-based values, and Typos reports the 1-based byte column. Classification is `test` for `test`, `tests`, or `__tests__` path segments and `.test` or `.spec` stems, `source` for other paths, and `unknown` when no location exists. Findings sort by package, file, line, column, severity, rule, message, and fallback raw text, with nulls first.

When findings are parsed, each nonblank line of `tsc`, `tsrs`, ESLint, vp-lint, or vp-fmt stdout ends up in one of three places: a structured finding, recognized noise that is dropped, or an unknown-severity fallback finding with the exact text in `fallback.raw`. Any fallback finding sets coverage to `unknown`, and a findings result with no findings never reports complete coverage. The nonblank stdout of a failed engine is kept whole, as one fallback finding with the exact text. The exception is `tsc` and `tsrs` at exit 0: the result is `clean` with `complete` coverage and no findings, whatever stdout says. Target paths resolve lexically, so absolute paths and `..` map to target-relative files. A diagnostic whose path escapes the target becomes fallback.

| Engine | Parsing rules |
| --- | --- |
| `tsc`, `tsrs` | Both stdout and stderr are read. Indented lines directly after a parsed diagnostic on the same stream join its `message`, separated by `\n` and without ANSI codes. A blank or unindented line ends the diagnostic. On stderr, only TypeScript diagnostics and their indented lines are read, including locationless ones such as `error TS18003`, which become fallback. Other stderr lines are informational. |
| `eslint` | An indented line that parses as an issue is an issue, whatever its message says. Only two footer shapes are noise: `✖ N problems (…)` and `N errors and M warnings potentially fixable with the `--fix` option.`, with singular or plural nouns. Every other line follows these rules. An unindented line is a file header only at the start of output or after a blank line, and only with a file extension, so files without one become fallback with their issues and coverage `unknown`. Other unindented lines are fallback: a message continuation keeps the current file, and a line after a blank line clears it. A header with no issues is fallback, and so is a header that escapes the target, together with its issues. The rule is the last column when it is a single rule ID after two or more spaces. `Parsing error:` messages have no rule. |
| `vp-lint` | Compact lines and graphical `×` or `⚠` headers with `╭─[file:line:col]` frames are read. Source, underline, help, and summary lines of a parsed diagnostic are noise. A graphical header has a rule only when the text before `: ` is one token. |
| `vp-fmt` | Each `<path>` or `<path> (<duration>)` line that names an existing file inside the target is one `warning` with the rule `format`, the message `file is not formatted`, and null `line` and `column`. The `Checking formatting...`, `Format issues found in above N files.`, and timing lines are noise. Every other line is fallback. |

ESLint stylish output does not mark where a message ends. A rule-less message that ends in two spaces and one word is read as having that word as its rule.

Fallow dead-code findings come only from known issue arrays, never metadata such as `next_steps`. A dead-code entry without its own `rule` or `message` takes them from the array key: `unused_files` gives the rule `unused-files` and the message `unused files`. The default message ends in `: <name>` for an entry with a `package_name` or `export_name`.

Some dead-code entries have no path of their own. Each is still one finding, read from `imported_from`, `locations`, `edges`, or else `files`: `location` is the first readable one and `related` lists the others. With `files`, the entry's `line` and `column` belong to the first file, and the other files have none.

Fallow dupes reads instance fields `file`, `start_line`, and `start_col`, and health reads `effective_severity` and `name`. An entry that has no readable path, or whose path escapes the target, sets coverage to `unknown`, as does a dead-code entry count that differs from `total_issues`. `inspect` then keeps the exact native report as a fallback finding next to the readable entries. A self-contradictory dead-code report also has state `partial`. A dupes clone group is one finding: `location` is its first readable instance, and the optional `related` array lists the other readable locations in native order. That finding is `test` only when every readable instance is a test.

An engine that closes stdin before consuming its input fails with `stdin closed before input was consumed` instead of reporting a clean run.

## All engines

`--all` runs every applicable engine for one target, merges their reports in memory, and prints one merged result. It changes nothing in the target, downloads nothing, and cannot be combined with `--engine`, `--tool`, `--jar`, `--range`, `--merge`, or `--baseline`.

Set the installed tools directory and the per-user state directory once for the examples in this section:

```bash
tools="$HOME/.local/opt/inspect-tools"
state="${XDG_STATE_HOME:-$HOME/.local/state}/inspect"
```

First run, before a baseline exists:

```bash
inspect --all --target . --tools "$tools" --state "$state" \
  --file docs/guide.md --language en --file docs/es.md --language es
```

Save the current run as the baseline for this target:

```bash
inspect --all --target . --tools "$tools" --state "$state" --save-baseline \
  --file docs/guide.md --language en --file docs/es.md --language es
```

Later runs compare with the saved baseline:

```bash
inspect --all --target . --tools "$tools" --state "$state" \
  --file docs/guide.md --language en --file docs/es.md --language es
```

For each package, `--all` runs `tsc`, then `eslint`, `vp-lint`, `vp-fmt`, and the three Fallow engines where the binary resolves. Fallow uses `<tools>/fallow` before local `.bin/fallow`. For each `--file` document it runs `typos` always, `harper` for `--language en`, and `languagetool` for `--language es` with the JAR in `<tools>/languagetool` and Java from `JAVA_HOME` or absolute `PATH` entries outside the target. A relative `JAVA_HOME` is made absolute against the invocation directory without resolving symlinks. The `java` path is resolved to its canonical file, which is rejected if it is inside the target. LanguageTool runs that canonical file with `argv[0]` set to the absolute path where `java` was found. If `java` is a script, its `$0` is the canonical path. No other engine searches `PATH`.

`--format json` keeps the merged document and adds `not_run`; state runs add `baseline` or `baseline_saved`.

Before any engine runs, `--all` reads and checks every `--file` document and every `package.json` of each discovered package and its ancestors inside the target. An unreadable or non-UTF-8 document, an unreadable or non-regular manifest, invalid JSON, a UTF-8 BOM, a non-object document, or a dependency section that is not an object exits 2 without starting engines. During an engine run, any error while preparing a checked document for a language engine becomes one `failed` result for that engine and file with the existing error message. That covers a document that disappears, becomes a directory, resolves outside the target, becomes a code file or a file with an unsupported extension, or becomes unreadable or invalid UTF-8, and a language tool that disappears between documents. stderr reports `inspect: file '<REL>': <error>`, and the run exits 4 while still printing the other engine results. Single-engine runs keep exit 2 for these errors.

Not covered: `tsrs` stays opt-in. Code files are rejected, and comments or strings in source files are not scanned. Only documents named with `--file` are checked; unselected documents are not inspected.

Engines that do not apply are listed in `not_run` with their engine, package or file, and reason. Text prints them under `Not run:` before `Incomplete:`. Package engines without a binary and language engines with no matching document stay in `not_run`, and `not_run` does not change the exit code. A missing or failed engine writes its diagnostic to stderr and does not stop the others. When a checked `package.json` of a package or an ancestor declares `eslint` or `vite-plus` and its binary does not resolve, that result is `missing` and exits 3. `vite-plus` covers both `vp-lint` and `vp-fmt`. A requested document whose language tool, `--tools` directory, or Java is unavailable becomes a `missing` result (exit 3) naming the cause. Missing tools under `--tools` are `binary not found`; without `--tools` they are `no --tools directory`; missing Java is `java not found`. A non-empty `JAVA_HOME` without an executable `<JAVA_HOME>/bin/java` gives `JAVA_HOME has no usable java: '<CANDIDATE>'` without falling back to `PATH`, and a Java candidate that resolves inside the target gives `JAVA_HOME must be outside the target: '<CANDIDATE>'`.

`--state <DIR>` must be an absolute directory outside the target, in a private location you control. A `--state` path typed with a `..` component is refused with exit 2 before filesystem access, and a symlink target's `..` after a missing component is refused rather than folded lexically. `--save-baseline` creates missing parents, the state directory, and one private target directory below it with mode 0700, then writes `baseline.json` with mode 0600. A run without `--save-baseline` creates nothing. With state and no stored baseline, JSON has `"baseline": null` and text adds `No baseline saved for this target.`.

With a stored baseline, later runs compare against it. `--all --save-baseline` exits 0 when coverage is complete, even with findings, and 1 otherwise; saving a baseline through `--merge` exits 1 when the report has findings. `--save-baseline` replaces the baseline atomically only when the run has no missing or failed engines; failed or missing runs announce `inspect: baseline not saved: failed results` or `inspect: baseline not saved: missing results`, leave the old baseline intact, and exit 4 or 3. A baseline write failure warns `inspect: cannot write baseline '<PATH>': <REASON>`, still prints the complete result, leaves the old baseline intact, and exits 4. If a save succeeds but the report cannot be written, stderr reports the write failure and then `inspect: baseline saved: '<PATH>'`, the saved baseline stays, and the run exits 4. A bad or invalid stored baseline is refused and left in place.

If the stored baseline has any result with incomplete coverage or state `partial`, `missing`, or `failed`, text adds `Baseline incomplete:` after `Incomplete:` (or first), and JSON adds `baseline.incomplete` entries with `engine`, `package`, `file`, `state`, `coverage`, `engine_exit`, and `error`, sorted by engine, package, and file. Complete baselines add neither; `--merge --baseline` uses the same fields.

The baseline is `baseline.json` inside one private target directory under `$state`. A killed save can leave a `.baseline-*.tmp` file in that directory; it is harmless and can be deleted. To remove a damaged baseline, list it with `find "$state" -name baseline.json -print`, then delete its private directory or the file before saving again.

Size limits: if the engine reports of one run exceed 64 MiB together in memory, `--all` exits 4 with `inspect: reports exceed 64 MiB in total` and writes no report. A JSON output over 64 MiB is not written (exit 4). `--save-baseline` refuses a stored baseline over 64 MiB before writing it with `inspect: cannot write baseline '<PATH>': larger than 64 MiB`, exits 4, still prints the complete result in text format, and leaves the previous baseline intact; JSON output still applies the 64 MiB output limit. A stored baseline over 64 MiB is rejected when read with exit 2.

## Agent skill and prompt

The skill in [`skill/SKILL.md`](skill/SKILL.md) tells an agent how to choose a target and documents, run `inspect --all`, and explain the result. The prompt template in [`prompts/inspect.md`](prompts/inspect.md) adds `/inspect [target or scope]`, which invokes that skill on the current workspace when you give no argument. Neither edits code or installs anything, and a baseline is saved only when you ask for it.

Install the binary, skill, and prompt at these user-level paths, where `<agent-prompts-dir>` is your agent's prompt-templates directory:

| Source | Installed path |
| --- | --- |
| `inspect` release binary | `~/.local/bin/inspect` |
| `skill/SKILL.md` | `~/.agents/skills/inspect/SKILL.md` |
| `prompts/inspect.md` | `<agent-prompts-dir>/inspect.md` |

`~/.local/bin` must be on `PATH`. The skill reads engines from `~/.local/opt/inspect-tools` and baselines from `~/.local/state/inspect`. Run `/reload` in an active session after you install or change either file.

## Merge reports

`--merge` reads version 1 JSON report files, including merged ones, and writes one combined result. It runs no engine, takes no `--target`, and changes no file.

Run two engines, save each report outside the target, and merge them. Each engine run exits 1 when it has findings, so don't chain these commands with `&&`.

```bash
reports=$(mktemp -d)
inspect --target /path/to/project --engine tsc --format json > "$reports/tsc.json"
inspect --target /path/to/project --engine eslint --format json > "$reports/eslint.json"
inspect --merge "$reports/tsc.json" "$reports/eslint.json"
```

`--merge` takes every following argument up to the next one that starts with `-`. It can't be combined with `--target`, `--engine`, `--file`, `--range`, `--tool`, `--jar`, or `--language`.

### Merged JSON

`--format json` writes one document with these fields. Merging it alone gives the same bytes, and so does any order or grouping of the same reports.

| Field | Meaning |
| --- | --- |
| `version`, `kind` | `1` and `merged`. |
| `state`, `coverage` | The highest value over all inputs, with the same precedence as in an engine report. |
| `inputs` | One entry per engine report, with `engine`, `state`, `coverage`, `scope`, and `results` as read. |
| `findings` | Merged findings: `engines`, `package`, `severity`, `rule`, `message`, `location`, `classification`, `fallback`, and `evidence`. |

`evidence` holds each engine's finding, with its own rule, message, severity, location, `related`, and any extra fields. The merged `severity` is the highest one, and `rule` is the canonical rule. The other merged fields come from the first engine in name order. Findings are ordered source first, then test, then unlocated.

### Baseline comparison

A stored baseline for `--merge` is a version 1 report file, single-engine or merged, kept outside the target under `${XDG_STATE_HOME:-$HOME/.local/state}`. Saving a baseline with findings exits 1, and a script using `set -e` must allow that status.

Save an initial baseline by redirecting a report:

```bash
state="${XDG_STATE_HOME:-$HOME/.local/state}/inspect"
baseline="$state/merge-baseline.json"
reports=$(mktemp -d)
mkdir -p "$state"
inspect --target . --engine tsc --format json > "$reports/tsc.json" || true
inspect --merge "$reports/tsc.json" --format json > "$baseline" || true
```

Pass the saved report with `--baseline <REPORT>`. The option takes one report, needs `--merge`, and may be given once. The baseline may name the same engine and scopes as the merge inputs.

```bash
state="${XDG_STATE_HOME:-$HOME/.local/state}/inspect"
baseline="$state/merge-baseline.json"
reports=$(mktemp -d)
inspect --target . --engine tsc --format json > "$reports/current.json" || true
# The last command is the CI check: its exit code decides the job.
inspect --merge "$reports/current.json" --baseline "$baseline"
```

Refresh the stored baseline only when the engine and merge exit 0 or 1. Missing or failed runs (3 or 4), usage errors, and failed merges leave the old baseline intact:

```bash
state="${XDG_STATE_HOME:-$HOME/.local/state}/inspect"
baseline="$state/merge-baseline.json"
reports=$(mktemp -d)
mkdir -p "$state"
status=0
inspect --target . --engine tsc --format json > "$reports/tsc.json" || status=$?
if [ "$status" -gt 1 ]; then exit "$status"; fi
tmp=$(mktemp "$state/merge-baseline.XXXXXX")
status=0
inspect --merge "$reports/tsc.json" --format json > "$tmp" || status=$?
if [ "$status" -le 1 ]; then
  mv "$tmp" "$baseline"
else
  rm -f "$tmp"
  exit "$status"
fi
```

Each evidence item gets a comparison status:

| Status | Meaning |
| --- | --- |
| `new` | The item is not in the baseline, and the baseline has a complete result for its engine and package, or a complete result for its engine and file whose scope is whole-file or matches the item's range. |
| `existing` | The item matches a baseline item, even when the baseline coverage is incomplete. |
| `unbaselined` | The item is not in the baseline, and the baseline lacks a complete covering result. |
| `resolved` | An unmatched baseline item has complete current coverage for its engine and package, or for its engine and file whose scope is whole-file or matches the baseline item's range. |
| `unverified` | An unmatched baseline item lacks complete current coverage. |

A merged finding is `new` if any evidence is new, `existing` if no evidence is new and any evidence is existing, and `unbaselined` otherwise. An existing finding of one engine plus an unbaselined finding of another on the same line and rule counts as existing.

JSON keeps every plain merged field, adds `status` to each finding and evidence item, and adds `baseline.resolved` and `baseline.unverified`. The comparison fields are ignored and recomputed when a report is read again by `--merge` or `--baseline`. An evidence `status` field in a merged input is dropped on read.

An incomplete baseline is listed in both formats. JSON adds `baseline.incomplete` entries with `engine`, `package`, `file`, `state`, `coverage`, `engine_exit`, and `error`, sorted by engine, package, and file. Text adds `Baseline incomplete:` after `Incomplete:` (or first) with the same result lines. Complete baselines add neither.

Items match per evidence item as a multiset by engine, package, canonical rule, file (null without a location), message (fallback raw text for fallbacks), and sorted related files. Matching ignores lines and columns. Equal items pair by the same line first, then in ascending line, column, and serialized text order.

A whole-file result covers items from any range, and a range result covers only items from the same range. Matching ignores lines and columns, so a new finding can read as existing when it equals a baseline finding in everything except line and column. The old finding was fixed and an identical one was added to the same file, or a ranged run finds on its lines the same text a whole-file baseline had elsewhere. Comparing whole files instead of ranges avoids the second case.

A changed message or a renamed file reads as a new finding plus a resolved baseline finding. Reports are not signed, so a baseline is only as trustworthy as the file you keep.

With a baseline, text shows new and unbaselined findings with their status and counts existing findings by severity. It then lists resolved and unverified baseline findings. The last line reports new, existing, and unbaselined finding counts, state and coverage, and resolved and unverified baseline counts.

Exit codes with a baseline are 3 for a missing engine and 4 for a failed engine, as without a baseline. Otherwise the exit is 0 when every merged finding is `existing` and coverage is complete, even when findings remain.

Any `new` or `unbaselined` finding or incomplete coverage exits 1. Resolved and unverified baseline findings never change the exit code.

### Merging rule and limits

Findings of different engines merge when their file, line, and canonical rule are equal. Columns and packages may differ. The canonical rule of the oxlint form `eslint(x)` is `x`, and of `typescript-eslint(x)` is `@typescript-eslint/x`.

- Only those two plugin forms are mapped. Other `plugin(rule)` names stay apart, even if ESLint reports the same problem.
- Two findings of one engine never merge. Neither do fallbacks, or findings without a location, line, or rule.
- When one engine has several findings for a line and rule, another engine's finding pairs with the one in the same column, or else in ascending column order.
- All reports must come from the same target. Paths are relative to the target and reports don't record it, so `inspect` can't check this.
- One engine is accepted in two inputs only when the scopes don't overlap: no shared package, and no shared file unless both reports name ranges that don't intersect.
- Each report must be a regular file, so pipes and devices are rejected. A report larger than 64 MiB is rejected as `larger than 64 MiB`; all report files of one run, including `--baseline`, together are at most 64 MiB and are checked while reading, so a file that crosses the total is rejected as `reports exceed 64 MiB in total` with exit 2. A report whose reported state, coverage, results, findings, or scope contradict one another is rejected as invalid. A language finding stays in its scope file and line range, and only a failed result's fallback finding may lack a location or line.
- A JSON output larger than 64 MiB is not written: `--merge` exits 4 with `inspect: cannot write report: larger than 64 MiB` and writes nothing to stdout.
- A report takes about 40 times its size in memory while it's merged, so a run near the 64 MiB input limit needs about 2.5 GiB.
- Integers in extra fields that don't fit 64 bits lose precision, and the last of two duplicate keys wins.
- A report nested too deeply to be merged and read back, more than about 120 levels, is rejected.

### Text output

Text is the default. `Incomplete:` lists the results that aren't complete, followed by `Source findings:`, `Test findings:`, and `Unlocated findings:`. Empty sections are omitted, and control characters and bidirectional controls (U+061C, U+200E, U+200F, U+202A to U+202E, and U+2066 to U+2069) from reports are removed from text; JSON keeps them exact. The last line counts findings by severity and gives the state and coverage. With `--baseline`, empty sections are also omitted from the baseline layout described above.

### Merge exit codes

The exit code follows the merged state: 0 `clean`, 1 `findings` or `partial`, 3 `missing`, and 4 `failed`. With `--baseline`, missing engines still exit 3 and failed engines exit 4, while existing findings with complete coverage exit 0 and new or unbaselined findings or incomplete coverage exit 1. A usage error, an unreadable or invalid report, or an overlap exits 2 with one `inspect:` line and no output. An overlap error removes the same characters from the package or file taken from a report, so it stays one line; report paths typed on the command line stay as typed. Output that can't be written exits 4.

## Exit codes

| Code | Meaning |
| --- | --- |
| `0` | All inspected packages or the selected language input are clean and complete. |
| `1` | An engine reported type diagnostics, lint findings, formatting findings, Fallow findings, language findings, or partial coverage. |
| `2` | Usage, target, discovery, or selected-input error. |
| `3` | A required local engine binary is missing for a package. |
| `4` | An engine failed: spawn error, binary outside the target root, invalid report, incomplete analysis, or an unexpected exit status. Also a JSON report, an `--all` or `--merge` text report, or a requested baseline that could not be written. |

Engine mapping: `tsc` exit 0 is clean, exit 1 is diagnostics, and exit 2 is diagnostics when stdout or stderr contains TS diagnostics (`error TS` followed by a digit); any other non-zero status is an engine failure. `tsrs` exit 0 is clean and exit 2 is diagnostics. Lint engines report clean at exit 0 when stdout has no findings: `eslint` has no visible stdout, and `vp-lint` has empty stdout or only its zero summary and timing lines. Informational stderr alone does not make findings. Exit 0 warnings on stdout are findings (`findings (exit 0)`). Exit 1 is findings (`findings (exit 1)`) only with visible diagnostic stdout and no failure text on stderr; empty exit 1, stderr-only errors, and `Error:` or `SyntaxError:` output are engine failures. Any other non-zero status is an engine failure. `vp-fmt` follows the same mapping, but its output at exit 0 or 1 is findings only when it names an unformatted file, and otherwise a failure unless it is clean. Fallow engines validate the native JSON schema, treat non-empty issues at exit 0 or 1 as findings, report degrading coverage as partial, and treat invalid reports, signals, and no-analysis reports as engine failures. Fallow exit 1 with zero issues is an engine failure (exit 4). A `dead-code` report with `total_issues` 0 and a nonempty or unreadable known issue array is partial (exit 1). Missing engines are reported separately from engine failures and findings.

## Discovery conventions

- A target without workspace declarations is one package when it contains `package.json` and `tsconfig.json`. Its display path is `.`.
- A workspace root declares members with `package.json` `workspaces` (an array, or an object with a `packages` array) or `pnpm-workspace.yaml` with a `packages:` block list. When both declare members, `inspect` uses the union of their patterns. A `pnpm-workspace.yaml` without a `packages:` key, such as one with only install settings, declares no members.
- Patterns support literal path segments, `*` within one segment, `**` for zero or more segments, and `!pattern` exclusions. Patterns are relative to the target root; absolute patterns and `..` are rejected. An exclusion removes the matching directory and its descendants; `!.` excludes only the workspace root package.
- Only directories with both `package.json` and `tsconfig.json` are inspected. Manifest symlinks must resolve inside the target root. `node_modules`, `.git`, and hidden directories are skipped. A workspace root is inspected only when a pattern matches it (for example `.`).
- Packages are inspected in sorted relative-path order.

## Trust boundary and read-only behavior

The target is trusted project code: its `tsconfig.json` and local engine binaries run with your user permissions. `inspect` executes only files under `<package>/node_modules/.bin` or an ancestor `node_modules/.bin` up to the target root, or an explicit absolute `--tool` with a Fallow or language engine. LanguageTool also takes an explicit absolute `--jar`. It never searches `PATH`, downloads tools, installs packages, uses a shell to launch engines, or changes global configuration. A resolved local binary must stay inside the target root. `tsrs` is resolved only from `node_modules/.bin/tsrs`; `eslint` resolves only `node_modules/.bin/eslint`, and `vp-lint` and `vp-fmt` resolve only `node_modules/.bin/vp`; Fallow engines resolve only `node_modules/.bin/fallow` unless `--tool` is given. `inspect` does not search transitive package locations or pnpm store paths. `--tool` is an explicit trust decision: it accepts only an absolute path; language engines require it and use only fixed engine arguments, selected stdin content, `--isolated` for Typos, explicit `/dev/null` Harper dictionaries, and explicit Java plus JAR paths for LanguageTool. No automatic PATH search, downloads, or fixes run. The one exception is Java for LanguageTool under `--all`, which resolves from `JAVA_HOME` or absolute `PATH` entries outside the target, as described in [All engines](#all-engines).

The CLI creates temporary build info in a unique directory in the system temporary directory, passes that path through `--incremental --tsBuildInfoFile`, and removes the directory after each engine run. The temporary base must resolve to a canonical absolute path outside the target root, so relative `TMPDIR` values are canonicalized and unresolvable values fail closed. `inspect` does not write build info, caches, or fixes into the target. If the system temporary directory resolves inside the target root, the run fails instead of writing there. Lint engines use no temporary files and run without fix flags. `vp-fmt` always runs with `--check`. Fallow engines use `--no-cache` and run without fix flags.

## Limitations

- Fallow runs per discovered package in that package's directory, so cross-package duplication and workspace-level dependency findings are not combined across packages.
- `inspect` validates Fallow's native JSON to classify results and, in `--format json` mode, extracts findings from known issue arrays. Default text output still forwards native JSON without rewriting it or hiding workspace diagnostics.
- Fallow thresholds and rules come from the package's Fallow configuration and Fallow's own defaults. `inspect` does not install missing `node_modules` or suppress Fallow diagnostics.
- Missing `node_modules`, degraded parses, and projects with no analyzed source files are reported visibly as partial or no-analysis results rather than complete clean runs.
- `fallow-complexity` runs the `health --complexity` section using the package's Fallow thresholds and Fallow's defaults.
- Language engines are bounded to UTF-8 `.md`, `.markdown`, `.txt`, and TypeScript/JavaScript files; other extensions are rejected. They do not parse TypeScript/JavaScript syntax to extract comments or strings, so a line range includes any code on those lines. Use a range containing only prose.
- Language engines have no automatic fixes, downloads, PATH lookup, language detection, or dependency installation. LanguageTool requires explicit trusted Java and JAR paths and supports no CLI wrapper path. `--language` defaults to `es`; pass another code explicitly when needed.
- Typos and Harper report no partial-coverage field; only LanguageTool `incompleteResults` is treated as partial. LanguageTool JSON has no file field, so its selected file appears in the status line; match UTF-16 offsets are rebased to the selected target file while `context.offset` and `context.length` stay local to `context.text`.
- Native JSON is validated and compactly reserialized after rebasing paths and locations; original engine stderr is forwarded unchanged. JSON containing only selection-relative values is not preserved verbatim.

## Tests

Run the integration tests from the repository root:

```bash
cargo test --locked
```

The tests create synthetic projects in session temporary directories, use local fake engine scripts, check exact exit/stdout/stderr behavior, verify target snapshots stay unchanged, and cover missing engines, clean runs, diagnostics, `tsc` exit 1 versus `tsrs` exit 2, lint clean summaries including ANSI and plural timing, informational stderr, findings at exit 0 or 1, empty and error-only exit 1 failures, contradictory failure output, Fallow native JSON flags and schema validation, partial degraded coverage, no-analysis failures, signals, invalid UTF-8, absolute `--tool` validation, binary containment, discovery conventions, paths with spaces, language input containment, traversal and option injection, fixed stdin arguments, explicit source ranges, Typos byte-offset bounds, Harper scalar-span bounds, LanguageTool UTF-16 match and excerpt context offsets across LF/CRLF, astral prefixes, and long excerpts, partial results, malformed native JSON, versioned JSON report findings, fallback evidence, deterministic ordering, and early stdin closure. Tests do not download tools.

## License

`inspect` is licensed under the [Apache License 2.0](LICENSE) (Apache-2.0).
