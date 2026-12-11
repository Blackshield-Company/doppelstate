<p align="center"><img src=".github/assets/banner.png" alt="Doppelstate banner" width="100%"></p>

# Doppelstate

Doppelstate turns API behavior into small, stateful local simulators for AI agent development. It replays versioned JSON traces against deterministic resource state, injects declared failures, and compares expected with actual final state.

> **Experimental scaffold:** Doppelstate is not a universal service virtualizer. The current core supports declared CRUD operations over JSON object resources with string IDs. Offline conversion accepts only the documented `doppelstate.capture/v1` shape; general HAR and wireclaw ingestion, authentication emulation, clock simulation, and automatic model inference are absent. The optional HTTP adapter is limited to local development.

## What works

- Versioned simulator-spec (`doppelstate.simulator/v1`) and request/response trace (`doppelstate.trace/v1`) JSON formats.
- Ordered list, get, create, shallow top-level update with opt-in recursive JSON Merge Patch, and delete transitions over isolated resource state.
- List query filtering, stable sorting, and deterministic malformed-query errors.
- Deterministic resource ETags and atomic `If-Match` checks for item reads and writes.
- Optional collection schemas with required/type checks and sorted multi-field errors.
- Owned snapshots and deterministic reset to the initial state.
- Byte-stable replay from fresh engines, with response status/body checks.
- Data-driven HTTP 429 injection and response-only schema drift.
- Recursive final-state differences with stable RFC 6901 JSON Pointer paths.
- Local todo and notes fixtures; no external API or credentials are involved.
- Bounded offline capture-to-trace conversion with deterministic credential redaction and safe create-only output.
- A std-only, sequential HTTP adapter bound to `127.0.0.1` by default.

## Run it

Requires Rust 1.88 or newer with Cargo.

```sh
cargo build
cargo run --quiet -- validate fixtures/todo.simulator.json
cargo run --quiet -- replay --report json fixtures/todo.simulator.json fixtures/todo.trace.json
cargo run --quiet -- compare fixtures/todo.simulator.json fixtures/todo.trace.json
cargo run --quiet -- validate fixtures/notes.simulator.json
cargo run --quiet -- compare fixtures/notes.simulator.json fixtures/notes.trace.json
rm -f target/notes-converted.trace.json
cargo run --quiet -- convert-capture fixtures/notes.capture.json --spec fixtures/notes.simulator.json --output target/notes-converted.trace.json
cargo run --quiet -- compare fixtures/notes.simulator.json target/notes-converted.trace.json
```

The notes workflow exercises filtering, sorting, schemas, merge patch, conditional writes, and rejected-write isolation. Capture conversion is offline and writes a new candidate trace; see [Offline capture conversion](docs/CAPTURE.md) for its accepted shape and safety limits.

`replay --report json` writes a `doppelstate.replay/v1` JSON report to stdout (JSON is also the default when `--report` is omitted). The report includes ordered responses, per-request state effects, an initial-to-final diff, and a stable canonical plan hash. `compare` writes both expected and actual final state plus any response or state differences. Commands exit with:

- `0`: validation succeeded, or replay/comparison matched expectations;
- `1`: a replay or comparison completed but found differences;
- `2`: input, validation, or output failure.

An intentionally mismatched fixture demonstrates the difference report and exit `1`:

```sh
cargo run --quiet -- compare fixtures/todo.simulator.json fixtures/todo.mismatch.trace.json
```

## Loopback HTTP

```sh
cargo run --quiet -- serve --spec fixtures/todo.simulator.json --port 8080
```

The server listens only on `127.0.0.1`; port `0` selects an available ephemeral port and prints the actual address to stderr. State persists across connections until the process stops. The adapter is sequential and supports one request per connection with `Content-Length` JSON bodies (maximum 1 MiB), 64 KiB headers, ETags, and query strings. One slow client blocks all later connections until the five-second request deadline; there is no application queue or worker pool. The body limit does not bound total state or response sizes. The server does not provide TLS, authentication, chunked encoding, keep-alive, concurrency, graceful shutdown, or remote binding. It is not production-hardened. See [Architecture](docs/ARCHITECTURE.md#http-transport-limits) for the transport boundary.

## Verify

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all
```

Tests cover state transitions, reset and instance isolation, repeatability, injected failures, malformed inputs, response expectations, state differences, real CLI commands, loopback HTTP, and generated route/reset/JSON Pointer cases.

## Documentation

- [Included examples](docs/EXAMPLES.md)
- [Data formats](docs/FORMATS.md)
- [Offline capture conversion](docs/CAPTURE.md)
- [Architecture and determinism boundaries](docs/ARCHITECTURE.md)
- [Integration boundaries](docs/INTEGRATION.md)
- [Roadmap and research lanes](docs/ROADMAP.md)

## Support Blackshield

[Buy Me a Coffee](https://buymeacoffee.com/synthalorian)

## License

Apache-2.0. See [LICENSE](LICENSE).
