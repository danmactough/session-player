//! A small check of a reply against the JSON schemas `generate` and `reports`
//! send, for backends whose CLI can't enforce one (pi). It covers what those
//! schemas use: type, enum, properties, required, additionalProperties,
//! items, minItems, minLength and anyOf.

use serde_json::Value;

/// Removes fields the schema doesn't allow, then returns the first way `value` still fails
/// `schema`, such as "actions[0].priority: expected one of [\"high\",\"medium\",\"low\"]".
pub fn check(schema: &Value, value: &mut Value) -> Result<(), String> {
    check_at(schema, value, "")
}

fn check_at(schema: &Value, value: &mut Value, path: &str) -> Result<(), String> {
    let at = |msg: String| if path.is_empty() { msg } else { format!("{path}: {msg}") };
    if let Some(options) = schema.get("anyOf").and_then(Value::as_array) {
        for option in options {
            let mut copy = value.clone();
            if check_at(option, &mut copy, path).is_ok() {
                *value = copy;
                return Ok(());
            }
        }
        return Err(at("matches none of the allowed forms".to_string()));
    }
    if let Some(kind) = schema.get("type") {
        let kinds: Vec<&str> = match kind {
            Value::String(k) => vec![k.as_str()],
            Value::Array(ks) => ks.iter().filter_map(Value::as_str).collect(),
            _ => vec![],
        };
        if !kinds.iter().any(|k| is_type(value, k)) {
            return Err(at(format!("expected {}, got {}", kinds.join(" or "), type_name(value))));
        }
    }
    if let Some(allowed) = schema.get("enum").and_then(Value::as_array) {
        if !allowed.contains(value) {
            return Err(at(format!("expected one of {}", Value::Array(allowed.clone()))));
        }
    }
    if let (Some(min), Some(s)) = (schema.get("minLength").and_then(Value::as_u64), value.as_str()) {
        if (s.trim().chars().count() as u64) < min {
            return Err(at(format!("must have at least {min} characters")));
        }
    }
    if let Value::Array(items) = value {
        if let Some(min) = schema.get("minItems").and_then(Value::as_u64) {
            if (items.len() as u64) < min {
                return Err(at(format!("must have at least {min} items")));
            }
        }
        if let Some(item_schema) = schema.get("items") {
            for (i, item) in items.iter_mut().enumerate() {
                check_at(item_schema, item, &format!("{path}[{i}]"))?;
            }
        }
    }
    if let Value::Object(obj) = value {
        let props = schema.get("properties").and_then(Value::as_object);
        if schema.get("additionalProperties") == Some(&Value::Bool(false)) {
            obj.retain(|k, _| props.is_some_and(|p| p.contains_key(k)));
        }
        for name in schema.get("required").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
            if !obj.contains_key(name) {
                return Err(at(format!("missing the field {name:?}")));
            }
        }
        for (name, prop_schema) in props.into_iter().flatten() {
            if let Some(v) = obj.get_mut(name) {
                let child = if path.is_empty() { name.clone() } else { format!("{path}.{name}") };
                check_at(prop_schema, v, &child)?;
            }
        }
    }
    Ok(())
}

fn is_type(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "number" => value.is_number(),
        "integer" => value.is_i64() || value.is_u64(),
        "null" => value.is_null(),
        _ => true,
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
