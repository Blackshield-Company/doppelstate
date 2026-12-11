use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

use doppelstate::capture::Capture;
use doppelstate::capture::{
    CAPTURE_FORMAT_V1, CaptureError, MAX_CAPTURE_BODY_DEPTH, MAX_CAPTURE_BYTES,
    MAX_CAPTURE_ENTRIES, MAX_CAPTURE_HEADERS, MAX_CONVERTED_TRACE_BYTES, REDACTED, convert_capture,
    write_converted_trace,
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

fn raw_capture(request_body: &str, response_body: &str) -> String {
    format!(
        r#"{{"format":"{CAPTURE_FORMAT_V1}","name":"x","entries":[{{"request":{{"method":"POST","path":"/notes","body":{request_body}}},"response":{{"status":200,"body":{response_body}}}}}]}}"#
    )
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
fn normalized_redaction_covers_each_credential_family_without_touching_path_segments() {
    let header_names = [
        "X-Auth-Token",
        "X-CSRF-Token",
        "X-Amz-Security-Token",
        "Private-Token",
        "X-Vault-Token",
        "X-Goog-Api-Key",
        "X-Jwt",
        "X-Client-Secret",
        "X-Password",
        "X-Signature",
        "X-Request-Id",
    ];
    let body_names = [
        "api_token",
        "auth_token",
        "jwt",
        "private_key",
        "client_secret",
        "user_password_hash",
        "authorization",
        "signature",
        "sig",
        "key",
        "safe",
    ];
    let query_names = [
        "key",
        "sig",
        "signature",
        "X-Amz-Signature",
        "api_token",
        "auth_token",
        "jwt",
        "private_key",
        "password",
        "client_secret",
        "safe",
    ];
    let headers = header_names
        .iter()
        .map(|name| json!({"name": name, "value": format!("do-not-leak-{name}")}))
        .collect::<Vec<_>>();
    let mut body = serde_json::Map::new();
    for name in body_names {
        body.insert(name.into(), json!(format!("do-not-leak-{name}")));
    }
    let query = query_names
        .iter()
        .map(|name| format!("{name}=do-not-leak-{name}"))
        .collect::<Vec<_>>()
        .join("&");
    let input = json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "redaction-families",
        "entries": [{
            "request": {
                "method": "POST",
                "path": format!("/hooks/do-not-redact-path-segment?{query}"),
                "headers": headers,
                "body": body
            },
            "response": {"status": 200, "body": {"safe": "kept"}}
        }]
    });
    let conversion = convert_capture(
        &Capture::from_json_str(&input.to_string()).unwrap(),
        &spec(),
    )
    .unwrap();
    let request = &conversion.trace.requests[0];
    assert_eq!(conversion.redactions, 30);
    for name in header_names {
        let expected = if name == "X-Request-Id" {
            "do-not-leak-X-Request-Id"
        } else {
            REDACTED
        };
        assert_eq!(request.headers[name], expected, "{name}");
    }
    for name in body_names {
        let expected = if name == "safe" {
            "do-not-leak-safe"
        } else {
            REDACTED
        };
        assert_eq!(request.body.as_ref().unwrap()[name], expected, "{name}");
    }
    for name in query_names {
        let expected = if name == "safe" {
            "safe=do-not-leak-safe".to_owned()
        } else {
            format!("{name}={REDACTED}")
        };
        assert!(
            request.path.contains(&expected),
            "{}: {expected}",
            request.path
        );
    }
    assert!(
        request
            .path
            .starts_with("/hooks/do-not-redact-path-segment?")
    );
    assert!(
        !serde_json::to_string(&conversion.trace)
            .unwrap()
            .contains("do-not-leak-X-Auth-Token")
    );
}

#[test]
fn redaction_handles_camel_case_names_and_leaves_ordinary_fields_alone() {
    let sensitive = [
        "sessionId",
        "privateKey",
        "accessKey",
        "JSESSIONID",
        "PHPSESSID",
        "signingKey",
        "hmacSig",
        "authToken",
        "clientSecret",
    ];
    let ordinary = [
        "author",
        "authority",
        "authored_at",
        "max_tokens",
        "token_count",
        "sort_key",
        "partition_key",
        "primary_key",
    ];
    let mut body = serde_json::Map::new();
    for name in sensitive.iter().chain(ordinary.iter()) {
        body.insert((*name).into(), json!(format!("value-{name}")));
    }
    let input = json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "camel-case",
        "entries": [{
            "request": {"method": "POST", "path": "/notes", "headers": [], "body": body},
            "response": {"status": 200, "body": {"safe": "kept"}}
        }]
    });
    let conversion = convert_capture(
        &Capture::from_json_str(&input.to_string()).unwrap(),
        &spec(),
    )
    .unwrap();
    let request = &conversion.trace.requests[0];
    for name in sensitive {
        assert_eq!(request.body.as_ref().unwrap()[name], REDACTED, "{name}");
    }
    for name in ordinary {
        assert_eq!(
            request.body.as_ref().unwrap()[name],
            format!("value-{name}"),
            "{name}"
        );
    }
    assert_eq!(conversion.redactions, sensitive.len());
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
fn capture_bodies_enforce_the_nesting_depth_limit() {
    let nested = |depth| (0..depth).fold(json!(0), |value, _| json!([value]));
    let accepted = raw_capture(
        &nested(MAX_CAPTURE_BODY_DEPTH).to_string(),
        &nested(MAX_CAPTURE_BODY_DEPTH).to_string(),
    );
    Capture::from_json_str(&accepted).unwrap();

    let rejected = raw_capture(
        &nested(MAX_CAPTURE_BODY_DEPTH + 1).to_string(),
        &json!([]).to_string(),
    );
    let error = Capture::from_json_str(&rejected).unwrap_err();
    assert!(error.to_string().contains("nesting limit"), "{error}");
}

#[test]
fn duplicate_keys_are_rejected_in_request_and_response_bodies() {
    for input in [
        raw_capture(r#"{"title":"first","title":"second"}"#, "{}"),
        raw_capture("{}", r#"{"nested":[{"key":1,"key":2}]}"#),
    ] {
        let error = Capture::from_json_str(&input).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("duplicate JSON key in capture body"),
            "{error}"
        );
    }
}

#[test]
fn capture_errors_escape_explicit_values_and_omit_serde_input_values() {
    let control = "bad\n\u{1b}[31m";
    let input = json!({
        "format": control,
        "name": "x",
        "entries": [entry()]
    });
    let error = Capture::from_json_str(&input.to_string())
        .unwrap_err()
        .to_string();
    assert!(!error.contains('\n'));
    assert!(!error.contains('\u{1b}'));
    assert!(error.contains("\\n\\u{1b}[31m"), "{error}");

    let secret = "Bearer do-not-echo-this-value";
    let input =
        raw_capture("{}", "null").replace(r#""status":200"#, &format!(r#""status":"{secret}""#));
    let error = Capture::from_json_str(&input).unwrap_err().to_string();
    assert!(!error.contains(secret), "{error}");
    assert!(error.contains("line"), "{error}");

    let long_name = format!("{}\n", "x".repeat(500));
    let mut invalid_header = entry();
    invalid_header["request"]["headers"] = json!([{"name": long_name, "value": "safe"}]);
    let input = json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "x",
        "entries": [invalid_header]
    });
    let error = Capture::from_json_str(&input.to_string())
        .unwrap_err()
        .to_string();
    assert!(error.len() < 300, "{error}");
}

#[test]
fn converted_trace_stops_at_the_output_limit_before_creating_a_file() {
    let directory = test_dir("output-limit");
    let output = directory.join("trace.json");
    let mut trace = Trace::from_json_str(GOLDEN).unwrap();
    trace.requests[0].expected.body = Value::String("x".repeat(MAX_CONVERTED_TRACE_BYTES));
    let error = write_converted_trace(&output, &trace).unwrap_err();
    assert!(matches!(error, CaptureError::OutputTooLarge));
    assert!(!output.exists());
    fs::remove_dir_all(directory).unwrap();
}

#[test]
fn cli_checks_capture_length_before_decoding_utf8() {
    let directory = test_dir("input-limit");
    let capture = directory.join("capture.json");
    let output = directory.join("trace.json");
    let mut bytes = vec![b' '; MAX_CAPTURE_BYTES];
    bytes.push(0xff);
    fs::write(&capture, bytes).unwrap();
    let result = Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .arg("convert-capture")
        .arg(capture)
        .arg("--spec")
        .arg(fixture("notes.simulator.json"))
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert_eq!(result.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert!(stderr.contains("capture input exceeds"), "{stderr}");
    assert!(!stderr.contains("UTF-8"), "{stderr}");
    assert!(!output.exists());
    fs::remove_dir_all(directory).unwrap();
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
