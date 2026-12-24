#!/bin/sh
# Screenshot of the real editor window on a private X display with its own HOME, so nothing opens on the person's desktop.
# usage: shots.sh OUT.png [FILE] [SECONDS]
# env: KICAD_BLOOD (binary), XVFB, SHOT_DISPLAY (:73), SHOT_SIZE (1500x950), SHOT_GPU=1 to use the machine's GPU instead of lavapipe,
#      SHOT_DPI (96; 120 is 125 %, 144 is 150 %),
#      SHOT_CACHE=DIR to keep the driver's shader cache between runs (a relaunch; without it every run is a first launch)
set -eu
APP=$(cd "$(dirname "$0")/.." && pwd)
[ $# -ge 1 ] || { sed -n '3,6p' "$0"; exit 2; }
OUT=$(realpath -m "$1"); FILE=${2:-}; SECS=${3:-6}
[ -z "$FILE" ] || FILE=$(realpath "$FILE")
BIN=${KICAD_BLOOD:-$APP/target/release/kicad-blood}
XV=${XVFB:-$HOME/.local/xvfb-root/usr/bin/Xvfb}
DISP=${SHOT_DISPLAY:-:73}
[ -x "$BIN" ] || { echo "no editor binary at $BIN (cargo build --release)"; exit 2; }
command -v i3 >/dev/null || { echo "needs i3"; exit 2; }
[ -x "$XV" ] || { echo "no Xvfb at $XV"; exit 2; }
[ ! -e "/tmp/.X11-unix/X${DISP#:}" ] || { echo "display $DISP is in use, set SHOT_DISPLAY"; exit 2; }
R=$(mktemp -d "${TMPDIR:-/tmp}/kicad-blood-shot.XXXX")
PIDS=
cleanup() { for p in $PIDS; do kill "$p" 2>/dev/null || true; done; wait 2>/dev/null || true; rm -rf "$R"; }
trap cleanup EXIT INT TERM
mkdir -p "$R/run" "$R/home"; chmod 700 "$R/run"
unset I3SOCK DBUS_SESSION_BUS_ADDRESS WAYLAND_DISPLAY
export XDG_RUNTIME_DIR="$R/run" HOME="$R/home" DISPLAY="$DISP"
export XDG_CACHE_HOME="$R/home/.cache" XDG_CONFIG_HOME="$R/home/.config" XDG_DATA_HOME="$R/home/.local/share"
[ -z "${SHOT_CACHE:-}" ] || { mkdir -p "$SHOT_CACHE"; export XDG_CACHE_HOME="$(realpath "$SHOT_CACHE")" __GL_SHADER_DISK_CACHE_PATH="$(realpath "$SHOT_CACHE")"; }
[ -n "${SHOT_GPU:-}" ] || export VK_ICD_FILENAMES=/usr/share/vulkan/icd.d/lvp_icd.json LP_NUM_THREADS=4
"$XV" "$DISP" -screen 0 "${SHOT_SIZE:-1500x950}x24" -nolisten tcp -xkbdir /usr/share/X11/xkb >"$R/xvfb.log" 2>&1 & PIDS=$!
i=0; while [ ! -e "/tmp/.X11-unix/X${DISP#:}" ]; do i=$((i + 1)); [ $i -lt 100 ] || { cat "$R/xvfb.log"; exit 1; }; sleep 0.05; done
# GPUI draws only once a window manager has mapped and exposed the window.
printf 'font pango:monospace 8\nfor_window [class=".*"] border none\ndefault_border none\nhide_edge_borders both\nipc-socket %s/i3.sock\n' "$R" >"$R/i3.conf"
i3 -c "$R/i3.conf" >"$R/i3.log" 2>&1 & PIDS="$! $PIDS"
i=0; while [ ! -S "$R/i3.sock" ]; do i=$((i + 1)); [ $i -lt 100 ] || { cat "$R/i3.log"; exit 1; }; sleep 0.05; done
[ -z "${SHOT_DPI:-}" ] || echo "Xft.dpi: $SHOT_DPI" | xrdb -merge
"$BIN" --timings ${FILE:+"$FILE"} >"$R/app.log" 2>&1 & APPPID=$!; PIDS="$APPPID $PIDS"
sleep "$SECS"
kill -0 "$APPPID" 2>/dev/null || { echo "the editor exited before the shot:"; cat "$R/app.log"; exit 1; }
mkdir -p "$(dirname "$OUT")"
import -window root "$OUT"
cat "$R/app.log"
echo "shot: $OUT"
