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
