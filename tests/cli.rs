use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

#[test]
fn compare_command_reports_matches_and_mismatch_details() {
    let matching = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("compare")
        .arg(fixture("todo.simulator.json"))
        .arg(fixture("todo.trace.json"))
        .output()
        .unwrap();
    assert!(
        matching.status.success(),
        "{}",
        String::from_utf8_lossy(&matching.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&matching.stdout).unwrap();
    assert_eq!(report["matches"], true);
    assert!(report["state_differences"].as_array().unwrap().is_empty());

    let mismatch = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("compare")
        .arg(fixture("todo.simulator.json"))
        .arg(fixture("todo.mismatch.trace.json"))
        .output()
        .unwrap();
    assert_eq!(mismatch.status.code(), Some(1));
    let report: serde_json::Value = serde_json::from_slice(&mismatch.stdout).unwrap();
    assert_eq!(report["matches"], false);
    assert_eq!(report["state_differences"][0]["kind"], "extra");
    assert_eq!(
        report["state_differences"][0]["path"],
        "/resources/todos/todo-1"
    );
    assert_eq!(
        report["actual_final_state"]["resources"]["todos"]["todo-1"]["id"],
        "todo-1"
    );
}

#[test]
fn replay_command_is_deterministic_and_emits_the_actual_responses() {
    let run = || {
        Command::new(env!("CARGO_BIN_EXE_doppelstate"))
            .arg("replay")
            .arg(fixture("todo.simulator.json"))
            .arg(fixture("todo.trace.json"))
            .output()
            .unwrap()
    };
    let first = run();
    let second = run();

    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    assert_eq!(first.stdout, second.stdout);
    let report: serde_json::Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(report["format"], "doppelstate.replay/v1");
    assert_eq!(report["responses"].as_array().unwrap().len(), 9);
    assert!(
        report["response_differences"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(report["responses"][6]["status"], 429);
    assert_eq!(
        report["final_state"]["resources"]["todos"]["todo-2"]["completed"],
        true
    );
}

#[test]
fn validate_command_accepts_the_included_spec() {
    let output = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("validate")
        .arg(fixture("todo.simulator.json"))
        .output()
        .unwrap();

    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["valid"], true);
    assert_eq!(report["simulator"], "local-todos");
    assert_eq!(report["operations"], 5);
}
