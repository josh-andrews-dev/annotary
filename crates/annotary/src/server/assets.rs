//! `GET /a/{hash}[?derivative=1]` — every Asset a Version references, at a stable URL, with the
//! content type its manifest entry recorded (a derivative is sniffed: PNG or JPEG). This is the
//! URL the web UI (ticket 10) uses for inline media and new-tab links. The type and name depend on
//! the caller's Vaults, so it is `private, no-cache` with an ETag and 304. `?derivative=1` serves the web-safe derivative when the entry
//! has one, else the original. Needs `read` on some Vault, and the type, derivative and name come
//! only from manifests in Vaults the caller reads (`Store::asset_info`), so a hash no such Vault
//! names is a 404 even when another Vault's Documents name it.

use axum::extract::{Path, Query, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;

use annotary_store::Right;

use super::app::AppState;
use super::auth::Auth;
use super::blobs::{readable_vault_ids, require_any_right};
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
    headers: axum::http::HeaderMap,
) -> Result<Response, ApiError> {
    require_any_right(&auth, Right::Read, "asset read")?;
    let Some(info) = st.store.asset_info(&hash, &readable_vault_ids(&st, &auth)?)? else {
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
    // One URL answers differently per caller (each reads its own Vaults' manifests), so the
    // ETag covers what the answer says about the bytes, and caches must revalidate.
    let label = annotary_sidecar::identity::sha256_hex(format!("{content_type}\0{filename}").as_bytes());
    let etag = format!("\"{serve_hash}-{}\"", &label[..12]);
    let fresh = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|t| t.trim() == etag));
    let mut resp = if fresh { axum::http::StatusCode::NOT_MODIFIED.into_response() } else { bytes.into_response() };
    let h = resp.headers_mut();
    let set = |h: &mut axum::http::HeaderMap, name: header::HeaderName, value: &str| {
        if let Ok(v) = header::HeaderValue::from_str(value) {
            h.insert(name, v);
        }
    };
    set(h, header::CONTENT_TYPE, &content_type);
    set(h, header::CACHE_CONTROL, "private, no-cache");
    let disposition = if known { "inline" } else { "attachment" };
    set(h, header::CONTENT_DISPOSITION, &format!("{disposition}; filename=\"{filename}\""));
    set(h, header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(h, header::ETAG, &etag);
    // Pushed bytes are served on the app's origin: opened as a page they must never run there.
    // Video, audio and PDF are left out: their built-in viewers do not open under `sandbox`.
    let kind = matched.map(|t| t.kind);
    if is_derivative || !matches!(kind, Some(Kind::Video | Kind::Audio | Kind::Pdf)) {
        set(h, header::CONTENT_SECURITY_POLICY, ASSET_CSP);
    }
    Ok(resp)
}
