use doppelstate::engine::{Engine, Request};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

fn engine() -> Engine {
    let spec = json!({
        "format": "doppelstate.simulator/v1",
        "name": "queries",
        "initial_state": {"resources": {"todos": {
            "a": {"id": "a", "title": "beta", "completed": true, "score": 2, "note": "true", "group": "x", "a/b": "slash key", "nullable": null},
            "b": {"id": "b", "title": "gamma", "completed": false, "score": 10, "note": true, "group": "x"},
            "c": {"id": "c", "title": "alpha", "completed": true, "score": 2, "note": "2", "group": "y"},
            "d": {"id": "d", "title": "delta", "completed": false, "group": "x"}
        }}},
        "operations": [
            {"name": "list", "method": "GET", "path": "/todos", "resource": "todos", "action": "list"},
            {"name": "get", "method": "GET", "path": "/todos/{id}", "resource": "todos", "action": "get"},
            {"name": "create", "method": "POST", "path": "/todos", "resource": "todos", "action": "create"},
            {"name": "update", "method": "PATCH", "path": "/todos/{id}", "resource": "todos", "action": "update"},
            {"name": "delete", "method": "DELETE", "path": "/todos/{id}", "resource": "todos", "action": "delete"}
        ]
    });
    Engine::new(SimulatorSpec::from_json_str(&spec.to_string()).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

fn ids(engine: &mut Engine, query: &str) -> Vec<String> {
    let response = engine.handle(request("GET", query, None));
    assert_eq!(response.status, 200, "{query}: {}", response.body);
    response
        .body
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["id"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn filters_match_typed_top_level_values_in_resource_id_order() {
    let mut engine = engine();
    assert_eq!(ids(&mut engine, "/todos?completed=true"), ["a", "c"]);
    assert_eq!(ids(&mut engine, "/todos?completed=false"), ["b", "d"]);
    assert_eq!(ids(&mut engine, "/todos?score=2"), ["a", "c"]);
    assert_eq!(ids(&mut engine, "/todos?title=alpha"), ["c"]);
    assert_eq!(ids(&mut engine, "/todos?nullable=null"), ["a"]);
    assert_eq!(
        ids(&mut engine, "/todos?unknown=value"),
        Vec::<String>::new()
    );
    assert_eq!(ids(&mut engine, "/todos?completed=true&group=x"), ["a"]);
}

#[test]
fn filter_strings_are_unquoted_unless_they_look_like_json() {
    let mut engine = engine();
    assert_eq!(ids(&mut engine, "/todos?note=true"), ["b"]);
    assert_eq!(ids(&mut engine, "/todos?note=%22true%22"), ["a"]);
    assert_eq!(ids(&mut engine, "/todos?note=2"), Vec::<String>::new());
    assert_eq!(ids(&mut engine, "/todos?note=%222%22"), ["c"]);
    assert_eq!(ids(&mut engine, "/todos?a%2Fb=slash+key"), ["a"]);
    assert_eq!(ids(&mut engine, "/todos?title=%61lpha"), ["c"]);
}

#[test]
fn sorting_is_numeric_or_lexical_with_stable_id_tiebreaks() {
    let mut engine = engine();
    assert_eq!(ids(&mut engine, "/todos?sort=score"), ["a", "c", "b", "d"]);
    assert_eq!(
        ids(&mut engine, "/todos?sort=score&order=desc"),
        ["b", "a", "c", "d"]
    );
    assert_eq!(ids(&mut engine, "/todos?sort=title"), ["c", "a", "d", "b"]);
    assert_eq!(
        ids(&mut engine, "/todos?sort=title&order=desc"),
        ["b", "d", "a", "c"]
    );
    assert_eq!(
        ids(&mut engine, "/todos?completed=true&sort=title"),
        ["c", "a"]
    );
}

#[test]
fn mixed_number_sort_is_total_and_exact_above_two_to_53() {
    let mut spec: Value =
        serde_json::from_str(include_str!("../fixtures/todo.simulator.json")).unwrap();
    let records = spec["initial_state"]["resources"]["todos"]
        .as_object_mut()
        .unwrap();
    records.clear();
    records.insert(
        "integer-first".into(),
        json!({"id": "integer-first", "score": 9_007_199_254_740_993_u64}),
    );
    records.insert(
        "integer-second".into(),
        json!({"id": "integer-second", "score": 9_007_199_254_740_994_u64}),
    );
    records.insert(
        "float".into(),
        json!({"id": "float", "score": 9_007_199_254_740_992.0}),
    );
    let mut engine = Engine::new(SimulatorSpec::from_json_str(&spec.to_string()).unwrap());

    assert_eq!(
        ids(&mut engine, "/todos?sort=score"),
        ["integer-first", "integer-second", "float"]
    );
    assert_eq!(
        ids(&mut engine, "/todos?sort=score&order=desc"),
        ["float", "integer-second", "integer-first"]
    );
}

#[test]
fn missing_sort_values_stay_last_in_both_directions() {
    let mut engine = engine();
    for query in ["/todos?sort=score", "/todos?sort=score&order=desc"] {
        assert_eq!(ids(&mut engine, query).last().unwrap(), "d");
    }
}

#[test]
fn malformed_queries_return_400_without_changing_state() {
    let mut engine = engine();
    let initial = engine.snapshot();
    for query in [
        "/todos?completed",
        "/todos?completed=true&completed=false",
        "/todos?sort=title&sort=score",
        "/todos?order=desc",
        "/todos?sort=",
        "/todos?sort=title&order=up",
        "/todos?completed=%",
        "/todos?completed=%GG",
        "/todos?completed=%FF",
        "/todos?completed=true&&sort=title",
        "/todos?completed=true&",
        "/todos?=value",
    ] {
        let response = engine.handle(request("GET", query, None));
        assert_eq!(response.status, 400, "{query}: {}", response.body);
        assert_eq!(response.body["error"]["code"], "invalid_query");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn non_list_routes_reject_queries_without_changing_state() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let cases = [
        request("GET", "/todos/a?verbose=1", None),
        request("POST", "/todos?verbose=1", Some(json!({"id": "new"}))),
        request(
            "PATCH",
            "/todos/a?verbose=1",
            Some(json!({"title": "changed"})),
        ),
        request("DELETE", "/todos/a?verbose=1", None),
    ];
    for request in cases {
        let response = engine.handle(request);
        assert_eq!(response.status, 400);
        assert_eq!(response.body["error"]["code"], "invalid_query");
    }
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn empty_item_route_queries_are_absent() {
    let mut engine = engine();
    let response = engine.handle(request("GET", "/todos/a?", None));
    assert_eq!(response.status, 200);
    assert_eq!(response.body["id"], "a");

    let response = engine.handle(request(
        "PATCH",
        "/todos/a?",
        Some(json!({"title": "changed"})),
    ));
    assert_eq!(response.status, 200);
    assert_eq!(response.body["title"], "changed");
}

#[test]
fn query_results_are_repeatable_across_reset_and_writes() {
    let mut engine = engine();
    let query = "/todos?completed=true&sort=score&order=desc";
    let reference = engine.handle(request("GET", query, None));
    for _ in 0..5 {
        assert_eq!(engine.handle(request("GET", query, None)), reference);
    }
    engine.handle(request(
        "POST",
        "/todos",
        Some(json!({"id": "e", "title": "epsilon", "completed": true, "score": 1})),
    ));
    assert_eq!(ids(&mut engine, query), ["a", "c", "e"]);
    engine.reset();
    assert_eq!(engine.handle(request("GET", query, None)), reference);
}
