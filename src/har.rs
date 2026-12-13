use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::capture::{
    CAPTURE_FORMAT_V1, Capture, CaptureError, MAX_CAPTURE_BYTES, MAX_CAPTURE_ENTRIES,
    MAX_CAPTURE_HEADERS, parse_unique_json, redact_capture,
};

pub const MAX_HAR_LOSSES: usize = 2048;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HarLoss {
    pub entry: usize,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HarReport {
    pub format: String,
    pub version: u32,
    pub source_entries: usize,
    pub imported_entries: usize,
    pub losses: Vec<HarLoss>,
    pub losses_truncated: bool,
}

#[derive(Debug)]
pub struct HarImport {
    pub capture: Capture,
    pub redactions: usize,
    pub report: HarReport,
}

struct Losses {
    values: Vec<HarLoss>,
    truncated: bool,
}

impl Losses {
    fn push(&mut self, entry: usize, message: &str) {
        if self.values.len() == MAX_HAR_LOSSES {
            self.truncated = true;
            return;
        }
        self.values.push(HarLoss {
            entry,
            message: message.to_owned(),
        });
    }
}

pub fn import_har(input: &[u8]) -> Result<HarImport, CaptureError> {
    if input.len() > MAX_CAPTURE_BYTES {
        return Err(CaptureError::InputTooLarge);
    }
    let input = std::str::from_utf8(input)
        .map_err(|_| CaptureError::Invalid("HAR input must be UTF-8".to_owned()))?;
    let root: Value = serde_json::from_str(input).map_err(|error| CaptureError::Parse {
        line: error.line(),
        column: error.column(),
    })?;
    let root_object = root
        .as_object()
        .ok_or_else(|| CaptureError::Invalid("HAR root must be an object".to_owned()))?;
    let log = root_object
        .get("log")
        .and_then(Value::as_object)
        .ok_or_else(|| CaptureError::Invalid("HAR root needs an object `log`".to_owned()))?;
    if log.get("version").and_then(Value::as_str) != Some("1.2") {
        return Err(CaptureError::Invalid(
            "only HAR log version 1.2 is accepted by this subset".to_owned(),
        ));
    }
    let entries = log
        .get("entries")
        .and_then(Value::as_array)
        .ok_or_else(|| CaptureError::Invalid("HAR log needs an entries array".to_owned()))?;
    if entries.len() > MAX_CAPTURE_ENTRIES {
        return Err(CaptureError::Invalid(format!(
            "HAR entries exceed the {MAX_CAPTURE_ENTRIES}-entry limit"
        )));
    }
    let mut losses = Losses {
        values: Vec::new(),
        truncated: false,
    };
    if root_object.len() != 1 {
        losses.push(0, "unsupported HAR root metadata was dropped");
    }
    if log
        .keys()
        .any(|key| !matches!(key.as_str(), "version" | "entries"))
    {
        losses.push(0, "unsupported HAR log metadata was dropped");
    }

    let mut converted_entries = Vec::new();
    for (index, entry) in entries.iter().enumerate() {
        let entry_number = index + 1;
        match convert_entry(entry, entry_number, &mut losses) {
            Some(entry) => converted_entries.push(entry),
            None => losses.push(
                entry_number,
                "entry was skipped because its required shape is unsupported",
            ),
        }
    }
    let imported_entries = converted_entries.len();
    let capture = json!({
        "format": CAPTURE_FORMAT_V1,
        "name": "har-1.2-subset",
        "entries": converted_entries,
    });
    let capture = Capture::from_json_str(&capture.to_string())?;
    let (capture, redactions) = redact_capture(&capture)?;
    let report = HarReport {
        format: "doppelstate.har-loss-report/v1".to_owned(),
        version: 1,
        source_entries: entries.len(),
        imported_entries,
        losses: losses.values,
        losses_truncated: losses.truncated,
    };
    Ok(HarImport {
        capture,
        redactions,
        report,
    })
}

fn convert_entry(entry: &Value, entry_number: usize, losses: &mut Losses) -> Option<Value> {
    let entry = entry.as_object()?;
    if entry
        .keys()
        .any(|key| !matches!(key.as_str(), "request" | "response"))
    {
        losses.push(entry_number, "entry metadata was dropped");
    }
    let request = entry.get("request")?.as_object()?;
    let response = entry.get("response")?.as_object()?;
    if request
        .keys()
        .any(|key| !matches!(key.as_str(), "method" | "url" | "headers" | "postData"))
    {
        losses.push(entry_number, "request metadata was dropped");
    }
    if response
        .keys()
        .any(|key| !matches!(key.as_str(), "status" | "content"))
    {
        losses.push(entry_number, "response metadata and headers were dropped");
    }
    let method = request.get("method")?.as_str()?.to_owned();
    let url = request.get("url")?.as_str()?;
    let path = origin_form(url)?;
    losses.push(entry_number, "request URL origin was dropped");
    let headers = request_headers(request.get("headers"), entry_number, losses)?;
    let body = request_body(request.get("postData"), entry_number, losses);
    let status = response.get("status")?.as_u64()?;
    let status = u16::try_from(status).ok()?;
    if !(100..600).contains(&status) {
        return None;
    }
    let response_body = response_body(response.get("content"), entry_number, losses);
    let mut request_value = Map::new();
    request_value.insert("method".to_owned(), Value::String(method));
    request_value.insert("path".to_owned(), Value::String(path));
    request_value.insert("headers".to_owned(), Value::Array(headers));
    if let Some(body) = body {
        request_value.insert("body".to_owned(), body);
    }
    Some(json!({
        "request": Value::Object(request_value),
        "response": {"status": status, "body": response_body}
    }))
}

fn request_headers(
    value: Option<&Value>,
    entry_number: usize,
    losses: &mut Losses,
) -> Option<Vec<Value>> {
    let Some(value) = value else {
        return Some(Vec::new());
    };
    let headers = value.as_array()?;
    if headers.len() > MAX_CAPTURE_HEADERS {
        losses.push(entry_number, "entry exceeded the request-header limit");
        return None;
    }
    let mut output = Vec::with_capacity(headers.len());
    for header in headers {
        let header = header.as_object()?;
        if header
            .keys()
            .any(|key| !matches!(key.as_str(), "name" | "value"))
        {
            losses.push(entry_number, "request header metadata was dropped");
        }
        let name = header.get("name")?.as_str()?.to_owned();
        let value = header.get("value")?.as_str()?.to_owned();
        // Drop headers the capture format would reject, and report them as losses,
        // so one bad header (for example an HTTP/2 pseudo-header) does not fail the import.
        if !crate::trace::is_header_name(&name) {
            losses.push(
                entry_number,
                "request header with an unsupported name was dropped",
            );
            continue;
        }
        if value
            .chars()
            .any(|character| character.is_control() && character != '\t')
        {
            losses.push(
                entry_number,
                "request header with a control character in its value was dropped",
            );
            continue;
        }
        output.push(json!({"name": name, "value": value}));
    }
    Some(output)
}

fn request_body(value: Option<&Value>, entry_number: usize, losses: &mut Losses) -> Option<Value> {
    let value = value?;
    let Some(post_data) = value.as_object() else {
        losses.push(entry_number, "non-object request postData was dropped");
        return None;
    };
    if post_data.keys().any(|key| key != "text") {
        losses.push(entry_number, "request postData metadata was dropped");
    }
    let Some(text) = post_data.get("text").and_then(Value::as_str) else {
        losses.push(
            entry_number,
            "request postData without JSON text was dropped",
        );
        return None;
    };
    match parse_unique_json(text) {
        Ok(body) => Some(body),
        Err(_) => {
            losses.push(
                entry_number,
                "request postData text was not unique-key JSON and was dropped",
            );
            None
        }
    }
}

fn response_body(value: Option<&Value>, entry_number: usize, losses: &mut Losses) -> Value {
    let Some(content) = value.and_then(Value::as_object) else {
        losses.push(
            entry_number,
            "missing response content was replaced with null",
        );
        return Value::Null;
    };
    if content
        .keys()
        .any(|key| !matches!(key.as_str(), "text" | "encoding"))
    {
        losses.push(entry_number, "response content metadata was dropped");
    }
    if content
        .get("encoding")
        .and_then(Value::as_str)
        .is_some_and(|encoding| !matches!(encoding, "identity" | "utf-8"))
    {
        losses.push(
            entry_number,
            "encoded response content was replaced with null",
        );
        return Value::Null;
    }
    let Some(text) = content.get("text").and_then(Value::as_str) else {
        losses.push(
            entry_number,
            "response content without JSON text was replaced with null",
        );
        return Value::Null;
    };
    parse_unique_json(text).unwrap_or_else(|_| {
        losses.push(
            entry_number,
            "response text was not unique-key JSON and was replaced with null",
        );
        Value::Null
    })
}

fn origin_form(url: &str) -> Option<String> {
    if url.contains('#') || !url.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    if !matches!(scheme, "http" | "https") {
        return None;
    }
    let authority_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() || authority.contains('@') {
        return None;
    }
    let tail = &rest[authority_end..];
    if tail.is_empty() {
        Some("/".to_owned())
    } else if tail.starts_with('?') {
        Some(format!("/{tail}"))
    } else {
        Some(tail.to_owned())
    }
}
