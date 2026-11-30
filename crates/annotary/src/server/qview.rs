//! Questions on the Document page (`docs/dev/questions.md`): the Decision Cards (one component
//! for Markdown Documents and sites), the quiet status pill in a decisions table's `Decided`
//! cell, the header's Decisions pill, and the block a Question's Thread card leads with. One
//! renderer: the page, the card fragment and `ui/questions.js` (which only flips pressed states,
//! voters, notes and counts) read the same [`Shown`] list.
//!
//! What it adds:
//! - in the decisions table's `Decided` cell, one `button.cd-qx.cd-qpill[data-q]`
//!   (`D2 · Needs answer →`) that opens the Question's card; nothing else goes into the prose;
//! - `#cd-dpanel`, the Decisions panel: a `.cd-dcard[data-q]` per table Question (key, title,
//!   page chip, status, one full-width `.cd-dopt[data-o]` row per Option with its words, its
//!   description, `Recommended` and who chose it, **Other…** with an inline note, **Discuss in
//!   thread →**), and the sticky footer (`#cd-qsum`, **Accept recommended (K)**); a decided
//!   Question is a closed `details` that reads `Decided: …`;
//! - `#cd-qopen`, the pill that opens the panel (the header on Markdown, the site bar on a site);
//! - read-only (an older Version, a deleted Document, no `comment`): the same, buttons disabled.
//!
//! The pill carries `cd-qx`, so `app.js` keeps it out of selection mapping like a Thread strip.

use super::questions::Shown;
use super::splice::scan;
use super::ui::esc;

/// What the viewer may do with the controls.
pub struct Ctx<'a> {
    pub me: &'a str,
    /// Head, live Document, `comment`: the buttons work.
    pub can_answer: bool,
}

/// `A @rowan, @sam · B @scribe` (`*` after a handle whose Answer was given on a Version where
/// the Question read differently); "No answer yet" without one.
pub fn who_text(s: &Shown) -> String {
    let mut groups: Vec<(&str, Vec<String>)> = Vec::new();
    for a in &s.answers {
        let h = handle(a);
        match groups.iter_mut().find(|(o, _)| *o == a.option) {
            Some((_, g)) => g.push(h),
            None => groups.push((&a.option, vec![h])),
        }
    }
    if groups.is_empty() {
        return "No answer yet".to_string();
    }
    groups.iter().map(|(o, hs)| format!("{} {}", s.label_of(o), hs.join(", "))).collect::<Vec<_>>().join(" · ")
}

fn handle(a: &super::questions::ShownAnswer) -> String {
    format!("@{}{}", a.handle, if a.changed { "*" } else { "" })
}

fn mine<'a>(s: &'a Shown, me: &str) -> Option<&'a str> {
    s.answers.iter().find(|a| a.handle == me).map(|a| a.option.as_str())
}

fn my_note<'a>(s: &'a Shown, me: &str) -> Option<&'a str> {
    s.answers.iter().find(|a| a.handle == me).and_then(|a| a.note.as_deref())
}

/// The Option a filled `Decided` cell names when it starts with one (`A (@rowan, …)`), else the
/// cell's first words.
fn decided_short(s: &Shown, d: &str) -> String {
    let d = d.trim();
    let lead: String = d.chars().take_while(|c| c.is_alphanumeric() || *c == '-').collect();
    if s.options.iter().any(|o| o.id == lead) || lead.eq_ignore_ascii_case("other") {
        return lead;
    }
    let mut cut: String = d.chars().take(24).collect();
    if d.chars().count() > 24 {
        cut.push('\u{2026}');
    }
    cut
}

/// The Question's state for the viewer: its class (`open`, `mine`, `done`) and words.
pub fn status(s: &Shown, me: &str) -> (&'static str, String) {
    match (&s.decided, mine(s, me)) {
        (Some(d), _) => ("done", format!("Decided: {}", decided_short(s, d))),
        (None, Some(o)) => ("mine", format!("Answered: {}", if o == "other" { "Other" } else { o })),
        (None, None) => ("open", "Needs answer".to_string()),
    }
}

/// The Option buttons of a Question asked on a Thread (its card leads with them).
fn buttons(s: &Shown, cx: &Ctx) -> String {
    let dis = if cx.can_answer { "" } else { " disabled" };
    let my = mine(s, cx.me);
    let mut out = String::new();
    for o in &s.options {
        let pressed = my == Some(o.id.as_str());
        let text = o.label.clone().unwrap_or_else(|| o.id.clone());
        out.push_str(&format!(
            "<button type=\"button\" class=\"cd-qopt\" data-o=\"{}\" aria-pressed=\"{pressed}\"{dis}><span class=\"cd-qmark\" aria-hidden=\"true\"></span>{}</button>",
            esc(&o.id),
            esc(&text)
        ));
    }
    out
}

fn who_html(s: &Shown) -> String {
    format!("<span class=\"cd-qwho\" aria-live=\"polite\">{}</span>", esc(&who_text(s)))
}

/// The quiet pill in the `Decided` cell: the key and the state, opening the Question's card.
fn pill_html(s: &Shown, cx: &Ctx) -> String {
    let (cls, text) = status(s, cx.me);
    format!(
        "<button type=\"button\" class=\"cd-qx cd-qpill cd-dst-{cls}\" data-q=\"{k}\" aria-controls=\"cd-dpanel\">{k} \u{b7} {} \u{2192}</button>",
        esc(&text),
        k = esc(&s.key)
    )
}

/// What a Question's Thread card leads with: the Answers, and for a Question asked on the
/// Thread its labels as buttons.
pub fn card_html(s: &Shown, cx: &Ctx) -> String {
    let key = esc(&s.key);
    if s.table {
        let state = match &s.decided {
            Some(d) => format!("decided: <b>{}</b>", esc(d)),
            None => esc(&who_text(s)),
        };
        return format!(
            "<div class=\"cd-qx cd-qans\" data-q=\"{key}\"><span class=\"cd-qkey\">{key}</span> <span class=\"cd-qwho\">{state}</span></div>"
        );
    }
    format!(
        "<div class=\"cd-qx cd-qans\" data-q=\"{key}\" role=\"group\" aria-label=\"{key}: choose an answer\"><span class=\"cd-qbtns\">{}</span>{}</div>",
        buttons(s, cx),
        who_html(s)
    )
}

fn table(shown: &[Shown]) -> Vec<&Shown> {
    shown.iter().filter(|s| s.table).collect()
}

/// `(answered, total, k)`: N counts the table Questions the viewer answered or the Version
/// decided; K the undecided ones with a `Recommended` the viewer has not answered.
fn counts(shown: &[Shown], me: &str) -> (usize, usize, usize) {
    let t = table(shown);
    let done = t.iter().filter(|s| s.is_decided() || mine(s, me).is_some()).count();
    let k = t.iter().filter(|s| !s.is_decided() && s.rec.is_some() && mine(s, me).is_none()).count();
    (done, t.len(), k)
}

/// The pill that opens the Decisions panel (`Decisions 1/2`); empty without table Questions.
pub fn header_html(shown: &[Shown], cx: &Ctx) -> String {
    let (done, total, _) = counts(shown, cx.me);
    if total == 0 {
        return String::new();
    }
    format!(
        "<button type=\"button\" class=\"cd-chip cd-qopen\" id=\"cd-qopen\" aria-controls=\"cd-dpanel\" aria-expanded=\"false\" title=\"{done} of {total} answered\">Decisions <b id=\"cd-qopen-n\">{done}/{total}</b></button>"
    )
}

/// One voter: `@rowan` (`*` when the Answer was given on a Version where the Question read
/// differently).
fn voters_html(s: &Shown, o: &str) -> String {
    s.answers
        .iter()
        .filter(|a| a.option == o)
        .map(|a| format!("<span class=\"cd-dv\">{}</span>", esc(&handle(a))))
        .collect()
}

fn notes_html(s: &Shown) -> String {
    s.answers
        .iter()
        .filter_map(|a| {
            a.note
                .as_deref()
                .filter(|n| !n.trim().is_empty())
                .map(|n| format!("<li><b>{}</b> {}</li>", esc(&handle(a)), esc(n)))
        })
        .collect()
}

/// One Option row: the mark (a ring, a check when chosen: never color alone), the id and its
/// words, its description, `Recommended`, and who chose it.
fn option_row(s: &Shown, id: &str, text: &str, desc: Option<&str>, cx: &Ctx) -> String {
    let dis = if cx.can_answer && !s.is_decided() { "" } else { " disabled" };
    let pressed = mine(s, cx.me) == Some(id);
    let rec = if s.rec.as_deref() == Some(id) { "<span class=\"cd-drec\">Recommended</span>" } else { "" };
    let other = id == "other";
    let lead = if other { String::new() } else { format!("<span class=\"cd-dok\">{}</span> ", esc(id)) };
    let desc = desc
        .filter(|d| !d.trim().is_empty())
        .map(|d| format!("<span class=\"cd-ddesc\">{}</span>", esc(d)))
        .unwrap_or_default();
    format!(
        "<button type=\"button\" class=\"cd-dopt{}\" data-o=\"{}\" aria-pressed=\"{pressed}\"{dis}>\
           <span class=\"cd-dmark\" aria-hidden=\"true\"></span>\
           <span class=\"cd-dtext\"><span class=\"cd-dlab\">{lead}<b>{}</b>{rec}</span>{desc}</span>\
           <span class=\"cd-dvote\">{}</span></button>",
        if other { " cd-dother" } else { "" },
        esc(id),
        esc(text),
        voters_html(s, id)
    )
}

/// One Decision Card.
fn decision_card(s: &Shown, cx: &Ctx) -> String {
    let key = esc(&s.key);
    let (cls, state) = status(s, cx.me);
    let title = s.title.as_deref().filter(|t| !t.trim().is_empty()).unwrap_or(&s.key);
    let page = s
        .page
        .as_deref()
        .map(|p| {
            format!(
                "<button type=\"button\" class=\"cd-dpage\" data-page=\"{}\" title=\"Open {} in the site\">{} \u{2197}</button>",
                esc(p),
                esc(p),
                esc(p.split('#').next().unwrap_or(p))
            )
        })
        .unwrap_or_default();
    let head = format!(
        "<span class=\"cd-dkey\">{key}</span><span class=\"cd-dtitle\" id=\"cd-dqt-{key}\">{}</span><span class=\"cd-dstate\">{}</span>",
        esc(title),
        esc(&state)
    );
    let mut opts = String::new();
    for o in &s.options {
        let text = o.text.as_deref().or(o.label.as_deref()).unwrap_or(&o.id);
        opts.push_str(&option_row(s, &o.id, text, o.desc.as_deref(), cx));
    }
    opts.push_str(&option_row(s, "other", "Other\u{2026}", None, cx));
    let notes = notes_html(s);
    let notes = format!("<ul class=\"cd-dnotes\"{}>{notes}</ul>", if notes.is_empty() { " hidden" } else { "" });
    let body = format!(
        "{}<div class=\"cd-dopts\" role=\"group\" aria-labelledby=\"cd-dqt-{key}\">{opts}</div>{notes}",
        if page.is_empty() { String::new() } else { format!("<div class=\"cd-dmeta\">{page}</div>") }
    );
    if s.is_decided() {
        return format!(
            "<details class=\"cd-dcard cd-ddone cd-dst-{cls}\" data-q=\"{key}\" id=\"cd-dq-{key}\"><summary class=\"cd-dch\">{head}</summary>{body}</details>"
        );
    }
    let open = cx.can_answer;
    let note = if open {
        format!(
            "<div class=\"cd-dnote\" hidden><textarea class=\"cd-dnote-in\" maxlength=\"2000\" rows=\"2\" aria-label=\"Note for {key} (Other)\" placeholder=\"What would you choose instead?\">{}</textarea>\
             <div class=\"cd-dnote-acts\"><button type=\"button\" class=\"cd-btn cd-sm cd-dsave\">Save</button><button type=\"button\" class=\"cd-link cd-dcancel\">Cancel</button></div></div>",
            esc(my_note(s, cx.me).unwrap_or(""))
        )
    } else {
        String::new()
    };
    let discuss = if open {
        "<div class=\"cd-dacts\"><button type=\"button\" class=\"cd-link cd-ddiscuss\">Discuss in Thread \u{2192}</button></div>"
    } else {
        ""
    };
    format!(
        "<section class=\"cd-dcard cd-dst-{cls}\" data-q=\"{key}\" id=\"cd-dq-{key}\" aria-labelledby=\"cd-dqt-{key}\"><div class=\"cd-dch\">{head}</div>{body}{note}{discuss}</section>"
    )
}

/// The Decisions panel: a card per table Question and the sticky footer. `hidden` on a
/// Markdown page (the pills open it); a site shows it as its rail's Decisions tab. Empty
/// without table Questions.
pub fn panel_html(shown: &[Shown], cx: &Ctx, hidden: bool) -> String {
    let t = table(shown);
    if t.is_empty() {
        return String::new();
    }
    let (done, total, k) = counts(shown, cx.me);
    let cards: String = t.iter().map(|s| decision_card(s, cx)).collect();
    let accept = if cx.can_answer {
        format!(
            "<button type=\"button\" class=\"cd-btn cd-sm cd-dacc\" id=\"cd-qaccept\" aria-keyshortcuts=\"K\"{}>Accept recommended ({k})</button>",
            if k == 0 { " hidden" } else { "" }
        )
    } else {
        String::new()
    };
    format!(
        "<aside class=\"cd-dpanel\" id=\"cd-dpanel\" aria-label=\"Decisions\" tabindex=\"-1\"{}>\
           <div class=\"cd-dhd\"><h2>Decisions</h2><button type=\"button\" class=\"cd-link cd-dclose\" aria-label=\"Close Decisions\">\u{d7}</button></div>\
           <div class=\"cd-dlist\">{cards}</div>\
           <div class=\"cd-dfoot\"><span class=\"cd-qsum\" id=\"cd-qsum\">{done} of {total} answered</span>{accept}</div>\
         </aside>",
        if hidden { " hidden" } else { "" }
    )
}

/// Put each table Question's pill into its `Decided` cell of the rendered `html`.
pub fn splice(html: &str, shown: &[Shown], cx: &Ctx) -> String {
    let t = table(shown);
    if t.is_empty() {
        return html.to_string();
    }
    let blocks = scan(html);
    let mut at: Vec<(usize, String)> = Vec::new();
    for s in &t {
        // The decisions table's Decided cell: the row's cells in order, column `cell`.
        if let (Some(row), Some(cell)) = (s.row, s.cell)
            && let Some(tr) = blocks.iter().position(|b| b.name == "tr" && b.a == row)
            && let Some(td) = blocks.iter().filter(|b| b.parent == Some(tr)).nth(cell as usize)
        {
            let sep = if html[td.open_end.min(td.close_start)..td.close_start].trim().is_empty() { "" } else { " " };
            at.push((td.close_start, format!("{sep}{}", pill_html(s, cx))));
        }
    }
    at.sort_by_key(|(off, _)| *off);
    let mut out = String::with_capacity(html.len() + at.iter().map(|x| x.1.len()).sum::<usize>());
    let mut last = 0;
    for (off, piece) in &at {
        let off = (*off).min(html.len()).max(last);
        out.push_str(&html[last..off]);
        out.push_str(piece);
        last = off;
    }
    out.push_str(&html[last..]);
    out
}
