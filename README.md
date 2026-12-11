<p align="center"><img src=".github/assets/banner.png" alt="Doppelstate banner" width="100%"></p>

# Doppelstate

Doppelstate turns API behavior into small, stateful local simulators for AI agent development. It replays versioned JSON traces against deterministic resource state, injects declared failures, and compares expected with actual final state.

> **Experimental scaffold:** Doppelstate is not a universal service virtualizer. The current core supports declared CRUD operations over JSON object resources with string IDs. It has no network server, traffic capture, wireclaw ingestion, authentication emulation, clock simulation, or automatic model inference.

## What works

- Versioned simulator-spec (`doppelstate.simulator/v1`) and request/response trace (`doppelstate.trace/v1`) JSON formats.
- Ordered list, get, create, recursive JSON Merge Patch update, and delete transitions over isolated resource state.
- List query filtering, stable sorting, and deterministic malformed-query errors.
- Deterministic resource ETags and atomic `If-Match` checks for item reads and writes.
- Optional collection schemas with required/type checks and sorted multi-field errors.
- Owned snapshots and deterministic reset to the initial state.
- Byte-stable replay from fresh engines, with response status/body checks.
- Data-driven HTTP 429 injection and response-only schema drift.
- Recursive final-state differences with stable RFC 6901 JSON Pointer paths.
- A local todo fixture; no external API or credentials are involved.

## Run it

Requires a Rust toolchain with Cargo.

```sh
cargo build
cargo run --quiet -- validate fixtures/todo.simulator.json
cargo run --quiet -- replay --report json fixtures/todo.simulator.json fixtures/todo.trace.json
cargo run --quiet -- compare fixtures/todo.simulator.json fixtures/todo.trace.json
```

`replay --report json` writes a `doppelstate.replay/v1` JSON report to stdout (JSON is also the default when `--report` is omitted). The report includes ordered responses, per-request state effects, an initial-to-final diff, and a stable canonical plan hash. `compare` writes both expected and actual final state plus any response or state differences. Commands exit with:

- `0`: validation succeeded, or replay/comparison matched expectations;
- `1`: a replay or comparison completed but found differences;
- `2`: input, validation, or output failure.

An intentionally mismatched fixture demonstrates the difference report and exit `1`:

```sh
cargo run --quiet -- compare fixtures/todo.simulator.json fixtures/todo.mismatch.trace.json
```

## Verify

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

Tests cover state transitions, reset and instance isolation, repeatability, injected failures, malformed inputs, response expectations, state differences, and the real CLI commands.

## Documentation

- [Data formats](docs/FORMATS.md)
- [Architecture and determinism boundaries](docs/ARCHITECTURE.md)
- [Integration boundaries](docs/INTEGRATION.md)
- [Roadmap and research lanes](docs/ROADMAP.md)

## Support Blackshield

[Buy Me a Coffee](https://buymeacoffee.com/synthalorian)

## License

Apache-2.0. See [LICENSE](LICENSE).
