# Round 1 audit

## Baseline

- Branch `improve/round-1` starts with 72 passing tests. `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, and `cargo test` all pass.
- The crate has four dependencies (`clap`, `serde`, `serde_json`, and `thiserror`) and a synchronous, file-driven engine with owned state.
- CI already checks formatting, Clippy with warnings denied, and tests with `--locked`; workflow permissions are `contents: read`.
- `.gitignore` already excludes build output and editor/OS artifacts.
- A case-insensitive legacy-name search found no matches in repository files.

## Findings

1. Updates implement shallow top-level replacement. Nested JSON Merge Patch behavior, including recursive merging and null deletion, is absent and explicitly documented as unsupported.
2. List routes return every record in resource-ID order. Query-string filtering and sorting are absent; query strings currently prevent static route matches or become part of an item ID.
3. Requests have no header input and responses have no resource validators, so ETag/`If-Match` conditional operations are absent.
4. Create/update failures return only the first error. There is no declared field-schema model or aggregate per-field validation report.
5. Replay reports contain responses, response expectation differences, and final state. They omit per-request state effects, initial-to-final differences, and a canonical plan hash; the CLI has no `--report json` option.
6. There is no HTTP server transport. Engine code itself has no filesystem, clock, random, environment, or network access.
7. The todo spec/trace is the only positive end-to-end example. Invalid-fixture, reset, route, JSON Pointer, CLI, and determinism coverage is already substantial, but query/patch/conditional/report behavior needs new tests as it is added.
8. README quickstart commands were executed verbatim and passed. The intentional mismatch example also produced its documented report and exit 1. Commands only create Cargo build output under the already-gitignored `target/` directory.

## Risks and constraints

- Extending replay output or request headers changes public serialized shapes; optional input fields and documented output compatibility rules are needed.
- Query parsing, merge patch, and conditional writes must not introduce partial state changes on errors.
- Any HTTP listener must remain outside `src/engine.rs`, bind to loopback by default, and preserve deterministic engine behavior.

## Review fixes

- HTTP accept and connection failures are isolated, each request has an overall five-second deadline, and idle-client recovery is tested.
- Update operations default to shallow replacement with stored nulls; recursive merge patch requires `update_semantics: "merge_patch"`.
- Resource IDs reject `/`, `?`, `#`, and `%` in initial state and create input, with negative fixtures.
- Mixed numeric sorting is a total order without lossy integer/float conversion above 2^53.
- Older replay reports can omit additive fields; the todo plan hash has a golden value and key-order independence coverage.
- Unconditional update validation again precedes resource lookup; conditional precedence is documented.
- HTTP content lengths and targets are stricter, empty item queries are absent, and trace/HTTP horizontal-tab rules match.
- The crate declares and documents Rust 1.88 as its minimum supported version; a full build and test suite pass.
- Exact duplicate trace header keys are rejected in addition to case-variant duplicates.
- No reviewed item was deferred.
