use std::process::Command;

use doppelstate::diff::StateDifferenceKind;
use doppelstate::replay::{ReplayReport, plan_hash, replay};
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
fn replay_records_each_requests_state_effect_and_the_final_diff() {
    let trace = trace();
    let report = replay(&spec(), &trace).unwrap();
    assert_eq!(report.effects.len(), trace.requests.len());
    for (index, effect) in report.effects.iter().enumerate() {
        assert_eq!(effect.sequence, index);
        assert_eq!(effect.request_id, trace.requests[index].id);
    }
    for index in [0, 2, 5, 6, 7, 8] {
        assert!(
            report.effects[index].state_differences.is_empty(),
            "request {index} should not change state"
        );
    }

    let create = &report.effects[1].state_differences;
    assert_eq!(create.len(), 1);
    assert_eq!(create[0].kind, StateDifferenceKind::Extra);
    assert_eq!(create[0].path, "/resources/todos/todo-2");

    let update = &report.effects[3].state_differences;
    assert_eq!(update.len(), 1);
    assert_eq!(update[0].kind, StateDifferenceKind::Changed);
    assert_eq!(update[0].path, "/resources/todos/todo-2/completed");

    let delete = &report.effects[4].state_differences;
    assert_eq!(delete.len(), 1);
    assert_eq!(delete[0].kind, StateDifferenceKind::Missing);
    assert_eq!(delete[0].path, "/resources/todos/todo-1");

    let paths: Vec<_> = report
        .final_state_diff
        .iter()
        .map(|difference| (difference.path.as_str(), difference.kind))
        .collect();
    assert_eq!(
        paths,
        [
            ("/resources/todos/todo-1", StateDifferenceKind::Missing),
            ("/resources/todos/todo-2", StateDifferenceKind::Extra),
        ]
    );
}

#[test]
fn plan_hash_is_stable_and_ignores_names_and_expectations() {
    let spec = spec();
    let trace = trace();
    let original = plan_hash(&spec, &trace);
    assert_eq!(original, "fnv1a64:e9573212d6ebd366");
    assert_eq!(original, plan_hash(&spec, &trace));
    assert!(original.starts_with("fnv1a64:"));
    assert_eq!(original.len(), 24);
    assert_eq!(replay(&spec, &trace).unwrap().plan_hash, original);

    let mut renamed_spec = spec.clone();
    renamed_spec.name = "another-display-name".into();
    renamed_spec.description = "not behavior".into();
    assert_eq!(plan_hash(&renamed_spec, &trace), original);

    let mut changed_expectations = trace.clone();
    changed_expectations.name = "another-trace-name".into();
    changed_expectations.requests[0].expected.status = 599;
    changed_expectations.requests[0].expected.body = json!({"different": true});
    changed_expectations.expected_final_state.resources.clear();
    assert_eq!(plan_hash(&spec, &changed_expectations), original);
    assert_eq!(
        replay(&spec, &changed_expectations).unwrap().plan_hash,
        original
    );
}

#[test]
fn plan_hash_ignores_input_object_key_order() {
    let spec_json = include_str!("../fixtures/todo.simulator.json").replace(
        "\"id\": \"todo-1\",\n          \"title\": \"Write a simulator spec\",\n          \"completed\": false",
        "\"completed\": false,\n          \"title\": \"Write a simulator spec\",\n          \"id\": \"todo-1\"",
    );
    let trace_json = include_str!("../fixtures/todo.trace.json").replace(
        "\"id\": \"todo-2\",\n        \"title\": \"Replay me\",\n        \"completed\": false",
        "\"completed\": false,\n        \"id\": \"todo-2\",\n        \"title\": \"Replay me\"",
    );
    let reordered_spec = SimulatorSpec::from_json_str(&spec_json).unwrap();
    let reordered_trace = Trace::from_json_str(&trace_json).unwrap();
    assert_eq!(
        plan_hash(&reordered_spec, &reordered_trace),
        "fnv1a64:e9573212d6ebd366"
    );
}

#[test]
fn additive_replay_fields_default_when_reading_older_reports() {
    let report = replay(&spec(), &trace()).unwrap();
    let mut old = serde_json::to_value(report).unwrap();
    let object = old.as_object_mut().unwrap();
    object.remove("plan_hash");
    object.remove("effects");
    object.remove("final_state_diff");

    let old: ReplayReport = serde_json::from_value(old).unwrap();
    assert_eq!(old.plan_hash, "");
    assert!(old.effects.is_empty());
    assert!(old.final_state_diff.is_empty());
}

#[test]
fn plan_hash_changes_with_behavior_defining_input() {
    let spec = spec();
    let trace = trace();
    let original = plan_hash(&spec, &trace);

    let mut changed = trace.clone();
    changed.requests[0].method = "POST".into();
    assert_ne!(plan_hash(&spec, &changed), original);

    let mut changed = trace.clone();
    changed.requests[0].path = "/other".into();
    assert_ne!(plan_hash(&spec, &changed), original);

    let mut changed = trace.clone();
    changed.requests[0]
        .headers
        .insert("If-Match".into(), "\"*\"".into());
    assert_ne!(plan_hash(&spec, &changed), original);

    let mut changed = trace.clone();
    changed.requests[1].body = Some(json!({"id": "different"}));
    assert_ne!(plan_hash(&spec, &changed), original);

    let mut changed = trace.clone();
    changed.requests.swap(0, 1);
    assert_ne!(plan_hash(&spec, &changed), original);

    let mut changed_spec = spec.clone();
    changed_spec
        .initial_state
        .resources
        .get_mut("todos")
        .unwrap()
        .get_mut("todo-1")
        .unwrap()["title"] = json!("Different");
    assert_ne!(plan_hash(&changed_spec, &trace), original);

    let mut changed_spec = spec.clone();
    changed_spec.operations.reverse();
    assert_ne!(plan_hash(&changed_spec, &trace), original);

    let mut changed_spec = spec.clone();
    changed_spec.fields.insert(
        "todos".into(),
        serde_json::from_value(json!({"title": {"required": true, "type": "string"}})).unwrap(),
    );
    assert_ne!(plan_hash(&changed_spec, &trace), original);
}

#[test]
fn cli_accepts_explicit_json_reports_and_rejects_unknown_formats() {
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_doppelstate"))
            .arg("replay")
            .args(extra)
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/fixtures/todo.simulator.json"
            ))
            .arg(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/fixtures/todo.trace.json"
            ))
            .output()
            .unwrap()
    };
    let default = run(&[]);
    let explicit = run(&["--report", "json"]);
    assert!(default.status.success());
    assert!(explicit.status.success());
    assert_eq!(default.stdout, explicit.stdout);
    let report: serde_json::Value = serde_json::from_slice(&explicit.stdout).unwrap();
    assert_eq!(report["effects"].as_array().unwrap().len(), 9);
    assert!(
        report["plan_hash"]
            .as_str()
            .unwrap()
            .starts_with("fnv1a64:")
    );
    assert!(report["final_state_diff"].is_array());

    let invalid = run(&["--report", "yaml"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert!(String::from_utf8_lossy(&invalid.stderr).contains("invalid value 'yaml'"));
}
