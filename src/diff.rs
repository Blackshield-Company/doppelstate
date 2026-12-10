use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::spec::State;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StateDifferenceKind {
    Changed,
    Missing,
    Extra,
}

/// One deterministic final-state difference. Paths are RFC 6901 JSON Pointers.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateDifference {
    pub path: String,
    pub kind: StateDifferenceKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expected: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub actual: Option<Value>,
}

pub fn compare_states(expected: &State, actual: &State) -> Vec<StateDifference> {
    let expected = serde_json::to_value(expected).expect("state serialization cannot fail");
    let actual = serde_json::to_value(actual).expect("state serialization cannot fail");
    let mut differences = Vec::new();
    diff_value("", &expected, &actual, &mut differences);
    differences
}

fn diff_value(
    path: &str,
    expected: &Value,
    actual: &Value,
    differences: &mut Vec<StateDifference>,
) {
    match (expected, actual) {
        (Value::Object(expected), Value::Object(actual)) => {
            let keys: BTreeSet<_> = expected.keys().chain(actual.keys()).collect();
            for key in keys {
                let path = child_path(path, key);
                match (expected.get(key), actual.get(key)) {
                    (Some(expected), Some(actual)) => {
                        diff_value(&path, expected, actual, differences);
                    }
                    (Some(expected), None) => differences.push(StateDifference {
                        path,
                        kind: StateDifferenceKind::Missing,
                        expected: Some(expected.clone()),
                        actual: None,
                    }),
                    (None, Some(actual)) => differences.push(StateDifference {
                        path,
                        kind: StateDifferenceKind::Extra,
                        expected: None,
                        actual: Some(actual.clone()),
                    }),
                    (None, None) => unreachable!("key came from at least one object"),
                }
            }
        }
        (Value::Array(expected), Value::Array(actual)) => {
            for index in 0..expected.len().max(actual.len()) {
                let path = format!("{path}/{index}");
                match (expected.get(index), actual.get(index)) {
                    (Some(expected), Some(actual)) => {
                        diff_value(&path, expected, actual, differences);
                    }
                    (Some(expected), None) => differences.push(StateDifference {
                        path,
                        kind: StateDifferenceKind::Missing,
                        expected: Some(expected.clone()),
                        actual: None,
                    }),
                    (None, Some(actual)) => differences.push(StateDifference {
                        path,
                        kind: StateDifferenceKind::Extra,
                        expected: None,
                        actual: Some(actual.clone()),
                    }),
                    (None, None) => unreachable!("index came from at least one array"),
                }
            }
        }
        _ if expected != actual => differences.push(StateDifference {
            path: path.into(),
            kind: StateDifferenceKind::Changed,
            expected: Some(expected.clone()),
            actual: Some(actual.clone()),
        }),
        _ => {}
    }
}

/// Appends `key` to an RFC 6901 JSON Pointer, escaping `~` and `/`.
pub(crate) fn child_path(path: &str, key: &str) -> String {
    let escaped = key.replace('~', "~0").replace('/', "~1");
    format!("{path}/{escaped}")
}

#[cfg(test)]
mod tests {
    use super::child_path;

    #[test]
    fn json_pointer_path_escapes_resource_keys() {
        assert_eq!(
            child_path("/resources", "odd/key~1"),
            "/resources/odd~1key~01"
        );
    }
}
