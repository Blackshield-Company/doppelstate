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
