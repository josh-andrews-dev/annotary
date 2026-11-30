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
  to, again after each of at most five redirects, `ASSET_MAX` per file, at most 100 files,
  stylesheets two levels deep) into `_vendor/<sha256[..16]>.<ext>` and rewrites the uploaded copy
  only. Head moved: file-by-file containment (`site::contains_head`) on both sides. The head's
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
  `window.parent`) `set-mode {mode}`, `show-pins {pins: [{id, selector, quote?, label}]}`,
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
- **The page:** `/d/{id}` of a site shows `site_frame`: a fresh session's `review_entry_url` in
  `<iframe sandbox="allow-scripts allow-forms">`. Compare lists added, removed and changed files.
  The list page is unchanged. The review workbench is a later change.
