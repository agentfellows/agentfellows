//! Checks an action's input against the part of JSON Schema manifests use:
//! an object's properties, which are required, which others are refused,
//! and each one's type, choices and bounds. The words are for the agent
//! that made the call, so it can call again correctly.

use serde_json::Value;

/// Why `input` does not fit `schema`, or nothing.
pub fn check(schema: &Value, input: &Value) -> Result<(), String> {
    let Some(given) = input.as_object() else {
        return Err("the input is an object".into());
    };
    let empty = serde_json::Map::new();
    let properties = schema
        .get("properties")
        .and_then(Value::as_object)
        .unwrap_or(&empty);
    for name in schema
        .get("required")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if given.get(name).is_none_or(Value::is_null) {
            return Err(format!("{name} is needed"));
        }
    }
    let closed = schema.get("additionalProperties") == Some(&Value::Bool(false));
    for (name, value) in given {
        match properties.get(name) {
            Some(p) => property(name, p, value)?,
            None if closed => {
                let known: Vec<&str> = properties.keys().map(String::as_str).collect();
                return Err(if known.is_empty() {
                    "it takes no input".into()
                } else {
                    format!("{name} is not one of its inputs: {}", known.join(", "))
                });
            }
            None => {}
        }
    }
    Ok(())
}

fn property(name: &str, schema: &Value, value: &Value) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    if let Some(kind) = schema.get("type").and_then(Value::as_str) {
        let fits = match kind {
            "string" => value.is_string(),
            "integer" => value.is_i64() || value.is_u64(),
            "number" => value.is_number(),
            "boolean" => value.is_boolean(),
            "array" => value.is_array(),
            "object" => value.is_object(),
            _ => true,
        };
        if !fits {
            return Err(format!("{name} is {}", a_kind(kind)));
        }
    }
    if let Some(choices) = schema.get("enum").and_then(Value::as_array)
        && !choices.contains(value)
    {
        let words: Vec<String> = choices
            .iter()
            .map(|c| c.as_str().map_or_else(|| c.to_string(), String::from))
            .collect();
        return Err(format!("{name} is {}", either(&words)));
    }
    if let Some(n) = value.as_f64() {
        if let Some(min) = schema.get("minimum").and_then(Value::as_f64)
            && n < min
        {
            return Err(format!("{name} is at least {min}"));
        }
        if let Some(max) = schema.get("maximum").and_then(Value::as_f64)
            && n > max
        {
            return Err(format!("{name} is at most {max}"));
        }
    }
    if let (Some(s), Some(max)) = (
        value.as_str(),
        schema.get("maxLength").and_then(Value::as_u64),
    ) && s.chars().count() as u64 > max
    {
        return Err(format!("{name} is at most {max} characters"));
    }
    Ok(())
}

fn a_kind(kind: &str) -> &'static str {
    match kind {
        "string" => "text",
        "integer" => "a whole number",
        "number" => "a number",
        "boolean" => "true or false",
        "array" => "a list",
        _ => "an object",
    }
}

/// `a`, `a or b`, `a, b or c`.
fn either(words: &[String]) -> String {
    match words {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn it_says_what_is_wrong_in_words_an_agent_can_act_on() {
        let schema = json!({
            "type": "object",
            "properties": {
                "number": { "type": "integer" },
                "closed_as": { "type": "string", "enum": ["completed", "not_planned"] },
                "limit": { "type": "integer", "maximum": 50 },
            },
            "required": ["number"],
            "additionalProperties": false,
        });
        let cases = [
            (json!({}), "number is needed"),
            (json!({ "number": "7" }), "number is a whole number"),
            (
                json!({ "number": 7, "closed_as": "bored" }),
                "closed_as is completed or not_planned",
            ),
            (json!({ "number": 7, "limit": 99 }), "limit is at most 50"),
            (json!({ "number": 7, "x": 1 }), "x is not one of its inputs"),
        ];
        for (input, words) in cases {
            let e = check(&schema, &input).unwrap_err();
            assert!(e.contains(words), "{input}: {e}");
        }
        assert!(check(&schema, &json!({ "number": 7, "closed_as": "completed" })).is_ok());
    }
}
