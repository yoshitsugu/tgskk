#!/usr/bin/env bash
# The Google helper starts only in an engine that owns the IBus name. This
# always uses the test engine, whose helper is the fake one.
set -euo pipefail
engine="${1:?engine binary}"
dictionary="${2:?fixture dictionary}"
root=$(mktemp -d /tmp/tgskk-ibus-google-XXXXXX)
daemon_pid=
first_pid=
: > "$root/daemon.log"
cleanup() {
  for pid in "$first_pid" "$daemon_pid"; do
    if [[ -n "$pid" ]]; then
      kill "$pid" 2>/dev/null || true
      wait "$pid" 2>/dev/null || true
    fi
  done
  cat "$root/daemon.log"
  rm -rf "$root"
}
trap cleanup EXIT
fail() {
  echo "$1" >&2
  exit 1
}
export HOME="$root" XDG_CONFIG_HOME="$root/config" XDG_DATA_HOME="$root/data" XDG_CACHE_HOME="$root/cache"
export XDG_RUNTIME_DIR="$root/run" GSETTINGS_BACKEND=memory GIO_USE_VFS=local
export IBUS_COMPONENT_PATH="$root/components" IBUS_USE_PORTAL=0
export TGSKK_TEST_HELPER_LOG="$root/helper.log" TGSKK_TEST_GOOGLE_HELPER="$root/helper"
unset DISPLAY WAYLAND_DISPLAY
mkdir -p "$XDG_CONFIG_HOME/tgskk" "$IBUS_COMPONENT_PATH" "$XDG_RUNTIME_DIR"
chmod 700 "$XDG_RUNTIME_DIR"
# Records that it started, then waits like the helper until stdin closes.
cat > "$TGSKK_TEST_GOOGLE_HELPER" <<'HELPER'
#!/bin/sh
echo started >> "$TGSKK_TEST_HELPER_LOG"
exec cat > /dev/null
HELPER
chmod +x "$TGSKK_TEST_GOOGLE_HELPER"
configure() {
  printf '[General]\nDictionary=%s\nDictionaryEncoding=utf-8\nZenzEnabled=false\nSkkservMode=Google\nModeIndicator=false\n' "$1" > "$XDG_CONFIG_HOME/tgskk/ibus.conf"
}
starts() { [[ -f "$TGSKK_TEST_HELPER_LOG" ]] && wc -l < "$TGSKK_TEST_HELPER_LOG" || echo 0; }
expect_starts() {
  sleep 0.5
  local actual
  actual=$(starts)
  [[ "$actual" == "$1" ]] || fail "expected $1 helper starts after $2, got $actual"
}
# Runs an engine that must stop with status 1. A message names the failure
# expected; with none, tgskk itself must report nothing.
expect_refused() {
  local status=0
  "$engine" --ibus 2> "$root/engine.err" || status=$?
  [[ "$status" == 1 ]] || fail "$1 exited with $status: $(cat "$root/engine.err")"
  if [[ -n "$2" ]]; then
    grep -q "$2" "$root/engine.err" || fail "$1 did not report: $2"
  elif grep -q '^tgskk:' "$root/engine.err"; then
    fail "$1 reported: $(cat "$root/engine.err")"
  fi
}

# Each refused engine stops within milliseconds, which can beat a helper
# started too early, so the checks repeat it to make such a start likely to
# show.
configure "$dictionary"
for ((i=0;i<5;i++)); do
  IBUS_ADDRESS="unix:path=$root/missing.sock" expect_refused "an engine without IBus" "IBus is not connected"
done
expect_starts 0 "engines without IBus"

export IBUS_ADDRESS="unix:path=$root/ibus.sock"
ibus-daemon --single --address="$IBUS_ADDRESS" --panel=disable --config=disable --emoji-extension=disable --cache=none > "$root/daemon.log" 2>&1 &
daemon_pid=$!
for ((i=0;i<1000;i++)); do
  [[ -S "$root/ibus.sock" ]] && break
  kill -0 "$daemon_pid" || fail "ibus-daemon exited"
  sleep .01
done
[[ -S "$root/ibus.sock" ]] || fail "ibus-daemon did not open its socket"

# An engine that owns the name but cannot load its dictionary.
configure "$root/missing-dictionary"
expect_refused "an engine without its dictionary" "^tgskk:"
expect_starts 0 "an engine without its dictionary"
configure "$dictionary"

# The first engine owns the name and starts the helper.
"$engine" --ibus &
first_pid=$!
for ((i=0;i<1000;i++)); do
  [[ "$(starts)" == 1 ]] && break
  kill -0 "$first_pid" || fail "the first engine exited"
  sleep .01
done
expect_starts 1 "the first engine"

# Later engines cannot own the name and stop without starting one.
for ((i=0;i<20;i++)); do
  expect_refused "a duplicate engine" ""
done
kill -0 "$daemon_pid" || fail "ibus-daemon exited"
kill -0 "$first_pid" || fail "the first engine exited"
expect_starts 1 "duplicate engines"
