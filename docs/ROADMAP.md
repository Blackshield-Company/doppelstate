# Roadmap

Doppelstate is an experimental scaffold. Checked items are implemented and tested; unchecked items are possible directions, not working features or commitments.

## Current tracer bullet

- [x] Versioned simulator specs and request/response traces.
- [x] Deterministic CRUD resource transitions, snapshots, reset, and isolated replay.
- [x] Exact response expectations and structural final-state comparison.
- [x] Data-driven HTTP 429 and response-only schema drift.
- [x] Local todo, notes, and inventory fixtures; CLI validation/lint/replay/comparison; and regression tests.
- [x] Machine-readable replay effects, initial-to-final differences, and a canonical execution-input plan hash.
- [x] Bounded offline conversion of the documented capture shape with credential redaction and golden traces, plus a documented HAR 1.2 subset importer with bounded loss reports.

## Near-term core hardening

1. [x] Add negative fixtures plus table-driven and deterministic property-style tests for route matching, malformed data, reset sequences, and JSON Pointer escaping.
2. [x] Preserve shallow updates by default and offer opt-in nested RFC 7396 JSON Merge Patch updates with immutable resource IDs.
3. [x] Add deterministic list query filtering and sorting.
4. [x] Add deterministic ETags and conditional `If-Match` item requests.
5. [x] Add declared per-field validation with aggregate errors.
6. [x] Add trace-level validation for injection semantics.
7. [x] Add a limited loopback HTTP adapter outside the engine, sequential by default with an opt-in bounded worker pool and integration tests for malformed input, slow-client behavior, concurrency, and request-size limits.
8. [ ] Define compatibility rules and golden reports before adding new format versions.

## Offline capture ingestion

- [x] Convert the explicitly versioned `doppelstate.capture/v1` HAR-like JSON shape into candidate traces, preserving entry order and redacting declared credential locations before simulation. Input/output bounds, safe output creation, losses, malformed-input behavior, and golden conversion tests are documented.
- [ ] Add a separately specified wireclaw export adapter. Wireclaw compatibility is not implemented or claimed by the generic capture converter.

Later work could suggest specs from repeated captured routes, but generated suggestions should remain reviewable data rather than silently becoming trusted state models.

## OpenShield safe planning against doppelstates

The machine-readable planning outputs are implemented: per-request effects, final-state differences, and a compact plan hash derived only from canonical input data. A direct OpenShield orchestration adapter remains future work.

This integration should support exploration and regression checks, not authorize real mutations. Documentation must keep model fidelity and production safety claims separate.

## Stressforge richer chaos campaigns

Let Stressforge emit deterministic campaign traces using an expanded fault schema. Candidate faults include stale reads, deterministic latency metadata, conflicts, unavailable routes, and partial failures. Record campaign seeds and expansion order outside the engine, then replay the resulting data without consulting Stressforge.

Every new fault needs explicit transition semantics, malformed-input tests, state-effect tests, and repeatability tests before it is listed as supported.

## Active state-model inference: later research lane

Investigate active inference only after the explicit-model core and ingestion boundaries are stable. Research questions include:

- which request sequences distinguish competing transition models;
- how to represent unknown behavior instead of overfitting observations;
- how to attach trace provenance and confidence to a proposed model;
- how redaction and incomplete captures affect inference;
- when a proposed model is safe enough for agent-development use.

The output of this lane should be reviewable candidate specs and reproducible experiments, not autonomous claims of API fidelity.
