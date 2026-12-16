#!/usr/bin/env bash
# Runs the PipeWire integration tests (tests/pipewire_live.rs, ignored by
# default) against a private PipeWire + WirePlumber instance with two
# stand-in audio devices. Nothing here touches your real audio session, and
# no Bluetooth hardware is involved: the tests exercise the mute, suspend and
# link code on ordinary nodes, and the release of call audio on a stand-in
# for a phone's Bluetooth card (tests/support/fake-bt-card.c, built here when
# a C compiler and PipeWire's development files are installed).
#
#   scripts/test-pipewire-live.sh
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
for tool in dbus-run-session pipewire wireplumber pw-cli cargo; do
    command -v "$tool" >/dev/null || { echo "test-pipewire-live: $tool is required" >&2; exit 1; }
done

export BLUECALL_ROOT="$root"
exec dbus-run-session -- bash -c '
  set -u
  work="$(mktemp -d)"
  export XDG_RUNTIME_DIR="$work/run" XDG_CONFIG_HOME="$work/config" XDG_STATE_HOME="$work/state"
  mkdir -p "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME" "$XDG_STATE_HOME"
  chmod 700 "$XDG_RUNTIME_DIR"
  pids=()
  trap "kill \"\${pids[@]}\" 2>/dev/null; rm -rf \"$work\"" EXIT
  pipewire >"$work/pipewire.log" 2>&1 & pids+=($!)
  sleep 1
  wireplumber >"$work/wireplumber.log" 2>&1 & pids+=($!)
  sleep 1
  node() {
    pw-cli create-node adapter "{ factory.name=support.null-audio-sink object.linger=true $1 }" >/dev/null
  }
  node "node.name=test-speakers node.description=\"Test speakers\" media.class=Audio/Sink audio.position=[FL,FR]"
  node "node.name=test-microphone node.description=\"Test microphone\" media.class=Audio/Source audio.position=[FL,FR]"
  if command -v cc >/dev/null && pkg-config --exists libpipewire-0.3 2>/dev/null; then
    cc $(pkg-config --cflags libpipewire-0.3) -o "$work/fake-bt-card" \
      "$BLUECALL_ROOT/tests/support/fake-bt-card.c" $(pkg-config --libs libpipewire-0.3)
    export BLUECALL_TEST_CARD_ADDRESS="AA:BB:CC:DD:EE:FF"
    export BLUECALL_TEST_CARD_LOG="$work/card.log"
    "$work/fake-bt-card" "$BLUECALL_TEST_CARD_ADDRESS" >"$BLUECALL_TEST_CARD_LOG" 2>"$work/card.err" & pids+=($!)
  else
    echo "test-pipewire-live: no C compiler or libpipewire-0.3 development files; the card test will be skipped" >&2
  fi
  sleep 1
  cd "$BLUECALL_ROOT"
  cargo test --locked --test pipewire_live -- --ignored --test-threads=1
'
