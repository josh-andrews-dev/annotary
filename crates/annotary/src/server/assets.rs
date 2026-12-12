//! `GET /a/{hash}[?derivative=1]` — every Asset a Version references, at a stable URL, with the
//! content type its manifest entry recorded (a derivative is sniffed: PNG or JPEG). This is the
//! URL the web UI (ticket 10) uses for inline media and new-tab links. Content-addressed ⇒
//! immutable ⇒ cached forever. `?derivative=1` serves the web-safe derivative when the entry
//! has one, else the original. Needs `read` on some Vault (like `/api/v1/blobs/{hash}`;
//! ticket 10/12 add the browser cookie to `Auth`).

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use annotary_store::Right;

use super::app::AppState;
use super::auth::Auth;
use super::blobs::require_any_right;
use super::error::ApiError;
use crate::assets::types::{Kind, by_content_type, sniff_derivative_type};

/// What `/a/{hash}` sends with every Asset that may open as a page: no script, no requests, an
/// opaque origin.
pub const ASSET_CSP: &str = "sandbox; default-src 'none'; style-src 'unsafe-inline'";

#[derive(Debug, Deserialize, Default)]
pub struct AssetQuery {
    /// `1`/`true` = the web-safe derivative when there is one.
    pub derivative: Option<String>,
}

pub async fn get(
    State(st): State<AppState>,
    auth: Auth,
    Path(hash): Path<String>,
    Query(q): Query<AssetQuery>,
) -> Result<Response, ApiError> {
    require_any_right(&auth, Right::Read, "asset read")?;
    let Some(info) = st.store.asset_info(&hash)? else {
        return Err(ApiError::not_found(format!("no Asset {hash}"))
            .hint("Assets are addressed by the hash in a Version's manifest"));
    };
    let want_derivative = matches!(q.derivative.as_deref().map(str::trim), Some("1") | Some("true") | Some("yes"));
    let (serve_hash, is_derivative) = match (&info.derivative, want_derivative, info.is_derivative) {
        (Some(d), true, _) => (d.clone(), true),
        (_, _, is_d) => (info.hash.clone(), is_d),
    };
    let Some(bytes) = st.store.read_blob(&serve_hash)? else {
        return Err(ApiError::not_found(format!("no Asset {hash}")));
    };
    // Only a type the CLI records for an Asset is served as itself; anything else a manifest
    // names (HTML, XML, …) would run as a page on the app origin, so it is a download.
    // The served type is the table's own, never the pusher's string (no parameters of theirs).
    let matched = by_content_type(&info.content_type);
    let known = is_derivative || matched.is_some();
    let content_type = match matched {
        _ if is_derivative => sniff_derivative_type(&bytes).to_string(),
        None => "application/octet-stream".to_string(),
        Some(t) if t.content_type.starts_with("text/") || t.content_type == "image/svg+xml" => {
            format!("{}; charset=utf-8", t.content_type)
        }
        Some(t) => t.content_type.to_string(),
    };
    let base = info.reference.rsplit('/').next().unwrap_or(&info.reference).replace(['"', '\\', '\r', '\n'], "_");
    let filename = if is_derivative {
        let stem = base.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or_else(|| base.clone());
        let ext = if content_type.starts_with("image/png") { "png" } else { "jpg" };
        format!("{stem}.{ext}")
    } else {
        base
    };
    let mut resp = bytes.into_response();
    let h = resp.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, name: header::HeaderName, value: &str| {
        if let Ok(v) = header::HeaderValue::from_str(value) {
            h.insert(name, v);
        }
    };
    set(h, header::CONTENT_TYPE, &content_type);
    set(h, header::CACHE_CONTROL, "public, max-age=31536000, immutable");
    let disposition = if known { "inline" } else { "attachment" };
    set(h, header::CONTENT_DISPOSITION, &format!("{disposition}; filename=\"{filename}\""));
    set(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(h, header::ETAG, &format!("\"{serve_hash}\""));
    // Pushed bytes are served on the app's origin: opened as a page they must never run there.
    // Video, audio and PDF are left out: their built-in viewers do not open under `sandbox`.
    let kind = matched.map(|t| t.kind);
    if is_derivative || !matches!(kind, Some(Kind::Video | Kind::Audio | Kind::Pdf)) {
        set(h, header::CONTENT_SECURITY_POLICY, ASSET_CSP);
    }
    Ok(resp)
}
