# Data formats

Doppelstate currently has two input formats and one replay output format. Format identifiers are required strings, not numeric versions. A reader rejects unknown identifiers rather than guessing at compatibility. Incompatible changes require a new identifier and updated documentation.

All JSON object fields not documented for a format are rejected. Resource records themselves may contain arbitrary JSON fields.

## Simulator spec: `doppelstate.simulator/v1`

A spec declares its initial state and every route the engine may execute. See [`fixtures/todo.simulator.json`](../fixtures/todo.simulator.json) for the complete example.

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
- `initial_state.resources`: a non-empty map from collection names to resource maps. Resource maps are keyed by ID. Every record must be a JSON object whose string `id` equals its map key.
- `operations`: a non-empty ordered array. Operation names and method/path route pairs must be unique. Each operation references a declared collection.

### Operations

| `action` | Typical route | Behavior |
| --- | --- | --- |
| `list` | `GET /todos` | Returns an array sorted by resource map key. |
| `get` | `GET /todos/{id}` | Returns one record or a 404 response. |
| `create` | `POST /todos` | Requires an object body with a new, non-empty string `id`; returns 201 or 409. |
| `update` | `PATCH /todos/{id}` | Shallow-merges an object body into an existing record; IDs are immutable. |
| `delete` | `DELETE /todos/{id}` | Removes an existing record and returns 204 with a null body. |

`get`, `update`, and `delete` paths must end in `/{id}`; `list` and `create` paths must not. Methods and static path segments match exactly. Paths are local route keys, not URLs: there is no query parsing, percent decoding, host matching, or network listener.

Malformed JSON, unsupported versions, duplicate routes or names, unknown resource references, invalid initial records, and action/path mismatches are validation errors.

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
- `method`, `path`, and optional `body`: the request passed to the engine.
- `expected.status` and `expected.body`: compared exactly with the actual response. Headers are recorded but are not part of v1 response expectations.
- `expected_final_state`: the complete expected state, not a patch. Comparison reports missing, extra, and changed values.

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

The engine is not called. Doppelstate returns status 429, a deterministic `rate_limited` error body, and the declared `retry-after` header. No resource transition occurs. If `retry_after` is omitted, it defaults to `"1"`.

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

The engine handles the request normally. Doppelstate then removes the listed response-object fields and adds/replaces the declared fields, in that order. Stored state is unchanged by this response transformation. Schema drift requires an object response body; applying it to an array, scalar, or null is a replay error.

## Replay report: `doppelstate.replay/v1`

`replay` produces:

- `format`, `simulator`, and `trace` identifiers;
- `responses`: ordered records containing `sequence`, `request_id`, `status`, `headers`, and `body`;
- `response_differences`: ordered status/body mismatches with expected and actual values;
- `final_state`: actual state after all requests.

Each replay starts with a fresh engine. No timestamps, random values, environment lookups, or network calls enter output, so equivalent inputs produce byte-equivalent pretty-printed JSON.

## Comparison output

`compare` replays from the same initial state and emits `matches`, response differences, state differences, expected final state, and actual final state. State difference paths are RFC 6901 JSON Pointers such as `/resources/todos/todo-2/completed`.

`matches` is true only when both response and final-state difference arrays are empty.
