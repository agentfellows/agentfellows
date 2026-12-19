//! Finding a service's API description by its domain in the APIs.guru
//! directory (control-plane RFC 0070, section 1). APIs.guru lists each
//! provider's APIs at `{base}/{domain}.json`: one entry per API, keyed
//! `domain` or `domain:service`, each with its OpenAPI version and the
//! address of its description as JSON.
//!
//! The lookup is code that reads the listing; no model is involved. A
//! description is fetched only from the directory's own address, so a
//! listing cannot send a caller anywhere else.

use serde_json::Value;

/// The endings of a description's file, never a domain's.
const FILE_ENDINGS: &[&str] = &["json", "yaml", "yml", "toml"];

/// APIs.guru's directory, version 2.
pub const APIS_GURU: &str = "https://api.apis.guru/v2";

/// A directory of API descriptions, at `base`.
#[derive(Clone, Debug)]
pub struct Directory {
    base: String,
}

/// One API a domain lists.
#[derive(Clone, Debug, PartialEq)]
pub struct Api {
    /// Its key in the directory, such as `stripe.com` or
    /// `googleapis.com:drive`.
    pub key: String,
    pub title: String,
    /// Its OpenAPI version, such as `3.0.0`, or `2.0` for Swagger.
    pub openapi: String,
    /// Where its description is, as JSON.
    pub url: String,
}

impl Api {
    /// The part of its key after the domain, `drive` in
    /// `googleapis.com:drive`, or the whole key when it has none.
    pub fn service(&self) -> &str {
        self.key
            .split_once(':')
            .map_or(self.key.as_str(), |(_, s)| s)
    }
}

impl Directory {
    /// APIs.guru's own directory.
    pub fn apis_guru() -> Directory {
        Directory::at(APIS_GURU)
    }

    /// A directory at `base`, such as a mirror, or a test's on this
    /// machine.
    pub fn at(base: &str) -> Directory {
        Directory {
            base: base.trim_end_matches('/').to_string(),
        }
    }

    /// The API `domain` lists, or the one of several that `api` names by
    /// its service or its whole key. A domain with several and no `api`
    /// is refused with their names.
    pub async fn find(&self, domain: &str, api: Option<&str>) -> Result<Api, String> {
        let domain = domain.trim().to_ascii_lowercase();
        if !is_domain(&domain) {
            return Err(format!("{domain} is not a domain, such as stripe.com"));
        }
        let url = format!("{}/{domain}.json", self.base);
        let reply = crate::draft::client(crate::draft::FETCH_TIMEOUT)?
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("{url}: {e}"))?;
        if reply.status() == reqwest::StatusCode::NOT_FOUND {
            return Err(format!("APIs.guru lists no API for {domain}"));
        }
        if !reply.status().is_success() {
            return Err(format!("{url}: {}", reply.status()));
        }
        let listing = crate::draft::json_of(&url, reply).await?;
        choose(&domain, &listed(&listing), api)
    }

    /// The description of `api`, fetched from the directory's own address
    /// only.
    pub async fn description(&self, api: &Api) -> Result<Value, String> {
        if !api.url.starts_with(&format!("{}/", self.base)) {
            return Err(format!(
                "{}'s description is at {}, outside the directory: it is not fetched",
                api.key, api.url
            ));
        }
        if !api.openapi.starts_with('3') {
            return Err(format!(
                "{} is described in Swagger {} only; drafting reads OpenAPI 3",
                api.key, api.openapi
            ));
        }
        crate::draft::fetch_json(&api.url).await
    }
}

/// Whether `text` reads as a domain: two or more labels of letters,
/// digits and hyphens, such as `stripe.com`. A path or an address is not
/// one, nor a name ending as a description's file does, such as
/// `desk.json`, which is a file not found.
pub fn is_domain(text: &str) -> bool {
    let labels: Vec<&str> = text.split('.').collect();
    labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && labels.last().is_some_and(|tld| {
            tld.bytes().all(|b| b.is_ascii_alphabetic())
                && !FILE_ENDINGS.contains(&tld.to_ascii_lowercase().as_str())
        })
}

/// The APIs a provider's listing holds, by key.
pub fn listed(listing: &Value) -> Vec<Api> {
    let Some(apis) = listing.get("apis").and_then(Value::as_object) else {
        return Vec::new();
    };
    let mut out: Vec<Api> = apis
        .iter()
        .filter_map(|(key, entry)| {
            let text = |v: Option<&Value>| v.and_then(Value::as_str).map(String::from);
            Some(Api {
                key: key.clone(),
                title: text(entry.pointer("/info/title")).unwrap_or_else(|| key.clone()),
                openapi: text(entry.get("openapiVer")).unwrap_or_default(),
                url: text(entry.get("swaggerUrl"))?,
            })
        })
        .collect();
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

/// The one API of `apis` to draft: the only one, or the one `wanted`
/// names by its service or its whole key.
pub fn choose(domain: &str, apis: &[Api], wanted: Option<&str>) -> Result<Api, String> {
    match (apis, wanted) {
        ([], _) => Err(format!("APIs.guru lists no API for {domain}")),
        ([one], None) => Ok(one.clone()),
        (_, Some(w)) => apis
            .iter()
            .find(|a| a.key == w || a.service() == w)
            .cloned()
            .ok_or_else(|| {
                format!(
                    "{domain} lists no API {w}; it lists {}",
                    names(apis).join(", ")
                )
            }),
        (_, None) => Err(format!(
            "{domain} lists {} APIs; name one with --api: {}",
            apis.len(),
            names(apis).join(", ")
        )),
    }
}

/// Each API's name as `--api` takes it.
fn names(apis: &[Api]) -> Vec<&str> {
    apis.iter().map(Api::service).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_domain_is_told_from_a_file_or_an_address() {
        for yes in ["stripe.com", "api.example.co.uk", "my-desk.io"] {
            assert!(is_domain(yes), "{yes}");
        }
        for no in [
            "desk.json",
            "./desk.json",
            "https://stripe.com",
            "stripe",
            "a..b",
            "-a.com",
            "a.c0m",
            "/tmp/x.com",
        ] {
            assert!(!is_domain(no), "{no}");
        }
    }

    #[test]
    fn one_api_is_chosen_and_several_are_named() {
        let listing = json!({ "apis": {
            "googleapis.com:drive": { "info": { "title": "Drive API" }, "openapiVer": "3.0.0",
                "swaggerUrl": "https://api.apis.guru/v2/specs/googleapis.com/drive/v3/openapi.json" },
            "googleapis.com:gmail": { "info": { "title": "Gmail API" }, "openapiVer": "3.0.0",
                "swaggerUrl": "https://api.apis.guru/v2/specs/googleapis.com/gmail/v1/openapi.json" },
            "googleapis.com:nourl": { "openapiVer": "3.0.0" }
        }});
        let apis = listed(&listing);
        assert_eq!(apis.len(), 2, "an entry without a description is left out");
        let refused = choose("googleapis.com", &apis, None).unwrap_err();
        assert!(refused.contains("--api: drive, gmail"), "{refused}");
        assert_eq!(
            choose("googleapis.com", &apis, Some("gmail"))
                .unwrap()
                .title,
            "Gmail API"
        );
        assert_eq!(
            choose("googleapis.com", &apis, Some("googleapis.com:drive"))
                .unwrap()
                .service(),
            "drive"
        );
        assert!(choose("googleapis.com", &apis, Some("maps")).is_err());
        assert!(choose("x.com", &[], None).unwrap_err().contains("no API"));
    }
}
