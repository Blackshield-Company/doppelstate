//! Negative and table-driven route-matching tests.
//!
//! These complement the unit test in `src/engine.rs` by exercising the public
//! engine and spec-validation APIs with requests and route shapes that must not
//! match, must not mutate state, or must be rejected before execution.

use doppelstate::engine::{Engine, Request};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

const TODO_SPEC: &str = include_str!("../fixtures/todo.simulator.json");

fn todo_engine() -> Engine {
    Engine::new(SimulatorSpec::from_json_str(TODO_SPEC).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

fn assert_route_not_found(engine: &mut Engine, method: &str, path: &str, body: Option<Value>) {
    let before = engine.snapshot();
    let response = engine.handle(request(method, path, body));
    assert_eq!(
        response.status, 404,
        "{method} {path:?} should not match any route"
    );
    assert_eq!(
        response.body["error"]["code"], "route_not_found",
        "{method} {path:?} should be an unmatched route, not a missing resource"
    );
    assert_eq!(
        engine.snapshot(),
        before,
        "{method} {path:?} must not change state"
    );
}

#[test]
fn unknown_paths_are_route_not_found_without_state_changes() {
    let mut engine = todo_engine();
    for path in [
        "/",
        "/unknown",
        "/todo",
        "/todoss",
        "/TODOS",
        "/todos/todo-1/details",
        "/todos/todo-1/details/more",
        "/api/todos",
        "/api/todos/todo-1",
    ] {
        assert_route_not_found(&mut engine, "GET", path, None);
    }
}

#[test]
fn wrong_methods_are_route_not_found_and_do_not_fall_through() {
    let mut engine = todo_engine();
    let cases = [
        // Methods that exist elsewhere in the spec, applied to the wrong shape.
        ("POST", "/todos/todo-1"),
        ("PATCH", "/todos"),
        ("DELETE", "/todos"),
        // Methods that the spec never declares.
        ("PUT", "/todos"),
        ("PUT", "/todos/todo-1"),
        ("HEAD", "/todos"),
        ("OPTIONS", "/todos/todo-1"),
        // Method matching is exact and case-sensitive.
        ("get", "/todos"),
        ("Get", "/todos/todo-1"),
        ("post", "/todos"),
        ("delete", "/todos/todo-1"),
        // Surrounding whitespace is not trimmed.
        (" GET", "/todos"),
        ("GET ", "/todos"),
        ("", "/todos"),
    ];
    for (method, path) in cases {
        let body = Some(json!({"id": "todo-9", "title": "Must not be created"}));
        assert_route_not_found(&mut engine, method, path, body);
    }
    assert_eq!(engine.snapshot().resources["todos"].len(), 1);
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Write a simulator spec"
    );
}

#[test]
fn trailing_slashes_and_empty_segments_never_match() {
    let mut engine = todo_engine();
    let cases = [
        ("GET", "/todos/"),
        ("POST", "/todos/"),
        ("GET", "/todos//"),
        ("GET", "/todos/todo-1/"),
        ("PATCH", "/todos/todo-1/"),
        ("DELETE", "/todos/todo-1/"),
        ("GET", "//todos"),
        ("GET", "//todos/todo-1"),
        ("GET", "/todos//todo-1"),
        ("DELETE", "/todos//todo-1"),
        ("GET", ""),
        ("GET", "todos"),
        ("GET", "todos/todo-1"),
    ];
    for (method, path) in cases {
        let body = Some(json!({"id": "todo-9", "completed": true}));
        assert_route_not_found(&mut engine, method, path, body);
    }
}

#[test]
fn paths_are_literal_route_keys_without_query_or_percent_decoding() {
    let mut engine = todo_engine();

    // A query string is part of the literal path, so the static list route does
    // not match and the item route sees a different (missing) ID.
    assert_route_not_found(&mut engine, "GET", "/todos?completed=true", None);
    let with_query = engine.handle(request("GET", "/todos/todo-1?verbose=1", None));
    assert_eq!(with_query.status, 404);
    assert_eq!(with_query.body["error"]["code"], "not_found");

    // Percent-encoded characters are not decoded before matching.
    let encoded = engine.handle(request("GET", "/todos/todo%2D1", None));
    assert_eq!(encoded.status, 404);
    assert_eq!(encoded.body["error"]["code"], "not_found");
    let encoded_slash = engine.handle(request("GET", "/todos/todo-1%2Fextra", None));
    assert_eq!(encoded_slash.status, 404);
    assert_eq!(encoded_slash.body["error"]["code"], "not_found");

    // The literal route still works afterwards.
    assert_eq!(
        engine.handle(request("GET", "/todos/todo-1", None)).status,
        200
    );
}

#[test]
fn item_routes_distinguish_missing_resources_from_missing_routes() {
    let mut engine = todo_engine();
    for method in ["GET", "PATCH", "DELETE"] {
        let body = (method == "PATCH").then(|| json!({"completed": true}));
        let response = engine.handle(request(method, "/todos/todo-404", body));
        assert_eq!(response.status, 404, "{method} on a missing ID");
        assert_eq!(response.body["error"]["code"], "not_found");
    }
    assert_eq!(engine.snapshot().resources["todos"].len(), 1);
}

/// A spec with two collections, a nested collection route, and a same-shape
/// static route that is only legal because it uses a different method.
fn multi_route_spec() -> Value {
    json!({
        "format": "doppelstate.simulator/v1",
        "name": "routes",
        "initial_state": {
            "resources": {
                "todos": {"todo-1": {"id": "todo-1"}},
                "notes": {"note-1": {"id": "note-1"}}
            }
        },
        "operations": [
            {"name": "list_todos", "method": "GET", "path": "/todos", "resource": "todos", "action": "list"},
            {"name": "get_todo", "method": "GET", "path": "/todos/{id}", "resource": "todos", "action": "get"},
            {"name": "create_special", "method": "POST", "path": "/todos/special", "resource": "todos", "action": "create"},
            {"name": "list_notes", "method": "GET", "path": "/v1/notes", "resource": "notes", "action": "list"},
            {"name": "get_note", "method": "GET", "path": "/v1/notes/{id}", "resource": "notes", "action": "get"},
            {"name": "delete_note", "method": "DELETE", "path": "/v1/notes/{id}", "resource": "notes", "action": "delete"}
        ]
    })
}

#[test]
fn same_shape_static_and_id_routes_are_allowed_across_different_methods() {
    let spec = SimulatorSpec::from_json_str(&multi_route_spec().to_string())
        .expect("different methods cannot make static and {id} routes ambiguous");
    let mut engine = Engine::new(spec);

    // GET /todos/special is the item route with ID `special`, not the POST route.
    let get_special = engine.handle(request("GET", "/todos/special", None));
    assert_eq!(get_special.status, 404);
    assert_eq!(get_special.body["error"]["code"], "not_found");

    // POST /todos/special is the static create route, and creates in `todos`.
    let created = engine.handle(request(
        "POST",
        "/todos/special",
        Some(json!({"id": "special"})),
    ));
    assert_eq!(created.status, 201);
    let get_special = engine.handle(request("GET", "/todos/special", None));
    assert_eq!(get_special.status, 200);
    assert_eq!(get_special.body["id"], "special");

    // POST to the collection path is not declared in this spec.
    assert_route_not_found(&mut engine, "POST", "/todos", Some(json!({"id": "x"})));
}

#[test]
fn routes_dispatch_to_their_own_collection() {
    let spec = SimulatorSpec::from_json_str(&multi_route_spec().to_string()).unwrap();
    let mut engine = Engine::new(spec);

    // The nested notes routes do not match without their static prefix.
    assert_route_not_found(&mut engine, "GET", "/notes", None);
    assert_route_not_found(&mut engine, "GET", "/notes/note-1", None);
    assert_route_not_found(&mut engine, "GET", "/v2/notes/note-1", None);

    // A todo ID is not visible through the notes routes and vice versa.
    let wrong_collection = engine.handle(request("GET", "/v1/notes/todo-1", None));
    assert_eq!(wrong_collection.status, 404);
    assert_eq!(wrong_collection.body["error"]["code"], "not_found");
    let wrong_collection = engine.handle(request("GET", "/todos/note-1", None));
    assert_eq!(wrong_collection.status, 404);
    assert_eq!(wrong_collection.body["error"]["code"], "not_found");

    let deleted = engine.handle(request("DELETE", "/v1/notes/note-1", None));
    assert_eq!(deleted.status, 204);
    let state = engine.snapshot();
    assert!(state.resources["notes"].is_empty());
    assert!(state.resources["todos"].contains_key("todo-1"));
    assert_route_not_found(&mut engine, "DELETE", "/todos/todo-1", None);
}

fn spec_with_extra_operations(extra: Vec<Value>) -> Value {
    let mut spec: Value = serde_json::from_str(TODO_SPEC).unwrap();
    spec["operations"].as_array_mut().unwrap().extend(extra);
    spec
}

#[test]
fn same_method_static_and_id_shape_overlap_table() {
    // `GET /todos/special` after `GET /todos/{id}` is covered in spec_validation.rs.
    let cases = [
        // A root-level item route overlaps every one-segment static route.
        (
            vec![
                json!({"name": "get_root", "method": "GET", "path": "/{id}", "resource": "todos", "action": "get"}),
            ],
            true,
        ),
        // Item route declared before a same-method static route in a new prefix.
        (
            vec![
                json!({"name": "get_archived", "method": "GET", "path": "/archive/{id}", "resource": "todos", "action": "get"}),
                json!({"name": "list_archive_all", "method": "GET", "path": "/archive/all", "resource": "todos", "action": "list"}),
            ],
            true,
        ),
        // Different segment counts are not ambiguous.
        (
            vec![
                json!({"name": "list_special", "method": "GET", "path": "/todos/special/all", "resource": "todos", "action": "list"}),
            ],
            false,
        ),
        // Different static prefixes are not ambiguous.
        (
            vec![
                json!({"name": "list_other", "method": "GET", "path": "/other/special", "resource": "todos", "action": "list"}),
            ],
            false,
        ),
        // Two item routes with different static prefixes are not ambiguous.
        (
            vec![
                json!({"name": "get_other", "method": "GET", "path": "/other/{id}", "resource": "todos", "action": "get"}),
            ],
            false,
        ),
    ];

    for (extra, ambiguous) in cases {
        let description = extra
            .iter()
            .map(|operation| format!("{} {}", operation["method"], operation["path"]))
            .collect::<Vec<_>>()
            .join(", ");
        let result = SimulatorSpec::from_json_str(&spec_with_extra_operations(extra).to_string());
        match (ambiguous, result) {
            (true, Ok(_)) => panic!("{description} should be rejected as ambiguous"),
            (true, Err(error)) => assert!(
                error.to_string().contains("ambiguous route"),
                "unexpected error for {description}: {error}"
            ),
            (false, Err(error)) => panic!("{description} should be valid: {error}"),
            (false, Ok(_)) => {}
        }
    }
}

#[test]
fn ambiguity_is_rejected_regardless_of_declaration_order() {
    let item = json!({"name": "get_widget", "method": "GET", "path": "/widgets/{id}", "resource": "todos", "action": "get"});
    let fixed = json!({"name": "list_widget_new", "method": "GET", "path": "/widgets/new", "resource": "todos", "action": "list"});
    for extra in [
        vec![item.clone(), fixed.clone()],
        vec![fixed.clone(), item.clone()],
    ] {
        let Err(error) =
            SimulatorSpec::from_json_str(&spec_with_extra_operations(extra).to_string())
        else {
            panic!("an ambiguous route pair should be rejected in either order");
        };
        assert!(
            error.to_string().contains("ambiguous route"),
            "unexpected error: {error}"
        );
    }
}

#[test]
fn route_shape_and_action_mismatches_are_rejected() {
    let cases = [
        // `list`/`create` must not contain `{id}`.
        (
            "list_by_id",
            "GET",
            "/todos/{id}/all",
            "list",
            "nonterminal",
        ),
        (
            "list_item",
            "GET",
            "/items/{id}",
            "list",
            "incompatible path",
        ),
        (
            "create_item",
            "PUT",
            "/items/{id}",
            "create",
            "incompatible path",
        ),
        // `get`/`update`/`delete` need a terminal `{id}`.
        ("get_all", "GET", "/items", "get", "incompatible path"),
        (
            "update_all",
            "PATCH",
            "/items",
            "update",
            "incompatible path",
        ),
        (
            "delete_all",
            "DELETE",
            "/items",
            "delete",
            "incompatible path",
        ),
        // Placeholder syntax is an exact segment; partial braces are literal.
        (
            "get_prefixed",
            "GET",
            "/items/x{id}",
            "get",
            "incompatible path",
        ),
        (
            "get_named",
            "GET",
            "/items/{todo_id}",
            "get",
            "incompatible path",
        ),
        // Methods and paths must be present and absolute.
        ("blank_method", " ", "/items", "list", "absolute path"),
        ("relative_path", "GET", "items", "list", "absolute path"),
        ("empty_path", "GET", "", "list", "absolute path"),
    ];

    for (name, method, path, action, expected) in cases {
        let extra = json!({"name": name, "method": method, "path": path, "resource": "todos", "action": action});
        let Err(error) =
            SimulatorSpec::from_json_str(&spec_with_extra_operations(vec![extra]).to_string())
        else {
            panic!("{method} {path:?} with action {action} should be rejected");
        };
        assert!(
            error.to_string().contains(expected),
            "unexpected error for {method} {path:?} ({action}): {error}"
        );
    }
}
