use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use doppelstate::capture::Capture;
use doppelstate::capture::{
    CAPTURE_FORMAT_V1, MAX_CAPTURE_BYTES, MAX_CAPTURE_ENTRIES, MAX_CAPTURE_HEADERS, REDACTED,
    convert_capture, write_converted_trace,
};
use doppelstate::spec::SimulatorSpec;
use doppelstate::trace::Trace;
use serde_json::{Value, json};

const CAPTURE: &str = include_str!("../fixtures/notes.capture.json");
const GOLDEN: &str = include_str!("../fixtures/notes.capture.trace.json");
const SPEC: &str = include_str!("../fixtures/notes.simulator.json");
static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("fixtures")
        .join(name)
}

fn test_dir(name: &str) -> PathBuf {
    let sequence = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target/capture-tests")
        .join(format!("{name}-{}-{sequence}", std::process::id()));
    fs::create_dir_all(&path).unwrap();
    path
}

fn spec() -> SimulatorSpec {
    SimulatorSpec::from_json_str(SPEC).unwrap()
}

fn entry() -> Value {
    json!({
        "request": {"method": "GET", "path": "/notes"},
        "response": {"status": 200, "body": []}
    })
}

#[test]
fn golden_conversion_is_deterministic_and_compares_cleanly_through_cli() {
    let capture = Capture::from_json_str(CAPTURE).unwrap();
    let conversion = convert_capture(&capture, &spec()).unwrap();
    assert_eq!(conversion.redactions, 2);
    assert_eq!(conversion.trace, Trace::from_json_str(GOLDEN).unwrap());

    let directory = test_dir("golden");
    let first = directory.join("first.json");
    let second = directory.join("second.json");
    for output in [&first, &second] {
        let result = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
            .arg("convert-capture")
            .arg(fixture("notes.capture.json"))
            .arg("--spec")
            .arg(fixture("notes.simulator.json"))
            .arg("--output")
            .arg(output)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        let summary: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert_eq!(summary["requests"], 3);
        assert_eq!(summary["redactions"], 2);
        assert_eq!(fs::read_to_string(output).unwrap(), GOLDEN);
    }
    assert_eq!(fs::read(&first).unwrap(), fs::read(&second).unwrap());

    let comparison = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("compare")
        .arg(fixture("notes.simulator.json"))
        .arg(&first)
        .output()
        .unwrap();
    assert!(
        comparison.status.success(),
        "{}",
        String::from_utf8_lossy(&comparison.stderr)
    );
    let report: Value = serde_json::from_slice(&comparison.stdout).unwrap();
    assert_eq!(report["matches"], true);
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn conversion_redacts_headers_queries_and_nested_request_and_response_fields() {
    let input = json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "../../name-is-not-a-path",
        "entries": [{
            "request": {
                "method": "GET",
                "path": "/notes?pinned=true&access%5Ftoken=do-not-leak-query",
                "headers": [
                    {"name": "X-API-Key", "value": "do-not-leak-header"},
                    {"name": "X-Request-Id", "value": "kept"}
                ],
                "body": {
                    "password": "do-not-leak-password",
                    "nested": [{"refresh_token": "do-not-leak-refresh"}, {"safe": "kept"}]
                }
            },
            "response": {
                "status": 200,
                "body": {
                    "access_token": "do-not-leak-access",
                    "credentials": {"secret": "do-not-leak-secret"},
                    "safe": "kept"
                }
            }
        }]
    });
    let capture = Capture::from_json_str(&input.to_string()).unwrap();
    let conversion = convert_capture(&capture, &spec()).unwrap();
    assert_eq!(conversion.redactions, 6);
    let request = &conversion.trace.requests[0];
    assert_eq!(
        request.path,
        format!("/notes?pinned=true&access%5Ftoken={REDACTED}")
    );
    assert_eq!(request.headers["X-API-Key"], REDACTED);
    assert_eq!(request.headers["X-Request-Id"], "kept");
    assert_eq!(request.body.as_ref().unwrap()["password"], REDACTED);
    assert_eq!(
        request.body.as_ref().unwrap()["nested"][0]["refresh_token"],
        REDACTED
    );
    assert_eq!(request.body.as_ref().unwrap()["nested"][1]["safe"], "kept");
    assert_eq!(request.expected.body["access_token"], REDACTED);
    assert_eq!(request.expected.body["credentials"], REDACTED);
    assert_eq!(request.expected.body["safe"], "kept");
    let serialized = serde_json::to_string(&conversion.trace).unwrap();
    assert!(!serialized.contains("do-not-leak"));
}

#[test]
fn malformed_and_oversized_captures_are_rejected_deterministically() {
    let mut cases = vec![
        json!({"format": "other", "name": "x", "entries": [entry()]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "", "entries": [entry()]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": []}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [[]]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [entry()], "extra": true}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [{
            "request": {"method": "GET", "path": "https://example.test/notes"},
            "response": {"status": 200, "body": []}
        }]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [{
            "request": {"method": "GET", "path": "/notes#fragment"},
            "response": {"status": 200, "body": []}
        }]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [{
            "request": {"method": "GET", "path": "/notes", "headers": [
                {"name": "X-Test", "value": "one"}, {"name": "x-test", "value": "two"}
            ]},
            "response": {"status": 200, "body": []}
        }]}),
        json!({"format": CAPTURE_FORMAT_V1, "name": "x", "entries": [{
            "request": {"method": "GET", "path": "/notes"},
            "response": {"status": 99, "body": []}
        }]}),
    ];
    cases.push(json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "x",
        "entries": vec![entry(); MAX_CAPTURE_ENTRIES + 1]
    }));
    let mut header_entry = entry();
    header_entry["request"]["headers"] = (0..MAX_CAPTURE_HEADERS + 1)
        .map(|index| json!({"name": format!("x-{index}"), "value": "x"}))
        .collect::<Vec<_>>()
        .into();
    cases.push(json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "x",
        "entries": [header_entry]
    }));

    for case in cases {
        let input = case.to_string();
        let first = Capture::from_json_str(&input).unwrap_err().to_string();
        let second = Capture::from_json_str(&input).unwrap_err().to_string();
        assert_eq!(first, second, "{input}");
    }
    let oversized = " ".repeat(MAX_CAPTURE_BYTES + 1);
    assert!(Capture::from_json_str(&oversized).is_err());
}

#[test]
fn every_character_boundary_truncation_of_the_capture_is_rejected() {
    let capture = CAPTURE.trim();
    for (index, _) in capture.char_indices() {
        assert!(
            Capture::from_json_str(&capture[..index]).is_err(),
            "capture prefix {index}"
        );
    }
}

#[test]
fn converted_trace_output_never_overwrites_or_creates_parent_directories() {
    let directory = test_dir("output");
    let output = directory.join("trace.json");
    let trace = Trace::from_json_str(GOLDEN).unwrap();
    write_converted_trace(&output, &trace).unwrap();
    write_converted_trace(&output, &trace).unwrap_err();
    assert_eq!(fs::read_to_string(&output).unwrap(), GOLDEN);

    let missing_output = directory.join("missing/trace.json");
    write_converted_trace(&missing_output, &trace).unwrap_err();
    assert!(!missing_output.parent().unwrap().exists());
    fs::remove_dir_all(directory).unwrap();
}

#[cfg(unix)]
#[test]
fn converted_trace_output_refuses_symbolic_links() {
    let directory = test_dir("symlink");
    let target = directory.join("target.json");
    fs::write(&target, "unchanged").unwrap();
    let link = directory.join("link.json");
    std::os::unix::fs::symlink(&target, &link).unwrap();
    let trace = Trace::from_json_str(GOLDEN).unwrap();
    write_converted_trace(&link, &trace).unwrap_err();
    assert_eq!(fs::read_to_string(&target).unwrap(), "unchanged");

    let absent_target = directory.join("absent.json");
    let dangling = directory.join("dangling.json");
    std::os::unix::fs::symlink(&absent_target, &dangling).unwrap();
    write_converted_trace(&dangling, &trace).unwrap_err();
    assert!(!absent_target.exists());
    fs::remove_dir_all(directory).unwrap();
}
