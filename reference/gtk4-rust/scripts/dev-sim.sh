#!/usr/bin/env bash
# Development only: runs a simulated BlueCall scenario in a private session
# (its own D-Bus daemon, Xvfb display and, when available, PipeWire) and
# saves screenshots of the real interface.
#
#   scripts/dev-sim.sh <scenario> <output-dir|-> [path-to-sim-binary]
#
# BLUECALL_SIM_BACKEND=wayland runs it in a headless sway session (layer
# shell) instead of Xvfb; that needs sway and grim.
#
# The binary must be built with `cargo build --features sim`. Nothing here
# touches the real session bus, BlueZ, or a phone.
set -euo pipefail

scenario="${1:-incoming}"
out="${2:-/tmp/bluecall-shots}"
bin="${3:-${CARGO_TARGET_DIR:-target}/debug/bluecall}"
[ "$out" = "-" ] || mkdir -p "$out"
export BLUECALL_SIM_OUT="$out" BLUECALL_SIM_SCENARIO="$scenario" BLUECALL_SIM_BIN="$bin"

exec dbus-run-session -- bash -c '
  set -u
  # The simulated BlueZ lives on the same private bus as everything else.
  export DBUS_SYSTEM_BUS_ADDRESS="$DBUS_SESSION_BUS_ADDRESS"
  work="$(mktemp -d)"
  export XDG_CONFIG_HOME="$work/config" XDG_CACHE_HOME="$work/cache"
  export XDG_RUNTIME_DIR="${XDG_RUNTIME_DIR:-$work/run}"
  mkdir -p "$XDG_CONFIG_HOME" "$XDG_CACHE_HOME" "$XDG_RUNTIME_DIR"
  chmod 700 "$XDG_RUNTIME_DIR"
  pids=()
  cleanup() { kill "${pids[@]}" 2>/dev/null; rm -rf "$work"; }
  trap cleanup EXIT

  if [ "${BLUECALL_SIM_BACKEND:-x11}" = "wayland" ]; then
    # A headless sway session: a real Wayland compositor with layer-shell
    # support and a panel, so the controller runs exactly as it does on a
    # Wayland desktop.
    cat > "$work/sway.conf" <<CONF
output HEADLESS-1 resolution 1920x1080 scale 1 background "#2b3440" solid_color
default_border none
bar {
  position bottom
  height 44
  status_command while :; do echo panel; sleep 60; done
}
CONF
    WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 \
      LIBSEAT_BACKEND=noop sway --unsupported-gpu -c "$work/sway.conf" >"$work/sway.log" 2>&1 &
    pids+=($!)
    for _ in $(seq 50); do
      socket="$(find "$XDG_RUNTIME_DIR" -maxdepth 1 -name "wayland-*" ! -name "*.lock" 2>/dev/null | head -1)"
      [ -n "$socket" ] && break
      sleep 0.2
    done
    if [ -z "${socket:-}" ]; then
      echo "dev-sim: sway did not start:" >&2
      cat "$work/sway.log" >&2
      exit 1
    fi
    export WAYLAND_DISPLAY="$(basename "$socket")" GDK_BACKEND=wayland
    unset DISPLAY
    sleep 1
    shot_cmd="grim \"\$1\""
  else
    display=":${BLUECALL_SIM_DISPLAY:-97}"
    Xvfb "$display" -screen 0 1920x1080x24 -nolisten tcp >/dev/null 2>&1 &
    pids+=($!)
    sleep 1
    export DISPLAY="$display" GDK_BACKEND=x11
    unset WAYLAND_DISPLAY
    shot_cmd="import -window root \"\$1\""
  fi

  if command -v pipewire >/dev/null && command -v wireplumber >/dev/null; then
    pipewire >/dev/null 2>&1 & pids+=($!)
    sleep 1
    wireplumber >/dev/null 2>&1 & pids+=($!)
    sleep 1
    # Stand-ins for the laptop speakers / microphone and for the nodes the
    # Bluetooth plugin creates for an HFP call. They let the real audio code
    # (node discovery, mute, suspend, routing) run against a live PipeWire
    # graph. They are identified the same way real ones are: by the
    # api.bluez5.* properties and the bluez_output/bluez_input name prefix.
    # (The capture stand-ins are stereo: this PipeWire does not create ports
    # for a mono null source.)
    node() {
      pw-cli create-node adapter "{ factory.name=support.null-audio-sink object.linger=true $1 }" >/dev/null 2>&1
    }
    phone="api.bluez5.address=\"AA:BB:CC:DD:EE:FF\" api.bluez5.profile=headset-audio-gateway priority.session=0"
    node "node.name=sim-speakers node.description=\"Laptop speakers\" media.class=Audio/Sink audio.position=[FL,FR]"
    node "node.name=sim-microphone node.description=\"Laptop microphone\" media.class=Audio/Source audio.position=[FL,FR]"
    node "node.name=bluez_output.AA_BB_CC_DD_EE_FF.1 node.description=\"Simulated phone\" media.class=Audio/Sink audio.position=[ MONO ] $phone"
    node "node.name=bluez_input.AA_BB_CC_DD_EE_FF.0 node.description=\"Simulated phone\" media.class=Audio/Source audio.position=[FL,FR] $phone"
    sleep 1
  fi

  if command -v "${shot_cmd%% *}" >/dev/null; then
    export BLUECALL_SHOT_CMD="$shot_cmd"
  fi
  if [ "$BLUECALL_SIM_OUT" = "-" ]; then
    # No screenshots: keep running until interrupted.
    "$BLUECALL_SIM_BIN" --simulate "$BLUECALL_SIM_SCENARIO"
  else
    "$BLUECALL_SIM_BIN" --simulate "$BLUECALL_SIM_SCENARIO" "$BLUECALL_SIM_OUT"
  fi
'
