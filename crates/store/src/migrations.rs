//! Forward-only schema migrations keyed by `PRAGMA user_version`.
//!
//! Rules: never edit a shipped migration; append a new SQL string. `SCHEMA_VERSION` is the
//! length of the list. A store whose `user_version` is greater than `SCHEMA_VERSION` belongs to a
//! newer binary and is refused (`StoreError::SchemaTooNew`).

use rusqlite::Connection;

use crate::error::{Result, StoreError};

/// Every migration ever shipped, in order. Migration `i` brings the schema to version `i + 1`.
pub const MIGRATIONS: &[&str] = &[
    // v1 — ticket 01: members, memberships, tokens, vaults, settings, sessions, events.
    r#"
    CREATE TABLE members (
        id            TEXT PRIMARY KEY,
        display_name  TEXT NOT NULL,
        password_hash TEXT,
        created_at    TEXT NOT NULL,
        disabled_at   TEXT
    );
    CREATE TABLE memberships (
        member_id   TEXT PRIMARY KEY REFERENCES members(id),
        handle      TEXT NOT NULL UNIQUE,
        role        TEXT NOT NULL CHECK (role IN ('owner', 'member')),
        grants      TEXT NOT NULL,
        created_at  TEXT NOT NULL,
        disabled_at TEXT
    );
    CREATE TABLE tokens (
        id           TEXT PRIMARY KEY,
        member_id    TEXT NOT NULL REFERENCES members(id),
        hash         TEXT NOT NULL UNIQUE,
        name         TEXT,
        created_at   TEXT NOT NULL,
        expires_at   TEXT,
        last_used_at TEXT,
        revoked_at   TEXT
    );
    CREATE INDEX tokens_member ON tokens(member_id);
    CREATE TABLE vaults (
        id              TEXT PRIMARY KEY,
        name            TEXT NOT NULL UNIQUE,
        default_actions TEXT NOT NULL,
        created_at      TEXT NOT NULL
    );
    CREATE TABLE settings (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );
    CREATE TABLE sessions (
        id           TEXT PRIMARY KEY,
        member_id    TEXT NOT NULL REFERENCES members(id),
        created_at   TEXT NOT NULL,
        expires_at   TEXT,
        last_seen_at TEXT
    );
    CREATE TABLE events (
        seq     INTEGER PRIMARY KEY AUTOINCREMENT,
        at      TEXT NOT NULL,
        by      TEXT,
        type    TEXT NOT NULL,
        doc_id  TEXT,
        payload TEXT NOT NULL
    );
    CREATE INDEX events_doc ON events(doc_id, seq);
    "#,
    // v2 — ticket 02: documents + versions. Markdown/assets/derived HTML live in the blob store
    // (`store/blobs/sha256/ab/<hash>`); rows only carry hashes. `manifest`/`placements` are JSON
    // arrays (ticket 03 fills manifest entries, 07 placements); `renderer`/`html_hash` are ticket 09.
    r#"
    CREATE TABLE documents (
        id               TEXT PRIMARY KEY,
        vault_id         TEXT NOT NULL REFERENCES vaults(id),
        created_at       TEXT NOT NULL,
        created_by       TEXT NOT NULL REFERENCES members(id),
        deleted_at       TEXT,
        last_activity_at TEXT NOT NULL
    );
    CREATE INDEX documents_vault_activity ON documents(vault_id, last_activity_at);
    CREATE TABLE versions (
        doc_id     TEXT NOT NULL REFERENCES documents(id),
        number     INTEGER NOT NULL,
        name       TEXT NOT NULL,
        hash       TEXT NOT NULL,
        md_hash    TEXT NOT NULL,
        by         TEXT NOT NULL REFERENCES members(id),
        at         TEXT NOT NULL,
        message    TEXT,
        manifest   TEXT NOT NULL,
        placements TEXT NOT NULL,
        renderer   TEXT,
        html_hash  TEXT,
        PRIMARY KEY (doc_id, number)
    );
    CREATE INDEX versions_hash ON versions(hash);
    "#,
    // ---- ticket 04 (threads) — one migration; renumber freely if another ticket's lands first ----
    // v3 — ticket 04: threads + comments + the append-only resolve/reopen log. Ids are per
    // Document (`t7` = threads.num 7; `t7.1` = comments.num 1 under it; comments.num 0 is the
    // root). `anchor` is the JSON of `annotary_sidecar::Anchor` (`original`/`current`/sparse
    // `history`) for span (and, from ticket 07, asset) Threads; NULL for Document-level. Every
    // stamp is `{by, at, version}` with the head Version at that moment; `resolved_*` mirrors the
    // last row of `thread_events` so open/resolved is one column read; time-slice (07) reads the log.
    r#"
    CREATE TABLE threads (
        doc_id           TEXT NOT NULL REFERENCES documents(id),
        num              INTEGER NOT NULL,
        subject          TEXT NOT NULL CHECK (subject IN ('span', 'document', 'asset')),
        anchor           TEXT,
        created_by       TEXT NOT NULL REFERENCES members(id),
        created_at       TEXT NOT NULL,
        created_version  INTEGER NOT NULL,
        resolved_by      TEXT REFERENCES members(id),
        resolved_at      TEXT,
        resolved_version INTEGER,
        PRIMARY KEY (doc_id, num)
    );
    CREATE TABLE comments (
        doc_id           TEXT NOT NULL,
        thread_num       INTEGER NOT NULL,
        num              INTEGER NOT NULL,
        author           TEXT NOT NULL REFERENCES members(id),
        body             TEXT NOT NULL,
        mentions         TEXT NOT NULL,
        created_at       TEXT NOT NULL,
        created_version  INTEGER NOT NULL,
        edited_at        TEXT,
        deleted_at       TEXT,
        deleted_by       TEXT REFERENCES members(id),
        PRIMARY KEY (doc_id, thread_num, num),
        FOREIGN KEY (doc_id, thread_num) REFERENCES threads(doc_id, num)
    );
    CREATE TABLE thread_events (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        doc_id     TEXT NOT NULL,
        thread_num INTEGER NOT NULL,
        kind       TEXT NOT NULL CHECK (kind IN ('resolve', 'reopen')),
        by         TEXT NOT NULL REFERENCES members(id),
        at         TEXT NOT NULL,
        version    INTEGER NOT NULL,
        FOREIGN KEY (doc_id, thread_num) REFERENCES threads(doc_id, num)
    );
    CREATE INDEX thread_events_thread ON thread_events(doc_id, thread_num, id);
    "#,
    // ---- end ticket 04 ----
    // ---- ticket 05 (actions) — one migration; renumber freely if another ticket's lands first ----
    // v4 — ticket 05: the append-only Action log (`{id, by, at, version, label, intent}` — the
    // label/intent are snapshotted from the declaration in force when the Action was taken) and
    // the per-Document declaration `documents.actions_available` (JSON array of
    // `{id, label, intent}`; NULL = the Vault defaults apply, `[]` = the Document declares none).
    r#"
    CREATE TABLE actions (
        id      INTEGER PRIMARY KEY AUTOINCREMENT,
        doc_id  TEXT NOT NULL REFERENCES documents(id),
        version INTEGER NOT NULL,
        action  TEXT NOT NULL,
        label   TEXT NOT NULL,
        intent  TEXT NOT NULL CHECK (intent IN ('positive', 'neutral', 'negative')),
        by      TEXT NOT NULL REFERENCES members(id),
        at      TEXT NOT NULL
    );
    CREATE INDEX actions_doc ON actions(doc_id, id);
    ALTER TABLE documents ADD COLUMN actions_available TEXT;
    "#,
    // ---- end ticket 05 ----
    // ---- CMD-23: Member settings and Devices ----
    // v5 — CMD-23: a Device is one place a Member uses annotary (`web` is every browser, an
    // iPhone / iPad keeps a 26-character Crockford id); keyed by (member, id) so one Member's id
    // never touches another's row. `tokens` / `sessions` remember the Device they were last used
    // from (what Forget revokes). Settings: one value per Member (`member_settings`), the All
    // devices value (`all_device_settings`) and each Device's own value (`device_settings`,
    // `value` NULL = a tombstone: "follow All devices, as of `stamp`"). Values are JSON, stamps
    // the hybrid logical clock strings of `settings.rs`. Every Member who has signed in to a page
    // already has the Web Device.
    r#"
    CREATE TABLE devices (
        member_id    TEXT NOT NULL REFERENCES members(id),
        id           TEXT NOT NULL,
        name         TEXT NOT NULL,
        kind         TEXT NOT NULL CHECK (kind IN ('iphone', 'ipad', 'web', 'cli')),
        created_at   TEXT NOT NULL,
        last_seen_at TEXT,
        forgotten_at TEXT,
        PRIMARY KEY (member_id, id)
    );
    ALTER TABLE tokens ADD COLUMN device_id TEXT;
    ALTER TABLE sessions ADD COLUMN device_id TEXT;
    CREATE TABLE member_settings (
        member_id TEXT NOT NULL REFERENCES members(id),
        key       TEXT NOT NULL,
        value     TEXT NOT NULL,
        stamp     TEXT NOT NULL,
        PRIMARY KEY (member_id, key)
    );
    CREATE TABLE all_device_settings (
        member_id TEXT NOT NULL REFERENCES members(id),
        key       TEXT NOT NULL,
        value     TEXT NOT NULL,
        stamp     TEXT NOT NULL,
        PRIMARY KEY (member_id, key)
    );
    CREATE TABLE device_settings (
        member_id TEXT NOT NULL,
        device_id TEXT NOT NULL,
        key       TEXT NOT NULL,
        value     TEXT,
        stamp     TEXT NOT NULL,
        PRIMARY KEY (member_id, device_id, key),
        FOREIGN KEY (member_id, device_id) REFERENCES devices(member_id, id)
    );
    INSERT INTO devices(member_id, id, name, kind, created_at, last_seen_at)
        SELECT member_id, 'web', 'Web', 'web', MIN(created_at), MAX(COALESCE(last_seen_at, created_at))
        FROM sessions GROUP BY member_id;
    UPDATE sessions SET device_id = 'web';
    "#,
    // ---- end CMD-23 ----
    // ---- Member avatars ----
    // v6 — a Member's avatar: the image and an optional static fallback (shown under reduced
    // motion), each a content-addressed blob with the type the server read from its bytes. One row
    // per Member that has one; clearing deletes the row (the events log keeps the history).
    r#"
    CREATE TABLE member_avatars (
        member_id   TEXT PRIMARY KEY REFERENCES members(id),
        hash        TEXT NOT NULL,
        type        TEXT NOT NULL,
        size        INTEGER NOT NULL,
        static_hash TEXT,
        static_type TEXT,
        static_size INTEGER,
        set_at      TEXT NOT NULL,
        set_by      TEXT NOT NULL REFERENCES members(id)
    );
    CREATE INDEX member_avatars_hash ON member_avatars(hash);
    CREATE INDEX member_avatars_static ON member_avatars(static_hash);
    "#,
    // ---- end Member avatars ----
    // ---- Markup ----
    // v7 — a Markup: a drawing a Member made over the rendered Document in the app, kept on one
    // Comment as two content-addressed blobs (a PNG of the marked region with the ink on it, and
    // the strokes as JSON in the PNG's pixel coordinates). At most one per Comment; deleting the
    // Comment deletes the row and the GC takes the blobs.
    r#"
    CREATE TABLE comment_markups (
        doc_id       TEXT NOT NULL,
        thread_num   INTEGER NOT NULL,
        comment_num  INTEGER NOT NULL,
        image_hash   TEXT NOT NULL,
        image_size   INTEGER NOT NULL,
        width        INTEGER NOT NULL,
        height       INTEGER NOT NULL,
        strokes_hash TEXT NOT NULL,
        strokes_size INTEGER NOT NULL,
        PRIMARY KEY (doc_id, thread_num, comment_num),
        FOREIGN KEY (doc_id, thread_num, comment_num) REFERENCES comments(doc_id, thread_num, num)
    );
    CREATE INDEX comment_markups_image ON comment_markups(doc_id, image_hash);
    CREATE INDEX comment_markups_strokes ON comment_markups(doc_id, strokes_hash);
    "#,
    // ---- end Markup ----
    // ---- Questions ----
    // v8 — Questions (`docs/dev/questions.md`). `versions.questions` is the JSON the pusher
    // computed from the decisions table (`annotary_renderer::questions::to_json`); NULL for a
    // Version older than this migration, computed on first read. `threads.question` is the key of
    // the Document Question a Thread is about; `threads.options` the labels (JSON) of a Question
    // asked on the Thread itself. `answers` is append-only: a Member's current Answer for a key is
    // their latest row (`option` NULL = withdrawn); `digest` is the Question's on the Version
    // answered (NULL for a Thread's Question), for the `changed` flag.
    r#"
    ALTER TABLE versions ADD COLUMN questions TEXT;
    ALTER TABLE threads ADD COLUMN question TEXT;
    ALTER TABLE threads ADD COLUMN options TEXT;
    CREATE TABLE answers (
        seq       INTEGER PRIMARY KEY AUTOINCREMENT,
        doc_id    TEXT NOT NULL REFERENCES documents(id),
        key       TEXT NOT NULL,
        member_id TEXT NOT NULL REFERENCES members(id),
        option    TEXT,
        version   INTEGER NOT NULL,
        digest    TEXT,
        at        TEXT NOT NULL
    );
    CREATE INDEX answers_doc ON answers(doc_id, key, member_id, seq);
    "#,
    // ---- end Questions ----
    // ---- HTML sites (ADR 0003) ----
    // v9 — a Document is Markdown or a static HTML site (`documents.kind`); a site Version names
    // its entry file (`versions.entry_path`; its `md_hash` is that file's blob). Threads gain the
    // `html_pin` / `html_page` Subjects: SQLite cannot alter a CHECK, so `threads` is rebuilt with
    // every row (copied out, dropped, re-created, copied back: the rows the drop orphaned are
    // re-parented before commit, which `defer_foreign_keys` waits for). `answers.note` holds the
    // words of an Answer (Other…). `content_sessions` are the short-lived capabilities behind
    // `/s/{token}/…` (the token's sha256 at rest).
    r#"
    PRAGMA defer_foreign_keys = ON;
    ALTER TABLE documents ADD COLUMN kind TEXT NOT NULL DEFAULT 'markdown' CHECK (kind IN ('markdown', 'site'));
    ALTER TABLE versions ADD COLUMN entry_path TEXT;
    ALTER TABLE answers ADD COLUMN note TEXT;
    CREATE TABLE threads_v8_rows AS SELECT * FROM threads;
    DROP TABLE threads;
    CREATE TABLE threads (
        doc_id           TEXT NOT NULL REFERENCES documents(id),
        num              INTEGER NOT NULL,
        subject          TEXT NOT NULL CHECK (subject IN ('span', 'document', 'asset', 'html_pin', 'html_page')),
        anchor           TEXT,
        created_by       TEXT NOT NULL REFERENCES members(id),
        created_at       TEXT NOT NULL,
        created_version  INTEGER NOT NULL,
        resolved_by      TEXT REFERENCES members(id),
        resolved_at      TEXT,
        resolved_version INTEGER,
        question         TEXT,
        options          TEXT,
        PRIMARY KEY (doc_id, num)
    );
    INSERT INTO threads(doc_id, num, subject, anchor, created_by, created_at, created_version,
                        resolved_by, resolved_at, resolved_version, question, options)
        SELECT doc_id, num, subject, anchor, created_by, created_at, created_version,
               resolved_by, resolved_at, resolved_version, question, options FROM threads_v8_rows;
    DROP TABLE threads_v8_rows;
    CREATE TABLE content_sessions (
        token_hash TEXT PRIMARY KEY,
        doc_id     TEXT NOT NULL REFERENCES documents(id),
        version    INTEGER NOT NULL,
        member_id  TEXT NOT NULL REFERENCES members(id),
        expires_at TEXT NOT NULL
    );
    CREATE INDEX content_sessions_expires ON content_sessions(expires_at);
    "#,
    // ---- end HTML sites ----
];

/// The schema version this binary writes.
pub const SCHEMA_VERSION: u32 = MIGRATIONS.len() as u32;

/// Read `PRAGMA user_version`.
pub fn current_version(conn: &Connection) -> Result<u32> {
    Ok(conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as u32)
}

/// Apply every migration newer than the store's version, each in its own transaction.
/// Returns the resulting version.
pub fn migrate(conn: &mut Connection) -> Result<u32> {
    let found = current_version(conn)?;
    if found > SCHEMA_VERSION {
        return Err(StoreError::SchemaTooNew { found, supported: SCHEMA_VERSION });
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(found as usize) {
        let target = i as u32 + 1;
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", target)?;
        tx.commit()?;
    }
    current_version(conn)
}
