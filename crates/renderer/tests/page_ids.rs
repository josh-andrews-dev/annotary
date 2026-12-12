//! The web page that shows a Document owns every `cd`/`cd-…` id. Rendered content never carries
//! one as an `id` or `name` (a heading's slug included): such an id gets an `h-` prefix, and an
//! in-page link to it follows, so no Document element can stand in for one of the page's own.

use annotary_renderer::render_html;

/// Every value of ` {attr}="…"` in `html`.
fn values(html: &str, attr: &str) -> Vec<String> {
    let needle = format!(" {attr}=\"");
    html.match_indices(&needle)
        .map(|(i, _)| {
            let v = &html[i + needle.len()..];
            v[..v.find('"').unwrap()].to_string()
        })
        .collect()
}

fn assert_no_page_ids(html: &str) {
    for attr in ["id", "name"] {
        for v in values(html, attr) {
            let l = v.trim().to_ascii_lowercase();
            assert!(l != "cd" && !l.starts_with("cd-"), "{attr}=\"{v}\" in {html}");
        }
    }
}

// spec: S57-01
#[test]
fn raw_html_ids_in_the_page_namespace_are_prefixed() {
    let md = "<div id=\"cd-data\">x</div>\n\n<p><a name=\"CD-App\">y</a> <img id=\" cd-doc\" alt=\"z\"> \
              <span id=\"cd\">w</span> <span id=\"cdx\">kept</span></p>\n";
    let html = render_html(md, &[]);
    assert_no_page_ids(&html);
    assert!(html.contains("id=\"h-cd-data\""), "{html}");
    assert!(html.contains("name=\"h-CD-App\""), "{html}");
    assert!(html.contains("id=\"cdx\""), "an id merely starting with `cd` is kept: {html}");
}

// spec: S57-01
#[test]
fn a_heading_slug_in_the_page_namespace_is_prefixed_and_links_follow_it() {
    let md = "# CD data\n\nSee [the data](#cd-data) and <a href=\"#CD-Data\">again</a>; \
              [elsewhere](#cdx) stays.\n";
    let html = render_html(md, &[]);
    assert_no_page_ids(&html);
    assert!(html.contains("id=\"h-cd-data\""), "{html}");
    let hrefs = values(&html, "href");
    assert!(hrefs.contains(&"#h-cd-data".to_string()), "{hrefs:?}");
    assert!(hrefs.contains(&"#h-CD-Data".to_string()), "{hrefs:?}");
    assert!(hrefs.contains(&"#cdx".to_string()), "{hrefs:?}");
}

// spec: S57-01
#[test]
fn an_image_a_comment_shows_as_a_link_follows_the_prefix_too() {
    let html = annotary_renderer::render(
        "![data](#cd-data) and [ok](#cd-data)\n",
        &annotary_renderer::Options { assets: &[], embeds: false },
    )
    .html;
    assert_eq!(values(&html, "href"), ["#h-cd-data", "#h-cd-data"], "{html}");
}

// spec: S60-01
#[test]
fn names_the_page_scripts_read_on_window_are_prefixed_and_named_properties_go() {
    let md = "<p><img id=\"AnnotaryEmbed\" alt=\"a\"> <span id=\"cdSite\">s</span> <span id=\"cdq\">q</span> \
              <span id=\"__cdEmbedPath\">p</span> <span id=\"__annotarySite\">t</span> \
              <span id=\"addEventListener\">e</span> <img name=\"getElementById\" alt=\"g\"> \
              <a name=\"top\">top</a> <span id=\"cdx\">kept</span></p>\n\n\
              <details name=\"faq\"><summary>one</summary>a</details>\n";
    let html = render_html(md, &[]);
    for owned in ["AnnotaryEmbed", "cdSite", "cdq", "__cdEmbedPath", "__annotarySite", "addEventListener"] {
        assert!(html.contains(&format!("id=\"h-{owned}\"")), "{owned}: {html}");
    }
    assert_eq!(
        values(&html, "name"),
        ["top", "faq"],
        "an img's `name` goes; a link's and a details group's stay: {html}"
    );
    assert!(html.contains("id=\"cdx\""), "{html}");
}
