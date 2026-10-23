//! JSON and time text exactly as Go's standard library writes them.
//!
//! An audit chain's hashes may first have been computed by a Go program,
//! over JSON written by Go's `encoding/json` and times written as Go's
//! `time.RFC3339Nano`. To verify those chains, and to extend them, this
//! crate must produce the same bytes. Each rule below is one of Go's.

use chrono::{DateTime, Utc};

/// A string as a JSON string literal, escaped as Go's `json.Marshal` does:
/// `"` and `\`, `\b \f \n \r \t`, other control characters as `\u00xx`, the
/// HTML characters `< > &`, and the line and paragraph separators U+2028 and
/// U+2029.
pub fn string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// JSON text compacted as Go's `json.Marshal` compacts a `json.RawMessage`:
/// whitespace between tokens removed, the HTML characters `< > &` and U+2028
/// and U+2029 escaped, and everything else, including existing escapes,
/// kept as it is. `json` must already be valid JSON.
pub fn compact(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let mut in_string = false;
    let mut escaped = false; // the previous character, inside a string, was a backslash
    for c in json.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
        } else if c == '"' {
            in_string = true;
        } else if matches!(c, ' ' | '\t' | '\n' | '\r') {
            continue;
        }
        match c {
            '<' | '>' | '&' | '\u{2028}' | '\u{2029}' => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out
}

/// A float as Go's `json.Marshal` writes a `float64`: the shortest text that
/// reads back as the same number, in plain decimals (`1`, not `1.0`), except
/// below 1e-6 or from 1e21 up, where it uses an exponent (`1e-7`, `1e+21`).
pub fn float(f: f64) -> String {
    let abs = f.abs();
    if abs == 0.0 || (1e-6..1e21).contains(&abs) {
        // Rust's `Display` for floats is the shortest round-trip text and
        // never uses an exponent, as Go's 'f' format with precision -1.
        return format!("{f}");
    }
    // `{:e}` writes `1e-7` and `1e21`; Go writes `1e-7` and `1e+21`.
    let e = format!("{f:e}");
    match e.split_once('e') {
        Some((mantissa, exp)) if !exp.starts_with('-') => format!("{mantissa}e+{exp}"),
        _ => e,
    }
}

/// JSON text from serde_json with each float rewritten as Go writes it.
/// serde_json always writes a float with a `.` or an exponent, so a number
/// without either is an integer and is kept as it is.
pub fn floats(json: &str) -> String {
    let mut out = String::with_capacity(json.len());
    let mut in_string = false;
    let mut escaped = false;
    let mut number = String::new();
    let flush = |number: &mut String, out: &mut String| {
        if number.contains(['.', 'e', 'E']) {
            let f: f64 = number.parse().expect("serde_json writes valid numbers");
            out.push_str(&float(f));
        } else {
            out.push_str(number);
        }
        number.clear();
    };
    for c in json.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            out.push(c);
        } else if c.is_ascii_digit()
            || c == '-'
            // Inside a number, also its fraction and exponent. Alone, an
            // `e` belongs to `true` or `false`.
            || (!number.is_empty() && matches!(c, '+' | '.' | 'e' | 'E'))
        {
            number.push(c);
        } else {
            if !number.is_empty() {
                flush(&mut number, &mut out);
            }
            in_string = c == '"';
            out.push(c);
        }
    }
    if !number.is_empty() {
        flush(&mut number, &mut out);
    }
    out
}

/// A value as JSON text, the way Go's `json.Marshal` writes a map: compact,
/// keys in sorted order (serde_json's maps are sorted), HTML characters
/// escaped.
pub fn value(v: &serde_json::Value) -> String {
    compact(&v.to_string())
}

/// A time as Go's `time.RFC3339Nano` writes it in UTC: the fraction of a
/// second with its trailing zeros removed, and no fraction at all when it
/// is zero. `2026-10-04T09:00:03.120000Z` becomes `2026-10-04T09:00:03.12Z`.
pub fn time(t: &DateTime<Utc>) -> String {
    let base = t.format("%Y-%m-%dT%H:%M:%S").to_string();
    let nanos = t.timestamp_subsec_nanos();
    if nanos == 0 {
        return format!("{base}Z");
    }
    let fraction = format!("{nanos:09}");
    format!("{base}.{}Z", fraction.trim_end_matches('0'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_are_escaped_as_go_escapes_them() {
        assert_eq!(string("a<b>&c"), r#""a\u003cb\u003e\u0026c""#);
        assert_eq!(
            string("q\"\\\n\t\u{8}\u{c}\u{1}"),
            r#""q\"\\\n\t\b\f\u0001""#
        );
        assert_eq!(string("\u{2028}\u{2029}é🦀"), "\"\\u2028\\u2029é🦀\"");
    }

    #[test]
    fn json_is_compacted_as_go_compacts_it() {
        assert_eq!(
            compact(r#"{ "a" : [1, 2 ,3], "b": "x y" }"#),
            r#"{"a":[1,2,3],"b":"x y"}"#
        );
        assert_eq!(
            compact(r#"{"s":"<\"&\u0001>"}"#),
            r#"{"s":"\u003c\"\u0026\u0001\u003e"}"#
        );
        assert_eq!(compact("{\"s\":\"\u{2028}\"}"), r#"{"s":"\u2028"}"#);
    }

    #[test]
    fn floats_are_written_as_go_writes_them() {
        for (f, want) in [
            (1.0, "1"),
            (0.0, "0"),
            (-2.5, "-2.5"),
            (0.05, "0.05"),
            (0.000001, "0.000001"),
            (1e-7, "1e-7"),
            (1.5e-10, "1.5e-10"),
            (1e21, "1e+21"),
            (123456789.0, "123456789"),
        ] {
            assert_eq!(float(f), want, "{f}");
        }
        assert_eq!(
            floats(r#"{"a":1.0,"b":"1.0 e5","c":[2,-0.5,1e-7],"d":true}"#),
            r#"{"a":1,"b":"1.0 e5","c":[2,-0.5,1e-7],"d":true}"#
        );
    }

    #[test]
    fn times_trim_trailing_zeros() {
        let t = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        assert_eq!(time(&t("2026-10-04T09:00:00Z")), "2026-10-04T09:00:00Z");
        assert_eq!(
            time(&t("2026-10-04T09:00:03.120000Z")),
            "2026-10-04T09:00:03.12Z"
        );
        assert_eq!(
            time(&t("2026-10-04T23:59:59.000001Z")),
            "2026-10-04T23:59:59.000001Z"
        );
    }
}
