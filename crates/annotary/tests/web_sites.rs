//! The site review workbench's server side (ADR 0003, `docs/dev/sites.md`): the first paint of a
//! site's Document page, its Decisions tab, Compare's side-by-side pages, the list's Site pill and
//! a site Question's page Thread. The browser half is `tests/web/sites.spec.ts`.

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
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The commit body of a site from `(path, content)` files; `index.html` is the entry.
fn site_body(ts: &TestServer, files: &[(&str, &str)]) -> Value {
    let manifest: Vec<Value> =
        files.iter().map(|(p, c)| json!({ "ref": p, "hash": upload(ts, c.as_bytes()), "type": ty(p) })).collect();
    let entry = files.iter().find(|(p, _)| *p == "index.html").map(|(_, c)| *c).unwrap_or("");
    json!({ "vault": "notes", "name": "fieldnotes", "kind": "site", "entry_path": "index.html",
            "md_hash": sha256_hex(entry.as_bytes()), "manifest": manifest })
}

const INDEX: &str = "<!doctype html><html><head><title>Home</title></head><body><h1 id=\"hero\">Ship faster</h1><a href=\"pricing.html\">Pricing</a></body></html>";
const PRICING: &str = "<html><head></head><body><h1>Pricing</h1><div id=\"pro\">Pro $19</div></body></html>";
const QS: &str = r#"{"questions":[{"key":"D1","title":"Default billing toggle","page":"pricing.html#billing","options":[{"id":"A","label":"Annual pre-selected","desc":"Shows the yearly price first"},{"id":"B","label":"Monthly pre-selected"}],"recommended":"A"}]}"#;

fn create(ts: &TestServer, files: &[(&str, &str)]) -> String {
    let (s, d) = ts.post("/api/v1/docs", Some(&ts.owner_token), &site_body(ts, files));
    assert_eq!(s, 201, "{d}");
    d["id"].as_str().unwrap().to_string()
}

fn page(ts: &TestServer, path: &str) -> String {
    let mut r = ureq::get(format!("{}{path}", ts.url))
        .header("Accept", "text/html")
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .unwrap();
    r.body_mut().read_to_string().unwrap()
}

/// The page's body up to its data (the inlined styles and scripts hold the same class names).
fn markup(html: &str) -> &str {
    &html[html.find("<body>").unwrap()..html.find("<script type=\"application/json\" id=\"cd-data\">").unwrap()]
}

fn data(html: &str) -> Value {
    let start = html.find("id=\"cd-data\">").unwrap() + 13;
    serde_json::from_str(&html[start..start + html[start..].find("</script>").unwrap()]).unwrap()
}

fn thread(ts: &TestServer, id: &str, body: Value) -> (u16, Value) {
    ts.post(&format!("/api/v1/docs/{id}/threads"), Some(&ts.owner_token), &body)
}

// spec: S53-01, S54-04
#[test]
fn a_sites_page_is_the_workbench_in_its_first_paint() {
    let ts = TestServer::start();
    let id = create(&ts, &[("index.html", INDEX), ("pricing.html", PRICING), ("annotary.questions.json", QS)]);
    let (s, _) = thread(
        &ts,
        &id,
        json!({ "subject": "html_pin", "path": "pricing.html", "selector": "#pro", "quote": {"exact": "Pro $19"}, "body": "Per seat?" }),
    );
    assert_eq!(s, 201);
    let (s, _) = thread(&ts, &id, json!({ "subject": "html_page", "path": "index.html", "body": "Reads well." }));
    assert_eq!(s, 201);
    let html = page(&ts, &format!("/d/{id}"));
    let m = markup(&html);
    assert!(m.contains("class=\"cd-app cd-docpage cd-sitepage"), "{m}");
    // The site bar: the Page Switcher (every page, the entry checked), the modes, the widths.
    assert!(m.contains("<code class=\"cd-pgname\" id=\"cd-pgname\">index.html</code><span class=\"cd-pgpos\" id=\"cd-pgpos\">1 of 2</span>"), "{m}");
    assert!(m.contains("role=\"menuitemradio\" aria-checked=\"true\" data-page=\"index.html\""), "{m}");
    assert!(m.contains("role=\"menuitemradio\" aria-checked=\"false\" data-page=\"pricing.html\""), "{m}");
    assert!(m.contains("<button type=\"button\" data-mode=\"interact\" aria-pressed=\"true\" aria-keyshortcuts=\"I\">Interact</button><button type=\"button\" data-mode=\"comment\" aria-pressed=\"false\" aria-keyshortcuts=\"C\">Comment</button>"), "{m}");
    assert!(
        m.contains("data-width=\"desktop\" aria-pressed=\"true\">Desktop</button>") && m.contains(">Phone</button>")
    );
    assert!(m.contains("id=\"cd-qopen\"") && m.contains("id=\"cd-railbtn\""), "{m}");
    // The frame: opaque, on a fresh session's review URL.
    let frame = m.split("<iframe").nth(1).unwrap().split('>').next().unwrap();
    assert!(frame.contains("sandbox=\"allow-scripts allow-forms\"") && !html.contains("allow-same-origin"), "{frame}");
    assert!(frame.contains("/index.html?review=1\""), "{frame}");
    // The rail: both tabs, the page filter, the add buttons, the cards naming their pages.
    assert!(m.contains("id=\"cd-tab-threads\" aria-controls=\"cd-wbthreads\" aria-selected=\"true\">Threads (<span id=\"cd-tabn-t\">2</span>)"), "{m}");
    assert!(m.contains("id=\"cd-tab-dec\" aria-controls=\"cd-dpanel\" aria-selected=\"false\" tabindex=\"-1\">Decisions (<span id=\"cd-tabn-d\">0/1</span>)"), "{m}");
    assert!(
        m.contains("data-scope=\"page\" aria-pressed=\"true\">This page</button>")
            && m.contains("All pages (<span id=\"cd-alln\">2</span>)")
    );
    assert!(
        m.contains("id=\"cd-addpage\">+ Comment on page</button>")
            && m.contains("id=\"cd-addsite\">+ Comment on site</button>")
    );
    assert!(m.contains("data-t=\"t1\" id=\"cd-t1\" data-page=\"pricing.html\""), "{m}");
    assert!(m.contains("data-t=\"t2\" id=\"cd-t2\" data-page=\"index.html\""), "{m}");
    // The Decisions tab: the same Decision Card, with its page chip.
    assert!(m.contains("<button type=\"button\" class=\"cd-dpage\" data-page=\"pricing.html#billing\""), "{m}");
    assert!(m.contains("<b>Annual pre-selected</b><span class=\"cd-drec\">Recommended</span></span><span class=\"cd-ddesc\">Shows the yearly price first</span>"), "{m}");
    // The data: the pages, the entry, the session; each pin's page, selector and quote.
    let d = data(&html);
    assert_eq!(d["site"]["pages"], json!(["index.html", "pricing.html"]));
    assert_eq!(d["site"]["entry"], "index.html");
    assert!(d["site"]["base_url"].as_str().unwrap().starts_with("/s/") && d["site"]["expires_at"].is_string());
    let t1 = d["threads"].as_array().unwrap().iter().find(|t| t["id"] == "t1").unwrap();
    assert_eq!(
        (t1["page"].as_str(), t1["selector"].as_str(), t1["pq"].as_str()),
        (Some("pricing.html"), Some("#pro"), Some("Pro $19"))
    );
    // The script and the styles are the site's.
    assert!(html.contains(".cd-wbrail{") && html.contains("cd-site-show-pins"));
    // An older Version: no Comment mode, no add buttons.
    let (s, _) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &json!({ "name": "fieldnotes", "kind": "site", "entry_path": "index.html", "base_version": 1,
                 "md_hash": sha256_hex(INDEX.as_bytes()),
                 "manifest": site_body(&ts, &[("index.html", INDEX), ("pricing.html", "<p>Pricing v2</p>"), ("annotary.questions.json", QS)])["manifest"] }),
    );
    assert_eq!(s, 201);
    let old = page(&ts, &format!("/d/{id}/v/1"));
    let om = markup(&old);
    assert!(
        om.contains(
            "aria-keyshortcuts=\"C\" disabled title=\"Switch to the latest Version to comment\">Comment</button>"
        ),
        "{om}"
    );
    assert!(!om.contains("id=\"cd-addpage\""));
}

// spec: S53-01, S53-08
#[test]
fn the_list_marks_a_site_and_markdown_pages_carry_none_of_it() {
    let ts = TestServer::start();
    create(&ts, &[("index.html", INDEX), ("pricing.html", PRICING)]);
    let list = page(&ts, "/");
    assert!(list.contains("<a class=\"cd-docname\" href=\"/d/"), "{list}");
    assert!(list.contains(" <span class=\"cd-chip\">Site \u{b7} 2 pages</span>"), "{list}");
    assert!(!list.contains(".cd-wbrail{") && !list.contains("cd-site-show-pins") && !list.contains("cd-sitepage"));
    let md = upload(&ts, b"# plan\n\nText.\n");
    let (_, d) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({"vault": "notes", "name": "plan", "md_hash": md}));
    let mdp = page(&ts, &format!("/d/{}", d["id"].as_str().unwrap()));
    assert!(!mdp.contains(".cd-wbrail{") && !mdp.contains("cd-site-show-pins") && !mdp.contains("cd-sitepage"));
    let list = page(&ts, "/");
    assert_eq!(list.matches("Site \u{b7}").count(), 1, "a Markdown row has no pill");
}

// spec: S53-07
#[test]
fn compare_shows_a_page_of_both_versions_side_by_side() {
    let ts = TestServer::start();
    let id = create(&ts, &[("index.html", INDEX), ("pricing.html", PRICING)]);
    let (s, v) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &json!({ "name": "fieldnotes", "kind": "site", "entry_path": "index.html", "base_version": 1,
                 "md_hash": sha256_hex(INDEX.as_bytes()),
                 "manifest": site_body(&ts, &[("index.html", INDEX), ("pricing.html", "<p>Pricing v2</p>"), ("faq.html", "<p>FAQ</p>")])["manifest"] }),
    );
    assert_eq!(s, 201, "{v}");
    let html = page(&ts, &format!("/d/{id}/diff?from=1&to=2"));
    // The Compare page has no data: its body runs to its first script.
    let m = &html[html.find("<body>").unwrap()..html.find("<script type=\"module\">").unwrap()];
    // The files that changed, then the picker over every page, opening on the first that changed.
    assert!(m.contains("id=\"cd-dxfiles\"") && m.contains("<code>faq.html</code>"), "{m}");
    assert!(m.contains("<select id=\"cd-dxpage\"><option value=\"faq.html\" selected>faq.html (added)</option><option value=\"index.html\">index.html</option><option value=\"pricing.html\">pricing.html (changed)</option></select>"), "{m}");
    // Two frames, each on its own session; v1 has no faq.html, so it says so.
    let sides: Vec<&str> = m.split("<section class=\"cd-dxside\"").skip(1).collect();
    assert_eq!(sides.len(), 2, "{m}");
    assert!(
        sides[0].contains("<h3>v1</h3>")
            && sides[0].contains(" hidden></iframe>")
            && sides[0].contains("<p class=\"cd-dxgone\">This page isn't in v1.</p>"),
        "{}",
        sides[0]
    );
    assert!(
        sides[1].contains("<h3>v2</h3>")
            && sides[1].contains("/faq.html?review=1\"")
            && sides[1].contains("class=\"cd-dxgone\" hidden>"),
        "{}",
        sides[1]
    );
    let base = |s: &str| s.split("data-base=\"").nth(1).unwrap().split('"').next().unwrap().to_string();
    assert_ne!(base(sides[0]), base(sides[1]), "one content session per Version");
    for s in &sides {
        assert!(s.contains("sandbox=\"allow-scripts allow-forms\""));
    }
    assert!(!html.contains("allow-same-origin"));
    assert!(html.contains(".cd-dxsite{") && html.contains("cd-dxpage"), "the workbench's styles and script");
}

// spec: S53-09
#[test]
fn a_site_questions_thread_is_a_page_thread() {
    let ts = TestServer::start();
    let id = create(&ts, &[("index.html", INDEX), ("pricing.html", PRICING), ("annotary.questions.json", QS)]);
    // A Question's Thread was a span Thread only, which a site refuses.
    let (s, t) = thread(
        &ts,
        &id,
        json!({ "subject": "html_page", "path": "pricing.html", "question": "D1", "body": "Why annual?", "version": 1 }),
    );
    assert_eq!(s, 201, "{t}");
    assert_eq!((t["subject"].as_str(), t["question"].as_str()), (Some("html_page"), Some("D1")), "{t}");
    assert_eq!(t["anchor"]["current"]["path"], "pricing.html", "{t}");
    assert!(t["anchor"]["original"]["range"].is_null(), "{t}");
    // One per key; a span is still no Thread for a site.
    let (s, e) =
        thread(&ts, &id, json!({ "subject": "html_page", "path": "index.html", "question": "D1", "body": "Again" }));
    assert_eq!((s, e["error"].as_str()), (409, Some("conflict")), "{e}");
    let (s, _) = thread(&ts, &id, json!({ "subject": "span", "question": "D1", "body": "As a span" }));
    assert_eq!(s, 400);
    // The Questions JSON names the Thread.
    let (_, q) = ts.get(&format!("/api/v1/docs/{id}/questions"), Some(&ts.owner_token));
    assert_eq!(q["questions"][0]["thread"], t["id"], "{q}");
}

// #108: the bridge goes first inside `<head>`, past an earlier `<header` substring.
#[test]
fn inject_bridge_finds_head_after_earlier_header_substring() {
    use annotary::server::sandbox::inject_bridge;
    let html = "<!doctype html>\n<!-- <header> placeholder -->\n<html><head><title>T</title><script>init()</script></head><body></body></html>";
    let out = inject_bridge(html, "tok123");
    let head_pos = out.find("<head>").unwrap();
    let script_pos = out.find("<script src=\"/s/tok123/_annotary/bridge.js\"></script>").unwrap();
    assert!(
        script_pos == head_pos + "<head>".len(),
        "bridge script should be inserted immediately after <head>, got: {out}"
    );
}

// #102: a site's Document and Compare pages render the same bytes on every request, from the
// first one on (an embed answer in parts re-renders the page for each part).
#[test]
fn site_pages_render_the_same_bytes_on_every_request() {
    let ts = TestServer::start();
    let id = create(&ts, &[("index.html", INDEX), ("pricing.html", PRICING)]);
    let (s, v) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &json!({ "name": "fieldnotes", "kind": "site", "entry_path": "index.html", "base_version": 1,
                 "md_hash": sha256_hex(INDEX.as_bytes()),
                 "manifest": site_body(&ts, &[("index.html", INDEX), ("pricing.html", "<p>Pricing v2</p>")])["manifest"] }),
    );
    assert_eq!(s, 201, "{v}");
    // With a Token, as an embedder sends it: no cookie session is opened per request.
    let get = |path: &str| -> String {
        ureq::get(format!("{}{path}", ts.url))
            .header("Authorization", format!("Bearer {}", ts.owner_token))
            .header("Accept", "text/html")
            .call()
            .unwrap()
            .body_mut()
            .read_to_string()
            .unwrap()
    };
    for path in [format!("/d/{id}"), format!("/d/{id}/v/1"), format!("/d/{id}/diff?from=1&to=2")] {
        let first = get(&path);
        assert!(first.contains("/s/"), "{path} opens a content session: {first}");
        let second = get(&path);
        let at = first.bytes().zip(second.bytes()).position(|(a, b)| a != b).unwrap_or(0);
        assert!(
            first == second,
            "{path} rendered different bytes the second time, from byte {at}: {:?} vs {:?}",
            &first[at.saturating_sub(80)..(at + 80).min(first.len())],
            &second[at.saturating_sub(80)..(at + 80).min(second.len())]
        );
    }
}
