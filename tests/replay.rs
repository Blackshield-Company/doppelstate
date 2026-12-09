use doppelstate::replay::{REPLAY_FORMAT_V1, replay};
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::{TRACE_FORMAT_V1, Trace};

fn spec() -> SimulatorSpec {
    SimulatorSpec::from_json_str(include_str!("../fixtures/todo.simulator.json")).unwrap()
}

fn trace() -> Trace {
    Trace::from_json_str(include_str!("../fixtures/todo.trace.json")).unwrap()
}

#[test]
fn replays_requests_in_order_with_byte_stable_output() {
    let trace = trace();
    let first = replay(&spec(), &trace).unwrap();
    let second = replay(&spec(), &trace).unwrap();

    assert_eq!(first, second);
    assert_eq!(
        serde_json::to_string_pretty(&first).unwrap(),
        serde_json::to_string_pretty(&second).unwrap()
    );
    assert_eq!(first.format, REPLAY_FORMAT_V1);
    assert!(first.response_differences.is_empty());
    assert_eq!(first.final_state, trace.expected_final_state);
    assert_eq!(first.responses.len(), trace.requests.len());
    for (index, response) in first.responses.iter().enumerate() {
        assert_eq!(response.sequence, index);
        assert_eq!(response.request_id, trace.requests[index].id);
    }
    assert_eq!(first.responses[2].body["completed"], false);
    assert_eq!(first.responses[3].body["completed"], true);
}

#[test]
fn injected_429_and_schema_drift_are_deterministic_and_do_not_corrupt_state() {
    let trace = trace();
    let first = replay(&spec(), &trace).unwrap();
    let second = replay(&spec(), &trace).unwrap();
    assert_eq!(first, second);
    assert!(first.response_differences.is_empty());

    let rate_limited = first
        .responses
        .iter()
        .find(|response| response.request_id == "rate-limit-create")
        .unwrap();
    assert_eq!(rate_limited.status, 429);
    assert_eq!(rate_limited.headers["retry-after"], "1");
    assert_eq!(rate_limited.body["error"]["code"], "rate_limited");

    let blocked_write = first
        .responses
        .iter()
        .find(|response| response.request_id == "check-rate-limit-no-write")
        .unwrap();
    assert_eq!(blocked_write.status, 404);
    assert!(!first.final_state.resources["todos"].contains_key("todo-3"));

    let drifted = first
        .responses
        .iter()
        .find(|response| response.request_id == "drift-final-read")
        .unwrap();
    assert!(drifted.body.get("completed").is_none());
    assert_eq!(drifted.body["legacy_done"], true);
    let stored = &first.final_state.resources["todos"]["todo-2"];
    assert_eq!(stored["completed"], true);
    assert!(stored.get("legacy_done").is_none());
}

#[test]
fn reports_expected_response_mismatches_without_stopping_replay() {
    let mut trace = trace();
    trace.requests[1].expected.status = 200;
    trace.requests[1].expected.body["title"] = "Wrong title".into();

    let report = replay(&spec(), &trace).unwrap();
    assert_eq!(report.responses.len(), trace.requests.len());
    assert_eq!(report.response_differences.len(), 2);
    assert_eq!(report.response_differences[0].kind, "status");
    assert_eq!(report.response_differences[1].kind, "body");
    assert_eq!(report.response_differences[0].request_id, "create-second");
}

#[test]
fn validates_trace_version_structure_and_request_ids() {
    let input = include_str!("../fixtures/todo.trace.json");
    let unsupported = input.replace(TRACE_FORMAT_V1, "doppelstate.trace/v99");
    let error = Trace::from_json_str(&unsupported).unwrap_err();
    assert!(error.to_string().contains("unsupported trace format"));

    let mut duplicate: serde_json::Value = serde_json::from_str(input).unwrap();
    duplicate["requests"][1]["id"] = "list-initial".into();
    let error = Trace::from_json_str(&duplicate.to_string()).unwrap_err();
    assert!(error.to_string().contains("duplicate request ID"));

    let error = Trace::from_json_str("{broken").unwrap_err();
    assert!(error.to_string().contains("JSON"));
}
