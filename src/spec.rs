use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::duplicates::find_duplicate_state_key;

/// The only simulator-spec format understood by this version of Doppelstate.
pub const SIMULATOR_FORMAT_V1: &str = "doppelstate.simulator/v1";

/// A complete, versioned simulator definition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SimulatorSpec {
    pub format: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub initial_state: State,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, BTreeMap<String, FieldRule>>,
    pub operations: Vec<Operation>,
}

/// Serializable resource state, keyed by collection and then resource ID.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub resources: BTreeMap<String, BTreeMap<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FieldRule {
    #[serde(default)]
    pub required: bool,
    #[serde(rename = "type", default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<FieldType>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FieldType {
    String,
    Number,
    Integer,
    Boolean,
    Object,
    Array,
    Null,
}

/// The resource operation exposed at one method and path.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub name: String,
    pub method: String,
    pub path: String,
    pub resource: String,
    pub action: Action,
    #[serde(default, skip_serializing_if = "UpdateSemantics::is_default")]
    pub update_semantics: UpdateSemantics,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateSemantics {
    #[default]
    ShallowReplace,
    MergePatch,
}

impl UpdateSemantics {
    fn is_default(&self) -> bool {
        *self == Self::ShallowReplace
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    List,
    Get,
    Create,
    Update,
    Delete,
}

/// Resource IDs occupy exactly one non-empty item-route path segment.
pub(crate) fn is_valid_resource_id(id: &str) -> bool {
    !id.is_empty() && !id.contains(['/', '?', '#', '%'])
}

/// Rejects a present non-object value at a position that the format documents
/// as a JSON object.
///
/// Serde's derived struct deserializers also accept JSON arrays as positional
/// fields, which would bypass field names and `deny_unknown_fields`. Readers
/// call this on every struct-typed position before typed deserialization.
/// Absent values are left to typed deserialization so missing-field errors
/// keep their usual wording.
pub(crate) fn require_object(value: Option<&Value>, pointer: &str) -> Result<(), String> {
    match value {
        None | Some(Value::Object(_)) => Ok(()),
        Some(other) => {
            let location = if pointer.is_empty() {
                "the document root".to_owned()
            } else {
                format!("`{pointer}`")
            };
            Err(format!(
                "{location} must be a JSON object, not {}",
                json_kind(other)
            ))
        }
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn check_spec_shape(value: &Value) -> Result<(), String> {
    require_object(Some(value), "")?;
    require_object(value.get("initial_state"), "/initial_state")?;
    if let Some(Value::Array(operations)) = value.get("operations") {
        for (index, operation) in operations.iter().enumerate() {
            require_object(Some(operation), &format!("/operations/{index}"))?;
        }
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum SpecError {
    #[error("invalid simulator JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid simulator spec: {0}")]
    Invalid(String),
}

impl SimulatorSpec {
    /// Parses and semantically validates a simulator specification.
    ///
    /// Only the documented object encoding is accepted; positional arrays in
    /// place of the spec, its initial state, or an operation are rejected.
    /// Repeated collection names or resource IDs in `initial_state.resources`
    /// are rejected instead of letting the last occurrence win.
    pub fn from_json_str(input: &str) -> Result<Self, SpecError> {
        let value: Value = serde_json::from_str(input)?;
        check_spec_shape(&value).map_err(SpecError::Invalid)?;
        if let Some(duplicate) = find_duplicate_state_key(input, "initial_state")? {
            return Err(SpecError::Invalid(duplicate));
        }
        // Deserialize from the text, not `value`, so errors keep line/column.
        let spec: Self = serde_json::from_str(input)?;
        spec.validate()?;
        Ok(spec)
    }

    pub fn validate(&self) -> Result<(), SpecError> {
        if self.format != SIMULATOR_FORMAT_V1 {
            return Err(SpecError::Invalid(format!(
                "unsupported simulator format `{}`; expected `{SIMULATOR_FORMAT_V1}`",
                self.format
            )));
        }
        if self.name.trim().is_empty() {
            return Err(SpecError::Invalid("name must not be empty".into()));
        }
        if self.initial_state.resources.is_empty() {
            return Err(SpecError::Invalid(
                "initial_state.resources must contain at least one collection".into(),
            ));
        }
        for (collection, records) in &self.initial_state.resources {
            if collection.trim().is_empty() {
                return Err(SpecError::Invalid(
                    "resource collection names must not be empty".into(),
                ));
            }
            for (id, record) in records {
                if !is_valid_resource_id(id) {
                    return Err(SpecError::Invalid(format!(
                        "initial resource ID {id:?} in collection `{collection}` must be a non-empty single path segment without `/`, `?`, `#`, or `%`"
                    )));
                }
                let object = record.as_object().ok_or_else(|| {
                    SpecError::Invalid(format!(
                        "initial resource `{collection}/{id}` must be a JSON object"
                    ))
                })?;
                if object.get("id").and_then(Value::as_str) != Some(id) {
                    return Err(SpecError::Invalid(format!(
                        "initial resource `{collection}/{id}` must have a matching string `id`"
                    )));
                }
            }
        }
        for (collection, rules) in &self.fields {
            let Some(records) = self.initial_state.resources.get(collection) else {
                return Err(SpecError::Invalid(format!(
                    "field rules reference unknown resource `{collection}`"
                )));
            };
            for name in rules.keys() {
                if name.trim().is_empty() {
                    return Err(SpecError::Invalid(format!(
                        "field names in resource `{collection}` must not be empty"
                    )));
                }
                if name == "id" {
                    return Err(SpecError::Invalid(format!(
                        "field rules in resource `{collection}` must not redefine the built-in `id` rule"
                    )));
                }
            }
            for (id, record) in records {
                let object = record
                    .as_object()
                    .expect("initial records were checked as objects");
                if let Some(error) = crate::validation::validate_fields(rules, object, true).first()
                {
                    return Err(SpecError::Invalid(format!(
                        "initial resource `{collection}/{id}` failed validation at `{}`: {}",
                        error.pointer, error.message
                    )));
                }
            }
        }
        if self.operations.is_empty() {
            return Err(SpecError::Invalid(
                "operations must contain at least one operation".into(),
            ));
        }

        let mut routes = BTreeSet::new();
        let mut names = BTreeSet::new();
        for (index, operation) in self.operations.iter().enumerate() {
            if operation.name.trim().is_empty() {
                return Err(SpecError::Invalid(
                    "operation names must not be empty".into(),
                ));
            }
            if !names.insert(&operation.name) {
                return Err(SpecError::Invalid(format!(
                    "duplicate operation name `{}`",
                    operation.name
                )));
            }
            if operation.method.trim().is_empty() || !operation.path.starts_with('/') {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` needs a method and an absolute path",
                    operation.name
                )));
            }
            if !routes.insert((&operation.method, &operation.path)) {
                return Err(SpecError::Invalid(format!(
                    "duplicate route `{} {}`",
                    operation.method, operation.path
                )));
            }

            let id_count = operation
                .path
                .split('/')
                .filter(|part| *part == "{id}")
                .count();
            if id_count > 1 {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` has multiple `{{id}}` placeholders",
                    operation.name
                )));
            }
            if id_count == 1 && !operation.path.ends_with("/{id}") {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` has a nonterminal `{{id}}` placeholder; it must be the final path segment",
                    operation.name
                )));
            }
            if let Some(other) = self.operations[..index].iter().find(|other| {
                other.method == operation.method
                    && static_and_id_routes_overlap(&other.path, &operation.path)
            }) {
                return Err(SpecError::Invalid(format!(
                    "ambiguous route `{} {}`: it overlaps `{} {}`",
                    operation.method, operation.path, other.method, other.path
                )));
            }

            if !self
                .initial_state
                .resources
                .contains_key(&operation.resource)
            {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` references unknown resource `{}`",
                    operation.name, operation.resource
                )));
            }

            if operation.action != Action::Update
                && operation.update_semantics != UpdateSemantics::ShallowReplace
            {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` may set update_semantics only for update actions",
                    operation.name
                )));
            }

            let has_id = id_count == 1;
            let needs_id = matches!(
                operation.action,
                Action::Get | Action::Update | Action::Delete
            );
            if needs_id != has_id {
                return Err(SpecError::Invalid(format!(
                    "operation `{}` has an incompatible path for {:?}",
                    operation.name, operation.action
                )));
            }
        }
        Ok(())
    }
}

pub(crate) fn static_and_id_routes_overlap(first: &str, second: &str) -> bool {
    let first_parts: Vec<_> = first.split('/').collect();
    let second_parts: Vec<_> = second.split('/').collect();
    let first_has_id = first_parts.contains(&"{id}");
    let second_has_id = second_parts.contains(&"{id}");

    first_has_id != second_has_id
        && first_parts.len() == second_parts.len()
        && first_parts
            .into_iter()
            .zip(second_parts)
            .all(|(first, second)| first == second || first == "{id}" || second == "{id}")
}
