//! A blob removed inside a commit's transaction, before its blob check (where a sweep holding the
//! same guard would be): the commit refuses with `blob_missing` and writes no Version.
//! Lives in its own test binary because `fail` failpoints are process-global.

use annotary::testing::TestServer;
use annotary_store::{PushInput, StoreError};

fn remove_on_commit(path: std::path::PathBuf) {
    fail::cfg_callback("docs.before_commit_tx", move || {
        let _ = std::fs::remove_file(&path);
    })
    .unwrap();
}

// spec: S62-03
#[test]
fn a_blob_removed_just_before_the_commit_is_refused_inside_it() {
    let ts = TestServer::start();
    let vault = ts.store.vault_by_name("notes").unwrap().unwrap();
    let (h, _) = ts.store.put_blob(b"# going\n").unwrap();

    remove_on_commit(ts.store.blobs().path(&h));
    let created = ts.store.create_document(&ts.owner_id, &vault.id, PushInput::new("gone", h.clone()));
    fail::remove("docs.before_commit_tx");
    assert!(matches!(&created, Err(StoreError::BlobMissing(m)) if *m == h), "{created:?}");
    assert!(
        ts.store.list_documents(&annotary_store::model::DocFilter::default()).unwrap().0.is_empty(),
        "no Document was written"
    );

    // A push onto an existing Document is checked the same way.
    let (first, _) = ts.store.put_blob(b"# kept\n").unwrap();
    let doc = ts.store.create_document(&ts.owner_id, &vault.id, PushInput::new("kept", first)).unwrap();
    let (next, _) = ts.store.put_blob(b"# kept, v2\n").unwrap();
    remove_on_commit(ts.store.blobs().path(&next));
    let pushed = ts.store.push_version(&ts.owner_id, &doc.id, PushInput::new("kept", next.clone()));
    fail::remove("docs.before_commit_tx");
    assert!(matches!(&pushed, Err(StoreError::BlobMissing(m)) if *m == next), "{pushed:?}");
    assert_eq!(ts.store.document(&doc.id).unwrap().unwrap().head.number, 1, "no Version was written");
}
