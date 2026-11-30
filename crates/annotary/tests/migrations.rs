//! Forward-only migrations keyed by `PRAGMA user_version`; `meta.json` mirrors the version.

use annotary_store::migrations::{MIGRATIONS, SCHEMA_VERSION, current_version};
use annotary_store::{Meta, Store, StoreError};

fn table_names(conn: &rusqlite::Connection) -> Vec<String> {
    let mut stmt = conn.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name").unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().map(|r| r.unwrap()).collect()
}

// spec: S01-04, S01-19
#[test]
fn fresh_store_is_at_latest_and_reopen_is_a_no_op() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    {
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
        let meta = Meta::read(&path).unwrap().unwrap();
        assert_eq!(meta.schema_version, SCHEMA_VERSION);
        assert_eq!(meta.tenant_id, None);
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    let conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
    let tables = table_names(&conn);
    for t in ["members", "memberships", "tokens", "vaults", "settings", "sessions", "events", "documents", "versions"] {
        assert!(tables.contains(&t.to_string()), "missing table {t}: {tables:?}");
    }
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode.to_lowercase(), "wal");
}

// spec: S01-04
#[test]
fn migrates_forward_from_every_prior_schema_version() {
    for from in 0..SCHEMA_VERSION {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("store");
        std::fs::create_dir_all(&path).unwrap();
        {
            let mut conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
            for sql in MIGRATIONS.iter().take(from as usize) {
                let tx = conn.transaction().unwrap();
                tx.execute_batch(sql).unwrap();
                tx.commit().unwrap();
            }
            conn.pragma_update(None, "user_version", from).unwrap();
            assert_eq!(current_version(&conn).unwrap(), from);
        }
        let store = Store::open(&path).unwrap();
        assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION, "from v{from}");
        assert_eq!(Meta::read(&path).unwrap().unwrap().schema_version, SCHEMA_VERSION);
    }
}

// spec: S01-04
#[test]
fn a_newer_store_is_refused_never_downgraded() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    {
        let store = Store::open(&path).unwrap();
        drop(store);
        let conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1).unwrap();
    }
    match Store::open(&path) {
        Err(StoreError::SchemaTooNew { found, supported }) => {
            assert_eq!((found, supported), (SCHEMA_VERSION + 1, SCHEMA_VERSION));
        }
        other => panic!("expected SchemaTooNew, got {:?}", other.map(|_| ())),
    }
    let conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
    assert_eq!(current_version(&conn).unwrap(), SCHEMA_VERSION + 1, "refusal must not touch user_version");
}

// spec: S51-01
#[test]
fn v9_rebuilds_threads_keeping_every_row_and_reference() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    std::fs::create_dir_all(&path).unwrap();
    {
        let mut conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
        conn.pragma_update(None, "foreign_keys", "ON").unwrap();
        for sql in MIGRATIONS.iter().take(8) {
            let tx = conn.transaction().unwrap();
            tx.execute_batch(sql).unwrap();
            tx.commit().unwrap();
        }
        conn.pragma_update(None, "user_version", 8).unwrap();
        conn.execute_batch(
            "INSERT INTO members(id, display_name, created_at) VALUES ('m1', 'Rowan', 't');
             INSERT INTO memberships(member_id, handle, role, grants, created_at) VALUES ('m1', 'rowan', 'owner', '[]', 't');
             INSERT INTO vaults(id, name, default_actions, created_at) VALUES ('v1', 'notes', '[]', 't');
             INSERT INTO documents(id, vault_id, created_at, created_by, last_activity_at) VALUES ('d1', 'v1', 't', 'm1', 't');
             INSERT INTO versions(doc_id, number, name, hash, md_hash, by, at, manifest, placements)
                 VALUES ('d1', 1, 'plan', 'h', 'md', 'm1', 't', '[]', '[]');
             INSERT INTO threads(doc_id, num, subject, anchor, created_by, created_at, created_version, resolved_by, resolved_at, resolved_version, question, options)
                 VALUES ('d1', 1, 'span', '{}', 'm1', 't', 1, 'm1', 't2', 1, 'D4', NULL),
                        ('d1', 2, 'document', NULL, 'm1', 't', 1, NULL, NULL, NULL, NULL, '[\"x\",\"y\"]');
             INSERT INTO comments(doc_id, thread_num, num, author, body, mentions, created_at, created_version)
                 VALUES ('d1', 1, 0, 'm1', 'root', '[]', 't', 1), ('d1', 1, 1, 'm1', 'reply', '[]', 't', 1), ('d1', 2, 0, 'm1', 'q', '[]', 't', 1);
             INSERT INTO thread_events(doc_id, thread_num, kind, by, at, version) VALUES ('d1', 1, 'resolve', 'm1', 't2', 1);
             INSERT INTO comment_markups(doc_id, thread_num, comment_num, image_hash, image_size, width, height, strokes_hash, strokes_size)
                 VALUES ('d1', 1, 1, 'i', 1, 1, 1, 's', 1);
             INSERT INTO answers(doc_id, key, member_id, option, version, at) VALUES ('d1', 'D4', 'm1', 'A', 1, 't');",
        )
        .unwrap();
    }
    let store = Store::open(&path).unwrap();
    assert_eq!(store.schema_version().unwrap(), SCHEMA_VERSION);
    drop(store);
    let conn = rusqlite::Connection::open(path.join(annotary_store::DB_FILE)).unwrap();
    type Row = (i64, String, Option<String>, Option<String>, Option<String>);
    let rows: Vec<Row> = conn
        .prepare("SELECT num, subject, resolved_by, question, options FROM threads ORDER BY num")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert_eq!(
        rows,
        vec![
            (1, "span".into(), Some("m1".into()), Some("D4".into()), None),
            (2, "document".into(), None, None, Some("[\"x\",\"y\"]".into())),
        ]
    );
    let count = |t: &str| conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!((count("comments"), count("thread_events"), count("comment_markups"), count("answers")), (3, 1, 1, 1));
    let fk: Vec<String> = conn
        .prepare("PRAGMA foreign_key_check")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .map(|r| r.unwrap())
        .collect();
    assert!(fk.is_empty(), "{fk:?}");
    // The comments' foreign key names the rebuilt table, and the new Subjects are allowed.
    let sql: String =
        conn.query_row("SELECT sql FROM sqlite_master WHERE name = 'comments'", [], |r| r.get(0)).unwrap();
    assert!(sql.contains("REFERENCES threads(doc_id, num)"), "{sql}");
    conn.execute_batch(
        "PRAGMA foreign_keys = ON;
         INSERT INTO threads(doc_id, num, subject, created_by, created_at, created_version) VALUES ('d1', 3, 'html_pin', 'm1', 't', 1);",
    )
    .unwrap();
    assert!(conn.execute("INSERT INTO threads(doc_id, num, subject, created_by, created_at, created_version) VALUES ('d1', 4, 'bogus', 'm1', 't', 1)", []).is_err());
    let kind: String = conn.query_row("SELECT kind FROM documents WHERE id = 'd1'", [], |r| r.get(0)).unwrap();
    assert_eq!(kind, "markdown");
    let tables = table_names(&conn);
    assert!(tables.contains(&"content_sessions".to_string()) && !tables.contains(&"threads_v8_rows".to_string()));
}
