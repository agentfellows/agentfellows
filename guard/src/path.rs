//! Paths into a tool's result, such as `posts[].url`: the `url` of every
//! item of the `posts` array. A segment ending in `[]` walks every item of
//! an array; any other segment reads one field of an object.

use serde_json::Value;

/// Every value the path reaches in `root`, each with the object that holds
/// it: for `posts[].url`, each post's URL with the post itself.
pub fn select<'a>(root: &'a Value, path: &str) -> Vec<(&'a Value, &'a Value)> {
    let segments: Vec<&str> = path.split('.').filter(|s| !s.is_empty()).collect();
    let mut found = Vec::new();
    walk(root, root, &segments, &mut found);
    found
}

fn walk<'a>(
    holder: &'a Value,
    here: &'a Value,
    segments: &[&str],
    found: &mut Vec<(&'a Value, &'a Value)>,
) {
    let Some((first, rest)) = segments.split_first() else {
        found.push((holder, here));
        return;
    };
    // `strip_suffix` returns the name without "[]" when the segment ends
    // with it, and `None` when it does not.
    match first.strip_suffix("[]") {
        Some(name) => {
            if let Some(Value::Array(items)) = here.get(name) {
                for item in items {
                    walk(item, item, rest, found);
                }
            }
        }
        None => {
            if let Some(next) = here.get(*first) {
                walk(here, next, rest, found);
            }
        }
    }
}

/// A path is one or more names, each optionally ending in `[]`.
pub fn valid(path: &str) -> bool {
    !path.is_empty()
        && path.split('.').all(|s| {
            let name = s.strip_suffix("[]").unwrap_or(s);
            !name.is_empty() && !name.contains('[') && !name.contains(']')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn walks_arrays_and_fields() {
        let result = json!({ "posts": [
            { "url": "https://a", "likes": 4 },
            { "url": "https://b" },
            { "text": "no url" }
        ]});
        let urls: Vec<&Value> = select(&result, "posts[].url")
            .into_iter()
            .map(|(_, v)| v)
            .collect();
        assert_eq!(urls, [&json!("https://a"), &json!("https://b")]);
        let (holder, _) = select(&result, "posts[].url")[0];
        assert_eq!(holder["likes"], 4, "the holder is the post itself");
        assert!(select(&result, "missing[].url").is_empty());
    }

    #[test]
    fn checks_its_shape() {
        assert!(valid("posts[].url"));
        assert!(valid("url"));
        assert!(!valid(""));
        assert!(!valid("posts..url"));
        assert!(!valid("posts[0].url"));
    }
}
