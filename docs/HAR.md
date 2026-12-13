# HAR 1.2 subset import

`import-har` is an offline importer from a **small subset of HAR 1.2** to `doppelstate.capture/v1`. It is not a general HAR implementation and does not claim compatibility with every HAR producer. It does not read wireclaw exports, contact a URL, or replay a live stream.

## Quickstart

```sh
rm -f target/notes-har.capture.json target/notes-har.trace.json
cargo run --quiet -- import-har fixtures/notes.har.json \
  --output target/notes-har.capture.json
cargo run --quiet -- convert-capture target/notes-har.capture.json \
  --spec fixtures/notes.simulator.json \
  --output target/notes-har.trace.json
cargo run --quiet -- compare fixtures/notes.simulator.json target/notes-har.trace.json
```

The checked-in HAR fixture imports one notes request, redacts its authorization value, reports discarded HAR metadata, converts to a candidate trace, and compares cleanly. Both output commands use create-only files; remove prior generated outputs before rerunning.

## Accepted subset

The root must be an object with a `log` object. `log.version` must be exactly `"1.2"` and `log.entries` must be an array with at most 1024 entries. Other root/log fields, including `creator`, `pages`, and `comment`, are ignored with a loss.

Each supported entry has `request` and `response` objects:

| Data | Supported fields | Mapping |
| --- | --- | --- |
| Request | `method`, `url`, optional `headers`, optional `postData` | Method, origin-form path/query, request headers, and optional JSON body |
| Request header | String `name` and `value` | Preserved before credential redaction |
| Request `postData` | String `text` containing one unique-key JSON value | Parsed into the capture request body |
| Response | Integer `status` from 100 through 599, optional `content` | Expected response status and body |
| Response `content` | String `text` containing one unique-key JSON value; optional `encoding` of `identity` or `utf-8` | Parsed into the capture response body |

Request URLs must be absolute visible-ASCII HTTP or HTTPS URLs without userinfo or fragments. The scheme and authority are deliberately discarded with a loss; only path and query enter the capture. A bare `?query` becomes `/?query`. Other URL forms are unsupported and cause that entry to be skipped.

Malformed required entry shapes and unsupported URLs/statuses are skipped with their one-based entry index. If no valid entries remain, import fails. Duplicate or invalid request header names and excessive nesting are fatal validation errors rather than silently repaired data. Outer HAR object keys are not checked for duplicates; the last value wins. Embedded request/response JSON object keys must be unique, and violations follow the explicit body-loss rules below.

## Explicit losses

The command prints a `doppelstate.har-loss-report/v1` summary containing `source_entries`, `imported_entries`, indexed `losses`, and `losses_truncated`. Loss messages contain no record values. At most 2048 losses are retained; later losses set `losses_truncated`.

Unsupported root/log/entry/request/response/header/content metadata is dropped with a loss. This includes timestamps, cookies, timings, cache/connection data, response headers, MIME type and size fields, and similar metadata. Request `postData` metadata is also dropped. Unsupported, non-JSON, or duplicate-key request body text is omitted with a loss. Missing, encoded, non-JSON, or duplicate-key response content becomes JSON `null` with a loss. Base64 content is not decoded. Losses describe importer behavior; they do not prove that the resulting candidate is faithful to the original service.

## Redaction and bounds

Before the capture file is written, the importer applies the exact header, query, and recursive JSON credential redaction rules in [CAPTURE.md](CAPTURE.md#redaction). Path segments and arbitrary strings under ordinary keys remain outside that redaction boundary; review generated captures before sharing.

Input is limited to 4 MiB and checked before UTF-8 decoding. Entries are limited to 1024, request headers to 128 per entry, and bodies to 32 nested object/array levels through capture validation. Serialized capture output is limited to 16 MiB. The output name is selected only by the caller, never from HAR data. Output uses create-new semantics, refuses existing files/directories/final-component symlinks, follows parent-directory symlinks, requests Unix mode `0600`, and does not create parent directories. Import failures before creation do not create an output.
