use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::de::{Error as _, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value};
use thiserror::Error;

use crate::engine::{Engine, Request};
use crate::spec::{SimulatorSpec, SpecError, require_object};
use crate::trace::{ExpectedResponse, Trace, TraceError, TraceRequest, is_header_name};

pub const CAPTURE_FORMAT_V1: &str = "doppelstate.capture/v1";
pub const MAX_CAPTURE_BYTES: usize = 4 * 1024 * 1024;
pub const MAX_CAPTURE_ENTRIES: usize = 1024;
pub const MAX_CAPTURE_HEADERS: usize = 128;
pub const MAX_CONVERTED_TRACE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_CAPTURE_BODY_DEPTH: usize = 32;
pub const REDACTED: &str = "[redacted]";
const DUPLICATE_BODY_ERROR: &str = "duplicate JSON key in capture body";
const MAX_ERROR_VALUE_CHARS: usize = 80;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Capture {
    format: String,
    name: String,
    entries: Vec<CaptureEntry>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaptureEntry {
    request: CaptureRequest,
    response: CaptureResponse,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaptureRequest {
    method: String,
    path: String,
    #[serde(default)]
    headers: Vec<CaptureHeader>,
    #[serde(default, deserialize_with = "deserialize_optional_body")]
    body: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaptureHeader {
    name: String,
    value: String,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct CaptureResponse {
    status: u16,
    #[serde(deserialize_with = "deserialize_body")]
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
    #[error("serialized output exceeds the {MAX_CONVERTED_TRACE_BYTES}-byte limit")]
    OutputTooLarge,
    #[error("invalid capture JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid capture JSON at line {line}, column {column}")]
    Parse { line: usize, column: usize },
    #[error("could not serialize output: {0}")]
    Serialize(serde_json::Error),
    #[error("invalid capture: {0}")]
    Invalid(String),
    #[error(transparent)]
    Spec(#[from] SpecError),
    #[error(transparent)]
    Trace(#[from] TraceError),
    #[error("could not create output `{path}`: {source}")]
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
        let value: Value = serde_json::from_str(input).map_err(parse_json_error)?;
        check_capture_shape(&value).map_err(CaptureError::Invalid)?;
        let capture: Self = serde_json::from_str(input).map_err(|error| {
            if error.to_string().contains(DUPLICATE_BODY_ERROR) {
                CaptureError::Invalid(DUPLICATE_BODY_ERROR.into())
            } else {
                parse_json_error(error)
            }
        })?;
        capture.validate()?;
        Ok(capture)
    }

    fn validate(&self) -> Result<(), CaptureError> {
        if self.format != CAPTURE_FORMAT_V1 {
            return Err(CaptureError::Invalid(format!(
                "unsupported capture format {}; expected `{CAPTURE_FORMAT_V1}`",
                debug_excerpt(&self.format)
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
            if request
                .body
                .as_ref()
                .is_some_and(|body| !body_within_depth_limit(body))
            {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} request body exceeds the {MAX_CAPTURE_BODY_DEPTH}-level nesting limit"
                )));
            }
            if !body_within_depth_limit(&entry.response.body) {
                return Err(CaptureError::Invalid(format!(
                    "entry {index} response body exceeds the {MAX_CAPTURE_BODY_DEPTH}-level nesting limit"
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
                        "entry {index} has an invalid header name {}",
                        debug_excerpt(&header.name)
                    )));
                }
                if !names.insert(header.name.to_ascii_lowercase()) {
                    return Err(CaptureError::Invalid(format!(
                        "entry {index} repeats header {} ignoring ASCII case",
                        debug_excerpt(&header.name)
                    )));
                }
                if header
                    .value
                    .chars()
                    .any(|character| character.is_control() && character != '\t')
                {
                    return Err(CaptureError::Invalid(format!(
                        "entry {index} header {} contains a control character",
                        debug_excerpt(&header.name)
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

pub fn redact_capture(capture: &Capture) -> Result<(Capture, usize), CaptureError> {
    capture.validate()?;
    let mut redacted = capture.clone();
    let mut redactions = 0;
    for entry in &mut redacted.entries {
        let (path, count) = redact_path(&entry.request.path);
        entry.request.path = path;
        redactions += count;
        for header in &mut entry.request.headers {
            if is_sensitive(&header.name) {
                header.value = REDACTED.to_owned();
                redactions += 1;
            }
        }
        if let Some(body) = &mut entry.request.body {
            redactions += redact_json(body);
        }
        redactions += redact_json(&mut entry.response.body);
    }
    Ok((redacted, redactions))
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

pub fn write_capture(path: &Path, capture: &Capture) -> Result<(), CaptureError> {
    capture.validate()?;
    write_serialized(path, capture)
}

pub fn write_converted_trace(path: &Path, trace: &Trace) -> Result<(), CaptureError> {
    trace.validate()?;
    write_serialized(path, trace)
}

fn write_serialized<T: Serialize>(path: &Path, value: &T) -> Result<(), CaptureError> {
    let mut output = LimitedVec::new(MAX_CONVERTED_TRACE_BYTES);
    if let Err(error) = serde_json::to_writer_pretty(&mut output, value) {
        if output.exceeded {
            return Err(CaptureError::OutputTooLarge);
        }
        return Err(CaptureError::Serialize(error));
    }
    if output.write_all(b"\n").is_err() {
        return Err(CaptureError::OutputTooLarge);
    }
    let output = output.buf;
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

struct LimitedVec {
    buf: Vec<u8>,
    limit: usize,
    exceeded: bool,
}

impl LimitedVec {
    fn new(limit: usize) -> Self {
        Self {
            buf: Vec::new(),
            limit,
            exceeded: false,
        }
    }
}

impl Write for LimitedVec {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.limit.saturating_sub(self.buf.len()) {
            self.exceeded = true;
            return Err(io::Error::other("serialized output limit exceeded"));
        }
        self.buf.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn parse_json_error(error: serde_json::Error) -> CaptureError {
    CaptureError::Parse {
        line: error.line(),
        column: error.column(),
    }
}

fn debug_excerpt(value: &str) -> String {
    let mut chars = value.chars();
    let mut excerpt = chars
        .by_ref()
        .take(MAX_ERROR_VALUE_CHARS)
        .collect::<String>();
    if chars.next().is_some() {
        excerpt.push('…');
    }
    format!("{excerpt:?}")
}

fn body_within_depth_limit(value: &Value) -> bool {
    let mut pending = vec![(value, 0_usize)];
    while let Some((value, depth)) = pending.pop() {
        let depth = match value {
            Value::Object(_) | Value::Array(_) => depth + 1,
            _ => continue,
        };
        if depth > MAX_CAPTURE_BODY_DEPTH {
            return false;
        }
        match value {
            Value::Object(object) => {
                pending.extend(object.values().map(|value| (value, depth)));
            }
            Value::Array(array) => {
                pending.extend(array.iter().map(|value| (value, depth)));
            }
            _ => unreachable!(),
        }
    }
    true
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

pub(crate) fn parse_unique_json(input: &str) -> Result<Value, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(input);
    let value = UniqueValue::deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(value.0)
}

fn deserialize_optional_body<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: Deserializer<'de>,
{
    Option::<UniqueValue>::deserialize(deserializer).map(|value| value.map(|value| value.0))
}

fn deserialize_body<'de, D>(deserializer: D) -> Result<Value, D::Error>
where
    D: Deserializer<'de>,
{
    UniqueValue::deserialize(deserializer).map(|value| value.0)
}

struct UniqueValue(Value);

impl<'de> Deserialize<'de> for UniqueValue {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(UniqueValueVisitor).map(Self)
    }
}

struct UniqueValueVisitor;

impl<'de> Visitor<'de> for UniqueValueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value with unique object keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(Value::Bool(value))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(Value::from(value))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(Value::from(value))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E> {
        Ok(Value::from(value))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(Value::String(value.to_owned()))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(Value::String(value))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D>(self, deserializer: D) -> Result<Self::Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        UniqueValue::deserialize(deserializer).map(|value| value.0)
    }

    fn visit_seq<A>(self, mut sequence: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(value) = sequence.next_element::<UniqueValue>()? {
            values.push(value.0);
        }
        Ok(Value::Array(values))
    }

    fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut values = Map::new();
        let mut names = BTreeSet::new();
        while let Some(name) = map.next_key::<String>()? {
            if !names.insert(name.clone()) {
                return Err(A::Error::custom(DUPLICATE_BODY_ERROR));
            }
            let value = map.next_value::<UniqueValue>()?;
            values.insert(name, value.0);
        }
        Ok(Value::Object(values))
    }
}

/// Split camelCase boundaries (sessionId -> session_Id) before normalizing.
fn split_camel_case(name: &str) -> String {
    let chars = name.chars().collect::<Vec<_>>();
    let mut output = String::with_capacity(name.len() + 4);
    for (index, character) in chars.iter().enumerate() {
        if index > 0 && character.is_ascii_uppercase() {
            let previous = chars[index - 1];
            let next_is_lower = chars
                .get(index + 1)
                .is_some_and(|next| next.is_ascii_lowercase());
            if previous.is_ascii_lowercase()
                || previous.is_ascii_digit()
                || (previous.is_ascii_uppercase() && next_is_lower)
            {
                output.push('_');
            }
        }
        output.push(*character);
    }
    output
}

fn is_sensitive(name: &str) -> bool {
    let normalized = split_camel_case(name)
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    if matches!(
        normalized.as_str(),
        "cookie" | "set_cookie" | "session" | "session_id" | "key" | "sig"
    ) || normalized.ends_with("apikey")
        || normalized.ends_with("sessid")
        || normalized.ends_with("sessionid")
        || normalized.ends_with("sessionid")
        || [
            "api_key",
            "private_key",
            "access_key",
            "secret_key",
            "signing_key",
            "client_key",
        ]
        .iter()
        .any(|suffix| normalized.ends_with(suffix))
    {
        return true;
    }
    let words = normalized
        .split('_')
        .filter(|word| !word.is_empty())
        .collect::<Vec<_>>();
    // Whole-word matches keep ordinary fields such as author, max_tokens,
    // and sort_key untouched.
    if words.iter().any(|word| {
        matches!(
            *word,
            "secret"
                | "password"
                | "passwd"
                | "auth"
                | "signature"
                | "sig"
                | "jwt"
                | "credential"
                | "credentials"
        )
    }) {
        return true;
    }
    if words.contains(&"token") && !words.contains(&"count") {
        return true;
    }
    // Compounds written without separators.
    ["secret", "password", "passwd", "signature", "credential"]
        .iter()
        .any(|needle| normalized.contains(needle))
        || normalized.match_indices("token").any(|(index, _)| {
            let rest = &normalized[index + 5..];
            !rest.starts_with('s') && !rest.starts_with("_count")
        })
        || ["authorization", "authentication", "oauth"]
            .iter()
            .any(|needle| normalized.contains(needle))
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
