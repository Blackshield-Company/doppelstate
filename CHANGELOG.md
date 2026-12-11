# Changelog

## Unreleased

### Added

- Add `convert-capture` for the documented, bounded `doppelstate.capture/v1` offline JSON shape.
- Add deterministic credential redaction for request headers, query values, and nested request/response JSON fields.
- Derive candidate trace final state from a reviewed simulator spec and add golden CLI conversion coverage using the notes simulator.
- Add create-only converted-trace output with symbolic-link and overwrite refusal.
- Add malformed-input, size-limit, determinism, truncation, redaction, and safe-output tests.
- Add loopback tests for exact-size large bodies and slow-client serialization, plus model-based generated CRUD sequences.

### Changed

- Reject duplicate JSON keys in capture bodies and limit each body to 32 nested object/array levels.
- Broaden normalized credential-name redaction across headers, query values, and bodies; path segments remain unchanged.

### Fixed

- Serialize converted traces through a 16 MiB limited writer before creating the output file.
- Check capture length before UTF-8 decoding and keep capture values out of parse and validation errors.
