//! HTML sites against the in-process server (ADR 0003): site commits and their JSON, content
//! sessions and the `/s/{token}/…` content routes with their security headers, the sandbox
//! listener, `html_pin` / `html_page` Threads and their re-anchoring, the site diff, and Answer
//! notes.

use annotary::testing::TestServer;
use annotary_sidecar::identity::sha256_hex;
use serde_json::{Value, json};

fn upload(ts: &TestServer, bytes: &[u8]) -> String {
    let hash = sha256_hex(bytes);
    let r = ureq::put(format!("{}/api/v1/blobs/{hash}", ts.url))
        .header("Authorization", format!("Bearer {}", ts.owner_token))
        .content_type("application/octet-stream")
        .send(bytes)
        .unwrap();
    assert!(r.status().is_success());
    hash
}

fn ty(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "html" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        "svg" => "image/svg+xml",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The commit body of a site from `(path, content)` files; `index.html` is the entry.
fn site_body(ts: &TestServer, name: &str, files: &[(&str, &str)]) -> Value {
    let manifest: Vec<Value> =
        files.iter().map(|(p, c)| json!({ "ref": p, "hash": upload(ts, c.as_bytes()), "type": ty(p) })).collect();
    let entry = files.iter().find(|(p, _)| *p == "index.html").map(|(_, c)| *c).unwrap_or("");
    json!({ "vault": "notes", "name": name, "kind": "site", "entry_path": "index.html",
            "md_hash": sha256_hex(entry.as_bytes()), "manifest": manifest })
}

const INDEX: &str = "<!doctype html><html><head><title>Home</title></head><body><div id=\"hero\"><h1>Ship faster</h1></div><a href=\"about.html\">About</a></body></html>";
const ABOUT: &str = "<html><head></head><body><h1>About us</h1><p>We make tools.</p></body></html>";
const SVG: &str = "<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>";

fn create_site(ts: &TestServer) -> Value {
    let body = site_body(
        ts,
        "site",
        &[("index.html", INDEX), ("about.html", ABOUT), ("logo.svg", SVG), ("css/a.css", "h1{}")],
    );
    let (s, d) = ts.post("/api/v1/docs", Some(&ts.owner_token), &body);
    assert_eq!(s, 201, "{d}");
    d
}

struct Got {
    status: u16,
    headers: ureq::http::HeaderMap,
    body: String,
}

fn fetch(method: &str, url: &str, headers: &[(&str, &str)]) -> Got {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).build().into();
    let mut req = ureq::http::Request::builder().method(method).uri(url);
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let req = req.body(Vec::<u8>::new()).unwrap();
    let mut r = agent.run(req).unwrap();
    let status = r.status().as_u16();
    let headers = r.headers().clone();
    let body = r.body_mut().read_to_string().unwrap_or_default();
    Got { status, headers, body }
}

fn h<'a>(g: &'a Got, k: &str) -> &'a str {
    g.headers.get(k).and_then(|v| v.to_str().ok()).unwrap_or("")
}

fn session(ts: &TestServer, id: &str, body: Option<Value>) -> (u16, Value) {
    match body {
        Some(b) => ts.post(&format!("/api/v1/docs/{id}/content-session"), Some(&ts.owner_token), &b),
        None => {
            let r = ureq::post(format!("{}/api/v1/docs/{id}/content-session", ts.url))
                .header("Authorization", format!("Bearer {}", ts.owner_token))
                .config()
                .http_status_as_error(false)
                .build()
                .send_empty()
                .unwrap();
            let mut r = r;
            (r.status().as_u16(), r.body_mut().read_json().unwrap_or(Value::Null))
        }
    }
}

fn assert_secure(g: &Got) {
    assert_eq!(h(g, "x-content-type-options"), "nosniff");
    assert_eq!(h(g, "referrer-policy"), "no-referrer");
    assert_eq!(h(g, "cache-control"), "private, no-store");
    assert_eq!(h(g, "access-control-allow-origin"), "*");
    assert!(g.headers.get("set-cookie").is_none());
    assert!(h(g, "content-security-policy").starts_with("sandbox"), "{}", h(g, "content-security-policy"));
}

fn db(ts: &TestServer) -> rusqlite::Connection {
    rusqlite::Connection::open(ts.data_dir.join("store").join(annotary_store::DB_FILE)).unwrap()
}

// spec: S51-03
#[test]
fn a_site_is_a_document_of_its_own_kind() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    assert_eq!(d["kind"], "site");
    assert_eq!(d["entry_path"], "index.html");
    assert_eq!(d["page_count"], 2);
    let id = d["id"].as_str().unwrap();
    let (_, v) = ts.get(&format!("/api/v1/docs/{id}/versions/1"), Some(&ts.owner_token));
    assert_eq!((v["entry_path"].as_str(), v["page_count"].as_u64()), (Some("index.html"), Some(2)));
    assert_eq!(v["manifest"].as_array().unwrap().len(), 4);
    // Markdown says so too, and leaves the site fields out of its row.
    let md = upload(&ts, b"# plan\n");
    let (_, m) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({"vault": "notes", "name": "plan", "md_hash": md}));
    assert_eq!(m["kind"], "markdown");
    assert!(m.get("entry_path").is_none());
    // A push of the other kind is refused, both ways.
    let (s, e) = ts.post(
        &format!("/api/v1/docs/{}/versions", m["id"].as_str().unwrap()),
        Some(&ts.owner_token),
        &site_body(&ts, "plan", &[("index.html", INDEX)]),
    );
    assert_eq!((s, e["error"].as_str()), (409, Some("kind_mismatch")), "{e}");
    let (s, e) =
        ts.post(&format!("/api/v1/docs/{id}/versions"), Some(&ts.owner_token), &json!({"name": "site", "md_hash": md}));
    assert_eq!((s, e["error"].as_str()), (409, Some("kind_mismatch")), "{e}");
    // The same files again are the head.
    let (s, again) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &site_body(
            &ts,
            "site",
            &[("index.html", INDEX), ("about.html", ABOUT), ("logo.svg", SVG), ("css/a.css", "h1{}")],
        ),
    );
    assert_eq!((s, again["already"].as_bool()), (200, Some(true)), "{again}");
}

// spec: S51-02
#[test]
fn a_site_manifest_stays_inside_the_site_and_under_the_caps() {
    let ts = TestServer::start();
    for bad in ["../x.html", "a/../b.html", "_annotary/bridge.js"] {
        let body = site_body(&ts, "s", &[("index.html", INDEX), (bad, "x")]);
        let (s, e) = ts.post("/api/v1/docs", Some(&ts.owner_token), &body);
        assert_eq!((s, e["error"].as_str()), (400, Some("invalid_manifest")), "{bad}: {e}");
    }
    let mut body = site_body(&ts, "s", &[("index.html", INDEX)]);
    body["entry_path"] = json!("missing.html");
    let (s, _) = ts.post("/api/v1/docs", Some(&ts.owner_token), &body);
    assert_eq!(s, 400);
    // One file over SITE_MAX_FILES.
    let one = upload(&ts, b"x");
    let mut manifest: Vec<Value> = (0..annotary_store::caps::SITE_MAX_FILES)
        .map(|i| json!({ "ref": format!("f{i}.txt"), "hash": one, "type": "text/plain" }))
        .collect();
    manifest.push(json!({ "ref": "index.html", "hash": upload(&ts, INDEX.as_bytes()), "type": "text/html" }));
    let body = json!({ "vault": "notes", "name": "big", "kind": "site", "md_hash": sha256_hex(INDEX.as_bytes()), "manifest": manifest });
    let (s, e) = ts.post("/api/v1/docs", Some(&ts.owner_token), &body);
    assert_eq!((s, e["error"].as_str()), (413, Some("too_large")), "{e}");
}

// spec: S51-04, S51-05, S51-06, S51-08
#[test]
fn content_sessions_serve_one_version_with_strict_headers() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let (s, cs) = session(&ts, id, None);
    assert_eq!(s, 201, "{cs}");
    let token = cs["token"].as_str().unwrap().to_string();
    assert_eq!(cs["entry_url"], format!("/s/{token}/index.html"));
    assert_eq!(cs["review_entry_url"], format!("/s/{token}/index.html?review=1"));
    assert!(cs["sandbox_url"].is_null());
    // Only sha256(token) is at rest, with a 15-minute life.
    let (stored, expires): (String, String) = db(&ts)
        .query_row("SELECT token_hash, expires_at FROM content_sessions", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(stored, sha256_hex(token.as_bytes()));
    let left = expires.parse::<jiff::Timestamp>().unwrap() - jiff::Timestamp::now();
    assert!(left.get_seconds() > 14 * 60 && left.get_seconds() <= 15 * 60, "{expires}");

    let base = format!("{}/s/{token}/", ts.url);
    let page = fetch("GET", &format!("{base}index.html"), &[]);
    assert_eq!(page.status, 200);
    assert_secure(&page);
    assert_eq!(h(&page, "content-type"), "text/html; charset=utf-8");
    let csp = h(&page, "content-security-policy");
    assert!(csp.starts_with("sandbox allow-scripts allow-forms;"), "{csp}");
    assert!(!csp.contains("allow-same-origin"));
    let host = ts.url.trim_start_matches("http://");
    assert!(csp.contains(&format!("connect-src {host}/s/{token}/;")), "{csp}");
    assert!(
        csp.contains("default-src 'none'") && csp.contains("form-action 'none'") && csp.contains("base-uri 'none'")
    );
    assert!(!csp.contains("https:") && !csp.contains('*'), "no wildcard or scheme source: {csp}");
    assert_eq!(page.body, INDEX, "without review=1 the page is as pushed");
    // `/s/{token}/` opens the entry.
    let root = fetch("GET", &base, &[]);
    assert_eq!((root.status, h(&root, "location")), (302, format!("/s/{token}/index.html").as_str()));
    assert_secure(&root);
    // Subresources and SVG are sandboxed with nothing allowed.
    for p in ["logo.svg", "css/a.css"] {
        let g = fetch("GET", &format!("{base}{p}"), &[]);
        assert_eq!(g.status, 200, "{p}");
        assert_secure(&g);
        assert_eq!(h(&g, "content-security-policy"), "sandbox; default-src 'none'", "{p}");
    }
    // HEAD works; nothing else does.
    assert_eq!(fetch("HEAD", &format!("{base}index.html"), &[]).status, 200);
    for m in ["POST", "PUT", "DELETE", "PATCH"] {
        let g = fetch(m, &format!("{base}index.html"), &[]);
        assert_eq!(g.status, 405, "{m}");
        assert_secure(&g);
    }
    // Review mode injects the bridge first in <head>, served under the same prefix.
    let review = fetch("GET", &format!("{base}about.html?review=1"), &[]);
    assert!(
        review
            .body
            .starts_with(&format!("<html><head><script src=\"/s/{token}/_annotary/bridge.js\"></script></head>")),
        "{}",
        review.body
    );
    let bridge = fetch("GET", &format!("{base}_annotary/bridge.js"), &[]);
    assert_eq!((bridge.status, h(&bridge, "content-type")), (200, "text/javascript; charset=utf-8"));
    assert!(bridge.body.contains("cd-site-ready"));
    assert_secure(&bridge);

    // Unknown paths, traversal, tampered and missing tokens: 404 with the same headers.
    let tampered = format!("{}{}", &token[..31], if token.ends_with('a') { "b" } else { "a" });
    for url in [
        format!("{base}nope.html"),
        format!("{base}../index.html"),
        format!("{base}%2e%2e/index.html"),
        format!("{base}css/../index.html"),
        format!("{base}css/%2e%2e/index.html"),
        format!("{}/s/{tampered}/index.html", ts.url),
        format!("{}/s/short/index.html", ts.url),
        format!("{}/s//index.html", ts.url),
    ] {
        let g = fetch("GET", &url, &[]);
        assert_eq!(g.status, 404, "{url}");
        assert!(!g.body.contains("Ship faster"), "{url}");
    }
    // A credential does not open what a token does not: the routes read no cookie or Bearer.
    let g = fetch(
        "GET",
        &format!("{}/s/{tampered}/index.html", ts.url),
        &[("Authorization", &format!("Bearer {}", ts.owner_token)), ("Cookie", "cd_session=anything")],
    );
    assert_eq!(g.status, 404);
    let g = fetch("GET", &format!("{base}index.html"), &[("Cookie", "cd_session=bogus")]);
    assert_eq!(g.status, 200);
    // Expired: 404.
    db(&ts).execute("UPDATE content_sessions SET expires_at = '2000-01-01T00:00:00.000Z'", []).unwrap();
    assert_eq!(fetch("GET", &format!("{base}index.html"), &[]).status, 404);
    // An older Version and a Markdown Document.
    let (s, _) = session(&ts, id, Some(json!({ "version": 9 })));
    assert_eq!(s, 404);
    let md = upload(&ts, b"# plan\n");
    let (_, m) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({"vault": "notes", "name": "plan", "md_hash": md}));
    let (s, e) = session(&ts, m["id"].as_str().unwrap(), None);
    assert_eq!((s, e["error"].as_str()), (409, Some("not_a_site")));
    // Purge takes the sessions with the Document; housekeeping sweeps expired ones.
    let (s, _) = session(&ts, id, None);
    assert_eq!(s, 201);
    ts.store.sweep_content_sessions().unwrap();
    let n: i64 = db(&ts).query_row("SELECT COUNT(*) FROM content_sessions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 1, "the live one stays, the expired one went");
    let del = ureq::delete(format!("{}/api/v1/docs/{id}", ts.url))
        .header("Authorization", format!("Bearer {}", ts.owner_token))
        .call()
        .unwrap();
    assert_eq!(del.status(), 200);
    let (s, e) = ts.post(&format!("/api/v1/docs/{id}/purge"), Some(&ts.owner_token), &json!({}));
    assert_eq!(s, 200, "{e}");
    let n: i64 = db(&ts).query_row("SELECT COUNT(*) FROM content_sessions", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 0);
}

// spec: S51-04
#[test]
fn a_session_needs_read_and_ends_with_it() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let (s, _) = ts.post(&format!("/api/v1/docs/{id}/content-session"), None, &json!({}));
    assert_eq!(s, 401);
    let (mid, tok) = ts.add_member("sam");
    let (s, cs) = ts.post(&format!("/api/v1/docs/{id}/content-session"), Some(&tok), &json!({}));
    assert_eq!(s, 201, "{cs}");
    let url = format!("{}{}", ts.url, cs["entry_url"].as_str().unwrap());
    assert_eq!(fetch("GET", &url, &[]).status, 200);
    // Taking the Member's Grants away closes the capability at once.
    ts.store.set_grants(&ts.owner_id, &mid, vec![]).unwrap();
    assert_eq!(fetch("GET", &url, &[]).status, 404);
}

// spec: S51-07
#[test]
fn the_sandbox_listener_serves_site_files_and_nothing_else() {
    let ts = TestServer::start_with_sandbox();
    let sandbox = ts.sandbox_url.clone().unwrap();
    let (_, health) = ts.get("/api/v1/health", None);
    assert_eq!(health["sandbox_url"], sandbox.as_str());
    let (_, settings) = ts.get("/api/v1/settings", Some(&ts.owner_token));
    assert_eq!(settings["sandbox_url"], sandbox.as_str());
    let d = create_site(&ts);
    let (_, cs) = session(&ts, d["id"].as_str().unwrap(), None);
    let token = cs["token"].as_str().unwrap();
    assert_eq!(cs["base_url"], format!("{sandbox}/s/{token}/"));
    let page = fetch("GET", cs["entry_url"].as_str().unwrap(), &[]);
    assert_eq!(page.status, 200);
    let csp = h(&page, "content-security-policy");
    assert!(csp.contains(&format!("connect-src {sandbox}/s/{token}/;")), "{csp}");
    assert!(csp.contains(&format!("frame-ancestors {}", ts.url)), "{csp}");
    assert!(!csp.contains("'self'"), "{csp}");
    let ok = fetch("GET", &format!("{sandbox}/sandbox/health"), &[]);
    assert_eq!((ok.status, ok.body.as_str()), (200, "{\"ok\":true}"));
    // Nothing of the app on the sandbox origin, with or without a credential.
    for p in
        ["/api/v1/health", "/api/v1/docs", "/api/v1/me", "/login", "/", "/d/abc", "/settings", "/a/x", "/embed/shell"]
    {
        let g = fetch("GET", &format!("{sandbox}{p}"), &[("Authorization", &format!("Bearer {}", ts.owner_token))]);
        assert_eq!(g.status, 404, "{p}");
        assert_secure(&g);
    }
    assert_eq!(fetch("POST", &format!("{sandbox}/api/v1/login"), &[]).status, 404);
    // And no site files on the app's own origin.
    assert_eq!(fetch("GET", &format!("{}/s/{token}/index.html", ts.url), &[]).status, 404);
}

fn thread(ts: &TestServer, id: &str, body: Value) -> (u16, Value) {
    ts.post(&format!("/api/v1/docs/{id}/threads"), Some(&ts.owner_token), &body)
}

// spec: S51-09
#[test]
fn page_and_pin_threads_are_checked_against_the_head() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let (s, t1) = thread(
        &ts,
        id,
        json!({
            "subject": "html_pin", "path": "index.html", "route": "", "selector": "#hero > h1", "tag_name": "H1",
            "text": "Ship faster", "point": {"x": 500, "y": 250},
            "quote": {"exact": "Ship faster", "prefix": "", "suffix": "About"}, "body": "Bigger?"
        }),
    );
    assert_eq!(s, 201, "{t1}");
    assert_eq!(t1["subject"], "html_pin");
    let o = &t1["anchor"]["original"];
    assert_eq!(
        (o["path"].as_str(), o["selector"].as_str(), o["tag_name"].as_str()),
        (Some("index.html"), Some("#hero > h1"), Some("h1"))
    );
    assert_eq!(o["point"], json!({"x": 500, "y": 250}));
    assert_eq!(t1["anchor"]["current"]["status"], "anchored");
    let (s, t2) = thread(&ts, id, json!({ "subject": "html_page", "path": "about.html", "body": "Tone?" }));
    assert_eq!((s, t2["subject"].as_str()), (201, Some("html_page")), "{t2}");
    let (s, e) = thread(&ts, id, json!({ "subject": "html_page", "path": "gone.html", "body": "x" }));
    assert_eq!((s, e["error"].as_str()), (409, Some("page_not_on_head")), "{e}");
    assert_eq!(e["pages"], json!(["about.html", "index.html"]));
    for bad in [
        json!({ "subject": "html_pin", "path": "index.html", "body": "x" }),
        json!({ "subject": "html_pin", "path": "index.html", "selector": "a".repeat(1025), "body": "x" }),
        json!({ "subject": "html_pin", "path": "index.html", "text": "a".repeat(401), "body": "x" }),
        json!({ "subject": "html_pin", "path": "index.html", "quote": {"exact": "a".repeat(2001)}, "body": "x" }),
        json!({ "subject": "html_pin", "path": "index.html", "selector": "p", "point": {"x": 1001, "y": 0}, "body": "x" }),
        json!({ "subject": "html_page", "path": "../etc/passwd", "body": "x" }),
        json!({ "subject": "span", "range": "1:0-1:5", "body": "x" }),
    ] {
        let (s, e) = thread(&ts, id, bad.clone());
        assert_eq!(s, 400, "{bad}: {e}");
    }
    let (s, _) = thread(&ts, id, json!({ "subject": "document", "body": "Overall fine" }));
    assert_eq!(s, 201);
    // A Markdown Document takes no page Thread.
    let md = upload(&ts, b"# plan\n");
    let (_, m) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({"vault": "notes", "name": "plan", "md_hash": md}));
    let (s, _) =
        thread(&ts, m["id"].as_str().unwrap(), json!({ "subject": "html_page", "path": "index.html", "body": "x" }));
    assert_eq!(s, 400);
    // The Sidecar keeps the HTML Anchor.
    let (_, sc) = ts.get(&format!("/api/v1/docs/{id}/sidecar"), Some(&ts.owner_token));
    assert_eq!((sc["kind"].as_str(), sc["entry"].as_str()), (Some("site"), Some("index.html")));
    assert_eq!(sc["threads"][0]["anchor"]["original"]["quote"]["suffix"], "About");
}

// spec: S51-10, S51-11
#[test]
fn a_new_version_re_anchors_html_threads_and_compares_by_file() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let pin = |sel: &str, text: &str, quote: &str| {
        json!({
            "subject": "html_pin", "path": "index.html", "selector": sel, "tag_name": "h1", "text": text,
            "quote": {"exact": quote}, "body": "x"
        })
    };
    let (_, a) = thread(&ts, id, pin("#hero > h1", "Ship faster", "Ship faster"));
    let (_, b) = thread(&ts, id, pin("#missing", "Gone soon", "faster"));
    let (_, c) = thread(&ts, id, pin("#hero", "Nowhere", "nowhere at all"));
    let (_, p) = thread(&ts, id, json!({ "subject": "html_page", "path": "about.html", "body": "x" }));
    let index2 = "<html><body><section id=\"hero\"><h1>Ship faster</h1><p>now</p></section></body></html>";
    let (s, out) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &site_body(&ts, "site", &[("index.html", index2), ("new.html", "<p>n</p>"), ("css/a.css", "h1{}")]),
    );
    assert_eq!(s, 201, "{out}");
    assert_eq!(out["reanchored"]["refined"], 1, "{out}");
    let status = |t: &Value| {
        let (_, t) = ts.get(&format!("/api/v1/docs/{id}/threads/{}", t["id"].as_str().unwrap()), Some(&ts.owner_token));
        t["anchor"]["current"]["status"].as_str().unwrap().to_string()
    };
    assert_eq!(status(&a), "anchored");
    assert_eq!(status(&b), "refined");
    assert_eq!(status(&c), "orphaned");
    assert_eq!(status(&p), "orphaned", "about.html was removed");
    // Orphaned is sticky: about.html coming back does not revive the page Thread.
    let (s, _) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &site_body(&ts, "site", &[("index.html", index2), ("about.html", ABOUT)]),
    );
    assert_eq!(s, 201);
    assert_eq!(status(&p), "orphaned");
    assert_eq!(status(&a), "anchored");
    // The time-slice reads v1's placements.
    let (_, v1) = ts.get(&format!("/api/v1/docs/{id}/threads?version=1&status=all"), Some(&ts.owner_token));
    assert!(v1["threads"].as_array().unwrap().iter().all(|t| t["anchor"]["current"]["status"] == "anchored"));
    // Compare: file by file.
    let (s, cmp) = ts.get(&format!("/api/v1/docs/{id}/diff?from=1&to=2"), Some(&ts.owner_token));
    assert_eq!(s, 200, "{cmp}");
    let sd = &cmp["site_diff"];
    assert_eq!(sd["added"], json!(["new.html"]));
    assert_eq!(sd["removed"], json!(["about.html", "logo.svg"]));
    assert_eq!(sd["changed"], json!(["index.html"]));
    assert_eq!(sd["unchanged_count"], 1);
    assert_eq!(sd["pages"][0], json!({"path": "about.html", "status": "removed"}));
}

const QFILE: &str = r#"{"questions": [{"key": "D1", "title": "Which hero?", "page": "index.html#hero",
  "options": [{"id": "A", "label": "Split", "desc": "Image right"}, {"id": "B", "label": "Centered"}],
  "recommended": "A"}]}"#;

// spec: S52-02, S52-03, S52-04
#[test]
fn a_site_declares_questions_and_answers_carry_notes() {
    let ts = TestServer::start();
    let body = site_body(&ts, "site", &[("index.html", INDEX), ("annotary.questions.json", QFILE)]);
    let (s, d) = ts.post("/api/v1/docs", Some(&ts.owner_token), &body);
    assert_eq!(s, 201, "{d}");
    let id = d["id"].as_str().unwrap();
    let (_, qs) = ts.get(&format!("/api/v1/docs/{id}/questions"), Some(&ts.owner_token));
    let q = &qs["questions"][0];
    assert_eq!(
        (q["key"].as_str(), q["title"].as_str(), q["page"].as_str()),
        (Some("D1"), Some("Which hero?"), Some("index.html#hero"))
    );
    assert_eq!(q["options"][0]["text"], "Split");
    assert_eq!(q["options"][0]["desc"], "Image right");
    assert_eq!(q["rec"], "A");
    // An Answer with a note; the note is capped and needs an Answer.
    let put = |body: Value| {
        let mut r = ureq::put(format!("{}/api/v1/docs/{id}/questions/D1/answer", ts.url))
            .header("Authorization", format!("Bearer {}", ts.owner_token))
            .config()
            .http_status_as_error(false)
            .build()
            .send_json(&body)
            .unwrap();
        (r.status().as_u16(), r.body_mut().read_json::<Value>().unwrap_or(Value::Null))
    };
    let (s, a) = put(json!({ "option": "other", "note": "  A third layout  ", "version": 1 }));
    assert_eq!((s, a["changed"].as_bool()), (200, Some(true)), "{a}");
    assert_eq!(a["question"]["answers"][0]["note"], "A third layout");
    let (_, again) = put(json!({ "option": "other", "note": "A third layout", "version": 1 }));
    assert_eq!(again["changed"], false, "same Answer and note");
    let (_, moved) = put(json!({ "option": "other", "note": "Actually a fourth", "version": 1 }));
    assert_eq!(moved["changed"], true, "a new note is a change");
    assert_eq!(put(json!({ "option": "A", "note": "x".repeat(2001), "version": 1 })).0, 400);
    assert_eq!(put(json!({ "option": null, "note": "why", "version": 1 })).0, 400);
    let (_, sc) = ts.get(&format!("/api/v1/docs/{id}/sidecar"), Some(&ts.owner_token));
    assert_eq!(sc["answers"][0]["note"], "Actually a fourth");
    // The recording rule holds for a site: D1 answered, its file still undecided.
    let again = site_body(&ts, "site", &[("index.html", "<p>v2</p>"), ("annotary.questions.json", QFILE)]);
    let mut again = again;
    again["md_hash"] = json!(sha256_hex(b"<p>v2</p>"));
    let (s, e) = ts.post(&format!("/api/v1/docs/{id}/versions"), Some(&ts.owner_token), &again);
    assert_eq!((s, e["error"].as_str()), (409, Some("answers_missing")), "{e}");
    assert!(e["missing"][0]["text"].as_str().unwrap().starts_with("\"decided\": \"Other (@rowan"), "{e}");
    let filled = QFILE.replace("\"recommended\": \"A\"", "\"recommended\": \"A\", \"decided\": \"Other (@rowan)\"");
    let ok = site_body(&ts, "site", &[("index.html", "<p>v2</p>"), ("annotary.questions.json", &filled)]);
    let (s, out) = ts.post(&format!("/api/v1/docs/{id}/versions"), Some(&ts.owner_token), &ok);
    assert_eq!(s, 201, "{out}");
}

// spec: S51-14
#[test]
fn the_document_page_frames_a_site_in_an_opaque_sandbox() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let page = fetch("GET", &format!("{}/d/{id}", ts.url), &[]);
    assert_eq!(page.status, 200, "{}", page.body);
    let frame = page.body.split("<iframe").nth(1).expect("a frame").split('>').next().unwrap().to_string();
    assert!(frame.contains("sandbox=\"allow-scripts allow-forms\""), "{frame}");
    assert!(!frame.contains("allow-same-origin") && !page.body.contains("allow-same-origin"), "{frame}");
    assert!(frame.contains("/index.html?review=1\""), "{frame}");
    let src = frame.split("src=\"").nth(1).unwrap().split('"').next().unwrap();
    let inner = fetch("GET", &format!("{}{src}", ts.url), &[]);
    assert_eq!(inner.status, 200);
    assert!(inner.body.contains("_annotary/bridge.js"));
    // The list and a Markdown page carry none of it.
    let list = fetch("GET", &format!("{}/", ts.url), &[]);
    assert!(!list.body.contains("cd-site-") && !list.body.contains("<iframe"), "the list stays as it was");
    let md = upload(&ts, b"# plan\n");
    let (_, m) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({"vault": "notes", "name": "plan", "md_hash": md}));
    let mdp = fetch("GET", &format!("{}/d/{}", ts.url, m["id"].as_str().unwrap()), &[]);
    assert!(!mdp.body.contains("cd-site-frame") && !mdp.body.contains("cd-site-"));
    // Compare lists the files that changed.
    let (s, _) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &site_body(&ts, "site", &[("index.html", INDEX), ("about.html", "<p>new</p>")]),
    );
    assert_eq!(s, 201);
    let cmp = fetch("GET", &format!("{}/d/{id}/diff?from=1&to=2", ts.url), &[]);
    assert_eq!(cmp.status, 200);
    assert!(
        cmp.body.contains("id=\"cd-dxfiles\"") && cmp.body.contains("<code>about.html</code>"),
        "{}",
        cmp.body.len()
    );
}

// spec: S51-09, S51-14
#[test]
fn a_site_has_no_markdown_render_and_its_cards_name_the_page() {
    let ts = TestServer::start();
    let d = create_site(&ts);
    let id = d["id"].as_str().unwrap();
    let (s, _) = thread(
        &ts,
        id,
        json!({ "subject": "html_pin", "path": "index.html", "quote": {"exact": "Ship faster"}, "body": "Bigger?" }),
    );
    assert_eq!(s, 201);
    let (s, _) = thread(&ts, id, json!({ "subject": "html_page", "path": "about.html", "body": "Tone?" }));
    assert_eq!(s, 201);
    let page = fetch("GET", &format!("{}/d/{id}", ts.url), &[]);
    assert!(page.body.contains("<span class=\"cd-kind\">index.html</span><q>Ship faster</q>"), "the pin's card");
    assert!(page.body.contains("<span class=\"cd-kind\">page</span><q>about.html</q>"), "the page Thread's card");
    let (s, e) = ts.get(&format!("/api/v1/docs/{id}/versions/1/html"), Some(&ts.owner_token));
    assert_eq!((s, e["error"].as_str()), (409, Some("not_markdown")), "{e}");
    let (s, _) = ts.post(&format!("/api/v1/docs/{id}/rerender"), Some(&ts.owner_token), &json!({}));
    assert_eq!(s, 409);
    let (s, all) = ts.post("/api/v1/rerender", Some(&ts.owner_token), &json!({}));
    assert_eq!((s, all["documents"].as_u64()), (200, Some(0)), "{all}");
    let (_, v) = ts.get(&format!("/api/v1/docs/{id}/versions/1"), Some(&ts.owner_token));
    assert!(v["html_hash"].is_null() && v["renderer"].is_null());
}

// spec: S51-07
#[test]
fn the_sandbox_listener_stops_within_the_drain_even_with_a_stuck_connection() {
    use std::io::Write;
    let mut ts = TestServer::start_with_sandbox();
    let addr = ts.sandbox_url.clone().unwrap().trim_start_matches("http://").to_string();
    // A request that never finishes its headers keeps its connection busy, on both listeners: the
    // two drains must share one DRAIN_MAX, not run one after the other.
    let mut stuck = std::net::TcpStream::connect(&addr).unwrap();
    stuck.write_all(b"GET /sandbox/health HTTP/1.1\r\nHost: x\r\n").unwrap();
    let mut stuck_main = std::net::TcpStream::connect(ts.url.trim_start_matches("http://")).unwrap();
    stuck_main.write_all(b"GET /api/v1/health HTTP/1.1\r\nHost: x\r\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(100));
    let started = std::time::Instant::now();
    ts.shutdown();
    let took = started.elapsed();
    assert!(took < annotary::server::DRAIN_MAX + std::time::Duration::from_millis(1500), "{took:?}");
    assert!(std::net::TcpStream::connect(&addr).is_err(), "the sandbox listener is closed");
    drop(stuck);
    drop(stuck_main);
}
