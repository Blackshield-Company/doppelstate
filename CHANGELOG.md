# Changelog

## Unreleased

### Added

- Add `convert-capture` for the documented, bounded `doppelstate.capture/v1` offline JSON shape.
- Add deterministic credential redaction for request headers, query values, and nested request/response JSON fields.
- Derive candidate trace final state from a reviewed simulator spec and add golden CLI conversion coverage using the notes simulator.
- Add create-only converted-trace output with symbolic-link and overwrite refusal.
- Add malformed-input, size-limit, determinism, truncation, redaction, and safe-output tests.
- Add loopback tests for exact-size large bodies and slow-client serialization, plus model-based generated CRUD sequences.
