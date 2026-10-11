//! The numbers a text states, for checking a draft's numbers against its
//! source. Web addresses are left out: their digits are not claims.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

// `LazyLock` compiles each pattern once, the first time it is used.
static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S*://\S+|www\.\S+").unwrap());
static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+(?:[.,]\d+)*").unwrap());

/// The numbers in `text`, written without thousands separators: "1,200"
/// and "1200" are the same number. A decimal comma is read as a point.
pub fn in_text(text: &str) -> HashSet<String> {
    let without_urls = URL.replace_all(text, " ");
    NUMBER
        .find_iter(&without_urls)
        .map(|m| normalise(m.as_str()))
        .collect()
}

/// Every number anywhere in a JSON value: in its strings, and its numbers.
pub fn in_value(value: &Value) -> HashSet<String> {
    let mut found = HashSet::new();
    collect(value, &mut found);
    found
}

fn collect(value: &Value, found: &mut HashSet<String>) {
    match value {
        Value::String(s) => found.extend(in_text(s)),
        Value::Number(n) => {
            found.insert(normalise(&n.to_string()));
        }
        Value::Array(items) => items.iter().for_each(|v| collect(v, found)),
        Value::Object(fields) => fields.values().for_each(|v| collect(v, found)),
        Value::Bool(_) | Value::Null => {}
    }
}

/// "1,200" is 1200; "3,5" and "3.5" are 3.5. A comma followed by exactly
/// three digits is a thousands separator; any other comma is a decimal one.
fn normalise(number: &str) -> String {
    let parts: Vec<&str> = number.split(',').collect();
    let thousands = parts.len() > 1 && parts[1..].iter().all(|p| p.len() == 3 && !p.contains('.'));
    if thousands {
        parts.concat()
    } else {
        number.replace(',', ".")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn set(items: &[&str]) -> HashSet<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_numbers_but_not_web_addresses() {
        assert_eq!(
            in_text("14 likes, up 30% to 1,200 users in 2026: https://x.dev/p/3mx9"),
            set(&["14", "30", "1200", "2026"])
        );
        assert_eq!(in_text("version 2.5 and 3,5"), set(&["2.5", "3.5"]));
        assert!(in_text("no numbers here").is_empty());
    }

    #[test]
    fn reads_numbers_in_json() {
        let post = json!({ "likes": 4, "text": "2 tools", "url": "https://a/9" });
        assert_eq!(in_value(&post), set(&["4", "2"]));
    }
}
