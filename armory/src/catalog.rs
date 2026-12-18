//! The built-in catalogue: the provider and connector files in `catalog/`,
//! compiled in, read once, each checked and its recordings run by this
//! crate's tests.

use std::sync::OnceLock;

use crate::manifest::{Manifest, Provider};

/// A connector with the provider it signs in with.
#[derive(Clone, Debug)]
pub struct Entry {
    pub provider: Provider,
    pub manifest: Manifest,
}

/// The files, as (provider, connector).
const FILES: &[(&str, &str)] = &[
    (
        include_str!("../catalog/providers/web.toml"),
        include_str!("../catalog/connectors/web.toml"),
    ),
    (
        include_str!("../catalog/providers/bluesky.toml"),
        include_str!("../catalog/connectors/bluesky.toml"),
    ),
    (
        include_str!("../catalog/providers/github.toml"),
        include_str!("../catalog/connectors/github.toml"),
    ),
    (
        include_str!("../catalog/providers/google.toml"),
        include_str!("../catalog/connectors/google_drive.toml"),
    ),
    (
        include_str!("../catalog/providers/google.toml"),
        include_str!("../catalog/connectors/gmail.toml"),
    ),
    (
        include_str!("../catalog/providers/google.toml"),
        include_str!("../catalog/connectors/gmail_inbox.toml"),
    ),
    (
        include_str!("../catalog/providers/google.toml"),
        include_str!("../catalog/connectors/google_sheets.toml"),
    ),
    (
        include_str!("../catalog/providers/elevenlabs.toml"),
        include_str!("../catalog/connectors/elevenlabs.toml"),
    ),
    (
        include_str!("../catalog/providers/fal.toml"),
        include_str!("../catalog/connectors/fal.toml"),
    ),
    (
        include_str!("../catalog/providers/linear.toml"),
        include_str!("../catalog/connectors/linear.toml"),
    ),
    (
        include_str!("../catalog/providers/notion.toml"),
        include_str!("../catalog/connectors/notion.toml"),
    ),
    (
        include_str!("../catalog/providers/slack.toml"),
        include_str!("../catalog/connectors/slack.toml"),
    ),
    (
        include_str!("../catalog/providers/asana.toml"),
        include_str!("../catalog/connectors/asana.toml"),
    ),
    (
        include_str!("../catalog/providers/hubspot.toml"),
        include_str!("../catalog/connectors/hubspot.toml"),
    ),
    (
        include_str!("../catalog/providers/intercom.toml"),
        include_str!("../catalog/connectors/intercom.toml"),
    ),
    (
        include_str!("../catalog/providers/sentry.toml"),
        include_str!("../catalog/connectors/sentry.toml"),
    ),
    (
        include_str!("../catalog/providers/sendgrid.toml"),
        include_str!("../catalog/connectors/sendgrid.toml"),
    ),
];

/// Every built-in connector.
pub fn all() -> &'static [Entry] {
    static CATALOG: OnceLock<Vec<Entry>> = OnceLock::new();
    CATALOG.get_or_init(|| {
        FILES
            .iter()
            .map(|(p, c)| Entry {
                // The files are this crate's own, checked by its tests.
                provider: Provider::parse(p).expect("a built-in provider"),
                manifest: Manifest::parse(c).expect("a built-in connector"),
            })
            .collect()
    })
}

/// The built-in connector named `name`.
pub fn find(name: &str) -> Option<&'static Entry> {
    all().iter().find(|e| e.manifest.connector.name == name)
}

/// Every provider a person signs in to with OAuth 2, once each, in the
/// catalogue's order: each needs an app registered with the service.
pub fn signing_in() -> Vec<&'static Provider> {
    let mut out: Vec<&'static Provider> = Vec::new();
    for e in all() {
        if matches!(e.provider.sign_in, crate::manifest::SignIn::OAuth2(_))
            && !out.iter().any(|p| p.name == e.provider.name)
        {
            out.push(&e.provider);
        }
    }
    out
}

/// The provider named `name`.
pub fn provider(name: &str) -> Option<&'static Provider> {
    all().iter().map(|e| &e.provider).find(|p| p.name == name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recording;

    #[tokio::test]
    async fn every_built_in_connector_checks_and_passes_its_recordings() {
        assert!(!all().is_empty());
        for e in all() {
            let problems = e.manifest.check(&e.provider);
            assert!(
                problems.is_empty(),
                "{}: {problems:?}",
                e.manifest.connector.name
            );
            // A native connector is tested by its program's own tests.
            assert!(
                e.manifest.connector.kind == crate::manifest::Kind::Native
                    || !e.manifest.tests.is_empty(),
                "{} has no recordings",
                e.manifest.connector.name
            );
            let failures = recording::run(&e.manifest, &e.provider).await;
            assert!(failures.is_empty(), "{failures:#?}");
        }
    }
}
