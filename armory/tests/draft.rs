//! Drafting connectors from API descriptions (control-plane RFC 0059 step
//! 1), on three descriptions of different shapes: a key in a header, a
//! bearer token, and OAuth 2.

use agent_armory::draft::{self, Draft, MAX_OPERATIONS, Options};
use agent_armory::manifest::{Level, Manifest, Provider, SignIn};
use agent_armory::recording;
use serde_json::{Value, json};

fn fixture(name: &str) -> Value {
    let path = format!(
        "{}/tests/fixtures/openapi/{name}.json",
        env!("CARGO_MANIFEST_DIR")
    );
    serde_json::from_str(&std::fs::read_to_string(path).expect("the fixture")).expect("JSON")
}

async fn drafted(name: &str, options: Options) -> (Draft, Manifest, Provider) {
    let d = draft::draft(&fixture(name), &options)
        .await
        .expect("a draft");
    let m = Manifest::parse(&d.connector_toml).expect("a connector file");
    let p = Provider::parse(&d.provider_toml).expect("a provider file");
    (d, m, p)
}

#[tokio::test]
async fn a_key_in_a_header() {
    let (d, m, p) = drafted("desk", Options::default()).await;
    assert_eq!(d.name, "desk_api");
    assert_eq!(
        p.sign_in,
        SignIn::ApiKey {
            header: "X-Desk-Key".into(),
            prefix: String::new()
        }
    );
    // Checked and its recordings passing, as any connector must.
    assert!(m.check(&p).is_empty(), "{:?}", m.check(&p));
    assert!(recording::run(&m, &p).await.is_empty());
    assert_eq!(m.connector.base, "https://api.desk.example/v1");
    assert_eq!(m.connector.hosts, ["api.desk.example"]);
    assert_eq!(
        m.connector.errors.message.as_deref(),
        Some("/error/message")
    );

    let levels: Vec<(&str, Level)> = m
        .actions
        .iter()
        .map(|a| (a.name.as_str(), a.level))
        .collect();
    assert_eq!(
        levels,
        [
            ("list_tickets", Level::Read),
            ("get_ticket", Level::Read),
            ("delete_ticket", Level::Destructive),
            ("send_reply", Level::Write),
        ]
    );
    // Its words say it sends: public, and so asked for first.
    assert!(m.action("send_reply").expect("send_reply").public);
    assert!(!m.action("delete_ticket").expect("delete_ticket").public);

    // A cursor the description shows is followed; the list is gathered.
    let list = m.action("list_tickets").expect("list_tickets");
    let paging = list.paging.as_ref().expect("paged");
    assert_eq!(
        (paging.cursor.as_str(), paging.more.as_str()),
        ("/next_cursor", "/has_more")
    );
    assert_eq!(
        list.request.as_ref().expect("a request").query["cursor"],
        "{{page.cursor}}"
    );
    assert_eq!(list.answer.items.as_deref(), Some("/data"));
    // Lists in an answer are cut; the first level kept.
    assert!(!list.answer.keep.contains(&"/tags".to_string()));
    assert!(list.answer.keep.contains(&"/subject".to_string()));
    // A header parameter is not an input: a connector sends no headers of
    // the caller's.
    assert!(list.input["properties"].get("x_request_id").is_none());

    // One ticket, whose tags are a list, is not a list of tags.
    let one = m.action("get_ticket").expect("get_ticket");
    assert_eq!(one.answer.items, None);
    assert!(one.answer.keep.contains(&"/subject".to_string()));

    // The path's parameter is an input, filled as one segment.
    let reply = m.action("send_reply").expect("send_reply");
    let request = reply.request.as_ref().expect("a request");
    assert_eq!(request.path, "/tickets/{{input.ticket_id}}/replies");
    assert_eq!(
        request.json,
        Some(json!({ "body": "{{input.body}}", "internal": "{{input.internal}}" }))
    );
    assert_eq!(reply.input["required"], json!(["ticket_id", "body"]));

    // No answer comes back from a delete: it says it was done.
    let delete = m.action("delete_ticket").expect("delete_ticket");
    assert_eq!(delete.answer.json, Some(json!({ "done": true })));

    // A body that is not JSON is left out, and said so.
    assert!(m.action("upload_attachment").is_none());
    assert!(
        d.notes
            .iter()
            .any(|n| n.contains("upload") || n.contains("attachments"))
    );

    // Recordings from the examples, and one made from the schema.
    let recorded = |action: &str| m.tests.iter().find(|t| t.action == action).expect("a test");
    assert!(!recorded("list_tickets").made_up);
    assert!(recorded("get_ticket").made_up);
    assert_eq!(
        recorded("send_reply").exchanges[0].url,
        "https://api.desk.example/v1/tickets/t1/replies"
    );
}

#[tokio::test]
async fn a_bearer_token_and_a_base_with_variables() {
    let (d, m, p) = drafted(
        "notes",
        Options {
            name: Some("notes".into()),
            ..Options::default()
        },
    )
    .await;
    assert_eq!(p.sign_in, SignIn::Bearer);
    assert_eq!(m.connector.secrets, ["notes_token"]);
    assert!(m.check(&p).is_empty());
    assert!(recording::run(&m, &p).await.is_empty());
    assert_eq!(m.connector.base, "https://eu.notes.example.com/api/v2");

    let names: Vec<&str> = m.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(
        names,
        ["list_notes", "create_note", "replace_note", "pin_note"]
    );
    // A bare list is gathered under a name from its action.
    let list = m.action("list_notes").expect("list_notes");
    assert_eq!(list.answer.items.as_deref(), Some(""));
    assert_eq!(list.answer.list_as.as_deref(), Some("notes"));
    assert!(d.notes.iter().any(|n| n.contains("pages by number")));
    // The words come from the description when there is no summary.
    assert_eq!(list.about, "Lists notes");

    // allOf's parts are merged into one input, its required ones required.
    let create = m.action("create_note").expect("create_note");
    assert_eq!(create.input["required"], json!(["title"]));
    assert!(create.input["properties"].get("text").is_some());
    // A 3.1 nullable type is its one type.
    assert_eq!(create.input["properties"]["text"]["type"], "string");
    assert_eq!(m.action("pin_note").expect("pin_note").level, Level::Write);
}

#[tokio::test]
async fn oauth_2_asks_only_for_the_scopes_its_actions_use() {
    let (_, m, p) = drafted("calendar", Options::default()).await;
    let SignIn::OAuth2(o) = &p.sign_in else {
        panic!("an OAuth 2 provider: {:?}", p.sign_in);
    };
    assert_eq!(o.authorize, "https://calendar.example.org/oauth/authorize");
    assert_eq!(o.token, "https://calendar.example.org/oauth/token");
    assert_eq!(m.connector.scopes, ["events.read", "events.write"]);
    assert_eq!(m.connector.secrets, ["team_calendar_tokens"]);
    assert!(m.check(&p).is_empty());
    assert!(recording::run(&m, &p).await.is_empty());

    // A cursor kept one object down, as `pageInfo`.
    let list = m.action("list_events").expect("list_events");
    let paging = list.paging.as_ref().expect("paged");
    assert_eq!(paging.cursor, "/pageInfo/endCursor");
    assert_eq!(paging.more, "/pageInfo/hasNextPage");
    assert!(m.action("publish_event").expect("publish_event").public);
}

#[tokio::test]
async fn only_names_the_operations_wanted() {
    let (_, m, _) = drafted(
        "desk",
        Options {
            only: vec!["replies".into(), "getTicket".into()],
            ..Options::default()
        },
    )
    .await;
    let names: Vec<&str> = m.actions.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["get_ticket", "send_reply"]);
}

#[tokio::test]
async fn a_large_description_drafts_nothing_until_only_names_some() {
    let mut paths = serde_json::Map::new();
    for n in 0..=MAX_OPERATIONS {
        paths.insert(
            format!("/things/{n}"),
            json!({ "get": { "operationId": format!("thing{n}"), "tags": ["things"],
                "responses": { "200": { "description": "A thing" } } } }),
        );
    }
    let big = json!({
        "openapi": "3.0.0",
        "info": { "title": "Big", "version": "1" },
        "servers": [{ "url": "https://big.example" }],
        "components": { "securitySchemes": { "t": { "type": "http", "scheme": "bearer" } } },
        "security": [{ "t": [] }],
        "paths": paths,
    });
    let refused = draft::draft(&big, &Options::default())
        .await
        .expect_err("refused");
    assert!(refused.contains("--only"), "{refused}");
    assert!(refused.contains("things (41)"), "{refused}");
    let some = draft::draft(
        &big,
        &Options {
            only: vec!["thing3".into()],
            ..Options::default()
        },
    )
    .await
    .expect("a draft");
    assert!(some.connector_toml.contains("name = \"thing3\""));
}

#[tokio::test]
async fn what_it_cannot_draft_is_refused_with_why() {
    let swagger = json!({ "swagger": "2.0", "info": { "title": "Old" }, "paths": {} });
    let e = draft::draft(&swagger, &Options::default())
        .await
        .expect_err("refused");
    assert!(e.contains("OpenAPI 3"), "{e}");

    let basic = json!({
        "openapi": "3.0.0", "info": { "title": "Basic" },
        "servers": [{ "url": "https://basic.example" }],
        "components": { "securitySchemes": { "b": { "type": "http", "scheme": "basic" } } },
        "security": [{ "b": [] }],
        "paths": { "/x": { "get": { "responses": { "200": { "description": "x" } } } } }
    });
    let e = draft::draft(&basic, &Options::default())
        .await
        .expect_err("refused");
    assert!(e.contains("not one armory sends"), "{e}");

    let plain = json!({
        "openapi": "3.0.0", "info": { "title": "Plain" },
        "servers": [{ "url": "http://plain.example" }],
        "paths": {}
    });
    let e = draft::draft(&plain, &Options::default())
        .await
        .expect_err("refused");
    assert!(e.contains("--base"), "{e}");
}
