use serde_json::{Map, Value, json};

const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;

fn type_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(n) => match n.as_f64() {
            Some(f) if f.fract() == 0.0 => "integer",
            _ => "number",
        },
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}

fn fits(value: &Value, ty: &str) -> bool {
    let actual = type_of(value);
    match ty {
        "number" => matches!(actual, "number" | "integer"),
        "integer" => {
            actual == "integer" && value.as_f64().is_some_and(|f| f.abs() <= MAX_SAFE_INTEGER)
        }
        other => actual == other,
    }
}

fn word(ty: &str) -> String {
    match ty {
        "integer" => "a whole number".into(),
        "null" => "null".into(),
        "array" => "a list".into(),
        "object" => "an object".into(),
        other => format!("a {other}"),
    }
}

pub fn number_text(value: &Value) -> String {
    match value.as_f64() {
        Some(f) if f.fract() == 0.0 && f.abs() < 1e21 => format!("{}", f as i64),
        Some(f) => format!("{f}"),
        None => value.to_string(),
    }
}

fn shown(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(_) => number_text(value),
        other => other.to_string(),
    }
}

fn upper_first(text: String) -> String {
    let mut chars = text.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

fn pattern_matches(pattern: &str, text: &str) -> bool {
    regex::Regex::new(pattern).is_ok_and(|re| re.is_match(text))
}

fn number(schema: &Map<String, Value>, key: &str) -> Option<f64> {
    schema.get(key).and_then(Value::as_f64)
}

pub fn schema_problem(schema: &Value, value: &Value, path: &str) -> Option<String> {
    let empty = Map::new();
    let schema = schema.as_object().unwrap_or(&empty);
    if let Some(options) = schema.get("anyOf").and_then(Value::as_array) {
        return (!options
            .iter()
            .any(|o| schema_problem(o, value, path).is_none()))
        .then(|| format!("{path} doesn't match any of its forms."));
    }
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !types.is_empty() && !types.iter().any(|t| fits(value, t)) {
        let words: Vec<String> = types.iter().map(|t| word(t)).collect();
        return Some(format!("{path} must be {}.", words.join(" or ")));
    }
    if let Some(constant) = schema.get("const")
        && value != constant
    {
        return Some(format!("{path} must be {constant}."));
    }
    if let Some(options) = schema.get("enum").and_then(Value::as_array)
        && !options.contains(value)
    {
        let listed: Vec<String> = options.iter().map(shown).collect();
        return Some(format!("{path} must be one of: {}.", listed.join(", ")));
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = number(schema, "minimum")
            && n < min
        {
            return Some(format!(
                "{path} must be at least {}.",
                number_text(&json!(min))
            ));
        }
        if let Some(max) = number(schema, "maximum")
            && n > max
        {
            return Some(format!(
                "{path} must be at most {}.",
                number_text(&json!(max))
            ));
        }
        if let Some(floor) = number(schema, "exclusiveMinimum")
            && n <= floor
        {
            return Some(format!(
                "{path} must be above {}.",
                number_text(&json!(floor))
            ));
        }
    }
    if let (Some(text), Some(pattern)) = (
        value.as_str(),
        schema.get("pattern").and_then(Value::as_str),
    ) && !pattern_matches(pattern, text)
    {
        return Some(format!("{path} doesn't have the right form."));
    }
    if let Some(items) = value.as_array() {
        if let Some(min) = number(schema, "minItems")
            && (items.len() as f64) < min
        {
            let plural = if min == 1.0 { "" } else { "s" };
            return Some(format!(
                "{path} needs at least {} item{plural}.",
                number_text(&json!(min))
            ));
        }
        if let Some(max) = number(schema, "maxItems")
            && (items.len() as f64) > max
        {
            return Some(format!(
                "{path} takes at most {} items.",
                number_text(&json!(max))
            ));
        }
        if let Some(prefix) = schema.get("prefixItems").and_then(Value::as_array) {
            for (i, item) in prefix.iter().enumerate() {
                let at = items.get(i).unwrap_or(&Value::Null);
                if items.get(i).is_none() {
                    if let Some(problem) = missing_item_problem(item, &format!("{path}[{i}]")) {
                        return Some(problem);
                    }
                    continue;
                }
                if let Some(problem) = schema_problem(item, at, &format!("{path}[{i}]")) {
                    return Some(problem);
                }
            }
        }
        if let Some(each) = schema.get("items").filter(|s| s.is_object()) {
            for (i, item) in items.iter().enumerate() {
                if let Some(problem) = schema_problem(each, item, &format!("{path}[{i}]")) {
                    return Some(problem);
                }
            }
        }
    }
    if let Some(fields) = value.as_object() {
        let properties = schema
            .get("properties")
            .and_then(Value::as_object)
            .unwrap_or(&empty);
        let top = path == "params";
        for key in schema
            .get("required")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            if !fields.contains_key(key) {
                let lead = if top {
                    String::new()
                } else {
                    format!("{path}: ")
                };
                return Some(upper_first(format!("{lead}{key} is required.")));
            }
        }
        for (key, item) in fields {
            let at = if top {
                key.clone()
            } else {
                format!("{path}.{key}")
            };
            if let Some(known) = properties.get(key) {
                if let Some(problem) = schema_problem(known, item, &at) {
                    return Some(problem);
                }
                continue;
            }
            match schema.get("additionalProperties") {
                Some(Value::Bool(false)) => {
                    let takes: Vec<&str> = properties.keys().map(String::as_str).collect();
                    let who = if top { "This method" } else { path };
                    let listed = if takes.is_empty() {
                        String::new()
                    } else {
                        format!(" (it takes {})", takes.join(", "))
                    };
                    return Some(format!("{who} takes no {key}{listed}."));
                }
                Some(nested @ Value::Object(_)) => {
                    if let Some(problem) = schema_problem(nested, item, &at) {
                        return Some(problem);
                    }
                }
                _ => {}
            }
        }
    }
    None
}

fn missing_item_problem(schema: &Value, path: &str) -> Option<String> {
    let types: Vec<&str> = match schema.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if schema.get("anyOf").is_some() {
        return Some(format!("{path} doesn't match any of its forms."));
    }
    if types.is_empty() {
        return None;
    }
    let words: Vec<String> = types.iter().map(|t| word(t)).collect();
    Some(format!("{path} must be {}.", words.join(" or ")))
}

pub fn obj(properties: Value, required: &[&str]) -> Value {
    json!({ "type": "object", "properties": properties, "required": required, "additionalProperties": false })
}

pub fn id(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

pub fn text(description: &str) -> Value {
    json!({ "type": "string", "description": description })
}

pub fn bool(description: &str) -> Value {
    json!({ "type": "boolean", "description": description })
}

pub fn ids(description: &str, max: u64) -> Value {
    json!({ "type": "array", "items": { "type": "string" }, "minItems": 1, "maxItems": max, "description": description })
}

pub fn int(description: &str, minimum: Option<i64>, maximum: Option<i64>) -> Value {
    let mut out = json!({ "type": "integer", "description": description });
    if let Some(min) = minimum {
        out["minimum"] = json!(min);
    }
    if let Some(max) = maximum {
        out["maximum"] = json!(max);
    }
    out
}

pub fn one_of(values: &[&str], description: &str) -> Value {
    json!({ "type": "string", "enum": values, "description": description })
}

pub fn window() -> Value {
    id("A window id from windows")
}

pub fn tab() -> Value {
    id("A tab id from windows or tabs.list")
}

pub fn profile() -> Value {
    id("A profile id from profiles.list; the default profile when left out")
}

pub fn page_limit() -> Value {
    int("At most this many items (default 100)", Some(1), Some(1000))
}

pub fn page_offset() -> Value {
    int("Skip this many items first (default 0)", Some(0), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn problem(schema: Value, value: Value) -> Option<String> {
        schema_problem(&schema, &value, "params")
    }

    #[test]
    fn problems_read_like_the_old_socket() {
        let split = obj(
            json!({ "split": id("A split id"), "sizes": { "type": "array", "items": { "type": "number", "exclusiveMinimum": 0, "maximum": 1_000_000 }, "minItems": 2, "maxItems": 4 } }),
            &["split", "sizes"],
        );
        assert_eq!(
            problem(split.clone(), json!({ "sizes": [1, 2] })),
            Some("Split is required.".into())
        );
        assert_eq!(
            problem(split.clone(), json!({ "split": "s", "sizes": [1] })),
            Some("sizes needs at least 2 items.".into())
        );
        assert_eq!(
            problem(split.clone(), json!({ "split": "s", "sizes": [1, 0] })),
            Some("sizes[1] must be above 0.".into())
        );
        assert_eq!(
            problem(split.clone(), json!({ "split": "s", "sizes": [1, 2e6] })),
            Some("sizes[1] must be at most 1000000.".into())
        );
        assert_eq!(
            problem(split.clone(), json!({ "split": 4, "sizes": [1, 2] })),
            Some("split must be a string.".into())
        );
        assert_eq!(
            problem(
                split.clone(),
                json!({ "split": "s", "sizes": [1, 2], "x": 1 })
            ),
            Some("This method takes no x (it takes split, sizes).".into())
        );
        assert_eq!(
            problem(split, json!({ "split": "s", "sizes": [1.5, 2] })),
            None
        );
        let orientation = obj(
            json!({ "orientation": one_of(&["horizontal", "vertical"], "") }),
            &[],
        );
        assert_eq!(
            problem(orientation, json!({ "orientation": "diagonal" })),
            Some("orientation must be one of: horizontal, vertical.".into())
        );
        let limit = obj(json!({ "limit": page_limit() }), &[]);
        assert_eq!(
            problem(limit.clone(), json!({ "limit": 1.5 })),
            Some("limit must be a whole number.".into())
        );
        assert_eq!(
            problem(limit.clone(), json!({ "limit": 0 })),
            Some("limit must be at least 1.".into())
        );
        assert_eq!(problem(limit, json!({ "limit": 1.0 })), None);
        let nested = obj(
            json!({ "look": obj(json!({ "tint": text("") }), &["tint"]) }),
            &[],
        );
        assert_eq!(
            problem(nested.clone(), json!({ "look": {} })),
            Some("Look: tint is required.".into())
        );
        assert_eq!(
            problem(nested, json!({ "look": { "tint": "a", "z": 1 } })),
            Some("look takes no z (it takes tint).".into())
        );
        let either = json!({ "anyOf": [{ "type": "string" }, { "type": "null" }] });
        assert_eq!(
            problem(obj(json!({ "a": either }), &[]), json!({ "a": 1 })),
            Some("a doesn't match any of its forms.".into())
        );
        let nullable = obj(json!({ "a": { "type": ["string", "null"] } }), &[]);
        assert_eq!(
            problem(nullable, json!({ "a": 1 })),
            Some("a must be a string or null.".into())
        );
    }

    #[test]
    fn hostile_inputs_never_panic_the_schema_check() {
        let schema = obj(
            json!({ "a": ids("", 3), "b": int("", Some(0), Some(9)), "c": text("") }),
            &["a"],
        );
        for value in crate::control_ops::tests::shared_hostile_values() {
            let _ = schema_problem(&schema, &value, "params");
            let _ = schema_problem(
                &schema,
                &json!({ "a": &value, "b": &value, "c": &value }),
                "params",
            );
        }
    }
}
