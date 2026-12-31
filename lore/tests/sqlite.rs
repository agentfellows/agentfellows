//! The first version's promises (RFC 0001), on SQLite.

mod common;

use agent_lore::{Kind, Lore, Scope, SqliteStore, Trust, Write};

use common::behaviour;

fn lore() -> Lore<SqliteStore> {
    Lore::new(SqliteStore::in_memory().unwrap())
}

#[tokio::test]
async fn keeps_when_a_record_was_written() {
    behaviour::keeps_when_a_record_was_written(&lore()).await;
}

#[tokio::test]
async fn remembers_and_gets() {
    behaviour::remembers_and_gets(&lore()).await;
}

#[tokio::test]
async fn duplicates_are_found() {
    behaviour::duplicates_are_found(&lore()).await;
}

#[tokio::test]
async fn refuses_bad_input() {
    behaviour::refuses_bad_input(&lore()).await;
}

#[tokio::test]
async fn recalls_by_search() {
    behaviour::recalls_by_search(&lore()).await;
}

#[tokio::test]
async fn scopes_are_isolated() {
    behaviour::scopes_are_isolated(&lore()).await;
}

#[tokio::test]
async fn replaces_older_records() {
    behaviour::replaces_older_records(&lore()).await;
}

#[tokio::test]
async fn revisions_keep_versions() {
    behaviour::revisions_keep_versions(&lore()).await;
}

#[tokio::test]
async fn forgetting_a_scope_leaves_no_text_in_it() {
    behaviour::forgetting_a_scope_leaves_no_text_in_it(&lore()).await;
}

#[tokio::test]
async fn forgetting_removes_text() {
    behaviour::forgetting_removes_text(&lore()).await;
}

#[tokio::test]
async fn lists_filter_and_page() {
    behaviour::lists_filter_and_page(&lore()).await;
}

#[tokio::test]
async fn packs_thread_then_relevant() {
    behaviour::packs_thread_then_relevant(&lore()).await;
}

#[tokio::test]
async fn packs_keep_to_budget() {
    behaviour::packs_keep_to_budget(&lore()).await;
}

#[tokio::test]
async fn pack_logs_survive_changes() {
    behaviour::pack_logs_survive_changes(&lore()).await;
}

#[tokio::test]
async fn packs_respect_scopes() {
    behaviour::packs_respect_scopes(&lore()).await;
}

#[tokio::test]
async fn tidies_a_scope() {
    behaviour::tidies_a_scope(&lore()).await;
}

#[tokio::test]
async fn relabels_a_record() {
    behaviour::relabels_a_record(&lore()).await;
}

#[tokio::test]
async fn find_counts_nothing() {
    behaviour::find_counts_nothing(&lore()).await;
}

#[tokio::test]
async fn promotes_into_a_wider_scope() {
    behaviour::promotes_into_a_wider_scope(&lore()).await;
}

#[tokio::test]
async fn finds_similar_records() {
    behaviour::finds_similar_records(&lore()).await;
}

/// A file keeps its records when it is opened again, and the schema is not
/// applied twice.
#[tokio::test]
async fn a_file_keeps_its_records() {
    let dir = std::env::temp_dir().join(format!("agent-lore-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("memory.db");
    let _ = std::fs::remove_file(&path);
    let me = Scope::new("agent:researcher").unwrap();
    let id = {
        let lore = Lore::new(SqliteStore::open(&path).unwrap());
        let write = Write {
            trust: Trust::Trusted,
            ..Write::new(Kind::Fact, "The warehouse closes at six.")
        };
        lore.remember(&me, write).await.unwrap().record.id
    };
    let lore = Lore::new(SqliteStore::open(&path).unwrap());
    let found = lore.recall(&[me], "warehouse", 5).await.unwrap();
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), vec![id]);
    std::fs::remove_dir_all(&dir).unwrap();
}
