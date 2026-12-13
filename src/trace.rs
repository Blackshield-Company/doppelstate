use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::de::{Error as _, MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::duplicates::find_duplicate_state_key;
use crate::engine::Request;
use crate::spec::{State, require_object};

/// The request/response trace format understood by this version of Doppelstate.
pub const TRACE_FORMAT_V1: &str = "doppelstate.trace/v1";
pub const MAX_INJECTION_FIELDS: usize = 64;
pub const MAX_INJECTION_FIELD_BYTES: usize = 256;
pub const MAX_RETRY_AFTER_SECONDS: u32 = 86_400;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub format: String,
    pub name: String,
    pub requests: Vec<TraceRequest>,
    pub expected_final_state: State,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TraceRequest {
    pub id: String,
    pub method: String,
    pub path: String,
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "deserialize_headers"
    )]
    pub headers: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inject: Option<Injection>,
    pub expected: ExpectedResponse,
}

/// Deterministic faults attached to a single request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Injection {
    /// Skips the engine and returns a rate-limit response without changing state.
    #[serde(rename = "http_429")]
    Http429 {
        #[serde(default = "default_retry_after")]
        retry_after: String,
    },
    /// Changes only the response object, never the stored resource.
    SchemaDrift {
        #[serde(default)]
        remove_fields: Vec<String>,
        #[serde(default)]
        add_fields: BTreeMap<String, Value>,
    },
}

fn default_retry_after() -> String {
    "1".into()
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExpectedResponse {
    pub status: u16,
    pub body: Value,
}

#[derive(Debug, Error)]
pub enum TraceError {
    #[error("invalid trace JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid trace: {0}")]
    Invalid(String),
}

impl Trace {
    /// Parses and validates a trace.
    ///
    /// Only the documented object encoding is accepted; positional arrays in
    /// place of the trace, a request, an expectation, an injection, or the
    /// expected final state are rejected. Repeated collection names or
    /// resource IDs in `expected_final_state.resources` are rejected instead
    /// of letting the last occurrence win.
    pub fn from_json_str(input: &str) -> Result<Self, TraceError> {
        let value: Value = serde_json::from_str(input)?;
        check_trace_shape(&value).map_err(TraceError::Invalid)?;
        if let Some(duplicate) = find_duplicate_state_key(input, "expected_final_state")? {
            return Err(TraceError::Invalid(duplicate));
        }
        // Deserialize from the text, not `value`, so errors keep line/column.
        let trace: Self = serde_json::from_str(input)?;
        trace.validate()?;
        Ok(trace)
    }

    pub fn validate(&self) -> Result<(), TraceError> {
        if self.format != TRACE_FORMAT_V1 {
            return Err(TraceError::Invalid(format!(
                "unsupported trace format `{}`; expected `{TRACE_FORMAT_V1}`",
                self.format
            )));
        }
        if self.name.trim().is_empty() {
            return Err(TraceError::Invalid("name must not be empty".into()));
        }
        if self.requests.is_empty() {
            return Err(TraceError::Invalid(
                "requests must contain at least one request".into(),
            ));
        }
        let mut ids = BTreeSet::new();
        for request in &self.requests {
            if request.id.trim().is_empty() {
                return Err(TraceError::Invalid("request IDs must not be empty".into()));
            }
            if !ids.insert(&request.id) {
                return Err(TraceError::Invalid(format!(
                    "duplicate request ID `{}`",
                    request.id
                )));
            }
            if request.method.trim().is_empty() || !request.path.starts_with('/') {
                return Err(TraceError::Invalid(format!(
                    "request `{}` needs a method and an absolute path",
                    request.id
                )));
            }
            let mut header_names = BTreeSet::new();
            for (name, value) in &request.headers {
                if !is_header_name(name) {
                    return Err(TraceError::Invalid(format!(
                        "request `{}` has an invalid header name `{name}`",
                        request.id
                    )));
                }
                if !header_names.insert(name.to_ascii_lowercase()) {
                    return Err(TraceError::Invalid(format!(
                        "request `{}` repeats header `{name}` with different casing",
                        request.id
                    )));
                }
                if value
                    .chars()
                    .any(|character| character.is_control() && character != '\t')
                {
                    return Err(TraceError::Invalid(format!(
                        "request `{}` header `{name}` contains a control character",
                        request.id
                    )));
                }
            }
            if !(100..600).contains(&request.expected.status) {
                return Err(TraceError::Invalid(format!(
                    "request `{}` has an invalid expected HTTP status",
                    request.id
                )));
            }
            validate_injection(request)?;
        }
        Ok(())
    }
}

fn validate_injection(request: &TraceRequest) -> Result<(), TraceError> {
    let Some(injection) = &request.inject else {
        return Ok(());
    };
    let mut errors = Vec::new();
    match injection {
        Injection::Http429 { retry_after } => {
            let canonical = !retry_after.is_empty()
                && retry_after.bytes().all(|byte| byte.is_ascii_digit())
                && (retry_after == "0" || !retry_after.starts_with('0'));
            let bounded = retry_after
                .parse::<u32>()
                .is_ok_and(|seconds| seconds <= MAX_RETRY_AFTER_SECONDS);
            if !canonical || !bounded {
                errors.push(format!(
                    "retry_after must be canonical ASCII seconds from 0 to {MAX_RETRY_AFTER_SECONDS}"
                ));
            }
        }
        Injection::SchemaDrift {
            remove_fields,
            add_fields,
        } => {
            if remove_fields.len() > MAX_INJECTION_FIELDS {
                errors.push(format!(
                    "remove_fields exceeds the {MAX_INJECTION_FIELDS}-field limit"
                ));
            }
            if add_fields.len() > MAX_INJECTION_FIELDS {
                errors.push(format!(
                    "add_fields exceeds the {MAX_INJECTION_FIELDS}-field limit"
                ));
            }
            let mut unique = BTreeSet::new();
            for field in remove_fields {
                if field.len() > MAX_INJECTION_FIELD_BYTES {
                    errors.push(format!(
                        "remove_fields contains a name over {MAX_INJECTION_FIELD_BYTES} bytes"
                    ));
                }
                if !unique.insert(field) {
                    errors.push("remove_fields contains a duplicate name".to_owned());
                }
            }
            if add_fields
                .keys()
                .any(|field| field.len() > MAX_INJECTION_FIELD_BYTES)
            {
                errors.push(format!(
                    "add_fields contains a name over {MAX_INJECTION_FIELD_BYTES} bytes"
                ));
            }
        }
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(TraceError::Invalid(format!(
            "request `{}` has invalid injection semantics: {}",
            request.id,
            errors.join("; ")
        )))
    }
}

fn deserialize_headers<'de, D>(deserializer: D) -> Result<BTreeMap<String, String>, D::Error>
where
    D: Deserializer<'de>,
{
    struct HeaderVisitor;

    impl<'de> Visitor<'de> for HeaderVisitor {
        type Value = BTreeMap<String, String>;

        fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
            formatter.write_str("a string-to-string header map")
        }

        fn visit_map<A>(self, mut map: A) -> Result<Self::Value, A::Error>
        where
            A: MapAccess<'de>,
        {
            let mut headers = BTreeMap::new();
            while let Some((name, value)) = map.next_entry::<String, String>()? {
                if headers.insert(name.clone(), value).is_some() {
                    return Err(A::Error::custom(format!("duplicate header `{name}`")));
                }
            }
            Ok(headers)
        }
    }

    deserializer.deserialize_map(HeaderVisitor)
}

pub(crate) fn is_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            byte.is_ascii_alphanumeric()
                || matches!(
                    byte,
                    b'!' | b'#'
                        | b'$'
                        | b'%'
                        | b'&'
                        | b'\''
                        | b'*'
                        | b'+'
                        | b'-'
                        | b'.'
                        | b'^'
                        | b'_'
                        | b'`'
                        | b'|'
                        | b'~'
                )
        })
}

fn check_trace_shape(value: &Value) -> Result<(), String> {
    require_object(Some(value), "")?;
    require_object(value.get("expected_final_state"), "/expected_final_state")?;
    if let Some(Value::Array(requests)) = value.get("requests") {
        for (index, request) in requests.iter().enumerate() {
            let pointer = format!("/requests/{index}");
            require_object(Some(request), &pointer)?;
            require_object(request.get("expected"), &format!("{pointer}/expected"))?;
            // `"inject": null` deserializes as no injection.
            if let Some(inject) = request.get("inject").filter(|inject| !inject.is_null()) {
                require_object(Some(inject), &format!("{pointer}/inject"))?;
            }
        }
    }
    Ok(())
}

impl TraceRequest {
    pub(crate) fn as_request(&self) -> Request {
        Request {
            method: self.method.clone(),
            path: self.path.clone(),
            body: self.body.clone(),
        }
    }
}
