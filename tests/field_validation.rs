use doppelstate::engine::{Engine, Request};
use doppelstate::spec::SimulatorSpec;
use serde_json::{Value, json};

fn spec() -> Value {
    json!({
        "format": "doppelstate.simulator/v1",
        "name": "validated-notes",
        "fields": {"notes": {
            "title": {"required": true, "type": "string"},
            "pinned": {"required": true, "type": "boolean"},
            "position": {"type": "integer"},
            "metadata": {"type": "object"},
            "tags": {"type": "array"}
        }},
        "initial_state": {"resources": {"notes": {
            "note-1": {"id": "note-1", "title": "Initial", "pinned": false, "position": 1}
        }}},
        "operations": [
            {"name": "create", "method": "POST", "path": "/notes", "resource": "notes", "action": "create"},
            {"name": "update", "method": "PATCH", "path": "/notes/{id}", "resource": "notes", "action": "update"},
            {"name": "get", "method": "GET", "path": "/notes/{id}", "resource": "notes", "action": "get"}
        ]
    })
}

fn engine() -> Engine {
    Engine::new(SimulatorSpec::from_json_str(&spec().to_string()).unwrap())
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

fn field_errors(response: &Value) -> Vec<(&str, &str)> {
    response["error"]["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|error| {
            (
                error["pointer"].as_str().unwrap(),
                error["code"].as_str().unwrap(),
            )
        })
        .collect()
}

#[test]
fn create_reports_every_declared_field_error_in_pointer_order() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "POST",
        "/notes",
        Some(json!({
            "id": "note-2",
            "title": 42,
            "pinned": "yes",
            "position": 1.5,
            "metadata": [],
            "tags": "not-an-array"
        })),
    ));

    assert_eq!(response.status, 422);
    assert_eq!(response.body["error"]["code"], "validation_failed");
    assert_eq!(
        field_errors(&response.body),
        [
            ("/metadata", "invalid_type"),
            ("/pinned", "invalid_type"),
            ("/position", "invalid_type"),
            ("/tags", "invalid_type"),
            ("/title", "invalid_type"),
        ]
    );
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn create_aggregates_id_required_and_type_errors() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "POST",
        "/notes",
        Some(json!({"id": "bad/id", "pinned": null, "position": "first"})),
    ));

    assert_eq!(response.status, 422);
    assert_eq!(
        field_errors(&response.body),
        [
            ("/id", "invalid_id"),
            ("/pinned", "required"),
            ("/position", "invalid_type"),
            ("/title", "required"),
        ]
    );
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn update_is_partial_but_rejects_all_invalid_supplied_fields_atomically() {
    let mut engine = engine();
    let initial = engine.snapshot();
    let response = engine.handle(request(
        "PATCH",
        "/notes/note-1",
        Some(json!({"title": null, "pinned": "yes", "position": 2.5})),
    ));

    assert_eq!(response.status, 422);
    assert_eq!(
        field_errors(&response.body),
        [
            ("/pinned", "invalid_type"),
            ("/position", "invalid_type"),
            ("/title", "required"),
        ]
    );
    assert_eq!(engine.snapshot(), initial);

    let valid = engine.handle(request(
        "PATCH",
        "/notes/note-1",
        Some(json!({"title": "Changed", "position": null, "extra": {"allowed": true}})),
    ));
    assert_eq!(valid.status, 200);
    assert_eq!(valid.body["title"], "Changed");
    assert_eq!(valid.body["pinned"], false);
    assert_eq!(valid.body["position"], Value::Null);
    assert!(valid.body.as_object().unwrap().contains_key("position"));
    assert_eq!(valid.body["extra"], json!({"allowed": true}));
}

#[test]
fn valid_create_and_validation_failures_are_repeatable() {
    let mut engine = engine();
    let invalid = request(
        "POST",
        "/notes",
        Some(json!({"id": "note-2", "title": null, "pinned": 1})),
    );
    let first = engine.handle(invalid.clone());
    let second = engine.handle(invalid);
    assert_eq!(first, second);

    let created = engine.handle(request(
        "POST",
        "/notes",
        Some(json!({
            "id": "note-2",
            "title": "Valid",
            "pinned": true,
            "position": 2,
            "metadata": {"nested": true},
            "tags": ["local"],
            "undeclared": 3
        })),
    ));
    assert_eq!(created.status, 201, "{}", created.body);
    assert_eq!(created.body["undeclared"], 3);
    assert_eq!(engine.snapshot().resources["notes"].len(), 2);
}

#[test]
fn schemas_validate_collection_names_field_names_and_initial_records() {
    let mut unknown = spec();
    unknown["fields"]["missing"] = json!({"title": {"type": "string"}});
    let error = SimulatorSpec::from_json_str(&unknown.to_string()).unwrap_err();
    assert!(error.to_string().contains("unknown resource `missing`"));

    let mut id = spec();
    id["fields"]["notes"]["id"] = json!({"type": "string"});
    let error = SimulatorSpec::from_json_str(&id.to_string()).unwrap_err();
    assert!(error.to_string().contains("built-in `id` rule"));

    let mut blank = spec();
    blank["fields"]["notes"][""] = json!({"type": "string"});
    let error = SimulatorSpec::from_json_str(&blank.to_string()).unwrap_err();
    assert!(error.to_string().contains("field names"));

    let mut initial = spec();
    initial["initial_state"]["resources"]["notes"]["note-1"]["pinned"] = json!("no");
    let error = SimulatorSpec::from_json_str(&initial.to_string()).unwrap_err();
    assert!(error.to_string().contains("/pinned"));
    assert!(error.to_string().contains("Expected a boolean"));

    let mut missing = spec();
    missing["initial_state"]["resources"]["notes"]["note-1"]
        .as_object_mut()
        .unwrap()
        .remove("title");
    let error = SimulatorSpec::from_json_str(&missing.to_string()).unwrap_err();
    assert!(error.to_string().contains("/title"));
}

#[test]
fn empty_schema_maps_preserve_legacy_id_errors() {
    let mut value = spec();
    value["fields"]["notes"] = json!({});
    let mut engine = Engine::new(SimulatorSpec::from_json_str(&value.to_string()).unwrap());
    let initial = engine.snapshot();

    let create = engine.handle(request("POST", "/notes", Some(json!({"title": "No ID"}))));
    assert_eq!(create.status, 422);
    assert_eq!(create.body["error"]["code"], "invalid_id");
    assert!(create.body["error"].get("fields").is_none());

    let update = engine.handle(request(
        "PATCH",
        "/notes/note-1",
        Some(json!({"id": "note-2", "title": "Must not change"})),
    ));
    assert_eq!(update.status, 422);
    assert_eq!(update.body["error"]["code"], "invalid_id");
    assert!(update.body["error"].get("fields").is_none());
    assert_eq!(engine.snapshot(), initial);
}

#[test]
fn schemas_reject_unknown_rule_shapes_and_types() {
    let mut unknown = spec();
    unknown["fields"]["notes"]["title"]["minimum"] = json!(1);
    assert!(SimulatorSpec::from_json_str(&unknown.to_string()).is_err());

    let mut kind = spec();
    kind["fields"]["notes"]["title"]["type"] = json!("text");
    assert!(SimulatorSpec::from_json_str(&kind.to_string()).is_err());
}
