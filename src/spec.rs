use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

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
    pub operations: Vec<Operation>,
}

/// Serializable resource state, keyed by collection and then resource ID.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct State {
    pub resources: BTreeMap<String, BTreeMap<String, Value>>,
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

#[derive(Debug, Error)]
pub enum SpecError {
    #[error("invalid simulator JSON: {0}")]
    Json(#[from] serde_json::Error),
    #[error("invalid simulator spec: {0}")]
    Invalid(String),
}

impl SimulatorSpec {
    /// Parses and semantically validates a simulator specification.
    pub fn from_json_str(input: &str) -> Result<Self, SpecError> {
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
        if self.operations.is_empty() {
            return Err(SpecError::Invalid(
                "operations must contain at least one operation".into(),
            ));
        }

        let mut routes = BTreeSet::new();
        let mut names = BTreeSet::new();
        for operation in &self.operations {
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

            let has_id = operation.path.ends_with("/{id}");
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
