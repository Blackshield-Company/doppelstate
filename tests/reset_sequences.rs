//! Reset, repeat, and isolation sequences.
//!
//! `state_transitions.rs` covers a single reset and two isolated instances.
//! These tests cover repeated and interleaved reset cycles, state that must not
//! leak across a reset, clone semantics, and isolation between replays.

use doppelstate::compare::compare;
use doppelstate::engine::{Engine, Request, Response};
use doppelstate::replay::replay;
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;
use serde_json::{Value, json};

fn spec() -> SimulatorSpec {
    SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap()
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

/// A sequence that creates, updates, deletes an initial record, and hits
/// conflict, not-found, and invalid-body paths.
fn mutating_sequence() -> Vec<Request> {
    vec![
        request(
            "POST",
            "/todos",
            Some(json!({"id": "todo-2", "title": "New"})),
        ),
        request(
            "POST",
            "/todos",
            Some(json!({"id": "todo-2", "title": "Dup"})),
        ),
        request("PATCH", "/todos/todo-1", Some(json!({"completed": true}))),
        request("PATCH", "/todos/todo-2", Some(json!([1, 2]))),
        request("DELETE", "/todos/todo-1", None),
        request("GET", "/todos/todo-1", None),
        request("DELETE", "/todos/todo-1", None),
        request("GET", "/todos", None),
    ]
}

fn run(engine: &mut Engine, requests: &[Request]) -> Vec<Response> {
    requests
        .iter()
        .map(|request| engine.handle(request.clone()))
        .collect()
}

#[test]
fn reset_on_a_fresh_engine_and_repeated_resets_are_no_ops() {
    let mut engine = Engine::new(spec());
    let initial = engine.snapshot();
    assert_eq!(initial, spec().initial_state);

    engine.reset();
    assert_eq!(engine.snapshot(), initial);
    for _ in 0..3 {
        engine.reset();
        assert_eq!(engine.snapshot(), initial);
    }

    run(&mut engine, &mutating_sequence());
    assert_ne!(engine.snapshot(), initial);
    engine.reset();
    engine.reset();
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn same_sequence_after_each_reset_yields_identical_responses_and_state() {
    let mut engine = Engine::new(spec());
    let requests = mutating_sequence();
    let reference_responses = run(&mut engine, &requests);
    let reference_state = engine.snapshot();

    // Sanity-check the reference so that the loop compares meaningful data.
    let statuses: Vec<u16> = reference_responses.iter().map(|r| r.status).collect();
    assert_eq!(statuses, [201, 409, 200, 422, 204, 404, 404, 200]);

    for cycle in 0..5 {
        engine.reset();
        assert_eq!(engine.snapshot(), spec().initial_state, "cycle {cycle}");
        assert_eq!(
            run(&mut engine, &requests),
            reference_responses,
            "cycle {cycle}"
        );
        assert_eq!(engine.snapshot(), reference_state, "cycle {cycle}");
    }
}

#[test]
fn created_and_deleted_records_do_not_leak_across_reset() {
    let mut engine = Engine::new(spec());
    run(&mut engine, &mutating_sequence());
    assert!(engine.snapshot().resources["todos"].contains_key("todo-2"));
    assert!(!engine.snapshot().resources["todos"].contains_key("todo-1"));

    engine.reset();

    // The created record is gone, so its ID can be created again.
    let get_created = engine.handle(request("GET", "/todos/todo-2", None));
    assert_eq!(get_created.status, 404);
    let recreate = engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "todo-2", "title": "Again"})),
    ));
    assert_eq!(recreate.status, 201);

    // The deleted initial record is back, unmodified, and conflicts again.
    let restored = engine.handle(request("GET", "/todos/todo-1", None));
    assert_eq!(restored.status, 200);
    assert_eq!(
        restored.body,
        spec().initial_state.resources["todos"]["todo-1"]
    );
    let conflict = engine.handle(request("POST", "/todos", Some(json!({"id": "todo-1"}))));
    assert_eq!(conflict.status, 409);
}

#[test]
fn reset_restores_fields_changed_by_update() {
    let mut engine = Engine::new(spec());
    let patched = engine.handle(request(
        "PATCH",
        "/todos/todo-1",
        Some(json!({"title": null, "tags": ["a"], "completed": true})),
    ));
    assert_eq!(patched.status, 200);
    assert_eq!(patched.body["title"], Value::Null);
    assert!(patched.body.as_object().unwrap().contains_key("title"));

    engine.reset();
    let record = &engine.snapshot().resources["todos"]["todo-1"];
    assert_eq!(record["title"], "Write a simulator spec");
    assert_eq!(record["completed"], false);
    assert!(record.get("tags").is_none());
}

#[test]
fn reset_and_snapshots_are_independent() {
    let mut engine = Engine::new(spec());
    run(&mut engine, &mutating_sequence());
    let before_reset = engine.snapshot();

    engine.reset();
    assert_ne!(engine.snapshot(), before_reset);
    assert!(before_reset.resources["todos"].contains_key("todo-2"));

    let mut after_reset = engine.snapshot();
    after_reset.resources.get_mut("todos").unwrap().clear();
    assert_eq!(engine.snapshot(), spec().initial_state);
}

#[test]
fn clones_are_isolated_and_reset_to_the_spec_initial_state() {
    let mut original = Engine::new(spec());
    original.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "before-clone"})),
    ));
    let mut clone = original.clone();
    assert_eq!(clone.snapshot(), original.snapshot());

    clone.handle(request("POST", "/todos", Some(json!({"id": "clone-only"}))));
    original.handle(request("DELETE", "/todos/todo-1", None));
    assert!(!original.snapshot().resources["todos"].contains_key("clone-only"));
    assert!(clone.snapshot().resources["todos"].contains_key("todo-1"));

    // Reset returns to the spec's initial state, not the state at clone time.
    clone.reset();
    assert_eq!(clone.snapshot(), spec().initial_state);
    assert!(original.snapshot().resources["todos"].contains_key("before-clone"));
    assert!(!original.snapshot().resources["todos"].contains_key("todo-1"));
}

#[test]
fn resets_on_one_engine_never_affect_another() {
    let requests = mutating_sequence();
    let mut reference = Engine::new(spec());
    let expected: Vec<Response> = run(&mut reference, &requests);

    // `restarting` resets after every request and replays the prefix, while
    // `steady` never resets. Neither may observe the other's resets or writes.
    let mut restarting = Engine::new(spec());
    let mut steady = Engine::new(spec());
    let mut steady_responses = Vec::new();
    for index in 0..requests.len() {
        restarting.reset();
        let restarted = run(&mut restarting, &requests[..=index]);
        assert_eq!(restarted, expected[..=index], "prefix {index}");

        steady_responses.push(steady.handle(requests[index].clone()));
        assert_eq!(steady_responses, expected[..=index], "prefix {index}");
        assert_eq!(restarting.snapshot(), steady.snapshot(), "prefix {index}");
    }
    assert_eq!(steady.snapshot(), reference.snapshot());

    restarting.reset();
    assert_eq!(restarting.snapshot(), spec().initial_state);
    assert_eq!(steady.snapshot(), reference.snapshot());
}

fn read_todo_one_trace() -> Trace {
    Trace::from_json_str(
        &json!({
            "format": "doppelstate.trace/v1",
            "name": "read-initial",
            "requests": [{
                "id": "get-initial",
                "method": "GET",
                "path": "/todos/todo-1",
                "expected": {
                    "status": 200,
                    "body": {"id": "todo-1", "title": "Write a simulator spec", "completed": false}
                }
            }],
            "expected_final_state": spec().initial_state
        })
        .to_string(),
    )
    .unwrap()
}

#[test]
fn every_replay_and_compare_starts_from_a_fresh_initial_state() {
    let spec = spec();
    let workflow = Trace::from_json_str(include_str!("../fixtures/todo.trace.json")).unwrap();
    let reader = read_todo_one_trace();

    // The workflow deletes todo-1; a later replay must still see it.
    let reference = replay(&spec, &workflow).unwrap();
    for _ in 0..3 {
        let read = replay(&spec, &reader).unwrap();
        assert!(read.response_differences.is_empty(), "{read:?}");
        assert_eq!(read.final_state, spec.initial_state);
        assert_eq!(replay(&spec, &workflow).unwrap(), reference);
        assert!(compare(&spec, &reader).unwrap().matches);
        assert!(compare(&spec, &workflow).unwrap().matches);
    }
}

#[test]
fn trace_that_returns_to_the_initial_state_compares_cleanly() {
    let spec = spec();
    let trace = Trace::from_json_str(
        &json!({
            "format": "doppelstate.trace/v1",
            "name": "round-trip",
            "requests": [
                {"id": "create", "method": "POST", "path": "/todos", "body": {"id": "tmp"},
                 "expected": {"status": 201, "body": {"id": "tmp"}}},
                {"id": "delete", "method": "DELETE", "path": "/todos/tmp",
                 "expected": {"status": 204, "body": null}},
                {"id": "gone", "method": "GET", "path": "/todos/tmp",
                 "expected": {"status": 404, "body": {"error": {"code": "not_found", "message": "Resource not found"}}}}
            ],
            "expected_final_state": spec.initial_state
        })
        .to_string(),
    )
    .unwrap();

    let report = compare(&spec, &trace).unwrap();
    assert!(report.matches, "{report:?}");
    assert_eq!(report.actual_final_state, spec.initial_state);
}
