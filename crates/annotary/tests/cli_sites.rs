//! HTML sites through the real binary against the in-process server (ADR 0003): `push DIR/` and
//! `push PAGE.html`, what the walk leaves out and refuses, external references (`--strict`,
//! `--bundle-externals`' address check), `show`'s pages, `thread new --page`, re-anchoring on a
//! new Version, `pull` of a site with its Answers, and `answer --note`.

use std::path::Path;
use std::process::{Command, Output};

use annotary::testing::TestServer;
use serde_json::Value;

fn run(ts: &TestServer, home: &Path, cwd: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_annotary"))
        .args(args)
        .current_dir(cwd)
        .env("HOME", home)
        .env("ANNOTARY_HOME", home.join(".annotary"))
        .env("ANNOTARY_TOKEN", &ts.owner_token)
        .env("ANNOTARY_SERVER", &ts.url)
        .env_remove("ANNOTARY_PROFILE")
        .env("ANNOTARY_TTY", "0")
        .output()
        .unwrap()
}

fn code(out: Output, want: i32) -> (String, String) {
    let (so, se) = (String::from_utf8_lossy(&out.stdout).to_string(), String::from_utf8_lossy(&out.stderr).to_string());
    assert_eq!(out.status.code(), Some(want), "stdout: {so}\nstderr: {se}");
    (so, se)
}

fn write(root: &Path, files: &[(&str, &str)]) {
    for (p, c) in files {
        let path = root.join(p);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, c).unwrap();
    }
}

const INDEX: &str = "<!doctype html><html><head><link rel=stylesheet href=css/site.css></head><body><div id=\"hero\"><h1>Ship faster</h1></div><a href=\"about.html\">About</a></body></html>";
const ABOUT: &str = "<html><body><h1>About us</h1></body></html>";
const QS: &str = r#"{"questions": [{"key": "D1", "title": "Which hero?", "options": [{"id": "A", "label": "Split"}, {"id": "B", "label": "Centered"}], "recommended": "A"}]}"#;

// spec: S51-02, S51-13, S51-09, S52-03, S52-04
#[test]
fn a_site_folder_pushes_comments_and_pulls_back() {
    let ts = TestServer::start();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("landing");
    write(
        &root,
        &[
            ("index.html", INDEX),
            ("about.html", ABOUT),
            ("css/site.css", "h1{color:red}"),
            ("annotary.questions.json", QS),
            (".git/HEAD", "ref"),
            ("node_modules/x/index.js", "x"),
            (".DS_Store", "x"),
            ("old.annotary", "{}"),
        ],
    );
    let (so, se) = code(run(&ts, home.path(), work.path(), &["push", "landing/", "-m", "first"]), 0);
    let id = so.split('\t').nth(1).unwrap().to_string();
    assert!(so.starts_with("landing\t") && so.trim_end().ends_with("\tv1"), "{so}");
    assert!(se.contains("files: 4 (2 pages), 4 new"), "{se}");
    assert!(work.path().join("landing.annotary").exists(), "the Sidecar sits beside the folder");
    let (_, v) = ts.get(&format!("/api/v1/docs/{id}/versions/1"), Some(&ts.owner_token));
    let refs: Vec<&str> = v["manifest"].as_array().unwrap().iter().map(|e| e["ref"].as_str().unwrap()).collect();
    assert_eq!(refs, ["about.html", "annotary.questions.json", "css/site.css", "index.html"]);
    // The same folder again is the head.
    let (so, _) = code(run(&ts, home.path(), work.path(), &["push", "landing"]), 0);
    assert!(so.trim_end().ends_with("already v1"), "{so}");

    // show lists the pages; thread new pins and marks a page.
    let (so, _) = code(run(&ts, home.path(), work.path(), &["show", &id]), 0);
    assert!(so.contains("pages: index.html about.html"), "{so}");
    assert!(so.contains("questions: D1=-"), "{so}");
    let (so, _) = code(
        run(
            &ts,
            home.path(),
            work.path(),
            &[
                "thread",
                "new",
                &id,
                "--page",
                "index.html",
                "--selector",
                "#hero > h1",
                "--quote",
                "Ship faster",
                "-m",
                "Bigger",
            ],
        ),
        0,
    );
    assert_eq!(so, "t1\tv1:index.html \"Ship faster\"\n");
    let (so, _) =
        code(run(&ts, home.path(), work.path(), &["thread", "new", &id, "--page", "about.html", "-m", "Tone"]), 0);
    assert_eq!(so, "t2\tpage about.html\n");
    let (_, se) =
        code(run(&ts, home.path(), work.path(), &["thread", "new", &id, "--page", "gone.html", "-m", "x"]), 5);
    assert!(se.contains("no page gone.html on head v1"), "{se}");
    code(run(&ts, home.path(), work.path(), &["thread", "new", &id, "--page", "../x.html", "-m", "x"]), 1);
    let (so, _) = code(run(&ts, home.path(), work.path(), &["thread", "show", &id, "t1"]), 0);
    assert!(so.contains("  pin: selector #hero > h1"), "{so}");
    let (so, _) = code(run(&ts, home.path(), work.path(), &["thread", "list", &id, "--json", "id,anchor"]), 0);
    let rows: Vec<Value> = serde_json::from_str(&so).unwrap();
    assert_eq!(rows[0]["anchor"]["page"], "index.html", "{so}");
    assert_eq!(rows[0]["anchor"]["selector"], "#hero > h1");

    // An Answer with a note; the push that leaves it out is refused; pull writes it in.
    let (so, _) = code(
        run(
            &ts,
            home.path(),
            work.path(),
            &["answer", &id, "D1", "other", "--note", "A third layout", "--json", "key,option,note"],
        ),
        0,
    );
    assert_eq!(so.trim(), r#"{"key":"D1","option":"other","note":"A third layout"}"#);
    std::fs::write(root.join("about.html"), "<html><body><h1>About</h1></body></html>").unwrap();
    let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "landing"]), 5);
    assert!(se.contains("D1 answered on v1 is not decided in"), "{se}");
    assert!(se.contains("question 1: \"decided\": \"Other (@rowan"), "{se}");
    let (_, se) = code(run(&ts, home.path(), work.path(), &["pull", &id]), 5);
    assert!(se.contains("landing/ has local edits since v1"), "{se}");
    let (so, se) = code(run(&ts, home.path(), work.path(), &["pull", &id, "--force"]), 0);
    assert_eq!(so, "landing/\tlanding.annotary\tv1\n");
    assert!(se.contains("1 answer written into annotary.questions.json"), "{se}");
    let qs = std::fs::read_to_string(root.join("annotary.questions.json")).unwrap();
    assert!(qs.contains("\"decided\": \"Other (@rowan"), "{qs}");
    assert_eq!(std::fs::read_to_string(root.join("about.html")).unwrap(), ABOUT, "--force put v1 back");
    // A pull again is no local edit; the filled file pushes and re-anchors.
    code(run(&ts, home.path(), work.path(), &["pull", &id]), 0);
    std::fs::write(root.join("index.html"), INDEX.replace("id=\"hero\"", "id=\"top\"")).unwrap();
    std::fs::remove_file(root.join("about.html")).unwrap();
    let (so, se) = code(run(&ts, home.path(), work.path(), &["push", "landing", "-m", "second"]), 0);
    assert!(so.trim_end().ends_with("\tv2"), "{so}");
    assert!(se.contains("threads: 2 re-anchored — 0 anchored, 1 refined, 1 orphaned"), "{se}");
    let (so, _) = code(run(&ts, home.path(), work.path(), &["thread", "list", &id]), 0);
    assert!(so.contains("v2:index.html refined \"Ship faster\""), "{so}");
    assert!(so.contains("page about.html orphaned"), "{so}");
    // An older Version pulls exact, into another folder.
    let out = work.path().join("old");
    code(run(&ts, home.path(), work.path(), &["pull", &id, "--version", "1", "--out", out.to_str().unwrap()]), 0);
    assert_eq!(std::fs::read_to_string(out.join("landing/about.html")).unwrap(), ABOUT);
    assert_eq!(std::fs::read_to_string(out.join("landing/annotary.questions.json")).unwrap(), QS);
    // Pulling the head there removes the page v2 deleted (and leaves an untracked file alone).
    std::fs::write(out.join("landing/notes.txt"), "mine").unwrap();
    let (_, se) =
        code(run(&ts, home.path(), work.path(), &["pull", &id, "--out", out.to_str().unwrap(), "--force"]), 0);
    assert!(se.contains(", 1 removed"), "{se}");
    assert!(!out.join("landing/about.html").exists());
    assert!(out.join("landing/notes.txt").exists());
}

// spec: S51-02, S51-12
#[test]
fn the_walk_refuses_what_leaves_the_site_and_warns_on_the_network() {
    let ts = TestServer::start();
    let home = tempfile::tempdir().unwrap();
    let work = tempfile::tempdir().unwrap();
    // A page pushes its folder; an entry other than index.html.
    let site = work.path().join("proto");
    write(&site, &[("home.html", "<p>home <script src=\"https://cdn.example.com/x.js\"></script></p>")]);
    let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "proto/home.html", "--strict"]), 5);
    assert!(se.contains("home.html loads https://cdn.example.com/x.js, but sites run offline"), "{se}");
    let (so, se) = code(run(&ts, home.path(), work.path(), &["push", "proto/home.html"]), 0);
    assert!(so.starts_with("proto\t"), "{so}");
    assert!(se.contains("warning: home.html loads https://cdn.example.com/x.js"), "{se}");
    let id = so.split('\t').nth(1).unwrap();
    let (_, d) = ts.get(&format!("/api/v1/docs/{id}"), Some(&ts.owner_token));
    assert_eq!(d["entry_path"], "home.html");
    // --bundle-externals never reaches a private or metadata address.
    for url in [
        "http://127.0.0.1:9/x.js",
        "http://169.254.169.254/latest/meta-data/",
        "http://10.1.2.3/a.css",
        "http://192.168.0.10/a.png",
    ] {
        let s = work.path().join("ssrf");
        let _ = std::fs::remove_dir_all(&s);
        write(&s, &[("index.html", &format!("<img src=\"{url}\">"))]);
        let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "ssrf", "--bundle-externals"]), 5);
        assert!(se.contains("not a public address"), "{url}: {se}");
    }
    // A symlink out of the folder is refused; one inside it is followed.
    let outside = work.path().join("secret.txt");
    std::fs::write(&outside, "secret").unwrap();
    let linked = work.path().join("linked");
    write(&linked, &[("index.html", "<p>x</p>"), ("real.css", "a{}")]);
    std::os::unix::fs::symlink(linked.join("real.css"), linked.join("alias.css")).unwrap();
    let (so, _) = code(run(&ts, home.path(), work.path(), &["push", "linked"]), 0);
    let lid = so.split('\t').nth(1).unwrap();
    let (_, v) = ts.get(&format!("/api/v1/docs/{lid}/versions/1"), Some(&ts.owner_token));
    assert_eq!(v["manifest"].as_array().unwrap().len(), 3);
    std::os::unix::fs::symlink(&outside, linked.join("leak.txt")).unwrap();
    let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "linked"]), 5);
    assert!(se.contains("leak.txt links outside the site"), "{se}");
    // A folder without its entry, a path under _annotary/, and --entry on Markdown.
    let bare = work.path().join("bare");
    write(&bare, &[("page.html", "<p>x</p>")]);
    let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "bare"]), 1);
    assert!(se.contains("has no index.html"), "{se}");
    let reserved = work.path().join("reserved");
    write(&reserved, &[("index.html", "<p>x</p>"), ("_annotary/bridge.js", "x")]);
    code(run(&ts, home.path(), work.path(), &["push", "reserved"]), 1);
    std::fs::write(work.path().join("plan.md"), "# plan\n").unwrap();
    code(run(&ts, home.path(), work.path(), &["push", "plan.md", "--entry", "x.html"]), 1);
    // A site onto a Markdown Document is refused before any upload.
    let (so, _) = code(run(&ts, home.path(), work.path(), &["push", "plan.md"]), 0);
    let md = so.split('\t').nth(1).unwrap();
    let (_, se) = code(run(&ts, home.path(), work.path(), &["push", "bare/page.html", "--doc", md]), 5);
    assert!(se.contains("is a Markdown Document"), "{se}");
}

// #104: re-bundling a site that already holds `_vendor/<hash>.<ext>` lists that ref once.
#[test]
fn bundle_externals_does_not_duplicate_existing_vendor_file() {
    use annotary::cli::site::{SiteFile, bundle};
    use annotary_sidecar::identity::sha256_hex;
    use serde_json::json;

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

    let css_bytes = b"body { color: #111; }\n".to_vec();
    let vendor_path = format!("_vendor/{}.css", &sha256_hex(&css_bytes)[..16]);

    // Pulled site already contains `_vendor/<hash>.css`, plus a new page referencing the same URL.
    let mut files = vec![
        SiteFile {
            path: "index.html".into(),
            bytes: format!("<link rel=\"stylesheet\" href=\"{vendor_path}\">").into_bytes(),
        },
        SiteFile {
            path: "about.html".into(),
            bytes: b"<link rel=\"stylesheet\" href=\"https://cdn.example.com/app.css\">".to_vec(),
        },
        SiteFile { path: vendor_path.clone(), bytes: css_bytes.clone() },
    ];

    let fetch = move |url: &str| -> Result<(Vec<u8>, Option<String>), String> {
        assert_eq!(url, "https://cdn.example.com/app.css");
        Ok((css_bytes.clone(), Some("text/css".into())))
    };
    let b = bundle(&mut files, &fetch).unwrap();
    // Same merge sequence as cli/site.rs::push:
    files.extend(b.added);
    files.sort_by(|x, y| x.path.cmp(&y.path));

    let ts = TestServer::start();
    let manifest: Vec<Value> = files
        .iter()
        .map(|f| {
            let ty = if f.path.ends_with(".html") { "text/html" } else { "text/css" };
            json!({ "ref": f.path, "hash": upload(&ts, &f.bytes), "type": ty })
        })
        .collect();
    let entry_hash = sha256_hex(&files.iter().find(|f| f.path == "index.html").unwrap().bytes);
    let (status, resp) = ts.post(
        "/api/v1/docs",
        Some(&ts.owner_token),
        &json!({
            "vault": "notes",
            "name": "bundled-site",
            "kind": "site",
            "entry_path": "index.html",
            "md_hash": entry_hash,
            "manifest": manifest,
        }),
    );
    assert_eq!(status, 201, "server rejected bundled site manifest: {status} {resp}");
}
