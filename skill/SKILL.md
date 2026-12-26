---
name: inspect
description: "Trigger: /inspect, inspect or audit a TS/Node project, types, lint, formatting, duplicates, dead code, complexity, typos, grammar. Run a read-only inspection and explain the results."
license: Apache-2.0
metadata:
  author: "pxel1310"
  version: "1.0"
---

## Activation Contract

Use to audit a local TypeScript/Node project for types, lint, formatting, duplicates, dead code, complexity, or prose. Do not use to fix findings.

## Hard Rules

- Only choose the target and documents, run `inspect --all`, and explain the result.
- NEVER edit the target, apply fixes, or install, download, or build packages or tools. If `inspect` or an engine is missing, report it and stop there.
- NEVER pass `--save-baseline` unless the user explicitly asks to save or replace the baseline.
- Always pass `--tools` and `--state` as shown below.
- The run executes the target's own binaries and configuration. Ask before using a target outside the workspace that the user did not name.
- Never call a result clean when coverage is not `complete`.

## Decision Gates

| Case | Action |
| --- | --- |
| No target given | Use the current workspace root |
| Subdirectory or file given | Use its project root; `--all` checks every discovered package |
| `.md`, `.markdown`, or `.txt` named | Add `--file <REL> --language <en\|es>` per document, matching its language |
| Prose check requested, no document named | Select the relevant project documents and name them in the reply |
| Prose in another language or in code files | Report as not covered |
| Reading a summary / filtering findings | `--format text` / `--format json` |

## Execution Steps

1. Resolve the target and documents. `<REL>` is relative to the target.
2. Run once, repeating the `--file`/`--language` pair or omitting it:

   ```bash
   inspect --all --target "<DIR>" --tools ~/.local/opt/inspect-tools --state ~/.local/state/inspect --file "<REL>" --language en --format json
   ```

3. Keep stdout, stderr, and the exit code. A nonzero exit can still carry a full report.
4. Interpret the exit code:

| Exit | Meaning |
| --- | --- |
| 0 | Complete coverage and no findings, only `existing` ones, or a baseline just saved |
| 1 | Findings or incomplete coverage; with a baseline, `new` or `unbaselined` findings or incomplete coverage |
| 2 | Usage, target, or input error; no report was produced |
| 3 | A required engine is missing; other results remain valid |
| 4 | An engine failed, or the report or baseline could not be written |

## Output Contract

Reply in the user's language with:

- Target, documents, exit code, state, and coverage.
- `Incomplete` results (JSON `inputs[].results`) first, with their cause.
- Findings by severity, source before tests, with `file:line`, engine, and rule. `vp-fmt` findings name an unformatted file and have no line. State the total when you show a subset.
- `Not run` (JSON `not_run`) engines and reasons. They do not change the exit code.
- Baseline: `new`, `existing`, and `unbaselined` findings; `resolved` and `unverified` baseline items; `Baseline incomplete` entries. If none is saved, say so.
- Suggested next steps, without applying them.

## References

- Run `inspect --help` for the full option and exit code contract.
