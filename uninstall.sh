#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Removes the Big Picture Co-Op program. Your handlers, settings and the players' saves stay in
# ~/.local/share/big-picture-coop unless you add --all (or, in the windows, choose to delete them too).
# On a desktop it asks with buttons (kdialog or zenity), so a mouse is enough (a Steam Deck with Steam
# closed has no on-screen keyboard). Without a desktop, or with BPCOOP_NO_GUI=1, it asks in the terminal.
set -euo pipefail
BASE="${XDG_DATA_HOME:-$HOME/.local/share}/big-picture-coop"
# Where install.sh put the program (it can be another folder than the default $BASE/app).
APP="$BASE/app"
if [ -f "$BASE/installed-at" ]; then APP="$(cat "$BASE/installed-at")"; fi

GUI=""
if [ -z "${BPCOOP_NO_GUI:-}" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  case "${XDG_CURRENT_DESKTOP:-}" in *KDE*) tools="kdialog zenity" ;; *) tools="zenity kdialog" ;; esac
  for t in $tools; do if command -v "$t" >/dev/null; then GUI=$t; break; fi; done
fi
LOG=""
if [ -n "$GUI" ]; then
  LOG="$(mktemp)"
  exec > >(tee "$LOG") 2>&1
fi
TITLE="Big Picture Co-Op"

# A question with two buttons; true for the first. $4 = cancel: the second button is the default one.
ask() {
  case $GUI in
    zenity) zenity --question --title "$TITLE" --width 560 --text "$1" --ok-label "$2" --cancel-label "$3" \
              ${4:+--default-cancel} 2>/dev/null ;;
    kdialog) kdialog --title "$TITLE" --yes-label "$2" --no-label "$3" \
               "$([ -n "${4:-}" ] && echo --warningyesno || echo --yesno)" "$(printf '%b' "$1")" 2>/dev/null ;;
    *) return 1 ;;
  esac
}
finish() {
  case $GUI in
    zenity) sleep 0.3; zenity --text-info --title "$TITLE" --width 760 --height 420 --ok-label Close --filename "$LOG" 2>/dev/null || true ;;
    kdialog) sleep 0.3; kdialog --title "$TITLE" --textbox "$LOG" 760 420 2>/dev/null || true ;;
    *) if [ -t 0 ] && [ -t 1 ]; then echo; read -r -p "Press Enter to close this window. " _ || true; fi ;;
  esac
}

# What --all deletes, per game with its size.
what_goes() {
  [ -d "$BASE/games" ] && for g in "$BASE"/games/*/; do
    [ -d "$g" ] && echo "  - $(basename "$g"): every player's saves, settings and Proton prefix ($(du -sh "$g" 2>/dev/null | cut -f1))"
  done
  echo "  - your handlers, their approvals, your game settings and the logs"
  return 0
}

all=0
[ "${1:-}" = --all ] && all=1
if [ -n "$GUI" ]; then
  ask "Remove Big Picture Co-Op?\n\nThis removes the program and its menu entry. Your saves and settings stay, unless you choose otherwise next." "Remove" "Cancel" || exit 0
  if [ -d "$BASE/games" ] || [ "$all" = 1 ]; then
    if [ "$all" = 1 ] || ask "Also delete all your Big Picture Co-Op data?\n\n$(what_goes)\n\nKeep it if you may install Big Picture Co-Op again." "Delete my data too" "Keep my data" cancel; then
      # Deleting saves: a second, explicit question; Cancel is the default button.
      if ask "Delete ALL Big Picture Co-Op data in $BASE?\n\n$(what_goes)\n\nThese saves are not in Steam Cloud. This cannot be undone." "Delete everything" "Cancel" cancel; then
        all=1
      else
        all=0
        [ "${1:-}" = --all ] && { echo "Nothing deleted."; finish; exit 1; }
      fi
    fi
  fi
elif [ "$all" = 1 ] && [ -d "$BASE" ]; then
  # --all in a terminal: say exactly what goes, and only go on after "yes" typed.
  echo "This deletes ALL Big Picture Co-Op data in $BASE:"
  what_goes
  echo "Saves in there are not in Steam Cloud. This cannot be undone."
  if [ ! -t 0 ]; then echo "Not deleted: run this in a terminal to confirm."; exit 1; fi
  read -r -p "Type yes to delete all of it: " a || a=
  if [ "$a" != yes ]; then echo "Nothing deleted."; finish; exit 1; fi
fi

# The Steam shortcut can only be removed while Steam is closed; in the windows, offer to close it.
removed_shortcut=0
if [ -f "$APP/steam-shortcut.py" ]; then
  if pgrep -x steam >/dev/null && command -v steam >/dev/null && \
     ask "Steam is running. Close it, so the Big Picture Co-Op shortcut can be removed from Steam too?" "Close Steam" "Skip"; then
    setsid steam -shutdown >/dev/null 2>&1 < /dev/null &
    i=0; while pgrep -x steam >/dev/null && [ $i -lt 60 ]; do sleep 1; i=$((i + 1)); done
  fi
  if ! pgrep -x steam >/dev/null; then
    python3 -I "$APP/steam-shortcut.py" remove "$APP" && removed_shortcut=1 || true
  fi
fi
# Only a folder that really holds the program (a wrong installed-at must not delete anything else).
if [ -x "$APP/bin/big-picture-coop" ] && [ -f "$APP/big-picture-coop.sh" ]; then rm -rf "$APP"; fi
rm -rf "$BASE/app" "$BASE/installed-at"
rm -f "${XDG_DATA_HOME:-$HOME/.local/share}/applications/big-picture-coop.desktop"
if [ "$all" = 1 ]; then
  rm -rf "$BASE"
  echo "Removed Big Picture Co-Op and all its data ($BASE)."
else
  echo "Removed the program. Your data is still in $BASE (run uninstall.sh --all to remove it too)."
fi
[ "$removed_shortcut" = 1 ] || echo "Remove the shortcut in Steam: right-click it > Manage > Remove non-Steam game from your library."
finish
