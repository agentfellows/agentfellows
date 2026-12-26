//! The vendored agent-canvas catalog (RFC 0074) is data copied by
//! `scripts/vendor-agent-canvas.sh`. These tests fail when a file was edited
//! by hand or the copy is not the catalog version the server serves.

use sha2::{Digest, Sha256};
use std::path::PathBuf;

const CATALOG_ID: &str = "https://agentfellows.dev/canvas/catalogs/results/v2/catalog.json";

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("canvas/results-v2")
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn every_file_matches_its_checksum() {
    let sums = std::fs::read_to_string(dir().join("SHA256SUMS")).unwrap();
    let lines: Vec<&str> = sums.lines().collect();
    assert_eq!(lines.len(), 5, "SHA256SUMS lists the five vendored files");
    for line in lines {
        // `sha256sum` writes "<hash>  <name>" with two spaces.
        let (want, name) = line.split_once("  ").expect("a hash and a file name");
        let bytes = std::fs::read(dir().join(name)).unwrap();
        assert_eq!(
            sha256_hex(&bytes),
            want,
            "{name} differs from SHA256SUMS: do not edit it here, run scripts/vendor-agent-canvas.sh"
        );
    }
}

#[test]
fn the_catalog_is_version_two() {
    let read = |name: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(dir().join(name)).unwrap()).unwrap()
    };
    assert_eq!(read("results.json")["$id"], CATALOG_ID);
    assert_eq!(read("conformance.json")["catalogId"], CATALOG_ID);
}

#[test]
fn source_names_the_commit() {
    let source = std::fs::read_to_string(dir().join("SOURCE")).unwrap();
    let commit = source
        .lines()
        .find_map(|line| line.strip_prefix("commit: "))
        .expect("SOURCE has a commit line");
    assert_eq!(commit.len(), 40);
}

/// The renderer the console draws canvases with, copied by the same script
/// into `console/canvas`, at the same commit.
#[test]
fn the_console_renderer_matches_its_checksums() {
    let view = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../console/canvas");
    let sums = std::fs::read_to_string(view.join("SHA256SUMS")).unwrap();
    assert!(sums.lines().count() > 20, "SHA256SUMS lists the renderer");
    for line in sums.lines() {
        let (want, name) = line.split_once("  ").expect("a hash and a file name");
        let bytes = std::fs::read(view.join(name)).unwrap();
        assert_eq!(
            sha256_hex(&bytes),
            want,
            "console/canvas/{name} differs from SHA256SUMS: do not edit it here, run scripts/vendor-agent-canvas.sh"
        );
    }
    let commit = |dir: &PathBuf| {
        std::fs::read_to_string(dir.join("SOURCE"))
            .unwrap()
            .lines()
            .find_map(|l| l.strip_prefix("commit: ").map(str::to_string))
            .unwrap()
    };
    assert_eq!(
        commit(&view),
        commit(&dir()),
        "both copies come from one commit"
    );
}
