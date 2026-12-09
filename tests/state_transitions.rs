use doppelstate::engine::{Engine, Request};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

fn engine() -> Engine {
    Engine::new(
        SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap(),
    )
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
