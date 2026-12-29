#!/usr/bin/env python3
"""Check a repo against the standard's file rules. Exit 1 on any finding.

    python3 scripts/standard/lint.py [repo-root]

Checks: the Makefile's pipefail shell line; no Python embedded in committed shell scripts; no
hand-set app versions; skill file sizes (always_loaded.py holds the rest); documents at the root; the pre-commit
and pre-push hooks; no GitHub-hosted Linux or Windows runner in a private workflow (GitHub-hosted
macos-* runners are allowed); no GitHub cache on a self-hosted job or composite action; inline
reasons on lint suppressions and tracker IDs on TODO/HACK comments on changed lines; broken links in active docs, missing paths in README.md, AGENTS.md and the
rules, and missing make targets in README.md and AGENTS.md (the rest of docs/ is the weekly
documentation sweep's; checking it here failed most repos on design notes that name planned files);
the recorded standard version is the latest repo-standard tag.
A public repo (`visibility: public` in .agents/standard.yml) runs on GitHub-hosted runners, so
the private runner and cache checks are off there and a self-hosted runner is refused, its
open-source documents may sit at the root, and a
version lookup that cannot read the private template only warns, in CI too. It records the server
host `generic`, whatever host it runs on: the repo is published, and an answers file edited by hand
reaches no Copier check until the next update.
Reads tracked and untracked (not ignored) files only; the docs check reads tracked docs only.
Stdlib only; runs on Python 3.9.
"""
import json
import os
import re
import subprocess
import sys
import tempfile
import time

PIPEFAIL_LINE = "SHELL := /bin/bash -o pipefail"
FILE_LIMIT = 24000          # bytes per skill file (Antigravity's cap)
ROOT_DOCS = {"AGENTS.md", "CLAUDE.md", "GEMINI.md", "DESIGN.md", "README.md", "CONTRIBUTING.md"}
# Where GitHub's community profile looks. The template no longer ships CODE_OF_CONDUCT.md, but a
# public repo may keep its own, so it stays allowed (docs/decisions.md in repo-standard, 2026-11-02).
PUBLIC_ROOT_DOCS = ROOT_DOCS | {"SECURITY.md", "CODE_OF_CONDUCT.md"}
# `python3 -c`, `python3 <<EOF`, and `python3 - [args] <<EOF` (the script on stdin, arguments
# before the redirect), each after any flags; `python3 tool.py <<EOF` feeds a real file its input.
EMBEDDED_PYTHON = re.compile(r"\bpython[0-9.]*(?:\s+-[A-Za-z]+)*(?:\s+-c\b|\s+-(?:\s+[^\s<>|;&]+)*\s*<<|\s*<<)")
PLACEHOLDER_VERSIONS = {"0", "0.0", "0.0.0", "1"}


class NotARepo(Exception):
    pass


def is_public(root):
    """True when `.agents/standard.yml` records `visibility: public`; any other value, or none, is
    a private repo, which keeps every check."""
    path = os.path.join(root, ".agents", "standard.yml")
    if not os.path.isfile(path):
        return False
    return any(re.match(r"^visibility:\s*['\"]?public['\"]?\s*$", line) for line in read(root, ".agents/standard.yml").splitlines())


def files(root):
    result = subprocess.run(
        ["git", "-C", root, "ls-files", "--cached", "--others", "--exclude-standard", "-z"],
        capture_output=True)
    if result.returncode != 0:
        raise NotARepo(root)
    out = result.stdout.decode()
    return sorted(p for p in out.split("\0") if p and os.path.isfile(os.path.join(root, p)))


def read(root, path):
    with open(os.path.join(root, path), encoding="utf-8", errors="replace") as f:
        return f.read()


def is_shell(root, path):
    if path.endswith((".sh", ".bash", ".zsh")) or path.startswith(".githooks/"):
        return True
    try:
        with open(os.path.join(root, path), "rb") as f:
            first = f.readline(200)
    except OSError:
        return False
    return first.startswith(b"#!") and re.search(rb"\b(ba|z)?sh\b", first) is not None


def check_makefile(root, paths, problems):
    if "Makefile" not in paths:
        return
    lines = [l.strip() for l in read(root, "Makefile").splitlines()]
    if PIPEFAIL_LINE not in lines:
        problems.append("Makefile: missing `%s` (a failing pipe would pass)" % PIPEFAIL_LINE)


def check_shell(root, paths, problems):
    for p in paths:
        if not is_shell(root, p):
            continue
        for n, line in enumerate(read(root, p).splitlines(), 1):
            if line.lstrip().startswith("#"):
                continue
            if EMBEDDED_PYTHON.search(line):
                problems.append("%s:%d: Python embedded in a shell script; move it to a sibling .py file" % (p, n))


def check_versions(root, paths, problems):
    def hand_set(value):
        value = value.strip().strip("\"'")
        return value and not value.startswith("$") and value not in PLACEHOLDER_VERSIONS

    for p in paths:
        name = os.path.basename(p)
        if name == "project.yml" or p.endswith(".xcconfig"):
            for n, line in enumerate(read(root, p).splitlines(), 1):
                m = re.match(r"\s*(MARKETING_VERSION|CURRENT_PROJECT_VERSION)\s*[:=]\s*(\S+)", line)
                if m and hand_set(m.group(2)):
                    problems.append("%s:%d: %s is set by hand (%s); the version comes from the git tag"
                                    % (p, n, m.group(1), m.group(2)))
        elif name == "Info.plist":
            text = read(root, p)
            for key in ("CFBundleShortVersionString", "CFBundleVersion"):
                m = re.search(r"<key>%s</key>\s*<string>([^<]*)</string>" % key, text)
                if m and hand_set(m.group(1)):
                    problems.append("%s: %s is set by hand (%s); the version comes from the git tag"
                                    % (p, key, m.group(1)))
        elif name == "package.json" and "node_modules/" not in p:
            try:
                data = json.loads(read(root, p))
            except ValueError:
                continue
            version = str(data.get("version", ""))
            if not data.get("private") and hand_set(version):
                problems.append("%s: version %s is set by hand on a published package; "
                                "the version comes from the git tag" % (p, version))
        elif name in ("build.gradle", "build.gradle.kts"):
            for n, line in enumerate(read(root, p).splitlines(), 1):
                m = re.match(r"\s*(versionName|versionCode)\s*=?\s*(\S+)", line)
                if m and hand_set(m.group(2)):
                    problems.append("%s:%d: %s is set by hand (%s); the version comes from the git tag"
                                    % (p, n, m.group(1), m.group(2)))


def check_sizes(root, paths, problems):
    """Skill files; the files loaded at session start are always_loaded.py's."""
    for p in paths:
        if p.startswith(".agents/skills/") and p.endswith(".md"):
            size = os.path.getsize(os.path.join(root, p))
            if size >= FILE_LIMIT:
                problems.append("%s: %d bytes; keep skill files under %d" % (p, size, FILE_LIMIT))


def check_root(root, paths, problems):
    allowed = PUBLIC_ROOT_DOCS if is_public(root) else ROOT_DOCS
    for p in paths:
        if "/" not in p and p.lower().endswith((".md", ".txt", ".pdf")) and p not in allowed:
            problems.append("%s: documents other than %s go in docs/" % (p, ", ".join(sorted(allowed))))


def check_public_host(root, paths, problems):
    if not is_public(root):
        return
    for line in read(root, ".agents/standard.yml").splitlines():
        host = re.match(r"^server_host:\s*['\"]?([^'\"\s]+)", line)
        if host and host.group(1) != "generic":
            problems.append(".agents/standard.yml: server_host is %s, but a public repo names no host; update "
                            "with -d server_host=generic and set SERVER_SSH outside the repo" % host.group(1))


HOOKS = {"pre-commit": "it runs gitleaks on staged changes",
         "pre-push": "it runs gitleaks on the commits each push sends"}


def check_hook(root, paths, problems):
    for name, purpose in HOOKS.items():
        path = ".githooks/" + name
        hook = os.path.join(root, ".githooks", name)
        if not os.path.isfile(hook):
            problems.append("%s: missing (%s)" % (path, purpose))
        elif not os.access(hook, os.X_OK):
            problems.append("%s: not executable" % path)
        elif "gitleaks" not in read(root, path):
            problems.append("%s: does not run gitleaks" % path)


# GitHub-hosted labels; any other literal label, or a runner group, routes a job to a self-hosted
# runner even without the `self-hosted` label.
HOSTED_FAMILIES = {"macos": "macOS", "windows": "Windows", "ubuntu": "Ubuntu"}
PRIVATE_DISALLOWED_HOSTED_FAMILIES = {"Windows", "Ubuntu"}
HOSTED_PREFIX = "(" + "|".join(HOSTED_FAMILIES) + ")"
HOSTED_LABEL = re.compile(HOSTED_PREFIX + r"-[\w.-]+", re.I)
# Dynamic hosted labels keep a literal hosted family prefix (`macos-`, `ubuntu-`, `windows-`)
# followed by an interpolated expression or a GitHub Actions `format()` placeholder.
HOSTED_DYNAMIC_LABEL = re.compile(HOSTED_PREFIX + r"-(?:[\w.-]|%EXPR%)+", re.I)
HOSTED_EXPR_LABEL = re.compile(HOSTED_PREFIX + r"-(?:[\w.-]|\{\d+\})+", re.I)
HOSTED_DYNAMIC_OR_EXPR_LABEL = re.compile(HOSTED_PREFIX + r"-(?:[\w.-]|%EXPR%|\{\d+\})+", re.I)
HOSTED_MACOS_DYNAMIC_OR_EXPR_LABEL = re.compile(r"macos-(?:[\w.-]|%EXPR%|\{\d+\})+", re.I)
EXPRESSION = re.compile(r"\$\{\{.*?\}\}", re.S)
EXPR_TOKEN = re.compile(r"\x00EXPR(\d+)\x00")
EXPR_STRING = re.compile(r"'((?:[^']|'')*)'")
RUNS_ON = re.compile(r"^(\s*)runs-on:\s*(.*)$")
BLOCK_SCALAR_HEADER = re.compile(r"^[|>](?:[+-]\d*|\d+[+-]?)?$")
BLOCK_SCALAR_MAP = re.compile(r":\s*[|>](?:[+-]\d*|\d+[+-]?)?\s*$")
BLOCK_SCALAR_LIST = re.compile(r"^\s*-\s+[|>](?:[+-]\d*|\d+[+-]?)?\s*$")
LIST_ITEM = re.compile(r"^(\s*)-(?:\s+|$)")
KEY_VALUE = re.compile(r"^([\w-]+):(?:\s+(.*))?$")


def without_yaml_comment(line):
    return re.sub(r"(^|\s)#.*$", "", line)


def _iter_non_scalar_lines(lines, step_run_and_runs_on_only=False):
    """Yield (index, 1-based lineno, raw line, uncommented code, indent) for each line outside
    YAML block scalar bodies. A block scalar header line itself is yielded before its body is
    skipped. When `step_run_and_runs_on_only` is True, only `runs-on:` block scalars and `run:`
    block scalars inside a `steps:` section are skipped (leaving matrix scalars visible)."""
    scalar_indent = None
    steps_indent = None
    for i, line in enumerate(lines):
        if scalar_indent is not None:
            if not line.strip():
                continue
            if len(line) - len(line.lstrip()) > scalar_indent:
                continue
            scalar_indent = None
        code = without_yaml_comment(line)
        ind = len(code) - len(code.lstrip()) if code.strip() else 0
        yield i, i + 1, line, code, ind
        if not code.strip():
            continue
        list_item = LIST_ITEM.match(code)
        if step_run_and_runs_on_only:
            if steps_indent is not None and (ind < steps_indent or (ind == steps_indent and not list_item)):
                steps_indent = None
            if not list_item and re.match(r"^\s*steps\s*:\s*(?:&[A-Za-z0-9_-]+\s*)?$", code):
                steps_indent = ind
            rest = code[list_item.end():] if list_item else code.lstrip()
            kv = KEY_VALUE.match(rest)
            if kv and BLOCK_SCALAR_MAP.search(code):
                key = kv.group(1)
                if key == "runs-on" or (key == "run" and steps_indent is not None):
                    scalar_indent = list_item.end() if list_item else ind
        elif BLOCK_SCALAR_LIST.match(code):
            scalar_indent = ind
        elif BLOCK_SCALAR_MAP.search(code):
            scalar_indent = list_item.end() if list_item else ind


def _decode_block_scalar(lines, start_idx, parent_indent, header):
    folded = header[0] == ">"
    explicit = re.search(r"\d+", header)
    raw = []
    for later in lines[start_idx + 1:]:
        if not later.strip():
            raw.append("")
            continue
        if len(later) - len(later.lstrip()) <= parent_indent:
            break
        raw.append(later)
    while raw and not raw[-1].strip():
        raw.pop()
    if not raw:
        return ""
    if explicit:
        content_indent = parent_indent + int(explicit.group(0))
    else:
        content_indent = min(len(l) - len(l.lstrip()) for l in raw if l.strip())
    stripped = [l[content_indent:] if len(l) >= content_indent else l.lstrip() for l in raw]
    if not folded:
        return "\n".join(stripped).strip()
    out = []
    for line in stripped:
        if not line:
            out.append("\n")
        elif out and out[-1] != "\n":
            out.append(" " + line)
        else:
            out.append(line)
    return "".join(out).strip()


def runs_on_value(lines, i):
    m = RUNS_ON.match(without_yaml_comment(lines[i]))
    indent, value = len(m.group(1)), m.group(2).strip()
    if BLOCK_SCALAR_HEADER.fullmatch(value):
        return _decode_block_scalar(lines, i, indent, value)
    # An expression becomes a bracket-free marker, so it neither opens a list nor splits a label.
    def unclosed(v):
        v = EXPRESSION.sub("%EXPR%", v)
        return v.count("[") + v.count("{") > v.count("]") + v.count("}")

    rest = iter(lines[i + 1:])
    if value:
        # A flow list or mapping may continue on later lines until it closes.
        for later in rest:
            if not unclosed(value):
                break
            value += " " + without_yaml_comment(later).strip()
    else:
        block = []
        for later in rest:
            code = without_yaml_comment(later)
            if not code.strip():
                continue
            depth = len(code) - len(code.lstrip())
            # A block list may sit at the key's own indent; anything else there ends the value.
            if depth < indent or (depth == indent and not re.match(r"\s*-(\s|$)", code)):
                break
            block.append(code.strip())
        value = ", ".join(block)
    return value


def runs_on_not_hosted(value):
    value = EXPRESSION.sub("%EXPR%", value)
    if re.search(r"(^|[{,\s])(group|labels):", value):
        return True
    for label in re.split(r"[,\[\]{}]", value):
        label = label.strip().lstrip("-").strip().strip("'\"")
        if label and not label.startswith("*") and "%EXPR%" not in label and not HOSTED_LABEL.fullmatch(label):
            return True
    return False


def _hosted_match(label, pattern):
    hosted = pattern.fullmatch(label)
    return HOSTED_FAMILIES[hosted.group(1).lower()] if hosted else None


def _resolve_json(text, selector):
    try:
        data = json.loads(text)
        while selector:
            match = re.match(r"\s*(?:\.\s*([\w-]+)|\[\s*(?:([0-9]+)|'((?:[^']|'')*)')\s*\])", selector)
            if not match:
                return False, None
            key, index, quoted = match.groups()
            data = data[int(index) if index else key or quoted.replace("''", "'")]
            selector = selector[match.end():]
    except (ValueError, KeyError, IndexError, TypeError):
        return False, None
    return True, data


def _json_hosted_families(text, selector):
    ok, data = _resolve_json(text, selector)
    if not ok:
        return []
    if isinstance(data, dict):
        data = data.get("labels")
    if isinstance(data, str):
        data = [data]
    if not isinstance(data, list) or not all(isinstance(item, str) for item in data):
        return []
    if any(item.strip().lower() == "self-hosted" for item in data):
        return []
    found = []
    for item in data:
        family = _hosted_match(item.strip(), HOSTED_EXPR_LABEL)
        if family and family not in found:
            found.append(family)
    return found


def _json_string_values(text, selector):
    ok, data = _resolve_json(text, selector)
    return [data.strip()] if ok and isinstance(data, str) else []


def _split_expr(part, separator):
    depth = start = 0
    for token in re.finditer(EXPR_STRING.pattern + r"|&&|\|\||[(),]", part):
        op = token.group()
        if op == "(":
            depth += 1
        elif op == ")":
            depth -= 1
        elif not depth and op == separator:
            yield part[start:token.start()].strip()
            start = token.end()
    yield part[start:].strip()


MATRIX_KEY = re.compile(r"\s*(?:\.\s*([\w-]+)|\[\s*'([^']+)'\s*\])")


def _runner_literals(expr, matrix):
    # Only the final operand of an && chain can return a nonempty label.
    # Each || alternative can supply one. Predicate arguments never select a runner.
    pending = [(expr[3:-2].strip(), None, "")]
    while pending:
        part, selector, access = pending.pop()
        literal = EXPR_STRING.fullmatch(part)
        if literal:
            if access:
                continue
            yield literal.group(1).replace("''", "'").strip(), selector
            continue
        branches = [list(_split_expr(alt, "&&"))[-1] for alt in _split_expr(part, "||")]
        if branches != [part]:
            pending.extend((branch, selector, access) for branch in reversed(branches))
            continue
        if matrix and part[:6].lower() == "matrix":
            remaining = part[6:] + access
            keys = []
            while remaining:
                key = MATRIX_KEY.match(remaining)
                if not key:
                    break
                keys.append((key[1] or key[2]).lower())
                remaining = remaining[key.end():]
            if not remaining:
                for value in matrix.get(tuple(keys), ()):
                    yield value, selector
            continue
        call = re.fullmatch(r"(fromJSON|format)?\s*\((.*)\)(.*)", part, re.I | re.S)
        if not call:
            continue
        name, args, suffix = call.groups()
        access = suffix + access
        if name and name.lower() == "fromjson":
            selector, access = access, ""
        elif name:
            values = list(_split_expr(args, ","))
            placeholder = re.fullmatch(r"'\{([0-9]{1,9})\}'", values[0])
            if placeholder:
                index = int(placeholder.group(1)) + 1
                if index >= len(values):
                    continue
                args = values[index]
            else:
                expanded = _format_templates(values, matrix)
                for item in reversed(expanded):
                    pending.append((item, selector, access))
                continue
        pending.append((args.strip(), selector, access))


def _expr_part_known_strings(part, matrix):
    alts = []
    for lit, sel in _runner_literals("${{ " + part + " }}", matrix):
        if sel is not None:
            for s in _json_string_values(lit, sel):
                if s not in alts:
                    alts.append(s)
        elif lit not in alts:
            alts.append(lit)
    return alts


def _format_templates(values, matrix):
    if not values:
        return []
    templates = _expr_part_known_strings(values[0], matrix)
    if not templates:
        return [values[0].strip()]
    all_results = []
    for template in templates:
        parts = re.split(r"(\{[0-9]{1,9}\})", template)
        results = [parts[0]]
        for i in range(1, len(parts), 2):
            token = parts[i]
            index = int(token[1:-1]) + 1
            alts = _expr_part_known_strings(values[index], matrix) if index < len(values) else []
            alts = alts or [token]
            tail = parts[i + 1]
            next_results = []
            for prefix in results:
                for alt in alts:
                    next_results.append(prefix + alt + tail)
                    if len(next_results) >= 64:
                        break
                if len(next_results) >= 64:
                    break
            results = next_results
        for r in results:
            if r not in all_results:
                all_results.append(r)
                if len(all_results) >= 64:
                    break
        if len(all_results) >= 64:
            break
    return ["'%s'" % r.replace("'", "''") for r in all_results]



def _unescape_expr(expr, single_quoted, double_quoted):
    if single_quoted:
        return expr.replace("''", "'")
    if double_quoted:
        return expr.replace('\\"', '"')
    return expr


def _strip_outer_parens(part):
    part = part.strip()
    while part.startswith("(") and part.endswith(")"):
        depth = 0
        enclosed = True
        for token in re.finditer(EXPR_STRING.pattern + r"|[()]", part):
            op = token.group()
            if op == "(":
                depth += 1
            elif op == ")":
                depth -= 1
                if depth == 0 and token.end() != len(part):
                    enclosed = False
                    break
        if not enclosed or depth != 0:
            break
        part = part[1:-1].strip()
    return part


def _expand_partial_token(tok, exprs, single_quoted, double_quoted, resolver):
    """Expand each `EXPR_TOKEN` in `tok` with surrounding literal text via `resolver(expr)` -> list[str].
    Returns None if any expansion overflows the product cap."""
    parts = EXPR_TOKEN.split(tok)
    results = [parts[0]]
    for i in range(1, len(parts), 2):
        expr = _unescape_expr(exprs[int(parts[i])], single_quoted, double_quoted)
        alts = resolver(expr)
        if not alts:
            return None
        tail = parts[i + 1]
        next_results = []
        for prefix in results:
            for alt in alts:
                next_results.append(prefix + alt + tail)
                if len(next_results) > 64:
                    return None
        results = next_results
    return results


def _expr_complete_values(part, allow_json_list=False):
    """Return every possible runtime string value of `part` when statically complete, or None if
    any branch is opaque, missing an unconditional fallback, grouped, or multi-label."""
    part = _strip_outer_parens(part)
    if not part:
        return None
    literal = EXPR_STRING.fullmatch(part)
    if literal:
        val = literal.group(1).replace("''", "'").strip()
        return [val] if val else None
    alts = list(_split_expr(part, "||"))
    if len(alts) > 1:
        results = []
        for idx, alt in enumerate(alts):
            alt = _strip_outer_parens(alt)
            chain = list(_split_expr(alt, "&&"))
            if len(chain) > 1:
                if idx == len(alts) - 1:
                    return None  # trailing && without unconditional fallback can evaluate to false
                branch = chain[-1]
            else:
                branch = alt
            vals = _expr_complete_values(branch, allow_json_list)
            if not vals:
                return None
            for v in vals:
                if v not in results:
                    results.append(v)
        return results
    if len(list(_split_expr(part, "&&"))) > 1:
        return None
    call = re.fullmatch(r"(fromJSON|format)\s*\((.*)\)(.*)", part, re.I | re.S)
    if not call:
        return None
    name, args, suffix = call.groups()
    if name.lower() == "fromjson":
        json_texts = _expr_complete_values(args, allow_json_list=False)
        if not json_texts:
            return None
        results = []
        for jt in json_texts:
            ok, data = _resolve_json(jt, suffix)
            if not ok:
                return None
            if allow_json_list:
                if isinstance(data, dict):
                    if "group" in data or set(data.keys()) - {"labels"}:
                        return None
                    data = data.get("labels")
                if isinstance(data, str):
                    items = [data]
                elif isinstance(data, list) and all(isinstance(x, str) for x in data):
                    items = data
                else:
                    return None
                if len(items) != 1:
                    return None
                item = items[0].strip()
                if not item or item.lower() == "self-hosted":
                    return None
                if item not in results:
                    results.append(item)
            else:
                if not isinstance(data, str) or not data.strip():
                    return None
                item = data.strip()
                if item not in results:
                    results.append(item)
        return results
    if suffix.strip():
        return None
    values = list(_split_expr(args, ","))
    if not values:
        return None
    placeholder = re.fullmatch(r"'\{([0-9]{1,9})\}'", values[0])
    if placeholder:
        index = int(placeholder.group(1)) + 1
        if index >= len(values):
            return None
        return _expr_complete_values(values[index], allow_json_list)
    tmpl_lit = EXPR_STRING.fullmatch(values[0])
    if not tmpl_lit:
        return None
    template = tmpl_lit.group(1).replace("''", "'")
    parts = re.split(r"(\{[0-9]{1,9}\})", template)
    results = [parts[0]]
    for i in range(1, len(parts), 2):
        token = parts[i]
        idx = int(token[1:-1]) + 1
        alts = _expr_complete_values(values[idx], False) if idx < len(values) else None
        alts = alts or [token]
        tail = parts[i + 1]
        next_results = []
        for prefix in results:
            for alt in alts:
                next_results.append(prefix + alt + tail)
                if len(next_results) > 64:
                    return None
        results = next_results
    return [r.strip() for r in results if r.strip()] or None


def hosted_families(value, matrix=None):
    exprs = []

    def stash(m):
        exprs.append(m.group(0))
        return "\x00EXPR%d\x00" % (len(exprs) - 1)

    masked = EXPRESSION.sub(stash, value)
    labels = []
    tokens = []
    for raw in re.split(r"[,\[\]{}]", masked):
        tok = re.sub(r"^(?:labels:\s*|-\s+)", "", raw.strip())
        if re.match(r"^group\s*:", tok):
            continue
        single_quoted = len(tok) >= 2 and tok[0] == "'" and tok[-1] == "'"
        double_quoted = len(tok) >= 2 and tok[0] == '"' and tok[-1] == '"'
        if single_quoted or double_quoted:
            tok = tok[1:-1]
        else:
            tok = tok.strip("'\"")
        tokens.append((tok, single_quoted, double_quoted))
        labels.append(EXPR_TOKEN.sub("%EXPR%", tok))
    # A literal self-hosted label applies to the whole list, unlike an expression alternative.
    if any(label.lower() == "self-hosted" for label in labels):
        return []
    found = []
    for (tok, single_quoted, double_quoted), label in zip(tokens, labels):
        family = _hosted_match(label, HOSTED_DYNAMIC_LABEL)
        if family and family not in found:
            found.append(family)
        full = EXPR_TOKEN.fullmatch(tok)
        if full:
            expr = _unescape_expr(exprs[int(full.group(1))], single_quoted, double_quoted)
            for literal, selector in _runner_literals(expr, matrix):
                if selector is not None:
                    for f in _json_hosted_families(literal, selector):
                        if f not in found:
                            found.append(f)
                else:
                    f = _hosted_match(literal, HOSTED_EXPR_LABEL)
                    if f and f not in found:
                        found.append(f)
        elif EXPR_TOKEN.search(tok):
            def known_strings(expr):
                return _expr_part_known_strings(expr[3:-2], matrix) or ["%EXPR%"]

            expanded = _expand_partial_token(tok, exprs, single_quoted, double_quoted, known_strings) or []
            for candidate in expanded:
                f = _hosted_match(candidate, HOSTED_DYNAMIC_OR_EXPR_LABEL)
                if f and f not in found:
                    found.append(f)
    return found


def is_hosted_macos_runner(value):
    """True when `runs-on` unambiguously targets a GitHub-hosted `macos-*` runner (no runner
    group, no `self-hosted` or extra labels, and every possible branch is hosted `macos-*`)."""
    if not value or not value.strip():
        return False
    exprs = []

    def stash(m):
        exprs.append(m.group(0))
        return "\x00EXPR%d\x00" % (len(exprs) - 1)

    masked = EXPRESSION.sub(stash, value)
    if re.search(r"(^|[{,\s])group\s*:", masked):
        return False
    tokens = []
    for raw in re.split(r"[,\[\]{}]", masked):
        tok = re.sub(r"^(?:labels\s*:\s*|-\s+)", "", raw.strip())
        if not tok:
            continue
        single_quoted = len(tok) >= 2 and tok[0] == "'" and tok[-1] == "'"
        double_quoted = len(tok) >= 2 and tok[0] == '"' and tok[-1] == '"'
        if single_quoted or double_quoted:
            tok = tok[1:-1]
        if tok:
            tokens.append((tok, single_quoted, double_quoted))
    if len(tokens) != 1:
        return False
    tok, single_quoted, double_quoted = tokens[0]
    full = EXPR_TOKEN.fullmatch(tok)
    if full:
        expr = _unescape_expr(exprs[int(full.group(1))], single_quoted, double_quoted)
        candidates = _expr_complete_values(expr[3:-2], allow_json_list=True)
        return bool(candidates) and all(HOSTED_MACOS_DYNAMIC_OR_EXPR_LABEL.fullmatch(c) for c in candidates)
    if EXPR_TOKEN.search(tok):
        def complete_or_opaque(expr):
            return _expr_complete_values(expr[3:-2], allow_json_list=False) or ["%EXPR%"]

        expanded = _expand_partial_token(tok, exprs, single_quoted, double_quoted, complete_or_opaque)
        return bool(expanded) and all(HOSTED_MACOS_DYNAMIC_OR_EXPR_LABEL.fullmatch(c) for c in expanded)
    return bool(HOSTED_MACOS_DYNAMIC_OR_EXPR_LABEL.fullmatch(tok))


MATRIX_FLOW_TOKEN = re.compile(r"""'(?:[^']|'')*'|"(?:[^"\\]|\\.)*"|[\[\]{},]""")


def _matrix_flow_value(lines, index, value):
    parts = []
    depth = 0
    while True:
        parts.append(value)
        for match in MATRIX_FLOW_TOKEN.finditer(value):
            token = match.group()
            if token in ("[", "{"):
                depth += 1
            elif token in ("]", "}"):
                depth -= 1
        if depth <= 0 or index + 1 == len(lines):
            return " ".join(parts), index
        index += 1
        value = without_yaml_comment(lines[index]).strip()


def _matrix_flow_items(body):
    # Commas inside an object, quoted scalar or expression belong to the same entry.
    start = depth = 0
    for match in MATRIX_FLOW_TOKEN.finditer(body):
        token = match.group()
        if token in ("[", "{"):
            depth += 1
        elif token in ("]", "}"):
            depth -= 1
        elif token == "," and not depth:
            yield body[start:match.start()].strip()
            start = match.end()
    yield body[start:].strip()


def _job_runner_matrix(job):
    """Return the job's runs-on index and static matrix scalars by property path."""
    values = {}
    block_lists = {}
    parents = []
    pending = []
    runner_index = None
    flow_end = -1
    for i, _, _, code, indent in _iter_non_scalar_lines(job):
        if i <= flow_end or not code.strip():
            continue
        item = LIST_ITEM.match(code)
        while parents:
            column, key, _ = parents[-1]
            if column < indent or (column == indent and item and key is not None):
                break
            parents.pop()
        path = tuple(key for _, key, _ in parents if key is not None)
        value = code.strip()
        if item:
            value = code[item.end():].strip()
            nested = LIST_ITEM.match(value)
            if len(path) == 3 and (not value or nested):
                # A bare dash or the first dash in "- - label" starts one nested label list.
                parents.append((indent, None, i))
                if nested:
                    value = value[nested.end():].strip()
            indent = item.end()
        if not path and RUNS_ON.match(code):
            runner_index = i
        pair = re.fullmatch(r"""([\w-]+|'[^']+'|"[^"]+")\s*:(?:\s+(.*))?""", value)
        if pair:
            key, value = pair.groups()
            key = scalar(key).lower()
            if not value:
                parents.append((indent, key, i))
                continue
            path += (key,)
        if path[:1] != ("strategy",) or not value:
            continue
        if BLOCK_SCALAR_HEADER.fullmatch(value):
            value = _decode_block_scalar(job, i, len(item[1]) if item and not pair else indent, value)
        elif value.startswith(("[", "{")):
            value, flow_end = _matrix_flow_value(job, i, value)
        nested_item = bool(parents) and parents[-1][1] is None
        if item and not pair and (len(path) > 3 or nested_item):
            block_lists.setdefault((path, parents[-1][2]), []).append(value)
        else:
            pending.append((path, value, bool(item) or nested_item))

    def add_list(path, children, axis):
        # Axis entries are alternatives. A list within one entry supplies simultaneous labels.
        if axis or not any(scalar(c).lower() == "self-hosted" for c in children):
            pending.extend((path, child, True) for child in children)

    for (path, _), children in block_lists.items():
        add_list(path, children, False)
    while pending:
        path, value, is_item = pending.pop()
        if value.startswith("{") and value.endswith("}"):
            for entry in _matrix_flow_items(value[1:-1]):
                key, sep, child = entry.partition(":")
                if sep:
                    pending.append((path + (scalar(key).lower(),), child.strip(), False))
        elif value.startswith("[") and value.endswith("]"):
            add_list(path, list(_matrix_flow_items(value[1:-1])), not is_item and len(path) == 3)
        elif path[:2] == ("strategy", "matrix") and len(path) > 2 and path[2] != "exclude":
            keys = path[3:] if path[2] == "include" else path[2:]
            if keys and value and "${{" not in value:
                values.setdefault(keys, []).append(scalar(value))
    return runner_index, values


def check_workflows(root, paths, problems):
    public = is_public(root)
    for p in paths:
        if p.startswith(".github/workflows/") and p.endswith((".yml", ".yaml")):
            text = read(root, p)
            lines = text.splitlines()
            matrices = {}
            if not public and "matrix" in text.lower():
                jobs, _, _ = workflow_structure(text)
                for start, end, runner, _ in jobs:
                    if "matrix" in runner.lower():
                        index, matrix = _job_runner_matrix(lines[start:end])
                        if index is not None:
                            matrices[start + index] = matrix
            # Skip only step `run:` shell bodies and already-decoded `runs-on:` block scalars;
            # keep other scalars (such as matrix entries like `- >-\n  self-hosted`) visible.
            for i, n, _, code, _ in _iter_non_scalar_lines(lines, step_run_and_runs_on_only=True):
                value = runs_on_value(lines, i) if RUNS_ON.match(code) else ""
                if public:
                    # Any mention outside a comment or a display name: a matrix entry or decoded
                    # `runs-on:` scalar can feed a self-hosted runner too.
                    named = re.match(r"\s*(-\s*)?name:", code)
                    if (not named and re.search(r"\bself-hosted\b", code, re.I)) or \
                            re.search(r"\bself-hosted\b", value, re.I) or \
                            runs_on_not_hosted(value):
                        problems.append("%s:%d: a public repo's jobs run on GitHub-hosted runners only; a fork's "
                                        "pull request would run its code on this self-hosted runner" % (p, n))
                    continue
                disallowed = [f for f in hosted_families(value, matrices.get(i))
                              if f in PRIVATE_DISALLOWED_HOSTED_FAMILIES]
                if disallowed:
                    problems.append("%s:%d: GitHub-hosted %s runner is not allowed in private repositories. "
                                    "Use a home runner (only GitHub-hosted macos-* runners are allowed)."
                                    % (p, n, disallowed[0]))


# ── GitHub's cache (C9) ──────────────────────────────────────────────────────────────
# A home runner's disk persists, so GitHub's cache only adds a download and can restore an older
# toolchain over a newer one. A tool a job needs is on the host or in a per-runner folder.
# Ephemeral GitHub-hosted `macos-*` jobs start empty and may use GitHub's cache.

CACHE_ACTION = re.compile(r"^(actions/cache|swatinem/rust-cache)(/|@|$)", re.I)
SETUP_ACTION = re.compile(r"^[\w.-]+/setup-[\w.-]+(/[^@]*)?(@|$)", re.I)
CACHE_INPUTS = ("cache", "package-manager-cache", "enable-cache")  # setup-node/python/go/java…, setup-uv
CACHE_OFF = {"false", ""}
SETUP_GO_CACHES = re.compile(r"^actions/setup-go@(?!v[1-3]\b)", re.I)  # v4 and later cache unless told not to
ANCHOR_MAP = re.compile(r"^\s*(?:[\w.-]+|\"[^\"]+\"|'[^']+')\s*:\s*&([A-Za-z0-9_-]+)\s*$")
ANCHOR_LIST = re.compile(r"^\s*-\s+&([A-Za-z0-9_-]+)(?:\s+.*)?$")
STEPS_KEY = re.compile(r"^\s*steps\s*:\s*(.*)$")
MERGE_KEY = re.compile(r"^\s*<<\s*:\s*(.*)$")
LIST_ALIAS = re.compile(r"^\s*-\s+\*([A-Za-z0-9_-]+)\s*$")
ALIAS_REF = re.compile(r"(?<![\w])\*([A-Za-z0-9_-]+)")


def _flow_value(lines, start_idx, initial):
    value = initial
    for later in lines[start_idx + 1:]:
        if value.count("[") <= value.count("]"):
            break
        value += " " + without_yaml_comment(later).strip()
    return value


def workflow_structure(text):
    """Return (jobs, anchors, all_aliases) for a workflow file, skipping YAML block scalars.
    Each job is (start, end, runs_on, aliases) where `aliases` lists (lineno, name, is_job_merge)."""
    lines = text.splitlines()
    jobs = []
    anchors = {}
    open_anchors = []
    all_aliases = []
    in_jobs = False
    job_indent = None
    current = None
    for i, lineno, _, code, ind in _iter_non_scalar_lines(lines):
        if not code.strip():
            continue
        is_list = bool(LIST_ITEM.match(code))
        still_open = []
        for anc in open_anchors:
            ended = (ind <= anc["indent"]) if anc["is_list"] else (
                ind < anc["indent"] or (ind == anc["indent"] and not is_list))
            if ended:
                anchors[anc["name"]] = (anc["start"], lineno - 1)
            else:
                still_open.append(anc)
        open_anchors = still_open
        m_anc = ANCHOR_LIST.match(code)
        if m_anc:
            open_anchors.append({"name": m_anc.group(1), "indent": ind, "start": lineno, "is_list": True})
        else:
            m_anc = ANCHOR_MAP.match(code)
            if m_anc:
                open_anchors.append({"name": m_anc.group(1), "indent": ind, "start": lineno, "is_list": False})
        line_aliases = []
        m_steps = STEPS_KEY.match(code)
        if m_steps:
            steps_val = m_steps.group(1).strip()
            steps_idx, steps_ln = i, lineno
            if not steps_val:
                for nxt_i in range(i + 1, len(lines)):
                    nxt_code = without_yaml_comment(lines[nxt_i])
                    if not nxt_code.strip():
                        continue
                    nxt_ind = len(nxt_code) - len(nxt_code.lstrip())
                    if nxt_ind > ind:
                        steps_val = nxt_code.strip()
                        steps_idx, steps_ln = nxt_i, nxt_i + 1
                    break
            if steps_val.startswith("*"):
                for name in ALIAS_REF.findall(steps_val):
                    line_aliases.append((steps_ln, name, False))
            elif steps_val.startswith("["):
                for name in ALIAS_REF.findall(_flow_value(lines, steps_idx, steps_val)):
                    line_aliases.append((steps_ln, name, False))
        elif LIST_ALIAS.match(code):
            line_aliases.append((lineno, LIST_ALIAS.match(code).group(1), False))
        elif MERGE_KEY.match(code):
            for name in ALIAS_REF.findall(MERGE_KEY.match(code).group(1)):
                line_aliases.append((lineno, name, True))
        for al in line_aliases:
            all_aliases.append((al[0], al[1]))
        if not in_jobs:
            if ind == 0 and re.match(r"^jobs:\s*$", code):
                in_jobs = True
                job_indent = None
                current = None
        else:
            if ind == 0:
                if current is not None:
                    current["end"] = lineno - 1
                    current = None
                in_jobs = False
            else:
                if job_indent is None:
                    job_indent = ind
                if ind == job_indent:
                    if current is not None:
                        current["end"] = lineno - 1
                    current = {"start": lineno, "end": len(lines), "prop_indent": None,
                               "runs_on": "", "has_steps": False, "aliases": []}
                    jobs.append(current)
                elif current is not None and ind > job_indent:
                    if current["prop_indent"] is None:
                        current["prop_indent"] = ind
                    at_prop = ind == current["prop_indent"]
                    if at_prop and RUNS_ON.match(code):
                        current["runs_on"] = runs_on_value(lines, i)
                    elif at_prop and m_steps:
                        current["has_steps"] = True
                    for al_line, al_name, is_merge in line_aliases:
                        current["aliases"].append((al_line, al_name, is_merge and at_prop))
    for anc in open_anchors:
        anchors[anc["name"]] = (anc["start"], len(lines))
    result_jobs = []
    for j in jobs:
        active = [(ln, nm) for ln, nm, is_job_merge in j["aliases"] if not (is_job_merge and j["has_steps"])]
        result_jobs.append((j["start"], j["end"], j["runs_on"], active))
    return result_jobs, anchors, all_aliases


def scalar(value):
    value = re.sub(r"\s+#.*$", "", value or "").strip()
    return value[1:-1] if len(value) >= 2 and value[0] == value[-1] and value[0] in "'\"" else value


def yaml_items(text):
    """(line number, keys, `with:` inputs) for each block-list item: a line-based reading of block
    YAML, enough for the steps of a workflow or composite action (stdlib only, no PyYAML)."""
    lines = text.splitlines()
    non_scalar = {i for i, _, _, _, _ in _iter_non_scalar_lines(lines)}
    for start, line in enumerate(lines):
        if start not in non_scalar:
            continue
        m = LIST_ITEM.match(line)
        if not m:
            continue
        rest = re.sub(r"^&[A-Za-z0-9_-]+\s*", "", line[m.end():]).strip()
        body = [(m.end(), rest)] if rest else []
        for idx in range(start + 1, len(lines)):
            later = lines[idx]
            if not later.strip() or later.lstrip().startswith("#"):
                continue
            col = len(later) - len(later.lstrip())
            if col <= len(m.group(1)):
                break
            if idx in non_scalar:
                body.append((col, later.strip()))
        if not body:
            continue
        key_col, with_col = body[0][0], None
        keys, inputs, in_with = {}, {}, False
        for col, entry in body:
            kv = KEY_VALUE.match(entry)
            if col == key_col:
                in_with, with_col = bool(kv) and kv.group(1) == "with", None
                if kv:
                    keys[kv.group(1)] = scalar(kv.group(2))
                if in_with and keys["with"].startswith("{"):
                    inputs.update((k, scalar(v)) for k, v in re.findall(r"([\w-]+)\s*:\s*([^,}]*)", keys["with"]))
            elif in_with and kv and col == (with_col or col):
                with_col = col
                inputs[kv.group(1)] = scalar(kv.group(2))
        yield start + 1, keys, inputs


def _cache_finding(keys, inputs):
    uses = keys.get("uses", "")
    action_name = uses.split("@", 1)[0]
    if CACHE_ACTION.match(uses):
        return keys.get("name") or uses, action_name
    if SETUP_ACTION.match(uses):
        on = [k for k in CACHE_INPUTS if k in inputs and inputs[k].lower() not in CACHE_OFF]
        if on:
            return keys.get("name") or uses, "`%s: %s` on %s" % (on[0], inputs[on[0]], action_name)
        if SETUP_GO_CACHES.match(uses) and "cache" not in inputs:
            return keys.get("name") or uses, "%s caches unless it has `cache: false`" % action_name
    return None


def _reachable_anchors(seed_aliases, anchors, all_aliases):
    resolved, unresolved = set(), []
    stack = list(seed_aliases)
    seen = set()
    while stack:
        al_line, name = stack.pop()
        if name in seen:
            continue
        seen.add(name)
        if name not in anchors:
            unresolved.append((al_line, name))
            continue
        resolved.add(name)
        a_start, a_end = anchors[name]
        for nested_line, nested_name in all_aliases:
            if a_start <= nested_line <= a_end and nested_name not in seen:
                stack.append((nested_line, nested_name))
    return resolved, unresolved


def check_cache(root, paths, problems):
    if is_public(root):
        return  # a hosted runner starts empty; GitHub's cache is how a public repo's jobs keep tools
    for p in paths:
        workflow = p.startswith(".github/workflows/") and p.endswith((".yml", ".yaml"))
        action = p.startswith(".github/actions/") and os.path.basename(p) in ("action.yml", "action.yaml")
        if not (workflow or action):
            continue
        text = read(root, p)
        violations = []
        for n, keys, inputs in yaml_items(text):
            finding = _cache_finding(keys, inputs)
            if finding:
                violations.append((n, finding[0], finding[1]))
        if not workflow:
            for n, step_name, why in violations:
                problems.append("%s:%d: step '%s' uses GitHub's cache (%s); on the home runners a tool is on the "
                                "host or in a per-runner folder (C9)" % (p, n, step_name, why))
            continue
        jobs, anchors, all_aliases = workflow_structure(text)
        exempt_jobs = [(s, e, al) for s, e, r, al in jobs if is_hosted_macos_runner(r)]
        non_exempt_jobs = [(s, e, al) for s, e, r, al in jobs if not is_hosted_macos_runner(r)]
        exempt_anchors = set()
        for _, _, al in exempt_jobs:
            res, _ = _reachable_anchors(al, anchors, all_aliases)
            exempt_anchors |= res
        exempt_anchor_ranges = [anchors[name] for name in exempt_anchors]
        job_ranges = [(s, e) for s, e, _, _ in jobs]
        reported = set()

        def emit_step(n, step_name, why):
            key = ("step", n, step_name, why)
            if key not in reported:
                reported.add(key)
                problems.append("%s:%d: step '%s' uses GitHub's cache (%s); on the home runners a tool is on the "
                                "host or in a per-runner folder (C9)" % (p, n, step_name, why))

        for n, step_name, why in violations:
            in_exempt_job = any(s <= n <= e for s, e, _ in exempt_jobs)
            in_any_job = any(s <= n <= e for s, e in job_ranges)
            in_exempt_top_anchor = (not in_any_job) and any(s <= n <= e for s, e in exempt_anchor_ranges)
            if in_exempt_job or in_exempt_top_anchor:
                continue
            emit_step(n, step_name, why)

        for _, _, al in non_exempt_jobs:
            resolved, unresolved = _reachable_anchors(al, anchors, all_aliases)
            for al_line, name in unresolved:
                key = ("alias", al_line, name)
                if key not in reported:
                    reported.add(key)
                    problems.append("%s:%d: YAML alias '*%s' does not resolve to an anchor in this workflow; "
                                    "cannot verify GitHub cache rules (C9)" % (p, al_line, name))
            for name in resolved:
                a_start, a_end = anchors[name]
                for n, step_name, why in violations:
                    if a_start <= n <= a_end:
                        emit_step(n, step_name, why)


# ── docs ─────────────────────────────────────────────────────────────────────────────
# Ported from the docs sweep's scanner and calibrated against every repo on the standard after
# the first documentation sweep (2026-10-19). Each skip below stopped a false positive there.

NOT_ACTIVE = re.compile(r"^docs/(archive|design)/|(^|/)(node_modules|vendor|\.venv)/|\.jinja$|"
                        r"(^|/)(fixtures|seed|demo)/", re.I)
TEST_DIR = re.compile(r"^(?!docs/)(.*/)?(tests?|e2e)/[^/]+/")  # Markdown below a test folder is test input
TEST_SOURCE = (":(glob)**/tests/**", ":(glob)**/test/**", ":(glob)**/e2e/**", ":(glob)**/benches/**",
               ":(glob)**/*_test.*", ":(glob)**/*Tests.swift", ":(glob)**/*.test.*",
               ":(exclude)*.md")
READS_FILE = re.compile(r"include_str!|include_bytes!|read_to_string|read_dir|fs::read|read_text|open\(|"
                        r"Path\(|PathBuf|join\(|contentsOf|readFile|fixture", re.I)
LINK_TITLE = r"(?:\s+(?:\"[^\"]*\"|'[^']*'|\([^)]*\)))?"
# A bare target may hold balanced parentheses, as CommonMark allows: [x](docs/a_(b).md).
INLINE_LINK = re.compile(r"!?\[[^\]]*\]\(\s*(?:<([^>\n]+)>|((?:[^()\s]|\([^()\s]*\))+))" + LINK_TITLE + r"\s*\)")
REF_LINK = re.compile(r"^\s*\[[^\]]+\]:\s*(?:<([^>\n]+)>|(\S+))")
CODE_SPAN = re.compile(r"`([^`\n]+)`")
EXTERNAL = re.compile(r"^[a-z][a-z0-9+.-]*:", re.I)  # http:, mailto:, t3-thread:, conversation: …
DATED_ROW = re.compile(r"^\s*(?:\|\s*|[-*+]\s+)\**\s*20\d\d-\d\d-\d\d\b")  # a dated table row or list item
BLOCK_START = re.compile(r"^\s*(?:[-*+]\s|\d+[.)]\s|\||#|>)")
# A sentence that names another repo ("in the widget-server repo", "the parent repository", "the
# kit checkout's") is about that repo's paths and targets, not this one's.
OTHER_REPO = re.compile(r"(?i)(?<![\w`'-])`?([\w.-]+)`?\s+(?:repo|repository|checkout)\b")
NOT_A_REPO_NAME = {"this", "the", "a", "an", "our", "its", "each", "every", "your", "any", "one", "same", "own",
                   "new", "which", "whole", "main", "template", "local", "git", "github", "private", "public",
                   "fresh", "current", "clean", "my", "his", "her", "their"}
OTHER_REPO_WORD = re.compile(r"(?i)\b(?:parent|other|another|sibling|that)\s+(?:repo|repository|checkout)\b")


def names_other_repo(sentence, own_names):
    """True when a sentence is about another repo's paths: "in the widget-server repo", "the parent
    repository", "the kit checkout's". The repo's own name and generic words do not count."""
    if OTHER_REPO_WORD.search(sentence):
        return True
    return any(m.group(1).lower() not in NOT_A_REPO_NAME | own_names for m in OTHER_REPO.finditer(sentence))


# `make a b`, `make deploy BUMP=minor`, `PERF=0 make check`: each target is checked. A span with
# anything else after `make` (a flag, a placeholder, `-C` into another folder) is left alone.
MAKE_REF = re.compile(r"^(?:[A-Za-z_][A-Za-z0-9_]*=\S*\s+)*make((?:\s+(?:[a-z][a-z0-9_-]*|[A-Za-z_][A-Za-z0-9_]*=\S*))+)$")
ASSIGNMENT = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*=")
MAKE_TARGET = re.compile(r"^([A-Za-z][\w.-]*(?:\s+[A-Za-z][\w.-]*)*)\s*::?(?!=)")


def tracked(root):
    """The tracked paths, plus the paths reachable through a tracked symlink to a folder."""
    out = subprocess.run(["git", "-C", root, "ls-files", "--cached", "-s", "-z"],
                         capture_output=True).stdout.decode("utf-8", "replace")
    files, links = set(), {}
    for entry in out.split("\0"):
        meta, _, path = entry.partition("\t")
        if not path:
            continue
        files.add(path)
        if meta.startswith("120000 ") and os.path.islink(os.path.join(root, path)):
            target = os.readlink(os.path.join(root, path))
            resolved = os.path.normpath(os.path.join(os.path.dirname(path), target))
            if not os.path.isabs(target) and not resolved.startswith(".."):
                links[path] = resolved
    for link, target in links.items():
        prefix = target + "/"
        files |= {link + "/" + f[len(prefix):] for f in list(files) if f.startswith(prefix)}
    return files


def dirs_of(files):
    dirs = set()
    for f in files:
        parts = f.split("/")[:-1]
        for i in range(1, len(parts) + 1):
            dirs.add("/".join(parts[:i]))
    return dirs


def answers(root):
    """(the starter files `.agents/standard.yml` says the repo deleted on purpose, the repo's names:
    its folder and its project_name, in lower case)."""
    names = {os.path.basename(os.path.abspath(root)).lower()}
    if not os.path.isfile(os.path.join(root, ".agents", "standard.yml")):
        return set(), names
    removed, inside = set(), False
    for line in read(root, ".agents/standard.yml").splitlines():
        m = re.match(r"^project_name:\s*['\"]?([^'\"\s]+)", line)
        if m:
            names.add(m.group(1).lower())
        if re.match(r"^removed_starter_files:", line):
            inside = True
        elif inside and re.match(r"^\s*-\s*", line):
            removed.add(re.sub(r"^\s*-\s*", "", line).strip().strip("'\""))
        elif inside and line.strip():
            inside = False
    return removed, names


def test_inputs(root, docs):
    """Markdown a test reads as data: below a test folder, or read by test code by path or as a
    folder (`include_str!("../docs/x/v1.md")`, `.join("docs/x")`). It is not documentation."""
    data = {d for d in docs if TEST_DIR.search(os.path.dirname(d) + "/")}
    nested = [d for d in docs if "/" in d and d not in data]
    if not nested:
        return data
    folders = {os.path.dirname(d) for d in nested if d.count("/") >= 2}
    result = subprocess.run(["git", "-C", root, "grep", "-h", "-I", "-F"]
                            + [a for p in sorted(set(nested) | folders) for a in ("-e", p)]
                            + ["--"] + list(TEST_SOURCE), capture_output=True)
    text = "\n".join(l for l in result.stdout.decode("utf-8", "replace").splitlines() if READS_FILE.search(l))
    read_folders = {f for f in folders if re.search(re.escape(f) + r"/?[\"'`)]", text)}
    return data | {d for d in nested if d in text or any(d.startswith(f + "/") for f in read_folders)}


def prose_lines(text):
    """(line number, line) outside fenced and indented code blocks and HTML comments. An indented
    block starts after a blank line that follows no list item, since a list's own lines are indented."""
    fence = None
    in_comment = False
    blank, in_list, in_code = True, False, False
    for n, line in enumerate(text.split("\n"), 1):
        stripped = line.lstrip()
        if not fence and not in_comment:
            if not stripped:
                blank = True
                yield n, ""  # a blank line still ends a block for the callers
                continue
            indented = line.expandtabs(4).startswith("    ")
            if indented and (in_code or (blank and not in_list)):
                in_code, blank = True, False
                continue
            in_code = False
            if re.match(r" {0,3}(?:[-*+]|\d+[.)])\s", line):
                in_list = True
            elif not line.startswith((" ", "\t")):
                in_list = False
            # A heading ends its block, so an indented line right after one is code.
            blank = bool(re.match(r" {0,3}#{1,6}(\s|$)", line))
        if in_comment:
            if "-->" not in line:
                continue
            in_comment = False
            line = line.split("-->", 1)[1]
            stripped = line.lstrip()
        if fence:
            # a fence closes on a run of its own character at least as long, with nothing after it
            if re.match(re.escape(fence[0]) + "{%d,}\\s*$" % len(fence), stripped):
                fence = None
            continue
        m = re.match(r"(`{3,}|~{3,})", stripped)
        if m:
            fence = m.group(1)
            continue
        line = re.sub(r"<!--.*?-->", "", line)
        if "<!--" in line:
            line = line.split("<!--", 1)[0]
            in_comment = True
        yield n, line


def spans(text):
    """(line number, inline code span, the sentence around it) in prose. A sentence may wrap lines;
    a blank line, list item, table row, heading or quote starts a new one."""
    blocks, block = [], []
    for n, line in prose_lines(text):
        if not line.strip() or BLOCK_START.match(line):
            if block:
                blocks.append(block)
            block = [(n, line)] if line.strip() else []
        else:
            block.append((n, line))
    if block:
        blocks.append(block)
    for block in blocks:
        joined, starts = "", []
        for n, line in block:
            starts.append((len(joined), n))
            joined += line.strip() + " "
        bounds = [0] + [m.end() for m in re.finditer(r"[.!?]\s+(?=[A-Z`*(\[])", joined)] + [len(joined)]
        for m in CODE_SPAN.finditer(joined):
            n = max(line_no for start, line_no in starts if start <= m.start())
            lo = max(b for b in bounds if b <= m.start())
            hi = min(b for b in bounds if b >= m.end())
            yield n, m.group(1), joined[lo:hi]


def ignored_paths(root, paths):
    """The paths the repo's .gitignore excludes: runtime files and build output a doc may name."""
    if not paths:
        return set()
    asked = [q for p in paths for q in (p, p + "/")]  # a `dir/` pattern only matches a path asked as a folder
    result = subprocess.run(["git", "-C", root, "check-ignore", "--no-index", "--stdin", "-z"],
                            input="\0".join(asked).encode(), capture_output=True)
    return {p.rstrip("/") for p in result.stdout.decode("utf-8", "replace").split("\0") if p}


def check_links(doc, text, files, dirs, problems):
    from urllib.parse import unquote
    for n, line in prose_lines(text):
        bare = CODE_SPAN.sub("", line)
        targets = [m.group(1) or m.group(2) for m in INLINE_LINK.finditer(bare)]
        m = REF_LINK.match(bare)
        if m:
            targets.append(m.group(1) or m.group(2))
        for target in targets:
            if target.lower().startswith("file://"):
                problems.append("%s:%d: local file:// link (%s) breaks across checkouts; use a repo-relative path"
                                % (doc, n, target))
                continue
            if target.startswith("#") or EXTERNAL.match(target):
                continue
            path = unquote(target.split("#", 1)[0].split("?", 1)[0])
            path = path.lstrip("/") if path.startswith("/") else os.path.join(os.path.dirname(doc), path)
            path = os.path.normpath(path)
            if path in (".", "") or path.startswith(".."):
                continue
            if path == "docs/archive" or path.startswith("docs/archive/"):   # normpath drops a trailing /
                problems.append("%s:%d: active doc links into docs/archive/ (%s); active docs must not depend "
                                "on archived files" % (doc, n, target))
            elif path not in files and path not in dirs:
                problems.append("%s:%d: broken link to %s" % (doc, n, target))


def documented_paths(text, top_dirs, own_names):
    """(line number, token) for each inline code span in this repo's prose that names a repo path:
    it starts with a top-level folder the repo has, and its sentence names no other repo."""
    lines = text.split("\n")
    for n, span, sentence in spans(text):
        if DATED_ROW.match(lines[n - 1]):
            continue  # a dated log row records the path as it was then
        tok = re.sub(r"((?:::\w+)+|(?::\d+)+(?:-\d+)?)$", "", span.strip()).split("#", 1)[0]
        if "/" not in tok or re.search(r"[\s*<>{}$…]", tok) or tok.startswith(("~", "/")) or EXTERNAL.match(tok):
            continue
        while tok.startswith("./"):
            tok = tok[2:]
        if tok.split("/", 1)[0] in top_dirs and not names_other_repo(sentence, own_names):
            yield n, tok


def check_paths(root, doc, text, files, dirs, removed, own_names, problems):
    known = files | dirs
    removed = removed | dirs_of(removed)
    suffixes = {}
    for p in known:
        suffixes.setdefault(p.rsplit("/", 1)[-1], []).append(p)
    missing = []
    for n, tok in documented_paths(text, {d for d in dirs if "/" not in d}, own_names):
        clean = tok.rstrip("/")
        if doc == ".agents/rules/standard.md" and (clean == "docs/decisions.md" or clean.startswith("docs/plans")):
            continue  # the standard names where these go before a repo has its first one
        if {clean, os.path.normpath(os.path.join(os.path.dirname(doc), clean))} & known or clean in removed:
            continue
        # shorthand for one longer tracked path (`server/error.rs` for `crates/x/src/server/error.rs`)
        if len([p for p in suffixes.get(clean.rsplit("/", 1)[-1], []) if p.endswith("/" + clean)]) == 1:
            continue
        missing.append((n, tok, clean))
    ignored = ignored_paths(root, sorted({c for _, _, c in missing}))
    for n, tok, clean in missing:
        if clean not in ignored:
            problems.append("%s:%d: documented path '%s' does not exist" % (doc, n, tok))


def make_targets(root, files):
    makefiles = [f for f in ("Makefile", "project.mk") if f in files]
    makefiles += sorted(f for f in files if re.match(r"^scripts/[^/]+/[^/]+\.mk$", f))
    targets, seen = set(), set()
    while makefiles:
        mf = makefiles.pop(0)
        if mf in seen or not os.path.isfile(os.path.join(root, mf)):
            continue
        seen.add(mf)
        in_define = False
        for line in read(root, mf).splitlines():
            inc = re.match(r"^-?include\s+(.+)$", line) or re.match(r"^sinclude\s+(.+)$", line)
            if inc and not in_define:
                # a literal included file, read from the repo root as make does; `$(…)` names are skipped
                makefiles += [os.path.normpath(f) for f in inc.group(1).split()
                              if "$" not in f and os.path.normpath(f) in files]
                continue
            if line.startswith("define "):
                in_define = True
            elif line.startswith("endef"):
                in_define = False
            if in_define or line.startswith("\t"):
                continue
            m = MAKE_TARGET.match(line)
            head = line.split(":")[0]
            if m and "%" not in head and "$(" not in head:
                targets.update(m.group(1).split())
    return targets


def make_refs(span):
    """The make targets a code span runs: [] when it is not a plain `make` line."""
    m = MAKE_REF.match(span.strip())
    return [w for w in m.group(1).split() if not ASSIGNMENT.match(w)] if m else []


def check_make(doc, text, targets, own_names, problems):
    for n, span, sentence in spans(text):
        missing = [t for t in make_refs(span) if t not in targets]
        if missing and not names_other_repo(sentence, own_names):
            for t in missing:
                problems.append("%s:%d: '%s' is documented, but target '%s' is not in Makefile or project.mk"
                                % (doc, n, span.strip(), t))


def check_docs(root, paths, problems):
    tracked_files = tracked(root)
    # The docs checked are tracked ones; what they name may also be a new file not yet staged (a
    # starter `copier update` just added), but never an ignored one.
    files = tracked_files | set(paths)
    dirs = dirs_of(files)
    docs = sorted(p for p in tracked_files if p.endswith(".md") and not NOT_ACTIVE.search(p)
                  and os.path.isfile(os.path.join(root, p)))
    data = test_inputs(root, docs)
    removed, own_names = answers(root)
    targets = make_targets(root, files)
    for doc in docs:
        if doc in data:
            continue
        text = read(root, doc)
        check_links(doc, text, files, dirs, problems)
        if doc in ("README.md", "AGENTS.md") or re.match(r"^\.agents/rules/[^/]+\.md$", doc):
            check_paths(root, doc, text, files, dirs, removed, own_names, problems)
        if doc in ("README.md", "AGENTS.md"):
            check_make(doc, text, targets, own_names, problems)


# ── standard version ─────────────────────────────────────────────────────────────────
# A repo upgrades to a new standard at its next touch, in its own pull request before other
# changes (L12), never by a sweep. The skills plugin's session-start hook tells the agent; this
# fails the lint, so the `ci` check, until the repo has upgraded.

SEMVER = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")
UPGRADE = "uvx copier update --trust --conflict inline --answers-file .agents/standard.yml"
LOOKUP_SECONDS = 10
REMOTE_SOURCE = re.compile(r"^(gh:|gl:|https?://|ssh://|git@)")  # a source outside this machine
LOOKUP_TRIES = 2
RETRY_SECONDS = 3
# In CI the lookup uses the runner user's own GitHub login, which reads the private template (T-208).
CI_CREDENTIAL = ("the lookup uses the runner user's own GitHub login; check it with `gh auth status` "
                 "as that user")


def version(tag):
    m = SEMVER.match(tag or "")
    return tuple(int(x) for x in m.groups()) if m else None


def source_url(src, root="."):
    """The URL `git ls-remote` reads: `gh:owner/repo` on GitHub, a relative local path from the repo."""
    if src.startswith("gh:"):
        return "https://github.com/" + src[3:] + ".git"
    if ":" not in src.split("/", 1)[0] and not os.path.isabs(src):
        return os.path.abspath(os.path.join(root, src))
    return src


# Variables that would point git back at the checkout from the temp folder.
REPO_VARIABLES = ("GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY")


def latest_tag(url):
    """(the highest vX.Y.Z tag at `url` or None, why the lookup failed or None, and whether git
    itself refused the lookup: only that can be the runner's credentials)."""
    env = {k: v for k, v in os.environ.items() if k not in REPO_VARIABLES}
    env["GIT_TERMINAL_PROMPT"] = "0"
    why = None
    tries = LOOKUP_TRIES if os.environ.get("CI") else 1  # locally a failed lookup only warns
    for attempt in range(tries):
        if attempt:
            time.sleep(RETRY_SECONDS)  # one retry rides out a network blip
        try:
            # Outside the checkout: CI's checkout sets a token header for this repo alone, which
            # another private repo refuses; the machine's own git credentials apply instead.
            # errors="replace": a stray non-UTF-8 byte from git must not crash the whole lint.
            result = subprocess.run(["git", "ls-remote", "--tags", "--refs", url], capture_output=True, text=True,
                                    errors="replace", timeout=LOOKUP_SECONDS, cwd=tempfile.gettempdir(),
                                    stdin=subprocess.DEVNULL, env=env)
        except subprocess.TimeoutExpired:
            why, refused = "`git ls-remote %s` timed out after %d s" % (url, LOOKUP_SECONDS), False
            continue
        except OSError as e:
            return None, "`git ls-remote %s` failed: %s" % (url, e), False
        refused = result.returncode != 0
        if refused:
            lines = result.stderr.strip().splitlines()
            fatal = [l for l in lines if l.startswith("fatal:")]
            why = "`git ls-remote %s` failed: %s" % (
                url, (fatal or lines or ["exit %d" % result.returncode])[0 if fatal else -1])
            continue
        break
    else:
        return None, why + (" (%d tries)" % tries if tries > 1 else ""), refused
    tags = [t for t in (l.rsplit("refs/tags/", 1)[-1] for l in result.stdout.splitlines()) if version(t)]
    if not tags:
        return None, "%s has no vX.Y.Z tag" % url, False
    return max(tags, key=version), None, False


def check_standard_version(root, paths, problems):
    if ".agents/standard.yml" not in paths:
        return
    found = {}
    for line in read(root, ".agents/standard.yml").splitlines():
        m = re.match(r"^(_commit|_src_path):\s*(.*?)\s*$", line)
        if m:
            found[m.group(1)] = m.group(2).strip("'\"")
    recorded = found.get("_commit", "")
    if "REPO_STANDARD_LATEST" in os.environ:
        # Tests and offline runs; the eval worlds set it to the commit they rendered from.
        latest, why, refused = os.environ["REPO_STANDARD_LATEST"], None, False
        if latest == recorded:
            return
        if not version(latest):
            problems.append(".agents/standard.yml: REPO_STANDARD_LATEST is %r, not a vX.Y.Z tag" % latest)
            return
    elif not found.get("_src_path"):
        latest, why, refused = None, "it records no _src_path", False
    else:
        latest, why, refused = latest_tag(source_url(found["_src_path"], root))
    if why:
        if is_public(root) and why.startswith("`git ls-remote") and version(recorded) and \
                REMOTE_SOURCE.match(found["_src_path"]):
            # repo-standard is private: a contributor's clone and the hosted runner cannot read it.
            # Only a released tag from a remote source passes so; a local path or an untagged
            # commit is still a finding in CI.
            print("standard lint: the standard version was not checked (%s); this public repo's template "
                  "is private, so only a clone that can read it checks the version" % why, file=sys.stderr)
            return
        if os.environ.get("CI"):
            hint = "; " + CI_CREDENTIAL if refused else ""
            problems.append(".agents/standard.yml: the standard version was not checked (%s); in CI this check "
                            "never passes unchecked%s" % (why, hint))
        else:
            print("standard lint: the standard version was not checked (%s); CI checks it" % why, file=sys.stderr)
        return
    if version(recorded) and version(recorded) == version(latest):
        return
    if version(recorded) and version(recorded) > version(latest):
        problems.append(".agents/standard.yml: records %s, which is ahead of the latest repo-standard tag %s; it "
                        "records a released tag, never one by hand" % (recorded, latest))
        return
    what = "records %s" % recorded if version(recorded) else \
        "records the untagged template commit %s" % (recorded or "(none)")
    problems.append(".agents/standard.yml: %s, and the latest repo-standard is %s. The standard is upgraded "
                    "before other changes (L12): in its own pull request, run `%s`" % (what, latest, UPGRADE))


# ── changed-line code comments (P16 / R39) ───────────────────────────────────────────
# On added/modified lines, lint suppressions require an inline reason on the same line, and
# TODO/HACK comments require a tracker ID. Pre-existing lines on the base branch never block.

COMMENT_SKIP_FOLDERS = {"node_modules", "vendor", "vendored", "third_party", "third-party", "Pods",
                        "Carthage", "DerivedData", ".build", "generated", "__generated__", ".venv", "venv"}
COMMENT_SKIP_ROOT_FOLDERS = {"build", "dist"}
COMMENT_SKIP_PREFIXES = ("docs/archive/", "scripts/design/")
COMMENT_LOCK_NAMES = {"Cargo.lock", "Gemfile.lock", "Package.resolved", "Podfile.lock", "bun.lock",
                      "bun.lockb", "composer.lock", "flake.lock", "go.sum", "npm-shrinkwrap.json",
                      "package-lock.json", "pnpm-lock.yaml", "poetry.lock", "uv.lock", "yarn.lock"}
COMMENT_GENERATED_NAME = re.compile(r"\.(min\.(js|css)|map|pbxproj)$|\.generated\.|\.g\.dart$|\.pb\.go$|_pb2\.py$")
COMMENT_GENERATED_MARK = re.compile(rb"@generated|Code generated .* DO NOT EDIT")

# (styles, single_quote, triple_quotes, backtick_mode, char_quote, shell_hash,
#  nested_block, rust_raw, js_regex, html_mode)
# backtick_mode: None, "line" (shell), "multiline" (JS/TS template), or "raw" (Go raw string)
# html_mode: None, "html" (tag-only attribute quotes), or "sfc" (HTML template + <script>/<style>)
_PY_PROFILE = (frozenset({"hash"}), True, ('"""', "'''"), None, False, False, False, False, False, None)
_SHELL_PROFILE = (frozenset({"hash"}), True, (), "line", False, True, False, False, False, None)
_HASH_PROFILE = (frozenset({"hash"}), True, (), None, False, False, False, False, False, None)
_JS_PROFILE = (frozenset({"slash", "block"}), True, (), "multiline", False, False, False, False, True, None)
_SWIFT_PROFILE = (frozenset({"slash", "block"}), False, ('"""',), None, False, False, True, False, False, None)
_RUST_PROFILE = (frozenset({"slash", "block"}), False, (), None, True, False, True, True, False, None)
_C_PROFILE = (frozenset({"slash", "block"}), False, (), None, True, False, False, False, False, None)
_GO_PROFILE = (frozenset({"slash", "block"}), False, (), "raw", True, False, False, False, False, None)
_PHP_PROFILE = (frozenset({"slash", "block", "hash"}), True, (), None, False, False, False, False, False, None)
_CSS_PROFILE = (frozenset({"block"}), True, (), None, False, False, False, False, False, None)
_SCSS_PROFILE = (frozenset({"slash", "block"}), True, (), None, False, False, False, False, False, None)
_DASH_PROFILE = (frozenset({"dash"}), True, (), None, False, False, False, False, False, None)
_HTML_PROFILE = (frozenset({"html"}), True, (), None, False, False, False, False, False, "html")
_SFC_PROFILE = (frozenset({"html", "slash", "block"}), True, (), "multiline", False, False, False, False, True, "sfc")

JS_REGEX_KEYWORDS = frozenset({
    "return", "typeof", "void", "delete", "throw", "new", "in", "instanceof",
    "case", "of", "yield", "await", "else", "do",
})
SHELL_HEREDOC = re.compile(
    r"<<(-?)[ \t]*(?:'([^'\r\n]+)'|\"([^\"\r\n]+)\"|\\([A-Za-z0-9_.-]+)|([A-Za-z_][A-Za-z0-9_.-]*))"
)
RUST_RAW_START = re.compile(r'(?:br|cr|r)(#*)"')

COMMENT_PROFILES_BY_EXT = {
    ".py": _PY_PROFILE, ".pyi": _PY_PROFILE,
    ".sh": _SHELL_PROFILE, ".bash": _SHELL_PROFILE, ".zsh": _SHELL_PROFILE,
    ".fish": _SHELL_PROFILE, ".awk": _SHELL_PROFILE, ".mk": _SHELL_PROFILE, ".cmake": _SHELL_PROFILE,
    ".yml": _HASH_PROFILE, ".yaml": _HASH_PROFILE, ".toml": _HASH_PROFILE,
    ".rb": _HASH_PROFILE, ".pl": _HASH_PROFILE, ".pm": _HASH_PROFILE, ".r": _HASH_PROFILE,
    ".tf": _HASH_PROFILE, ".hcl": _HASH_PROFILE, ".ini": _HASH_PROFILE,
    ".cfg": _HASH_PROFILE, ".conf": _HASH_PROFILE, ".nix": _HASH_PROFILE, ".ps1": _HASH_PROFILE,
    ".js": _JS_PROFILE, ".jsx": _JS_PROFILE, ".mjs": _JS_PROFILE, ".cjs": _JS_PROFILE,
    ".ts": _JS_PROFILE, ".tsx": _JS_PROFILE, ".mts": _JS_PROFILE, ".cts": _JS_PROFILE,
    ".jsonc": _JS_PROFILE, ".json5": _JS_PROFILE,
    ".swift": _SWIFT_PROFILE,
    ".c": _C_PROFILE, ".h": _C_PROFILE, ".cc": _C_PROFILE, ".cpp": _C_PROFILE, ".cxx": _C_PROFILE,
    ".hh": _C_PROFILE, ".hpp": _C_PROFILE, ".hxx": _C_PROFILE, ".m": _C_PROFILE, ".mm": _C_PROFILE,
    ".rs": _RUST_PROFILE, ".java": _C_PROFILE, ".kt": _C_PROFILE, ".kts": _C_PROFILE,
    ".cs": _C_PROFILE, ".dart": _C_PROFILE, ".zig": _C_PROFILE, ".scala": _C_PROFILE,
    ".groovy": _C_PROFILE, ".gradle": _C_PROFILE, ".proto": _C_PROFILE,
    ".go": _GO_PROFILE,
    ".php": _PHP_PROFILE,
    ".css": _CSS_PROFILE,
    ".scss": _SCSS_PROFILE, ".sass": _SCSS_PROFILE, ".less": _SCSS_PROFILE,
    ".sql": _DASH_PROFILE, ".lua": _DASH_PROFILE, ".hs": _DASH_PROFILE,
    ".html": _HTML_PROFILE, ".htm": _HTML_PROFILE,
    ".vue": _SFC_PROFILE, ".svelte": _SFC_PROFILE,
}
COMMENT_PROFILES_BY_NAME = {
    "Makefile": _SHELL_PROFILE, "GNUmakefile": _SHELL_PROFILE, "Dockerfile": _SHELL_PROFILE,
    "Containerfile": _SHELL_PROFILE, "Justfile": _SHELL_PROFILE, "Brewfile": _SHELL_PROFILE,
    "Gemfile": _HASH_PROFILE, "Podfile": _HASH_PROFILE, "Fastfile": _HASH_PROFILE, "Rakefile": _HASH_PROFILE,
}

# Python/Ruff/Flake8/Mypy/Pylint directives inside `#` comments.
NOQA_DIR = re.compile(
    r"#\s*(?:(?:ruff|flake8)\s*:\s*)?noqa\b(?:\s*:\s*(?:[A-Z]{1,6}[0-9]{1,5}|ALL)(?:[\s,]+(?:[A-Z]{1,6}[0-9]{1,5}|ALL))*)?",
    re.I,
)
TYPE_IGNORE_DIR = re.compile(r"#\s*type\s*:\s*ignore\b(?:\s*\[[^\]]*\])?", re.I)
PYLINT_DIR = re.compile(
    r"#\s*pylint\s*:\s*disable(?:-next|-line)?\b(?:\s*[:=]\s*[A-Za-z0-9_][\w-]*(?:\s*,\s*[A-Za-z0-9_][\w-]*)*)?",
    re.I,
)
HASH_DIRECTIVES = [
    ("# noqa", NOQA_DIR),
    ("# type: ignore", TYPE_IGNORE_DIR),
    ("# pylint: disable", PYLINT_DIR),
]
ANY_HASH_DIRECTIVE_START = re.compile(
    r"^\s*(?:" + "|".join(p.pattern for _, p in HASH_DIRECTIVES) + r")",
    re.I,
)

# SwiftLint and ESLint directives at the start of `//`, `/* ... */` or `<!-- ... -->` comments.
SWIFTLINT_DIR = re.compile(
    r"^\s*swiftlint\s*:\s*disable(?::(?:next|this|previous))?(?:\s+[a-z][a-z0-9_]*)*",
    re.I,
)
ESLINT_RULE = r"(?:@[\w.-]+/)?(?:[A-Za-z0-9_][\w.-]*/)*[A-Za-z0-9_][\w.-]*"
ESLINT_DIR = re.compile(
    r"^\s*eslint-disable(?:-next-line|-line)?(?:\s+" + ESLINT_RULE + r"(?:\s*,\s*" + ESLINT_RULE + r")*)?",
    re.I,
)
SEPARATED_REASON = re.compile(r"^\s*(?:--|—|–|;|//|\(|\s-\s|-\s+)(.*)$")

# TODO / HACK markers inside comment text.
TODO_HACK_START = re.compile(r"^\s*(TODO|HACK)\b")
TODO_HACK_MARK = re.compile(r"\b(TODO|HACK)\s*[:(]")
TRACKER_ID = re.compile(r"(?<![A-Z0-9-])([A-Z]{2,6})-\d+\b")
PUBLIC_ISSUE_ID = re.compile(r"(?<![A-Za-z0-9_])#\d+\b")
NON_TRACKER_PREFIXES = frozenset({
    "UTF", "ISO", "SHA", "RFC", "IEEE", "HTTP", "TLS", "SSL", "AES", "RSA", "CVE", "CWE",
})


def _unquote_git_path(path):
    path = path[:-1] if path.endswith("\t") else path
    if not path.startswith('"'):
        return path
    names = {"a": 7, "b": 8, "t": 9, "n": 10, "v": 11, "f": 12, "r": 13, '"': 34, "\\": 92}
    raw = path[1:-1].encode("utf-8", "surrogateescape")
    out = bytearray()
    i = 0
    while i < len(raw):
        if raw[i] != 92:
            out.append(raw[i])
            i += 1
        elif chr(raw[i + 1]) in names:
            out.append(names[chr(raw[i + 1])])
            i += 2
        else:
            out.append(int(raw[i + 1:i + 4], 8))
            i += 4
    return out.decode("utf-8", "surrogateescape")


def _changed_targets(root, paths, problems):
    """Return {path: set of changed 1-based line numbers, or None for whole file}."""
    ci_base = os.environ.get("GITHUB_BASE_REF")
    ref = ("origin/" + ci_base) if ci_base else None
    if ref is None:
        has_origin = subprocess.run(["git", "-C", root, "rev-parse", "-q", "--verify", "origin/main^{commit}"],
                                    capture_output=True).returncode == 0
        if not has_origin:
            return {p: None for p in paths}
        ref = "origin/main"
    if subprocess.run(["git", "-C", root, "rev-parse", "-q", "--verify", ref + "^{commit}"],
                      capture_output=True).returncode != 0:
        problems.append("changed-line check: cannot find %s to compare against (in CI, check out with fetch-depth: 0)"
                        % ref)
        return {}
    mb = subprocess.run(["git", "-C", root, "merge-base", ref, "HEAD"], capture_output=True)
    if mb.returncode != 0:
        problems.append("changed-line check: no merge base between %s and HEAD (in CI, check out with fetch-depth: 0)"
                        % ref)
        return {}
    base = mb.stdout.decode().strip()
    diff = subprocess.run(
        ["git", "-C", root, "-c", "core.quotePath=false", "diff", "--text", "--unified=0",
         "--inter-hunk-context=0", "--no-color", "--no-ext-diff", "--no-textconv",
         "--find-renames", "--diff-filter=d", "--ignore-submodules=all",
         "--src-prefix=a/", "--dst-prefix=b/", base, "--"],
        capture_output=True,
    )
    if diff.returncode != 0:
        problems.append("changed-line check: `git diff` failed: %s"
                        % diff.stderr.decode("utf-8", "replace").strip())
        return {}
    changed = {}
    path = None
    body = 0
    for line in diff.stdout.decode("utf-8", "surrogateescape").split("\n"):
        if body:
            if not line.startswith("\\"):
                body -= 1
            continue
        if line.startswith("+++ "):
            name = _unquote_git_path(line[4:])
            path = name[2:] if name.startswith("b/") else None
            continue
        m = re.match(r"^@@ -\d+(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", line)
        if m and path:
            removed = int(m.group(1)) if m.group(1) is not None else 1
            added = int(m.group(3)) if m.group(3) is not None else 1
            changed.setdefault(path, set()).update(range(int(m.group(2)), int(m.group(2)) + added))
            body = removed + added
    untracked = subprocess.run(["git", "-C", root, "ls-files", "--others", "--exclude-standard", "-z"],
                               capture_output=True)
    if untracked.returncode == 0:
        for p in untracked.stdout.decode("utf-8", "surrogateescape").split("\0"):
            if p:
                changed[p] = None
    return {p: lines for p, lines in changed.items() if lines is None or lines}


def _comment_skipped_by_name(path, own):
    parts = path.split("/")
    name = parts[-1]
    return (path in own
            or path.startswith(COMMENT_SKIP_PREFIXES)
            or name in COMMENT_LOCK_NAMES or name.endswith((".lock", "-lock.json", "-lock.yaml"))
            or (parts[0] in COMMENT_SKIP_ROOT_FOLDERS and len(parts) > 1)
            or any(p in COMMENT_SKIP_FOLDERS for p in parts[:-1])
            or COMMENT_GENERATED_NAME.search(name) is not None)


def _comment_attribute_skips(root, paths):
    if not paths:
        return set()
    result = subprocess.run(
        ["git", "-C", root, "check-attr", "-z", "--stdin", "linguist-generated", "linguist-vendored"],
        input="\0".join(paths).encode("utf-8", "surrogateescape") + b"\0",
        capture_output=True,
    )
    if result.returncode != 0:
        return set()
    fields = result.stdout.decode("utf-8", "surrogateescape").split("\0")
    return {fields[i] for i in range(0, len(fields) - 2, 3) if fields[i + 2] in ("set", "true")}


def _comment_profile(path, first_line):
    name = os.path.basename(path)
    if path.startswith(".githooks/"):
        return _SHELL_PROFILE
    if name in COMMENT_PROFILES_BY_NAME:
        return COMMENT_PROFILES_BY_NAME[name]
    ext = os.path.splitext(name)[1].lower()
    if ext in COMMENT_PROFILES_BY_EXT:
        return COMMENT_PROFILES_BY_EXT[ext]
    if not ext and first_line.startswith("#!"):
        if re.search(r"\b(node|deno|bun)\b", first_line):
            return _JS_PROFILE
        if re.search(r"\bpython[0-9.]*\b", first_line):
            return _PY_PROFILE
        if re.search(r"\b(ba|z)?sh\b|\b(ruby|perl|awk)\b", first_line):
            return _SHELL_PROFILE
    return None


def _extract_comments(lines, profile):
    """Yield (1-based lineno, list of (kind, raw_text)) for each line containing code comments."""
    (styles, single_quote, triple_quotes, backtick_mode, char_quote, shell_hash,
     nested_block, rust_raw, js_regex, html_mode) = profile
    has_hash = "hash" in styles
    has_slash = "slash" in styles
    has_block = "block" in styles
    has_dash = "dash" in styles
    has_html = "html" in styles
    in_triple = None
    in_backtick = False
    in_rust_raw = None
    block_depth = 0
    in_html_comment = False
    in_tag = False
    in_attr_quote = None
    sfc_section = None  # None (HTML template), "script", or "style"
    pending_sfc_section = None
    sfc_self_closing = False
    pending_heredocs = []  # [(delim, strip_tabs)]
    arith_depth = 0
    arith_paren = 0
    can_start_regex = True
    paren_stack = []
    brace_stack = []
    brace_is_expr = False
    after_dot = False
    last_ident = ""

    for lineno, line in enumerate(lines, 1):
        if pending_heredocs:
            delim, strip_tabs = pending_heredocs[0]
            candidate = line.lstrip("\t") if strip_tabs else line
            if candidate == delim:
                pending_heredocs.pop(0)
            continue

        comments = []
        i, n = 0, len(line)
        in_str = None
        while i < n:
            if in_triple is not None:
                if line.startswith(in_triple, i):
                    in_triple = None
                    i += 3
                    can_start_regex = False
                    last_ident = ""
                elif line[i] == "\\":
                    i += 2
                else:
                    i += 1
                continue
            if in_rust_raw is not None:
                end = line.find(in_rust_raw, i)
                if end == -1:
                    break
                i = end + len(in_rust_raw)
                in_rust_raw = None
                continue
            if in_backtick:
                if line[i] == "\\" and backtick_mode != "raw":
                    i += 2
                elif line[i] == "`":
                    in_backtick = False
                    i += 1
                    can_start_regex = False
                    last_ident = ""
                else:
                    i += 1
                continue
            if block_depth > 0:
                if nested_block:
                    start = i
                    while i < n:
                        if line.startswith("/*", i):
                            block_depth += 1
                            i += 2
                        elif line.startswith("*/", i):
                            block_depth -= 1
                            if block_depth == 0:
                                comments.append(("block", line[start:i]))
                                i += 2
                                break
                            i += 2
                        else:
                            i += 1
                    else:
                        comments.append(("block", line[start:n]))
                else:
                    end = line.find("*/", i)
                    if end == -1:
                        comments.append(("block", line[i:]))
                        i = n
                    else:
                        comments.append(("block", line[i:end]))
                        block_depth = 0
                        i = end + 2
                continue
            if in_html_comment:
                end = line.find("-->", i)
                if end == -1:
                    comments.append(("html", line[i:]))
                    i = n
                else:
                    comments.append(("html", line[i:end]))
                    in_html_comment = False
                    i = end + 3
                continue
            if html_mode is not None and sfc_section is None:
                if in_attr_quote is not None:
                    if line[i] == in_attr_quote:
                        in_attr_quote = None
                    i += 1
                    continue
                if not in_tag and line.startswith("<!--", i):
                    end = line.find("-->", i + 4)
                    if end == -1:
                        comments.append(("html", line[i + 4:]))
                        in_html_comment = True
                        break
                    comments.append(("html", line[i + 4:end]))
                    i = end + 3
                    continue
                if not in_tag and line[i] == "<" and i + 1 < n and (line[i + 1].isalpha() or line[i + 1] in "/!?"):
                    if html_mode == "sfc":
                        m_open = re.match(r"<(script|style)(?=[\s>/]|$)", line[i:], re.I)
                        if m_open:
                            pending_sfc_section = m_open.group(1).lower()
                            sfc_self_closing = False
                            in_tag = True
                            i += m_open.end()
                            continue
                    in_tag = True
                    sfc_self_closing = False
                    i += 1
                    continue
                if in_tag:
                    if line[i] in ('"', "'"):
                        in_attr_quote = line[i]
                        sfc_self_closing = False
                    elif line[i] == "/":
                        sfc_self_closing = True
                    elif line[i] == ">":
                        in_tag = False
                        if pending_sfc_section is not None:
                            if not sfc_self_closing:
                                sfc_section = pending_sfc_section
                                can_start_regex = True
                                paren_stack.clear()
                                brace_stack.clear()
                                brace_is_expr = False
                                after_dot = False
                                last_ident = ""
                            pending_sfc_section = None
                        sfc_self_closing = False
                    elif not line[i].isspace():
                        sfc_self_closing = False
                    i += 1
                    continue
                i += 1
                continue
            if html_mode == "sfc" and sfc_section is not None and in_str is None:
                m_close = re.match(r"</%s\s*>" % sfc_section, line[i:], re.I)
                if m_close:
                    sfc_section = None
                    i += m_close.end()
                    continue
            if in_str is not None:
                if line[i] == "\\":
                    i += 2
                elif line[i] == in_str:
                    in_str = None
                    i += 1
                    can_start_regex = False
                    last_ident = ""
                else:
                    i += 1
                continue
            # Check triple quotes before single/double quotes.
            matched_triple = None
            for tq in triple_quotes:
                if line.startswith(tq, i):
                    matched_triple = tq
                    break
            if matched_triple is not None:
                in_triple = matched_triple
                i += 3
                continue
            ch = line[i]
            if rust_raw and ch in ("r", "b", "c") and (i == 0 or not (line[i - 1].isalnum() or line[i - 1] == "_")):
                m_raw = RUST_RAW_START.match(line, i)
                if m_raw:
                    in_rust_raw = '"' + m_raw.group(1)
                    i = m_raw.end()
                    continue
            if ch == "`" and backtick_mode in ("multiline", "raw"):
                if html_mode != "sfc" or sfc_section == "script":
                    in_backtick = True
                    i += 1
                    continue
            if ch == '"' or (single_quote and ch == "'") or (backtick_mode == "line" and ch == "`"):
                in_str = ch
                i += 1
                continue
            if char_quote and ch == "'":
                # Only skip short char literals ('x', '\n', '\''), not Rust lifetimes like 'a.
                m_char = re.match(r"'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^'\\])'", line[i:])
                if m_char:
                    i += m_char.end()
                    continue
            if shell_hash:
                if arith_depth == 0 and line.startswith("((", i):
                    arith_depth = 1
                    arith_paren = 0
                    i += 2
                    continue
                if arith_depth > 0:
                    if arith_paren == 0 and line.startswith("))", i):
                        arith_depth = 0
                        i += 2
                        continue
                    if ch == "(":
                        arith_paren += 1
                        i += 1
                        continue
                    if ch == ")" and arith_paren > 0:
                        arith_paren -= 1
                        i += 1
                        continue
                if line.startswith("<<<", i):
                    i += 3
                    continue
                if arith_depth == 0 and line.startswith("<<", i):
                    m_hd = SHELL_HEREDOC.match(line, i)
                    if m_hd:
                        delim = next(g for g in m_hd.groups()[1:] if g is not None)
                        pending_heredocs.append((delim, m_hd.group(1) == "-"))
                        i = m_hd.end()
                        continue
            if has_hash and ch == "#":
                if not shell_hash or i == 0 or line[i - 1] in " \t;|&()":
                    comments.append(("hash", line[i:]))
                    break
            if has_slash and line.startswith("//", i):
                comments.append(("slash", line[i:]))
                break
            if has_dash and line.startswith("--", i):
                comments.append(("dash", line[i:]))
                break
            if has_block and line.startswith("/*", i):
                block_depth = 1
                i += 2
                continue
            if has_html and html_mode is None and line.startswith("<!--", i):
                end = line.find("-->", i + 4)
                if end == -1:
                    comments.append(("html", line[i + 4:]))
                    in_html_comment = True
                    break
                comments.append(("html", line[i + 4:end]))
                i = end + 3
                continue
            if js_regex and (html_mode != "sfc" or sfc_section == "script"):
                if ch == "/":
                    if can_start_regex:
                        j = i + 1
                        in_class = False
                        closed = False
                        while j < n:
                            if line[j] == "\\":
                                j += 2
                                continue
                            if line[j] == "[":
                                in_class = True
                            elif line[j] == "]":
                                in_class = False
                            elif line[j] == "/" and not in_class:
                                closed = True
                                j += 1
                                break
                            j += 1
                        if closed:
                            while j < n and line[j].isalpha():
                                j += 1
                            i = j
                            can_start_regex = False
                            brace_is_expr = False
                            after_dot = False
                            last_ident = ""
                            continue
                    can_start_regex = True
                    brace_is_expr = True
                    after_dot = False
                    last_ident = ""
                    i += 1
                    continue
                if ch.isalpha() or ch in "_$":
                    j = i + 1
                    while j < n and (line[j].isalnum() or line[j] in "_$"):
                        j += 1
                    word = line[i:j]
                    if after_dot:
                        can_start_regex = False
                        brace_is_expr = False
                        last_ident = ""
                        after_dot = False
                    else:
                        can_start_regex = word in JS_REGEX_KEYWORDS
                        brace_is_expr = word in JS_REGEX_KEYWORDS and word not in ("else", "do")
                        last_ident = word
                    i = j
                    continue
                if ch.isdigit():
                    j = i + 1
                    while j < n and (line[j].isalnum() or line[j] in "._"):
                        j += 1
                    can_start_regex = False
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                    i = j
                    continue
                if ch == ".":
                    can_start_regex = False
                    brace_is_expr = False
                    after_dot = True
                    last_ident = ""
                elif ch == "(":
                    paren_stack.append(last_ident in ("if", "while", "for", "with"))
                    can_start_regex = True
                    brace_is_expr = True
                    after_dot = False
                    last_ident = ""
                elif ch == ")":
                    can_start_regex = paren_stack.pop() if paren_stack else False
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                elif ch == "{":
                    brace_stack.append(not brace_is_expr)
                    can_start_regex = True
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                elif ch == "}":
                    can_start_regex = brace_stack.pop() if brace_stack else True
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                elif ch == "]":
                    can_start_regex = False
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                elif line.startswith("=>", i):
                    can_start_regex = True
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                    i += 2
                    continue
                elif line.startswith("++", i) or line.startswith("--", i):
                    can_start_regex = False
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                    i += 2
                    continue
                elif ch == ";":
                    can_start_regex = True
                    brace_is_expr = False
                    after_dot = False
                    last_ident = ""
                elif ch in "[,:?!=+*%&|^~<>-":
                    can_start_regex = True
                    brace_is_expr = True
                    after_dot = False
                    last_ident = ""
                elif not ch.isspace():
                    after_dot = False
                    last_ident = ""
            i += 1
        if comments:
            yield lineno, comments


def _has_reason_text(text):
    cleaned = re.sub(r"^[\s#\-–—:;()/*]+", "", text or "")
    return re.search(r"[A-Za-z]{2,}", cleaned) is not None


def _has_separated_reason(tail):
    m = SEPARATED_REASON.match(tail or "")
    return bool(m and _has_reason_text(m.group(1)))


def _has_tracker_id(text, public):
    if public and PUBLIC_ISSUE_ID.search(text):
        return True
    for m in TRACKER_ID.finditer(text):
        if m.group(1) not in NON_TRACKER_PREFIXES:
            return True
    return False


def _comment_line_findings(comments, public):
    """Return finding messages for a single line's extracted (kind, text) comment chunks."""
    out = []
    seen = set()

    def add(msg):
        if msg not in seen:
            seen.add(msg)
            out.append(msg)

    for idx, (kind, text) in enumerate(comments):
        trailing = [t for _, t in comments[idx + 1:]]
        if kind == "hash":
            for label, pattern in HASH_DIRECTIVES:
                for m in pattern.finditer(text):
                    tail = text[m.end():]
                    while True:
                        nxt = ANY_HASH_DIRECTIVE_START.match(tail)
                        if not nxt:
                            break
                        tail = tail[nxt.end():]
                    if not _has_reason_text(tail):
                        add("lint suppression (%s) needs an inline reason on the same line (e.g., -- <reason>)"
                            % label)
            body = text.lstrip("#")
        elif kind in ("slash", "block", "html"):
            body = text[2:] if kind == "slash" else text
            for label, pattern in (("swiftlint:disable", SWIFTLINT_DIR), ("eslint-disable", ESLINT_DIR)):
                if label == "swiftlint:disable" and kind == "html":
                    continue
                m = pattern.match(body)
                if m:
                    tail = body[m.end():]
                    if not (_has_separated_reason(tail) or any(_has_reason_text(t) for t in trailing)):
                        add("lint suppression (%s) needs an inline reason on the same line (e.g., -- <reason>)"
                            % label)
        else:
            body = text[2:] if kind == "dash" else text

        # Strip leading block-comment decorative `*` before checking TODO/HACK markers.
        marker_body = re.sub(r"^\s*\*+\s*", "", body) if kind == "block" else body
        m_todo = TODO_HACK_START.match(marker_body) or TODO_HACK_MARK.search(marker_body)
        if m_todo and not _has_tracker_id(marker_body, public):
            tag = m_todo.group(1)
            if public:
                add("%s comment has no issue ID; add one (e.g., %s(#123)) or fix it in this task" % (tag, tag))
            else:
                add("%s comment has no tracker ID; add one (e.g., %s(XX-123)) or fix it in this task" % (tag, tag))
    return out


def check_comments(root, paths, problems):
    targets = _changed_targets(root, paths, problems)
    if not targets:
        return
    own = set()
    here = os.path.realpath(__file__)
    real_root = os.path.realpath(root)
    if here.startswith(real_root + os.sep):
        own.add(os.path.relpath(here, real_root).replace(os.sep, "/"))
    candidates = [p for p in sorted(targets) if not _comment_skipped_by_name(p, own)]
    marked = _comment_attribute_skips(root, candidates)
    public = is_public(root)
    for p in candidates:
        if p in marked:
            continue
        full = os.path.join(root, p)
        if os.path.islink(full) or not os.path.isfile(full):
            continue
        try:
            with open(full, "rb") as f:
                data = f.read()
        except OSError:
            continue
        if b"\0" in data[:8000] or COMMENT_GENERATED_MARK.search(data[:1000]):
            continue
        lines = data.decode("utf-8", "replace").splitlines()
        if not lines:
            continue
        profile = _comment_profile(p, lines[0])
        if profile is None:
            continue
        wanted = targets[p]
        for lineno, comments in _extract_comments(lines, profile):
            if wanted is not None and lineno not in wanted:
                continue
            for msg in _comment_line_findings(comments, public):
                problems.append("%s:%d: %s" % (p, lineno, msg))


CHECKS = [check_makefile, check_shell, check_versions, check_sizes, check_root, check_public_host, check_hook,
          check_workflows, check_cache, check_comments, check_docs, check_standard_version]


def lint(root):
    paths = files(root)
    problems = []
    for check in CHECKS:
        check(root, paths, problems)
    return problems


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    root = argv[0] if argv else "."
    try:
        problems = lint(root)
    except NotARepo:
        print("standard lint: %s is not in a git repository; run it inside the repo" % os.path.abspath(root),
              file=sys.stderr)
        return 2
    for p in problems:
        print("❌ " + p)
    print("standard lint: %d problem(s)" % len(problems) if problems else "✅ standard lint: clean")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
