//! A URL is judged by the scheme a browser will see, not the bytes as written: browsers drop
//! tab, LF and CR anywhere and C0 controls and spaces at either end before reading the scheme.
//! A `data:` allowance for media never reaches a link `href`.

use annotary_renderer::escape::url_allowed;
use annotary_renderer::refs::{Classified, classify};
use annotary_renderer::{MIN_RENDERER_VERSION, Options, RENDERER_VERSION, is_current, render, render_html};

fn comment(md: &str) -> String {
    render(md, &Options { assets: &[], embeds: false }).html
}

/// Every `href="…"` / `src="…"` value in `html`, attribute-decoded and cleaned the way a
/// browser's URL parser cleans it, lower-cased.
fn urls(html: &str, attr: &str) -> Vec<String> {
    let needle = format!(" {attr}=\"");
    let mut out = Vec::new();
    let mut rest = html;
    while let Some(i) = rest.find(&needle) {
        let v = &rest[i + needle.len()..];
        let end = v.find('"').unwrap_or(v.len());
        let raw = v[..end]
            .replace("&#39;", "'")
            .replace("&quot;", "\"")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&#9;", "\t")
            .replace("&#10;", "\n")
            .replace("&#13;", "\r")
            .replace("&amp;", "&");
        let cleaned: String =
            raw.trim_matches(|c: char| c <= ' ').chars().filter(|c| !matches!(c, '\t' | '\n' | '\r')).collect();
        out.push(cleaned.to_ascii_lowercase());
        rest = &v[end..];
    }
    out
}

fn assert_no_script_href(html: &str) {
    for attr in ["href", "cite"] {
        for u in urls(html, attr) {
            assert!(
                !(u.starts_with("javascript:") || u.starts_with("vbscript:") || u.starts_with("data:")),
                "a browser would follow {attr}={u:?} in\n{html}"
            );
        }
    }
    // Media sources: never a script scheme; `data:` only for an image, a video or audio.
    for attr in ["src", "poster", "data"] {
        for u in urls(html, attr) {
            let media = ["data:image/", "data:video/", "data:audio/"].iter().any(|p| u.starts_with(p));
            assert!(
                !(u.starts_with("javascript:") || u.starts_with("vbscript:") || (u.starts_with("data:") && !media)),
                "a browser would load {attr}={u:?} in\n{html}"
            );
        }
    }
}

const SCHEMES: [&str; 8] = [
    "java\tscript:alert(1)",
    "java\nscript:alert(1)",
    "java\rscript:alert(1)",
    "\u{1}javascript:alert(1)",
    " \u{0}javascript:alert(1)",
    "javascript\t:alert(1)",
    "j\ta\tv\ta\ts\tc\tr\ti\tp\tt:alert(1)",
    "vb\tscript:msgbox(1)",
];

#[test]
fn classify_sees_the_scheme_a_browser_sees() {
    for t in SCHEMES {
        assert_eq!(classify(t), Classified::Ignored, "{t:?} is a URL with a scheme, not a relative path");
    }
}

#[test]
fn url_allowed_refuses_a_script_scheme_split_by_controls() {
    for t in SCHEMES {
        assert!(!url_allowed(t, false), "{t:?} as a link");
        assert!(!url_allowed(t, true), "{t:?} as media");
    }
}

#[test]
fn markdown_links_with_control_characters_in_the_scheme_get_no_href() {
    for md in [
        "[x](java&#9;script:alert(1))",
        "[x](java&#10;script:alert(1))",
        "[x](java&#13;script:alert(1))",
        "[x](&#1;javascript:alert(1))",
        "[x](<java\tscript:alert(1)>)",
        "[x][r]\n\n[r]: java&#9;script:alert(1)",
        "![x](java&#9;script:alert(1))",
    ] {
        assert_no_script_href(&render_html(md, &[]));
        assert_no_script_href(&comment(md));
    }
    // A Document image keeps its alt text and loses only the source.
    let img = render_html("![x](java&#9;script:alert(1))", &[]);
    assert!(img.contains("<img alt=\"x\">"), "{img}");
}

#[test]
fn raw_html_links_with_control_characters_in_the_scheme_lose_the_href() {
    for md in [
        "<a href=\"java\tscript:alert(1)\">x</a>",
        "<a href=\"java\nscript:alert(1)\">x</a>",
        "<a href=\"\u{1}javascript:alert(1)\">x</a>",
        "<a href=\" javascript:alert(1)\">x</a>",
        "<p><a href=\"java\tscript:alert(1)\">x</a></p>",
        "<img src=\"java\tscript:alert(1)\" alt=\"i\">",
        "<video src=\"\u{1}javascript:alert(1)\" poster=\"java\nscript:alert(1)\"></video>",
        "<audio src=\"vb\tscript:msgbox(1)\"></audio>",
        "<blockquote cite=\"java\tscript:alert(1)\">q</blockquote>",
    ] {
        assert_no_script_href(&render_html(md, &[]));
        assert_no_script_href(&comment(md));
    }
}

#[test]
fn a_data_image_in_a_comment_is_never_a_link() {
    let svg = "![logo](data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=)";
    let html = comment(svg);
    assert_no_script_href(&html);
    assert!(html.contains("logo"), "the alt text stays: {html}");
    // In a Document it is still an image source, which a browser never navigates to.
    let doc = render_html(svg, &[]);
    assert!(doc.contains("<img src=\"data:image/svg+xml;base64,PHN2Zz48L3N2Zz4=\""), "{doc}");
    assert_no_script_href(&doc);
}

#[test]
fn ordinary_links_still_work() {
    for (md, want) in [
        ("[a](https://example.com/x)", "https://example.com/x"),
        ("[a](mailto:rowan@example.com)", "mailto:rowan@example.com"),
        ("[a](notes.md)", "notes.md"),
        ("[a](#top)", "#top"),
        ("[a](notes.md:1)", "notes.md:1"),
    ] {
        assert_eq!(urls(&render_html(md, &[]), "href"), vec![want.to_string()], "{md}");
        assert_eq!(urls(&comment(md), "href"), vec![want.to_string()], "{md}");
    }
}

#[test]
fn renders_from_before_the_fix_are_not_current() {
    // Stored HTML from 1.1.0 can hold such a link, so the server renders it again on read.
    assert_eq!(RENDERER_VERSION, "1.1.1");
    assert_eq!(MIN_RENDERER_VERSION, "1.1.1");
    assert!(!is_current(Some("1.1.0")));
}
