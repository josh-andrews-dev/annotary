//! Questions on the web pages, in Rust (the browser tests are `tests/web/questions.spec.ts`): the
//! table's pills and the Decision Cards in the first paint, the counts, a decided Question, the
//! read-only states, the card of a Question's Thread, and pages without Questions left as they were.

use annotary::testing::TestServer;
use annotary_sidecar::identity::sha256_hex;
use serde_json::{Value, json};

const PLAN: &str = "# Plan\n\n| Decision | Options | Recommended | Decided |\n|---|---|---|---|\n| D1 | A, B | A | |\n| D2 | A, B | B | done: B |\n\n## D1. Where it runs\n\n- A. The existing box.\n- B. A new VM.\n";

fn upload(ts: &TestServer, md: &str) -> String {
    let hash = sha256_hex(md.as_bytes());
    ureq::put(format!("{}/api/v1/blobs/{hash}", ts.url))
        .header("Authorization", format!("Bearer {}", ts.owner_token))
        .content_type("application/octet-stream")
        .send(md.as_bytes())
        .unwrap();
    hash
}

fn create(ts: &TestServer, name: &str, md: &str) -> String {
    let hash = upload(ts, md);
    let (_, d) =
        ts.post("/api/v1/docs", Some(&ts.owner_token), &json!({ "vault": "notes", "name": name, "md_hash": hash }));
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

/// The page up to the end of the Document (the inlined script holds the same class names).
fn rendered(html: &str) -> &str {
    &html[..html.find("</article>").unwrap()]
}

fn answer(ts: &TestServer, id: &str, key: &str, option: &str, version: u32) {
    let r = ureq::put(format!("{}/api/v1/docs/{id}/questions/{key}/answer", ts.url))
        .header("Authorization", format!("Bearer {}", ts.owner_token))
        .send_json(json!({ "option": option, "version": version }))
        .unwrap();
    assert!(r.status().is_success());
}

// spec: S50-11, S50-12, S54-01
#[test]
fn the_table_keeps_its_prose_and_the_cards_are_in_the_first_paint() {
    let ts = TestServer::start();
    let id = create(&ts, "plan", PLAN);
    answer(&ts, &id, "D1", "B", 1);
    let html = page(&ts, &format!("/d/{id}"));
    let doc = rendered(&html);
    // Nothing is spliced into the prose but one pill per Question, in its Decided cell.
    for gone in ["cd-qrow", "cd-qradio", "cd-qcell", "<input type=\"radio\""] {
        assert!(!html.contains(gone), "{gone} is retired");
    }
    assert!(doc.contains("<li data-l=\"10-10\">A. The existing box.</li>"), "{doc}");
    assert!(doc.contains("<button type=\"button\" class=\"cd-qx cd-qpill cd-dst-mine\" data-q=\"D1\" aria-controls=\"cd-dpanel\">D1 \u{b7} Answered: B \u{2192}</button></td>"), "{doc}");
    assert!(
        doc.contains("done: B <button type=\"button\" class=\"cd-qx cd-qpill cd-dst-done\" data-q=\"D2\""),
        "{doc}"
    );
    // A cell that does not start with an Option id reads as written (cut at 24 characters).
    assert!(doc.contains("D2 \u{b7} Decided: done: B \u{2192}"), "{doc}");
    // The panel: hidden, after the Document, a card per Question.
    let panel = &html[html.find("<aside class=\"cd-dpanel\" id=\"cd-dpanel\"").expect("the panel")..];
    let panel = &panel[..panel.find("</aside>").unwrap()];
    assert!(panel.contains("aria-label=\"Decisions\" tabindex=\"-1\" hidden>"), "{panel}");
    // D1: its title, its state, a full-width row per Option with its words, Recommended and who chose it.
    assert!(panel.contains("<span class=\"cd-dkey\">D1</span><span class=\"cd-dtitle\" id=\"cd-dqt-D1\">Where it runs</span><span class=\"cd-dstate\">Answered: B</span>"), "{panel}");
    assert!(panel.contains("data-o=\"A\" aria-pressed=\"false\">"), "{panel}");
    assert!(
        panel.contains(
            "<span class=\"cd-dok\">A</span> <b>The existing box</b><span class=\"cd-drec\">Recommended</span>"
        ),
        "{panel}"
    );
    assert!(panel.contains("data-o=\"B\" aria-pressed=\"true\">"), "{panel}");
    assert!(panel.contains("<span class=\"cd-dvote\"><span class=\"cd-dv\">@rowan</span></span>"), "{panel}");
    assert!(panel.contains("class=\"cd-dopt cd-dother\" data-o=\"other\""), "{panel}");
    assert!(panel.contains("Discuss in Thread \u{2192}</button>"), "{panel}");
    // D2 is decided: a closed card that says so, its rows disabled.
    assert!(panel.contains("<details class=\"cd-dcard cd-ddone cd-dst-done\" data-q=\"D2\""), "{panel}");
    assert!(panel.contains("<span class=\"cd-dstate\">Decided: done: B</span></summary>"), "{panel}");
    // The footer and the header: 2 of 2 answered (D1 by me, D2 decided); nothing left to accept.
    assert!(panel.contains("<span class=\"cd-qsum\" id=\"cd-qsum\">2 of 2 answered</span>"), "{panel}");
    assert!(
        panel.contains("id=\"cd-qaccept\" aria-keyshortcuts=\"K\" hidden>Accept recommended (0)</button>"),
        "{panel}"
    );
    assert!(html.contains("id=\"cd-qopen\" aria-controls=\"cd-dpanel\" aria-expanded=\"false\" title=\"2 of 2 answered\">Decisions <b id=\"cd-qopen-n\">2/2</b></button>"));
    // The script and styles come along, and the data names the Questions.
    assert!(html.contains(".cd-dopt{") && html.contains("function focusCard"));
    let start = html.find("id=\"cd-data\">").unwrap() + 13;
    let data: Value = serde_json::from_str(&html[start..start + html[start..].find("</script>").unwrap()]).unwrap();
    assert_eq!(data["questions"][0]["key"], "D1");
    assert_eq!(data["questions"][0]["options"][1]["text"], "A new VM");
}

// spec: S50-12, S54-01
#[test]
fn read_only_states_and_pages_without_questions() {
    let ts = TestServer::start();
    let id = create(&ts, "plan", PLAN.replace("| D2 | A, B | B | done: B |", "| D2 | A, B | B | |").as_str());
    // Accept recommended counts the undecided Questions with a Recommended I have not answered.
    let html = page(&ts, &format!("/d/{id}"));
    assert!(html.contains("0 of 2 answered") && html.contains(">Accept recommended (2)</button>"), "{html}");
    assert!(html.contains("D2 \u{b7} Needs answer \u{2192}"));
    answer(&ts, &id, "D1", "A", 1);
    // A new Version: v1 is read-only, its rows disabled, its Answers shown as they stood.
    let hash = upload(&ts, &format!("{PLAN}\nMore.\n"));
    let (s, v) = ts.post(
        &format!("/api/v1/docs/{id}/versions"),
        Some(&ts.owner_token),
        &json!({ "name": "plan", "md_hash": hash, "base_version": 1, "discard_answers": true }),
    );
    assert_eq!(s, 201, "{v}");
    let old = page(&ts, &format!("/d/{id}/v/1"));
    let old = markup(&old);
    assert!(old.contains("data-o=\"A\" aria-pressed=\"true\" disabled>"), "{old}");
    assert!(!old.contains("id=\"cd-qaccept\"") && !old.contains("cd-ddiscuss") && !old.contains("cd-dnote-in"));
    // A deleted Document: read-only too.
    ts.store.delete_document(&ts.owner_id, &id).unwrap();
    let del = page(&ts, &format!("/d/{id}"));
    assert!(del.contains("class=\"cd-dopt\" data-o=\"B\" aria-pressed=\"false\" disabled>"), "{del}");
    // Without Questions: no pill, no panel, no Question script or styles, on the Document and the list.
    let plain = create(&ts, "notes", "# Notes\n\nNothing to decide.\n");
    let html = page(&ts, &format!("/d/{plain}"));
    assert!(!html.contains("cd-dpanel") && !html.contains(".cd-dopt{") && !html.contains("cd-qopen"));
    assert!(html.contains("</article></main></div>"), "a Markdown page without Questions is as it was");
    let list = page(&ts, "/");
    assert!(!list.contains("cd-dpanel") && !list.contains(".cd-dopt{"));
}

// spec: S50-09, S50-12
#[test]
fn a_question_threads_card_leads_with_its_answers() {
    let ts = TestServer::start();
    let id = create(&ts, "plan", PLAN);
    answer(&ts, &id, "D1", "A", 1);
    let (s, _) = ts.post(
        &format!("/api/v1/docs/{id}/threads"),
        Some(&ts.owner_token),
        &json!({ "subject": "span", "question": "D1", "body": "Why A?", "version": 1 }),
    );
    assert_eq!(s, 201);
    let (s, _) = ts.post(
        &format!("/api/v1/docs/{id}/threads"),
        Some(&ts.owner_token),
        &json!({ "subject": "document", "body": "Ship?", "options": ["Yes", "Wait"], "version": 1 }),
    );
    assert_eq!(s, 201);
    answer(&ts, &id, "t2", "B", 1);
    let html = page(&ts, &format!("/d/{id}"));
    assert!(html.contains("<div class=\"cd-qx cd-qans\" data-q=\"D1\"><span class=\"cd-qkey\">D1</span> <span class=\"cd-qwho\">A @rowan</span></div>"), "{html}");
    assert!(html.contains("<div class=\"cd-qx cd-qans\" data-q=\"t2\" role=\"group\""));
    assert!(
        html.contains("Wait</button>")
            && html.contains("<span class=\"cd-qwho\" aria-live=\"polite\">Wait @rowan</span>")
    );
    // The fragment draws the same card.
    let r = ureq::get(format!("{}/d/{id}/t/t2", ts.url))
        .header("Authorization", format!("Bearer {}", ts.owner_token))
        .call()
        .unwrap()
        .into_body()
        .read_to_string()
        .unwrap();
    let frag: Value = serde_json::from_str(&r).unwrap();
    assert!(frag["html"].as_str().unwrap().contains("Wait @rowan"), "{frag}");
}
