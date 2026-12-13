# Changelog

## Unreleased

### Breaking

- Trace validation is stricter for format v1: injection `retry_after` values must be canonical integer seconds from 0 to 86400, and a repeated name in `remove_fields` is now rejected. Traces that used other `retry_after` spellings, such as HTTP dates, now fail validation.

### Added

- Add `convert-capture` for the documented, bounded `doppelstate.capture/v1` offline JSON shape.
- Add deterministic credential redaction for request headers, query values, and nested request/response JSON fields.
- Derive candidate trace final state from a reviewed simulator spec and add golden CLI conversion coverage using the notes simulator.
- Add create-only converted-trace output with symbolic-link and overwrite refusal.
- Add malformed-input, size-limit, determinism, truncation, redaction, and safe-output tests.
- Add loopback tests for exact-size large bodies and slow-client recovery, plus model-based generated CRUD sequences.
- Add a documented HAR 1.2 subset importer with redaction, bounded indexed loss reports, unique-key embedded JSON, and create-only capture output.
- Add `lint` with ordered actionable spec diagnostics and an inventory simulator quickstart.
- Add opt-in bounded HTTP worker pools while preserving sequential loopback serving by default.
- Add trace-level injection bounds and stable multi-issue injection errors.

### Changed

- Reject duplicate JSON keys in capture bodies and limit each body to 32 nested object/array levels.
- Broaden normalized credential-name redaction across headers, query values, and bodies; path segments remain unchanged.

### Fixed

- Serialize converted traces through a 16 MiB limited writer before creating the output file.
- Check capture length before UTF-8 decoding and keep capture values out of parse and validation errors.
