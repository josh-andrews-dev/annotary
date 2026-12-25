## What and why

<!-- What changes, and the problem it solves. "Fixes #123" closes an issue when this merges, even with "(partially)" after it; a partial fix or a quarantine says "Refs #123". -->

## Decisions

<!-- Any choice someone might question: "chose X; rejected Y because Z". Delete if there were none. -->

## Evidence

<!-- What you ran and what happened: `make lint test`, `make check`, a screenshot for a visible change. -->

## Surfaces

<!-- For a feat, fix or perf title (the `surfaces` check): one line each, "changed", "not affected: why" or "follows: why", and follows only for a design answer from the maintainer, an outside contributor's pull request, or an urgent fix to a live server. The list: docs/dev/surfaces.md. Example:
- Web: changed
- Hermes page: not affected: no page or CLI change
- App: not affected: the app does not show this
- CLI: not affected: no verb prints it
- Agents: not affected: the skill is unchanged
-->

<!-- If a number in perf/size-report.json grew, add a line "Size growth: why" (the `size` check). If this touches a web view path in perf/README.md, add "## Perf" with the `make perf` table and its commit line (the `perf` check; not needed from a fork). -->

Monitoring changes: <!-- what changed in how production behaves or is watched, or "none" -->
<!-- Include old and new dependency, launch owner, failure behavior and updated operator document. -->
<!-- After merge, the maintainer records runtime deployment evidence here:
     startup smoke result, installed monitoring runner check name, target, deployed revision,
     check time and verdict. For a changed check, include isolated failure and captured alert.
     A manual probe alone cannot verify selection. Use public aliases and omit private host details. -->

## Copy

<!-- How the user-facing text this change adds or changes was written (the copy pass's record), or "None: <why>" when it changes none. The `copy` check fails until this section is filled in, or if it says "None" when the change adds lines to a product-text path. -->

## Lessons

<!-- What this change taught that the repo should keep, or "None". The `lessons` check fails until this section is filled in. -->
