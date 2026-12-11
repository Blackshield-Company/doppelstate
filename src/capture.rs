use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;
use thiserror::Error;

use crate::engine::{Engine, Request};
use crate::spec::{SimulatorSpec, SpecError, require_object};
use crate::trace::{ExpectedResponse, Trace, TraceError, TraceRequest, is_header_name};

pub const CAPTURE_FORMAT_V1: &str = "doppelstate.capture/v1";
pub const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_CAPTURE_ENTRIES: usize = 1024;
pub const MAX_CAPTURE_HEADERS: usize = 128;
pub const MAX_CONVERTED_TRACE_BYTES: usize = 16 * 1024 * 1024;
pub const REDACTED: &str = "[redacted]";

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    format: String,
    name: String,
    entries: Vec<CaptureEntry>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureEntry {
    request: CaptureRequest,
    response: CaptureResponse,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureRequest {
    method: String,
    path: String,
    #[serde(default)]
    headers: Vec<CaptureHeader>,
    #[serde(default)]
    body: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureHeader {
    name: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct CaptureResponse {
    status: u16,
    body: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Conversion {
    pub trace: Trace,
    pub redactions: usize,
}

#[derive(Debug, Error)]
pub enum CaptureError {
    #[error("capture input exceeds the {MAX_CAPTURE_BYTES}-byte limit")]
    InputTooLarge,
    #[error("converted trace exceeds the {MAX_CONVERTED_TRACE_BYTES}-byte limit")]
    OutputTooLarge,
    #[error("invalid capture JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid capture: {0}")]
    Invalid(String),
    #[error(transparent)]
    Spec(#[from] SpecError),
    #[error(transparent)]
    Trace(#[from] TraceError),
    #[error("could not create converted trace `{path}`: {source}")]
    Write {
        path: PathBuf,
        #[source]
        source: io::Error,
    },
}

impl Capture {
    pub fn from_json_str(input: &str) -> Result<Self, CaptureError> {
        if input.len() > MAX_CAPTURE_BYTES {
            return Err(CaptureError::InputTooLarge);
        }
        let value: Value = serde_json::from_str(input)?;
        check_capture_shape(&value).map_err(CaptureError::Invalid)?;
        let capture: Self = serde_json::from_str(input)?;
        capture.validate()?;
        Ok(capture)
    }

    fn validate(&self) -> Result<(), CaptureError> {
        if self.format != CAPTURE_FORMAT_V1 {
            return Err(CaptureError::Invalid(format!(
                "unsupported capture format `{}`; expected `{CAPTURE_FORMAT_V1}`",
                self.format
            )));
        }
        if self.name.trim().is_empty() {
            return Err(CaptureError::Invalid("name must not be empty".into()));
        }
        if self.entries.is_empty() {
            return Err(CaptureError::Invalid(
                "entries must contain at least one entry".into(),
            ));
        }
        if self.entries.len() > MAX_CAPTURE_ENTRIES {
            return Err(CaptureError::Invalid(format!(
                "entries exceed the {MAX_CAPTURE_ENTRIES}-entry limit"
            )));
        }
        for (index, entry) in self.entries.iter().enumerate() {
            let request = &entry.request;
            if request.method.trim().is_empty() {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} has an empty request method"
                )));
            }
            if !request.path.starts_with('/')
                || request.path.contains('#')
                || !request
                    .path
                    .bytes()
                    .all(|byte| (0x21..=0x7e).contains(&byte))
            {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} needs a visible-ASCII origin-form request path without a fragment"
                )));
            }
            if request.headers.len() > MAX_CAPTURE_HEADERS {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} exceeds the {MAX_CAPTURE_HEADERS}-header limit"
                )));
            }
            let mut names = BTreeSet::new();
            for header in &request.headers {
                if !is_header_name(&header.name) {
                    return Err(CaptureError::Invalid(format!(
                        "entry {index} has an invalid header name `{}`",
                        header.name
                    )));
                }
                if !names.insert(header.name.to_ascii_lowercase()) {
                    return Err(CaptureError::Invalid(format!(
                        "entry {index} repeats header `{}` ignoring ASCII case",
                        header.name
                    )));
                }
                if header
                    .value
                    .chars()
                    .any(|character| character.is_control() && character != '\t')
                {
                    return Err(CaptureError::Invalid(format!(
                        "entry {index} header `{}` contains a control character",
                        header.name
                    )));
                }
            }
            if !(100..600).contains(&entry.response.status) {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} has an invalid response status"
                )));
            }
        }
        Ok(())
    }
}

pub fn convert_capture(
    capture: &Capture,
    spec: &SimulatorSpec,
) -> Result<Conversion, CaptureError> {
    capture.validate()?;
    spec.validate()?;
    let mut engine = Engine::new(spec.clone());
    let mut requests = Vec::with_capacity(capture.entries.len());
    let mut redactions = 0;

    for (index, entry) in capture.entries.iter().enumerate() {
        let (path, path_redactions) = redact_path(&entry.request.path);
        redactions += path_redactions;
        let mut headers = std::collections::BTreeMap::new();
        for header in &entry.request.headers {
            let value = if is_sensitive(&header.name) {
                redactions += 1;
                REDACTED.to_owned()
            } else {
                header.value.clone()
            };
            headers.insert(header.name.clone(), value);
        }
        let body = entry.request.body.as_ref().map(|body| {
            let mut body = body.clone();
            redactions += redact_json(&mut body);
            body
        });
        let request = Request {
            method: entry.request.method.clone(),
            path: path.clone(),
            body: body.clone(),
        };
        engine.handle_with_headers(request, &headers);
        let mut expected_body = entry.response.body.clone();
        redactions += redact_json(&mut expected_body);
        requests.push(TraceRequest {
            id: format!("request-{:06}", index + 1),
            method: entry.request.method.clone(),
            path,
            headers,
            body,
            inject: None,
            expected: ExpectedResponse {
                status: entry.response.status,
                body: expected_body,
            },
        });
    }

    let trace = Trace {
        format: crate::trace::TRACE_FORMAT_V1.into(),
        name: capture.name.clone(),
        requests,
        expected_final_state: engine.snapshot(),
    };
    trace.validate()?;
    Ok(Conversion { trace, redactions })
}

pub fn write_converted_trace(path: &Path, trace: &Trace) -> Result<(), CaptureError> {
    trace.validate()?;
    let mut output = serde_json::to_vec_pretty(trace)?;
    output.push(b'\n');
    if output.len() > MAX_CONVERTED_TRACE_BYTES {
        return Err(CaptureError::OutputTooLarge);
    }
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path).map_err(|source| CaptureError::Write {
        path: path.to_path_buf(),
        source,
    })?;
    let result = file.write_all(&output).and_then(|()| file.sync_all());
    if let Err(source) = result {
        drop(file);
        let _ = fs::remove_file(path);
        return Err(CaptureError::Write {
            path: path.to_path_buf(),
            source,
        });
    }
    Ok(())
}

fn check_capture_shape(value: &Value) -> Result<(), String> {
    require_object(Some(value), "")?;
    if let Some(Value::Array(entries)) = value.get("entries") {
        for (index, entry) in entries.iter().enumerate() {
            let pointer = format!("/entries/{index}");
            require_object(Some(entry), &pointer)?;
            require_object(entry.get("request"), &format!("{pointer}/request"))?;
            require_object(entry.get("response"), &format!("{pointer}/response"))?;
            if let Some(Value::Array(headers)) = entry
                .get("request")
                .and_then(|request| request.get("headers"))
            {
                for (header_index, header) in headers.iter().enumerate() {
                    require_object(
                        Some(header),
                        &format!("{pointer}/request/headers/{header_index}"),
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn is_sensitive(name: &str) -> bool {
    let normalized = name.to_ascii_lowercase().replace('-', "_");
    matches!(
        normalized.as_str(),
        "authorization"
            | "proxy_authorization"
            | "cookie"
            | "set_cookie"
            | "x_api_key"
            | "api_key"
            | "apikey"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "token"
            | "password"
            | "passwd"
            | "secret"
            | "client_secret"
            | "credential"
            | "credentials"
            | "session"
            | "session_id"
    )
}

fn redact_json(value: &mut Value) -> usize {
    let mut redactions = 0;
    match value {
        Value::Object(object) => {
            for (name, value) in object {
                if is_sensitive(name) {
                    *value = Value::String(REDACTED.into());
                    redactions += 1;
                } else {
                    redactions += redact_json(value);
                }
            }
        }
        Value::Array(array) => {
            for value in array {
                redactions += redact_json(value);
            }
        }
        _ => {}
    }
    redactions
}

fn redact_path(path: &str) -> (String, usize) {
    let Some((route, query)) = path.split_once('?') else {
        return (path.to_owned(), 0);
    };
    let mut redactions = 0;
    let query = query
        .split('&')
        .map(|part| {
            let Some((name, _)) = part.split_once('=') else {
                return part.to_owned();
            };
            if is_sensitive(&decode_query_name(name)) {
                redactions += 1;
                format!("{name}={REDACTED}")
            } else {
                part.to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join("&");
    (format!("{route}?{query}"), redactions)
}

fn decode_query_name(name: &str) -> String {
    let bytes = name.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) = (hex(bytes[index + 1]), hex(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
            continue;
        }
        decoded.push(if bytes[index] == b'+' {
            b' '
        } else {
            bytes[index]
        });
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}
