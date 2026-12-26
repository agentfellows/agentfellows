//! The few things JavaScript does that Rust does not, written out so the
//! port agrees with agent-canvas's kit to the character. The cases in
//! `canvas/results-v2/conformance.json` hold the two to the same results.

use serde_json::Value;

/// What `String.prototype.trim` and the regex `\s` call white space. It is
/// Rust's `char::is_whitespace` with two differences: JavaScript counts the
/// byte order mark (U+FEFF) and leaves out U+0085.
pub fn is_space(c: char) -> bool {
    c == '\u{FEFF}' || (c.is_whitespace() && c != '\u{85}')
}

/// `text.trim()` as JavaScript does it.
pub fn trim(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// A number written as JavaScript's `String(number)` does: no exponent
/// unless the number is below 1e-6 or from 1e21 up, and `0` for minus zero.
pub fn number_to_string(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-Infinity" } else { "Infinity" }.to_string();
    }
    if x == 0.0 {
        return "0".to_string();
    }
    let (digits, point) = shortest_digits(x.abs());
    let k = digits.len() as i32;
    let n = point;
    let body = if k <= n && n <= 21 {
        format!("{digits}{}", "0".repeat((n - k) as usize))
    } else if 0 < n && n <= 21 {
        format!("{}.{}", &digits[..n as usize], &digits[n as usize..])
    } else if -6 < n && n <= 0 {
        format!("0.{}{digits}", "0".repeat((-n) as usize))
    } else {
        let e = n - 1;
        let sign = if e < 0 { '-' } else { '+' };
        let mantissa = if k == 1 {
            digits.clone()
        } else {
            format!("{}.{}", &digits[..1], &digits[1..])
        };
        format!("{mantissa}e{sign}{}", e.abs())
    };
    if x < 0.0 { format!("-{body}") } else { body }
}

/// The shortest decimal digits that read back as `x` (positive, finite),
/// and where the decimal point goes: `12.5` is `("125", 2)`, `0.05` is
/// `("5", -1)`. Rust's `{:e}` gives the same shortest digits JavaScript does.
fn shortest_digits(x: f64) -> (String, i32) {
    let text = format!("{x:e}"); // such as "1.25e1"
    let (mantissa, exponent) = text.split_once('e').unwrap_or((&text, "0"));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let exponent: i32 = exponent.parse().unwrap_or(0);
    (digits, exponent + 1)
}

/// `String(value)` for a JSON value, as the text form uses it. `null` is
/// handled by the callers that treat it as no text.
pub fn to_js_string(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => number_to_string(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => s.clone(),
        // An array's string form is its items joined by commas, with null as nothing.
        Value::Array(items) => items
            .iter()
            .map(|item| {
                if item.is_null() {
                    String::new()
                } else {
                    to_js_string(item)
                }
            })
            .collect::<Vec<_>>()
            .join(","),
        Value::Object(_) => "[object Object]".to_string(),
    }
}

/// The renderer's `str()`: no text for a missing value, otherwise
/// `String(value)`.
pub fn text_of(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => to_js_string(other),
    }
}

/// `Number(value)`: what the chart and progress blocks do with a value that
/// should be a number. Anything unreadable is NaN.
pub fn to_number(value: &Value) -> f64 {
    match value {
        Value::Null => 0.0,
        Value::Bool(b) => f64::from(u8::from(*b)),
        Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        Value::String(s) => {
            let s = trim(s);
            let plain = s.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c));
            if s.is_empty() {
                0.0
            } else if plain {
                s.parse().unwrap_or(f64::NAN)
            } else {
                f64::NAN
            }
        }
        Value::Array(_) | Value::Object(_) => f64::NAN,
    }
}

/// JavaScript's truthiness of a JSON value.
pub fn truthy(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|x| x != 0.0 && !x.is_nan()),
        Value::String(s) => !s.is_empty(),
        Value::Array(_) | Value::Object(_) => true,
    }
}

/// `Intl.NumberFormat("en", { maximumFractionDigits: 2 }).format(x)`: groups
/// of three digits with commas, at most two decimals, rounded half away from
/// zero on the number's shortest decimal form (so 1.005 is `1.01`).
pub fn format_number(x: f64) -> String {
    if !x.is_finite() {
        return number_to_string(x);
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    if x == 0.0 {
        return format!("{sign}0");
    }
    let (digits, point) = shortest_digits(x.abs());
    // Split the digits at the decimal point into a whole part and a fraction.
    let k = digits.len() as i32;
    let (mut whole, mut fraction) = if point <= 0 {
        (
            "0".to_string(),
            format!("{}{digits}", "0".repeat((-point) as usize)),
        )
    } else if point >= k {
        (
            format!("{digits}{}", "0".repeat((point - k) as usize)),
            String::new(),
        )
    } else {
        (
            digits[..point as usize].to_string(),
            digits[point as usize..].to_string(),
        )
    };
    if fraction.len() > 2 {
        let round_up = fraction.as_bytes()[2] >= b'5';
        fraction.truncate(2);
        if round_up {
            let kept = increment(&format!("{whole}{fraction}"));
            let cut = kept.len() - 2;
            whole = kept[..cut].to_string();
            fraction = kept[cut..].to_string();
        }
    }
    let fraction = fraction.trim_end_matches('0');
    let mut grouped = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(c);
    }
    let dot = if fraction.is_empty() { "" } else { "." };
    format!("{sign}{grouped}{dot}{fraction}")
}

/// Adds one to a number written as decimal digits, such as `"1299"`.
fn increment(digits: &str) -> String {
    let mut out: Vec<u8> = digits.bytes().collect();
    for byte in out.iter_mut().rev() {
        if *byte == b'9' {
            *byte = b'0';
        } else {
            *byte += 1;
            return String::from_utf8(out).unwrap_or_default();
        }
    }
    // Every digit was a nine: the number grows a digit.
    out.insert(0, b'1');
    String::from_utf8(out).unwrap_or_default()
}
