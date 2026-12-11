use std::cmp::Ordering;
use std::collections::BTreeSet;

use serde_json::Value;

pub(crate) struct ListQuery {
    filters: Vec<(String, Value)>,
    sort: Option<String>,
    descending: bool,
}

impl ListQuery {
    pub(crate) fn parse(raw: Option<&str>) -> Result<Self, String> {
        let mut filters = Vec::new();
        let mut sort = None;
        let mut descending = false;
        let mut keys = BTreeSet::new();

        for pair in raw
            .unwrap_or_default()
            .split('&')
            .filter(|pair| !pair.is_empty())
        {
            let (key, value) = pair
                .split_once('=')
                .ok_or_else(|| "every query parameter must have the form `key=value`".to_owned())?;
            let key = percent_decode(key)?;
            if key.is_empty() {
                return Err("query parameter names must not be empty".into());
            }
            if !keys.insert(key.clone()) {
                return Err(format!("duplicate query parameter `{key}`"));
            }
            let value = percent_decode(value)?;
            match key.as_str() {
                "sort" => {
                    if value.is_empty() {
                        return Err("sort field must not be empty".into());
                    }
                    sort = Some(value);
                }
                "order" => {
                    descending = match value.as_str() {
                        "asc" => false,
                        "desc" => true,
                        _ => return Err("order must be `asc` or `desc`".into()),
                    };
                }
                _ => filters.push((
                    key,
                    serde_json::from_str(&value).unwrap_or(Value::String(value)),
                )),
            }
        }

        if raw.is_some_and(|raw| {
            raw.split('&')
                .any(|pair| pair.is_empty() && !raw.is_empty())
        }) {
            return Err("query parameters must not contain empty segments".into());
        }
        if sort.is_none() && keys.contains("order") {
            return Err("order requires a sort field".into());
        }
        Ok(Self {
            filters,
            sort,
            descending,
        })
    }

    pub(crate) fn matches(&self, record: &Value) -> bool {
        self.filters
            .iter()
            .all(|(field, expected)| record.get(field) == Some(expected))
    }

    pub(crate) fn compare(
        &self,
        first_id: &str,
        first: &Value,
        second_id: &str,
        second: &Value,
    ) -> Ordering {
        let Some(field) = &self.sort else {
            return first_id.cmp(second_id);
        };
        match (first.get(field), second.get(field)) {
            (Some(first), Some(second)) => {
                let ordering = compare_values(first, second);
                let ordering = if self.descending {
                    ordering.reverse()
                } else {
                    ordering
                };
                ordering.then_with(|| first_id.cmp(second_id))
            }
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => first_id.cmp(second_id),
        }
    }
}

fn compare_values(first: &Value, second: &Value) -> Ordering {
    match (first, second) {
        (Value::Number(first), Value::Number(second)) => compare_numbers(first, second),
        (Value::Bool(first), Value::Bool(second)) => first.cmp(second),
        (Value::String(first), Value::String(second)) => first.cmp(second),
        _ if std::mem::discriminant(first) == std::mem::discriminant(second) => {
            canonical(first).cmp(&canonical(second))
        }
        _ => type_rank(first).cmp(&type_rank(second)),
    }
}

fn compare_numbers(first: &serde_json::Number, second: &serde_json::Number) -> Ordering {
    match (integer_parts(first), integer_parts(second)) {
        (Some(first), Some(second)) => compare_integers(first, second),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => first
            .as_f64()
            .expect("JSON numbers convert to f64")
            .total_cmp(&second.as_f64().expect("JSON numbers convert to f64")),
    }
}

fn integer_parts(number: &serde_json::Number) -> Option<(bool, u64)> {
    if let Some(value) = number.as_i64() {
        Some((value.is_negative(), value.unsigned_abs()))
    } else {
        number.as_u64().map(|value| (false, value))
    }
}

fn compare_integers(first: (bool, u64), second: (bool, u64)) -> Ordering {
    match (first.0, second.0) {
        (true, false) => Ordering::Less,
        (false, true) => Ordering::Greater,
        (true, true) => second.1.cmp(&first.1),
        (false, false) => first.1.cmp(&second.1),
    }
}

fn type_rank(value: &Value) -> u8 {
    match value {
        Value::Null => 0,
        Value::Bool(_) => 1,
        Value::Number(_) => 2,
        Value::String(_) => 3,
        Value::Array(_) => 4,
        Value::Object(_) => 5,
    }
}

fn canonical(value: &Value) -> String {
    serde_json::to_string(value).expect("JSON serialization cannot fail")
}

fn percent_decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'%' => {
                if index + 2 >= bytes.len() {
                    return Err("incomplete percent escape in query string".into());
                }
                let high = hex(bytes[index + 1])?;
                let low = hex(bytes[index + 2])?;
                output.push(high * 16 + low);
                index += 3;
            }
            b'+' => {
                output.push(b' ');
                index += 1;
            }
            byte => {
                output.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8(output).map_err(|_| "query strings must decode to UTF-8".into())
}

fn hex(byte: u8) -> Result<u8, String> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err("invalid percent escape in query string".into()),
    }
}
