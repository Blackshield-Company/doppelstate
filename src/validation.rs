use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::{Map, Value};

use crate::diff::child_path;
use crate::spec::{FieldRule, FieldType};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FieldError {
    pub(crate) pointer: String,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

pub(crate) fn validate_fields(
    rules: &BTreeMap<String, FieldRule>,
    object: &Map<String, Value>,
    require_all: bool,
) -> Vec<FieldError> {
    let mut errors = Vec::new();
    for (name, rule) in rules {
        let pointer = child_path("", name);
        match object.get(name) {
            None if require_all && rule.required => errors.push(required(pointer)),
            None => {}
            Some(Value::Null) if rule.required => errors.push(required(pointer)),
            Some(Value::Null) if !require_all => {}
            Some(value) => {
                if let Some(kind) = rule.kind
                    && !kind.matches(value)
                {
                    errors.push(FieldError {
                        pointer,
                        code: "invalid_type",
                        message: format!("Expected {}", kind.label()),
                    });
                }
            }
        }
    }
    errors
}

pub(crate) fn invalid_id() -> FieldError {
    FieldError {
        pointer: "/id".into(),
        code: "invalid_id",
        message: "Expected a non-empty string ID without `/`, `?`, `#`, or `%`".into(),
    }
}

fn required(pointer: String) -> FieldError {
    FieldError {
        pointer,
        code: "required",
        message: "Field is required and must not be null or deleted".into(),
    }
}

impl FieldType {
    fn matches(self, value: &Value) -> bool {
        match self {
            Self::String => value.is_string(),
            Self::Number => value.is_number(),
            Self::Integer => value
                .as_number()
                .is_some_and(|number| number.as_i64().is_some() || number.as_u64().is_some()),
            Self::Boolean => value.is_boolean(),
            Self::Object => value.is_object(),
            Self::Array => value.is_array(),
            Self::Null => value.is_null(),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::String => "a string",
            Self::Number => "a number",
            Self::Integer => "an integer",
            Self::Boolean => "a boolean",
            Self::Object => "an object",
            Self::Array => "an array",
            Self::Null => "null",
        }
    }
}
