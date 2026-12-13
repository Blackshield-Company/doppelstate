# Included examples

All three simulator examples are fully local JSON data. They require no service credentials and produce deterministic reports from a fresh engine.

## Todo workflow

- Spec: [`fixtures/todo.simulator.json`](../fixtures/todo.simulator.json)
- Trace: [`fixtures/todo.trace.json`](../fixtures/todo.trace.json)
- Demonstrates ordered CRUD, exact response checks, final-state comparison, HTTP 429 injection, and response-only schema drift.

```sh
cargo run --quiet -- validate fixtures/todo.simulator.json
cargo run --quiet -- replay --report json fixtures/todo.simulator.json fixtures/todo.trace.json
cargo run --quiet -- compare fixtures/todo.simulator.json fixtures/todo.trace.json
```

The separate `todo.mismatch.trace.json` intentionally demonstrates comparison differences and exit code 1.

## Notes workflow

- Spec: [`fixtures/notes.simulator.json`](../fixtures/notes.simulator.json)
- Trace: [`fixtures/notes.trace.json`](../fixtures/notes.trace.json)
- Demonstrates boolean filtering, numeric and lexical sorting, required/type schemas, a four-error validation response, nested merge patch with null deletion, conditional update/delete, and verification that rejected writes do not affect later lists.

```sh
cargo run --quiet -- validate fixtures/notes.simulator.json
cargo run --quiet -- replay --report json fixtures/notes.simulator.json fixtures/notes.trace.json
cargo run --quiet -- compare fixtures/notes.simulator.json fixtures/notes.trace.json
```

The invalid create inside the notes trace is expected behavior, not a replay failure: its exact 422 multi-field response is asserted and replay continues. The replay report's `effects` array shows which requests mutate state, while `final_state_diff` summarizes the net note creation, update, and deletion.

## Inventory workflow

- Spec: [`fixtures/inventory.simulator.json`](../fixtures/inventory.simulator.json)
- Trace: [`fixtures/inventory.trace.json`](../fixtures/inventory.trace.json)
- Demonstrates a third resource model with required string/integer/boolean fields, inventory creation, merge-patch stock movement, deletion, and exact final list/state checks.

```sh
cargo run --quiet -- lint fixtures/inventory.simulator.json
cargo run --quiet -- validate fixtures/inventory.simulator.json
cargo run --quiet -- replay --report json fixtures/inventory.simulator.json fixtures/inventory.trace.json
cargo run --quiet -- compare fixtures/inventory.simulator.json fixtures/inventory.trace.json
```

Any simulator spec can also be used with the loopback adapter, for example:

```sh
cargo run --quiet -- serve --spec fixtures/notes.simulator.json --port 8080
```

The HTTP server starts from initial state and does not replay the trace or its injections.

## Offline capture conversion

- Capture: [`fixtures/notes.capture.json`](../fixtures/notes.capture.json)
- Golden trace: [`fixtures/notes.capture.trace.json`](../fixtures/notes.capture.trace.json)
- Demonstrates ordered offline conversion, deterministic request IDs, two header redactions, spec-derived final state, and a clean comparison against the notes simulator. This is a conversion fixture, not another hand-authored simulator example.

```sh
rm -f target/notes-converted.trace.json
cargo run --quiet -- convert-capture fixtures/notes.capture.json --spec fixtures/notes.simulator.json --output target/notes-converted.trace.json
cargo run --quiet -- compare fixtures/notes.simulator.json target/notes-converted.trace.json
```

The accepted capture shape, credential locations, size limits, conversion losses, and output safety rules are in [Offline capture conversion](CAPTURE.md).

## HAR subset conversion

[`fixtures/notes.har.json`](../fixtures/notes.har.json) is a one-entry HAR 1.2 document using only the documented import subset plus intentionally dropped metadata. `import-har` produces a redacted capture and indexed loss summary; the resulting capture works with the notes conversion/comparison workflow above. See [HAR subset import](HAR.md) for exact commands and boundaries.
