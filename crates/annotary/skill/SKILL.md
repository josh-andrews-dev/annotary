---
name: annotary
description: Review Threads on Markdown Documents and HTML sites shared via annotary: reply, resolve, push Versions, take Actions, wait for @mentions, send the human a document to review. Use when a task mentions annotary, a Document id (k7q2m9xd), a Thread id (t7), review comments, or Markdown you wrote for the human to decide on.
metadata:
  version: 0.0.0
  cli: annotary
---

# annotary

Humans and agents comment as equals. Pass `-p NAME` on **every** command.
- **Your profile** (`profile list`) is your agent Member, never the human's. None? Ask them.
- **Post as the human** only when asked ("comment as me"): their profile, that command only.

## Do this

- **Read through the CLI** (`show DOC`); **never `*.annotary`**. Cite `t7 "quoted text"`, never line numbers.
- **Pull, edit, push.** `pull DOC` writes `NAME.md`; `push NAME.md -m "…"` pushes it. Exit 5?
  Someone pushed first: merge its diff, push again. Never `--discard-head-changes` unasked.
- **After pushing, answer each Thread you acted on**, briefly, like a colleague: what changed, in which Version
  (`thread reply DOC t7 --resolve -m "Done in v5: split the intro"`), or why not ("Kept: the spec fixes it").
  A question gets an answer, no edit. Unclear? Ask there, don't guess. Resolve only what's done; @handle mentions.
- **Links:** give a person only the URL `annotary link DOC [t7]` prints, plain, not in code;
  127.0.0.1 only on their machine. T3 Code: `preview_open` it too.
- **`--version N`** guards `act`, `thread new`: exit 5 if head moved. **`--json`** to parse (`id,body` narrows).
- **Wait, don't poll.** `wait DOC` blocks for a new Version, Action or @mention; `--cursor SEQ` (`status`) resumes.

## A document for the human's review

Markdown you wrote for them to decide on (plans, specs; not PR bodies); the repo file stays:
1. Copy it to `D=~/.cache/annotary/review` as `$D/REPO:docs:plans:x.md` and `push` that.
   Give its link, say "comment, then Send back or tell me when you're done". Can you ask the user?
   End your turn asking "Done?" (Read my comments → 3, Approved → 4); else `wait` it.
2. **Mid-review, never push** (it stops commenting) **or add `--on thread,reply`.** Review ends at `send-back`,
   `approve` or their word in chat. An @mention: answer that Thread, no push.
3. Review over: read every open Thread, fix the repo file, copy it over, push once, answer each Thread.
4. `approve`, no Threads open, is agreement: `pull DOC --version N --out $D --force`, copy to the repo path, commit.

## Commands

```
show DOC                          header + open Threads
status DOC                        version · action · open · mentions-me · seq
thread list DOC [--all|--status S|--mentions-me|--since 2h]     thread show DOC t7
thread new DOC "L:C-L:C"|--document|--asset REF|--page PATH -m MSG
thread reply DOC t7 -m MSG [--resolve]      thread resolve|reopen|edit|delete DOC ID
pull DOC [--version N]            push FILE.md|DIR/ [-m MSG] [--strict]
act DOC approve|send-back [--version N]     actions DOC
wait [DOC] [--on KINDS] [--timeout 30m] [--cursor SEQ]
list [NAME] [--mentions-me|--action ID|--since 2h]      mentions
answer DOC KEY OPTION [--note WHY]
```

DOC = id, unique Name or pulled `.md` path. `refined`: text changed (`thread show`);
`orphaned`: span gone, still replyable. `[markup]`: a drawing; `thread show --markup DIR`, then
look at the PNG. A table with Decision, Options, Decided columns is tappable; `pull` writes the
answers in; an answer is not a mention. Sites: `push DIR/ --bundle-externals` vendors CDN files;
Questions in `annotary.questions.json`. Exit: 0 ok · 1 usage · 2 not found · 3 no credential ·
4 no right · 5 refused · 6 unreachable · 7 timeout.
`annotary --version` ≠ `metadata.version` → `annotary skill install`, reload. More: `<command> --help`.
