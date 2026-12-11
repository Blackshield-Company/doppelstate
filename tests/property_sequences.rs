use std::collections::BTreeSet;

use doppelstate::diff::{StateDifferenceKind, compare_states};
use doppelstate::engine::{Engine, Request};
use doppelstate::spec::{SimulatorSpec, State};
use doppelstate::trace::Trace;
use serde_json::{Value, json};

const SPEC: &str = include_str!("../fixtures/todo.simulator.json");
const TRACE: &str = include_str!("../fixtures/todo.trace.json");

fn spec() -> SimulatorSpec {
    SimulatorSpec::from_json_str(SPEC).unwrap()
}

fn request(method: &str, path: &str, body: Option<Value>) -> Request {
    Request {
        method: method.into(),
        path: path.into(),
        body,
    }
}

fn cartesian(alphabet: &[&str], length: usize) -> Vec<Vec<String>> {
    let mut rows = vec![Vec::new()];
    for _ in 0..length {
        let mut next = Vec::new();
        for row in rows {
            for value in alphabet {
                let mut row = row.clone();
                row.push((*value).to_owned());
                next.push(row);
            }
        }
        rows = next;
    }
    rows
}

#[test]
fn generated_route_shapes_are_deterministic_and_reads_never_mutate() {
    let initial = spec().initial_state;
    let mut first = Engine::new(spec());
    let mut second = Engine::new(spec());
    let mut cases = 0;
    for length in 0..=4 {
        for segments in cartesian(&["items", "item", "a", "", "{id}", "x?y"], length) {
            let path = format!("/{}", segments.join("/"));
            for method in ["GET", "get"] {
                let response = first.handle(request(method, &path, None));
                assert_eq!(
                    response,
                    second.handle(request(method, &path, None)),
                    "{method} {path:?}"
                );
                assert!(
                    matches!(response.status, 200 | 400 | 404),
                    "{method} {path:?}"
                );
                assert_eq!(first.snapshot(), initial, "{method} {path:?}");
                assert_eq!(second.snapshot(), initial, "{method} {path:?}");
                cases += 1;
            }
        }
    }
    assert_eq!(cases, 3110);
}

#[test]
fn every_multibyte_aware_truncation_of_valid_documents_is_rejected() {
    let spec = SPEC.trim().replace("local-todos", "local-todos-é");
    let trace = TRACE.trim().replace("Replay me", "Replay mé");
    let mut checked = 0;
    for (index, _) in spec.char_indices() {
        assert!(
            SimulatorSpec::from_json_str(&spec[..index]).is_err(),
            "spec prefix {index}"
        );
        checked += 1;
    }
    for (index, _) in trace.char_indices() {
        assert!(
            Trace::from_json_str(&trace[..index]).is_err(),
            "trace prefix {index}"
        );
        checked += 1;
    }
    assert!(checked > 2_000);

    for malformed in [
        format!("{SPEC} null"),
        SPEC.replacen("{", "[", 1),
        TRACE.replacen("\"requests\"", "\"request\"", 1),
    ] {
        assert!(
            SimulatorSpec::from_json_str(&malformed).is_err()
                || Trace::from_json_str(&malformed).is_err()
        );
    }
}

#[test]
fn generated_request_and_reset_sequences_remain_replayable() {
    #[derive(Clone)]
    enum Step {
        Request(Request),
        Reset,
    }

    let mut steps = Vec::new();
    let mut random = 0x4d595df4d0f33173_u64;
    for index in 0..200 {
        random = random
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        if random.is_multiple_of(9) {
            steps.push(Step::Reset);
            continue;
        }
        let id = format!("todo-{}", (random as usize + index) % 6);
        let request = match random % 6 {
            0 => request("POST", "/todos", Some(json!({"id": id, "title": index}))),
            1 => request(
                "PATCH",
                &format!("/todos/{id}"),
                Some(json!({"completed": index.is_multiple_of(2)})),
            ),
            2 => request("DELETE", &format!("/todos/{id}"), None),
            3 => request("GET", &format!("/todos/{id}"), None),
            4 => request("GET", "/todos?sort=title&order=desc", None),
            _ => request("POST", "/todos", Some(json!({"id": "bad/id"}))),
        };
        steps.push(Step::Request(request));
    }

    let initial = spec().initial_state;
    let mut first = Engine::new(spec());
    let mut second = Engine::new(spec());
    for (index, step) in steps.iter().enumerate() {
        match step {
            Step::Request(request) => {
                let before = first.snapshot();
                let response = first.handle(request.clone());
                assert_eq!(response, second.handle(request.clone()), "step {index}");
                assert_eq!(first.snapshot(), second.snapshot(), "step {index}");
                if response.status == 200 && request.method == "GET" {
                    assert_eq!(first.snapshot(), before, "read mutated at step {index}");
                }
            }
            Step::Reset => {
                first.reset();
                second.reset();
                assert_eq!(first.snapshot(), initial, "reset at step {index}");
                assert_eq!(second.snapshot(), initial, "reset at step {index}");
            }
        }
    }
    first.reset();
    second.reset();
    assert_eq!(first.snapshot(), initial);
    assert_eq!(second.snapshot(), initial);
}

#[test]
fn generated_json_pointer_tokens_escape_uniquely_and_resolve() {
    let mut paths = BTreeSet::new();
    let mut cases = 0;
    for length in 1..=3 {
        for parts in cartesian(&["~", "/", "0", "1", "a"], length) {
            let key = parts.join("");
            let expected = serde_json::from_value::<State>(json!({
                "resources": {"c": {"r": {"id": "r", &key: "old"}}}
            }))
            .unwrap();
            let actual = serde_json::from_value::<State>(json!({
                "resources": {"c": {"r": {"id": "r", &key: "new"}}}
            }))
            .unwrap();
            let differences = compare_states(&expected, &actual);
            assert_eq!(differences.len(), 1, "key {key:?}");
            let difference = &differences[0];
            assert_eq!(difference.kind, StateDifferenceKind::Changed);
            assert_eq!(
                serde_json::to_value(&expected)
                    .unwrap()
                    .pointer(&difference.path),
                Some(&json!("old")),
                "key {key:?}"
            );
            assert_eq!(
                serde_json::to_value(&actual)
                    .unwrap()
                    .pointer(&difference.path),
                Some(&json!("new")),
                "key {key:?}"
            );
            assert!(
                paths.insert(difference.path.clone()),
                "duplicate path for {key:?}"
            );
            cases += 1;
        }
    }
    assert_eq!(cases, 155);
    assert_eq!(paths.len(), cases);
}
