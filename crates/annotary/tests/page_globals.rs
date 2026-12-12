//! Every `window.NAME` the page scripts read is either a name the browser keeps for itself (an
//! element's `id` cannot shadow it) or one the renderer keeps rendered content from taking
//! (`annotary_renderer::page_owned_id`), so a Document cannot stand in for one of the scripts'
//! globals. A new global read in `server/ui/*.js` fails here until it is one or the other.

use std::collections::BTreeSet;

/// Defined on the window itself or on `Window.prototype`, ahead of the named-element lookup.
const BROWSER_OWN: &[&str] = &[
    "EventSource",
    "fetch",
    "getSelection",
    "matchMedia",
    "origin",
    "parent",
    "performance",
    "requestAnimationFrame",
    "requestIdleCallback",
    "scrollX",
    "scrollY",
];

fn window_reads() -> BTreeSet<String> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/server/ui");
    let mut names = BTreeSet::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "js") {
            continue;
        }
        let src = std::fs::read_to_string(&path).unwrap();
        for (i, _) in src.match_indices("window.") {
            if src[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '$' || c == '.') {
                continue;
            }
            let name: String =
                src[i + 7..].chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect();
            if !name.is_empty() {
                names.insert(name);
            }
        }
    }
    names
}

// spec: S60-02
#[test]
fn every_window_global_the_page_scripts_read_is_kept_from_rendered_content() {
    let reads = window_reads();
    assert!(reads.contains("AnnotaryEmbed") && reads.contains("cd"), "the scan finds the scripts' globals: {reads:?}");
    let open: Vec<&String> =
        reads.iter().filter(|n| !BROWSER_OWN.contains(&n.as_str()) && !annotary_renderer::page_owned_id(n)).collect();
    assert!(
        open.is_empty(),
        "page scripts read these window globals, which a Document element could shadow: {open:?}; \
         add each to annotary_renderer::PAGE_GLOBALS (or BROWSER_OWN here when the browser defines it \
         on the window or Window.prototype)"
    );
}
