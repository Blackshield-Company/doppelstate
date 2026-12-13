# Integration boundaries

Doppelstate currently integrates through its Rust API and local JSON CLI. Nothing in this repository connects to another service or modifies another project.

## Current contract

A caller supplies a simulator spec and, for replay/comparison, a trace. The caller receives structured JSON on stdout:

```sh
doppelstate validate path/to/simulator.json
doppelstate lint path/to/simulator.json
doppelstate replay --report json path/to/simulator.json path/to/trace.json
doppelstate compare path/to/simulator.json path/to/trace.json
doppelstate import-har path/to/input.har.json --output path/to/new-capture.json
doppelstate convert-capture path/to/capture.json --spec path/to/simulator.json --output path/to/new-trace.json
doppelstate serve --spec path/to/simulator.json --port 8080
doppelstate serve --spec path/to/simulator.json --port 8080 --workers 4
```

When using the repository without installing the binary, prefix these commands with `cargo run --quiet --` instead of `doppelstate`.

Exit code `0` means validation/linting passed or expectations matched, `1` means lint found issues or a completed replay/comparison found differences, and `2` means input or execution failed. Diagnostics for exit `2` go to stderr. `serve` is a long-running command and reports its loopback address on stderr. The local-development-only HTTP adapter is sequential by default; `--workers` opts into a bounded fixed pool. Its limits are documented in [Architecture](ARCHITECTURE.md#http-transport-limits).

## Offline capture conversion

`convert-capture` accepts only the explicitly documented `doppelstate.capture/v1` HAR-like shape. It preserves entry order, redacts declared credential locations before simulation, and uses a reviewed spec to derive candidate final state. The accepted shape, size bounds, losses, and create-only output behavior are in [Offline capture conversion](CAPTURE.md). Converted responses can differ from the spec and must be reviewed through `compare`.

`import-har` accepts only the separately documented **subset of HAR 1.2**, emits redacted captures and bounded indexed loss reports, and never contacts a source URL. General HAR and wireclaw ingestion are **not implemented**. A future wireclaw adapter needs its own explicit export schema, capture-gap semantics, and golden tests rather than claiming compatibility through the generic converter. Doppelstate's engine remains unaware of capture transport details.

## OpenShield safe planning output

The replay JSON contract now exposes per-request effects, an initial-to-final state diff, and a canonical execution-input plan hash suitable for an external planning adapter. There is no direct OpenShield adapter in this repository. An integration can use a fresh doppelstate as a disposable planning target:

1. load a reviewed spec and representative initial state;
2. replay a proposed request sequence;
3. inspect responses and final-state differences before any real mutation is considered;
4. repeat from reset state for alternative plans.

A successful doppelstate run would be evidence about the declared model, not approval for a production action or proof that a real API will behave identically. OpenShield would remain responsible for authorization, policy decisions, and real-world safeguards.

## Future Stressforge chaos campaigns

**Not implemented.** Stressforge could generate versioned traces containing schedules of Doppelstate injections and compare final states across runs. Campaign generation belongs outside the deterministic engine; a generated trace should be reviewable and replayable on its own.

The current 429 and schema-drift primitives are tracer bullets only. Richer latency, intermittent availability, stale snapshots, conflicts, and partial failures require new explicitly versioned data semantics. Stressforge should not hide nondeterministic choices: seeds, ordering, and generated inputs must be recorded.

## Later active state-model inference research

**Not implemented and not a near-term compatibility claim.** A later research adapter could propose route/state transition models from observed traces, replay counterexamples, and rank competing models. Proposals should carry provenance and confidence, and promotion to a spec should be reviewable.

Active inference must not be confused with the current hand-authored spec engine. It needs a separate experiment protocol covering ambiguity, insufficient observations, secret redaction, and confirmation that inferred behavior is safe to use for agent testing.

## Boundary rule

Adapters should translate external data into versioned Doppelstate inputs and consume structured reports. They should not introduce clocks, randomness, network calls, or hidden state into the replay engine. Any such behavior requires an explicit data model and new determinism tests first.
