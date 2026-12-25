#!/usr/bin/env bash
# Tests the settings (deploy/with_settings.py), deploy/deploy.sh and deploy/server_health.sh with
# stub ssh and sudo that log what would run on the host; `make deploy-test` runs it. Runs anywhere,
# in a temp dir; no host is contacted.
set -uo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(dirname "$here")
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
fails=0

check() { # check <description> <command...>
  if "${@:2}"; then echo "ok   $1"; else echo "FAIL $1"; fails=$((fails + 1)); fi
}
grep_q() { grep -q -- "$1" <<< "$2"; }

mkdir -p "$tmp/bin"
# The stub logs the remote command and the size of what came over stdin, so every call gives it a
# stdin of its own: an inherited one that stays open would hang it. A verdict for the health
# check comes from STUB_VERDICT; build_release answers with where the binary is.
cat > "$tmp/bin/ssh" <<'SSH'
#!/bin/bash
while [ "$1" = -o ]; do shift 2; done
host=$1
shift
in=$(cat)
printf 'ssh %s: %s [stdin %s bytes]\n' "$host" "$*" "${#in}" >> "$SSH_LOG"
[ -n "${STUB_FAIL:-}" ] && exit 255
case "$*" in
  *healthcheck* | *'bash -s') [ "${STUB_HEALTH:-0}" = 1 ] && { echo "${STUB_VERDICT:-}"; exit "${STUB_RC:-0}"; } ;;
  *build_release*) echo /built/annotary ;;
esac
exit 0
SSH
chmod 755 "$tmp/bin/ssh"
export SSH_LOG=$tmp/ssh.log

# ---- with_settings.py
ws() { # ws <env assignments...> -- <args>: its stdout and stderr, exit code in $rc
  local envs=()
  while [ "$1" != -- ]; do envs+=("$1"); shift; done
  shift
  out=$(env -i PATH="$PATH" HOME="$tmp/home" "${envs[@]+"${envs[@]}"}" python3 "$here/with_settings.py" "$@" 2>&1)
  rc=$?
}
mkdir -p "$tmp/home/.config/annotary"
file=$tmp/home/.config/annotary/deploy.env

ws -- SERVER_SSH -- /bin/echo ran
check "no settings file: a required key refuses" test "$rc" -eq 2
check "no settings file: it names the key" grep_q 'SERVER_SSH not set' "$out"
check "no settings file: it names the file" grep_q '~/.config/annotary/deploy.env' "$out"
check "no settings file: the command never ran" test "${out#*ran}" = "$out"

printf '# a comment\n\nSERVER_SSH=from-file\nANNOTARY_URL=https://x.example.com\n' > "$file"
ws -- SERVER_SSH -- /usr/bin/printenv SERVER_SSH
check "the file gives a required key" test "$rc:$out" = "0:from-file"
ws SERVER_SSH=from-env -- SERVER_SSH -- /usr/bin/printenv SERVER_SSH
check "the environment beats the file" test "$out" = from-env
ws SERVER_SSH= -- SERVER_SSH -- /usr/bin/printenv SERVER_SSH
check "an empty value is not set" test "$rc" -eq 2
ws -- SERVER_SSH DEPLOY_SOURCE -- /usr/bin/true
check "a missing key among others is named" grep_q '^annotary: DEPLOY_SOURCE not set' "$out"
ws -- --check SERVER_SSH --
check "--check with the key passes" test "$rc" -eq 0
ws -- --check DEPLOY_SOURCE --
check "--check without the key fails" test "$rc" -eq 2
printf 'SERVER_SHH=typo\n' > "$file"
ws -- -- /usr/bin/true
check "an unknown key is refused" test "$rc" -eq 2
check "an unknown key is named with its line" grep_q 'deploy.env:1: unknown setting SERVER_SHH' "$out"
printf 'export SERVER_SSH=x\n' > "$file"
ws -- -- /usr/bin/true
check "a line that is not KEY=value is refused" test "$rc" -eq 2
ws ANNOTARY_DEPLOY_ENV="$tmp/other.env" -- --check SERVER_SSH --
check "ANNOTARY_DEPLOY_ENV names another file" grep_q "$tmp/other.env" "$out"
rm -f "$file"

# ---- a small repo for deploy.sh: its script, HEAD and a tag or none
r=$tmp/repo
mkdir -p "$r/deploy" "$r/scripts/standard"
cp "$here/deploy.sh" "$here/install-linux.sh" "$here/build_release.sh" "$here/next_version.py" "$here/server_health.sh" "$here/healthcheck.sh" "$r/deploy/"
cp "$repo/scripts/standard/release.py" "$r/scripts/standard/"
g() { git -C "$r" -c user.name=t -c user.email=t@example.com "$@"; }
export GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_SYSTEM=/dev/null
g init -q
g add .
g commit -qm first
git init -q --bare "$tmp/origin.git"
g remote add origin "$tmp/origin.git"
g push -q origin HEAD 2>/dev/null

deploy() { # deploy <ENV=value...>
  : > "$SSH_LOG"
  out=$(env PATH="$tmp/bin:$PATH" SERVER_SSH=the-host ANNOTARY_URL=https://x.example.com ANNOTARY_LINK_BASE=none "$@" bash "$r/deploy/deploy.sh" 2>&1 < /dev/null)
  rc=$?
  log=$(cat "$SSH_LOG")
}

deploy DEPLOY_SOURCE=release
check "release with no tag on HEAD refuses" test "$rc" -eq 1
check "release with no tag says what to do" grep_q 'push the tag' "$out"
check "release with no tag contacts nothing" test -z "$log"
g tag v1.2.3
deploy DEPLOY_SOURCE=release
check "release with a tag installs" test "$rc" -eq 0
check "release runs the installer over stdin as root with the tag" grep_q 'ssh the-host: sudo -n bash -s -- v1.2.3 --url https://x.example.com --link-base none' "$log"
check "release sends the installer" test "${log##*stdin }" != "0 bytes]"
check "release builds nothing" test "${log#*build_release}" = "$log"
g tag -d v1.2.3 >/dev/null

deploy DEPLOY_SOURCE=build
check "build installs" test "$rc" -eq 0
check "build builds on the host" grep_q 'deploy/build_release.sh' "$log"
check "build installs the built binary with the settings" \
  grep_q 'install-linux.sh --binary /built/annotary --src ~/.cache/annotary-deploy/src --url https://x.example.com --link-base none' "$log"

deploy DEPLOY_SOURCE=build "ANNOTARY_OWNER_NAME=Rowan Vale" ANNOTARY_OWNER_HANDLE=rowan ANNOTARY_TAILSCALE_SERVICE=svc:annotary
check "owner and Service settings reach the installer, quoted" \
  grep_q '--owner-handle rowan --owner-name Rowan\\ Vale --tailscale-service svc:annotary' "$log"
deploy DEPLOY_SOURCE=build ANNOTARY_SANDBOX_PORT=7378 ANNOTARY_SANDBOX_URL=https://annotary-sandbox.example.ts.net \
  ANNOTARY_SANDBOX_TAILSCALE_SERVICE=svc:annotary-sandbox
check "sandbox settings reach the installer" \
  grep_q '--sandbox-port 7378 --sandbox-url https://annotary-sandbox.example.ts.net --sandbox-tailscale-service svc:annotary-sandbox' "$log"
deploy DEPLOY_SOURCE=build
check "no sandbox settings, no sandbox flags" test "${log#*--sandbox}" = "$log"
deploy DEPLOY_SOURCE=sideways
check "an unknown source refuses" test "$rc" -eq 1
deploy DEPLOY_SOURCE=release SERVER_SSH=
check "deploy.sh alone refuses without SERVER_SSH" test "$rc" -ne 0
deploy DEPLOY_SOURCE=release ANNOTARY_URL=
check "deploy.sh alone refuses without the URL" test "$rc" -ne 0
check "deploy.sh without the URL contacts nothing" test -z "$log"

# ---- server_health.sh: the verdict decides, and the settings' URL goes to the check
health() { # health <ENV=value...>
  : > "$SSH_LOG"
  out=$(env PATH="$tmp/bin:$PATH" STUB_HEALTH=1 SERVER_SSH=the-host "$@" bash "$r/deploy/server_health.sh" 2>&1 < /dev/null)
  rc=$?
  log=$(cat "$SSH_LOG")
}
health STUB_VERDICT='{"status":"healthy","problems":[]}' STUB_RC=0 ANNOTARY_URL=https://x.example.com
check "healthy passes" test "$rc" -eq 0
check "the settings' URL goes to the check" grep_q 'sudo -n env ANNOTARY_EXPECT_URL=https://x.example.com bash -s' "$log"
check "the check goes over stdin" test "${log##*stdin }" != "0 bytes]"
health STUB_VERDICT='{"status":"warning","problems":[]}' STUB_RC=1
check "a warning passes" test "$rc" -eq 0
health STUB_VERDICT='{"status":"critical","problems":[]}' STUB_RC=2
check "critical fails" test "$rc" -ne 0
health STUB_VERDICT= STUB_RC=1
check "no verdict fails, even with exit 1" test "$rc" -eq 2
check "no verdict says so" grep_q 'no verdict from the-host' "$out"

# ---- local-host execution (SERVER_SSH=local|localhost): never invokes ssh, uses local sudo
mkdir -p "$tmp/local-bin" "$tmp/local-home"
export SUDO_LOG=$tmp/sudo.log
cat > "$tmp/local-bin/ssh" <<'SSH'
#!/bin/bash
printf 'ssh %s\n' "$*" >> "$SSH_LOG"
echo "stub ssh must not be called in local mode" >&2
exit 99
SSH
cat > "$tmp/local-bin/sudo" <<'SUDO'
#!/bin/bash
in=$(cat)
line=sudo
for a in "$@"; do line+=$(printf ' %q' "$a"); done
printf '%s [stdin %s bytes]\n' "$line" "${#in}" >> "$SUDO_LOG"
if [ "${STUB_HEALTH:-0}" = 1 ]; then
  [ -n "${STUB_VERDICT:-}" ] && echo "$STUB_VERDICT"
  exit "${STUB_RC:-0}"
fi
exit "${STUB_SUDO_RC:-0}"
SUDO
cat > "$tmp/local-bin/cargo" <<'CARGO'
#!/bin/bash
out="${CARGO_TARGET_DIR:?}/release/annotary"
mkdir -p "$(dirname "$out")"
printf '#!/bin/sh\necho "annotary %s"\n' "${ANNOTARY_VERSION:?}" > "$out"
chmod 755 "$out"
CARGO
chmod 755 "$tmp/local-bin/ssh" "$tmp/local-bin/sudo" "$tmp/local-bin/cargo"

deploy_local() { # deploy_local <ENV=value...>
  : > "$SSH_LOG"
  : > "$SUDO_LOG"
  out=$(env CARGO= PATH="$tmp/local-bin:$PATH" HOME="$tmp/local-home" SERVER_SSH=local ANNOTARY_URL=https://x.example.com ANNOTARY_LINK_BASE=none "$@" bash "$r/deploy/deploy.sh" 2>&1 < /dev/null)
  rc=$?
  ssh_log=$(cat "$SSH_LOG")
  sudo_log=$(cat "$SUDO_LOG")
}

deploy_local DEPLOY_SOURCE=release
check "local release with no tag on HEAD refuses" test "$rc" -eq 1
check "local release with no tag calls neither ssh nor sudo" test -z "$ssh_log$sudo_log"

g tag v1.2.3
deploy_local DEPLOY_SOURCE=release
check "local release with a tag installs" test "$rc" -eq 0
check "local release never invokes ssh" test -z "$ssh_log"
check "local release runs installer over stdin via local sudo" \
  grep_q 'sudo -n bash -s -- v1.2.3 --url https://x.example.com --link-base none' "$sudo_log"
check "local release sends the installer on stdin" test "${sudo_log##*stdin }" != "0 bytes]"

deploy_local SERVER_SSH=localhost DEPLOY_SOURCE=release
check "localhost release with a tag installs" test "$rc" -eq 0
check "localhost release never invokes ssh" test -z "$ssh_log"
check "localhost release runs installer via local sudo" \
  grep_q 'sudo -n bash -s -- v1.2.3 --url https://x.example.com --link-base none' "$sudo_log"

deploy_local DEPLOY_SOURCE=release "ANNOTARY_OWNER_NAME=Rowan Vale" ANNOTARY_OWNER_HANDLE=rowan \
  ANNOTARY_TAILSCALE_SERVICE=svc:annotary ANNOTARY_SANDBOX_PORT=7378 \
  ANNOTARY_SANDBOX_URL=https://annotary-sandbox.example.ts.net ANNOTARY_SANDBOX_TAILSCALE_SERVICE=svc:annotary-sandbox
check "local release passes quoted optional settings intact" \
  grep_q '--owner-handle rowan --owner-name Rowan\\ Vale --tailscale-service svc:annotary --sandbox-port 7378 --sandbox-url https://annotary-sandbox.example.ts.net --sandbox-tailscale-service svc:annotary-sandbox' "$sudo_log"
g tag -d v1.2.3 >/dev/null

echo "untracked" > "$r/UNTRACKED_SENTINEL"
mkdir -p "$tmp/local-home/.cache/annotary-deploy/target"
echo "cached" > "$tmp/local-home/.cache/annotary-deploy/target/CACHE_MARKER"
deploy_local DEPLOY_SOURCE=build
check "local build installs" test "$rc" -eq 0
check "local build never invokes ssh" test -z "$ssh_log"
check "local build runs local installer with built binary and archived src" \
  grep_q "sudo -n bash $tmp/local-home/.cache/annotary-deploy/src/deploy/install-linux.sh --binary $tmp/local-home/.cache/annotary-deploy/target/release/annotary --src $tmp/local-home/.cache/annotary-deploy/src --url https://x.example.com --link-base none" "$sudo_log"
check "local build archives only committed files" test ! -e "$tmp/local-home/.cache/annotary-deploy/src/UNTRACKED_SENTINEL"
check "local build preserves sibling target cache" test -f "$tmp/local-home/.cache/annotary-deploy/target/CACHE_MARKER"
rm -f "$r/UNTRACKED_SENTINEL"

mkdir -p "$tmp/home with space"
deploy_local HOME="$tmp/home with space" DEPLOY_SOURCE=build
check "local build handles spaces in HOME" test "$rc" -eq 0 -a -z "$ssh_log"
check "local build with spaces in HOME passes quoted paths to sudo" \
  grep_q "home\\\\ with\\\\ space/.cache/annotary-deploy/target/release/annotary" "$sudo_log"

mkdir -p "$tmp/fail-rm-bin"
cat > "$tmp/fail-rm-bin/rm" <<'RM'
#!/bin/sh
echo "rm: permission denied" >&2
exit 1
RM
chmod 755 "$tmp/fail-rm-bin/rm"
: > "$tmp/local-home/.cache/annotary-deploy/src/SURVIVED"
rm -f "$tmp/local-home/.cache/annotary-deploy/src/deploy/deploy.sh"
rm -f "$tmp/local-home/.cache/annotary-deploy/target/release/annotary"
deploy_local PATH="$tmp/fail-rm-bin:$tmp/local-bin:$PATH" DEPLOY_SOURCE=build
check "local build aborts if rm -rf of cached src fails" test "$rc" -ne 0
check "failed rm -rf prevents extraction" test ! -e "$tmp/local-home/.cache/annotary-deploy/src/deploy/deploy.sh"
check "failed rm -rf prevents compilation" test ! -e "$tmp/local-home/.cache/annotary-deploy/target/release/annotary"
check "failed rm -rf prevents sudo install" test -z "$sudo_log"
check "failed rm -rf never invokes ssh" test -z "$ssh_log"

deploy_local SERVER_SSH=localhost DEPLOY_SOURCE=build
check "localhost build installs without ssh" test "$rc" -eq 0 -a -z "$ssh_log"

health_local() { # health_local <ENV=value...>
  : > "$SSH_LOG"
  : > "$SUDO_LOG"
  out=$(env PATH="$tmp/local-bin:$PATH" STUB_HEALTH=1 SERVER_SSH=local "$@" bash "$r/deploy/server_health.sh" 2>&1 < /dev/null)
  rc=$?
  ssh_log=$(cat "$SSH_LOG")
  sudo_log=$(cat "$SUDO_LOG")
}
health_local STUB_VERDICT='{"status":"healthy","problems":[]}' STUB_RC=0 ANNOTARY_URL=https://x.example.com
check "local healthy passes" test "$rc" -eq 0
check "local health never invokes ssh" test -z "$ssh_log"
check "local health passes ANNOTARY_EXPECT_URL through sudo env" \
  grep_q 'sudo -n env ANNOTARY_EXPECT_URL=https://x.example.com bash -s' "$sudo_log"
check "local health sends healthcheck on stdin" test "${sudo_log##*stdin }" != "0 bytes]"
health_local SERVER_SSH=localhost STUB_VERDICT='{"status":"healthy","problems":[]}' STUB_RC=0
check "localhost healthy passes without ANNOTARY_URL" test "$rc" -eq 0 -a -z "$ssh_log"
check "localhost health without URL runs sudo env bash -s" grep_q 'sudo -n env bash -s' "$sudo_log"
health_local STUB_VERDICT='{"status":"warning","problems":[]}' STUB_RC=1
check "local warning passes" test "$rc" -eq 0
health_local STUB_VERDICT='{"status":"critical","problems":[]}' STUB_RC=2
check "local critical fails" test "$rc" -ne 0
health_local STUB_VERDICT= STUB_RC=1
check "local no verdict fails, even with exit 1" test "$rc" -eq 2
check "local no verdict names local" grep_q 'no verdict from local' "$out"

# ---- project.mk: each target refuses before it does anything, naming the key
makes() { # makes <target...>: from the repo, with no settings
  out=$(env -i PATH="$PATH" HOME="$tmp/home" make -C "$repo" --no-print-directory "$@" 2>&1)
  rc=$?
}
makes health-settings
check "make server-health's check refuses without settings" test "$rc" -ne 0
check "make server-health's check names the key" grep_q 'SERVER_SSH not set' "$out"
makes deploy-settings
check "make deploy's check names the keys" grep_q 'SERVER_SSH and DEPLOY_SOURCE and ANNOTARY_URL and ANNOTARY_LINK_BASE not set' "$out"
makes verify-settings
check "make verify-live's check names the keys" grep_q 'VERIFY_SNAPSHOT_GLOB and VERIFY_UNIT not set' "$out"

if [ "$fails" -gt 0 ]; then echo "$fails failed"; exit 1; fi
echo "all passed"
