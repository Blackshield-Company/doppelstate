# Offline capture conversion

`convert-capture` converts the small, versioned, HAR-like JSON shape below into a candidate `doppelstate.trace/v1`. It is entirely offline. This custom capture format is not general HAR support and does not read wireclaw exports; a separate [HAR 1.2 subset importer](HAR.md) translates its accepted fields into this capture format.

```sh
cargo run --quiet -- convert-capture fixtures/notes.capture.json \
  --spec fixtures/notes.simulator.json \
  --output target/notes-converted.trace.json
cargo run --quiet -- compare fixtures/notes.simulator.json target/notes-converted.trace.json
```

The checked-in capture and golden trace provide a complete matching example. The output path must not already exist; remove an old generated file before rerunning the command.

## Accepted shape: `doppelstate.capture/v1`

```json
{
  "format": "doppelstate.capture/v1",
  "name": "example-capture",
  "entries": [
    {
      "request": {
        "method": "GET",
        "path": "/notes/note-1",
        "headers": [
          {"name": "Authorization", "value": "Bearer synthetic-secret"},
          {"name": "X-Request-Id", "value": "example-1"}
        ]
      },
      "response": {
        "status": 200,
        "body": {"id": "note-1", "title": "Example", "pinned": false}
      }
    }
  ]
}
```

The root contains exactly `format`, `name`, and `entries`. Each entry contains exactly `request` and `response`. A request contains `method`, `path`, optional `headers`, and optional JSON `body`; a response contains `status` and JSON `body`. A header is an object with string `name` and `value` fields. Unknown fields, positional arrays in place of objects, duplicate header names ignoring ASCII case, invalid header data, and statuses outside 100 through 599 are rejected. Duplicate JSON keys at any depth in request or response bodies are also rejected rather than letting the last value win.

Paths must be origin-form, begin with `/`, contain visible ASCII only, and have no fragment. Entries are converted in array order. Request bodies that are omitted or null both become an omitted trace body. At least one entry is required.

Input is limited to 4 MiB, 1024 entries, 128 request headers per entry, and 32 nested object/array levels in each body. The CLI reads at most one byte beyond the input limit, checks that length, and only then decodes UTF-8. Converted pretty-printed output is limited to 16 MiB, including final state derived from the spec. Serialization writes into a buffer that refuses to grow beyond that limit instead of building an oversized document first.

## Redaction

Before simulation or trace output, every value under a sensitive header or JSON object key is replaced with the string `"[redacted]"`. Names are split at camelCase boundaries, ASCII-lowercased, and every non-alphanumeric ASCII character becomes an underscore. The whole normalized names `cookie`, `set_cookie`, `session`, `session_id`, `key`, and `sig` are sensitive. Names ending in `apikey`, `sessid`, `sessionid`, `api_key`, `private_key`, `access_key`, `secret_key`, `signing_key`, or `client_key` are sensitive. A name is also sensitive when one of its underscore-separated words is `secret`, `password`, `passwd`, `auth`, `signature`, `sig`, `jwt`, `credential`, or `credentials`, or when a word is `token` and no word is `count`. Compounds written without separators are caught when the name contains `secret`, `password`, `passwd`, `signature`, `credential`, `authorization`, `authentication`, `oauth`, or `token` (unless the `token` is followed by `s` or `_count`). Ordinary fields such as `author`, `authority`, `max_tokens`, `token_count`, and `sort_key` are left unchanged. This covers, for example, `X-Auth-Token`, `X-CSRF-Token`, `X-Amz-Security-Token`, `X-Goog-Api-Key`, `Private-Token`, `X-Vault-Token`, `api_token`, `auth_token`, `jwt`, and `private_key`.

Request and response bodies are traversed recursively through objects and arrays. For query parameters, names are percent-decoded and `+` becomes a space before this comparison; a sensitive value is replaced while the original parameter name is retained. Thus query parameters named `key`, `sig`, `signature`, and `X-Amz-Signature` are redacted. Redaction applies even when the input value was already redacted. Path segments are **not** redacted: a credential in a path such as `/hooks/<token>` remains in the converted trace. Arbitrary strings under non-sensitive keys are not scanned, so callers must not place credentials in such fields.

Redaction is intentionally irreversible and can change filtering, validation, responses, and derived state. Converted traces are reviewable candidates, not evidence that the original interaction contained no other sensitive data.

## State derivation and losses

The supplied simulator spec is required. Doppelstate executes the redacted requests in order against a fresh engine and uses the resulting snapshot as `expected_final_state`. Expected statuses and bodies come from the redacted capture. Consequently, comparison can report response differences when the capture and spec disagree; conversion itself does not claim fidelity or require a match.

Request IDs are generated as `request-000001`, `request-000002`, and so on. Request headers are emitted in deterministic name order. Duplicate headers cannot be represented and are rejected rather than combined. Response headers, timings, connection details, capture gaps, and other metadata have no fields in this format and are rejected when supplied instead of being silently discarded. Injections are not inferred. The final state is simulated, not an observed final service state.

The converter does not infer or modify a simulator spec, access a network, read a live HAR stream, or support wireclaw-specific data.

## Output safety

`--output` is an explicit caller-selected file path; capture names and other capture data are never used as paths. The converter does not create parent directories and opens the output with create-new semantics. Existing files, directories, and symbolic links as the final path component are rejected, and existing content is never overwritten. Symbolic links in parent directories are followed. On Unix, a newly created output file requests mode `0600`. Serialization and size checks finish before the file is created. A write or sync failure removes the newly created file when cleanup is possible.

The command prints a small JSON summary containing `converted`, `requests`, and `redactions`. Conversion failures exit with code 2 and do not produce a successful summary.
