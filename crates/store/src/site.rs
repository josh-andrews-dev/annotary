//! Static HTML sites (ADR 0003, `docs/dev/sites.md`): a site Version's manifest lists every file
//! (`{ref, hash, size, type}`), its `md_hash` is the entry file's blob and `entry_path` its ref.
//! This module checks a site's manifest, compares two Versions file by file, places `html_pin` /
//! `html_page` Threads on a new Version, and keeps the short-lived content sessions behind
//! `/s/{token}/…`.

use std::collections::BTreeMap;

use rusqlite::{OptionalExtension, Transaction, params};
use serde_json::{Value, json};

use annotary_sidecar::Anchor;
use annotary_sidecar::anchor::{ANCHORED, ORPHANED, REFINED};

use crate::anchors::Reanchored;
use crate::blobs::BlobStore;
use crate::caps::{ASSET_MAX, SITE_MAX_FILES};
use crate::error::{Result, StoreError};
use crate::manifest::{Validated, check_ref, validate_entries};
use crate::store::Store;
use crate::threads::thread_id;

/// The entry file a site is opened at when none is named.
pub const ENTRY_DEFAULT: &str = "index.html";
/// Paths the server serves itself inside every site (`/s/{token}/_annotary/bridge.js`).
pub const RESERVED_PREFIX: &str = "_annotary/";
/// How long a content session lives.
pub const CONTENT_SESSION_SECS: i64 = 15 * 60;
/// Caps on an HTML Anchor's fields, in characters.
pub const SELECTOR_MAX: usize = 1024;
pub const PIN_TEXT_MAX: usize = 400;
pub const QUOTE_EXACT_MAX: usize = 2000;
pub const QUOTE_AFFIX_MAX: usize = 256;
pub const ROUTE_MAX: usize = 512;
pub const TAG_MAX: usize = 64;

/// A site path: a [`check_ref`] ref whose every segment is a name (no `.`, `..` or empty
/// segment) and that is not under [`RESERVED_PREFIX`].
pub fn check_site_path(r: &str) -> std::result::Result<(), &'static str> {
    check_ref(r)?;
    if r.split('/').any(|s| s.is_empty() || s == "." || s == "..") {
        return Err("must stay inside the site (no '.', '..', or empty segments)");
    }
    if r.starts_with(RESERVED_PREFIX) {
        return Err("is inside _annotary/, which is reserved by Annotary");
    }
    if r.len() > 1024 {
        return Err("is longer than 1024 bytes");
    }
    Ok(())
}

/// Whether a content type is an HTML page.
pub fn is_html_type(t: &str) -> bool {
    t.split(';').next().is_some_and(|m| m.trim().eq_ignore_ascii_case("text/html"))
}

fn entries(manifest: &Value) -> impl Iterator<Item = &Value> {
    manifest.as_array().into_iter().flatten()
}

fn str_of<'a>(e: &'a Value, k: &str) -> Option<&'a str> {
    e.get(k).and_then(Value::as_str)
}

/// `ref → hash` of a site manifest.
pub fn file_hashes(manifest: &Value) -> BTreeMap<String, String> {
    entries(manifest).filter_map(|e| Some((str_of(e, "ref")?.to_string(), str_of(e, "hash")?.to_string()))).collect()
}

/// The manifest entry for `path`.
pub fn entry_for<'a>(manifest: &'a Value, path: &str) -> Option<&'a Value> {
    entries(manifest).find(|e| str_of(e, "ref") == Some(path))
}

/// The HTML pages of a site manifest, in path order.
pub fn pages(manifest: &Value) -> Vec<String> {
    let mut out: Vec<String> = entries(manifest)
        .filter(|e| str_of(e, "type").is_some_and(is_html_type))
        .filter_map(|e| str_of(e, "ref").map(str::to_string))
        .collect();
    out.sort();
    out
}

/// Check and normalize a site commit's manifest: at most [`SITE_MAX_FILES`] files, each a
/// [`check_site_path`], none missing, every blob present and within the caps; `entry_path` an
/// HTML file of the manifest whose blob is `md_hash`.
pub fn validate(blobs: &BlobStore, md_hash: &str, entry_path: &str, manifest: &Value) -> Result<Validated> {
    let invalid = |m: String| StoreError::InvalidManifest(m);
    let list = manifest.as_array().ok_or_else(|| invalid("manifest must be an array".into()))?;
    if list.len() > SITE_MAX_FILES {
        return Err(StoreError::TooLarge {
            what: format!("the site's file count ({})", list.len()),
            size: list.len() as u64,
            max: SITE_MAX_FILES as u64,
        });
    }
    for (i, e) in list.iter().enumerate() {
        let r = str_of(e, "ref").ok_or_else(|| invalid(format!("manifest[{i}] has no `ref`")))?;
        check_site_path(r).map_err(|why| invalid(format!("site file {r:?} {why}")))?;
        if e.get("missing").and_then(Value::as_bool) == Some(true) {
            return Err(invalid(format!("site file {r:?} is missing; a site must include all of its files")));
        }
        if e.get("via").is_some_and(|v| !v.is_null()) {
            return Err(invalid(format!("site file {r:?}: `via` is for Markdown Assets")));
        }
    }
    check_site_path(entry_path).map_err(|why| invalid(format!("entry {entry_path:?} {why}")))?;
    let v = validate_entries(blobs, manifest)?;
    let entry = entry_for(&v.manifest, entry_path)
        .ok_or_else(|| invalid(format!("entry {entry_path:?} is not a file in the site")))?;
    if !str_of(entry, "type").is_some_and(is_html_type) {
        return Err(invalid(format!("entry {entry_path:?} is not an HTML page")));
    }
    if str_of(entry, "hash") != Some(md_hash) {
        return Err(invalid(format!("md_hash does not match the entry file {entry_path:?}")));
    }
    let size = blobs.size(md_hash)?.ok_or_else(|| StoreError::BlobMissing(md_hash.to_string()))?;
    if size > ASSET_MAX {
        return Err(StoreError::TooLarge { what: format!("the entry {entry_path}"), size, max: ASSET_MAX });
    }
    Ok(v)
}

/// Ticket 17's rule for a site, file by file: every file that changed between `base` and `head`
/// (added, removed or edited) stands in `new` as it stands on the head.
pub fn contains_head(base: &Value, head: &Value, new: &Value) -> bool {
    let (b, h, n) = (file_hashes(base), file_hashes(head), file_hashes(new));
    let paths: std::collections::BTreeSet<&String> = b.keys().chain(h.keys()).collect();
    paths.into_iter().all(|p| b.get(p) == h.get(p) || n.get(p) == h.get(p))
}

/// The file-level comparison of two site Versions (`GET …/diff` for a site):
/// `{added, removed, changed, unchanged_count, pages: [{path, status}]}`.
pub fn diff(from: &Value, to: &Value) -> Value {
    let (a, b) = (file_hashes(from), file_hashes(to));
    let mut added = Vec::new();
    let mut removed = Vec::new();
    let mut changed = Vec::new();
    let mut unchanged = 0usize;
    for (p, h) in &b {
        match a.get(p) {
            None => added.push(p.clone()),
            Some(old) if old != h => changed.push(p.clone()),
            Some(_) => unchanged += 1,
        }
    }
    for p in a.keys() {
        if !b.contains_key(p) {
            removed.push(p.clone());
        }
    }
    let mut page_paths: Vec<String> = pages(from).into_iter().chain(pages(to)).collect();
    page_paths.sort();
    page_paths.dedup();
    let pages: Vec<Value> = page_paths
        .iter()
        .map(|p| {
            let status = if added.contains(p) {
                "added"
            } else if removed.contains(p) {
                "removed"
            } else if changed.contains(p) {
                "changed"
            } else {
                "unchanged"
            };
            json!({ "path": p, "status": status })
        })
        .collect();
    json!({ "added": added, "removed": removed, "changed": changed, "unchanged_count": unchanged, "pages": pages })
}

// ---------------------------------------------------------------- page text and HTML anchors

/// The visible text of an HTML page, whitespace collapsed: tags dropped, `script`, `style`,
/// `template` and `noscript` left out, comments skipped, the common entities decoded. A pure
/// approximation of what the bridge reads from the DOM, enough to find a quote again.
pub fn page_text(html: &str) -> String {
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut out = String::with_capacity(html.len() / 2);
    let mut i = 0;
    let mut last = 0;
    let push = |out: &mut String, s: &str| out.push_str(&decode_entities(s));
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        push(&mut out, &html[last..i]);
        out.push(' ');
        if lower[i..].starts_with("<!--") {
            i = lower[i..].find("-->").map(|j| i + j + 3).unwrap_or(bytes.len());
        } else {
            let end = lower[i..].find('>').map(|j| i + j + 1).unwrap_or(bytes.len());
            let tag: String =
                lower[i + 1..end.min(lower.len())].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
            i = end;
            if ["script", "style", "template", "noscript"].contains(&tag.as_str()) {
                let close = format!("</{tag}");
                i = lower[i..].find(&close).map(|j| i + j).unwrap_or(bytes.len());
                i = lower[i..].find('>').map(|j| i + j + 1).unwrap_or(bytes.len());
            }
        }
        last = i;
    }
    if last < html.len() {
        push(&mut out, &html[last..]);
    }
    collapse(&out)
}

/// Collapse runs of whitespace to one space and trim.
pub fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn decode_entities(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    s.replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The `#id` a selector ends on (its last id simple selector), if any.
fn selector_id(selector: &str) -> Option<&str> {
    let i = selector.rfind('#')?;
    let id: &str = &selector[i + 1..];
    let end = id.find(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_')).unwrap_or(id.len());
    (end > 0).then(|| &id[..end])
}

/// Whether the element a selector names plausibly still exists in `html`: its id is there (for
/// a selector with one), else an element of its tag.
fn element_present(html_lower: &str, selector: Option<&str>, tag: Option<&str>) -> bool {
    if let Some(id) = selector.and_then(selector_id) {
        let id = id.to_ascii_lowercase();
        return [format!("id=\"{id}\""), format!("id='{id}'"), format!("id={id}")]
            .iter()
            .any(|needle| html_lower.contains(needle.as_str()));
    }
    match tag {
        Some(t) if !t.is_empty() => html_lower.contains(&format!("<{}", t.to_ascii_lowercase())),
        _ => true,
    }
}

/// Where an HTML Anchor stands on the new Version: `(status, path)`. A gone page orphans it; a
/// page Thread is anchored while its page exists; a pin on an unchanged file keeps its status;
/// otherwise the element (its id or tag, with its text) anchors it, the TextQuoteSelector's
/// `exact` alone refines it, and nothing orphans it. Orphaned is sticky.
pub fn place_html(
    anchor: &Anchor,
    manifest_n: &Value,
    manifest_n1: &Value,
    read: &dyn Fn(&str) -> Option<String>,
) -> (&'static str, Option<String>) {
    if anchor.is_orphaned() {
        return (ORPHANED, None);
    }
    let Some(path) = anchor.current.path.clone().or_else(|| anchor.original.path.clone()) else {
        return (ORPHANED, None);
    };
    let (old, new) = (file_hashes(manifest_n), file_hashes(manifest_n1));
    let Some(new_hash) = new.get(&path) else { return (ORPHANED, None) };
    let o = &anchor.original;
    let is_pin = o.selector.is_some() || o.quote.is_some() || o.text.is_some();
    if !is_pin {
        return (ANCHORED, Some(path));
    }
    if old.get(&path) == Some(new_hash) {
        let kept = if anchor.current.status.as_deref() == Some(REFINED) { REFINED } else { ANCHORED };
        return (kept, Some(path));
    }
    let Some(html) = read(new_hash) else { return (ORPHANED, None) };
    let text = page_text(&html);
    let lower = html.to_ascii_lowercase();
    // The element's own text, else the pinned quote: a pin with neither is found by its element.
    let pin_text = o.text.as_deref().or(o.quote.as_ref().map(|q| q.exact.as_str())).map(collapse).unwrap_or_default();
    let element = element_present(&lower, o.selector.as_deref(), o.tag_name.as_deref());
    if element && (pin_text.is_empty() || text.contains(&pin_text)) {
        return (ANCHORED, Some(path));
    }
    if let Some(q) = &o.quote {
        let exact = collapse(&q.exact);
        if !exact.is_empty() && text.contains(&exact) {
            return (REFINED, Some(path));
        }
    }
    (ORPHANED, None)
}

/// Place every HTML Thread of a site on the new Version `number` (inside the push transaction,
/// after its row): `Anchor::record_html` and the row rewritten. The server always computes them;
/// a site push carries no placements.
pub(crate) fn apply_on_push(
    tx: &Transaction,
    blobs: &BlobStore,
    doc_id: &str,
    number: u32,
    manifest_n: &Value,
    manifest_n1: &Value,
) -> Result<Reanchored> {
    let mut threads: Vec<(u32, Option<Anchor>)> = Vec::new();
    {
        let mut stmt = tx.prepare("SELECT num, anchor FROM threads WHERE doc_id = ?1 ORDER BY num")?;
        for row in stmt.query_map([doc_id], |r| Ok((r.get::<_, i64>(0)? as u32, r.get::<_, Option<String>>(1)?)))? {
            let (num, anchor) = row?;
            threads.push((num, anchor.map(|a| serde_json::from_str::<Anchor>(&a)).transpose()?));
        }
    }
    let mut summary = Reanchored { total: threads.len() as u32, ..Default::default() };
    let read = |h: &str| blobs.read(h).ok().flatten().map(|b| String::from_utf8_lossy(&b).into_owned());
    for (num, anchor) in threads.iter_mut() {
        let Some(a) = anchor.as_mut().filter(|a| a.is_html()) else {
            summary.anchored += 1;
            continue;
        };
        let before = a.current.status.clone().unwrap_or_else(|| ANCHORED.into());
        let (status, path) = place_html(a, manifest_n, manifest_n1, &read);
        a.record_html(number, status, path);
        summary.computed += 1;
        match status {
            REFINED => summary.refined += 1,
            ORPHANED => summary.orphaned += 1,
            _ => summary.anchored += 1,
        }
        if before != status {
            summary.changed.push((thread_id(*num), status.to_string()));
        }
        tx.execute(
            "UPDATE threads SET anchor = ?1 WHERE doc_id = ?2 AND num = ?3",
            params![serde_json::to_string(a)?, doc_id, *num as i64],
        )?;
    }
    Ok(summary)
}

// ---------------------------------------------------------------- content sessions

/// A content session: a capability to read one Version's files at `/s/{token}/…`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ContentSession {
    pub doc_id: String,
    pub version: u32,
    pub member_id: String,
    pub expires_at: String,
}

/// A freshly made session: the token (shown once, only its sha256 kept) and when it ends.
#[derive(Clone, Debug)]
pub struct NewContentSession {
    pub token: String,
    pub expires_at: String,
}

/// Content tokens: 32 base62 characters (190 bits), never a Token or a session id.
pub fn is_content_token(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_alphanumeric())
}

fn in_secs(secs: i64) -> String {
    let now = jiff::Timestamp::now();
    crate::time::format(now.checked_add(jiff::SignedDuration::from_secs(secs)).unwrap_or(now))
}

impl Store {
    /// Make a content session for Version `version` of `doc_id` on behalf of `member_id` (the
    /// caller checked `read`). Expired sessions are swept on the way.
    pub fn create_content_session(&self, member_id: &str, doc_id: &str, version: u32) -> Result<NewContentSession> {
        let token = crate::ids::random_base62(32);
        let hash = crate::token::hash(&token);
        let expires_at = in_secs(CONTENT_SESSION_SECS);
        self.tx(|tx| {
            let exists: Option<i64> = tx
                .query_row(
                    "SELECT number FROM versions WHERE doc_id = ?1 AND number = ?2",
                    params![doc_id, version as i64],
                    |r| r.get(0),
                )
                .optional()?;
            if exists.is_none() {
                return Err(StoreError::VersionNotFound { doc: doc_id.to_string(), number: version });
            }
            tx.execute("DELETE FROM content_sessions WHERE expires_at < ?1", [crate::time::now()])?;
            tx.execute(
                "INSERT INTO content_sessions(token_hash, doc_id, version, member_id, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![hash, doc_id, version as i64, member_id, expires_at],
            )?;
            Ok(())
        })?;
        Ok(NewContentSession { token, expires_at })
    }

    /// The live session a token names: unknown, malformed or expired ⇒ `None`. A read only.
    pub fn content_session(&self, token: &str) -> Result<Option<ContentSession>> {
        if !is_content_token(token) {
            return Ok(None);
        }
        let hash = crate::token::hash(token);
        let row = self
            .conn()
            .query_row(
                "SELECT doc_id, version, member_id, expires_at FROM content_sessions WHERE token_hash = ?1",
                [hash],
                |r| {
                    Ok(ContentSession {
                        doc_id: r.get(0)?,
                        version: r.get::<_, i64>(1)? as u32,
                        member_id: r.get(2)?,
                        expires_at: r.get(3)?,
                    })
                },
            )
            .optional()?;
        Ok(row.filter(|s| s.expires_at.as_str() > crate::time::now().as_str()))
    }

    /// Remove expired content sessions (housekeeping). Answers how many went.
    pub fn sweep_content_sessions(&self) -> Result<usize> {
        // No event: a session is a cache of a read right, not part of the record.
        self.tx(|tx| Ok(tx.execute("DELETE FROM content_sessions WHERE expires_at < ?1", [crate::time::now()])?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(files: &[(&str, &str, &str)]) -> Value {
        Value::Array(files.iter().map(|(r, h, t)| json!({"ref": r, "hash": h, "type": t})).collect())
    }

    // spec: S51-02
    #[test]
    fn site_paths_stay_inside_the_site() {
        for ok in ["index.html", "css/site.css", "a b/c.png", "_vendor/x.css"] {
            check_site_path(ok).unwrap_or_else(|e| panic!("{ok}: {e}"));
        }
        for bad in ["../x.html", "a/../b.html", "./a.html", "a//b", "/abs.html", "a\\b", "_annotary/bridge.js", ""] {
            assert!(check_site_path(bad).is_err(), "{bad:?}");
        }
    }

    // spec: S51-11
    #[test]
    fn diff_lists_files_and_pages() {
        let a = m(&[("index.html", "h1", "text/html"), ("about.html", "h2", "text/html"), ("a.css", "c1", "text/css")]);
        let b =
            m(&[("index.html", "h1", "text/html"), ("about.html", "h3", "text/html"), ("new.html", "h4", "text/html")]);
        let d = diff(&a, &b);
        assert_eq!(d["added"], json!(["new.html"]));
        assert_eq!(d["removed"], json!(["a.css"]));
        assert_eq!(d["changed"], json!(["about.html"]));
        assert_eq!(d["unchanged_count"], json!(1));
        assert_eq!(
            d["pages"],
            json!([
                {"path": "about.html", "status": "changed"},
                {"path": "index.html", "status": "unchanged"},
                {"path": "new.html", "status": "added"}
            ])
        );
    }

    // spec: S51-02
    #[test]
    fn containment_is_file_by_file() {
        let base = m(&[("index.html", "a", "text/html"), ("x.css", "x", "text/css")]);
        let head = m(&[("index.html", "b", "text/html"), ("x.css", "x", "text/css")]);
        let keeps = m(&[("index.html", "b", "text/html"), ("x.css", "y", "text/css")]);
        let loses = m(&[("index.html", "c", "text/html"), ("x.css", "y", "text/css")]);
        assert!(contains_head(&base, &head, &keeps));
        assert!(!contains_head(&base, &head, &loses));
    }

    #[test]
    fn page_text_skips_markup_scripts_and_styles() {
        let html = "<html><head><style>p{}</style><script>var x = '<p>';</script></head>\
                    <body><!-- note --><h1 id=\"t\">Hello &amp; welcome</h1><p>Second\n  line</p></body></html>";
        assert_eq!(page_text(html), "Hello & welcome Second line");
    }

    // spec: S51-10
    #[test]
    fn html_pins_are_anchored_refined_or_orphaned() {
        let orig = annotary_sidecar::Placement {
            path: Some("index.html".into()),
            selector: Some("#hero > h1".into()),
            tag_name: Some("h1".into()),
            text: Some("Ship faster".into()),
            quote: Some(annotary_sidecar::TextQuote { exact: "faster".into(), prefix: None, suffix: None }),
            ..Default::default()
        };
        let a = Anchor::new_html(1, orig);
        let v1 = m(&[("index.html", "h1", "text/html")]);
        let pages: std::collections::HashMap<&str, &str> = [
            ("h1", "<div id=hero><h1>Ship faster</h1></div>"),
            ("h2", "<section id=\"hero\"><h1>Ship faster</h1><p>new</p></section>"),
            ("h3", "<main><h2>We ship faster now</h2></main>"),
            ("h4", "<main><h2>Gone</h2></main>"),
        ]
        .into_iter()
        .collect();
        let read = |h: &str| pages.get(h).map(|s| s.to_string());
        let at = |hash: &str| place_html(&a, &v1, &m(&[("index.html", hash, "text/html")]), &read);
        assert_eq!(at("h1"), (ANCHORED, Some("index.html".into())));
        assert_eq!(at("h2"), (ANCHORED, Some("index.html".into())));
        assert_eq!(at("h3"), (REFINED, Some("index.html".into())));
        assert_eq!(at("h4"), (ORPHANED, None));
        assert_eq!(place_html(&a, &v1, &m(&[("other.html", "h1", "text/html")]), &read), (ORPHANED, None));
        // Orphaned is sticky: a later Version with the text back does not revive it.
        let mut gone = a.clone();
        gone.record_html(2, ORPHANED, None);
        assert_eq!(place_html(&gone, &v1, &m(&[("index.html", "h2", "text/html")]), &read).0, ORPHANED);
        // A page Thread follows its page.
        let page =
            Anchor::new_html(1, annotary_sidecar::Placement { path: Some("index.html".into()), ..Default::default() });
        assert_eq!(place_html(&page, &v1, &m(&[("index.html", "h4", "text/html")]), &read).0, ANCHORED);
    }
}
