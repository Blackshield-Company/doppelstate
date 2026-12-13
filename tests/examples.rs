use std::path::PathBuf;
use std::process::Command;

use doppelstate::compare::compare;
use doppelstate::replay::replay;
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

#[test]
fn included_examples_compare_cleanly_and_replay_deterministically() {
    for name in ["todo", "notes", "inventory"] {
        let spec = SimulatorSpec::from_json_str(
            &std::fs::read_to_string(fixture(&format!("{name}.simulator.json"))).unwrap(),
        )
        .unwrap();
        let trace = Trace::from_json_str(
            &std::fs::read_to_string(fixture(&format!("{name}.trace.json"))).unwrap(),
        )
        .unwrap();
        let comparison = compare(&spec, &trace).unwrap();
        assert!(comparison.matches, "{name}: {comparison:?}");
        let first = replay(&spec, &trace).unwrap();
        let second = replay(&spec, &trace).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.final_state, trace.expected_final_state);
        assert_eq!(first.effects.len(), trace.requests.len());
    }
}

#[test]
fn notes_example_works_through_every_file_based_cli_command() {
    let validate = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("validate")
        .arg(fixture("notes.simulator.json"))
        .output()
        .unwrap();
    assert!(
        validate.status.success(),
        "{}",
        String::from_utf8_lossy(&validate.stderr)
    );

    let replay = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("replay")
        .arg("--report")
        .arg("json")
        .arg(fixture("notes.simulator.json"))
        .arg(fixture("notes.trace.json"))
        .output()
        .unwrap();
    assert!(
        replay.status.success(),
        "{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&replay.stdout).unwrap();
    assert_eq!(report["simulator"], "local-notes");
    assert_eq!(report["responses"].as_array().unwrap().len(), 9);
    assert!(
        report["response_differences"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    let compare = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("compare")
        .arg(fixture("notes.simulator.json"))
        .arg(fixture("notes.trace.json"))
        .output()
        .unwrap();
    assert!(
        compare.status.success(),
        "{}",
        String::from_utf8_lossy(&compare.stderr)
    );
    let report: serde_json::Value = serde_json::from_slice(&compare.stdout).unwrap();
    assert_eq!(report["matches"], true);
}
