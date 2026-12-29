#!/usr/bin/env bash
# CI's gitleaks, pinned by GITLEAKS_VERSION, GITLEAKS_PLATFORM (the release's tarball for the
# runner: linux_x64 on a Linux runner, the default, or darwin_arm64 on a Mac) and GITLEAKS_SHA256
# (that tarball's sha256). The runner's disk persists between jobs, so the tarball is fetched
# once per runner and version into $RUNNER_TOOL_CACHE/gitleaks/<version>/ and checked against the
# pin every time it is used. A new version is a new folder, so a bump always fetches and
# verifies the new tarball.
# Usage: gitleaks.sh check   (writes hit=true or hit=false to $GITHUB_OUTPUT)
#        gitleaks.sh fetch   (download, verify, then one rename into the cache)
#        gitleaks.sh scan    (verify a copy of the cached tarball, fetching it once more if it
#                             is missing or does not match, extract it, put it on the job's
#                             PATH for the later steps, scan the history)
set -euo pipefail

: "${GITLEAKS_VERSION:?}" "${GITLEAKS_SHA256:?}" "${RUNNER_TOOL_CACHE:?}" "${RUNNER_TEMP:?}"
name="gitleaks_${GITLEAKS_VERSION}_${GITLEAKS_PLATFORM:-linux_x64}.tar.gz"
url="https://github.com/gitleaks/gitleaks/releases/download/v${GITLEAKS_VERSION}/$name"
dir="$RUNNER_TOOL_CACHE/gitleaks/$GITLEAKS_VERSION"
cached="$dir/$name"

sha256() {
  if command -v sha256sum >/dev/null; then sha256sum "$1"; else shasum -a 256 "$1"; fi | cut -d' ' -f1
}

verified() {
  [ -f "$1" ] && [ "$(sha256 "$1")" = "$GITLEAKS_SHA256" ]
}

# Several jobs may fetch at once: each writes its own temporary file in the cache folder (the same
# filesystem), and the rename replaces the cached file whole, never part-written.
fetch() {
  mkdir -p "$dir"
  # A job killed mid-download (SIGKILL skips the trap) leaves its temporary file; one older than
  # a day is no live download's.
  find "$dir" -maxdepth 1 -type f -name ".$name.*" -mmin +1440 -delete
  tmp=$(mktemp "$dir/.$name.XXXXXX")
  trap 'rm -f "$tmp"' EXIT
  curl -sSfL -o "$tmp" "$url"
  if ! verified "$tmp"; then
    echo "gitleaks: $url does not match GITLEAKS_SHA256" >&2
    exit 1
  fi
  mv -f "$tmp" "$cached"
  # The name is free again, and another job's mktemp may take it.
  trap - EXIT
  echo "gitleaks $GITLEAKS_VERSION: fetched and verified into $dir"
}

# gitleaks 8.30.1 exits 0 when the git command it reads from fails, logging an ERR line and
# scanning only what it read so far: treat that line as a failed scan.
# It colors the level even into a file, so ERR may sit between escape codes. A grep that cannot
# run (exit 2 or more) fails the scan too.
gitleaks_git() {
  local log rc=0 err=0 esc=$'\033'
  log=$(mktemp "${TMPDIR:-/tmp}/gitleaks-log.XXXXXX") || return 1
  NO_COLOR=1 gitleaks git "$@" 2>"$log" || rc=$?
  cat "$log" >&2 || err=2
  [ "$err" -ne 0 ] || LC_ALL=C grep -qE "(^|[[:space:]]|$esc\[[0-9;]*m)ERR([[:space:]]|$esc|$)" "$log" || err=$?
  rm -f "$log"
  if [ "$err" -ne 1 ]; then
    echo "gitleaks could not read the commits" >&2
    [ "$rc" -ne 0 ] || rc=1
  fi
  return "$rc"
}

# gitleaks git shows no patch for a merge, so a merge's own content (a file or line in none of its
# parents) would go unscanned. Writes each line merge $1 adds against every parent under its path
# in $2/tree (a binary file whole), then scans that folder; content a parent already has is left
# to that parent's own scan or was already on the destination.
scan_merge() {
  local merge="$1" dir="$2" path kind out diff
  mkdir -p "$dir/tree" || return 1
  git diff-tree -c --name-only -z --no-commit-id "$merge" >"$dir/paths" </dev/null || return 1
  while IFS= read -r -d '' path; do
    case "/$path/" in */../*|*/./*|//*) return 1 ;; esac
    # Only a file the merge has: a path it deletes, or turns into a folder, adds nothing.
    kind=$(git --literal-pathspecs ls-tree --full-tree "$merge" -- "$path" </dev/null) || return 1
    case "$kind" in [0-7]*" blob "*) ;; *) continue ;; esac
    # gitleaks would read these at the top of the folder as its config and ignore list.
    out="$dir/tree/$path"
    case "$path" in .gitleaks.toml|.gitleaksignore) out="$out.merged" ;; esac
    mkdir -p "$(dirname "$out")" || return 1
    diff=$(git --literal-pathspecs diff-tree -c -p --no-commit-id "$merge" -- "$path" </dev/null) || return 1
    if grep -q '^Binary files ' <<<"$diff"; then
      git cat-file blob "$merge:$path" >"$out" </dev/null || return 1
    else
      # A hunk header has one @ per parent plus one; each line starts with one column per parent,
      # and a line in none of the parents has + in every column.
      printf '%s\n' "$diff" | awk '
        /^@@@/ { match($0, /^@+/); n = RLENGTH - 1; all = ""; for (i = 0; i < n; i++) all = all "+"; next }
        n && substr($0, 1, n) == all { print substr($0, n + 1) }' >"$out" || return 1
    fi
  done <"$dir/paths"
  (cd "$dir/tree" && gitleaks dir --no-banner --redact --log-level warn ${config:+"--config=$config"} . </dev/null)
}

case "${1:-}" in
  check)
    hit=false
    if verified "$cached"; then hit=true; fi
    echo "gitleaks $GITLEAKS_VERSION in $dir: $([ "$hit" = true ] && echo "verified, reused" || echo "missing or not matching, fetching")"
    echo "hit=$hit" >> "${GITHUB_OUTPUT:-/dev/null}"
    ;;
  fetch)
    fetch
    ;;
  scan)
    # Verify the copy that is extracted, so nothing can change it between the check and tar.
    # A cached tarball removed or changed since check is fetched once more, against the same pin.
    copy="$RUNNER_TEMP/$name"
    if ! { [ -f "$cached" ] && cp "$cached" "$copy" && verified "$copy"; }; then
      echo "gitleaks: $cached is missing or does not match GITLEAKS_SHA256; fetching it again" >&2
      fetch
      cp "$cached" "$copy"
      if ! verified "$copy"; then
        echo "gitleaks: $cached does not match GITLEAKS_SHA256; run gitleaks.sh fetch" >&2
        exit 1
      fi
    fi
    bin="$RUNNER_TEMP/gitleaks-bin"
    mkdir -p "$bin"
    tar -xzf "$copy" -C "$bin" gitleaks
    rm -f "$copy"
    # The later steps (a hook test that runs `gitleaks`) find this one by name.
    echo "$bin" >> "${GITHUB_PATH:-/dev/null}"
    PATH="$bin:$PATH"
    # --log-opts replaces Gitleaks' defaults. Keep the full history and include type changes
    # (a symlink can become a binary file). Request raw additions even for binary paths.
    gitleaks_git --redact --no-banner --log-opts "--full-history --all --diff-filter=uxdb --root --text --no-textconv"
    # A pull request's checkout is its merge commit: scan what it and each merge on the branch
    # add, as pre-push does. Diffing a merge against one parent would report the other side's
    # lines under the merge's commit, past any commit-pinned .gitleaksignore entry.
    if git rev-parse -q --verify 'HEAD^2' >/dev/null; then
      config=""
      if [ -z "${GITLEAKS_CONFIG:-}${GITLEAKS_CONFIG_TOML:-}" ] && [ -f .gitleaks.toml ]; then
        config="$PWD/.gitleaks.toml"
      fi
      scratch=$(mktemp -d "$RUNNER_TEMP/gitleaks-merges.XXXXXX")
      merges=$(git rev-list --merges 'HEAD^1..HEAD')
      for merge in $merges; do
        if ! scan_merge "$merge" "$scratch/$merge"; then
          rm -rf "$scratch"
          echo "gitleaks: merge $merge adds a secret, or it could not be scanned" >&2
          exit 1
        fi
      done
      rm -rf "$scratch"
    fi
    ;;
  *)
    echo "usage: gitleaks.sh check|fetch|scan" >&2
    exit 2
    ;;
esac
