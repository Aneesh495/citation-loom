use citation_loom::{
    model::{sha256, Event},
    prepared::{open, prepare, status},
    query::Rank,
    store::Store,
};
use rusqlite::Connection;
use std::path::Path;

fn seed(db: &Path) -> Store {
    let mut store = Store::open(db).unwrap();
    let initial: Vec<Event> =
        serde_json::from_str(include_str!("../fixtures/toy-initial.json")).unwrap();
    assert_eq!(store.ingest(&initial, None).unwrap().1, initial.len());
    store
}

#[test]
fn prepared_matches_legacy_db_across_restart_and_scope_changes() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("legacy.db");
    drop(seed(&db));
    Connection::open(&db)
        .unwrap()
        .execute_batch("DROP TABLE prepared_index; PRAGMA user_version=1;")
        .unwrap();

    let mut store = Store::open(&db).unwrap();
    assert!(status(&store, None, None).unwrap().is_none());
    let date = Some("2021-06-01".parse().unwrap());
    let baseline = open(&mut store, None, date).unwrap();
    let response = |engine: &citation_loom::engine::Engine| {
        serde_json::to_value(
            engine
                .search("cites:toy:gamma", Rank::Hybrid, 20, 0)
                .unwrap(),
        )
        .unwrap()
    };
    let wanted = response(&baseline);
    let prepared = prepare(&mut store, None, date).unwrap();
    assert!(prepared.bytes > 0);
    drop(store);

    let mut store = Store::open(&db).unwrap();
    assert_eq!(
        status(&store, None, date).unwrap().unwrap().sha256,
        prepared.sha256
    );
    assert_eq!(response(&open(&mut store, None, date).unwrap()), wanted);
    assert!(status(&store, None, None).unwrap().is_none());
    let updates: Vec<Event> =
        serde_json::from_str(include_str!("../fixtures/toy-updates.json")).unwrap();
    store.ingest(&updates, None).unwrap();
    assert!(status(&store, None, date).unwrap().is_none());
    assert!(status(&store, Some(1), date).unwrap().is_some());
    assert_eq!(response(&open(&mut store, Some(1), date).unwrap()), wanted);
}

#[test]
fn corrupt_prepared_blob_falls_back_and_revocation_purges_it() {
    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("corrupt.db");
    let mut store = seed(&db);
    prepare(&mut store, None, None).unwrap();
    let invalid = b"a broken zstd frame";
    let ledger = Connection::open(&db).unwrap();
    ledger
        .execute(
            "UPDATE prepared_index SET payload=?1,digest=?2",
            rusqlite::params![invalid.as_slice(), sha256(invalid)],
        )
        .unwrap();
    assert!(status(&store, None, None).unwrap().is_none());
    assert!(open(&mut store, None, None)
        .unwrap()
        .work("toy:alpha")
        .is_ok());

    prepare(&mut store, None, None).unwrap();
    let epoch = store
        .revoke("toy:alpha", "fixture rights withdrawn")
        .unwrap()
        .revocation_epoch;
    assert_eq!(epoch, 1);
    let stored: u64 = ledger
        .query_row("SELECT count(*) FROM prepared_index", [], |r| r.get(0))
        .unwrap();
    assert_eq!(stored, 0);
    let work = open(&mut store, Some(1), None).unwrap();
    let result = work
        .search("text:exposed OR text:cooled", Rank::Hybrid, 20, 0)
        .unwrap();
    assert_eq!(result.total, 0);
}

#[test]
fn incremental_refresh_matches_clean_index_after_insert_edit_and_delete() {
    use citation_loom::{engine::Engine, model::Operation};

    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("incremental.db");
    let mut store = seed(&db);
    let initial = prepare(&mut store, None, None).unwrap();
    assert_eq!(initial.refresh.reused_works, 0);
    assert_eq!(initial.refresh.tokenized_works, 5);

    let mut updates: Vec<Event> =
        serde_json::from_str(include_str!("../fixtures/toy-updates.json")).unwrap();
    updates.retain(|event| event.key == "toy:alpha" || event.key == "toy:other");
    let mut insert = updates[0].clone();
    insert.key = "toy:aardvark".into();
    let Operation::Upsert(record) = &mut insert.operation else {
        panic!("missing updated record");
    };
    record.title = "Quantum tide predictor".into();
    record.references = Some(vec!["toy:beta".into()]);
    updates.push(insert);
    store.ingest(&updates, None).unwrap();

    let current = prepare(&mut store, None, None).unwrap();
    assert_eq!(current.refresh.base_generation, Some(1));
    assert_eq!(current.refresh.reused_works, 3);
    assert_eq!(current.refresh.tokenized_works, 2);
    drop(store);

    let mut store = Store::open(&db).unwrap();
    let reopened = status(&store, None, None).unwrap().unwrap();
    assert_eq!(reopened.sha256, current.sha256);
    assert!(status(&store, Some(1), None).unwrap().is_none());
    let merged = open(&mut store, None, None).unwrap();
    let clean = Engine::build(store.view(None, None).unwrap());
    assert_eq!(
        serde_json::to_value(merged.stats()).unwrap(),
        serde_json::to_value(clean.stats()).unwrap()
    );
    for rank in [Rank::Hybrid, Rank::Bm25, Rank::Metadata] {
        for query in [
            "heat",
            "title:\"quantum tide\"",
            "title:archival",
            "archivl",
            "cites:toy:beta",
            "year:2022 subject:climate",
        ] {
            let search = |engine: &Engine| {
                serde_json::to_value(engine.search(query, rank, 20, 0).unwrap()).unwrap()
            };
            assert_eq!(search(&merged), search(&clean), "{query}, {rank:?}");
        }
    }
}

#[test]
fn refresh_reuses_lexical_postings_but_updates_facets_and_graph() {
    use citation_loom::{engine::Engine, model::Operation};

    let directory = tempfile::tempdir().unwrap();
    let db = directory.path().join("metadata.db");
    let mut store = seed(&db);
    prepare(&mut store, None, None).unwrap();
    let mut event = store
        .view(None, None)
        .unwrap()
        .events
        .into_iter()
        .find(|event| event.key == "toy:beta")
        .unwrap();
    let Operation::Upsert(record) = &mut event.operation else {
        panic!("missing record");
    };
    record.subject = Some("physics".into());
    record.references = Some(vec!["toy:alpha".into()]);
    store.ingest(&[event], None).unwrap();

    let updated = prepare(&mut store, None, None).unwrap();
    assert_eq!(updated.refresh.reused_works, 5);
    assert_eq!(updated.refresh.tokenized_works, 0);
    let increment = open(&mut store, None, None).unwrap();
    let clean = Engine::build(store.view(None, None).unwrap());
    let query = "title:night subject:physics cites:toy:alpha";
    let results = |engine: &Engine| {
        serde_json::to_value(engine.search(query, Rank::Hybrid, 20, 0).unwrap()).unwrap()
    };
    assert_eq!(results(&increment), results(&clean));
    assert_eq!(results(&increment)["total"], 1);
}

#[test]
fn independent_update_permutations_commute_at_complete_view_not_in_history() {
    use citation_loom::engine::Engine;

    let directory = tempfile::tempdir().unwrap();
    let updates: Vec<Event> =
        serde_json::from_str(include_str!("../fixtures/toy-updates.json")).unwrap();
    // A revision, a correction, and a deletion touch distinct source keys.
    let independent = [&updates[0], &updates[1], &updates[3]];
    let orders = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    let queries = [
        "heat",
        "title:revised",
        "title:archival",
        "cites:toy:beta",
        "subject:climate",
    ];
    let mut baseline = None;
    for (i, order) in orders.iter().enumerate() {
        let path = directory.path().join(format!("permutation-{i}.db"));
        let mut store = seed(&path);
        prepare(&mut store, None, None).unwrap();
        for &index in order {
            let (_, inserted) = store
                .ingest(std::slice::from_ref(independent[index]), None)
                .unwrap();
            assert_eq!(inserted, 1);
            prepare(&mut store, None, None).unwrap();
        }
        let prepared = open(&mut store, None, None).unwrap();
        let clean = Engine::build(store.view(None, None).unwrap());
        let mut outcomes = Vec::new();
        for rank in [Rank::Hybrid, Rank::Bm25, Rank::Metadata] {
            for query in queries {
                let response = |engine: &Engine| {
                    serde_json::to_value(engine.search(query, rank, 20, 0).unwrap()).unwrap()
                };
                let actual = response(&prepared);
                assert_eq!(actual, response(&clean), "{order:?}: {query} {rank:?}");
                outcomes.push(actual);
            }
        }
        assert_eq!(
            prepared
                .search("title:revised", Rank::Hybrid, 20, 0)
                .unwrap()
                .total,
            1
        );
        assert_eq!(
            prepared
                .search("title:archival", Rank::Hybrid, 20, 0)
                .unwrap()
                .total,
            0
        );
        if let Some(wanted) = &baseline {
            assert_eq!(&outcomes, wanted, "final state differs for {order:?}");
        } else {
            baseline = Some(outcomes);
        }

        // The first committed generation is intentionally order-sensitive.
        let first = Engine::build(store.view(Some(2), None).unwrap());
        assert_eq!(
            first
                .search("title:revised", Rank::Hybrid, 20, 0)
                .unwrap()
                .total,
            if order[0] == 0 { 1 } else { 0 }
        );
        assert_eq!(
            first
                .search("title:archival", Rank::Hybrid, 20, 0)
                .unwrap()
                .total,
            if order[0] != 2 { 1 } else { 0 }
        );
    }
}
