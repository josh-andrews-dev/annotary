# Web UI: Document view + list (ticket 10 — extend, don't rewrite)

Implementation notes, moved from the root `CLAUDE.md` on 2026-10-18 (read on demand; the
index is [README.md](README.md)). Extend them with the code they describe.

- **Files:** `server/listing.rs` (`GET /`), `server/view.rs` (`GET /d/{id}`, `GET /d/{id}/v/{n}`), `server/splice.rs`, `server/ui.rs` + `server/ui/app.css` + `server/ui/app.js`; routes sit in the `web_pages` router of `app.rs` (06's loopback-trust / login-redirect middleware: a bearer or the `cd_session` cookie signs in, a credential-less loopback browser becomes the founding owner while no password is set, else `303 /login?next=`); `AppState.titles` (display-title cache by `md_hash`). Errors on page routes come back as HTML (`ui::error_page`), never JSON. Every selector/id the pages own is namespaced `cd-` — the rendered Document keeps the bare element names and the renderer's few classes (`asset-missing`, `mermaid`, `language-x`, `footnotes`, …).
- **One response (spec 117/128):** `view::render_page` loads the Document, the Versions, the rendered HTML of the viewed Version (`render::ensure_html` — the stored blob, or the server's fallback render), the Threads (head: `Store::threads` status all, hidden excluded; older: `Store::threads_at(n)` — the time-slice), the Action log (`Store::actions`; the viewed Version's chip = the last Action *on that Version*), every Member (`ui::members_by_handle`), and splices the Threads **into the rendered HTML** (`splice::splice`): the Document-level strip under the title (after a leading `h1`, else first), one `.cd-strip[data-line]` per anchor line at the deepest block covering it (inside `li`/`td`/`th`/`blockquote`/`dd`/`dt`/`section`, after leaf blocks — `splice.rs` has the rules), the orphaned group last (`details.cd-orphaned`, closed). `#cd-data` (and the Settings pages' `#cd-set-data`) is written with `ui::json_for_script`, which turns every `<` into `\u003c`, so no quote can close or hold open the element. `#cd-data` carries `{id, name, vault, head, version, seq, me, threads:[{id, subject, status, line, end, quote, now, hash, ref, resolved, mine, occ}]}` for the script. Nothing on the page fetches Threads; the only request the script makes is `GET /api/v1/events?doc=ID` for the on-demand History panel (#cd-whatsnew) <!-- ---- ticket 11 ---- --> — plus, since ticket 11, the SSE subscription on that URL after the first layout, the mutations, the card fragment and the lazy head-Markdown read (see "Web UI: commenting") <!-- ---- end ticket 11 ---- -->.
- <!-- ---- ticket 15 ---- --> **Viewport-first rendering + deferred scripts (ticket 15):** the page is complete without the script, so (1) `ui::shell_ex` inlines `app.js` / `admin.js` as `<script type="module">` (deferred — the browser paints first; modules keep their order) and `app.js` waits one frame (`requestAnimationFrame` → `setTimeout(main)`) before its work, so the first paint never waits for it; (2) `app.css` puts `content-visibility: auto` (+ `contain-intrinsic-size: auto`) on the Document's top-level blocks and the Thread cards **from the 61st child of `.cd-doc` on** — the first 60 render in the first frame (a placeholder in view that grows after the first paint is a layout shift) — **except a block that contains a strip or precedes one** (`:has(.cd-strip)`, `:has(+ .cd-strip)`: the margin card aligns with the highlight inside it, and measuring a skipped block would force its layout); `layout()` re-runs on `contentvisibilityautostatechange` (capture on `.cd-doc`) when a card or block takes its real size. Keep these selectors in step with `splice.rs` (where strips land). (3) Anything visible at first paint that the script rewrites must not change width: relative `<time class="cd-rel">` tags are rendered by the server with the same age the script computes (`ui::rel_age` ≡ `fmtRel` in app.js — keep them equal; `title` = the absolute fallback), the older-Version banner uses a relative time, absolute times live only inside card bodies / the select options. (4) `performance.mark('cd:ready')` is set with `.cd-ready` (`markReady()`) — the perf runner's "interactive"; highlight elements are indexed by Thread id (`indexMark` / `marksOf` / `renameMarks` — anything that creates a mark or renames a `data-t` must keep the index), top-level blocks by binary search (`tops`, `outerBlocks`, `blockBefore`), `localizeTimes` uses cached `Intl.DateTimeFormat`s, and nothing re-lays out on `window.load` (only media without `width`/`height`). <!-- ---- end ticket 15 ---- -->
- **Layouts are CSS, not two DOMs:** `.cd-app` is a size container; at `@container cd (min-width: 850px)` the `.cd-layout` grid reserves a 320px margin column and every `.cd-strip` turns `position:absolute; left:calc(100% + 28px)` — its static position is already "right under its block", the script then sets `top` to the highlight's line and pushes cards apart (`layout()` in `app.js`; `.cd-app:not(.cd-ready) .cd-strip{visibility:hidden}` until it has run — no layout shift). Below 850px the same strips stay in the flow (layout C: `.cd-row` = status dot · frozen quote · author · snippet · replies; `.cd-body` shown by `.cd-open`). The narrow header is `#cd-line` (`name · vN · n open · n @you` + arrows) with `#cd-rest` as the tap-to-open overlay (`.cd-overlay-open`); wide, `#cd-rest` is `display:contents` inside the header. The threshold is one number (`WIDE = 850` in `app.js`, `850px` in the CSS) — keep them equal.
- **Highlights** are made by the script from `#cd-data` (`highlight()`): for a span it finds the outermost `[data-l]` blocks covering the range, searches the quote (`now` when refined, else the frozen quote) whitespace-insensitively in their text nodes and wraps the hit in `mark.cd-hl.cd-st-{status}[data-t]`. A quote taken from the Markdown source can carry inline syntax the rendered text does not have; when the quote itself is not found, `plainQuote` takes out code spans, balanced emphasis / strikethrough markers, a link's text and backslash escapes, and the plain form is searched (an image or raw HTML is not converted). The plain form has no server `occ` counted for it, so `findQuote` accepts it only when it is the sole hit on the Thread's line; otherwise the block fallback applies, since a short word can occur inside a longer one on the same line. A quote the rendered text still does not contain marks the smallest rendered block that holds the anchored lines — `smallestBlock` descends from the outermost block through `kidsOf`, so a comment inside one list item marks that `li` (or a `p` in a loose item) and a paragraph in a block quote marks the `p`, with `.cd-hl-block` and never the whole list or block quote. It stops at a block whose children several of hold the range: the renderer gives every table cell its row's lines, so a multi-cell row marks the `tr` and only a one-cell row marks its `td`. A range that spans blocks (two items of one list) keeps the outermost block, the whole `ul`. When the quote occurs more than once there (two items of one list, twice on a line — CMD-7, `S10-11`), `pickHit` gives each hit a source line (its innermost `[data-l]` block's first line + the soft breaks `\n` in that block's own text before it; a `pre`'s text starts after its opening fence) and takes the hits on the Thread's `line` in order, indexed by the item's `occ` (`view.rs` `occ_before`: how many times the text starts earlier on that source line of the viewed Version — the page and the card fragment read that Version's Markdown blob once for it, only when a placed span Thread exists); no hit on the line ⇒ the nearest, no usable line ⇒ the first hit (the old behavior). Chose `occ` from the server; rejected sending the column and guessing in the script because the rendered column drifts from the source column by every bit of Markdown syntax before it, and rejected fetching the source in the script because highlights must not wait for a request (the head source is lazy, and an older Version's is not on the page at all); an Asset Thread outlines `img|video|audio|object[src^="/a/{hash}"]` (`.cd-asset-hl`) or the `.asset-missing[data-ref]` placeholder. Refined = `.cd-st-refined` (dotted underline) + the card's `.cd-now`; resolved Threads and their marks carry `.cd-res` and stay behind `#cd-resolved` (`.cd-show-resolved` on `.cd-app`); with the toggle off a click on a `.cd-res` mark selects nothing, or the nearest open mark around it (CMD-20, `S28-01`) — only the History list and a `#tN` link may reveal a resolved Thread by turning the toggle on; orphaned Threads get no mark. `window.cd = {select, layout, loadNews}` is the hook ticket 11 builds on (selection pill, composer, optimistic mutations, keyboard, SSE).
- **Members** render through `ui::MemberBrief` (`display_name` + `.cd-auth` glyph: `has_password` ⇒ "signs in with the local password", else "authenticates with a Token"; `secondary` = harness/model text when the model ever carries it — never a "bot" badge). Comment bodies: `ui::comment_html` = `annotary_renderer::render(body, Options{assets:&[], embeds:false})` with `data-l` stripped and Asset links `target=_blank` (`ui::asset_links_blank` also runs over the Document HTML). Timestamps: `ui::time_tag(iso, rel)` → `<time datetime>` the script localizes (`cd-rel` = relative age); `<option data-at data-pre data-post>` for the Version select. The select (`.cd-vsw select` in `app.css`) keeps `padding-right:22px` and `text-overflow:ellipsis` so a long label stops before the native chevron instead of running under it (issue #5, `S35-01`). `tests/web/select-ink.ts` measures the clearance from the select's pixels (the blank columns between label and chevron), because a browser can report `padding` on a native control without honoring it; the ellipsis is still checked through the computed `text-overflow`. The browser test and the verify-live scenario both use it.
- **List page** (`listing.rs`): `docs::list_rows(st, auth, &ListQuery)` — the one query the API and the page share (same sort/filters/limit); query params `name`, `vault`, `deleted=1`, `mentions_me=1`, `action=ID|none`, `since` (CLI syntax via `cli::docref::parse_since`), `limit` (+50 per "more"); the title under the Name is `ui::title_for` (front matter `title:` else first H1, cached per blob hash — `annotary_renderer::title` renders the whole Markdown once per blob).
- **Decisions to keep:** Threads are spliced server-side so the first paint is final (never slotted in after load); one Thread element for both layouts (CSS decides card vs row); the resolved toggle is client-only (no reload, no request); History reads the events API on demand and ticket 11 adds the SSE subscription (opened only after `cd-ready`, never before the first paint); the page never auto-renders — `ensure_html` only falls back when the stored HTML is missing/too old (ADR 0001); 404/403 on page routes are HTML.
- **The header holds one row (visual refresh):** from 850 to 1800 px the id and the Action chip are hidden (the id is in the URL, the status line says the Action), the Document name is at most 16em with an ellipsis (its `title` is the full name), and the Version select is at most 190 px; from 1100 to 1366 px the gaps tighten to 8 px and the select to 176 px. At 850 px and above, the Name line (`#cd-line`) in the Document header uses `display: contents`, so each of its parts is a direct header item and counts at its full width. The Name sits in `.cd-namebox` with a flex basis of 0 (minimum 2em) and grows to fit its content (`max-width: max-content`), keeping the Name's 16em cap below 1800 px. Because a wrapping flex row places items at their flex basis before shrinking them, a max-width cap alone still let a long Name push the controls to a second row (#112). The Name truncates with an ellipsis first at every width; the controls wrap only when they do not fit beside a 2em Name (below 1100 px, or at 1100 px with the Decisions pill present), and no part of the header overlaps another. S55-*: `tests/web/header-name.spec.ts`. A header-width test must seed every control the header can hold (a second Version for Compare, an open Thread that mentions the viewer, the Action buttons, and a decisions table for the Decisions pill). A fixture missing any of them measures a shorter row and can pass while real Documents wrap. The status line's text is unchanged: `recount()` and the Rust side still build the same string. In layout C a row is a pill on `--cd-raise` and an open row is a card; `view.rs::snippet` drops Markdown's emphasis and code markers. Look and motion: `DESIGN.md`. S42-*: `tests/web/refresh.spec.ts`.
- **The phone header on an iPhone:** `.cd-nline` shrinks before `.cd-name` (down to 5.5em), and the chip reads "Open" through `::before` with the text still in the DOM (S43-02). The Compare row `.cd-dxpick` clips its selects (S43-01).
<!-- ---- end ticket 10 ---- -->

<!-- ---- ticket 11 ---- -->
<!-- ---- CMD-23 ---- -->
- **Brand (M3b):** `ui::shell_ex` puts `brand::HEAD_LINKS` (the two icons, the touch icon, the manifest) in every page's head, the login and error pages included. `brand::header_icon()` is first in `.cd-line` in both headers (`ui::top_nav`, `view.rs`): `a.cd-brand[href="/"]` around the small master inlined at 18 × 18 (`brand/icon.svg` with `class="cd-icon"`, width, height and `aria-hidden` added), inline rather than an `<img>` so the first paint is final. On the list and Settings pages `<b class="cd-name">annotary</b>` follows it; on a Document page the Vault crumb does and there is no wordmark. It is an `<a>`, so `.cd-line`'s tap-to-open overlay ignores it, and `flex:none` keeps it whole on a narrow header. The mark and the renderer are `DESIGN.md` (Brand) and `docs/dev/commands.md` (`make brand`).
- **Settings on every page (CMD-23):** every page opens `.cd-app` with `prefs::WebPrefs::app_attrs(extra)` — the Document and Version views (`view.rs`), the list (`listing.rs`); the login and error pages (`web.rs::simple_page`, `ui::simple` / `error_page`) have no signed-in Member and use `WebPrefs::default()` (Follow system). `WebPrefs::load(st, auth, headers)` reads the Member's Web Device in the same response, so the first paint is final: `cd-theme-light|dark|system`, `cd-show-resolved`, the inline variables `--cd-hl-light(-sel)`, `--cd-hl-dark(-sel)`, `--cd-text-scale`, and `data-cd-times|clock|keys|send|tz`. `#cd-data` gains nothing. Every browser is the one Web Device, so two browsers render the same `.cd-app` tag.
- **Tokens and the dark theme:** `app.css` names every color (`DESIGN.md` lists them): light on `:root` (the pre-CMD-23 values), dark in one block on `.cd-app.cd-theme-dark` and the identical block on `.cd-app.cd-theme-system` under `@media (prefers-color-scheme: dark)` (`ui.rs::the_two_dark_blocks_of_app_css_are_identical` keeps them equal and checks that dark redefines every light token). `.cd-app` paints `var(--cd-bg)` (it is `min-height:100vh`), and `html:has(>body>.cd-app.cd-theme-dark)` (and the system twin) turns the canvas black too, so overscroll never flashes white; `color-scheme` follows, so native controls and scrollbars match. `admin.css` uses the same tokens; the pairing QR code alone keeps a white ground. A new color goes in as a token in both palettes, never a literal in a rule.
- **Highlights:** `.cd-app` maps `--cd-hl` / `--cd-hl-sel` to the light pair, the dark block to the dark pair (fallbacks: Yellow). `mark.cd-hl` draws its text in `--cd-hl-ink` (light: `currentColor`; dark: `#000`, bright dark highlights per `record.md`), links in it `--cd-hl-link`, inline code `--cd-hl-code-bg`; a hidden resolved highlight goes back to `color:inherit`. Refined keeps its own `--cd-refined` / `--cd-refined-sel` and the dotted underline in both. Asset outlines, `.cd-hl-block` and the narrow strips' left rule read the same variables.
- **Text size:** `.cd-doc{font-size:calc(15px * var(--cd-text-scale,1))}`; the reading width is `72ch`, and layout A's grid column `calc(72ch * var(--cd-text-scale,1))`, so the measure scales with the text. Cards (`.cd-strip`, 13px) and the header do not scale (the plan scales Document text only). The margin still aligns: `layout()` measures the highlight wherever it lands.
- **Times:** `WebPrefs::times()` → `prefs::Times`; `times.tag(iso, rel)` replaces `ui::time_tag` in `view.rs` (cards, Comments, resolve lines, Action chip, older-Version banner, the card fragment) and `listing.rs`. Relative (the default) is exactly `ui::time_tag`. With Times shown as Absolute **and** the `cd_tz` cookie known, every `<time>` is rendered by the server in that zone (`<time class="cd-abs cd-localized" title="2024-03-05 12:04:09 EST">Mar 5, 2024, 12:04 PM</time>`, the year only when not this year's — the shape of the script's `fmtAbs`), so the script never rewrites it. Clock 12/24 is the setting; Follow system is the `cd_hc` cookie (`12`/`24`, no cookie = 12-hour). Chose a second small cookie, saved beside `cd_tz` by the same few lines of `app.js`; rejected letting the script reformat server times (a width change after the first paint is a layout shift) and rejected packing both into `cd_tz` (its value is validated as an IANA name). The script saves `cd_tz` / `cd_hc` (`Path=/; SameSite=Lax; Max-Age=1y`, raw values) on any page when missing or changed; nothing on that page changes.
- **Show resolved:** the server's `cd-show-resolved` also renders the toggle `checked` and the orphaned count over every orphaned Thread (what `updateOrphanedCount` computes); the toggle stays client-side.
- **A selected resolved Thread stays (S47):** with Show resolved off, the selected Thread is the one exception to "resolved Threads hide". `app.css` hides `.cd-thread.cd-resolved` and the `mark.cd-hl` / `.cd-asset-hl` / `.cd-hl-block` with `.cd-res`, except when they carry `.cd-selected` — and a card that still holds a `.cd-editor` stays too (`:has`), so a typed reply never disappears with the selection. `app.js::syncStripHidden` leaves the selected or editor-held Thread's strip off `cd-all-resolved`, and `anchorTop` aligns that strip to its first visible card. `select()` / `deselect()` call `releaseEditor`: a clean editor closes (a stale card re-draws), a dirty one is kept. The layout-C row toggle does the same before collapsing, and `dropFocusIn` blurs a card that just hid. The toggle turns on only for a selection of a resolved card that is not on screen when `select()` runs (a `#tN` link, History), as before; a card already on screen — selected, or kept by its editor — never turns it on. `closeEditor` syncs the strip and drops focus when closing an editor is what hides a kept card. A live resolve or reopen while an editor is open goes through `reflectResolved` in `applyFragment`'s stale path, so the card gains `cd-resolved` and the server's `.cd-resline` without re-drawing: the editor, its text and its focus stay, and the card re-draws when the editor closes. The open and resolved counts stay counts of every Thread, whatever is shown.
- **Live (S29-25):** the Document page subscribes with `&me=1` and listens for `setting.changed`; the list page opens `GET /api/v1/events?me=1&kinds=setting.changed` (idle, after the first paint). Either way `applySettings()` (debounced 50 ms) re-reads `GET /api/v1/me/settings?device=web` and the catalog (once, for the preset colors; `hlPair` derives a custom color's selected shade with the rule of `settings::highlight_colors` — keep them equal) and puts the same classes, variables and data attributes on `.cd-app`; a changed Show resolved or text size re-runs `layout()`, a changed Times / Clock re-localizes every `<time>`. `window.cd.applySettings` is there for the Settings screen.
- **Tests:** `tests/web_theme.rs` (S29-24: both palettes for Follow system, Light / Dark, highlight and text-size variables, Show resolved, absolute times with `cd_tz` / `cd_hc`, the fragment, two sessions alike, login and error pages) and `tests/web/theme.spec.ts` (colors drawn in both `colorScheme`s, a change in one context applied in another without a reload, CLS 0 with large text + absolute times + Show resolved, the Send key). Each spec spawns its own server: a settings change is the Member's, and the shared server's owner is every other spec's browser.
<!-- ---- end CMD-23 ---- -->

<!-- ---- M3 (Hermes plan) ---- -->
- **Avatars:** `ui::MemberBrief::avatar_html(embed)` is the one renderer. `view::comment_html` puts it first in `.cd-who` (the root and every reply); `#cd-data.me_av` carries the viewer's own for the comment `app.js` shows before the server confirms it. `.cd-av` is 28 px and round; `picture.cd-av-pic` has a `prefers-reduced-motion: reduce` `<source>` when there is a still, and an `<img>`, so an SVG can never run a script; `.cd-av-mono.cd-av-hN` is the monogram (`ui::monogram`, FNV-1a of the handle, eight colors that each carry white text at 4.5:1 or better in both themes, a unit test checks).

## Embed mode (M3 of the Hermes plan)

The list and the Document view rendered for an **embedder** (the Hermes plugin): a host that shows them in a
sandboxed frame with an opaque origin and carries everything over `postMessage` to a backend that calls this server
with a Bearer Token. Why each choice: `docs/decisions.md`, 2026-11-07.

- **Files:** `server/embed.rs` (the header, `is_embed`, `media`, the `/embed/shell` route, the `parts` middleware and
  `cuts`, the constants `IMAGE_MAX` = 700 KiB and `PART_MAX` = 384 KiB), `server/ui/embed.js` (the transport core,
  inlined in the shell and in the head of every embed render), `app.js` (the `transport` object at the top of
  `main`, and the embed block after it), `prefs.rs` (`WebPrefs.embed`, the zone headers), `ui::page_for`,
  `ui::top_nav(…, embed)`, the `.cd-embed` block at the end of `app.css`.
- **Which request:** `X-Annotary-Embed: 1`. The page wears `.cd-app.cd-embed`; `ui::page_for` inlines `embed.js`
  in the head in place of the icon links and adds `Content-Security-Policy: sandbox allow-scripts`; every page (both
  kinds) carries `Vary: X-Annotary-Embed`. The list's top bar is Documents only (no Settings, no Sign out); the
  Document page has no "Open in Annotary". Error pages for a signed-in Member are embed renders too.
- **Media (`embed::media`, Document HTML only, before `splice`):** an Asset `img` / `video` / `audio` / `object` keeps
  its `/a/…` URL only as `data-cd-src`, and `button.cd-embed-open[data-cd-open][data-cd-kind]` follows it (after the
  closing tag for video, audio and PDF): hidden after an image the script fetches, shown after video, audio, PDF and
  an image over `IMAGE_MAX` (`data-cd-big`). The button has no text node (`app.css` draws "Open KIND"), so the text
  `mapSelection` and `highlight` read is unchanged; `app.js` matches Asset outlines on `data-cd-src` too. Cards are
  untouched (Comment bodies never embed media); a card's Markup keeps its URL as `data-cd-mk`, which
  `loadAvatars` fetches through the transport, and above `IMAGE_MAX` is only a link
  ([markup.md](markup.md)).
- **One transport (`app.js`):** `transport.request / events / navigate / hash / pref / savePrefs` are what the page
  always did in a browser (`fetch` with the cookie, `EventSource`, `location.href`, `location.hash`, the `cd_tz` /
  `cd_hc` cookies). In an embed render (and only when `window.AnnotaryEmbed` exists: `embed.js` defines it only in a
  framed opaque origin) they go through `embed.js`; `events` becomes a poll of the same URL (below). The embed block
  turns clicks on links into navigation (`/…`), `annotary-open-external` (an Asset, `target=_blank`, a modified
  click, an outside `http(s)` / `mailto` link) or an in-page scroll (`#…`); GET forms (the list's filters: submit
  button, Enter, `submit`) into a navigation with the fields as the query; `button.cd-embed-open` into
  `annotary-open-external`; and fetches each `img[data-cd-src]:not([data-cd-big])` as a blob URL, showing its button
  when that fails. Avatars keep their URLs as `data-cd-av` / `data-cd-av-static` (no `src`, no `<source>`); `loadAvatars` fetches each
  URL once as a blob (`binary`), the still under reduced motion, at boot and for each card or pending comment it inserts. Listeners sit on `window`, after the page's own `document` handlers. Fields are at least 16 px
  in embed mode (iOS Safari zooms into smaller ones on focus).
- **Navigation is in place.** `AnnotaryEmbed.navigate(path)` posts `annotary-nav` and loads the page: a GET through
  the embedder (redirects followed, three at most), then `document.open / write / close`. The page's own copy of
  `embed.js` takes over; `window.__cdEmbedGen` makes the previous copy's listeners, requests and timers stand down.
  `window.__cdEmbedPath` / `__cdEmbedHash` say where the frame is (`hash()` replaces `location.hash` for `#tN`).
  The realm survives the write, and so do frame callbacks a page scheduled: `app.js` keeps the `AnnotaryEmbed` it
  booted with and its `main` returns when that copy is no longer `current()`, so a page written over another
  before the other's script ran binds once (S37-10). A failed load clears `loading`, so the same `annotary-init`
  can try again; an init for the page shown drops a load in flight.
- **Live:** `transport.events` polls the SSE URL (`doc=`, `me=1`, `kinds=`) as a long-poll answer from the page's
  `seq` with `limit=200`, every `EMBED_POLL_MS` (4 s) while `document.visibilityState` is not `hidden`, at once on
  `visibilitychange` to visible and on any `annotary-event`; one poll at a time; `.cd-live` once the first answer
  arrived. Events are applied once (by `seq`) and only the types the browser's `EventSource` listened to.

### The protocol (version 1)

Every message is a plain object posted with target `'*'`. The frame accepts messages only from `window.parent` and
ignores any other `type`; the embedder should accept them only from its frame (`e.source === frame.contentWindow`).

| direction | message | meaning |
|---|---|---|
| frame → host | `{type:'annotary-ready', protocol:1}` | the shell is listening |
| host → frame | `{type:'annotary-init', path}` (or `{doc, thread?}`) | show this page (`/`, `/d/ID`, `/d/ID/v/2`, `/d/ID#t3`); may be sent again at any time, without a new frame. Without one the shell shows its fragment's path (`#` + `encodeURIComponent(path)`) or, after 1.5 s, `/` |
| frame → host | `{type:'annotary-req', id, method, path, headers, body, binary?}` | one HTTP request; `path` starts with `/` (never `//`); `body` a string or null; `binary` = answer as bytes |
| host → frame | `{type:'annotary-res', id, status, headers, body, encoding?}` | its answer; `headers` at least `content-type` (and the `x-annotary-*` ones); `body` text, or base64 with `encoding:'base64'` (also an `ArrayBuffer` / `Uint8Array` / `Blob`); `status: 0` = the server could not be reached |
| host → frame | `{type:'annotary-event', payload}` | something changed: the page looks now (the payload, a `/api/v1/events` frame, is optional) |
| frame → host | `{type:'annotary-nav', path}` | the frame now shows `path` (remember it; no reply needed) |
| frame → host | `{type:'annotary-open-external', path}` or `{…, url}` | open outside the frame: a server path (an Asset, a page in a new tab) or an outside `http(s)` / `mailto` URL |

The embedder's backend sends each request to this server with `Authorization: Bearer <Token>` and
`X-Annotary-Embed: 1` (also passed in `headers`), forwards the request's `headers` (`Content-Type`, `Accept`,
`X-Annotary-Tz`, `X-Annotary-Hc`, `X-Annotary-Part`, `X-Annotary-Etag`), does not follow redirects, and returns the
answer's headers. **Parts:** an embedded GET answer over `PART_MAX` comes back `206` with `X-Annotary-Parts` (count),
`X-Annotary-Part` (this one, from 0), `X-Annotary-Etag` and the real status in `X-Annotary-Status`; `embed.js` asks
for parts 1… with `X-Annotary-Part` and `X-Annotary-Etag` and joins them (a `412` means the answer changed: it starts
over, three times at most). Parts end on UTF-8 character boundaries, so a backend may pass text on as text.
- **Tests:** `tests/web_embed.rs` (S37-01…05: both renders, media, the zone headers, the shell, parts),
  `tests/web/embed.spec.ts` (S37-06/07: a fake embedder — a host page at its own origin, the shell as a `data:` URL in
  `<iframe sandbox="allow-scripts">`, `page.exposeFunction` as the backend — against a private `serve`). Chromium only;
  the Webapp on a phone is WebKit, which the suite does not run.
<!-- ---- end M3 (Hermes plan) ---- -->

<!-- ---- Document additions ---- -->
## Copy link, the whole-Document comment, Mentions, Delete and Restore

Why each choice: `docs/decisions.md`, 2026-11-12.

- **Files:** `view.rs` (`share_link`, `more_menu`, `COPY_LINK_BTN`, `Viewer.link`, the Restore button beside the
  deleted chip, `#cd-data.link` / `can_write`), `mentions_page.rs` (`/mentions`), `listing.rs` (the Deleted
  filter's Restore), `ui::top_nav` (the Mentions link, in embed renders too), the "More menu" and "Mentions"
  rules in `app.css`, and in `app.js` `copyLink`, `showMore`, `lifecycle`, the `document` branch of
  `openComposer` / `postComposer` and the list's Restore handler.
- **The link:** `share_link` is `annotary_store::doc_link(public_url, link_base, id)` (what `annotary link`
  prints), else `origin/d/{id}`; null on a deleted Document, which has no Copy link anywhere. A Thread's link is
  that plus `#tN`. `copyLink` tries `navigator.clipboard`, then a hidden textarea and `execCommand('copy')`,
  then puts the link, selected, in `#cd-toast` (`.cd-toast-ok`; a click in the field keeps it open).
- **The More menu (`#cd-docmenubtn` → `#cd-docmenu`):** Copy link (live), "Comment on the whole document" (head,
  `comment`, live; hidden by `hideHeadOnly` once the head moves), "Delete Document…" (`write`, live, not embed),
  which shows `#cd-delconfirm` first, and always "Keyboard shortcuts" (`#cd-helpbtn`, the help that had
  its own `?` button: the header keeps one row). It closes on an outside click and on Escape.
- **Delete / Restore:** `DELETE /api/v1/docs/{id}` and `POST …/restore`, then the page loads again
  (`transport.navigate('/d/{id}')`), so the server draws the deleted or live state; an error is a toast. The
  list's `button.cd-restore[data-restore]` (Deleted filter, `write` on the row's Vault, not embed) restores in
  place: the row stays and says "restored". Neither exists in an embed render.
- **Card Copy link:** `.cd-acts` ends with `button.cd-link.cd-copylink[data-act=link]` for every reader of a
  live Document; a reader without `comment` gets `.cd-acts` with only that button.
- **Mentions (`/mentions`):** `mentions_page::hits` = `Store::mentions_for` over the readable Vaults (the API's
  query and order: the Thread's `updated_at`, newest first). Below 850 px the menu opens rightward from the
  overlay's left edge, and an item that leaves it closes the overlay. Each `li.cd-mrow[data-doc][data-t]` links
  `/d/{id}#tN` (the page selects it, turning Show resolved on only for a resolved one, as before).
- **Tests:** `tests/web_document_additions.rs` (S48-01…04, server markup per viewer, Version and embed),
  `tests/web/document-additions.spec.ts` (the clipboard, the fallback, the composer, Mentions, Delete and
  Restore), `tests/web/embed.spec.ts` (the four in the frame), `verify/scenarios/document-additions.spec.ts`.
<!-- ---- end Document additions ---- -->

<!-- ---- compare Versions ---- -->
## Compare Versions

`GET /d/{id}/diff?from=A&to=B` shows Version B's rendered Document with what changed since A marked inline. Why
each choice: `docs/decisions.md`, 2026-11-08.

- **Files:** `crates/diff/src/html.rs` (`rendered_diff`, `line_counts`: pure, over the renderer's HTML),
  `server/compare.rs` (the page, its JSON twin `api`, `compare`, `pair_of`, `compare_href`), the Compare link in `view.rs` (`#cd-compare` in
  `.cd-tools`, only with more than one Version), the "Compare Versions" blocks at the end of `app.css` and `app.js`.
- **The pair:** the link opens head−1 → head on the head and vN → head on an older Version; `from` alone is against
  the head, `to` alone against the Version before it, neither is head−1 → head, a reversed pair is shown oldest
  first, `v7` and `7` both parse, an unknown or malformed number is the 404 page. One Version, or the same one
  twice, renders a note (`#cd-dxnote`) instead of a diff.
- **The diff (`annotary_diff::html`):** both Versions' HTML comes from `render::ensure_html`, so it is what the
  Document page shows. The fragment is read into a tree of block elements; sibling blocks are diffed by their markup
  without `data-l` / `id` (a block that only moved lines is equal); in a changed run, blocks of the same element are
  paired by word similarity (an LCS, so order holds; ≥ 0.4 for a leaf, ≥ 0.2 for a container, cells of a row that
  kept its width by position) and the rest are marked whole. Lists, tables and containers whose both sides hold
  blocks recurse; any other pair is a word diff that keeps every tag of the newer block (balanced output), drops the
  older block's tags, and wraps removed words in `del.cd-del` and added ones in `ins.cd-ins` (entities, media and
  math whole). A removed block loses its `id`s and `data-l`. Every mark has `span.cd-sr` ("added: ", "removed: ",
  "changed: ", "formatting changed: "), placed where the content model allows (before a list or table, in the first
  cell of a row). Change points are `data-cd-dx="N"`: each changed top-level block is one, removed blocks followed by
  added ones are one, adjacent marks inside a list or table share one. Unchanged top-level runs fold into
  `details.cd-dx-same` (`summary.cd-dx-sum`), keeping the first block and `CONTEXT` = 2 on each side of a change.
- **Its cost is bounded by construction, and the gate comes first.** `over_limits` is a linear scan that builds nothing: a side over `MAX_BLOCKS` (20,000, table cells included) or `MAX_HTML_BYTES` (4 MiB) stops the whole comparison, with no parsing and no partial result (`too_large`, the page's note). The line counts are a sort and a merge of line hashes (`line_counts`), so no input slows them; a moved line counts for neither side. Past the gate, pairing compares sorted bags of word hashes after a length check and reads only the nodes a pair has to measure (a lone container pairs unread), streaming tokens so that reading costs no list; large runs (over `BAND_ABOVE` cells) measure each block only within `BAND` positions; a run over `MAX_PAIRING` cells is emitted whole in linear time. Keys and matrices never live across a recursion: `seq` drops its keys and `hunk` reduces its matrices to `Step`s first; a row of unchanged width takes `Cx::row` before any block diff, so a row stays a row even past the budget. Every step that can repeat per level or grow faster than its input charges its measured worst case to `WORK_BUDGET` first (`KEY_COST`, `BAG_COST`, `TOKEN_COST`, `diff_cost`, in units of about a nanosecond); past it, blocks are shown whole and the page says so. Nesting past `MAX_DEPTH` is compared whole. `strip_attrs` touches tags only. `crates/diff/tests/worst_case.rs` (`make diff-worst-case`) asserts 2 s and 64 MiB on every known worst case; add a shape when a new one turns up.
- **Any reader can ask, repeatedly:** `compare::page` and `compare::api` take one of `CONCURRENT_DIFFS` turns (2) and runs on a blocking thread, so the async workers stay free; no turn within `TURN_WAIT` (2 s, under `DRAIN_MAX`) is the 503 page. Finished diffs are kept in `AppState.diffs` by the two Versions' Markdown and HTML hashes, oldest out first, within `CACHE_BYTES`, each entry counting its HTML plus `ENTRY_BYTES`; embed media and asset links are applied after the lookup, so every viewer shares an entry.
- **The page:** the header (`.cd-dxhdr`, sticky) has `#cd-dxform` (`#cd-dxfrom`, `#cd-dxto`; a GET form, so it works
  without the script and an embed render turns it into a navigation) and `#cd-dxsum` (`+N −M lines`, `#cd-dxpos`,
  `#cd-dxprev` / `#cd-dxnext`); `.cd-dxinfo` under it has the legend and `#cd-dxopen-from` / `#cd-dxopen-to`. The
  diff is `article.cd-doc.cd-dxdoc#cd-dxdoc` (the Document typography; `.cd-app` is `cd-diffpage`, never
  `cd-docpage`, so none of the Document page's script runs on it). No Thread cards and no `#cd-data`. An embed
  render runs `embed::media` over the diff with both manifests' sizes.
- **The API (`compare::api`):** `GET /api/v1/docs/{id}/diff?from=A&to=B` (any credential + `read`, as reading a
  Version) is the page's comparison as JSON for a client that cannot read a page (the iPhone and iPad app). It and
  the page both call `compare::compare`, which resolves the pair, checks the right and diffs through the same turns
  and cache, so they cannot disagree (`tests/web_compare.rs` holds every corpus pair to it). The answer is
  `{id, vault, from, to, head, same_content, html, summary}`: `from`/`to` the pair as resolved (the page's defaults),
  `same_content` the page's "has the same content" test, `html` the `rendered_diff` fragment before any viewer's
  presentation (Asset links and media as the renderer writes them, `/a/{hash}`; no notes, header or legend),
  `summary` `{lines_added, lines_removed, blocks_added, blocks_removed, blocks_changed, changes, shown_whole,
  too_large}`. `html` and `summary` are null when nothing was compared (one Version: `head` is 1; the same Version
  twice: `from == to`); a pair `too_large` has `html` null and its line counts. Errors are JSON: an unknown or
  malformed Version or Document 404 `not_found`, 401/403 as any read, no turn 503 `busy`. The page's notes are the
  client's to word from these fields (`notes` in `compare.rs`).
- **What a client must style** (the page's rules: the "Compare Versions" block of `app.css`), inside its Document
  typography:
  - `ins.cd-ins` / `del.cd-del`: added / removed words (a tint and an underline / strike; an outline on media inside
    them). An inline run added or removed whole between blocks is an `ins.cd-ins.cd-dx-add` / `del.cd-del.cd-dx-del`.
  - `.cd-dx-add` / `.cd-dx-del` on an element (not `ins` / `del`): a block, list item, row or cell added / removed
    whole (a tint and a bar at the start edge; a removed one is struck through; a row tints its cells). Each also has
    `.cd-dx-blk`, at any depth; the page draws its `+` / `−` margin glyph only on a top-level one that is not `hr`
    (`.cd-dxdoc > .cd-dx-blk`). `hr.cd-dx-add` / `hr.cd-dx-del` restyle the rule itself.
  - `.cd-dx-mod` on a block: changed inside (a bar). `span.cd-dx-mod` wraps a changed run inside a block and takes
    no bar; `.cd-dx-fmt` with it means only the formatting changed (a dotted bar on a block).
  - `span.cd-sr`: the marks' text labels ("added: ", "removed: ", "changed: ", "formatting changed: "), hidden
    visually and kept for VoiceOver, never removed. They are absolutely positioned, so a `table` or `pre` that
    scrolls sideways must be `position: relative` or a label in it widens the page.
  - `details.cd-dx-same` with `summary.cd-dx-sum` ("N unchanged blocks", closed): a client folds it, or opens it to
    show everything.
  - `[data-cd-dx="N"]`: the change points, 1 to `summary.changes` in document order, for a next and previous control.
  A mark is never color alone.
- **Script:** `ui/compare.js` is a classic script inlined ahead of the selects, so a change is never lost, however late `app.js` runs: its listener on `document` navigates (`location.href`, or `AnnotaryEmbed.navigate` in an embed render). The change buttons are drawn `disabled` and the block at the end of `app.js` enables them when it binds them: ‹ › and `j` / `k` (off with Keyboard shortcuts Off) step through `[data-cd-dx]`, open a fold around the target, put `.cd-dx-cur` on it, scroll it to the middle and write "Change i of n" into `#cd-dxpos` (`aria-live`).
- **Tests:** `crates/diff/tests/rendered_diff.rs` (S40-01…03, S40-10, S40-11: marks, structure, folds, and every pair of the corpus
  histories reading back as either Version with the other side's marks taken out), `crates/diff/tests/rendered_diff_bounds.rs` and `rendered_diff_budget.rs` (S40-09: peak memory, deep nesting, the budget), `server/compare.rs` unit tests (S40-12), `tests/web_compare.rs` (S40-04,
  S40-05, S40-09, S46-01, S46-02), `tests/web/compare.spec.ts` (S40-04…06, S40-08), `tests/web/embed.spec.ts` (S40-07),
  `verify/scenarios/version-diff.spec.ts` (live data).
<!-- ---- end compare Versions ---- -->
- **Questions** ([questions.md](questions.md)): `server/qview.rs` splices one status pill per table Question into its `Decided` cell before the Thread strips (`cd-qx`, no `data-l`), the header gains `#cd-qopen`, the Decisions panel (`#cd-dpanel`, the Decision Cards) follows `</article>` inside `main.cd-layout` (a Markdown page without Questions keeps `<article …></article></main>` exactly), `#cd-data.questions` appears only with Questions, and `ui::page_for_ex` inlines `questions.css` / `questions.js` only then.
- **Sites** ([sites.md](sites.md)): a site's page is the review workbench (`view.rs::site_workbench`, `cd-sitepage`): the same header and `#cd-data`, its cards in the rail's `#cd-doc`, and `site.css` / `site.js` inlined only there. `app.js` added one hook: `openComposer({kind: 'site', label, json})` opens a composer in the rail's list and `postComposer` posts `json` with the body and the head. `ui::page_for_ex` joins its extra scripts (`site.js`, then `questions.js`) into one `<script type="module">`, so an extra script declares nothing at module top level that another one also declares (`site.js` is one IIFE; a duplicate declaration is a SyntaxError that kills both).
