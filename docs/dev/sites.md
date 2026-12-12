# HTML sites (ADR 0003 — extend, don't rewrite)

A Site is a Document of kind `site`: static pages, styles, scripts and media, pushed file by file,
served from an opaque sandbox origin, commented on with page Threads and pins. The why is
[ADR 0003](../adr/0003-html-sites-and-sandbox.md).

- **Files:** `crates/store/src/site.rs` (`check_site_path`, `validate`, `contains_head`, `diff`,
  `page_text`, `place_html`, `apply_on_push`, content sessions; caps `SITE_MAX_FILES` in
  `caps.rs`, the HTML Anchor caps in `site.rs`), migration v9, `crates/sidecar` (`Placement.path`,
  `route`, `selector`, `tag_name`, `text`, `point`, `quote`; `Sidecar.kind` / `entry`;
  `AnswerEntry.note`), `server/sandbox.rs` (the content routes, the CSP, the bridge, content
  sessions), `server/ui/site_shim.js` + `site_bridge.js` (served together as `bridge.js`),
  `server/view.rs::site_frame`, `server/compare.rs` (`site_diff`), `cli/site.rs` (push, pull, the
  walk, external references, `--bundle-externals`), `cli/thread.rs` (`--page`, the anchor cell).
- **Storage:** `documents.kind`, `versions.entry_path`; a site Version's `md_hash` is its entry
  page's blob and its manifest lists every file `{ref, hash, size, type}` (no `missing`, no `via`).
  Identity, `already`, `same_as`, GC and purge are the Markdown ones. A site has no render
  (`renderer` / `html_hash` null). Its Questions are `find_site` of `annotary.questions.json`.
- **Push** (`cli/site.rs`): `push DIR/` or `push PAGE.html` (root = the folder, entry =
  `index.html` or the page; `--entry PATH`); Name = the folder's name; Sidecar
  `<parent>/<name>.annotary`. The walk skips `.git`, `.hg`, `.svn`, `node_modules`, `.DS_Store`,
  `Thumbs.db` and `*.annotary`, follows symlinks inside the root only (exit 5 otherwise), refuses
  `_annotary/` paths (exit 1). Progress line `files: N (P pages), K new (SIZE)`. External
  references (`html_refs` / `css_refs`: `src`, `srcset`, `poster`, `data`, `link href`, `url()`,
  `@import`; never `<a>`, `<form>`, `<base>`) are warnings, `--strict` exit 5.
  `--bundle-externals` fetches with `fetch_public` (`is_public` on every address the host resolves
  to, and again after each of at most five redirects; each hop is looked up once, and ureq connects
  only to those checked addresses through the `Checked` resolver with no proxy so a second lookup
  cannot return different addresses; `fetch_checked` accepts the lookup function for tests, S59-01;
  `ASSET_MAX` per file, at most 100 files,
  stylesheets two levels deep) into `_vendor/<sha256[..16]>.<ext>` and rewrites the uploaded copy
  only; if a `_vendor/` path already exists in the folder (such as in a site pulled after an earlier bundle), bundling replaces its bytes in place rather than adding a second manifest entry. Head moved: file-by-file containment (`site::contains_head`) on both sides. The head's
  Answers must be in `annotary.questions.json` (`questions::recorded_site`).
- **Pull** (`site::pull`): `<out>/<name>/` + `<out>/<name>.annotary`; local edits = the folder's
  files differ from the Sidecar's base manifest (and from what would be written); `--force`
  overwrites; files already right are left alone; files the Sidecar of this Document tracked that the
  Version no longer has are removed (`, N removed`); the head's questions file gets its Answers.
- **Content sessions:** `POST /api/v1/docs/{id}/content-session {version?}` (`read`) →
  `{token, doc, version, entry_path, base_url, entry_url, review_entry_url, expires_at,
  sandbox_url}`; 32 base62 characters, `sha256` in `content_sessions`, 15 minutes; checked on
  every request against the Member (enabled, `read` on the Vault) and the Document (a site).
  `create_content_session` sweeps expired rows; housekeeping does too (`sweep_content_sessions`);
  purge deletes the Document's. URLs are absolute on `--sandbox-url`, else relative (`/s/…`).
  The site's Document and Compare pages get theirs from `sandbox::page_session`, which reuses the
  Member's session for that Version (cached in memory in `AppState::page_sessions`) as long as at
  least half of its 15-minute lifetime remains and it is still in the store. That keeps rendered
  pages byte-identical across requests (an embed response over `PART_MAX` re-renders the page for
  each part and needs a single ETag), whereas the route above always creates a new session. For the
  same reason, `view.rs` reads `seq` after any writes a render performs (such as the Web Device on
  first use).
- **Content routes** (`sandbox::routes`): `/s/{token}` and `/s/{token}/` redirect (302) to the
  entry; `/s/{token}/{*path}` serves a manifest file (a directory path opens its `index.html`);
  `_annotary/bridge.js` is the bridge. `guard` answers 405 for anything but GET/HEAD and sets the
  headers on every answer: `nosniff`, `no-referrer`, `private, no-store`, ACAO `*`, no
  `Set-Cookie`, `sandbox; default-src 'none'` unless the answer set its own. A page gets
  `page_csp(<origin>/s/<token>/, frame-ancestors)`: the origin is `--sandbox-url`'s, else the
  request's `Host` without a scheme (validated to host characters). `frame-ancestors` names the
  app: `'self'` only without a sandbox, the public URL and the server URL.
- **Sandbox listener:** `serve --sandbox-port PORT` (`ANNOTARY_SANDBOX_PORT`) binds
  `127.0.0.1:PORT` (`server::Sandbox`, `run_with`): `sandbox::router` = the content routes +
  `GET /sandbox/health` + 404; it stops with the main server. `--sandbox-url URL`
  (`ANNOTARY_SANDBOX_URL`, not stored) is the public origin (default `http://127.0.0.1:PORT`).
  Deploy: `deploy/install-linux.sh` `--sandbox-port/--sandbox-url/--sandbox-tailscale-service`,
  `deploy/healthcheck.sh`'s `sandbox` check ([ops-health-check.md](../ops-health-check.md)).
  Tests: `TestServer::start_with_sandbox`.
- **Bridge protocol** (`cd-site-*`, `v: 1`, `postMessage` to `window.parent` with `'*'`, page
  content only): out `ready {path, route, title, mode}`, `page-change {path, route, title}`,
  `pin {pin}`, `selection {pin}`, `mode {mode}`, `blocked {href}`; in (only from
  `window.parent`) `hello` (asks the frame to resend `ready` once the page is ready, in case the parent
  listener starts after the frame's initial `ready`), `set-mode {mode}`, `show-pins {pins: [{id, selector, quote?, label}]}`,
  `scroll-to {selector?, quote?}`, `clear-pins`. A pin is `{path, route, selector, tag_name, text,
  point {x, y} (permille), quote {exact, prefix, suffix}, rect}`, which is what
  `POST …/threads {subject: html_pin}` takes (less `rect`). Links under the prefix keep
  `review=1`; others are blocked with a toast.
- **Threads:** `ThreadSubject::HtmlPin` / `HtmlPage`, `NewThread::html(Placement, body)`,
  `check_html_target` (path, caps, a pin needs a selector, text or quote); the head manifest must
  hold the path (`PageNotOnHead` → 409 `page_not_on_head` + `pages[]`). Re-anchoring:
  [reanchoring.md](reanchoring.md). CLI anchor cell `page PATH` / `vN:PATH "quote"`, `--json`
  `anchor {version, page, status, route?, selector?, tag_name?, text?, point?, quote?}`.
- **No render:** `GET …/versions/{n}/html` and `POST …/rerender` answer 409 `not_markdown` for a
  site, and `POST /api/v1/rerender` skips sites. A Question's `page` is a site path
  (`is_site_page`: no scheme, query or `_annotary/`), checked again when stored JSON is read.
- **Shutdown:** `run_with` raises the shutdown flag whenever the main listener ends and gives the
  sandbox listener what is left of `DRAIN_MAX` since the signal, then aborts it.
- **The workbench** (D5 A; `view.rs::site_workbench`, `ui/site.css`, `ui/site.js`, inlined only on
  a site's Document and Compare pages, never on `/` or a Markdown page): `/d/{id}` and `/d/{id}/v/{n}`
  keep the Document header, then the site bar (`#cd-pgbtn` / `#cd-pgmenu`, the pages of
  `site::pages`; `[data-mode]` Interact | Comment, Interact first; `[data-width]` Desktop | Phone;
  `#cd-qopen`; `#cd-railbtn`), the stage with `site_frame` (`#cd-site-frame`: the `review_entry_url` of a reused `page_session`, `sandbox="allow-scripts allow-forms"`, `referrerpolicy="no-referrer"`), and
  the rail `#cd-wbrail`: tabs `#cd-tab-threads` / `#cd-tab-dec`, `[data-scope]` This page | All
  pages, `#cd-addpage` / `#cd-addsite` (head, live, `comment`), and the cards in `#cd-doc` (one
  `.cd-strip-doc` and the orphaned strip, so `app.js` keeps them live as on a Markdown page; a page or
  pin card carries `data-page`). `#cd-data.site` is `{pages, entry, base_url, expires_at}`; an HTML
  Thread's item adds `page` and, for a pin, `route`, `selector`, `pq` (the quote's exact text).
  `.cd-app` wears `cd-sitepage`; `site.css` overrides the margin layout for the rail (strips static,
  no tie) and makes the rail a sheet below 900 px.
- **`site.js`** (one IIFE: it shares a module script with `questions.js`): accepts only
  `ev.source === frame.contentWindow` with `v: 1`; on `cd-site-ready` / `page-change` it sets the
  page (Page Switcher, `#cd-route`, the filter), re-sends the mode and `cd-site-show-pins` (the
  page's open, placed `html_pin`s: `{id, selector, quote: {exact}, label}`), and a pending
  `cd-site-scroll-to`; `cd-site-pin` / `cd-site-selection` in Comment mode open
  `cd.openComposer({kind: 'site', label, json})` (`app.js` posts `json` with the body and the head);
  `cd-site-blocked` is a toast. A card click on another page loads it (`?review=1`, the pin's
  route) and scrolls when it is ready. Once its message listener is installed, it sends `cd-site-hello` so a frame that became ready earlier reports ready again. A MutationObserver on `#cd-doc` re-filters and re-sends the
  pins after every card change (live events included). Keys on `window` in capture, before
  `app.js`: `i` / `c`, `]` (the rail; `app.js` reads `]` as newer Version elsewhere), `esc` leaves
  Comment mode. The session is renewed 90 s before `expires_at` (13 minutes when the clock
  disagrees), and the frame reopens its page on the new `base_url`; a page switch within two
  minutes of it renews first. `window.cdSite.tab()` is how `questions.js` opens the Decisions tab.
- **Compare** (`compare.rs::site_sides`): the files that changed, then `#cd-dxpage` over every page
  of either Version (opening on the first that changed, else the entry) and one `.cd-dxside` per
  Version, each a `site_frame` on its own content session (`data-base`, `data-pages`); a page a
  Version lacks shows `.cd-dxgone`. `site.js` switches both frames. The list marks a site's row
  `Site · N pages` with `.cd-chip` (no new styles on `/`).
- **A Question's Thread on a site** is a page Thread on the Question's page (its `page` without the
  `#…`, else the entry): `POST …/threads {subject: html_page, path, question}`; `Store::new_thread`
  takes `question` on a span, page or pin Thread and computes a range only for Markdown.
- **Tests:** `tests/sites_api.rs`, `tests/web_sites.rs` (S53-01, S53-07…09, S54-04),
  `tests/cli_sites.rs`, `tests/web/sites.spec.ts` (S53-02…07, S54-04; the fixture site is
  `fixtures/sites/fieldnotes/`), `verify/scenarios/site-workbench.spec.ts`.
