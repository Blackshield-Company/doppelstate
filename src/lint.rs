use std::collections::BTreeSet;

use serde::Serialize;
use serde_json::Value;

use crate::diff::child_path;
use crate::spec::{
    Action, SIMULATOR_FORMAT_V1, SimulatorSpec, UpdateSemantics, is_valid_resource_id,
    static_and_id_routes_overlap,
};
use crate::validation::validate_fields;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(deny_unknown_fields)]
pub struct LintIssue {
    pub pointer: String,
    pub message: String,
}

pub fn lint_json(input: &str) -> Vec<LintIssue> {
    match SimulatorSpec::from_json_str(input) {
        Ok(_) => Vec::new(),
        Err(error) => {
            let mut issues = vec![LintIssue {
                pointer: String::new(),
                message: error.to_string(),
            }];
            if let Ok(spec) = serde_json::from_str::<SimulatorSpec>(input) {
                issues.extend(semantic_issues(&spec));
            }
            issues.sort();
            issues.dedup();
            issues
        }
    }
}

fn semantic_issues(spec: &SimulatorSpec) -> Vec<LintIssue> {
    let mut issues = Vec::new();
    let mut push = |pointer: String, message: String| issues.push(LintIssue { pointer, message });
    if spec.format != SIMULATOR_FORMAT_V1 {
        push(
            "/format".into(),
            format!("use the supported format identifier `{SIMULATOR_FORMAT_V1}`"),
        );
    }
    if spec.name.trim().is_empty() {
        push("/name".into(), "use a non-empty simulator name".into());
    }
    if spec.initial_state.resources.is_empty() {
        push(
            "/initial_state/resources".into(),
            "declare at least one resource collection".into(),
        );
    }
    for (collection, records) in &spec.initial_state.resources {
        if collection.trim().is_empty() {
            push(
                "/initial_state/resources".into(),
                "resource collection names must not be blank".into(),
            );
        }
        for (id, record) in records {
            let collection_pointer = child_path("/initial_state/resources", collection);
            let pointer = child_path(&collection_pointer, id);
            if !is_valid_resource_id(id) {
                push(
                    pointer.clone(),
                    "resource ids must be non-empty path segments without `/`, `?`, `#`, or `%`"
                        .into(),
                );
            }
            if !record.is_object() {
                push(pointer, "resource records must be JSON objects".into());
            } else if record.get("id").and_then(Value::as_str) != Some(id) {
                push(pointer, "resource id must match its string id field".into());
            }
        }
    }
    for (collection, rules) in &spec.fields {
        let collection_pointer = child_path("/fields", collection);
        let Some(records) = spec.initial_state.resources.get(collection) else {
            push(
                collection_pointer,
                "field rules must reference a declared resource collection".into(),
            );
            continue;
        };
        for name in rules.keys() {
            if name.trim().is_empty() || name == "id" {
                push(
                    child_path(&collection_pointer, name),
                    "field names must be nonblank and must not redefine id".into(),
                );
            }
        }
        for (id, record) in records {
            if let Some(object) = record.as_object() {
                let record_pointer =
                    child_path(&child_path("/initial_state/resources", collection), id);
                for error in validate_fields(rules, object, true) {
                    push(format!("{record_pointer}{}", error.pointer), error.message);
                }
            }
        }
    }
    if spec.operations.is_empty() {
        push(
            "/operations".into(),
            "declare at least one operation".into(),
        );
    }
    let mut names = BTreeSet::new();
    let mut routes = BTreeSet::new();
    for (index, operation) in spec.operations.iter().enumerate() {
        let pointer = format!("/operations/{index}");
        if operation.name.trim().is_empty() {
            push(
                format!("{pointer}/name"),
                "use a non-empty operation name".into(),
            );
        }
        if !names.insert(&operation.name) {
            push(
                format!("{pointer}/name"),
                "operation names must be unique".into(),
            );
        }
        if operation.method.trim().is_empty() || !operation.path.starts_with('/') {
            push(
                pointer.clone(),
                "operations need a method and an absolute path".into(),
            );
        }
        if !routes.insert((&operation.method, &operation.path)) {
            push(
                pointer.clone(),
                "method and path routes must be unique".into(),
            );
        }
        if spec.operations[..index].iter().any(|other| {
            other.method == operation.method
                && static_and_id_routes_overlap(&other.path, &operation.path)
        }) {
            push(
                format!("{pointer}/path"),
                "static and item routes with matching shapes are ambiguous".into(),
            );
        }
        if !spec
            .initial_state
            .resources
            .contains_key(&operation.resource)
        {
            push(
                format!("{pointer}/resource"),
                "operation resource must reference a declared collection".into(),
            );
        }
        if operation.action != Action::Update
            && operation.update_semantics != UpdateSemantics::ShallowReplace
        {
            push(
                format!("{pointer}/update_semantics"),
                "only update operations may select update semantics".into(),
            );
        }
        let id_count = operation
            .path
            .split('/')
            .filter(|part| *part == "{id}")
            .count();
        if id_count > 1 || (id_count == 1 && !operation.path.ends_with("/{id}")) {
            push(
                format!("{pointer}/path"),
                "use at most one terminal {id} path placeholder".into(),
            );
        }
        let needs_id = matches!(
            operation.action,
            Action::Get | Action::Update | Action::Delete
        );
        if needs_id != (id_count == 1) {
            push(
                format!("{pointer}/path"),
                "list/create routes omit {id}; get/update/delete routes require it".into(),
            );
        }
    }
    issues
}
