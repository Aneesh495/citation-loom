use citation_loom::engine::{bibtex, Engine};
use citation_loom::model::{Error, Event};
use citation_loom::query::Rank;
use citation_loom::store::{Checkpoint, Decision, Review, Store};

fn fixture() -> (Store, Vec<Event>, Vec<Event>) {
    (
        Store::open(":memory:").unwrap(),
        serde_json::from_str(include_str!("../fixtures/toy-initial.json")).unwrap(),
        serde_json::from_str(include_str!("../fixtures/toy-updates.json")).unwrap(),
    )
}

fn hits(engine: &Engine, q: &str) -> Vec<String> {
    engine
        .search(q, Rank::Hybrid, 20, 0)
        .unwrap()
        .hits
        .into_iter()
        .map(|h| h.id)
        .collect()
}

#[test]
fn golden_queries_and_direction() {
    let (mut store, initial, updates) = fixture();
    store.ingest(&initial, None).unwrap();
    store.ingest(&updates, None).unwrap();
    let old = Engine::build(
        store
            .view(None, Some("2021-06-01".parse().unwrap()))
            .unwrap(),
    );
    let now = Engine::build(store.view(None, None).unwrap());

    assert_eq!(hits(&old, r#"title:"urban heat""#), ["toy:alpha"]);
    assert_eq!(
        hits(&old, r#"author:"Mira Silva" year:2020 subject:climate"#),
        ["toy:alpha"]
    );
    assert_eq!(hits(&old, "cites:toy:gamma"), ["toy:alpha", "toy:beta"]);
    assert_eq!(hits(&now, "cites:toy:gamma"), ["toy:beta"]);
    assert_eq!(hits(&now, "citedby:toy:alpha"), ["toy:beta"]);
    assert_eq!(hits(&now, "retracted:true"), ["toy:beta"]);
    assert_eq!(hits(&now, "title:canopy -kind:correction"), ["toy:alpha"]);
    assert_eq!(
        hits(&old, "title:archival OR title:thermal"),
        ["toy:gamma", "toy:other"]
    );
    assert!(hits(&old, "title:unknown").is_empty());
    assert_eq!(hits(&now, "title:unknown"), ["toy:unknown"]);
    assert_eq!(old.work("toy:alpha").unwrap().members.len(), 2);
    assert!(old
        .trail("toy:alpha", 1)
        .unwrap()
        .iter()
        .any(|e| e.from == "toy:alpha" && e.to == "toy:gamma"));
    assert!(now
        .trail("toy:alpha", 1)
        .unwrap()
        .iter()
        .any(|e| e.kind == "corrects"));
    assert!(now.search("year:2024..2020", Rank::Hybrid, 20, 0).is_err());
    assert!(now
        .search("title:\"urban heat", Rank::Hybrid, 20, 0)
        .is_err());
    assert!(now.search("heat OR", Rank::Hybrid, 20, 0).is_err());
    let spelling = now.search("canpoy", Rank::Hybrid, 20, 0).unwrap();
    assert!(spelling.suggestions["canpoy"].contains(&"canopy".to_string()));
    assert!(now
        .search("text:cooled", Rank::Metadata, 20, 0)
        .unwrap()
        .hits
        .is_empty());
}

#[test]
fn checkpoint_conflict_does_not_write_and_restart_retains_cursor() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.db");
    let (_, initial, updates) = fixture();
    let mut store = Store::open(&path).unwrap();
    let cp = Checkpoint {
        feed: "fixture".into(),
        expected: None,
        next: "page-2".into(),
    };
    assert_eq!(store.ingest(&initial, Some(&cp)).unwrap().1, initial.len());
    assert_eq!(store.ingest(&initial, None).unwrap().1, 0);
    assert!(matches!(
        store.ingest(&updates, Some(&cp)),
        Err(Error::Conflict(_))
    ));
    drop(store);
    let mut store = Store::open(&path).unwrap();
    assert_eq!(
        store.checkpoint("fixture").unwrap().as_deref(),
        Some("page-2")
    );
    assert_eq!(store.head().unwrap().generation, 1);
    assert_eq!(
        store
            .ingest(
                &updates,
                Some(&Checkpoint {
                    expected: Some("page-2".into()),
                    next: "end".into(),
                    ..cp
                })
            )
            .unwrap()
            .1,
        updates.len()
    );
    store.checkout(Some(1)).unwrap();
    assert!(matches!(
        store.ingest(&initial, None),
        Err(Error::Conflict(_))
    ));
    assert_eq!(store.view(None, None).unwrap().events.len(), initial.len());
    assert_eq!(store.checkout(None).unwrap().generation, 2);
}

#[test]
fn revocation_covers_rollback_and_prevents_reingest() {
    let (mut store, initial, updates) = fixture();
    store.ingest(&initial, None).unwrap();
    store.ingest(&updates, None).unwrap();
    store
        .revoke("toy:alpha", "fixture rights withdrawn")
        .unwrap();
    store
        .revoke("toy:repost", "fixture rights withdrawn")
        .unwrap();
    assert_eq!(store.ingest(&initial, None).unwrap().1, 0);
    for revision in [Some(1), Some(2), None] {
        let engine = Engine::build(store.view(revision, None).unwrap());
        assert_eq!(engine.head.revocation_epoch, 2);
        assert!(engine.work("toy:alpha").is_err());
        let export = bibtex(engine.catalog.works.iter());
        assert!(!export.contains("Urban heat and tree canopy revised"));
        assert!(!export.contains("Repository copy"));
    }
}

#[test]
fn split_is_dated_and_cannot_merge_a_correction() {
    let (mut store, initial, updates) = fixture();
    store.ingest(&initial, None).unwrap();
    store.ingest(&updates, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    assert!(engine
        .catalog
        .validate_merge("toy:alpha", "toy:correction")
        .is_err());
    store
        .review(Review {
            left: "toy:alpha".into(),
            right: "toy:repost".into(),
            decision: Decision::Split,
            reason: "fixture reviewers distinguish source records".into(),
            observed_at: "2024-01-01".parse().unwrap(),
        })
        .unwrap();
    let now = Engine::build(store.view(None, None).unwrap());
    let old = Engine::build(
        store
            .view(None, Some("2020-12-31".parse().unwrap()))
            .unwrap(),
    );
    assert_ne!(
        now.work("toy:alpha").unwrap().id,
        now.work("toy:repost").unwrap().id
    );
    assert_eq!(
        old.work("toy:alpha").unwrap().id,
        old.work("toy:repost").unwrap().id
    );
}

#[test]
fn late_old_revision_cannot_erase_later_correction() {
    let (mut store, initial, updates) = fixture();
    store.ingest(&updates, None).unwrap();
    store.ingest(&initial, None).unwrap();
    let current = Engine::build(store.view(None, None).unwrap());
    assert_eq!(
        current.work("toy:alpha").unwrap().primary().title,
        "Urban heat and tree canopy revised"
    );
    assert!(current.work("toy:other").is_err());
}

#[test]
fn revision_history_keeps_dated_receipts() {
    let (mut store, initial, updates) = fixture();
    store.ingest(&initial, None).unwrap();
    store.ingest(&updates, None).unwrap();
    let head = store.head().unwrap();
    let current = store.history(&head, None, &["toy:alpha"]).unwrap();
    assert_eq!(
        current.iter().map(|r| r.generation).collect::<Vec<_>>(),
        [2, 1]
    );
    let historic = store
        .history(&head, Some("2021-06-01".parse().unwrap()), &["toy:alpha"])
        .unwrap();
    assert_eq!(historic.len(), 1);
    assert_eq!(historic[0].generation, 1);
    store
        .revoke("toy:alpha", "fixture rights withdrawn")
        .unwrap();
    assert!(matches!(
        store.history(&head, None, &["toy:alpha"]),
        Err(Error::Conflict(_))
    ));
}

#[test]
fn long_omitted_token_does_not_join_phrase_neighbors() {
    let (mut store, mut initial, _) = fixture();
    if let citation_loom::model::Operation::Upsert(record) = &mut initial[0].operation {
        record.title = format!("Street {} canopy", "x".repeat(100));
    } else {
        unreachable!();
    }
    store.ingest(&initial, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    assert!(hits(&engine, r#"title:"street canopy""#).is_empty());
}

#[test]
fn natural_questions_allow_unmatched_words_and_keep_explicit_filters() {
    let (mut store, initial, _) = fixture();
    store.ingest(&initial, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    assert!(hits(&engine, "canopy unlikelyterm").is_empty());
    let discover = |filters| {
        engine
            .natural_search(
                "Canopy: what about unlikelyterm?",
                filters,
                Rank::Hybrid,
                20,
                0,
            )
            .unwrap()
            .hits
            .into_iter()
            .map(|hit| hit.id)
            .collect::<Vec<_>>()
    };
    assert_eq!(discover("subject:climate"), ["toy:alpha"]);
    assert!(discover("year:2019").is_empty());
}

#[test]
fn quoted_literals_preserve_colons_and_do_not_become_field_filters() {
    use citation_loom::query::{Atom, Query};
    let literal = Query::parse(r#""title:urban heat""#).unwrap();
    assert_eq!(
        literal.clauses[0].alternatives,
        [Atom::Text {
            terms: vec!["title".into(), "urban".into(), "heat".into()],
            field: None,
            expand: false,
            phrase: true,
        }]
    );
    assert!(!literal.clauses[0].negative);
    let literal_minus = Query::parse(r#""-canopy""#).unwrap();
    assert!(!literal_minus.clauses[0].negative);
    assert!(Query::parse(r#"-"canopy""#).unwrap().clauses[0].negative);
    assert!(Query::parse(r#"unknown:"canopy""#).is_err());
    let (mut store, initial, _) = fixture();
    store.ingest(&initial, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    assert_eq!(hits(&engine, r#"title:"urban heat""#), ["toy:alpha"]);
    assert!(hits(&engine, r#""title:urban heat""#).is_empty());
    assert_eq!(
        hits(&engine, r#"year:"2020" title:urban"#),
        hits(&engine, "year:2020 title:urban")
    );
    assert_eq!(
        hits(&engine, "year:2020 title:urban"),
        ["toy:alpha", "toy:other"]
    );
}

#[test]
fn oversized_query_tokens_cannot_disappear_from_any_search_syntax() {
    use citation_loom::query::Query;
    let (mut store, initial, _) = fixture();
    store.ingest(&initial, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    // Compatibility decomposition expands each Roman numeral to four ASCII letters.
    let expanded = "Ⅷ".repeat(25);
    let raw = "x".repeat(97);
    let combined = format!("a{}", "\u{301}".repeat(60));
    for word in [&raw, &expanded, &combined] {
        for input in [
            format!("canopy {word}"),
            format!("{word} canopy"),
            format!("\"canopy {word}\""),
            format!("title:\"canopy {word}\""),
        ] {
            assert!(
                Query::parse(&input).is_err(),
                "oversized search was accepted: {input}"
            );
        }
        for input in [format!("canopy {word}"), format!("{word} canopy")] {
            assert!(
                engine
                    .natural_search(&input, "", Rank::Hybrid, 20, 0)
                    .is_err(),
                "oversized natural search was accepted: {input}"
            );
        }
    }
    assert!(Query::parse(&format!("canopy {}", "x".repeat(96))).is_ok());
    assert!(Query::parse(&format!("\"canopy {}\"", "Ⅷ".repeat(24))).is_ok());
    assert!(engine
        .natural_search("canopy", "", Rank::Hybrid, 20, 0)
        .is_ok());
}

#[test]
fn doi_prefix_components_are_nonempty_and_short_registrants_are_preserved() {
    use citation_loom::model::{canonical_id, doi_id};
    use citation_loom::query::Query;

    for invalid in [
        "10..../a",
        "10..1234/a",
        "10.1000../a",
        "10.1000./a",
        "10.1000..12/a",
    ] {
        assert_eq!(doi_id(invalid), None, "{invalid}");
        assert_eq!(canonical_id(&format!("doi:{invalid}")), None);
        assert!(Query::parse(&format!("doi:{invalid}")).is_err());
    }
    for valid in ["10.23/Example", "10.1000.10/Example", "10.1000/Example"] {
        assert_eq!(
            doi_id(valid),
            Some(format!("doi:{}", valid.to_ascii_lowercase()))
        );
    }
}

#[test]
fn malformed_doi_aliases_do_not_enter_identity_clusters() {
    use citation_loom::model::Operation;

    let (_, mut initial, _) = fixture();
    let event = initial
        .iter_mut()
        .find(|event| matches!(&event.operation, Operation::Upsert(_)))
        .unwrap();
    assert!(event.validate().is_ok());
    if let Operation::Upsert(record) = &mut event.operation {
        record.aliases.push("doi:10..../unregistered".into());
    }
    assert!(event.validate().is_err());
}

#[test]
fn first_author_evidence_does_not_conflate_distinct_explicit_identifiers() {
    use citation_loom::model::{Author, Operation};

    let (mut store, initial, _) = fixture();
    let mut events = Vec::new();
    for (key, name, id) in [
        (
            "toy:identity-a",
            "Alex Lee",
            Some("https://orcid.org/0000-0001-0000-0001"),
        ),
        (
            "toy:identity-b",
            "Alex Lee",
            Some("https://orcid.org/0000-0002-0000-0002"),
        ),
        (
            "toy:identity-c",
            "A. Lee",
            Some("https://orcid.org/0000-0001-0000-0001"),
        ),
        ("toy:identity-d", "Alex Lee", None),
    ] {
        let mut event = initial[0].clone();
        event.key = key.into();
        if let Operation::Upsert(record) = &mut event.operation {
            record.aliases.clear();
            record.title = "River delta temperature observations".into();
            record.authors = vec![Author {
                name: name.into(),
                id: id.map(str::to_owned),
            }];
        }
        events.push(event);
    }
    store.ingest(&events, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    let candidates = engine.candidates("toy:identity-a").unwrap();
    let candidate = |key: &str| candidates.iter().find(|c| c.right == key).unwrap();
    let has_author = |key: &str| {
        candidate(key)
            .signals
            .iter()
            .any(|s| s == "matching first author")
    };
    assert!(!has_author("toy:identity-b"));
    assert!(has_author("toy:identity-c"));
    assert!(has_author("toy:identity-d"));
    assert!(candidate("toy:identity-b").confidence < candidate("toy:identity-c").confidence);
}

#[test]
fn phrase_with_a_rare_last_word_uses_exact_order_in_search() {
    let (mut store, mut initial, _) = fixture();
    if let citation_loom::model::Operation::Upsert(record) = &mut initial[0].operation {
        record.title = format!("{} deltaend", "zenith ".repeat(40));
    } else {
        unreachable!();
    }
    store.ingest(&initial, None).unwrap();
    let engine = Engine::build(store.view(None, None).unwrap());
    assert_eq!(hits(&engine, r#"title:"zenith deltaend""#), ["toy:alpha"]);
    assert!(hits(&engine, r#"title:"deltaend zenith""#).is_empty());
}
