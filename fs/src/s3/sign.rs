//! Signing a request as S3 asks: AWS Signature Version 4. The request's
//! method, path, query, chosen headers and a digest of its body are
//! written out in a fixed form, and an HMAC-SHA256 key derived from the
//! secret, the day and the region signs that. The secret itself is never
//! sent. Cryptography comes from the `hmac` and `sha2` crates; only the
//! form the standard asks for is written here.

use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};

/// Who signs, and where the bucket is.
pub struct Key<'a> {
    pub id: &'a str,
    pub secret: &'a str,
    pub region: &'a str,
}

/// What is signed: lower-case header names with their values, which must
/// include `host`, `x-amz-date` and `x-amz-content-sha256`.
pub struct Request<'a> {
    pub method: &'a str,
    /// The path as sent, already encoded with [`encode`].
    pub path: &'a str,
    /// The query's names and values, not yet encoded.
    pub query: &'a [(String, String)],
    pub headers: &'a [(String, String)],
    /// The body's SHA-256 in lower-case hex.
    pub payload: &'a str,
    /// The time, as `20130524T000000Z`.
    pub amz_date: &'a str,
}

/// The `Authorization` header's value for `request`.
pub fn authorization(key: &Key, request: &Request) -> String {
    let mut headers: Vec<(String, String)> = request
        .headers
        .iter()
        .map(|(n, v)| (n.to_lowercase(), v.trim().to_string()))
        .collect();
    headers.sort();
    let signed: Vec<&str> = headers.iter().map(|(n, _)| n.as_str()).collect();
    let signed = signed.join(";");
    let canonical_headers: String = headers.iter().map(|(n, v)| format!("{n}:{v}\n")).collect();
    let canonical = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        request.method,
        request.path,
        query_string(request.query),
        canonical_headers,
        signed,
        request.payload
    );

    let day = &request.amz_date[..8];
    let scope = format!("{day}/{}/s3/aws4_request", key.region);
    let to_sign = format!(
        "AWS4-HMAC-SHA256\n{}\n{scope}\n{}",
        request.amz_date,
        hex_sha256(canonical.as_bytes())
    );
    // The signing key is derived step by step, so a key for one day and
    // region signs nothing else.
    let k = hmac(format!("AWS4{}", key.secret).as_bytes(), day.as_bytes());
    let k = hmac(&k, key.region.as_bytes());
    let k = hmac(&k, b"s3");
    let k = hmac(&k, b"aws4_request");
    let signature = hex(&hmac(&k, to_sign.as_bytes()));
    format!(
        "AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={signed}, Signature={signature}",
        key.id
    )
}

/// The query as signed and as sent: each name and value encoded, sorted.
pub fn query_string(query: &[(String, String)]) -> String {
    let mut pairs: Vec<(String, String)> = query
        .iter()
        .map(|(n, v)| (encode(n, false), encode(v, false)))
        .collect();
    pairs.sort();
    let pairs: Vec<String> = pairs.into_iter().map(|(n, v)| format!("{n}={v}")).collect();
    pairs.join("&")
}

/// `text` with every byte but `A-Z a-z 0-9 - _ . ~` written as `%XX`,
/// and `/` kept when `keep_slash`, as the standard asks.
pub fn encode(text: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(text.len());
    for b in text.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b'/' if keep_slash => out.push('/'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn hex_sha256(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn hmac(key: &[u8], data: &[u8]) -> Vec<u8> {
    // Any length of key is accepted by HMAC, so this cannot fail.
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC takes any key");
    mac.update(data);
    mac.finalize().into_bytes().to_vec()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The signature of a request, at 2013-05-24T00:00:00Z, with the key
    /// AWS's documentation uses.
    fn signed(
        method: &str,
        path: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> String {
        let payload = hex_sha256(body);
        let mut h: Vec<(String, String)> = headers
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        h.push(("x-amz-content-sha256".into(), payload.clone()));
        h.push(("x-amz-date".into(), "20130524T000000Z".into()));
        let q: Vec<(String, String)> = query
            .iter()
            .map(|(n, v)| (n.to_string(), v.to_string()))
            .collect();
        let key = Key {
            id: "AKIAIOSFODNN7EXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region: "us-east-1",
        };
        let auth = authorization(
            &key,
            &Request {
                method,
                path,
                query: &q,
                headers: &h,
                payload: &payload,
                amz_date: "20130524T000000Z",
            },
        );
        auth.rsplit("Signature=").next().unwrap().to_string()
    }

    /// Each signature was made by botocore, AWS's own library; the first is
    /// also the one AWS's documentation gives for its example GET.
    #[test]
    fn requests_are_signed_as_aws_signs_them() {
        assert_eq!(
            signed(
                "GET",
                "/test.txt",
                &[],
                &[
                    ("host", "examplebucket.s3.amazonaws.com"),
                    ("range", "bytes=0-9")
                ],
                b""
            ),
            "f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
        );
        assert_eq!(
            signed(
                "GET",
                "/my-bucket/",
                &[("list-type", "2"), ("prefix", "a b/"), ("delimiter", "/")],
                &[("host", "127.0.0.1:9000")],
                b""
            ),
            "b5c8dfed62021d1a56246d3c4b1ff2fd46badefec807fb7adabd0985d47e9c4f"
        );
        assert_eq!(
            signed(
                "PUT",
                &format!("/my-bucket/{}", encode("drafts/a b.md", true)),
                &[],
                &[("host", "127.0.0.1:9000"), ("if-none-match", "*")],
                b"hello"
            ),
            "a5cf5247863bf6a01d65348e13ee96d2b718d87cd63b59ae84a378d03aca67ce"
        );
    }

    #[test]
    fn encoding_keeps_only_what_the_standard_allows() {
        assert_eq!(encode("drafts/a b+c.md", true), "drafts/a%20b%2Bc.md");
        assert_eq!(encode("drafts/a", false), "drafts%2Fa");
        assert_eq!(encode("é~", true), "%C3%A9~");
    }

    #[test]
    fn the_query_is_sorted_and_encoded() {
        let q = vec![
            ("prefix".to_string(), "a b/".to_string()),
            ("list-type".to_string(), "2".to_string()),
            ("delimiter".to_string(), "/".to_string()),
        ];
        assert_eq!(
            query_string(&q),
            "delimiter=%2F&list-type=2&prefix=a%20b%2F"
        );
    }
}
