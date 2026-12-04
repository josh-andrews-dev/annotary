//! Static HTML sites' content origin (ADR 0003, `docs/dev/sites.md`).
//!
//! | route | right | what |
//! |---|---|---|
//! | `POST /api/v1/docs/{id}/content-session {version?}` | read | a 15-minute capability for one site Version: `{token, base_url, entry_url, review_entry_url, expires_at, version, entry_path, sandbox_url}` (only `sha256(token)` is stored); a Markdown Document is 409 `not_a_site` |
//! | `GET`/`HEAD /s/{token}/{*path}` | the token | one file of that Version's manifest; `/s/{token}/` redirects to the entry; `?review=1` on a page injects the review bridge; anything else is 404 (unknown, expired or malformed token, a path outside the manifest) and other methods 405 |
//! | `GET /s/{token}/_annotary/bridge.js` | the token | the bridge and its storage / history shim (`ui/site_shim.js` + `ui/site_bridge.js`) |
//! | `GET /sandbox/health` | none | `{ok: true}` (the sandbox listener only) |
//!
//! Every answer of these routes carries `nosniff`, `Referrer-Policy: no-referrer`,
//! `Cache-Control: private, no-store` and `Access-Control-Allow-Origin: *` (an opaque-origin page
//! loads its ES modules and `fetch`es its own files with CORS). A page carries
//! [`page_csp`]: `sandbox allow-scripts allow-forms` (never `allow-same-origin`, so the page has
//! an opaque origin and no storage), and every fetch is limited to this token's prefix; any other
//! file carries `sandbox; default-src 'none'`. These routes read no cookie and take no `Auth`: the
//! token is the whole capability. With `serve --sandbox-port`, they live on their own loopback
//! listener ([`router`]), which serves nothing else; without it they are mounted on the main
//! router, with the same headers.

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use serde::Deserialize;
use serde_json::{Value, json};

use annotary_store::site::NewContentSession;
use annotary_store::{DocKind, Grant, Right};

use super::app::AppState;
use super::auth::Auth;
use super::docs::load_doc;
use super::error::ApiError;

/// The bridge a review page loads, the shim first so it runs before any page script.
pub const BRIDGE_JS: &str = concat!(include_str!("ui/site_shim.js"), "\n", include_str!("ui/site_bridge.js"));
/// The bridge's path under a token's prefix.
pub const BRIDGE_PATH: &str = "_annotary/bridge.js";
/// The CSP of every answer that is not a site page.
pub const FILE_CSP: &str = "sandbox; default-src 'none'";

/// Where the sandbox answers: its public origin (`--sandbox-url`) and whether it has its own
/// listener (`--sandbox-port`; then the main router does not mount `/s/`).
#[derive(Clone, Debug, Default)]
pub struct SandboxSettings {
    pub url: Option<String>,
    pub separate: bool,
}

/// The content routes, for the main router (no sandbox listener) or the sandbox's own.
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/s/{token}", get(redirect_root))
        .route("/s/{token}/", get(redirect_root))
        .route("/s/{token}/{*path}", get(file))
        .layer(axum::middleware::from_fn(guard))
}

/// The sandbox listener's whole router: the content routes, `/sandbox/health`, and a 404 for
/// everything else (never the API, the sign-in page or a web page).
pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(routes())
        .route("/sandbox/health", get(|| async { Json(json!({ "ok": true })) }))
        .fallback(|| async { not_found() })
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

/// GET and HEAD only (405 otherwise); every answer gets the security headers.
async fn guard(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    if req.method() != Method::GET && req.method() != Method::HEAD {
        let mut r = (StatusCode::METHOD_NOT_ALLOWED, "405 method not allowed\n").into_response();
        r.headers_mut().insert(header::ALLOW, HeaderValue::from_static("GET, HEAD"));
        return with_security(r);
    }
    with_security(next.run(req).await)
}

async fn security_headers(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    with_security(next.run(req).await)
}

fn with_security(mut r: Response) -> Response {
    let h = r.headers_mut();
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    h.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(FILE_CSP));
    h.remove(header::SET_COOKIE);
    r
}

fn not_found() -> Response {
    (StatusCode::NOT_FOUND, [(header::CONTENT_TYPE, "text/plain; charset=utf-8")], "404 not found\n").into_response()
}

/// `scheme://host[:port]` of a URL (`https://x.example.ts.net/a` → `https://x.example.ts.net`).
pub fn origin_of_url(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let host = rest.split(['/', '?', '#']).next()?;
    let ok = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c));
    (ok && (scheme == "http" || scheme == "https")).then(|| format!("{scheme}://{host}"))
}

/// The source expression a page's fetches are limited to: `<origin>/s/<token>/`. With a
/// sandbox URL the origin is that; without one it is the request's `Host` with no scheme (CSP
/// then matches the page's own scheme), refused when it holds anything but host characters.
fn content_source(st: &AppState, headers: &HeaderMap, token: &str) -> Option<String> {
    if let Some(o) = st.sandbox.url.as_deref().and_then(origin_of_url) {
        return Some(format!("{o}/s/{token}/"));
    }
    let host = headers
        .get(header::HOST)
        .and_then(|h| h.to_str().ok())
        .map(str::trim)
        .filter(|h| !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || "-.:[]".contains(c)));
    host.map(|h| format!("{h}/s/{token}/"))
}

/// Who may frame a site page: the app's own origins (its public URL and the URL it serves on;
/// `'self'` when the content shares the app's host).
fn frame_ancestors(st: &AppState) -> String {
    let mut out: Vec<String> = Vec::new();
    if !st.sandbox.separate && st.sandbox.url.is_none() {
        out.push("'self'".into());
    }
    if let Some(p) = st.store.public_url().ok().flatten().as_deref().and_then(origin_of_url) {
        out.push(p);
    }
    if let Some(u) = origin_of_url(&st.url)
        && !out.contains(&u)
    {
        out.push(u);
    }
    out.join(" ")
}

/// The CSP of a site page: an opaque-origin sandbox that may run its own scripts and forms, and
/// reach nothing but its own files under `src` (no network, no other origin, no framing others).
/// Without a source (no usable `Host`), the page loads only what is inline and fetches nothing:
/// `'none'` may not stand beside other sources, so it is the whole of `connect-src` alone.
pub fn page_csp(src: Option<&str>, ancestors: &str) -> String {
    let s = src.map(|s| format!(" {s}")).unwrap_or_default();
    let connect = src.unwrap_or("'none'");
    format!(
        "sandbox allow-scripts allow-forms; default-src 'none'; script-src 'unsafe-inline' 'unsafe-eval'{s}; \
         style-src 'unsafe-inline'{s}; img-src data: blob:{s}; font-src data:{s}; \
         media-src data: blob:{s}; connect-src {connect}; object-src 'none'; frame-src 'none'; \
         worker-src 'none'; manifest-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors {ancestors}"
    )
}

/// The session a token names, when its Member may still read the Document.
fn session(st: &AppState, token: &str) -> Result<Option<(annotary_store::DocumentView, u32)>, ApiError> {
    let Some(s) = st.store.content_session(token)? else { return Ok(None) };
    let Some(m) = st.store.member_by_id(&s.member_id)? else { return Ok(None) };
    if m.is_disabled() {
        return Ok(None);
    }
    let Some(doc) = st.store.document(&s.doc_id)? else { return Ok(None) };
    if doc.kind != DocKind::Site || !Grant::allow(&m.grants, &doc.vault_name, Right::Read) {
        return Ok(None);
    }
    Ok(Some((doc, s.version)))
}

#[derive(Debug, Deserialize, Default)]
pub struct FileQuery {
    pub review: Option<String>,
}

async fn redirect_root(
    State(st): State<AppState>,
    Path(token): Path<String>,
    Query(q): Query<FileQuery>,
) -> Result<Response, ApiError> {
    let Some((doc, n)) = session(&st, &token)? else { return Ok(not_found()) };
    let Some(v) = st.store.version(&doc.id, n)? else { return Ok(not_found()) };
    let entry = v.entry_path.unwrap_or_else(|| annotary_store::site::ENTRY_DEFAULT.into());
    let review = if q.review.as_deref() == Some("1") { "?review=1" } else { "" };
    let to = format!("/s/{token}/{}{review}", pct_path(&entry));
    Ok((StatusCode::FOUND, [(header::LOCATION, to)]).into_response())
}

/// Percent-encode a site path for a URL (each segment; `/` kept).
pub fn pct_path(p: &str) -> String {
    let mut out = String::new();
    for b in p.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

async fn file(
    State(st): State<AppState>,
    headers: HeaderMap,
    Path((token, path)): Path<(String, String)>,
    Query(q): Query<FileQuery>,
) -> Result<Response, ApiError> {
    let Some((doc, n)) = session(&st, &token)? else { return Ok(not_found()) };
    if path == BRIDGE_PATH {
        return Ok(([(header::CONTENT_TYPE, "text/javascript; charset=utf-8")], BRIDGE_JS).into_response());
    }
    // Directories open their index; anything outside the site is not in the manifest anyway,
    // but a `..` / `.` / empty segment is refused before the lookup.
    let mut path = path;
    if path.is_empty() || path.ends_with('/') {
        path.push_str("index.html");
    }
    if annotary_store::site::check_site_path(&path).is_err() {
        return Ok(not_found());
    }
    let Some(v) = st.store.version(&doc.id, n)? else { return Ok(not_found()) };
    let Some(entry) = annotary_store::site::entry_for(&v.manifest, &path) else { return Ok(not_found()) };
    let (Some(hash), Some(ty)) = (entry["hash"].as_str(), entry["type"].as_str()) else { return Ok(not_found()) };
    let Some(bytes) = st.store.read_blob(hash)? else { return Ok(not_found()) };
    let html = annotary_store::site::is_html_type(ty);
    let content_type = if html { "text/html; charset=utf-8".to_string() } else { ty.to_string() };
    let mut r = if html && q.review.as_deref() == Some("1") {
        Response::new(Body::from(inject_bridge(&String::from_utf8_lossy(&bytes), &token)))
    } else {
        Response::new(Body::from(bytes))
    };
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&content_type).unwrap_or(HeaderValue::from_static("application/octet-stream")),
    );
    if html {
        let csp = page_csp(content_source(&st, &headers, &token).as_deref(), &frame_ancestors(&st));
        if let Ok(v) = HeaderValue::from_str(&csp) {
            h.insert(header::CONTENT_SECURITY_POLICY, v);
        }
    }
    Ok(r)
}

/// Put the bridge's script tag first in `<head>` (else right after the doctype / `<html>`, else
/// at the very start), so the shim runs before any of the page's own scripts.
pub fn inject_bridge(html: &str, token: &str) -> String {
    let tag = format!("<script src=\"/s/{token}/{BRIDGE_PATH}\"></script>");
    let lower = html.to_ascii_lowercase();
    // The first `needle` that is the whole tag name (`<head`, never `<header>`), past its `>`.
    let after = |needle: &str| -> Option<usize> {
        let (i, _) = lower
            .match_indices(needle)
            .find(|(i, _)| lower[i + needle.len()..].starts_with(['>', ' ', '\t', '\n', '\r', '\x0c', '/']))?;
        Some(i + lower[i..].find('>')? + 1)
    };
    let at = after("<head").or_else(|| after("<html")).or_else(|| after("<!doctype")).unwrap_or(0);
    format!("{}{tag}{}", &html[..at], &html[at..])
}

#[derive(Debug, Deserialize, Default)]
pub struct SessionBody {
    #[serde(default)]
    pub version: Option<u32>,
}

/// The URLs of a content session: absolute on the sandbox origin when there is one, else
/// relative to the host the caller reached.
pub fn session_json(
    st: &AppState,
    doc: &annotary_store::DocumentView,
    n: u32,
    entry: &str,
    s: &annotary_store::site::NewContentSession,
) -> Value {
    let base = match st.sandbox.url.as_deref() {
        Some(u) => format!("{}/s/{}/", u.trim_end_matches('/'), s.token),
        None => format!("/s/{}/", s.token),
    };
    let entry_url = format!("{base}{}", pct_path(entry));
    json!({
        "token": s.token,
        "doc": doc.id,
        "version": n,
        "entry_path": entry,
        "base_url": base,
        "entry_url": entry_url,
        "review_entry_url": format!("{entry_url}?review=1"),
        "expires_at": s.expires_at,
        "sandbox_url": st.sandbox.url,
    })
}

/// Make a content session for the caller on Version `n` (default head) of a site.
pub fn open_session(
    st: &AppState,
    auth: &Auth,
    doc: &annotary_store::DocumentView,
    n: Option<u32>,
) -> Result<Value, ApiError> {
    if doc.kind != DocKind::Site {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            "not_a_site",
            format!("{} is a Markdown Document", doc.head.name),
        )
        .hint("content sessions serve HTML sites; read Markdown with `annotary pull`"));
    }
    let n = n.unwrap_or(doc.head.number);
    let v =
        st.store.version(&doc.id, n)?.ok_or_else(|| ApiError::not_found(format!("Document {} has no v{n}", doc.id)))?;
    let s = st.store.create_content_session(&auth.0.member_id, &doc.id, n)?;
    let entry = v.entry_path.unwrap_or_else(|| annotary_store::site::ENTRY_DEFAULT.into());
    Ok(session_json(st, doc, n, &entry, &s))
}

/// Sessions the site pages (`view.rs`, `compare.rs`) minted, by (Member, Document, Version). A
/// page reuses one while at least half its life is left, so it renders the same bytes on every
/// request: an embed answer in parts re-renders the page for each part and needs one etag.
#[derive(Default)]
pub struct PageSessions(std::sync::Mutex<std::collections::HashMap<(String, String, u32), NewContentSession>>);

/// [`open_session`] for a page render: the caller's live session on that Version when it has at
/// least half its life left and the store still holds it, else a new one.
pub fn page_session(
    st: &AppState,
    auth: &Auth,
    doc: &annotary_store::DocumentView,
    n: Option<u32>,
) -> Result<Value, ApiError> {
    if doc.kind != DocKind::Site {
        return open_session(st, auth, doc, n);
    }
    let n = n.unwrap_or(doc.head.number);
    let key = (auth.0.member_id.clone(), doc.id.clone(), n);
    let fresh_until = annotary_store::time::format(
        jiff::Timestamp::now() + jiff::SignedDuration::from_secs(annotary_store::site::CONTENT_SESSION_SECS / 2),
    );
    let v =
        st.store.version(&doc.id, n)?.ok_or_else(|| ApiError::not_found(format!("Document {} has no v{n}", doc.id)))?;
    let entry = v.entry_path.unwrap_or_else(|| annotary_store::site::ENTRY_DEFAULT.into());
    let cached = st.page_sessions.0.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned();
    if let Some(s) = cached.filter(|s| s.expires_at > fresh_until)
        && st
            .store
            .content_session(&s.token)?
            .is_some_and(|c| c.member_id == key.0 && c.doc_id == key.1 && c.version == n)
    {
        return Ok(session_json(st, doc, n, &entry, &s));
    }
    let s = st.store.create_content_session(&auth.0.member_id, &doc.id, n)?;
    let now = annotary_store::time::now();
    let mut map = st.page_sessions.0.lock().unwrap_or_else(|e| e.into_inner());
    map.retain(|_, old| old.expires_at > now);
    map.insert(key, s.clone());
    Ok(session_json(st, doc, n, &entry, &s))
}

pub async fn create(
    State(st): State<AppState>,
    auth: Auth,
    Path(id): Path<String>,
    body: axum::body::Bytes,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let doc = load_doc(&st, &id)?;
    auth.require_right(&doc.vault_name, Right::Read)?;
    // The body is optional: no body (or `{}`) is the head.
    let body: SessionBody = if body.iter().all(u8::is_ascii_whitespace) {
        SessionBody::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| ApiError::invalid(format!("bad JSON body: {e}")))?
    };
    Ok((StatusCode::CREATED, Json(open_session(&st, &auth, &doc, body.version)?)))
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: S51-06
    #[test]
    fn a_page_csp_without_a_source_fetches_nothing_and_stays_valid() {
        let with = page_csp(Some("h.example.com/s/t/"), "'self'");
        assert!(with.contains("script-src 'unsafe-inline' 'unsafe-eval' h.example.com/s/t/;"), "{with}");
        assert!(with.contains("connect-src h.example.com/s/t/;"), "{with}");
        let without = page_csp(None, "'self'");
        assert!(without.contains("connect-src 'none';"), "{without}");
        assert!(without.contains("script-src 'unsafe-inline' 'unsafe-eval';"), "{without}");
        // `'none'` never stands beside another source in one directive.
        for d in without.split(';').map(str::trim) {
            let parts: Vec<&str> = d.split_whitespace().collect();
            assert!(!(parts.contains(&"'none'") && parts.len() > 2), "{d}");
        }
    }
}
