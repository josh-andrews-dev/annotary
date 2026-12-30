# Annotary

Single Rust binary (`annotary`): CLI, local server (SQLite + content-addressed blobs), and
server-composed web UI for sharing Markdown documents and static HTML sites between humans and
agents with equal standing.

Also follow `.agents/rules/standard.md`; where this file says otherwise, this file wins. Its
`review-gate` rule binds the maintainer only; external contributors' PRs are reviewed by the
maintainer.

Tracker: GitHub Issues (`gh issue`). Contributor guide: `CONTRIBUTING.md`.

## Read first

- [`docs/CONTEXT.md`](docs/CONTEXT.md): glossary — use its terms (Document, Version, Vault,
  Thread, Comment, Action, Member, Tenant, Sidecar, Asset, Anchor).
- ADRs: [`0001-compute-at-the-edge.md`](docs/adr/0001-compute-at-the-edge.md),
  [`0002-concurrent-edits-by-content.md`](docs/adr/0002-concurrent-edits-by-content.md),
  [`0003-html-sites-and-sandbox.md`](docs/adr/0003-html-sites-and-sandbox.md); smaller decisions
  in [`docs/decisions.md`](docs/decisions.md).
- Spec & DoD: [`docs/phase1/spec.md`](docs/phase1/spec.md),
  [`docs/PHASE1-DONE.md`](docs/PHASE1-DONE.md).
- [`docs/dev/README.md`](docs/dev/README.md): per-area implementation notes; read the area's file
  before changing it and update it in the same PR ("extend, don't rewrite").

## Public repository

Because this is a public repo, never include private hostnames, networks, paths, private repos,
profiles, emails, or personal details in commits, files, PRs, issues, comments, or release notes;
use "a Linux host" or "a Mac" in evidence.

Use `fixtures/corpus/` for realistic Documents and `example.ts.net`, `example.com`, and `@rowan`
in examples; `crates/annotary/tests/no_personal_details.rs` guards against personal details.

## Rules

- **CLI / store boundary:** CLI talks to the server over HTTP only and never opens the store (pure
  helpers from `annotary_store` / `annotary_sidecar` are fine). Only data-dir verbs touch the
  store: `serve`, `daemon install` (first-run setup), `export` (read-only SQLite backup, no LOCK),
  and `password` (stopped store only; refused while a server holds LOCK).
- **Config & data dir:** The server never writes `config.toml`. Data dir:
  `--data-dir` > `ANNOTARY_HOME` > `~/.annotary` (`config.toml`, `server.json`, `logs/`,
  `store/{LOCK,meta.json,annotary.sqlite,blobs/}`).
- **Deploy & releases:** Server installer is `deploy/install-linux.sh` (replacing the standard's
  `deploy/install.sh`); host, URL, and deploy config stay outside the repo
  (`docs/ops-health-check.md`). Releases: `docs/dev/releases.md`.
- **Store & events:** Append new migrations in `crates/store/src/migrations.rs`; never edit one.
  Every store mutation goes through `Store::tx` + `append_event` (firing the commit hook that
  wakes `wait` and the live feed); manual transactions appending an event must call
  `fire_commit_hook` directly (see `purge_document`).
- **Server & security:** Every long-lived route (`GET /api/v1/events`, etc.) must watch
  `st.shutdown` so drain completes within `DRAIN_MAX`. Loopback trust uses peer address, never
  bind, and proxy-forwarded requests are never loopback-trusted (`server/login_guard.rs::client_ip`);
  remote access requires `--allow-remote`.
- **CLI contract:** Exit codes are defined only in `crates/annotary/src/exit.rs`; map new server
  errors in `server/error.rs` (`docs/dev/cli-conventions.md`). Results go to stdout, notes/errors
  to stderr; non-TTY is tab-separated with no header, TTY is aligned; `--json [FIELDS]` follows
  the verb.
- **Web UI:** Namespace every owned id/class `cd-`. Threads are server-spliced so first paint is
  final; card markup has one renderer (Rust), never JS. No `position: fixed`. Never load
  `admin.css` / `admin.js` on Document pages.
- **New verbs & routes:** A new verb needs TTY + non-TTY tests, a
  `tests/e2e/10-readonly/json-fields.trycmd` line, every exit path, a `cli/help.rs::TOP` entry,
  and regenerated `help.trycmd`. A new route needs a row in `tests/access_api.rs`'s `endpoints()`.
- **Skill, goldens & perf:** `crates/annotary/skill/SKILL.md` is capped at 60 lines; changing a
  verb's output or named flag updates the skill, goldens (`make goldens` — review the diff, never
  weaken to pass), and `tests/token-report.md` (`make token-report`) together. Any edit to
  `tests/e2e/95-agent-flow/agent.trycmd` is a deliberate decision recorded in the PR. Perf budgets
  and size ceilings live only in `perf/BUDGETS.md` (changed only via its budget-raise rule;
  `make size-report` updates `perf/size-report.json`).
- **Tests:** Add new spec ids to `tests/SPEC.md` first (`## Stories` included), then tag tests
  with `spec:` markers (never in implementation code). Wrap any spawned `annotary serve` in
  `ServeGuard` (`crates/annotary/tests/common/serve.rs`) immediately so panics do not leak servers
  (`docs/dev/testing.md`).

## Hit every surface

Before done, walk [`docs/dev/surfaces.md`](docs/dev/surfaces.md) and fill the PR's `## Surfaces`
section (`surfaces` check): web page, embed mode, API, iPhone/iPad app, annotary-hermes, CLI
output and skill, reverse states, docs. Update affected surfaces in the same run; `follows:` is
only for a design answer from the maintainer, an outside contributor, or an urgent live fix.

## Commands

Toolchain: rustup stable + Node LTS. Keep `make test` under 60 s. `make check` is the full DoD
(`make check-ci` / `PERF=0 make check` skips `make perf`). See `make help` and
[`docs/dev/commands.md`](docs/dev/commands.md) for all targets.
