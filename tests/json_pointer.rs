//! RFC 6901 JSON Pointer escaping in state-difference paths.
//!
//! Exact expectations are checked against a hand-written table, and every
//! reported path is resolved with `serde_json::Value::pointer`, an independent
//! RFC 6901 implementation, to prove that it addresses the reported values.

use std::collections::{BTreeMap, BTreeSet};

use doppelstate::diff::{StateDifference, StateDifferenceKind, compare_states};
use doppelstate::spec::State;
use serde_json::{Value, json};

/// Raw keys and their RFC 6901 reference-token encodings.
const ESCAPES: &[(&str, &str)] = &[
    ("plain", "plain"),
    ("~", "~0"),
    ("/", "~1"),
    ("~~", "~0~0"),
    ("//", "~1~1"),
    ("~/", "~0~1"),
    ("/~", "~1~0"),
    // Keys that already look like escape sequences must be escaped again.
    ("~0", "~00"),
    ("~1", "~01"),
    ("~01", "~001"),
    ("~10", "~010"),
    ("a~1b", "a~01b"),
    ("a/b~c", "a~1b~0c"),
    ("odd/key~1", "odd~1key~01"),
    // Empty, numeric-looking, and other characters RFC 6901 leaves alone.
    ("", ""),
    ("0", "0"),
    ("01", "01"),
    ("-", "-"),
    (" ", " "),
    ("%2F", "%2F"),
    ("a\\b", "a\\b"),
    ("\"", "\""),
    ("é/ü", "é~1ü"),
];

fn state(resources: Value) -> State {
    serde_json::from_value(json!({ "resources": resources })).unwrap()
}

/// Asserts that every path resolves, in both serialized states, to exactly the
/// values the difference reports.
fn assert_paths_resolve(expected: &State, actual: &State, differences: &[StateDifference]) {
    let expected_value = serde_json::to_value(expected).unwrap();
    let actual_value = serde_json::to_value(actual).unwrap();
    for difference in differences {
        assert!(
            difference.path.starts_with('/'),
            "{:?} is not a JSON Pointer into the state",
            difference.path
        );
        assert_eq!(
            expected_value.pointer(&difference.path),
            difference.expected.as_ref(),
            "expected side of {:?}",
            difference.path
        );
        assert_eq!(
            actual_value.pointer(&difference.path),
            difference.actual.as_ref(),
            "actual side of {:?}",
            difference.path
        );
    }
}

#[test]
fn field_keys_are_escaped_and_resolve_with_rfc_6901() {
    let mut expected_fields = serde_json::Map::new();
    let mut actual_fields = serde_json::Map::new();
    for (index, (raw, _)) in ESCAPES.iter().enumerate() {
        expected_fields.insert((*raw).into(), json!(index));
        actual_fields.insert((*raw).into(), json!(format!("changed-{index}")));
    }
    let expected = state(json!({"todos": {"todo-1": expected_fields}}));
    let actual = state(json!({"todos": {"todo-1": actual_fields}}));

    let differences = compare_states(&expected, &actual);
    assert_eq!(differences.len(), ESCAPES.len());
    assert_paths_resolve(&expected, &actual, &differences);

    let by_path: BTreeMap<_, _> = differences
        .iter()
        .map(|difference| (difference.path.as_str(), difference))
        .collect();
    for (index, (raw, escaped)) in ESCAPES.iter().enumerate() {
        let path = format!("/resources/todos/todo-1/{escaped}");
        let difference = by_path
            .get(path.as_str())
            .unwrap_or_else(|| panic!("no difference at {path:?} for key {raw:?}"));
        assert_eq!(difference.kind, StateDifferenceKind::Changed);
        assert_eq!(difference.expected, Some(json!(index)));
    }
}

#[test]
fn escaped_paths_are_unique_for_distinct_keys() {
    let paths: BTreeSet<String> = ESCAPES
        .iter()
        .map(|(raw, _)| {
            let expected = state(json!({"c": {"r": {*raw: 1}}}));
            let actual = state(json!({"c": {"r": {*raw: 2}}}));
            let differences = compare_states(&expected, &actual);
            assert_eq!(differences.len(), 1, "key {raw:?}");
            differences[0].path.clone()
        })
        .collect();
    assert_eq!(paths.len(), ESCAPES.len(), "two keys share one pointer");
}

#[test]
fn collection_names_and_resource_ids_are_escaped_as_missing_and_extra() {
    // Spec validation forbids `/` in IDs, but traces may describe any state,
    // so comparison must still escape every level.
    let expected = state(json!({
        "a/b": {"x~y": {"id": "x~y"}},
        "~1": {"": {"id": ""}},
        "shared": {"0": {"id": "0"}}
    }));
    let actual = state(json!({
        "a~b": {"x/y": {"id": "x/y"}},
        "/": {"~0": {"id": "~0"}},
        "shared": {"00": {"id": "00"}}
    }));

    let differences = compare_states(&expected, &actual);
    assert_paths_resolve(&expected, &actual, &differences);
    let summary: Vec<(&str, StateDifferenceKind)> = differences
        .iter()
        .map(|difference| (difference.path.as_str(), difference.kind))
        .collect();
    // Order follows the raw keys (`/` < `a/b` < `a~b` < `shared` < `~1`), not
    // their escaped forms.
    assert_eq!(
        summary,
        [
            ("/resources/~1", StateDifferenceKind::Extra),
            ("/resources/a~1b", StateDifferenceKind::Missing),
            ("/resources/a~0b", StateDifferenceKind::Extra),
            ("/resources/shared/0", StateDifferenceKind::Missing),
            ("/resources/shared/00", StateDifferenceKind::Extra),
            ("/resources/~01", StateDifferenceKind::Missing),
        ]
    );
}

#[test]
fn empty_keys_produce_empty_reference_tokens_at_every_level() {
    let expected = state(json!({"": {"": {"id": "", "": "old"}}}));
    let actual = state(json!({"": {"": {"id": "", "": "new"}}}));

    let differences = compare_states(&expected, &actual);
    assert_paths_resolve(&expected, &actual, &differences);
    assert_eq!(differences.len(), 1);
    assert_eq!(differences[0].path, "/resources///");
    assert_eq!(differences[0].kind, StateDifferenceKind::Changed);
}

#[test]
fn numeric_object_keys_and_array_indices_share_syntax_but_resolve_correctly() {
    let expected = state(json!({"todos": {"todo-1": {
        "id": "todo-1",
        "0": "object key",
        "10": "ten",
        "tags": ["a", "b", {"~": "nested", "/": [0]}],
        "nested": {"1": ["x"], "-": "dash"}
    }}}));
    let actual = state(json!({"todos": {"todo-1": {
        "id": "todo-1",
        "0": "changed key",
        "tags": ["a", "B", {"~": "nested!", "/": [0, 1]}, "added"],
        "nested": {"1": [], "-": "dash"}
    }}}));

    let differences = compare_states(&expected, &actual);
    assert_paths_resolve(&expected, &actual, &differences);
    let summary: Vec<(&str, StateDifferenceKind)> = differences
        .iter()
        .map(|difference| (difference.path.as_str(), difference.kind))
        .collect();
    assert_eq!(
        summary,
        [
            ("/resources/todos/todo-1/0", StateDifferenceKind::Changed),
            ("/resources/todos/todo-1/10", StateDifferenceKind::Missing),
            (
                "/resources/todos/todo-1/nested/1/0",
                StateDifferenceKind::Missing
            ),
            (
                "/resources/todos/todo-1/tags/1",
                StateDifferenceKind::Changed
            ),
            (
                "/resources/todos/todo-1/tags/2/~1/1",
                StateDifferenceKind::Extra
            ),
            (
                "/resources/todos/todo-1/tags/2/~0",
                StateDifferenceKind::Changed
            ),
            ("/resources/todos/todo-1/tags/3", StateDifferenceKind::Extra),
        ]
    );
}

#[test]
fn whole_value_type_changes_stop_at_the_escaped_key() {
    let expected = state(json!({"t": {"r": {"id": "r", "a/b": {"deep": 1}, "~": [1, 2]}}}));
    let actual = state(json!({"t": {"r": {"id": "r", "a/b": [1], "~": {"0": 1}}}}));

    let differences = compare_states(&expected, &actual);
    assert_paths_resolve(&expected, &actual, &differences);
    let paths: Vec<&str> = differences.iter().map(|d| d.path.as_str()).collect();
    assert_eq!(paths, ["/resources/t/r/a~1b", "/resources/t/r/~0"]);
    assert!(
        differences
            .iter()
            .all(|difference| difference.kind == StateDifferenceKind::Changed)
    );
}

#[test]
fn escaped_differences_are_deterministic_and_identical_states_have_none() {
    let mut fields = serde_json::Map::new();
    for (raw, _) in ESCAPES {
        fields.insert((*raw).into(), json!({ *raw: [*raw] }));
    }
    let expected = state(json!({"c/~": {"r~/": fields}}));
    let mut actual = expected.clone();
    assert!(compare_states(&expected, &actual).is_empty());

    actual
        .resources
        .get_mut("c/~")
        .unwrap()
        .get_mut("r~/")
        .unwrap()
        .as_object_mut()
        .unwrap()
        .clear();
    let first = compare_states(&expected, &actual);
    let second = compare_states(&expected, &actual);
    assert_eq!(first, second);
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap()
    );
    assert_eq!(first.len(), ESCAPES.len());
    assert!(
        first
            .iter()
            .all(|difference| difference.path.starts_with("/resources/c~1~0/r~0~1/"))
    );
    assert_paths_resolve(&expected, &actual, &first);
}
