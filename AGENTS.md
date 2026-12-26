# AGENTS.md

`inspect` is a read-only diagnostics CLI for TypeScript and Node.js projects, written in Rust. It runs engines that are already installed (type checkers, linters, Fallow, and prose checkers), normalizes their output into one versioned report, and returns a documented exit code.

[`README.md`](README.md) documents user-facing behavior. `src/cli/args.rs` holds the `--help` text.

## Commands

CI runs these four commands on every pull request. Run them from the repository root before you finish a change:

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked --no-fail-fast
cargo build --locked --release
```

Run one test file with `cargo test --locked --test <name>`, for example `--test merge`.

## Architecture

`main.rs` calls `inspect::run()`. `cli` parses the arguments and dispatches to `runner` (one engine or `--all`) or to `report::merge` (`--merge`). `runner` uses `workspace` to find packages and `engines` to run tools, and `report` holds the results.

| Path | Responsibility |
| --- | --- |
| `src/main.rs` | Binary entry point: exits with the code the library returns. |
| `src/lib.rs` | Library root: declares the modules and `run()`. |
| `src/cli/` | Argument parsing, help text, dispatch, and stdout and stderr writes (`output.rs`). |
| `src/workspace/` | Target resolution, package discovery, and manifest parsing. |
| `src/engines/` | One adapter per engine family: `types.rs`, `lint.rs`, `fallow.rs`, and `language.rs`. |
| `src/runner/` | Execution modes: one engine (`mod.rs`), and `--all` with stored baselines (`all.rs`). |
| `src/report/` | Report model, output parsing (`normalize.rs`), merging (`merge.rs`), and baseline comparison (`baseline.rs`). |
| `tests/` | Integration tests that run the binary against synthetic projects and fake engine scripts. Shared helpers are in `tests/support/`. |
| `skill/` | Agent skill that runs `inspect --all` and explains the result. |
| `prompts/` | `/inspect` prompt template that invokes the skill. |

## Invariants

### The target is read-only

- Never write to the target, apply fixes, or install or download anything. Pass engines only flags that keep them read-only.
- Temporary build info goes to the system temporary directory, which must resolve outside the target.
- The only persistent write is the baseline that `--all --save-baseline` stores under `--state`.

### Paths are checked after resolution

- A local engine binary must resolve to a file inside the target root. Search only `node_modules/.bin`, from the package directory up to the target root.
- Engines outside the target run only from the absolute path given in `--tool` or `--jar`, or from the `--tools` directory.
- Java for `--all` must resolve outside the target.
- The `--state` directory, which holds the baseline, must resolve outside the target.
- Manifests and `--file` documents must resolve inside the target.
- Launch engines directly with fixed arguments, never through a shell.

### Exit codes are a public contract

| Code | Meaning |
| --- | --- |
| `0` | Clean and complete. With a baseline, also only `existing` findings, or a baseline saved with complete coverage. |
| `1` | Findings or partial coverage. |
| `2` | Usage, target, discovery, or input error. |
| `3` | A required engine is missing. |
| `4` | An engine failed, or a report or baseline could not be written. |

Never report a missing, failed, or incomplete run as clean.

### Output never panics

Write to stdout and stderr through `src/cli/output.rs`. `println!` and `eprintln!` panic when the stream is closed or full. A JSON or merged report that cannot be written exits 4.

### Clippy stays at zero warnings

Fix the cause of a warning. Don't silence it with a blanket `#[allow]`.

### Unix only

The code uses `std::os::unix` for file modes and process launch, and the tests use executable scripts. Windows is not supported.

## Making changes

- Add or update an integration test for each behavior change. Assert the exit code, stdout, and stderr.
- Tests must not need real engines or network access.
- When an option, message, or exit code changes, update the `--help` text and `README.md`. Update `skill/SKILL.md` too if the change affects `--all`.
- Report JSON is versioned. Treat field names, ordering, and existing values as public.
