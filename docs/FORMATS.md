# Data formats

Doppelstate uses versioned JSON formats for simulator specs, traces, captures, reports, and the documented HAR subset loss summary. Format identifiers are required strings where the format defines one; HAR itself uses its required string `log.version`. A reader rejects unknown identifiers rather than guessing at compatibility. Incompatible changes require a new identifier and updated documentation.

For versioned Doppelstate input formats, all JSON object fields not documented for that format are rejected; resource records themselves may contain arbitrary JSON fields. The HAR subset instead drops its explicitly documented unsupported metadata with losses. CLI spec and trace reads are limited to 16 MiB before UTF-8 decoding; capture and HAR reads use their tighter 4 MiB limit.

Every documented object must be written as a JSON object. Positional JSON arrays in place of a spec, initial state, operation, trace, request, expectation, injection, or expected final state are rejected rather than mapped to fields by position.

Resource state maps must not repeat keys. In `initial_state.resources` and `expected_final_state.resources`, a collection name that appears twice, or a resource ID that appears twice within one collection, is a load error rather than the last occurrence silently winning. Keys are compared after JSON string unescaping, so `"todo-1"` and `"todo-1"` are the same ID. The error names the key and the map as a JSON Pointer, for example ``duplicate resource ID `todo-1` in `/initial_state/resources/todos` ``. The same ID in two different collections is allowed. Fields inside a resource record are record data and are not covered by this rule.

## Simulator spec: `doppelstate.simulator/v1`

A spec declares its initial state and every route the engine may execute. See [`fixtures/todo.simulator.json`](../fixtures/todo.simulator.json), [`fixtures/notes.simulator.json`](../fixtures/notes.simulator.json), and [`fixtures/inventory.simulator.json`](../fixtures/inventory.simulator.json) for complete examples.

```json
{
  "format": "doppelstate.simulator/v1",
  "name": "local-todos",
  "description": "Optional human-readable description",
  "initial_state": {
    "resources": {
      "todos": {
        "todo-1": {
          "id": "todo-1",
          "title": "Write a simulator spec",
          "completed": false
        }
      }
    }
  },
  "operations": [
    {
      "name": "get_todo",
      "method": "GET",
      "path": "/todos/{id}",
      "resource": "todos",
      "action": "get"
    }
  ]
}
```

### Fields

- `format`: exactly `doppelstate.simulator/v1`.
- `name`: non-empty simulator name copied into replay reports.
- `description`: optional human-readable text; it does not affect execution.
- `initial_state.resources`: a non-empty map from collection names to resource maps. Resource maps are keyed by ID. Every record must be a JSON object whose string `id` equals its map key. IDs must be non-empty single path segments and cannot contain `/`, `?`, `#`, or `%`.
- `fields`: optional map from collection names to top-level field rules. Every collection must exist. Rule objects contain optional `required` (default false) and `type` (`string`, `number`, `integer`, `boolean`, `object`, `array`, or `null`). Field names must be nonempty and cannot redefine the built-in `id` rule.
- `operations`: a non-empty ordered array. Operation names and method/path route pairs must be unique. Each operation references a declared collection.

### Operations

| `action` | Typical route | Behavior |
| --- | --- | --- |
| `list` | `GET /todos` | Returns an array sorted by resource map key. |
| `get` | `GET /todos/{id}` | Returns one record or a 404 response. |
| `create` | `POST /todos` | Requires an object body with a new valid string `id`; returns 201 or 409. |
| `update` | `PATCH /todos/{id}` | Applies shallow top-level replacement by default, or RFC 7396 JSON Merge Patch when `update_semantics` is `merge_patch`; IDs are immutable. |
| `delete` | `DELETE /todos/{id}` | Removes an existing record and returns 204 with a null body. |

`get`, `update`, and `delete` paths must contain exactly one `{id}` placeholder as their final segment; `list` and `create` paths must not contain one. Nonterminal placeholders and multiple placeholders are validation errors. Methods and static path segments match exactly.

For routes with the same method, a static route and an item-ID route are ambiguous—and therefore invalid—when they have the same number of segments and every static segment matches, because `{id}` also captures the static route's final segment. This check does not depend on declaration order. The collection route `/todos` plus the terminal item route `/todos/{id}` remains valid because their segment counts differ.

Create applies the same ID rule as initial-state validation. A created ID therefore always fits the single non-empty segment captured by an item route and cannot be confused with query, fragment, or percent-encoding syntax.

Update defaults to `update_semantics: "shallow_replace"`. Each supplied top-level field replaces the previous value wholesale, including objects and arrays, and an explicit JSON `null` is stored as null. Omitted fields remain unchanged. Set `"update_semantics": "merge_patch"` on an update operation to opt into **RFC 7396 JSON Merge Patch**: supplied objects merge recursively, arrays and scalar values replace the previous value wholesale, and an explicit JSON `null` deletes the corresponding field. A null for a field that is already absent is a no-op. Other values are rejected, and `merge_patch` is invalid on non-update operations. In both modes, the resource `id` is immutable: if present in the root patch, it must be a string equal to the route ID and is never modified; a non-string or mismatched value returns `422 invalid_id`. An omitted `id` is allowed. Validation failures leave the original record unchanged.

### Declared field validation

The optional top-level `fields` map declares collection-wide rules:

```json
"fields": {
  "todos": {
    "title": {"required": true, "type": "string"},
    "completed": {"required": true, "type": "boolean"},
    "position": {"type": "integer"}
  }
}
```

Initial records must satisfy all required/type rules. Create requires declared required fields and checks every supplied declared field. Update remains partial: omitted fields are not required in the patch, but every supplied declared field is checked. A required field cannot be null or deleted. Under shallow replacement, null is stored for an optional field; under merge-patch rules, null deletes an optional field without a type error. Undeclared fields remain allowed. The built-in string/slash-free ID rule is checked separately but included in aggregate errors for schemas.

All detected field failures are returned together, sorted by RFC 6901 pointer, as `422 validation_failed`:

```json
{
  "error": {
    "code": "validation_failed",
    "message": "Request body failed field validation",
    "fields": [
      {"pointer": "/completed", "code": "invalid_type", "message": "Expected a boolean"},
      {"pointer": "/title", "code": "required", "message": "Field is required and must not be null or deleted"}
    ]
  }
}
```

No failed create or update changes state. Specs without field rules retain the original single-error `invalid_id` and `invalid_body` behavior. Non-object bodies still return `invalid_body` because there are no fields to inspect.

Paths are local route keys, not URLs. Query strings are separated before route matching and are accepted only on `list` routes. An empty query marker (`?` with no query text) is treated as absent on every route. Path segments are not percent decoded and there is no host matching in the engine. The optional loopback HTTP adapter passes path targets to this same engine behavior.

### List queries

List routes support top-level equality filters and one sort field:

```text
/todos?completed=true&sort=title&order=desc
```

Every parameter uses `key=value`. Keys other than the reserved `sort` and `order` names are field filters. Filter values are parsed as JSON when possible (`true`, `2`, `null`, or percent-encoded quoted JSON strings); otherwise they are plain strings. A record matches only when the field exists and exactly equals the filter value, so filtering on a missing field returns no record for that filter. Multiple filters use AND semantics.

`sort` selects a top-level field; `order` is `asc` (the default) or `desc` and requires `sort`. Integers compare exactly at their full JSON integer width and sort before floating-point representation numbers; floating-point values use total ordering. This representation ranking avoids lossy mixed integer/float conversion above 2^53. Strings use lexical ordering, booleans use false-before-true, and other values have a deterministic JSON type/canonical-value ordering. Missing sort values are always last. Resource ID ascending is the tiebreaker and the default order when `sort` is absent.

Query keys and values use percent decoding and `+` for spaces; path segments remain literal. Duplicate keys, empty names or segments, malformed percent escapes, invalid UTF-8, parameters without `=`, empty sort fields, and invalid order values return `400 invalid_query`. Any nonempty query on a non-list route returns the same error. Query failures never change state.

Malformed JSON, unsupported versions, duplicate routes or names, duplicate collection names or resource IDs, unknown resource references, invalid initial records or IDs, ambiguous route shapes, and action/path mismatches are validation errors.

### Conditional item requests

Successful `get`, `create`, and `update` responses include an `etag` header containing a quoted, strong validator. It is the lowercase hexadecimal FNV-1a 64-bit hash of the resource's compact canonical JSON. This is a deterministic change detector, not a cryptographic integrity mechanism. Schema drift changes only a response body, so it does not change the stored resource validator.

`get`, `update`, and `delete` accept one optional `If-Match` request header. Header names are case-insensitive. The value may be `*` to match any existing resource or one exact ETag returned for that resource. Surrounding whitespace is ignored. A stale value returns `412 precondition_failed` with the current `etag` and leaves state unchanged. An empty value or duplicate header names that differ only by case return `400 invalid_header`. A missing resource returns 404 before precondition evaluation. For update without `If-Match`, body and patch-ID validation retain their original precedence: invalid input returns 422 even when the route ID is absent. With `If-Match`, resource lookup and precondition checks happen first. Update responses carry the new ETag; delete responses have no body or ETag. Lists of ETags, weak validators, `If-None-Match`, and conditional list/create requests are not implemented.

## Spec lint output

`doppelstate lint SPEC` validates a spec and reports `valid` plus an ordered, deduplicated `issues` array. Each issue has an RFC 6901 `pointer` where a structural location is known and an actionable `message`; parse and some whole-document errors use an empty pointer. Semantic linting can report multiple independent name, route, resource, and field-rule failures together. Exit `0` means no issues, exit `1` means lint found issues, and exit `2` means the command could not read or serialize its input/output.

## Request/response trace: `doppelstate.trace/v1`

A trace is an ordered sequence of requests, exact expected responses, and one complete expected final state. See [`fixtures/todo.trace.json`](../fixtures/todo.trace.json).

```json
{
  "format": "doppelstate.trace/v1",
  "name": "todo-workflow",
  "requests": [
    {
      "id": "create-second",
      "method": "POST",
      "path": "/todos",
      "body": {
        "id": "todo-2",
        "title": "Replay me",
        "completed": false
      },
      "expected": {
        "status": 201,
        "body": {
          "id": "todo-2",
          "title": "Replay me",
          "completed": false
        }
      }
    }
  ],
  "expected_final_state": {
    "resources": {
      "todos": {
        "todo-2": {
          "id": "todo-2",
          "title": "Replay me",
          "completed": false
        }
      }
    }
  }
}
```

- `format`: exactly `doppelstate.trace/v1`.
- `name`: non-empty trace name copied into replay reports.
- `requests`: non-empty array, executed strictly in array order starting at sequence `0`. Request IDs must be non-empty and unique.
- `method`, `path`, optional `headers`, and optional `body`: the request passed to the engine. Header names must be nonempty HTTP tokens, unique ignoring ASCII case, and values must be strings without control characters except horizontal tab, matching the HTTP adapter. Exact duplicate keys and case-variant duplicates are both load errors rather than last-value-wins. `If-Match` has the conditional semantics above; other headers are accepted as data but do not affect the engine.
- `expected.status` and `expected.body`: compared exactly with the actual response. Headers are recorded but are not part of v1 response expectations.
- `expected_final_state`: the complete expected state, not a patch. Comparison reports missing, extra, and changed values. Collection names and resource IDs must be unique, just as in `initial_state`.

A response mismatch is reported and replay continues. An invalid injection is a replay error because its expected behavior cannot be applied faithfully.

## Failure injection

Injection belongs to one trace request and is replayed identically on every fresh run.

### HTTP 429

```json
"inject": {
  "kind": "http_429",
  "retry_after": "1"
}
```

The engine is not called. Doppelstate returns status 429, a deterministic `rate_limited` error body, and the declared `retry-after` header. No resource transition occurs. If `retry_after` is omitted, it defaults to `"1"`. Otherwise it must be canonical ASCII seconds from `"0"` through `"86400"`: empty values, signs, decimals, leading zeroes, and larger values are trace validation errors.

### Schema drift

```json
"inject": {
  "kind": "schema_drift",
  "remove_fields": ["completed"],
  "add_fields": {
    "legacy_done": true
  }
}
```

The engine handles the request normally. Doppelstate then removes the listed response-object fields and adds/replaces the declared fields, in that order. Stored state is unchanged by this response transformation. Schema drift requires an object response body; applying it to an array, scalar, or null is a replay error. Each of `remove_fields` and `add_fields` is limited to 64 fields, field names to 256 bytes, and `remove_fields` must not repeat a name. Independent semantic errors within one injection are reported together in a stable message.

## Offline capture: `doppelstate.capture/v1`

The offline converter accepts a bounded HAR-like root with `format`, `name`, and ordered `entries`; each entry has a request and response. It redacts declared credential locations, generates deterministic request IDs, and derives final state by running redacted requests against a supplied spec. This format is not general HAR or wireclaw compatibility. See [Offline capture conversion](CAPTURE.md) for the exact object shape, limits, redaction names, conversion losses, and output safety rules. The separate [HAR 1.2 subset importer](HAR.md) accepts only its documented fields and emits this capture format with a bounded loss report.

## Replay report: `doppelstate.replay/v1`

`replay` produces:

- `format`, `simulator`, and `trace` identifiers;
- `plan_hash`: `fnv1a64:` followed by 16 lowercase hexadecimal digits;
- `responses`: ordered records containing `sequence`, `request_id`, `status`, `headers`, and `body`;
- `effects`: one record per request with `sequence`, `request_id`, and `state_differences` from immediately before to immediately after that request;
- `response_differences`: ordered status/body mismatches with expected and actual values;
- `final_state_diff`: structural differences from simulator initial state to actual final state;
- `final_state`: actual state after all requests.

Reads, error responses, HTTP 429 injection, and response-only schema drift have empty per-request state differences unless the underlying engine request actually changed state. Effects and final differences use the same deterministic `changed`/`missing`/`extra` representation and JSON Pointer paths as comparison output.

Within an existing replay format version, new report fields must be additive and deserializable with defaults when older reports omit them. In particular, `plan_hash` defaults to an empty string and `effects` and `final_state_diff` default to empty arrays when reading pre-addition v1 reports. Writers always emit the current complete shape; changing existing field meaning or requiring a new field without a compatibility default requires a new format identifier.

The plan hash covers compact canonical JSON containing simulator format, initial state, field rules, operations, trace format, and the ordered request IDs/methods/paths/headers/bodies/injections. Object keys are canonically ordered. Simulator/trace display names, simulator description, expected responses, and expected final state do not affect the hash; any behavior-defining input or request reordering does. FNV-1a 64 is stable across processes and platforms but is not cryptographic or collision-resistant, so this hash is a compact plan identity, not a security authenticator.

Use `replay --report json SPEC TRACE` to select the machine-readable output explicitly. `json` is currently the only accepted report value and remains the default when the option is omitted.

Each replay starts with a fresh engine. No timestamps, random values, environment lookups, or network calls enter output, so equivalent inputs produce byte-equivalent pretty-printed JSON.

## Comparison output

`compare` replays from the same initial state and emits `matches`, response differences, state differences, expected final state, and actual final state. State difference paths are RFC 6901 JSON Pointers such as `/resources/todos/todo-2/completed`.

`matches` is true only when both response and final-state difference arrays are empty.
