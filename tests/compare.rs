use doppelstate::compare::compare;
use doppelstate::diff::StateDifferenceKind;
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;
use serde_json::json;

fn spec() -> SimulatorSpec {
    SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap()
}

fn trace() -> Trace {
    Trace::from_json_str(include_str!("../fixtures/todo.trace.json")).unwrap()
}

#[test]
fn matching_expected_and_actual_final_states_compare_cleanly() {
    let trace = trace();
    let report = compare(&spec(), &trace).unwrap();

    assert!(report.matches);
    assert!(report.response_differences.is_empty());
    assert!(report.state_differences.is_empty());
    assert_eq!(report.expected_final_state, trace.expected_final_state);
    assert_eq!(report.actual_final_state, trace.expected_final_state);
}

#[test]
fn state_mismatches_report_changed_missing_and_extra_values() {
    let mut trace = trace();
    let todo = trace
        .expected_final_state
        .resources
        .get_mut("todos")
        .unwrap()
        .get_mut("todo-2")
        .unwrap()
        .as_object_mut()
        .unwrap();
    todo.insert("completed".into(), json!(false));
    todo.insert("priority".into(), json!("high"));
    todo.remove("title");

    let report = compare(&spec(), &trace).unwrap();
    assert!(!report.matches);
    assert_eq!(report.state_differences.len(), 3);

    let changed = &report.state_differences[0];
    assert_eq!(changed.kind, StateDifferenceKind::Changed);
    assert_eq!(changed.path, "/resources/todos/todo-2/completed");
    assert_eq!(changed.expected, Some(json!(false)));
    assert_eq!(changed.actual, Some(json!(true)));

    let missing = &report.state_differences[1];
    assert_eq!(missing.kind, StateDifferenceKind::Missing);
    assert_eq!(missing.path, "/resources/todos/todo-2/priority");
    assert_eq!(missing.expected, Some(json!("high")));
    assert_eq!(missing.actual, None);

    let extra = &report.state_differences[2];
    assert_eq!(extra.kind, StateDifferenceKind::Extra);
    assert_eq!(extra.path, "/resources/todos/todo-2/title");
    assert_eq!(extra.expected, None);
    assert_eq!(extra.actual, Some(json!("Replay me")));
}
