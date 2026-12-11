use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use thiserror::Error;

use crate::engine::{Engine, Response};
use crate::spec::{SimulatorSpec, State};
use crate::trace::{Injection, Trace};

pub const REPLAY_FORMAT_V1: &str = "doppelstate.replay/v1";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayReport {
    pub format: String,
    pub simulator: String,
    pub trace: String,
    pub responses: Vec<ResponseRecord>,
    pub response_differences: Vec<ResponseDifference>,
    pub final_state: State,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseRecord {
    pub sequence: usize,
    pub request_id: String,
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ResponseDifference {
    pub sequence: usize,
    pub request_id: String,
    pub kind: String,
    pub expected: Value,
    pub actual: Value,
}

#[derive(Debug, Error)]
#[error("replay failed at request `{request_id}`: {message}")]
pub struct ReplayError {
    pub request_id: String,
    pub message: String,
}

/// Replays a trace against a fresh engine. Expected responses are checked and
/// reported in request order; a mismatch does not stop subsequent requests.
pub fn replay(spec: &SimulatorSpec, trace: &Trace) -> Result<ReplayReport, ReplayError> {
    let mut engine = Engine::new(spec.clone());
    let mut responses = Vec::with_capacity(trace.requests.len());
    let mut response_differences = Vec::new();

    for (sequence, request) in trace.requests.iter().enumerate() {
        let mut response = match &request.inject {
            Some(Injection::Http429 { retry_after }) => rate_limited(retry_after),
            _ => engine.handle_with_headers(request.as_request(), &request.headers),
        };
        if let Some(Injection::SchemaDrift {
            remove_fields,
            add_fields,
        }) = &request.inject
        {
            let object = response.body.as_object_mut().ok_or_else(|| ReplayError {
                request_id: request.id.clone(),
                message: "schema drift requires a JSON object response body".into(),
            })?;
            for field in remove_fields {
                object.remove(field);
            }
            for (field, value) in add_fields {
                object.insert(field.clone(), value.clone());
            }
        }
        if response.status != request.expected.status {
            response_differences.push(ResponseDifference {
                sequence,
                request_id: request.id.clone(),
                kind: "status".into(),
                expected: json!(request.expected.status),
                actual: json!(response.status),
            });
        }
        if response.body != request.expected.body {
            response_differences.push(ResponseDifference {
                sequence,
                request_id: request.id.clone(),
                kind: "body".into(),
                expected: request.expected.body.clone(),
                actual: response.body.clone(),
            });
        }
        responses.push(record(sequence, &request.id, response));
    }

    Ok(ReplayReport {
        format: REPLAY_FORMAT_V1.into(),
        simulator: spec.name.clone(),
        trace: trace.name.clone(),
        responses,
        response_differences,
        final_state: engine.snapshot(),
    })
}

fn rate_limited(retry_after: &str) -> Response {
    let mut response = Response::json(
        429,
        json!({"error": {"code": "rate_limited", "message": "Too many requests; retry later"}}),
    );
    response
        .headers
        .insert("retry-after".into(), retry_after.into());
    response
}

fn record(sequence: usize, request_id: &str, response: Response) -> ResponseRecord {
    ResponseRecord {
        sequence,
        request_id: request_id.into(),
        status: response.status,
        headers: response.headers,
        body: response.body,
    }
}
