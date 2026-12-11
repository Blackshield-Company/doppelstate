use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::hash::{fnv1a64, hex_u64};
use crate::query::ListQuery;
use crate::spec::{Action, SimulatorSpec, State, UpdateSemantics, is_valid_resource_id};
use crate::validation::{FieldError, invalid_id, validate_fields};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Request {
    pub method: String,
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub status: u16,
    pub headers: BTreeMap<String, String>,
    pub body: Value,
}

impl Response {
    pub fn json(status: u16, body: Value) -> Self {
        Self {
            status,
            headers: BTreeMap::from([("content-type".into(), "application/json".into())]),
            body,
        }
    }

    fn no_content() -> Self {
        Self {
            status: 204,
            headers: BTreeMap::new(),
            body: Value::Null,
        }
    }

    fn resource(status: u16, record: &Value) -> Self {
        let mut response = Self::json(status, record.clone());
        response
            .headers
            .insert("etag".into(), resource_etag(record));
        response
    }
}

/// A stateful simulator. Every instance owns its initial and current state.
#[derive(Debug, Clone)]
pub struct Engine {
    spec: SimulatorSpec,
    initial_state: State,
    state: State,
}

impl Engine {
    pub fn new(spec: SimulatorSpec) -> Self {
        let initial_state = spec.initial_state.clone();
        Self {
            spec,
            state: initial_state.clone(),
            initial_state,
        }
    }

    /// Returns an owned snapshot that later requests cannot mutate.
    pub fn snapshot(&self) -> State {
        self.state.clone()
    }

    /// Restores the exact state captured when this engine was created.
    pub fn reset(&mut self) {
        self.state = self.initial_state.clone();
    }

    /// Applies one request synchronously. Calls made in the same order produce
    /// the same state transitions and responses.
    pub fn handle(&mut self, request: Request) -> Response {
        self.handle_with_headers(request, &BTreeMap::new())
    }

    /// Applies one request with case-insensitive HTTP header lookup.
    pub fn handle_with_headers(
        &mut self,
        request: Request,
        headers: &BTreeMap<String, String>,
    ) -> Response {
        let (route_path, raw_query) = request
            .path
            .split_once('?')
            .map_or((request.path.as_str(), None), |(path, query)| {
                (path, Some(query))
            });
        let raw_query = raw_query.filter(|query| !query.is_empty());
        let route = self.spec.operations.iter().find_map(|operation| {
            if operation.method != request.method {
                return None;
            }
            match_path(&operation.path, route_path).map(|id| (operation.clone(), id))
        });
        let Some((operation, id)) = route else {
            return error_response(404, "route_not_found", "No operation matches this request");
        };
        let records = self
            .state
            .resources
            .get_mut(&operation.resource)
            .expect("validated operation resource must exist");

        match operation.action {
            Action::List => {
                let query = match ListQuery::parse(raw_query) {
                    Ok(query) => query,
                    Err(message) => return error_response(400, "invalid_query", &message),
                };
                let mut matching: Vec<_> = records
                    .iter()
                    .filter(|(_, record)| query.matches(record))
                    .collect();
                matching.sort_by(|(first_id, first), (second_id, second)| {
                    query.compare(first_id, first, second_id, second)
                });
                Response::json(
                    200,
                    Value::Array(
                        matching
                            .into_iter()
                            .map(|(_, record)| record.clone())
                            .collect(),
                    ),
                )
            }
            Action::Get => {
                if raw_query.is_some() {
                    return error_response(
                        400,
                        "invalid_query",
                        "query strings are supported only on list routes",
                    );
                }
                let id = id.expect("get routes have an ID");
                let Some(record) = records.get(&id) else {
                    return error_response(404, "not_found", "Resource not found");
                };
                if let Err(response) = check_precondition(headers, record) {
                    return response;
                }
                Response::resource(200, record)
            }
            Action::Create => {
                if raw_query.is_some() {
                    return error_response(
                        400,
                        "invalid_query",
                        "query strings are supported only on list routes",
                    );
                }
                let Some(mut object) = request.body.and_then(|body| body.as_object().cloned())
                else {
                    return error_response(422, "invalid_body", "Expected a JSON object body");
                };
                let valid_id = object
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .filter(|id| is_valid_resource_id(id));
                if let Some(rules) = self
                    .spec
                    .fields
                    .get(&operation.resource)
                    .filter(|rules| !rules.is_empty())
                {
                    let mut errors = Vec::new();
                    if valid_id.is_none() {
                        errors.push(invalid_id());
                    }
                    errors.extend(validate_fields(rules, &object, true));
                    if !errors.is_empty() {
                        return validation_failed(errors);
                    }
                }
                let Some(id) = valid_id else {
                    return error_response(
                        422,
                        "invalid_id",
                        "A new resource needs a string `id` that is a non-empty single path segment without `/`, `?`, `#`, or `%`",
                    );
                };
                if records.contains_key(&id) {
                    return error_response(409, "conflict", "Resource ID already exists");
                }
                let record = Value::Object(std::mem::take(&mut object));
                records.insert(id, record.clone());
                Response::resource(201, &record)
            }
            Action::Update => {
                if raw_query.is_some() {
                    return error_response(
                        400,
                        "invalid_query",
                        "query strings are supported only on list routes",
                    );
                }
                let id = id.expect("update routes have an ID");
                let has_if_match = headers
                    .keys()
                    .any(|name| name.eq_ignore_ascii_case("if-match"));
                let mut patch = None;
                if !has_if_match {
                    patch = Some(
                        match validate_update_patch(
                            &self.spec,
                            &operation.resource,
                            &id,
                            request.body.as_ref(),
                        ) {
                            Ok(patch) => patch,
                            Err(response) => return response,
                        },
                    );
                }
                let Some(current) = records.get(&id) else {
                    return error_response(404, "not_found", "Resource not found");
                };
                if let Err(response) = check_precondition(headers, current) {
                    return response;
                }
                let patch = match patch {
                    Some(patch) => patch,
                    None => match validate_update_patch(
                        &self.spec,
                        &operation.resource,
                        &id,
                        request.body.as_ref(),
                    ) {
                        Ok(patch) => patch,
                        Err(response) => return response,
                    },
                };
                let record = records
                    .get_mut(&id)
                    .expect("resource was present before validation");
                let object = record
                    .as_object_mut()
                    .expect("validated and created resources are objects");
                match operation.update_semantics {
                    UpdateSemantics::ShallowReplace => shallow_replace(object, patch),
                    UpdateSemantics::MergePatch => merge_patch(object, patch),
                }
                Response::resource(200, record)
            }
            Action::Delete => {
                if raw_query.is_some() {
                    return error_response(
                        400,
                        "invalid_query",
                        "query strings are supported only on list routes",
                    );
                }
                let id = id.expect("delete routes have an ID");
                let Some(record) = records.get(&id) else {
                    return error_response(404, "not_found", "Resource not found");
                };
                if let Err(response) = check_precondition(headers, record) {
                    return response;
                }
                records.remove(&id);
                Response::no_content()
            }
        }
    }
}

fn validate_update_patch(
    spec: &SimulatorSpec,
    resource: &str,
    id: &str,
    body: Option<&Value>,
) -> Result<Map<String, Value>, Response> {
    let Some(patch) = body.and_then(Value::as_object).cloned() else {
        return Err(error_response(
            422,
            "invalid_body",
            "Expected a JSON object body",
        ));
    };
    let valid_patch_id = patch
        .get("id")
        .is_none_or(|patch_id| patch_id.as_str() == Some(id));
    if let Some(rules) = spec.fields.get(resource).filter(|rules| !rules.is_empty()) {
        let mut errors = Vec::new();
        if !valid_patch_id {
            errors.push(invalid_id());
        }
        errors.extend(validate_fields(rules, &patch, false));
        if !errors.is_empty() {
            return Err(validation_failed(errors));
        }
    } else if !valid_patch_id {
        return Err(error_response(
            422,
            "invalid_id",
            "Resource IDs cannot be changed",
        ));
    }
    Ok(patch)
}

fn validation_failed(mut errors: Vec<FieldError>) -> Response {
    errors
        .sort_by(|first, second| (&first.pointer, first.code).cmp(&(&second.pointer, second.code)));
    Response::json(
        422,
        json!({
            "error": {
                "code": "validation_failed",
                "message": "Request body failed field validation",
                "fields": errors
            }
        }),
    )
}

fn resource_etag(record: &Value) -> String {
    let canonical = serde_json::to_vec(record).expect("resource serialization cannot fail");
    format!("\"{}\"", hex_u64(fnv1a64(&canonical)))
}

fn check_precondition(headers: &BTreeMap<String, String>, record: &Value) -> Result<(), Response> {
    let values: Vec<_> = headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("if-match"))
        .map(|(_, value)| value)
        .collect();
    if values.len() > 1 {
        return Err(error_response(
            400,
            "invalid_header",
            "If-Match must be declared only once, ignoring header-name case",
        ));
    }
    let Some(value) = values.first() else {
        return Ok(());
    };
    let value = value.trim();
    if value.is_empty() {
        return Err(error_response(
            400,
            "invalid_header",
            "If-Match must not be empty",
        ));
    }
    let etag = resource_etag(record);
    if value == "*" || value == etag {
        return Ok(());
    }
    let mut response = error_response(
        412,
        "precondition_failed",
        "The resource ETag does not match If-Match",
    );
    response.headers.insert("etag".into(), etag);
    Err(response)
}

fn shallow_replace(record: &mut Map<String, Value>, patch: Map<String, Value>) {
    for (key, value) in patch {
        if key != "id" {
            record.insert(key, value);
        }
    }
}

fn merge_patch(record: &mut Map<String, Value>, patch: Map<String, Value>) {
    for (key, value) in patch {
        if key != "id" {
            merge_patch_field(record, &key, value);
        }
    }
}

fn merge_patch_value(target: &mut Value, patch: Value) {
    let Value::Object(patch) = patch else {
        *target = patch;
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let object = target.as_object_mut().expect("target is an object");
    for (key, value) in patch {
        merge_patch_field(object, &key, value);
    }
}

fn merge_patch_field(object: &mut Map<String, Value>, key: &str, value: Value) {
    if value.is_null() {
        object.remove(key);
    } else {
        merge_patch_value(object.entry(key).or_insert(Value::Null), value);
    }
}

/// Matches a path and returns `Some(None)` for static routes or
/// `Some(Some(id))` for routes ending in `{id}`.
fn match_path(pattern: &str, path: &str) -> Option<Option<String>> {
    let pattern_parts: Vec<_> = pattern.strip_prefix('/')?.split('/').collect();
    let path_parts: Vec<_> = path.strip_prefix('/')?.split('/').collect();
    if pattern_parts.len() != path_parts.len() {
        return None;
    }

    let mut id = None;
    for (pattern_part, path_part) in pattern_parts.into_iter().zip(path_parts) {
        if pattern_part == "{id}" {
            if path_part.is_empty() {
                return None;
            }
            id = Some(path_part.to_owned());
        } else if pattern_part != path_part {
            return None;
        }
    }
    Some(id)
}

pub(crate) fn error_response(status: u16, code: &str, message: &str) -> Response {
    Response::json(status, json!({"error": {"code": code, "message": message}}))
}

#[cfg(test)]
mod tests {
    use super::match_path;

    #[test]
    fn route_matching_distinguishes_static_and_id_paths() {
        assert_eq!(match_path("/todos", "/todos"), Some(None));
        assert_eq!(
            match_path("/todos/{id}", "/todos/todo-1"),
            Some(Some("todo-1".into()))
        );
        assert_eq!(match_path("/todos/{id}", "/todos"), None);
        assert_eq!(match_path("/todos/{id}", "/todos/"), None);
        assert_eq!(match_path("/todos", "/other"), None);
    }
}
