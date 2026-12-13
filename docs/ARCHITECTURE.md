# Architecture

Doppelstate's scaffold is a synchronous Rust library with a thin CLI. It deliberately keeps capture, transport, persistence, and orchestration outside the core.

## Components

| Component | Responsibility |
| --- | --- |
| `src/spec.rs` | Parses and validates versioned simulator definitions and serializable resource state. |
| `src/trace.rs` | Parses and validates versioned request/response traces and per-request injection data. |
| `src/engine.rs` | Matches declared routes, enforces resource preconditions, and applies ordered transitions to one owned state. |
| `src/hash.rs` | Provides the stable non-cryptographic hash used by resource validators and reports. |
| `src/query.rs` | Parses deterministic list filters and sorting without accessing external state. |
| `src/validation.rs` | Checks declared top-level field rules and produces stable per-field errors. |
| `src/replay.rs` | Runs a trace from fresh initial state, applies injections, and records responses. |
| `src/diff.rs` | Recursively compares JSON state with deterministic ordering and JSON Pointer paths. |
| `src/compare.rs` | Combines response and final-state differences into one comparison report. |
| `src/capture.rs` | Converts the bounded offline capture shape, redacts declared credential locations, and writes candidate traces without overwriting. |
| `src/har.rs` | Imports the documented HAR 1.2 subset into redacted captures with indexed, bounded loss reports. |
| `src/lint.rs` | Aggregates actionable spec diagnostics with JSON Pointer locations. |
| `src/server.rs` | Adapts loopback HTTP to engine requests, sequentially by default or through an opt-in fixed worker pool. |
| `src/main.rs` | Loads bounded local files and exposes `validate`, `lint`, `import-har`, `convert-capture`, `replay`, `compare`, and `serve`. |

There is no global mutable state. `Engine` owns both an immutable-by-convention clone of the initial state and its current state. `snapshot()` returns an owned clone. `reset()` replaces current state with a fresh clone of initial state, so later transitions cannot mutate earlier snapshots or another engine.

## Replay flow

1. Parse and semantically validate the simulator spec.
2. Parse and validate the trace, including its format identifier and unique request IDs.
3. Construct a fresh engine from the spec's initial state.
4. For each request in array order:
   - an HTTP 429 injection short-circuits the engine;
   - otherwise the engine applies the declared operation;
   - schema drift transforms the response object only;
   - actual status/body are checked and the response is recorded;
   - the before/after state difference is recorded as that request's effect.
5. Return the initial-to-final difference, canonical execution-input plan hash, and actual final state. Comparison separately diffs final state against the trace's complete expected final state.

Response differences do not stop later requests. This preserves sequencing information and lets a report show cascading effects. Invalid drift targets stop replay with an error rather than silently ignoring requested behavior.

## Determinism boundaries

The current determinism argument is narrow and testable:

- all state and route iteration that affects output uses ordered maps or trace order;
- list responses are filtered deterministically and ordered by resource ID or by a declared sort field with resource-ID tiebreaks;
- no wall clock, random number generator, process environment, networking, or filesystem access exists in the library engine;
- faults are explicit trace data, not probabilistic events;
- resource ETags hash compact canonical JSON with a fixed algorithm and contain no timestamps;
- each replay starts from the same spec-owned initial state;
- snapshots and resets clone state rather than sharing mutable references.

The tests run identical traces against independent engines and compare both report values and serialized output. Reset tests also prove that one instance's additional writes do not leak into another instance.

Determinism does **not** mean fidelity to a real provider. Doppelstate only knows transitions declared by its small spec model.

## State and comparison model

State is a map of collection names to maps of string resource IDs and arbitrary JSON object records. IDs are non-empty single path segments without `/`, `?`, `#`, or `%` in both initial state and create input. Create, update, and delete operations mutate exactly one declared collection. Updates use shallow top-level replacement with stored nulls by default. An update operation can opt into RFC 7396 JSON Merge Patch, where object members merge recursively, non-object values replace the previous value, and explicit null values delete fields. Resource IDs are immutable during update; a supplied patch `id` must be a string matching the route ID.

Final-state comparison is structural. Objects and arrays are traversed recursively; differences are emitted in stable key/index order and classified as `changed`, `missing`, or `extra`. This avoids treating an absent value and an explicit JSON null as the same thing.

## HTTP transport limits

`Server` is an optional std-only adapter in `src/server.rs`; `Engine` and replay still contain no networking. `doppelstate serve --spec SPEC --port PORT` always binds `127.0.0.1` (default port 8080, port 0 for ephemeral selection). The Rust `Server::bind` API accepts an explicit socket address for embedders, but the CLI has no remote-bind option.

By default, the listener handles one connection and one request at a time. A slow or idle client therefore blocks every later connection until its five-second overall read/write deadline expires; there is no application-level wait queue, and any listen backlog is only the operating system's. `serve --workers N` explicitly opts into 1–32 fixed worker threads and a bounded synchronous queue holding at most `2 × N` accepted connections. Pool workers read requests concurrently, while engine transitions remain serialized through a mutex. Mutation order under concurrent requests depends on scheduling rather than accept order. A connection's five-second deadline starts when a worker begins handling it, not while it waits in the queue.

Engine state persists across connections in that process and resets only by restarting the server. Requests use HTTP/1.0 or HTTP/1.1, an absolute origin-form target made of visible ASCII characters without fragments, unique case-insensitive headers, and `Content-Length` containing only ASCII digits; bodies must be one JSON value of at most 1 MiB. Header values allow horizontal tab but reject other controls, as trace header validation does. Headers are limited to 64 KiB. Responses close the connection and contain no clock-derived fields. Accept failures and per-connection I/O failures, including timeouts and early disconnects, close or skip only that connection and leave the accept loop running; they do not affect engine transitions.

The 1 MiB limit applies to each request body, not total simulator state or response size. Repeated writes can grow memory use, list responses can exceed 1 MiB, and pooled workers can hold several bodies simultaneously. There is no aggregate memory, response-size, or rate limit. The fixed pool bounds its application queue, but operating-system listen backlog and resource use remain outside that bound.

TLS, authentication, remote binding through the CLI, chunked bodies, request pipelining, keep-alive, graceful shutdown, and production hardening are intentionally absent. The server executes specs directly, not traces, so trace expectations and failure injection are unavailable over HTTP. Malformed transport input returns a JSON error and does not prevent later connections.

## Current boundaries

- Request concurrency is absent by default and available only through the bounded opt-in worker pool; persistence, headers in expectations, and authentication remain absent.
- No arbitrary user callbacks, scripts, providers, or generated timestamps.
- Offline conversion supports `doppelstate.capture/v1` plus the separately documented HAR 1.2 subset importer; general HAR and wireclaw ingestion are absent.
- Only HTTP 429 and object-response schema drift are built in.
- Only exact expected response bodies and complete expected final state are supported.

These boundaries keep the replay engine small enough to audit. Future adapters should translate into versioned data rather than adding external effects to `Engine`.
