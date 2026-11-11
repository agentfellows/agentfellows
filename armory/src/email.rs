//! A plain-text email as Gmail's API takes it: the whole RFC 5322 message,
//! base64url without padding.
//!
//! The input may come from anyone, so a header value holding a line break
//! is refused, never cleaned: a stray CR or LF there would let the input
//! add headers of its own, such as a hidden `Bcc`.

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::Value;

/// The message `input` describes, ready for `messages.send`'s `raw`.
/// `input` has `to` (an address or a list), `subject` and `text`, and may
/// have `cc` and `reply_to`.
pub fn raw(input: &Value) -> Result<String, String> {
    let object = input
        .as_object()
        .ok_or("email: the input is an object with to, subject and text")?;
    let text_of = |name: &str| match object.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.as_str())),
        Some(_) => Err(format!("email: {name} is text")),
    };
    let subject = text_of("subject")?.ok_or("email: subject is needed")?;
    let body = text_of("text")?.ok_or("email: text is needed")?;
    let to = addresses(object.get("to"), "to")?.ok_or("email: to is needed")?;

    let mut message = String::new();
    message.push_str(&format!("To: {to}\r\n"));
    if let Some(cc) = addresses(object.get("cc"), "cc")? {
        message.push_str(&format!("Cc: {cc}\r\n"));
    }
    if let Some(reply_to) = addresses(object.get("reply_to"), "reply_to")? {
        message.push_str(&format!("Reply-To: {reply_to}\r\n"));
    }
    message.push_str(&format!("Subject: {}\r\n", subject_line(subject)?));
    message.push_str("MIME-Version: 1.0\r\n");
    message.push_str("Content-Type: text/plain; charset=UTF-8\r\n");
    message.push_str("Content-Transfer-Encoding: base64\r\n\r\n");
    // Base64 lines are at most 76 characters, as mail requires.
    let encoded = STANDARD.encode(body.as_bytes());
    for line in encoded.as_bytes().chunks(76) {
        // Base64 is ASCII, so every chunk is valid text.
        message.push_str(&String::from_utf8_lossy(line));
        message.push_str("\r\n");
    }
    Ok(URL_SAFE_NO_PAD.encode(message.as_bytes()))
}

/// One address or a list of them, as one header value.
fn addresses(value: Option<&Value>, name: &str) -> Result<Option<String>, String> {
    let list: Vec<&str> = match value {
        None | Some(Value::Null) => return Ok(None),
        Some(Value::String(one)) => vec![one.as_str()],
        Some(Value::Array(many)) => many
            .iter()
            .map(|a| a.as_str().ok_or(format!("email: {name} is addresses")))
            .collect::<Result<_, _>>()?,
        Some(_) => return Err(format!("email: {name} is an address or a list of them")),
    };
    if list.is_empty() {
        return Ok(None);
    }
    for address in &list {
        header_safe(address, name)?;
        // A comma would turn one address into two, past any limit set on
        // how many may be given.
        if address.trim().is_empty() || address.contains(',') {
            return Err(format!(
                "email: {name} has {address:?}, which is not one address"
            ));
        }
    }
    Ok(Some(list.join(", ")))
}

/// The Subject header's value: as it is when ASCII, else UTF-8 in
/// base64 "encoded words" (RFC 2047), each at most 75 characters.
fn subject_line(subject: &str) -> Result<String, String> {
    header_safe(subject, "subject")?;
    if subject.is_ascii() {
        return Ok(subject.to_string());
    }
    // 45 bytes encode to 60 characters, and with `=?UTF-8?B?` and `?=`
    // an encoded word stays under 75. A word never splits a character.
    let mut words: Vec<String> = Vec::new();
    let mut chunk = String::new();
    for c in subject.chars() {
        if chunk.len() + c.len_utf8() > 45 {
            words.push(word(&chunk));
            chunk.clear();
        }
        chunk.push(c);
    }
    if !chunk.is_empty() {
        words.push(word(&chunk));
    }
    Ok(words.join("\r\n "))
}

fn word(text: &str) -> String {
    format!("=?UTF-8?B?{}?=", STANDARD.encode(text.as_bytes()))
}

/// Refuses what could end a header line.
fn header_safe(value: &str, name: &str) -> Result<(), String> {
    if value.contains(['\r', '\n', '\0']) {
        return Err(format!("email: {name} has a line break, which is refused"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn decoded(raw: &str) -> String {
        String::from_utf8(URL_SAFE_NO_PAD.decode(raw).unwrap()).unwrap()
    }

    #[test]
    fn a_message_has_its_headers_and_its_body_in_base64() {
        let raw = raw(
            &json!({ "to": ["a@example.com", "b@example.com"], "cc": "c@example.com",
            "reply_to": "r@example.com", "subject": "Weekly pickup", "text": "Hello,\nsee you." }),
        )
        .unwrap();
        assert!(!raw.contains(['=', '+', '/']), "base64url without padding");
        assert_eq!(
            decoded(&raw),
            "To: a@example.com, b@example.com\r\nCc: c@example.com\r\n\
             Reply-To: r@example.com\r\nSubject: Weekly pickup\r\nMIME-Version: 1.0\r\n\
             Content-Type: text/plain; charset=UTF-8\r\nContent-Transfer-Encoding: base64\r\n\r\n\
             SGVsbG8sCnNlZSB5b3Uu\r\n"
        );
    }

    #[test]
    fn a_subject_that_is_not_ascii_is_an_encoded_word() {
        let raw = raw(&json!({ "to": "a@example.com", "subject": "Café", "text": "x" })).unwrap();
        assert!(decoded(&raw).contains("Subject: =?UTF-8?B?Q2Fmw6k=?=\r\n"));
        let long = "é".repeat(100);
        let line = subject_line(&long).unwrap();
        for w in line.split("\r\n ") {
            assert!(w.len() <= 75, "{w}");
        }
        assert!(line.split("\r\n ").count() > 1);
    }

    #[test]
    fn a_line_break_in_a_header_is_refused() {
        for (field, value) in [
            ("subject", json!("Hi\r\nBcc: spy@example.com")),
            ("subject", json!("Hi\nBcc: spy@example.com")),
            ("to", json!("a@example.com\r\nBcc: spy@example.com")),
            ("to", json!(["a@example.com", "b@example.com\n"])),
            ("cc", json!("a@example.com\r")),
            ("reply_to", json!("a@example.com\nX: y")),
        ] {
            let mut input = json!({ "to": "a@example.com", "subject": "Hi", "text": "Body" });
            input[field] = value;
            let error = raw(&input).unwrap_err();
            assert!(error.contains("line break"), "{field}: {error}");
        }
        // The body may have as many lines as it likes: it is encoded.
        assert!(raw(&json!({ "to": "a@example.com", "subject": "Hi", "text": "a\r\nb" })).is_ok());
    }

    #[test]
    fn what_is_missing_or_the_wrong_shape_is_refused() {
        assert!(raw(&json!({ "subject": "Hi", "text": "x" })).is_err());
        assert!(raw(&json!({ "to": [], "subject": "Hi", "text": "x" })).is_err());
        assert!(
            raw(&json!({ "to": "a@example.com, b@example.com", "subject": "Hi", "text": "x" }))
                .is_err()
        );
        assert!(raw(&json!({ "to": "a@example.com", "subject": 3, "text": "x" })).is_err());
        assert!(raw(&json!("text")).is_err());
    }
}
