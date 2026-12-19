//! Reading the few answers S3 gives as XML: a list of a folder and an
//! error. Each is flat, with named elements that hold text or other
//! named elements, so finding an element by its tag is enough. Keys are
//! asked for URL-encoded (`encoding-type=url`), so they hold no XML.

/// The text inside each `<tag>…</tag>` of `xml`, in order. Elements of
/// the same tag are never nested in these answers.
pub fn all<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let inner = &rest[start + open.len()..];
        let Some(end) = inner.find(&close) else {
            break;
        };
        out.push(&inner[..end]);
        rest = &inner[end + close.len()..];
    }
    out
}

/// The text inside the first `<tag>…</tag>`, with XML's escapes undone.
pub fn first(xml: &str, tag: &str) -> Option<String> {
    all(xml, tag).first().map(|t| unescape(t))
}

/// `text` with `&lt;`, `&gt;`, `&amp;`, `&quot;`, `&apos;` and numbered
/// characters written out.
pub fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let after = &rest[at..];
        let Some(end) = after.find(';') else {
            out.push_str(after);
            return out;
        };
        let name = &after[1..end];
        let ch = match name {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => name
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| name.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => {
                out.push(c);
                rest = &after[end + 1..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A key S3 sent URL-encoded: `%XX` as bytes and `+` as a space, as S3
/// writes them.
pub fn url_decoded(text: &str) -> Result<String, String> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = text
                    .get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok())
                    .ok_or_else(|| format!("{text} is not URL-encoded"))?;
                out.push(hex);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).map_err(|_| format!("{text} is not UTF-8"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_is_read() {
        let xml = r#"<?xml version="1.0" encoding="UTF-8"?>
<ListBucketResult xmlns="http://s3.amazonaws.com/doc/2006-03-01/"><IsTruncated>true</IsTruncated>
<Contents><Key>team/a+b.md</Key><LastModified>2026-12-19T10:00:00.000Z</LastModified><Size>12</Size></Contents>
<Contents><Key>team/c%2Bd.md</Key><Size>0</Size></Contents>
<CommonPrefixes><Prefix>team/drafts/</Prefix></CommonPrefixes>
<NextContinuationToken>1x&amp;y=</NextContinuationToken></ListBucketResult>"#;
        let contents = all(xml, "Contents");
        assert_eq!(contents.len(), 2);
        let keys: Vec<String> = contents
            .iter()
            .map(|c| url_decoded(&first(c, "Key").unwrap()).unwrap())
            .collect();
        assert_eq!(keys, ["team/a b.md", "team/c+d.md"]);
        assert_eq!(first(contents[0], "Size").as_deref(), Some("12"));
        assert_eq!(all(xml, "Prefix"), ["team/drafts/"]);
        assert_eq!(first(xml, "IsTruncated").as_deref(), Some("true"));
        assert_eq!(
            first(xml, "NextContinuationToken").as_deref(),
            Some("1x&y=")
        );
        assert_eq!(first(xml, "Missing"), None);
    }

    #[test]
    fn escapes_are_undone() {
        assert_eq!(
            unescape("a &lt;b&gt; &#65;&#x42; &bogus; &"),
            "a <b> AB &bogus; &"
        );
        assert!(url_decoded("%zz").is_err());
        assert!(url_decoded("%ff").is_err());
    }
}
