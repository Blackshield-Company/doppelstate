use doppelstate::spec::{SIMULATOR_FORMAT_V1, SimulatorSpec};

const TODO_SPEC: &str = include_str!("../fixtures/todo.simulator.json");

#[test]
fn loads_and_validates_a_versioned_simulator_spec() {
    let spec = SimulatorSpec::from_json_str(TODO_SPEC).expect("todo spec should be valid");

    assert_eq!(spec.format, SIMULATOR_FORMAT_V1);
    assert_eq!(spec.name, "local-todos");
    assert_eq!(spec.operations.len(), 5);
    assert!(spec.initial_state.resources.contains_key("todos"));
}

#[test]
fn rejects_malformed_json_and_unsupported_versions() {
    let malformed =
        SimulatorSpec::from_json_str("{not json").expect_err("malformed JSON should be rejected");
    assert!(malformed.to_string().contains("JSON"));

    let unsupported = TODO_SPEC.replace(SIMULATOR_FORMAT_V1, "doppelstate.simulator/v99");
    let error = SimulatorSpec::from_json_str(&unsupported)
        .expect_err("an unsupported format version should be rejected");
    assert!(error.to_string().contains("unsupported simulator format"));
}

#[test]
fn rejects_duplicate_routes_and_unknown_resource_references() {
    let mut duplicate: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    let mut first = duplicate["operations"][0].clone();
    first["name"] = serde_json::Value::String("list_todos_again".into());
    duplicate["operations"].as_array_mut().unwrap().push(first);
    let error = SimulatorSpec::from_json_str(&duplicate.to_string())
        .expect_err("duplicate routes should be rejected");
    assert!(error.to_string().contains("duplicate route"));

    let unknown = TODO_SPEC.replace("\"resource\": \"todos\"", "\"resource\": \"missing\"");
    let error = SimulatorSpec::from_json_str(&unknown)
        .expect_err("operations must reference an initial resource collection");
    assert!(error.to_string().contains("unknown resource"));
}

#[test]
fn initial_state_rejects_empty_and_reserved_id_characters() {
    for id in ["", "a/b", "a?b", "a#b", "a%b"] {
        let mut spec: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
        let records = spec["initial_state"]["resources"]["todos"]
            .as_object_mut()
            .unwrap();
        records.clear();
        records.insert(id.into(), serde_json::json!({"id": id}));

        let Err(error) = SimulatorSpec::from_json_str(&spec.to_string()) else {
            panic!("initial-state ID {id:?} should be rejected");
        };
        assert!(
            error.to_string().contains("non-empty single path segment"),
            "unexpected error for ID {id:?}: {error}"
        );
    }
}

#[test]
fn rejects_same_method_static_and_id_route_overlap() {
    let mut spec: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    let mut static_route = spec["operations"][0].clone();
    static_route["name"] = "list_special_todo".into();
    static_route["path"] = "/todos/special".into();
    spec["operations"]
        .as_array_mut()
        .unwrap()
        .push(static_route);

    let Err(error) = SimulatorSpec::from_json_str(&spec.to_string()) else {
        panic!("an ambiguous static/{{id}} route overlap should be rejected");
    };
    assert!(
        error.to_string().contains("ambiguous route"),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_nonterminal_id_placeholders() {
    let mut spec: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    let mut nonterminal = spec["operations"][0].clone();
    nonterminal["name"] = "list_todo_details".into();
    nonterminal["path"] = "/todos/{id}/details".into();
    spec["operations"].as_array_mut().unwrap().push(nonterminal);

    let Err(error) = SimulatorSpec::from_json_str(&spec.to_string()) else {
        panic!("a nonterminal {{id}} placeholder should be rejected");
    };
    assert!(
        error.to_string().contains("nonterminal `{id}`"),
        "unexpected error: {error}"
    );
}

#[test]
fn rejects_multiple_id_placeholders() {
    let mut spec: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    let mut multiple = spec["operations"][1].clone();
    multiple["name"] = "get_todo_with_two_ids".into();
    multiple["path"] = "/todos/{id}/{id}".into();
    spec["operations"].as_array_mut().unwrap().push(multiple);

    let Err(error) = SimulatorSpec::from_json_str(&spec.to_string()) else {
        panic!("multiple {{id}} placeholders should be rejected");
    };
    assert!(
        error.to_string().contains("multiple `{id}` placeholders"),
        "unexpected error: {error}"
    );
}

#[test]
fn update_semantics_are_explicit_and_validated() {
    let mut invalid: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    invalid["operations"][3]["update_semantics"] = serde_json::json!("recursive");
    assert!(SimulatorSpec::from_json_str(&invalid.to_string()).is_err());

    let mut non_update: serde_json::Value = serde_json::from_str(TODO_SPEC).unwrap();
    non_update["operations"][1]["update_semantics"] = serde_json::json!("merge_patch");
    let error = SimulatorSpec::from_json_str(&non_update.to_string()).unwrap_err();
    assert!(error.to_string().contains("only for update actions"));
}
