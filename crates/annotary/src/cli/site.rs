//! `push DIR/` and `push PAGE.html` (ADR 0003, `docs/dev/sites.md`): a static HTML site as one
//! Document of kind `site`. The site root is the directory (or the page's directory); its Name is
//! the root's name and its Sidecar `<name>.annotary` sits beside the root, as `<name>.md`'s does.
//!
//! The walk takes every file under the root except `.git`, `.hg`, `.svn`, `node_modules`,
//! `.DS_Store`, `Thumbs.db` and `*.annotary`; a symlink is followed only when it stays inside the
//! root (one that leaves it is refused, exit 5), and a path under `_annotary/` is refused (the
//! server serves its bridge there). Caps: [`SITE_MAX_FILES`], `ASSET_MAX` per file,
//! `VERSION_MAX` in all. A page or stylesheet that loads anything from the network
//! (`<script src="https://…">`, `url(//…)`) is a warning, and `--strict` refuses it: a site runs
//! offline. `--bundle-externals` downloads those files instead (refusing any address that is not
//! public, so a push never reaches into the pusher's network), puts them under `_vendor/` in the
//! uploaded copy and rewrites the references there; the files on disk are never changed.
//! `annotary.questions.json` at the root declares the site's Questions (warnings as for a
//! decisions table), and the head's Answers must be in it, as in a decisions table.

use std::collections::{BTreeMap, HashSet};
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use annotary_sidecar::identity::sha256_hex;
use annotary_store::caps::{ASSET_MAX, SITE_MAX_FILES, VERSION_MAX, human_size};

use crate::exit::{CliError, CliResult, Exit};

use super::Ctx;
use super::docref::{DeletedMode, read_binding, resolve, select_vault, version_word};
use super::push::{FIELDS, PushArgs, write_sidecar};

/// Names the walk never takes.
const SKIP: &[&str] = &[".git", ".hg", ".svn", "node_modules", ".DS_Store", "Thumbs.db"];
/// Where bundled files go in the uploaded copy.
pub const VENDOR_DIR: &str = "_vendor";
/// Most files `--bundle-externals` downloads for one push, and how deep it follows stylesheets.
const BUNDLE_MAX: usize = 100;
const BUNDLE_DEPTH: usize = 2;

/// Whether `push` should treat `path` as a site: a directory, or an `.html` / `.htm` page.
pub fn is_site_path(path: &Path) -> bool {
    path.is_dir()
        || path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"))
}

/// The content type a site file is served with, by extension.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" | "cjs" => "text/javascript",
        "json" | "map" | "webmanifest" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "ico" => "image/x-icon",
        "bmp" => "image/bmp",
        "woff2" => "font/woff2",
        "woff" => "font/woff",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "txt" => "text/plain",
        "md" => "text/markdown",
        "csv" => "text/csv",
        "xml" => "application/xml",
        "wasm" => "application/wasm",
        "pdf" => "application/pdf",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" => "audio/ogg",
        _ => "application/octet-stream",
    }
}

fn ext_for_type(ty: &str) -> &'static str {
    match ty.split(';').next().unwrap_or("").trim() {
        "text/css" => "css",
        "text/javascript" | "application/javascript" => "js",
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "font/woff2" => "woff2",
        "font/woff" => "woff",
        "font/ttf" => "ttf",
        "application/json" => "json",
        _ => "bin",
    }
}

/// One file of the site, as uploaded.
#[derive(Clone, Debug)]
pub struct SiteFile {
    pub path: String,
    pub bytes: Vec<u8>,
}

/// Walk `root` into its files, sorted by path. Errors name the file.
pub fn walk(root: &Path) -> CliResult<Vec<SiteFile>> {
    let canon = root.canonicalize().map_err(|e| CliError::usage(format!("cannot read {}: {e}", root.display())))?;
    let mut out = Vec::new();
    let mut seen_dirs: HashSet<PathBuf> = HashSet::new();
    walk_dir(&canon, &canon, "", &mut out, &mut seen_dirs)?;
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    prefix: &str,
    out: &mut Vec<SiteFile>,
    seen: &mut HashSet<PathBuf>,
) -> CliResult<()> {
    if !seen.insert(dir.to_path_buf()) {
        return Ok(());
    }
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| CliError::usage(format!("cannot read {}: {e}", dir.display())))?
        .filter_map(Result::ok)
        .collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let name = e.file_name().to_string_lossy().into_owned();
        if SKIP.contains(&name.as_str()) || name.ends_with(".annotary") {
            continue;
        }
        let rel = if prefix.is_empty() { name.clone() } else { format!("{prefix}/{name}") };
        let path = e.path();
        let meta = std::fs::symlink_metadata(&path).map_err(|e| CliError::usage(format!("cannot read {rel}: {e}")))?;
        let target = if meta.file_type().is_symlink() {
            let t = path.canonicalize().map_err(|e| CliError::usage(format!("cannot follow the link {rel}: {e}")))?;
            if !t.starts_with(root) {
                return Err(CliError::refused(format!("{rel} links outside the site ({})", t.display()))
                    .hint("a site can only include files inside its folder: copy the file in or remove the link"));
            }
            t
        } else {
            path
        };
        if target.is_dir() {
            walk_dir(root, &target, &rel, out, seen)?;
            continue;
        }
        annotary_store::site::check_site_path(&rel).map_err(|why| {
            CliError::usage(format!("site file {rel:?} {why}")).hint("rename it; _annotary/ is reserved by the server")
        })?;
        if out.len() >= SITE_MAX_FILES {
            return Err(CliError::new(
                Exit::Refused,
                "too_large",
                format!("site has more than {SITE_MAX_FILES} files"),
            )
            .hint("a site Version holds at most 500 files; exclude build output and dependencies"));
        }
        let size = std::fs::metadata(&target).map(|m| m.len()).unwrap_or(0);
        if size > ASSET_MAX {
            return Err(too_large(&rel, size, ASSET_MAX));
        }
        let bytes = std::fs::read(&target).map_err(|e| CliError::usage(format!("cannot read {rel}: {e}")))?;
        out.push(SiteFile { path: rel, bytes });
    }
    Ok(())
}

fn too_large(what: &str, size: u64, max: u64) -> CliError {
    CliError::new(
        Exit::Refused,
        "too_large",
        format!("{what} is {} — the cap is {}", human_size(size), human_size(max)),
    )
    .hint("limits: 100 MB per file, 500 MB total, 500 files per site")
}

// ---------------------------------------------------------------- external references

/// Whether a reference leaves the site for the network.
pub fn is_external(r: &str) -> bool {
    let l = r.trim().to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://") || l.starts_with("//")
}

/// The `url(…)` and `@import "…"` references of a stylesheet.
pub fn css_refs(css: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = css.to_ascii_lowercase();
    let mut i = 0;
    while let Some(j) = lower[i..].find("url(") {
        let start = i + j + 4;
        let end = lower[start..].find(')').map(|k| start + k).unwrap_or(css.len());
        let v = css[start..end].trim().trim_matches(['"', '\'']).trim();
        if !v.is_empty() {
            out.push(v.to_string());
        }
        i = end.max(start);
    }
    let mut i = 0;
    while let Some(j) = lower[i..].find("@import") {
        let start = i + j + 7;
        let rest = css[start..].trim_start();
        if let Some(q) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') {
            if let Some(e) = rest[1..].find(q) {
                out.push(rest[1..1 + e].to_string());
            }
        }
        i = start;
    }
    out
}

/// The resources a page loads: `src`, `srcset`, `poster`, `data` and (on `link`) `href`, plus
/// inline styles and `<style>` blocks. Navigation (`<a href>`, forms) is left out: the review
/// bridge stops it.
pub fn html_refs(html: &str) -> Vec<String> {
    let mut out = Vec::new();
    let lower = html.to_ascii_lowercase();
    let bytes = html.as_bytes();
    let mut i = 0;
    while let Some(j) = lower[i..].find('<') {
        let start = i + j + 1;
        let name: String = lower[start..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        let end = lower[start..].find('>').map(|k| start + k).unwrap_or(html.len());
        if name == "style" {
            let close = lower[end..].find("</style").map(|k| end + k).unwrap_or(html.len());
            out.extend(css_refs(&html[(end + 1).min(close)..close]));
            i = close.max(end + 1).min(html.len());
            continue;
        }
        if name.is_empty() || name == "a" || name == "area" || name == "form" || name == "base" {
            i = (end + 1).min(html.len());
            if i >= bytes.len() {
                break;
            }
            continue;
        }
        for (attr, value) in attributes(&html[start + name.len()..end]) {
            match attr.as_str() {
                "src" | "poster" | "data" => out.push(value),
                "href" if name == "link" => out.push(value),
                "srcset" | "imagesrcset" => {
                    out.extend(value.split(',').filter_map(|s| s.split_whitespace().next()).map(str::to_string))
                }
                "style" => out.extend(css_refs(&value)),
                _ => {}
            }
        }
        i = (end + 1).min(html.len());
        if i >= bytes.len() {
            break;
        }
    }
    out
}

/// `name=value` pairs of a tag's attribute text (quoted or bare values; names lowercased).
fn attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let c: Vec<char> = s.chars().collect();
    let mut i = 0;
    while i < c.len() {
        while i < c.len() && (c[i].is_whitespace() || c[i] == '/') {
            i += 1;
        }
        let ns = i;
        while i < c.len() && !c[i].is_whitespace() && c[i] != '=' && c[i] != '/' {
            i += 1;
        }
        let name: String = c[ns..i].iter().collect::<String>().to_ascii_lowercase();
        while i < c.len() && c[i].is_whitespace() {
            i += 1;
        }
        if i < c.len() && c[i] == '=' {
            i += 1;
            while i < c.len() && c[i].is_whitespace() {
                i += 1;
            }
            let value: String = if i < c.len() && (c[i] == '"' || c[i] == '\'') {
                let q = c[i];
                i += 1;
                let vs = i;
                while i < c.len() && c[i] != q {
                    i += 1;
                }
                let v = c[vs..i].iter().collect();
                i += 1;
                v
            } else {
                let vs = i;
                while i < c.len() && !c[i].is_whitespace() {
                    i += 1;
                }
                c[vs..i].iter().collect()
            };
            if !name.is_empty() {
                out.push((name, decode_attr(&value)));
            }
        } else if name.is_empty() {
            i += 1;
        }
    }
    out
}

fn decode_attr(v: &str) -> String {
    v.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'")
}

fn is_text(path: &str) -> Option<bool> {
    match content_type(path) {
        "text/html" => Some(true),
        "text/css" => Some(false),
        _ => None,
    }
}

/// Every external reference of the site's pages and stylesheets: `(file, url)` in file order.
pub fn externals(files: &[SiteFile]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for f in files {
        let Some(html) = is_text(&f.path) else { continue };
        let text = String::from_utf8_lossy(&f.bytes);
        let refs = if html { html_refs(&text) } else { css_refs(&text) };
        let mut seen = HashSet::new();
        for r in refs.into_iter().filter(|r| is_external(r)) {
            if seen.insert(r.clone()) {
                out.push((f.path.clone(), r));
            }
        }
    }
    out
}

// ---------------------------------------------------------------- --bundle-externals

/// Whether an address is one a push may download from: public unicast only (never loopback,
/// private, link-local, carrier-grade NAT, documentation, multicast or unspecified, IPv4-mapped
/// or NAT64 forms of those included), so `--bundle-externals` cannot reach the cloud metadata
/// address or anything on the pusher's own network.
pub fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || o[0] == 0
                || (o[0] == 100 && (o[1] & 0xc0) == 64)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0)
                || (o[0] == 198 && (o[1] & 0xfe) == 18)
                || o[0] >= 240)
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_public(IpAddr::V4(v4));
            }
            let s = v6.segments();
            if s[0] == 0x64 && s[1] == 0xff9b {
                let v4 = std::net::Ipv4Addr::new((s[6] >> 8) as u8, s[6] as u8, (s[7] >> 8) as u8, s[7] as u8);
                return is_public(IpAddr::V4(v4));
            }
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xfe00) == 0xfc00
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] == 0x2001 && s[1] == 0x0db8)
                || s[0] == 0)
        }
    }
}

/// A URL split for fetching: `scheme`, `host` (no brackets), `port`, `path` (with the query).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub path: String,
}

/// Parse an external reference (`//host/x` is `https:`).
pub fn parse_target(url: &str) -> Option<Target> {
    let url = url.trim();
    let (scheme, rest) = if let Some(r) = url.strip_prefix("//") {
        ("https".to_string(), r)
    } else {
        let (s, r) = url.split_once("://")?;
        (s.to_ascii_lowercase(), r)
    };
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let cut = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, path) = rest.split_at(cut);
    let path = path.split('#').next().unwrap_or("");
    let path = if path.is_empty() {
        "/".to_string()
    } else if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{path}")
    };
    if authority.contains('@') {
        return None;
    }
    let default = if scheme == "https" { 443 } else { 80 };
    let (host, port) = if let Some(r) = authority.strip_prefix('[') {
        let (h, after) = r.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => default,
            None => return None,
        };
        (h.to_string(), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_string(), p.parse().ok()?),
            None => (authority.to_string(), default),
        }
    };
    if host.is_empty() {
        return None;
    }
    Some(Target { scheme, host: host.to_ascii_lowercase(), port, path })
}

impl Target {
    pub fn url(&self) -> String {
        let host = if self.host.contains(':') { format!("[{}]", self.host) } else { self.host.clone() };
        let default = if self.scheme == "https" { 443 } else { 80 };
        let port = if self.port == default { String::new() } else { format!(":{}", self.port) };
        format!("{}://{host}{port}{}", self.scheme, self.path)
    }

    /// Resolve `r` (a reference found in the file at this URL) against it.
    pub fn join(&self, r: &str) -> Option<Target> {
        if is_external(r) {
            return parse_target(r);
        }
        if r.starts_with("data:") || r.starts_with('#') || r.is_empty() {
            return None;
        }
        let path = if r.starts_with('/') {
            r.to_string()
        } else {
            let base = self.path.split('?').next().unwrap_or("/");
            let dir = &base[..base.rfind('/').map(|i| i + 1).unwrap_or(1)];
            format!("{dir}{r}")
        };
        Some(Target { path, ..self.clone() })
    }
}

/// How a fetch looks a host name up: the system resolver, or a test's own.
pub type Resolve<'a> = dyn Fn(&str, u16) -> std::io::Result<Vec<SocketAddr>> + 'a;

/// The system resolver.
pub fn system_resolve(host: &str, port: u16) -> std::io::Result<Vec<SocketAddr>> {
    (host, port).to_socket_addrs().map(Iterator::collect)
}

/// Look `t`'s host up once and refuse it unless every address is `allowed`. Answers the
/// addresses, which are the only ones the fetch may then connect to: a second lookup could
/// answer differently (DNS rebinding).
pub fn check_target(
    t: &Target,
    resolve: &Resolve<'_>,
    allowed: &dyn Fn(IpAddr) -> bool,
) -> Result<Vec<SocketAddr>, String> {
    let addrs: Vec<SocketAddr> = match t.host.parse::<IpAddr>() {
        Ok(ip) => vec![SocketAddr::new(ip, t.port)],
        Err(_) => resolve(&t.host, t.port).map_err(|e| format!("cannot resolve {}: {e}", t.host))?,
    };
    if addrs.is_empty() {
        return Err(format!("{} has no IP address", t.host));
    }
    if let Some(a) = addrs.iter().find(|a| !allowed(a.ip())) {
        return Err(format!("{} resolved to {}, not a public address", t.host, a.ip()));
    }
    Ok(addrs)
}

/// A ureq resolver that answers the addresses [`check_target`] already checked.
#[derive(Debug)]
struct Checked(Vec<SocketAddr>);

impl ureq::unversioned::resolver::Resolver for Checked {
    fn resolve(
        &self,
        _uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: ureq::unversioned::transport::NextTimeout,
    ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
        let mut out = self.empty();
        for a in self.0.iter().take(16) {
            out.push(*a);
        }
        if self.0.is_empty() { Err(ureq::Error::HostNotFound) } else { Ok(out) }
    }
}

/// Download one file for `--bundle-externals`: public addresses only (checked again on each of
/// at most five redirects), at most `ASSET_MAX` bytes. Answers the bytes and the content type.
pub fn fetch_public(url: &str) -> Result<(Vec<u8>, Option<String>), String> {
    fetch_checked(url, &system_resolve, &is_public)
}

/// [`fetch_public`] with the lookup and the address rule given: each hop is looked up once,
/// checked, and connected to only at those addresses.
pub fn fetch_checked(
    url: &str,
    resolve: &Resolve<'_>,
    allowed: &dyn Fn(IpAddr) -> bool,
) -> Result<(Vec<u8>, Option<String>), String> {
    let mut t = parse_target(url).ok_or_else(|| format!("{url} is not an http(s) URL"))?;
    for _ in 0..6 {
        let addrs = check_target(&t, resolve, allowed)?;
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(30)))
            .max_redirects(0)
            .http_status_as_error(false)
            .proxy(None) // a proxy would look the host up itself, past the check
            .build();
        let agent =
            ureq::Agent::with_parts(config, ureq::unversioned::transport::DefaultConnector::default(), Checked(addrs));
        let mut r = agent
            .get(&t.url())
            .header("User-Agent", &format!("annotary/{}", crate::VERSION))
            .call()
            .map_err(|e| format!("{}: {e}", t.url()))?;
        let status = r.status().as_u16();
        if (300..400).contains(&status) {
            let to = r
                .headers()
                .get("location")
                .and_then(|l| l.to_str().ok())
                .ok_or_else(|| format!("{}: redirect missing Location header", t.url()))?;
            t = t.join(to).ok_or_else(|| format!("{}: cannot follow redirect to {to}", t.url()))?;
            continue;
        }
        if status != 200 {
            return Err(format!("{} returned HTTP {status}", t.url()));
        }
        let ty = r.headers().get("content-type").and_then(|v| v.to_str().ok()).map(str::to_string);
        let bytes = r
            .body_mut()
            .with_config()
            .limit(ASSET_MAX)
            .read_to_vec()
            .map_err(|e| format!("{}: {e} (limit is {} per file)", t.url(), human_size(ASSET_MAX)))?;
        return Ok((bytes, ty));
    }
    Err(format!("{url}: more than 5 redirects"))
}

/// How `--bundle-externals` downloads one URL: its bytes and content type, or why not.
pub type Fetch = dyn Fn(&str) -> Result<(Vec<u8>, Option<String>), String>;

/// What bundling did: the files added under `_vendor/` (none that `files` already held; those
/// take the vendored bytes in place) and each URL's vendored path.
#[derive(Debug, Default)]
pub struct Bundled {
    pub added: Vec<SiteFile>,
    pub map: BTreeMap<String, String>,
}

/// The relative path from the file at `from` (a site path) to `to` (a site path).
fn relative(from: &str, to: &str) -> String {
    let depth = from.matches('/').count();
    format!("{}{to}", "../".repeat(depth))
}

fn replace_all(text: &str, map: &[(String, String)]) -> String {
    let mut out = text.to_string();
    // Longest first, so a URL that prefixes another is not cut inside it.
    let mut pairs: Vec<&(String, String)> = map.iter().collect();
    pairs.sort_by_key(|(u, _)| std::cmp::Reverse(u.len()));
    for (u, p) in pairs {
        out = out.replace(u.as_str(), p);
    }
    out
}

/// `--bundle-externals`: fetch every external reference of `files` with `fetch` (the real one is
/// [`fetch_public`]), add each under `_vendor/<hash>.<ext>` and rewrite the pages and stylesheets
/// that name it (a fetched stylesheet's own references too, [`BUNDLE_DEPTH`] deep). The rewrite
/// is in `files` (the upload), never on disk.
pub fn bundle(files: &mut [SiteFile], fetch: &Fetch) -> CliResult<Bundled> {
    let mut out = Bundled::default();
    let refuse = |m: String| {
        CliError::new(Exit::Refused, "bundle", m)
            .hint("--bundle-externals only downloads from public addresses; copy the file into the site manually")
    };
    // Every URL to fetch, breadth first: (url as written, absolute target, depth).
    let mut queue: Vec<(String, Target, usize)> = Vec::new();
    for (_, r) in externals(files) {
        let t = parse_target(&r).ok_or_else(|| refuse(format!("{r} is not an http(s) URL")))?;
        if !queue.iter().any(|(u, _, _)| *u == r) {
            queue.push((r, t, 0));
        }
    }
    let mut by_url: BTreeMap<String, (String, Vec<u8>, Target)> = BTreeMap::new();
    let mut i = 0;
    while i < queue.len() {
        let (written, t, depth) = queue[i].clone();
        i += 1;
        let key = t.url();
        if by_url.contains_key(&key) {
            out.map.insert(written, by_url[&key].0.clone());
            continue;
        }
        if by_url.len() >= BUNDLE_MAX {
            return Err(refuse(format!("more than {BUNDLE_MAX} external files to bundle")));
        }
        let (bytes, ty) = fetch(&key).map_err(refuse)?;
        let ext = {
            let last = t.path.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("");
            match last.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()) {
                Some(e) if content_type(&format!("x.{e}")) != "application/octet-stream" => e,
                _ => ext_for_type(ty.as_deref().unwrap_or("")).to_string(),
            }
        };
        let path = format!("{VENDOR_DIR}/{}.{ext}", &sha256_hex(&bytes)[..16]);
        if ext == "css" && depth < BUNDLE_DEPTH {
            for r in css_refs(&String::from_utf8_lossy(&bytes)) {
                if let Some(sub) = t.join(&r) {
                    queue.push((format!("{}\u{0}{r}", t.url()), sub, depth + 1));
                }
            }
        }
        out.map.insert(written, path.clone());
        by_url.insert(key, (path, bytes, t));
    }
    // A vendored stylesheet's references point at its siblings in `_vendor/`.
    let mut added: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for (url, (path, bytes, _)) in &by_url {
        let mut bytes = bytes.clone();
        if path.ends_with(".css") {
            let pairs: Vec<(String, String)> = out
                .map
                .iter()
                .filter_map(|(k, v)| {
                    k.strip_prefix(&format!("{url}\u{0}"))
                        .map(|r| (r.to_string(), v.trim_start_matches("_vendor/").to_string()))
                })
                .collect();
            bytes = replace_all(&String::from_utf8_lossy(&bytes), &pairs).into_bytes();
        }
        added.insert(path.clone(), bytes);
    }
    out.map.retain(|k, _| !k.contains('\u{0}'));
    for f in files.iter_mut() {
        if is_text(&f.path).is_none() {
            continue;
        }
        let html = is_text(&f.path) == Some(true);
        let mut pairs: Vec<(String, String)> = Vec::new();
        for (u, p) in &out.map {
            let rel = relative(&f.path, p);
            // A page writes `&` in an attribute as `&amp;` (the refs were read decoded).
            if html && u.contains('&') {
                pairs.push((u.replace('&', "&amp;"), rel.clone()));
            }
            pairs.push((u.clone(), rel));
        }
        let text = String::from_utf8_lossy(&f.bytes);
        let new = replace_all(&text, &pairs);
        if new != text {
            f.bytes = new.into_bytes();
        }
    }
    // A site pulled after an earlier bundle already holds some of these paths: that file takes the
    // vendored bytes in place, so the manifest names each path once.
    for f in files.iter_mut() {
        if let Some(bytes) = added.remove(&f.path) {
            f.bytes = bytes;
        }
    }
    out.added = added.into_iter().map(|(path, bytes)| SiteFile { path, bytes }).collect();
    Ok(out)
}

// ---------------------------------------------------------------- push

/// The root, entry, Name and Sidecar path of `push PATH`.
pub struct Layout {
    pub root: PathBuf,
    pub entry: String,
    pub name: String,
    pub sidecar: PathBuf,
}

pub fn layout(path: &Path, entry: Option<&str>) -> CliResult<Layout> {
    let (root, default_entry) = if path.is_dir() {
        (path.to_path_buf(), annotary_store::site::ENTRY_DEFAULT.to_string())
    } else {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
        let file = path.file_name().and_then(|f| f.to_str()).unwrap_or("").to_string();
        (parent.to_path_buf(), file)
    };
    let canon = root.canonicalize().map_err(|e| CliError::usage(format!("cannot read {}: {e}", root.display())))?;
    let name = canon.file_name().and_then(|f| f.to_str()).unwrap_or("").to_string();
    annotary_store::validate_name(&name).map_err(|e| {
        CliError::new(Exit::Usage, "invalid_name", e.to_string()).hint("a site's Name comes from its folder name")
    })?;
    let sidecar = canon.parent().unwrap_or(&canon).join(annotary_sidecar::file_name(&name));
    let entry = entry.map(|e| e.trim_start_matches("./").to_string()).unwrap_or(default_entry);
    Ok(Layout { root: canon, entry, name, sidecar })
}

/// `push` for a site (see the module docs).
pub fn push(ctx: &Ctx, a: &PushArgs) -> CliResult<()> {
    let lay = layout(&a.file, a.entry.as_deref())?;
    let mut files = walk(&lay.root)?;
    let mut warnings: Vec<String> = Vec::new();
    let Some(entry_file) = files.iter().find(|f| f.path == lay.entry) else {
        return Err(CliError::usage(format!("{} has no {}", lay.root.display(), lay.entry))
            .hint("sites open at index.html by default; set another page with --entry PATH"));
    };
    if content_type(&entry_file.path) != "text/html" {
        return Err(CliError::usage(format!("entry {} is not an HTML page", lay.entry)));
    }

    // A site runs offline: external references are bundled, or a warning (an error with --strict).
    let ext = externals(&files);
    if a.bundle_externals && !ext.is_empty() {
        let b = bundle(&mut files, &fetch_public)?;
        let bytes: u64 = b.added.iter().map(|f| f.bytes.len() as u64).sum();
        ctx.out.note(&format!("bundled: {} files ({}) into {VENDOR_DIR}/", b.added.len(), human_size(bytes)));
        files.extend(b.added);
        files.sort_by(|x, y| x.path.cmp(&y.path));
        if files.len() > SITE_MAX_FILES {
            return Err(too_large("the site's file count", files.len() as u64, SITE_MAX_FILES as u64));
        }
    } else {
        let texts: Vec<String> = ext
            .iter()
            .map(|(f, u)| format!("{f} loads {u}, but sites run offline (use --bundle-externals to bundle it)"))
            .collect();
        if a.strict && !texts.is_empty() {
            let mut e = CliError::new(Exit::Refused, "strict", format!("{} (--strict)", texts[0]))
                .hint("bundle external files with --bundle-externals, or push without --strict");
            if texts.len() > 1 {
                e = CliError::new(Exit::Refused, "strict", format!("{} external references (--strict)", texts.len()))
                    .hint("bundle external files with --bundle-externals, or push without --strict");
                for t in &texts {
                    e = e.detail(format!("  {t}"));
                }
            }
            return Err(e);
        }
        for t in texts {
            ctx.out.note(&format!("warning: {t}"));
            warnings.push(t);
        }
    }
    let total: u64 = files.iter().map(|f| f.bytes.len() as u64).sum();
    if total > VERSION_MAX {
        return Err(too_large(&format!("the site's {} files together", files.len()), total, VERSION_MAX));
    }

    // Questions from annotary.questions.json.
    let qfile = files.iter().find(|f| f.path == annotary_renderer::questions::SITE_FILE);
    let found =
        qfile.map(|f| annotary_renderer::questions::find_site(&String::from_utf8_lossy(&f.bytes))).unwrap_or_default();
    if a.strict && !found.warnings.is_empty() {
        let mut e = CliError::new(Exit::Refused, "strict", format!("{} (--strict)", found.warnings[0]))
            .hint("fix annotary.questions.json or push without --strict");
        for w in found.warnings.iter().skip(1) {
            e = e.detail(format!("  {w}"));
        }
        return Err(e);
    }
    for w in &found.warnings {
        ctx.out.note(&format!("warning: {w}"));
        warnings.push(w.clone());
    }

    let manifest: Vec<Value> = files
        .iter()
        .map(|f| json!({ "ref": f.path, "hash": sha256_hex(&f.bytes), "size": f.bytes.len(), "type": content_type(&f.path) }))
        .collect();
    let manifest = Value::Array(manifest);
    let entry_hash = sha256_hex(&files.iter().find(|f| f.path == lay.entry).expect("checked").bytes);

    // What are we pushing onto: `--doc`, else the Sidecar beside the root, else a new Document.
    let api = ctx.api()?;
    let binding = read_binding(&lay.sidecar)?;
    let target: Option<String> = match (&a.doc, &binding) {
        (Some(doc), _) => Some(
            resolve(ctx, &api, doc, a.vault.as_deref(), DeletedMode::Any)?["id"].as_str().unwrap_or("").to_string(),
        ),
        (None, Some(b)) => Some(b.id.clone()),
        (None, None) => None,
    };
    let base_version = match (&binding, &target) {
        (Some(b), Some(t)) if &b.id == t => Some(b.base_version as u64),
        _ => None,
    };
    let mut contains_head: Option<u64> = None;
    if let Some(id) = &target {
        let doc = api.get(&format!("/api/v1/docs/{id}"))?;
        if doc["kind"].as_str() != Some("site") {
            return Err(CliError::new(
                Exit::Refused,
                "kind_mismatch",
                format!("{id} is a Markdown Document; {} is an HTML site", lay.name),
            )
            .hint("push without --doc to create a new Document"));
        }
        let head = doc["version"].as_u64().unwrap_or(0);
        let identical = annotary_store::identity_of(&entry_hash, &manifest) == doc["hash"].as_str().unwrap_or("");
        if let Some(base) = base_version.filter(|b| *b < head && !identical) {
            if a.discard_head_changes {
                let w = format!("discarding changes from v{}–v{head} since your v{base}", base + 1);
                ctx.out.note(&format!("warning: {w}"));
                warnings.push(w);
            } else {
                let mf = |n: u64| -> CliResult<Value> {
                    Ok(api.get(&format!("/api/v1/docs/{id}/versions/{n}"))?["manifest"].clone())
                };
                if !annotary_store::site::contains_head(&mf(base)?, &mf(head)?, &manifest) {
                    return Err(CliError::new(
                        Exit::Refused,
                        "head_moved",
                        format!("{} changed on the server since your v{base} (head is v{head})", lay.name),
                    )
                    .hint(
                        "pull to get the latest files and push again, or use --discard-head-changes to overwrite them",
                    ));
                }
                contains_head = Some(head);
            }
        }
        if !identical && let Some(head_qs) = super::questions::fetch(&api, id, None)? {
            let r = super::questions::recorded_site(&head_qs, &found.questions);
            for n in &r.notes {
                ctx.out.note(&format!("note: {n}"));
            }
            if !r.missing.is_empty() {
                if !a.discard_answers {
                    return Err(super::questions::missing_error_site(
                        ctx,
                        &lay.root.join(annotary_renderer::questions::SITE_FILE),
                        head,
                        &r,
                    ));
                }
                let keys: Vec<&str> = r.missing.iter().map(|m| m.key.as_str()).collect();
                let w = format!("discarding the answers to {} given on v{head}", keys.join(", "));
                ctx.out.note(&format!("warning: {w}"));
                warnings.push(w);
            }
        }
    }

    // Two-phase upload: which blobs are lacking, then only those.
    let lacking = api.post("/api/v1/blobs/check", &json!({ "md_hash": entry_hash, "assets": manifest }))?;
    let lacking: HashSet<String> = lacking["lacking"]
        .as_array()
        .map(|l| l.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    let mut new = 0usize;
    let mut new_bytes = 0u64;
    let mut sent: HashSet<String> = HashSet::new();
    for f in &files {
        let h = sha256_hex(&f.bytes);
        if lacking.contains(&h) && sent.insert(h.clone()) {
            api.put_bytes(&format!("/api/v1/blobs/{h}"), &f.bytes)?;
            new += 1;
            new_bytes += f.bytes.len() as u64;
        }
    }
    let pages = files.iter().filter(|f| content_type(&f.path) == "text/html").count();
    let line = if new > 0 {
        format!("files: {} ({pages} pages), {new} new ({})", files.len(), human_size(new_bytes))
    } else {
        format!("files: {} ({pages} pages), 0 new", files.len())
    };
    ctx.out.note(&line);

    let mut body = json!({
        "name": lay.name, "kind": "site", "entry_path": lay.entry, "md_hash": entry_hash, "manifest": manifest,
        "message": a.message, "questions": annotary_renderer::questions::to_json(&found.questions),
    });
    let result = match &target {
        Some(id) => {
            body["base_version"] = json!(base_version);
            if let Some(h) = contains_head {
                body["contains_head"] = json!(h);
            }
            if a.discard_head_changes {
                body["discard_head_changes"] = json!(true);
            }
            if a.discard_answers {
                body["discard_answers"] = json!(true);
            }
            api.post(&format!("/api/v1/docs/{id}/versions"), &body)?
        }
        None => {
            body["vault"] = json!(select_vault(ctx, &api, a.vault.as_deref(), &a.file)?);
            api.post("/api/v1/docs", &body)?
        }
    };
    let id = result["id"].as_str().unwrap_or("").to_string();
    let version = result["version"].as_u64().unwrap_or(0);
    let same_as = result["same_as"].as_u64();
    let already = result["already"].as_bool().unwrap_or(false);
    if let Some(r) = result.get("reanchored").filter(|r| r["total"].as_u64().unwrap_or(0) > 0) {
        let rr: annotary_store::Reanchored = serde_json::from_value(r.clone()).unwrap_or_default();
        ctx.out.note(&rr.line());
    }
    let sc_text = api.get_bytes(&format!("/api/v1/docs/{id}/sidecar?version={version}"))?;
    write_sidecar(&lay.sidecar, &sc_text)?;
    let word = version_word(version, same_as, already);
    if ctx.out.is_json() {
        let mut rec = Map::new();
        rec.insert("name".into(), json!(lay.name));
        rec.insert("id".into(), json!(id));
        rec.insert("version".into(), json!(version));
        rec.insert("same_as".into(), json!(same_as));
        rec.insert("already".into(), json!(already));
        rec.insert("warnings".into(), json!(warnings));
        rec.insert(
            "assets".into(),
            json!({ "referenced": files.len(), "new": new, "new_bytes": new_bytes, "missing": [] }),
        );
        rec.insert("threads".into(), result.get("reanchored").cloned().unwrap_or(Value::Null));
        rec.insert("vault".into(), result["vault"].clone());
        rec.insert("hash".into(), result["hash"].clone());
        if matches!(&ctx.out.json, Some(crate::output::JsonMode::Fields(f)) if f.iter().any(|x| x == "url")) {
            rec.insert("url".into(), json!(api.display_link(&id)));
        }
        return ctx.out.json_records(&FIELDS, vec![rec], true);
    }
    if ctx.out.tty {
        let l = format!("{}  {id}  {word}", lay.name);
        ctx.out.line(&format!("{l:<48}{}", api.display_link(&id)));
    } else {
        ctx.out.line(&format!("{}\t{id}\t{word}", lay.name));
    }
    Ok(())
}

// ---------------------------------------------------------------- pull

/// `pull` of a site Version: the folder `<out>/<name>/` with every file of Version `n`, and
/// `<out>/<name>.annotary`. Refuses (exit 5) when the folder holds edits since the Sidecar's
/// base (a file changed, added or removed), or differs without a Sidecar, unless `--force`; files
/// already as they will be are left alone. Pulling the head writes its Answers into
/// `annotary.questions.json` (`--as-pushed` and an older Version are exact).
pub fn pull(
    ctx: &Ctx,
    api: &crate::client::Api,
    doc: &Value,
    version: &Value,
    a: &super::pull::PullArgs,
) -> CliResult<()> {
    let id = doc["id"].as_str().unwrap_or("").to_string();
    let head = doc["version"].as_u64().unwrap_or(0);
    let n = version["number"].as_u64().unwrap_or(head);
    let name = version["name"].as_str().unwrap_or("").to_string();
    let out_dir = a.out.clone().unwrap_or_else(|| PathBuf::from("."));
    let root = out_dir.join(&name);
    let sc_path = out_dir.join(annotary_sidecar::file_name(&name));
    let sc_file = annotary_sidecar::file_name(&name);
    let dir_word = format!("{name}/");
    let manifest: Vec<(String, String)> = version["manifest"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|e| Some((e["ref"].as_str()?.to_string(), e["hash"].as_str()?.to_string())))
        .collect();

    // What each file will hold: the blob, or the head's questions file with its Answers in.
    let mut planned: Vec<(String, Vec<u8>)> = Vec::new();
    let mut filled = 0usize;
    for (r, h) in &manifest {
        annotary_store::site::check_site_path(r)
            .map_err(|why| CliError::internal(format!("the server sent the path {r:?}, which {why}")))?;
        let bytes = api.get_bytes(&format!("/api/v1/blobs/{h}"))?;
        if sha256_hex(&bytes) != *h {
            return Err(CliError::internal(format!("blob {h} ({r}) did not verify")));
        }
        let bytes = if r == annotary_renderer::questions::SITE_FILE && n == head && !a.as_pushed {
            let fills =
                super::questions::fetch(api, &id, None)?.map(|qs| super::questions::fills(&qs)).unwrap_or_default();
            let (text, count) =
                annotary_renderer::questions::fill_site_decided(&String::from_utf8_lossy(&bytes), &fills);
            filled = count;
            if count > 0 { text.into_bytes() } else { bytes }
        } else {
            bytes
        };
        planned.push((r.clone(), bytes));
    }

    // Never clobber local edits: the folder as it is against the Sidecar's base (or, without a
    // Sidecar, against what would be written).
    if !a.force && root.exists() {
        let local: BTreeMap<String, String> =
            walk(&root)?.into_iter().map(|f| (f.path, sha256_hex(&f.bytes))).collect();
        let will: BTreeMap<String, String> = planned.iter().map(|(r, b)| (r.clone(), sha256_hex(b))).collect();
        match read_binding(&sc_path) {
            Ok(Some(b)) if b.id != id => {
                return Err(CliError::refused(format!("{dir_word} here is bound to {} — not {id}", b.id))
                    .hint("`pull --force` overwrites it, or use --out DIR"));
            }
            Ok(Some(b)) => {
                let base: BTreeMap<String, String> =
                    b.base_assets.iter().filter_map(|(r, h)| Some((r.clone(), h.clone()?))).collect();
                if local != base && local != will {
                    return Err(CliError::refused(format!("{dir_word} has local edits since v{}", b.base_version))
                        .hint("commit them with `push`, or `pull --force` to overwrite"));
                }
            }
            Ok(None) if local != will && !local.is_empty() => {
                return Err(CliError::refused(format!(
                    "{dir_word} exists here without a Sidecar and differs from v{n}"
                ))
                .hint("`pull --force` overwrites it, or use --out DIR"));
            }
            Ok(None) => {}
            Err(e) => {
                return Err(CliError::refused(format!(
                    "cannot tell whether {dir_word} has local edits: {}",
                    e.message
                ))
                .hint("`pull --force` overwrites it"));
            }
        }
    }

    let sc_text = api.get_bytes(&format!("/api/v1/docs/{id}/sidecar?version={n}"))?;
    // Files the folder's last pull or push had that this Version does not: removed (only those the
    // Sidecar of this Document tracked; anything else in the folder is left alone).
    let mut removed = 0usize;
    if let Ok(Some(b)) = read_binding(&sc_path).map_err(|_| ())
        && b.id == id
    {
        for (r, _) in &b.base_assets {
            if planned.iter().any(|(p, _)| p == r) || annotary_store::site::check_site_path(r).is_err() {
                continue;
            }
            let path = root.join(Path::new(r));
            if path.is_file() {
                std::fs::remove_file(&path)
                    .map_err(|e| CliError::usage(format!("cannot remove {}: {e}", path.display())))?;
                removed += 1;
            }
        }
    }
    let mut written = 0usize;
    let mut unchanged = 0usize;
    for (r, bytes) in &planned {
        let path = root.join(Path::new(r));
        if std::fs::read(&path).is_ok_and(|l| l == *bytes) {
            unchanged += 1;
            continue;
        }
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)
                .map_err(|e| CliError::usage(format!("cannot create {}: {e}", dir.display())))?;
        }
        std::fs::write(&path, bytes).map_err(|e| CliError::usage(format!("cannot write {}: {e}", path.display())))?;
        written += 1;
    }
    std::fs::create_dir_all(&root).map_err(|e| CliError::usage(format!("cannot create {}: {e}", root.display())))?;
    write_sidecar(&sc_path, &sc_text)?;

    let sc = annotary_sidecar::parse(std::str::from_utf8(&sc_text).unwrap_or("")).ok();
    let threads = sc.as_ref().map(|s| s.threads.len()).unwrap_or(0);
    let s = |k: usize| if k == 1 { "" } else { "s" };
    ctx.out.note(&format!(
        "pull: {threads} thread{}, {} file{}; {written} written, {unchanged} unchanged{}",
        s(threads),
        planned.len(),
        s(planned.len()),
        if removed > 0 { format!(", {removed} removed") } else { String::new() }
    ));
    if filled > 0 {
        ctx.out.note(&format!(
            "{filled} answer{} written into {}; push to record {}",
            s(filled),
            annotary_renderer::questions::SITE_FILE,
            if filled == 1 { "it" } else { "them" }
        ));
    }
    if n != head {
        ctx.out.note(&format!("(name on v{n} was \"{name}\"; Threads as they were on v{n}; head is v{head})"));
    }
    if ctx.out.is_json() {
        let mut rec = Map::new();
        rec.insert("md".into(), json!(dir_word));
        rec.insert("sidecar".into(), json!(sc_file));
        rec.insert("version".into(), json!(n));
        rec.insert("name".into(), json!(name));
        rec.insert("id".into(), json!(id));
        rec.insert("vault".into(), doc["vault"].clone());
        rec.insert("threads".into(), json!(threads));
        rec.insert("assets".into(), json!(planned.len()));
        rec.insert("written".into(), json!(written));
        rec.insert("answers".into(), json!(filled));
        return ctx.out.json_records(&super::pull::FIELDS, vec![rec], true);
    }
    if ctx.out.tty {
        ctx.out.line(&format!("{dir_word}  {sc_file}  v{n}"));
    } else {
        ctx.out.line(&format!("{dir_word}\t{sc_file}\tv{n}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // spec: S51-12
    #[test]
    fn finds_resource_references_and_leaves_navigation_out() {
        let html = r#"<html><head><link rel="stylesheet" href="https://cdn.example.com/a.css">
            <script src='//cdn.example.com/x.js'></script><style>body{background:url("https://img.example.com/b.png")}</style></head>
            <body><a href="https://example.com/">link</a><img srcset="https://img.example.com/1.png 1x, local.png 2x" src=local.png>
            <div style="background:url(https://img.example.com/c.png)"></div><form action="https://example.com/f"></form></body></html>"#;
        let refs: Vec<String> = html_refs(html).into_iter().filter(|r| is_external(r)).collect();
        assert_eq!(
            refs,
            [
                "https://cdn.example.com/a.css",
                "//cdn.example.com/x.js",
                "https://img.example.com/b.png",
                "https://img.example.com/1.png",
                "https://img.example.com/c.png"
            ]
        );
        assert_eq!(
            css_refs("@import 'https://f.example.com/x.css'; a{b:url( ./x.woff2 )}"),
            ["./x.woff2", "https://f.example.com/x.css"]
        );
    }

    // spec: S51-12
    #[test]
    fn bundling_refuses_anything_but_public_addresses() {
        for bad in [
            "127.0.0.1",
            "10.1.2.3",
            "172.16.0.1",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "::1",
            "fe80::1",
            "fd00::1",
            "::ffff:127.0.0.1",
            "::ffff:169.254.169.254",
            "64:ff9b::a9fe:a9fe",
            "224.0.0.1",
        ] {
            assert!(!is_public(bad.parse().unwrap()), "{bad}");
        }
        // Carrier-grade NAT: the first and last addresses of its range, and the one after it.
        assert!(!is_public(IpAddr::V4(std::net::Ipv4Addr::new(100, 64, 0, 0))));
        assert!(!is_public(IpAddr::V4(std::net::Ipv4Addr::new(100, 127, 255, 255))));
        assert!(is_public(IpAddr::V4(std::net::Ipv4Addr::new(100, 128, 0, 0))));
        for ok in ["93.184.216.34", "2606:4700::1111", "1.1.1.1"] {
            assert!(is_public(ok.parse().unwrap()), "{ok}");
        }
        for url in [
            "http://127.0.0.1/x.js",
            "http://169.254.169.254/latest/meta-data/",
            "http://10.9.8.7:8080/a.css",
            "http://192.168.1.1/",
            "http://[::1]/x",
            "http://localhost/x.js",
        ] {
            let e = fetch_public(url).unwrap_err();
            assert!(e.contains("not a public address"), "{url}: {e}");
        }
        assert!(parse_target("http://user@example.com/").is_none(), "no credentials in a URL");
        assert!(parse_target("ftp://example.com/").is_none());
    }

    // spec: S51-12
    #[test]
    fn bundling_rewrites_the_upload_into_vendor_files() {
        let mut files = vec![
            SiteFile { path: "index.html".into(), bytes: br#"<link href="https://cdn.example.com/s.css" rel=stylesheet><script src="https://cdn.example.com/x.js"></script>"#.to_vec() },
            SiteFile { path: "css/site.css".into(), bytes: b"@import 'https://cdn.example.com/s.css';".to_vec() },
        ];
        let fetch = |u: &str| -> Result<(Vec<u8>, Option<String>), String> {
            match u {
                "https://cdn.example.com/s.css" => {
                    Ok((b"@font-face{src:url(fonts/f.woff2)}".to_vec(), Some("text/css".into())))
                }
                "https://cdn.example.com/fonts/f.woff2" => Ok((b"FONT".to_vec(), None)),
                "https://cdn.example.com/x.js" => Ok((b"js()".to_vec(), Some("text/javascript".into()))),
                other => Err(format!("unexpected {other}")),
            }
        };
        let b = bundle(&mut files, &fetch).unwrap();
        let paths: Vec<&str> = b.added.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths.len(), 3, "{paths:?}");
        assert!(paths.iter().all(|p| p.starts_with("_vendor/")));
        let css = &b.map["https://cdn.example.com/s.css"];
        let index = String::from_utf8(files[0].bytes.clone()).unwrap();
        assert!(index.contains(&format!("href=\"{css}\"")) && !index.contains("https://"), "{index}");
        let site = String::from_utf8(files[1].bytes.clone()).unwrap();
        assert_eq!(site, format!("@import '../{css}';"));
        let vendored = b.added.iter().find(|f| &f.path == css).unwrap();
        let v = String::from_utf8(vendored.bytes.clone()).unwrap();
        assert!(v.contains("url(") && !v.contains("fonts/f.woff2") && v.contains(".woff2"), "{v}");
        // A page writes a multi-parameter URL with `&amp;`: the rewrite still finds it.
        let mut amp = vec![SiteFile {
            path: "index.html".into(),
            bytes: br#"<link rel=stylesheet href="https://fonts.example.com/css?family=A&amp;display=swap">"#.to_vec(),
        }];
        let b = bundle(&mut amp, &|u: &str| {
            assert_eq!(u, "https://fonts.example.com/css?family=A&display=swap");
            Ok((b"a{}".to_vec(), Some("text/css".into())))
        })
        .unwrap();
        let page = String::from_utf8(amp[0].bytes.clone()).unwrap();
        assert!(!page.contains("fonts.example.com") && page.contains(&b.added[0].path), "{page}");
        // A file larger than the cap or a refused address stops the push.
        let mut again =
            vec![SiteFile { path: "index.html".into(), bytes: b"<img src=\"http://10.9.8.6/a.png\">".to_vec() }];
        let e = bundle(&mut again, &|u| fetch_public(u)).unwrap_err();
        assert_eq!((e.exit, e.kind.as_str()), (Exit::Refused, "bundle"));
    }

    /// A loopback server answering `GET /x.js` with `ok` and `GET /r` with a redirect to
    /// `http://inner.test:{port}/x.js`. Answers its port and the paths it was asked for.
    fn tiny_server() -> (u16, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let log = asked.clone();
        std::thread::spawn(move || {
            for mut s in l.incoming().flatten() {
                let mut buf = [0u8; 4096];
                let n = s.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                log.lock().unwrap().push(path.clone());
                let resp = if path == "/r" {
                    format!(
                        "HTTP/1.1 302 Found\r\nLocation: http://inner.test:{port}/x.js\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    )
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: text/javascript\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_string()
                };
                let _ = s.write_all(resp.as_bytes());
            }
        });
        (port, asked)
    }

    // spec: S59-01
    #[test]
    fn a_fetch_connects_only_to_the_address_it_checked() {
        let (port, asked) = tiny_server();
        // The first lookup answers the allowed address, any later one another: a fetch that
        // looked the name up again would connect elsewhere and fail.
        let lookups = std::cell::Cell::new(0);
        let resolve = |host: &str, p: u16| -> std::io::Result<Vec<SocketAddr>> {
            assert_eq!(host, "files.test");
            lookups.set(lookups.get() + 1);
            let ip = if lookups.get() == 1 { [127, 0, 0, 1] } else { [127, 0, 0, 2] };
            Ok(vec![SocketAddr::from((ip, p))])
        };
        let allowed = |ip: IpAddr| ip == IpAddr::from([127, 0, 0, 1]);
        let (bytes, ty) = fetch_checked(&format!("http://files.test:{port}/x.js"), &resolve, &allowed).unwrap();
        assert_eq!((bytes.as_slice(), ty.as_deref()), (&b"ok"[..], Some("text/javascript")));
        assert_eq!(lookups.get(), 1, "one lookup per hop");
        assert_eq!(*asked.lock().unwrap(), ["/x.js"]);
    }

    // spec: S59-01
    #[test]
    fn a_redirect_is_looked_up_and_checked_again() {
        let (port, asked) = tiny_server();
        let resolve = |host: &str, p: u16| -> std::io::Result<Vec<SocketAddr>> {
            match host {
                "files.test" => Ok(vec![SocketAddr::from(([127, 0, 0, 1], p))]),
                "inner.test" => Ok(vec![SocketAddr::from(([10, 9, 8, 5], p))]),
                other => panic!("unexpected lookup {other}"),
            }
        };
        let allowed = |ip: IpAddr| ip == IpAddr::from([127, 0, 0, 1]);
        let e = fetch_checked(&format!("http://files.test:{port}/r"), &resolve, &allowed).unwrap_err();
        assert!(e.contains("inner.test resolved to 10.9.8.5, not a public address"), "{e}");
        assert_eq!(*asked.lock().unwrap(), ["/r"], "the refused hop is never requested");
    }

    #[test]
    fn targets_parse_and_join() {
        let t = parse_target("https://cdn.example.com:8443/a/b.css?v=1").unwrap();
        assert_eq!((t.host.as_str(), t.port, t.path.as_str()), ("cdn.example.com", 8443, "/a/b.css?v=1"));
        assert_eq!(t.join("../f.woff").unwrap().url(), "https://cdn.example.com:8443/a/../f.woff");
        assert_eq!(t.join("/r.png").unwrap().url(), "https://cdn.example.com:8443/r.png");
        assert_eq!(parse_target("//x.example.com").unwrap().url(), "https://x.example.com/");
    }
}
