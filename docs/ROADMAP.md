# Roadmap

Doppelstate is an experimental scaffold. This roadmap describes possible directions, not working features or commitments.

## Current tracer bullet

- [x] Versioned simulator specs and request/response traces.
- [x] Deterministic CRUD resource transitions, snapshots, reset, and isolated replay.
- [x] Exact response expectations and structural final-state comparison.
- [x] Data-driven HTTP 429 and response-only schema drift.
- [x] Local todo fixture, CLI validation/replay/comparison, and regression tests.
- [x] Machine-readable replay effects, initial-to-final differences, and a canonical behavior-only plan hash.

## Near-term core hardening

1. [x] Add negative fixtures and table-driven tests for route matching, malformed data, reset sequences, and JSON Pointer escaping.
2. [x] Apply nested RFC 7396 JSON Merge Patch updates with immutable resource IDs.
3. [x] Add deterministic list query filtering and sorting.
4. [x] Add deterministic ETags and conditional `If-Match` item requests.
5. [x] Add declared per-field validation with aggregate errors.
6. [ ] Add trace-level validation for injection semantics.
7. [ ] Evaluate an optional local HTTP server only after the file-based engine remains fully covered and deterministic. Transport must stay outside the core.
8. [ ] Define compatibility rules and golden reports before adding new format versions.

## Wireclaw capture ingestion

Start with an offline, explicitly versioned wireclaw export adapter that emits candidate Doppelstate traces. Preserve request order, mark incomplete captures, and redact credentials before conversion. Add golden conversion tests using synthetic captures. Do not imply capture support until that adapter exists and its accepted input is documented.

Later work could suggest specs from repeated captured routes, but generated suggestions should remain reviewable data rather than silently becoming trusted state models.

## OpenShield safe planning against doppelstates

Expose stable machine-readable reports that OpenShield can use to compare proposed request sequences in fresh doppelstates. Useful outputs include per-request effects, final-state differences, and a compact plan hash derived only from canonical input data.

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
