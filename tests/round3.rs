use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};

use doppelstate::{
    capture::{CaptureError, MAX_CAPTURE_BYTES},
    har::{MAX_HAR_LOSSES, import_har},
    lint::lint_json,
    trace::{MAX_INJECTION_FIELDS, Trace},
};
use serde_json::{Map, Value, json};

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn output_dir(name: &str) -> PathBuf {
    let directory = root()
        .join("target/round-3-tests")
        .join(format!("{name}-{}", std::process::id()));
    fs::create_dir_all(&directory).unwrap();
    directory
}

fn run(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_doppelstate"))
        .current_dir(root())
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn har_subset_is_deterministic_redacted_and_reports_losses() {
    let input = include_bytes!("../fixtures/notes.har.json");
    let first = import_har(input).unwrap();
    let second = import_har(input).unwrap();
    assert_eq!(first.capture, second.capture);
    assert_eq!(first.report, second.report);
    assert_eq!(first.redactions, 1);
    assert_eq!(first.report.imported_entries, 1);
    assert!(!first.report.losses.is_empty());
    let capture = serde_json::to_string(&first.capture).unwrap();
    assert!(capture.contains("[redacted]"));
    assert!(!capture.contains("synthetic-secret"));
    assert!(
        !serde_json::to_string(&first.report)
            .unwrap()
            .contains("synthetic-secret")
    );

    let mut lossy: Value = serde_json::from_slice(input).unwrap();
    lossy["log"]["entries"][0]["response"]["content"]["encoding"] = json!("base64");
    lossy["log"]["entries"][0]["response"]["content"]["text"] = json!("secret-response-text");
    lossy["log"]["entries"][0]["request"]["postData"] = json!({"text":"{secret-request-text"});
    lossy["log"]["entries"]
        .as_array_mut()
        .unwrap()
        .push(json!({}));
    let imported = import_har(lossy.to_string().as_bytes()).unwrap();
    assert_eq!(imported.report.source_entries, 2);
    assert_eq!(imported.report.imported_entries, 1);
    let report = serde_json::to_string(&imported.report).unwrap();
    assert!(report.contains("encoded response content"));
    assert!(report.contains("request postData text was not unique-key JSON"));
    assert!(report.contains("entry was skipped"));
    assert!(!report.contains("secret"));
    assert!(matches!(
        import_har(&vec![b' '; MAX_CAPTURE_BYTES + 1]),
        Err(CaptureError::InputTooLarge)
    ));
    assert!(import_har(&[0xff]).is_err());
    assert!(import_har(br#"{"log":{"version":"1.2","entries":[]}}"#).is_err());
}

#[test]
fn har_rejects_duplicate_keys_in_embedded_json_bodies() {
    let input = json!({
        "log": {
            "version": "1.2",
            "entries": [{
                "request": {
                    "method": "POST",
                    "url": "https://example.test/notes",
                    "postData": {"text": "{\"title\":\"first\",\"title\":\"second\"}"}
                },
                "response": {
                    "status": 200,
                    "content": {"text": "{\"id\":\"first\",\"id\":\"second\"}"}
                }
            }]
        }
    });
    let imported = import_har(input.to_string().as_bytes()).unwrap();
    let capture = serde_json::to_value(&imported.capture).unwrap();
    assert_eq!(capture["entries"][0]["request"]["body"], Value::Null);
    assert_eq!(capture["entries"][0]["response"]["body"], Value::Null);
    let report = serde_json::to_string(&imported.report).unwrap();
    assert!(report.contains("request postData text was not unique-key JSON"));
    assert!(report.contains("response text was not unique-key JSON"));
    assert!(!report.contains("first"));
    assert!(!report.contains("second"));
}

#[test]
fn har_loss_report_is_bounded_and_marks_truncation() {
    let entry = json!({
        "request": {
            "method": "GET",
            "url": "https://example.test/",
            "httpVersion": "HTTP/1.1"
        },
        "response": {
            "status": 200,
            "statusText": "OK",
            "content": {"text": "null", "mimeType": "application/json"}
        },
        "timings": {}
    });
    let input = json!({
        "log": {
            "version": "1.2",
            "entries": vec![entry; 1024]
        }
    });
    let imported = import_har(input.to_string().as_bytes()).unwrap();
    assert_eq!(imported.report.source_entries, 1024);
    assert_eq!(imported.report.imported_entries, 1024);
    assert_eq!(imported.report.losses.len(), MAX_HAR_LOSSES);
    assert!(imported.report.losses_truncated);
}

#[test]
fn har_cli_import_convert_and_compare_run_end_to_end_without_overwrite() {
    let directory = output_dir("har-cli");
    let capture = directory.join("capture.json");
    let trace = directory.join("trace.json");
    let imported = run(&[
        "import-har",
        "fixtures/notes.har.json",
        "--output",
        capture.to_str().unwrap(),
    ]);
    assert!(imported.status.success(), "{imported:?}");
    let summary: Value = serde_json::from_slice(&imported.stdout).unwrap();
    assert_eq!(summary["loss_report"]["imported_entries"], 1);
    assert!(!String::from_utf8_lossy(&imported.stdout).contains("synthetic-secret"));
    let before = fs::read(&capture).unwrap();
    assert_eq!(
        run(&[
            "import-har",
            "fixtures/notes.har.json",
            "--output",
            capture.to_str().unwrap(),
        ])
        .status
        .code(),
        Some(2)
    );
    assert_eq!(fs::read(&capture).unwrap(), before);
    let converted = run(&[
        "convert-capture",
        capture.to_str().unwrap(),
        "--spec",
        "fixtures/notes.simulator.json",
        "--output",
        trace.to_str().unwrap(),
    ]);
    assert!(converted.status.success(), "{converted:?}");
    let compared = run(&[
        "compare",
        "fixtures/notes.simulator.json",
        trace.to_str().unwrap(),
    ]);
    assert!(compared.status.success(), "{compared:?}");
    let report: Value = serde_json::from_slice(&compared.stdout).unwrap();
    assert_eq!(report["matches"], true);
}

#[test]
fn injection_semantics_are_bounded_and_report_multiple_errors() {
    let original: Value =
        serde_json::from_str(&fs::read_to_string(root().join("fixtures/todo.trace.json")).unwrap())
            .unwrap();
    for retry_after in ["", "01", "-1", "1.0", "86401", "secret-sentinel"] {
        let mut trace = original.clone();
        trace["requests"][6]["inject"]["retry_after"] = json!(retry_after);
        let error = Trace::from_json_str(&trace.to_string()).unwrap_err();
        assert!(error.to_string().contains("retry_after"), "{error}");
        assert!(!error.to_string().contains("secret-sentinel"));
    }
    for retry_after in ["0", "86400"] {
        let mut trace = original.clone();
        trace["requests"][6]["inject"]["retry_after"] = json!(retry_after);
        Trace::from_json_str(&trace.to_string()).unwrap();
    }

    let mut trace = original;
    trace["requests"][8]["inject"]["remove_fields"] = json!(["completed", "completed"]);
    let fields = (0..=MAX_INJECTION_FIELDS)
        .map(|index| (format!("field-{index}"), Value::Null))
        .collect::<Map<_, _>>();
    trace["requests"][8]["inject"]["add_fields"] = Value::Object(fields);
    let text = trace.to_string();
    let first = Trace::from_json_str(&text).unwrap_err().to_string();
    let second = Trace::from_json_str(&text).unwrap_err().to_string();
    assert_eq!(first, second);
    assert!(first.contains("duplicate name"), "{first}");
    assert!(first.contains("add_fields exceeds"), "{first}");
}

#[test]
fn lint_reports_actionable_multi_errors_and_inventory_is_clean() {
    let valid = fs::read_to_string(root().join("fixtures/inventory.simulator.json")).unwrap();
    assert!(lint_json(&valid).is_empty());
    let mut invalid: Value = serde_json::from_str(&valid).unwrap();
    invalid["name"] = json!("");
    let duplicate = invalid["operations"][0].clone();
    invalid["operations"]
        .as_array_mut()
        .unwrap()
        .push(duplicate);
    invalid["operations"][1]["resource"] = json!("missing");
    let mut ambiguous = invalid["operations"][1].clone();
    ambiguous["name"] = json!("static_item");
    ambiguous["path"] = json!("/items/special");
    ambiguous["resource"] = json!("items");
    invalid["operations"]
        .as_array_mut()
        .unwrap()
        .push(ambiguous);
    invalid["fields"]["missing"] = json!({});
    invalid["fields"]["missing/~fields"] = json!({});
    invalid["initial_state"]["resources"]["items"]["item-1"]["quantity"] = json!("many");
    invalid["initial_state"]["resources"]["items"]["bad/id~"] = json!({
        "id": "bad/id~",
        "name": "Invalid",
        "quantity": 1,
        "location": "C-1",
        "active": true
    });
    let directory = output_dir("lint");
    let spec = directory.join("invalid.json");
    fs::write(&spec, serde_json::to_vec(&invalid).unwrap()).unwrap();
    let output = run(&["lint", spec.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["valid"], false);
    let issues = report["issues"].as_array().unwrap();
    assert!(issues.len() >= 8, "{issues:?}");
    for pointer in [
        "/name",
        "/fields/missing",
        "/fields/missing~1~0fields",
        "/initial_state/resources/items/bad~1id~0",
        "/initial_state/resources/items/item-1/quantity",
        "/operations/1/resource",
        "/operations/5/name",
        "/operations/6/path",
    ] {
        assert!(
            issues.iter().any(|issue| issue["pointer"] == pointer),
            "missing {pointer}: {issues:?}"
        );
    }
    let clean = run(&["lint", "fixtures/inventory.simulator.json"]);
    assert!(clean.status.success(), "{clean:?}");
    let compared = run(&[
        "compare",
        "fixtures/inventory.simulator.json",
        "fixtures/inventory.trace.json",
    ]);
    assert!(compared.status.success(), "{compared:?}");
}

#[test]
fn har_import_drops_unsupported_request_headers_instead_of_failing() {
    let mut har: Value =
        serde_json::from_slice(include_bytes!("../fixtures/notes.har.json")).unwrap();
    har["log"]["entries"][0]["request"]["headers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": ":authority", "value": "example.test"}));
    har["log"]["entries"][0]["request"]["headers"]
        .as_array_mut()
        .unwrap()
        .push(json!({"name": "X-Bad", "value": "a\u{1}b"}));
    let imported = import_har(&serde_json::to_vec(&har).unwrap()).unwrap();
    assert_eq!(imported.report.imported_entries, 1);
    let capture = serde_json::to_string(&imported.capture).unwrap();
    assert!(!capture.contains(":authority"));
    assert!(!capture.contains("X-Bad"));
    let losses = serde_json::to_string(&imported.report).unwrap();
    assert!(losses.contains("unsupported name"));
    assert!(losses.contains("control character"));
}
