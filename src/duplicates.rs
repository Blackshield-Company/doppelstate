//! Duplicate-key detection for resource state maps.
//!
//! `serde_json` keeps the last value when an object repeats a key, both for
//! `Value` and for `BTreeMap`, so a state map such as
//! `{"todo-1": {...}, "todo-1": {...}}` would load with one record silently
//! dropped. This module re-reads the raw document text and reports the first
//! repeated collection name or resource ID under `<state_key>/resources`.
//! Everything else in the document is skipped; shape and type errors are left
//! to the other load passes.

use std::collections::BTreeSet;
use std::fmt;

use serde::Deserializer;
use serde::de::{DeserializeSeed, IgnoredAny, MapAccess, SeqAccess, Visitor};

use crate::diff::child_path;

/// Returns a message naming the first duplicate collection name or resource
/// ID found in the state map stored under the top-level `state_key`, or
/// `None` when every key is unique.
pub(crate) fn find_duplicate_state_key(
    input: &str,
    state_key: &'static str,
) -> Result<Option<String>, serde_json::Error> {
    let mut deserializer = serde_json::Deserializer::from_str(input);
    let found = Scan {
        level: Level::Root { state_key },
        pointer: String::new(),
    }
    .deserialize(&mut deserializer)?;
    deserializer.end()?;
    Ok(found)
}

/// Where the scanner is in the document.
#[derive(Clone, Copy)]
enum Level {
    /// The document root; only `state_key` is descended into.
    Root { state_key: &'static str },
    /// A `State` object; only `resources` is descended into.
    State,
    /// The map from collection names to collections.
    Resources,
    /// One collection: the map from resource IDs to records.
    Collection,
    /// Any value whose keys do not matter here.
    Ignore,
}

struct Scan {
    level: Level,
    pointer: String,
}

impl<'de> DeserializeSeed<'de> for Scan {
    type Value = Option<String>;

    fn deserialize<D: Deserializer<'de>>(self, deserializer: D) -> Result<Self::Value, D::Error> {
        if matches!(self.level, Level::Ignore) {
            deserializer.deserialize_ignored_any(IgnoredAny)?;
            return Ok(None);
        }
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Scan {
    type Value = Option<String>;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_i64<E>(self, _: i64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_u64<E>(self, _: u64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_f64<E>(self, _: f64) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_str<E>(self, _: &str) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(None)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Self::Value, A::Error> {
        while seq.next_element::<IgnoredAny>()?.is_some() {}
        Ok(None)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
        let mut seen = BTreeSet::new();
        let mut found = None;
        while let Some(key) = map.next_key::<String>()? {
            if found.is_some() {
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            let child = match self.level {
                Level::Root { state_key } if key == state_key => Level::State,
                Level::State if key == "resources" => Level::Resources,
                Level::Resources => Level::Collection,
                _ => Level::Ignore,
            };
            let is_duplicate = matches!(self.level, Level::Resources | Level::Collection)
                && !seen.insert(key.clone());
            if is_duplicate {
                let what = if matches!(self.level, Level::Resources) {
                    "resource collection"
                } else {
                    "resource ID"
                };
                found = Some(format!("duplicate {what} `{key}` in `{}`", self.pointer));
                map.next_value::<IgnoredAny>()?;
                continue;
            }
            found = map.next_value_seed(Scan {
                level: child,
                pointer: child_path(&self.pointer, &key),
            })?;
        }
        Ok(found)
    }
}
