use doppelstate::engine::{Engine, Request};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

fn engine() -> Engine {
    Engine::new(
        SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap(),
    )
}

fn merge_engine() -> Engine {
    let mut spec: Value =
        serde_json::from_str(include_str!("../fixtures/todo.simulator.json")).unwrap();
    let update = spec["operations"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|operation| operation["action"] == "update")
        .unwrap();
    update["update_semantics"] = Value::String("merge_patch".into());
    Engine::new(SimulatorSpec::from_json_str(&spec.to_string()).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

#[test]
fn applies_resource_transitions_in_request_order() {
    let mut engine = engine();

    let created = engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "todo-2", "title": "Replay me", "completed": false})),
    ));
    assert_eq!(created.status, 201);
    assert_eq!(created.body["title"], "Replay me");

    let updated = engine.handle(request(
        "PATCH",
        "/todos/todo-2",
        Some(json!({"completed": true})),
    ));
    assert_eq!(updated.status, 200);
    assert_eq!(updated.body["completed"], true);

    let snapshot = engine.snapshot();
    assert_eq!(snapshot.resources["todos"].len(), 2);

    let deleted = engine.handle(request("DELETE", "/todos/todo-1", None));
    assert_eq!(deleted.status, 204);
    assert_eq!(deleted.body, Value::Null);
    assert_eq!(
        engine.handle(request("GET", "/todos/todo-1", None)).status,
        404
    );
    assert_eq!(engine.snapshot().resources["todos"].len(), 1);

    assert_eq!(
        snapshot.resources["todos"].len(),
        2,
        "snapshots are detached"
    );
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-2"]["completed"],
        true
    );
}

#[test]
fn reset_restores_initial_state_and_instances_are_isolated() {
    let spec =
        SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap();
    let mut first = Engine::new(spec.clone());
    let mut second = Engine::new(spec);

    let initial = first.snapshot();
    assert_eq!(initial, second.snapshot());
    let create = request(
        "POST",
        "/todos",
        Some(json!({"id": "shared-id", "title": "Same input", "completed": false})),
    );
    let first_response = first.handle(create.clone());
    let second_response = second.handle(create);
    assert_eq!(first_response, second_response);
    assert_eq!(first.snapshot(), second.snapshot());

    first.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "first-only", "title": "Isolated", "completed": false})),
    ));
    assert!(!second.snapshot().resources["todos"].contains_key("first-only"));

    first.reset();
    assert_eq!(first.snapshot(), initial);
    assert_eq!(second.snapshot().resources["todos"].len(), 2);
    second.reset();
    assert_eq!(first.snapshot(), second.snapshot());
    assert_eq!(first.snapshot().resources["todos"].len(), 1);
}

#[test]
fn create_rejects_empty_and_reserved_id_characters() {
    for id in ["", "a/b", "a?b", "a#b", "a%b"] {
        let mut engine = engine();
        let response = engine.handle(request(
            "POST",
            "/todos",
            Some(json!({"id": id, "title": "Unroutable"})),
        ));

        assert_eq!(response.status, 422, "ID {id:?} should be rejected");
        assert_eq!(response.body["error"]["code"], "invalid_id");
        assert_eq!(engine.snapshot().resources["todos"].len(), 1);
    }
}

#[test]
fn valid_created_id_works_with_all_item_routes() {
    let mut engine = engine();
    let created = engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "todo-2", "title": "Routable"})),
    ));
    assert_eq!(created.status, 201);

    let fetched = engine.handle(request("GET", "/todos/todo-2", None));
    assert_eq!(fetched.status, 200);
    assert_eq!(fetched.body["id"], "todo-2");

    let updated = engine.handle(request(
        "PATCH",
        "/todos/todo-2",
        Some(json!({"title": "Updated"})),
    ));
    assert_eq!(updated.status, 200);
    assert_eq!(updated.body["title"], "Updated");

    let deleted = engine.handle(request("DELETE", "/todos/todo-2", None));
    assert_eq!(deleted.status, 204);
    assert_eq!(
        engine.handle(request("GET", "/todos/todo-2", None)).status,
        404
    );
}

#[test]
fn default_update_shallow_replaces_objects_and_stores_null() {
    let mut engine = engine();
    engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"metadata": {"a": 1, "b": 2}})),
    ));
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"metadata": {"a": null, "c": 3}, "optional": null})),
    ));

    assert_eq!(response.status, 200);
    assert_eq!(response.body["metadata"], json!({"a": null, "c": 3}));
    assert!(response.body.as_object().unwrap().contains_key("optional"));
    assert_eq!(response.body["optional"], Value::Null);
}

#[test]
fn update_applies_nested_json_merge_patch_atomically() {
    let mut engine = merge_engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({
            "metadata": {
                "owner": "ada",
                "flags": {"a": true, "b": false},
                "history": [1, 2]
            }
        })),
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.body["metadata"]["owner"], "ada");

    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({
            "metadata": {
                "owner": null,
                "flags": {"a": null, "c": true},
                "history": [3]
            },
            "missing": null
        })),
    ));
    assert_eq!(response.status, 200);
    assert_eq!(
        response.body["metadata"],
        json!({"flags": {"b": false, "c": true}, "history": [3]})
    );
    assert!(response.body.get("missing").is_none());
    assert_eq!(response.body["id"], "todo-1");
    assert_eq!(
        response.body["title"],
        initial.resources["todos"]["todo-1"]["title"]
    );
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"],
        response.body
    );
}

#[test]
fn merge_patch_replaces_an_object_when_the_patch_is_a_scalar() {
    let mut engine = merge_engine();
    engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"metadata": {"nested": true}})),
    ));
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"metadata": "compact"})),
    ));

    assert_eq!(response.status, 200);
    assert_eq!(response.body["metadata"], "compact");
}

#[test]
fn update_rejects_non_string_patch_id() {
    let mut engine = engine();
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"id": 42, "title": "Must not be applied"})),
    ));

    assert_eq!(response.status, 422);
    assert_eq!(response.body["error"]["code"], "invalid_id");
    assert_eq!(
        response.body["error"]["message"],
        "Resource IDs cannot be changed"
    );
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Write a simulator spec"
    );
}

#[test]
fn update_rejects_mismatched_string_patch_id() {
    let mut engine = engine();
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"id": "todo-2", "title": "Must not be applied"})),
    ));

    assert_eq!(response.status, 422);
    assert_eq!(response.body["error"]["code"], "invalid_id");
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Write a simulator spec"
    );
}

#[test]
fn update_accepts_matching_string_patch_id() {
    let mut engine = engine();
    let response = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"id": "todo-1", "title": "Updated"})),
    ));

    assert_eq!(response.status, 200);
    assert_eq!(response.body["id"], "todo-1");
    assert_eq!(response.body["title"], "Updated");
    assert_eq!(
        engine.snapshot().resources["todos"]["todo-1"]["title"],
        "Updated"
    );
}
