#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Big Picture Co-Op launcher, meant to be added to Steam as a non-Steam game.
#
# In Steam: Games > Add a Non-Steam Game > Browse > pick this file (show all file types).
# It opens the full-screen menu. With launch options in the shortcut's Properties it can start a
# game directly, for example:  play starve --pads 360,wireless
#
# Started from Steam (not a terminal), everything is written to ~/.local/share/big-picture-coop/launcher.log (the previous run's log
# is kept as launcher.log.1), which is the first thing to look at when something goes wrong.

HERE="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
LOGDIR="${XDG_DATA_HOME:-$HOME/.local/share}/big-picture-coop"
if [ ! -t 1 ]; then  # in a terminal the output (and any question) belongs on screen
  mkdir -p "$LOGDIR"
  [ -f "$LOGDIR/launcher.log" ] && mv -f "$LOGDIR/launcher.log" "$LOGDIR/launcher.log.1"
  exec >"$LOGDIR/launcher.log" 2>&1
fi

echo "big-picture-coop launcher, $(date)"
echo "args: $*"
echo "XDG_CURRENT_DESKTOP=${XDG_CURRENT_DESKTOP:-} DISPLAY=${DISPLAY:-} WAYLAND_DISPLAY=${WAYLAND_DISPLAY:-} GAMESCOPE_WAYLAND_DISPLAY=${GAMESCOPE_WAYLAND_DISPLAY:-}"

# Steam starts non-Steam games with its overlay preloaded and its own runtime variables.
# The players are started through Proton by big-picture-coop, which sets what they need.
echo "LD_PRELOAD=${LD_PRELOAD:-}"
export COOP_STEAM_LD_PRELOAD="${LD_PRELOAD:-}"
[ $# -eq 0 ] && set -- ui
# The menu on a desktop keeps the overlay: without it Steam does not notice the menu's window, and
# Remote Play waits for it on a black screen. The program takes these variables away from everything
# it starts, so the players still get no overlay.
if [ "$1" != ui ] || [ "${XDG_CURRENT_DESKTOP:-}" = gamescope ] || [ -n "${GAMESCOPE_WAYLAND_DISPLAY:-}" ]; then
  unset LD_PRELOAD SteamAppId SteamGameId
fi
unset STEAM_COMPAT_DATA_PATH STEAM_COMPAT_APP_ID

for b in "$HERE/bin/big-picture-coop" "$HERE/app/target/release/big-picture-coop" "$HERE/app/target/debug/big-picture-coop"; do
  [ -x "$b" ] && exec "$b" "$@"
done
echo "big-picture-coop program not found (build it with: cd app && cargo build --release)"; exit 1
