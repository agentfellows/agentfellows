//! What every store must do (RFC 0001). Each function is run once on
//! SQLite and once on Postgres, on an empty store.

use agent_lore::{Error, Filter, Kind, Lore, Revision, Scope, Store, Trust, Write};

fn scope(name: &str) -> Scope {
    Scope::new(name).unwrap()
}

fn trusted(kind: Kind, text: &str) -> Write {
    Write {
        trust: Trust::Trusted,
        ..Write::new(kind, text)
    }
}

/// A record comes back as it was written; a record not labelled is untrusted.
pub async fn remembers_and_gets<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let write = Write {
        thread: Some("ticket-42".to_string()),
        source: Some("run-7".to_string()),
        ..Write::new(Kind::Episode, "  Asked for 5 leads; found 4.  ")
    };
    let done = lore.remember(&me, write).await.unwrap();
    assert!(done.created);
    let r = done.record;
    assert_eq!(r.text, "Asked for 5 leads; found 4.", "text is trimmed");
    assert_eq!(r.kind, Kind::Episode);
    assert_eq!(r.trust, Trust::Untrusted, "unlabelled means untrusted");
    assert_eq!(r.thread.as_deref(), Some("ticket-42"));
    assert_eq!(r.source.as_deref(), Some("run-7"));
    assert_eq!((r.version, r.uses, r.replaced_by), (1, 0, None));

    let got = lore.get(std::slice::from_ref(&me), r.id).await.unwrap();
    assert_eq!(got, Some(r));
}

/// The same text, ignoring case and spacing, is found, not written twice;
/// in another scope it is a record of its own.
pub async fn duplicates_are_found<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let first = lore
        .remember(&me, trusted(Kind::Lesson, "Cite the company's own page."))
        .await
        .unwrap();
    let again = lore
        .remember(&me, trusted(Kind::Lesson, "cite the  COMPANY'S own\npage."))
        .await
        .unwrap();
    assert!(!again.created);
    assert_eq!(again.record.id, first.record.id);

    let other = lore
        .remember(
            &scope("agent:writer"),
            trusted(Kind::Lesson, "Cite the company's own page."),
        )
        .await
        .unwrap();
    assert!(other.created);
    assert_ne!(other.record.id, first.record.id);
}

/// Text that is empty, too long, or a name with control characters is refused.
pub async fn refuses_bad_input<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let too_long = "x".repeat(agent_lore::MAX_TEXT + 1);
    for text in ["", "   ", too_long.as_str()] {
        let err = lore.remember(&me, Write::new(Kind::Fact, text)).await;
        assert!(
            matches!(err, Err(Error::Invalid(_))),
            "{text:?} was accepted"
        );
    }
    let bad_thread = Write {
        thread: Some("a\nb".to_string()),
        ..Write::new(Kind::Episode, "fine")
    };
    assert!(matches!(
        lore.remember(&me, bad_thread).await,
        Err(Error::Invalid(_))
    ));
}

/// Recall matches any word, stems English words, ranks better matches
/// first, and counts each record returned as used.
pub async fn recalls_by_search<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let cite = lore
        .remember(
            &me,
            trusted(
                Kind::Lesson,
                "Cite the company's own page, not an aggregator.",
            ),
        )
        .await
        .unwrap()
        .record;
    let both = lore
        .remember(
            &me,
            trusted(Kind::Fact, "The company page cites its pricing page."),
        )
        .await
        .unwrap()
        .record;
    lore.remember(&me, trusted(Kind::Preference, "Three bullets, no emoji."))
        .await
        .unwrap();

    // "citing" finds "Cite" and "cites" by their stem.
    let found = lore
        .recall(std::slice::from_ref(&me), "citing", 10)
        .await
        .unwrap();
    let ids: Vec<i64> = found.iter().map(|r| r.id).collect();
    assert!(ids.contains(&cite.id) && ids.contains(&both.id), "{ids:?}");
    assert_eq!(found.len(), 2, "the preference does not match");

    // A record matching more of the words ranks first.
    let found = lore
        .recall(std::slice::from_ref(&me), "pricing page", 10)
        .await
        .unwrap();
    assert_eq!(found[0].id, both.id);

    // Each record returned was counted as used, twice for `both` by now.
    let again = lore
        .get(std::slice::from_ref(&me), both.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(again.uses, 2);
    assert!(again.last_used_at.is_some());

    assert!(
        lore.recall(std::slice::from_ref(&me), "  !! ", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        lore.recall(std::slice::from_ref(&me), "volcano", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        lore.recall(std::slice::from_ref(&me), "page", 1)
            .await
            .unwrap()
            .len(),
        1
    );
}

/// One scope's calls never reach another's records, by any path; a reader
/// given both scopes sees both.
pub async fn scopes_are_isolated<S: Store>(lore: &Lore<S>) {
    let a = scope("agent:researcher");
    let b = scope("agent:writer");
    let mine = lore
        .remember(
            &a,
            trusted(Kind::Lesson, "Supplier invoices are due on the fifth."),
        )
        .await
        .unwrap()
        .record;
    let theirs = lore
        .remember(&b, trusted(Kind::Lesson, "Invoices go out on the first."))
        .await
        .unwrap()
        .record;

    let found = lore
        .recall(std::slice::from_ref(&b), "invoices", 10)
        .await
        .unwrap();
    assert_eq!(
        found.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![theirs.id]
    );
    let listed = lore
        .list(std::slice::from_ref(&b), &Filter::default())
        .await
        .unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![theirs.id]
    );
    assert_eq!(
        lore.get(std::slice::from_ref(&b), mine.id).await.unwrap(),
        None
    );

    let rev = Revision {
        text: "Changed by the wrong scope.".to_string(),
        trust: Trust::Trusted,
        by: None,
    };
    assert!(matches!(
        lore.revise(&b, mine.id, rev).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        lore.forget(&b, mine.id, None).await,
        Err(Error::NotFound)
    ));
    assert!(matches!(
        lore.versions(&b, mine.id).await,
        Err(Error::NotFound)
    ));
    let replace = Write {
        replaces: Some(mine.id),
        ..trusted(Kind::Lesson, "Replacing another scope's record.")
    };
    assert!(matches!(
        lore.remember(&b, replace).await,
        Err(Error::NotFound)
    ));

    // The record in `a` is untouched.
    let still = lore
        .get(std::slice::from_ref(&a), mine.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (still.text.as_str(), still.version),
        ("Supplier invoices are due on the fifth.", 1)
    );

    let both = lore.recall(&[a, b], "invoices", 10).await.unwrap();
    assert_eq!(both.len(), 2);
    assert!(lore.recall(&[], "invoices", 10).await.unwrap().is_empty());
}

/// A record that replaces another hides it from recall and lists, and the
/// old one says what replaced it.
pub async fn replaces_older_records<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let old = lore
        .remember(&me, trusted(Kind::Fact, "The office opens at nine."))
        .await
        .unwrap()
        .record;
    let new = lore
        .remember(
            &me,
            Write {
                replaces: Some(old.id),
                ..trusted(Kind::Fact, "The office opens at eight.")
            },
        )
        .await
        .unwrap()
        .record;

    let found = lore
        .recall(std::slice::from_ref(&me), "office opens", 10)
        .await
        .unwrap();
    assert_eq!(found.iter().map(|r| r.id).collect::<Vec<_>>(), vec![new.id]);
    let listed = lore
        .list(std::slice::from_ref(&me), &Filter::default())
        .await
        .unwrap();
    assert_eq!(
        listed.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![new.id]
    );
    let old = lore
        .get(std::slice::from_ref(&me), old.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(old.replaced_by, Some(new.id));

    // A replaced record cannot be revised, nor replaced again.
    let rev = Revision {
        text: "The office opens at ten.".to_string(),
        trust: Trust::Trusted,
        by: None,
    };
    assert!(matches!(
        lore.revise(&me, old.id, rev).await,
        Err(Error::NotFound)
    ));
    // Its text is free to be said again by a new record.
    let back = lore
        .remember(&me, trusted(Kind::Fact, "The office opens at nine."))
        .await
        .unwrap();
    assert!(back.created);
}

/// A revision is a new version; the old text is kept as the earlier one.
pub async fn revisions_keep_versions<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let r = lore
        .remember(
            &me,
            Write {
                source: Some("run-1".to_string()),
                ..Write::new(Kind::Lesson, "Use the aggregator's summary.")
            },
        )
        .await
        .unwrap()
        .record;
    let revised = lore
        .revise(
            &me,
            r.id,
            Revision {
                text: "Use the company's own page.".to_string(),
                trust: Trust::Trusted,
                by: Some("reviewer".to_string()),
            },
        )
        .await
        .unwrap();
    assert_eq!((revised.version, revised.trust), (2, Trust::Trusted));
    assert_eq!(revised.text, "Use the company's own page.");

    let versions = lore.versions(&me, r.id).await.unwrap();
    let seen: Vec<(i32, Option<&str>, Trust, Option<&str>)> = versions
        .iter()
        .map(|v| {
            (
                v.version,
                v.text.as_deref(),
                v.trust,
                v.written_by.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        seen,
        vec![
            (
                1,
                Some("Use the aggregator's summary."),
                Trust::Untrusted,
                Some("run-1")
            ),
            (
                2,
                Some("Use the company's own page."),
                Trust::Trusted,
                Some("reviewer")
            ),
        ]
    );

    // Search finds the new text, not the old.
    assert!(
        lore.recall(std::slice::from_ref(&me), "aggregator", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        lore.recall(std::slice::from_ref(&me), "company", 10)
            .await
            .unwrap()
            .len(),
        1
    );

    // A revision may not say what another record says.
    let other = lore
        .remember(&me, trusted(Kind::Lesson, "Three sources at least."))
        .await
        .unwrap()
        .record;
    let clash = lore
        .revise(
            &me,
            other.id,
            Revision {
                text: "use the company's own page.".to_string(),
                trust: Trust::Trusted,
                by: None,
            },
        )
        .await;
    assert!(matches!(clash, Err(Error::Invalid(_))));
}

/// Forgetting removes the text of the record and of every version; only
/// that it existed remains.
pub async fn forgetting_removes_text<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let r = lore
        .remember(
            &me,
            trusted(
                Kind::Preference,
                "The customer's home address is 12 Elm Street.",
            ),
        )
        .await
        .unwrap()
        .record;
    lore.revise(
        &me,
        r.id,
        Revision {
            text: "The customer's home address is 14 Elm Street.".to_string(),
            trust: Trust::Trusted,
            by: None,
        },
    )
    .await
    .unwrap();
    lore.forget(&me, r.id, Some("owner")).await.unwrap();

    assert_eq!(
        lore.get(std::slice::from_ref(&me), r.id).await.unwrap(),
        None
    );
    assert!(
        lore.recall(std::slice::from_ref(&me), "address Elm", 10)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        lore.list(std::slice::from_ref(&me), &Filter::default())
            .await
            .unwrap()
            .is_empty()
    );
    let versions = lore.versions(&me, r.id).await.unwrap();
    assert_eq!(versions.len(), 2);
    assert!(versions.iter().all(|v| v.text.is_none()));
    assert!(matches!(
        lore.forget(&me, r.id, None).await,
        Err(Error::NotFound)
    ));

    // The same text may be remembered again, as a new record.
    let again = lore
        .remember(
            &me,
            trusted(
                Kind::Preference,
                "The customer's home address is 12 Elm Street.",
            ),
        )
        .await
        .unwrap();
    assert!(again.created && again.record.id != r.id);
}

/// Lists filter by kind and thread, newest first, a page at a time.
pub async fn lists_filter_and_page<S: Store>(lore: &Lore<S>) {
    let me = scope("agent:researcher");
    let mut episodes = Vec::new();
    for n in 1..=5 {
        let write = Write {
            thread: Some(if n % 2 == 0 { "even" } else { "odd" }.to_string()),
            ..trusted(Kind::Episode, &format!("Run {n} finished."))
        };
        episodes.push(lore.remember(&me, write).await.unwrap().record.id);
    }
    let lesson = lore
        .remember(&me, trusted(Kind::Lesson, "Check the date first."))
        .await
        .unwrap()
        .record
        .id;

    let all = lore
        .list(std::slice::from_ref(&me), &Filter::default())
        .await
        .unwrap();
    let ids: Vec<i64> = all.iter().map(|r| r.id).collect();
    let mut expected = episodes.clone();
    expected.push(lesson);
    expected.reverse();
    assert_eq!(ids, expected, "newest first");

    let only = |kinds: Vec<Kind>, thread: Option<&str>, before: Option<i64>, limit: usize| Filter {
        kinds,
        thread: thread.map(str::to_string),
        before,
        limit,
    };
    let lessons = lore
        .list(
            std::slice::from_ref(&me),
            &only(vec![Kind::Lesson], None, None, 50),
        )
        .await
        .unwrap();
    assert_eq!(
        lessons.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![lesson]
    );

    let odd = lore
        .list(
            std::slice::from_ref(&me),
            &only(vec![Kind::Episode], Some("odd"), None, 50),
        )
        .await
        .unwrap();
    assert_eq!(
        odd.iter().map(|r| r.id).collect::<Vec<_>>(),
        vec![episodes[4], episodes[2], episodes[0]]
    );

    let page1 = lore
        .list(std::slice::from_ref(&me), &only(vec![], None, None, 2))
        .await
        .unwrap();
    let page2 = lore
        .list(
            std::slice::from_ref(&me),
            &only(vec![], None, Some(page1[1].id), 2),
        )
        .await
        .unwrap();
    assert_eq!(
        page1.iter().map(|r| r.id).collect::<Vec<_>>(),
        expected[0..2]
    );
    assert_eq!(
        page2.iter().map(|r| r.id).collect::<Vec<_>>(),
        expected[2..4]
    );
}
