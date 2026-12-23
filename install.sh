#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Installs Big Picture Co-Op for the current user. No root rights; nothing outside your home folder.
# It does what the manual steps in README.md do:
#   1. copy this folder's program files to ~/.local/share/big-picture-coop/app
#   2. add "Big Picture Co-Op" to your applications menu (so Steam can add it as a non-Steam game)
#   3. check which system programs it needs are there
#   4. Goldberg: copy it from an older install, or, only if you say yes, download it (get-goldberg.sh)
#   5. only if you say yes, and Steam is closed: add it to Steam with its artwork (steam-shortcut.py)
# On a desktop it asks with buttons (kdialog or zenity), so a mouse is enough: on a Steam Deck with Steam
# closed there is no on-screen keyboard. Without a desktop, or with BPCOOP_NO_GUI=1, it asks in the terminal.
set -euo pipefail

SRC="$(cd "$(dirname "$(readlink -f "$0")")" && pwd)"
DEST="${XDG_DATA_HOME:-$HOME/.local/share}/big-picture-coop/app"
APPS="${XDG_DATA_HOME:-$HOME/.local/share}/applications"

GUI=""
if [ -z "${BPCOOP_NO_GUI:-}" ] && [ -n "${DISPLAY:-}${WAYLAND_DISPLAY:-}" ]; then
  case "${XDG_CURRENT_DESKTOP:-}" in *KDE*) tools="kdialog zenity" ;; *) tools="zenity kdialog" ;; esac
  for t in $tools; do if command -v "$t" >/dev/null; then GUI=$t; break; fi; done
fi
LOG=""
if [ -n "$GUI" ]; then  # everything printed below is shown in a window at the end
  LOG="$(mktemp)"
  exec > >(tee "$LOG") 2>&1
fi
TITLE="Big Picture Co-Op"

# A question with two buttons; true for the first. In a terminal: y/n, $4 is the answer on Enter.
ask() {
  case $GUI in
    zenity) zenity --question --title "$TITLE" --width 520 --text "$1" --ok-label "$2" --cancel-label "$3" 2>/dev/null ;;
    kdialog) kdialog --title "$TITLE" --yes-label "$2" --no-label "$3" --yesno "$(printf '%b' "$1")" 2>/dev/null ;;
    *)
      [ -t 0 ] || return 1
      local a hint="[y/N]"; [ "$4" = y ] && hint="[Y/n]"
      read -r -p "$(printf '%b' "$1") $hint " a || a=n
      [ -z "$a" ] && a=$4
      [[ "$a" =~ ^[Yy] ]] ;;
  esac
}
# Runs a command while a "busy" window says what is going on.
busy() {
  local msg=$1 rc=0 w=""; shift
  case $GUI in
    zenity) { while sleep 1; do echo "# $msg"; done | zenity --progress --pulsate --no-cancel --title "$TITLE" --width 420 --text "$msg" 2>/dev/null; } & w=$! ;;
    kdialog) kdialog --title "$TITLE" --passivepopup "$msg" 8 2>/dev/null & ;;
  esac
  "$@" || rc=$?
  [ -n "$w" ] && { pkill -P "$w" 2>/dev/null; kill "$w" 2>/dev/null; } || true
  return $rc
}
# The end: in a window, everything it printed (with a Close button); in a terminal, wait for Enter.
finish() {
  case $GUI in
    zenity) sleep 0.3; zenity --text-info --title "$TITLE" --width 860 --height 620 --ok-label Close --filename "$LOG" 2>/dev/null || true ;;
    kdialog) sleep 0.3; kdialog --title "$TITLE" --textbox "$LOG" 860 620 2>/dev/null || true ;;
    *) if [ -t 0 ] && [ -t 1 ]; then echo; read -r -p "Press Enter to close this window. " _ || true; fi ;;
  esac
}
trap 'echo; echo "Installation stopped: something above went wrong."; finish' ERR
fail() { echo "$1"; finish; exit 1; }

[ "$(uname -m)" = x86_64 ] || fail "Big Picture Co-Op needs an x86_64 (64-bit PC or Steam Deck) system."
PROG="$SRC/bin/big-picture-coop"
# From a source checkout: the program you built yourself.
[ -x "$PROG" ] || PROG="$SRC/app/target/release/big-picture-coop"
[ -x "$PROG" ] || fail "The program is missing. Run this from the unpacked release folder, or build it first (cd app && cargo build --release)."

WELCOME="Welcome to Big Picture Co-Op!\n\nThis installer will copy the program to a folder on your device\nand add it to Steam. Most games will require the Goldberg emulator\nto run, which this installer can also fetch for you.\n\nApart from the Steam shortcut and the apps-menu entry, nothing\nchanges outside this folder, and no administrator access is required.\n\nIf you prefer to do a manual install, please follow the guide on\nGitHub: github.com/jitskrol/big-picture-coop\n(also in README.md next to this installer)."
# Where the program goes: the default, or a folder picked with Browse (the program goes in a
# big-picture-coop folder inside it). Players' saves, handlers and Goldberg stay in
# ~/.local/share/big-picture-coop either way.
pick_folder() {
  local start=$1
  [ -d "$start" ] || start=$HOME
  case $GUI in
    zenity) zenity --file-selection --directory --title "Install Big Picture Co-Op in..." --filename "$start/" 2>/dev/null ;;
    kdialog) kdialog --title "Install Big Picture Co-Op in..." --getexistingdirectory "$start" 2>/dev/null ;;
  esac
}
in_folder() { case $(basename "$1") in big-picture-coop|app) echo "$1" ;; *) echo "$1/big-picture-coop" ;; esac; }
choose_dest() {
  local out rc
  while :; do
    case $GUI in
      zenity)
        rc=0; out=$(zenity --entry --title "$TITLE" --width 620 --text "$WELCOME\n\nInstall to:" --entry-text "$DEST" \
                      --ok-label Install --cancel-label Cancel --extra-button "Browse..." 2>/dev/null) || rc=$?
        if [ "$out" = "Browse..." ]; then
          out=$(pick_folder "$(dirname "$DEST")") && DEST=$(in_folder "$out")
          continue
        fi
        [ "$rc" = 0 ] && [ -n "$out" ] || exit 0
        DEST=$out ;;
      kdialog)
        rc=0; kdialog --title "$TITLE" --yes-label Install --no-label "Browse..." --cancel-label Cancel \
          --yesnocancel "$(printf '%b' "$WELCOME")

Install to:
$DEST" 2>/dev/null || rc=$?
        if [ "$rc" = 1 ]; then
          out=$(pick_folder "$(dirname "$DEST")") && DEST=$(in_folder "$out")
          continue
        fi
        [ "$rc" = 0 ] || exit 0 ;;
    esac
    DEST=${DEST%/}
    case $DEST in /*) ;; "~"*) DEST="$HOME${DEST#\~}" ;; *) DEST="$HOME/$DEST" ;; esac
    if mkdir -p "$DEST" 2>/dev/null && [ -w "$DEST" ]; then return; fi
    ask "Big Picture Co-Op cannot be installed in $DEST (no permission to write there). Choose another folder?" "Choose another" "Cancel" y || exit 0
  done
}
if [ -n "$GUI" ]; then
  choose_dest
elif [ -t 0 ]; then
  printf '%b\n\n' "$WELCOME"
  read -r -p "Install to [$DEST]: " a || a=
  if [ -n "$a" ]; then DEST=${a%/}; case $DEST in "~"*) DEST="$HOME${DEST#\~}" ;; esac; fi
fi
echo "Installing Big Picture Co-Op to $DEST"
mkdir -p "$DEST/bin" "$DEST/handlers" "$DEST/assets" "$APPS"
cp "$PROG" "$DEST/bin/"
cp "$SRC/big-picture-coop.sh" "$SRC/coop-wm.py" "$SRC/steam-shortcut.py" "$SRC/get-goldberg.sh" "$SRC/uninstall.sh" "$SRC/LICENSE" "$SRC/README.md" "$SRC/HANDLERS.md" "$DEST/"
cp "$SRC"/handlers/*.json "$SRC/handlers/README.md" "$DEST/handlers/"
cp "$SRC"/assets/*.png "$DEST/assets/"
chmod u+rw,go+r "$DEST"/*.md "$DEST/LICENSE" "$DEST"/handlers/* "$DEST"/assets/*
chmod +x "$DEST/bin/big-picture-coop" "$DEST/big-picture-coop.sh" "$DEST/uninstall.sh" "$DEST/steam-shortcut.py" "$DEST/get-goldberg.sh"
DATA="${XDG_DATA_HOME:-$HOME/.local/share}/big-picture-coop"
mkdir -p "$DATA/handlers" "$DATA/goldberg"
echo "$DEST" > "$DATA/installed-at"  # where the program is, for uninstall.sh

cat > "$APPS/big-picture-coop.desktop" <<DESKTOP
[Desktop Entry]
Type=Application
Name=Big Picture Co-Op
Comment=Local split-screen co-op for Windows games
Exec="$DEST/big-picture-coop.sh"
Icon=$DEST/assets/icon-256.png
Terminal=false
Categories=Game;
DESKTOP

echo
echo "Checking what it needs from your system:"
missing=0
need() { if command -v "$1" >/dev/null; then echo "  ok       $1"; else echo "  missing  $1 ($2)"; missing=1; fi; }
need python3 "window placement and key handling"
need bwrap "the sandbox for each player (package: bubblewrap)"
# Same choice as the program makes at launch: SteamOS (Game Mode or its desktop) runs the players in a
# nested KWin window with one gamescope each; any other desktop, X11 or Wayland, gives each player a
# Xephyr screen (on Wayland through Xwayland).
if grep -qs '^ID=steamos' /etc/os-release || [ "${XDG_CURRENT_DESKTOP:-}" = gamescope ]; then
  need gamescope "one screen per player in Game Mode"
  need kwin_wayland "the window that holds the players on SteamOS"
else
  need Xephyr "one screen per player on the desktop (package: xserver-xephyr)"
fi
[ "$missing" = 0 ] || echo "Install the missing programs with your distribution's package manager."

echo
echo "Installed to $DEST."
echo

# Goldberg (each player a different Steam user). Already there, next to this installer (an older
# install kept them there), or downloaded from gbe_fork's GitHub release if you say yes.
GB="$DATA/goldberg"
have_gb=0
for f in steam_api64.dll steam_api.dll; do
  [ -f "$GB/$f" ] || { [ -f "$SRC/$f" ] && cp "$SRC/$f" "$GB/" && echo "Copied $f from $SRC to $GB/"; } || true
done
[ -f "$GB/steam_api64.dll" ] && [ -f "$GB/steam_api.dll" ] && have_gb=1
if [ "$have_gb" = 0 ] && ask "Most games need the Goldberg Steam emulator (gbe_fork), so that each player is a different Steam user.\n\nDownload it now from its GitHub release? (13 MB, checked against a fixed SHA-256)" "Download" "Not now" y; then
  if busy "Downloading Goldberg (13 MB)..." bash "$DEST/get-goldberg.sh"; then have_gb=1; fi
  echo
fi

# Steam must be closed to change its list of games. "Close Steam" asks Steam to exit (steam -shutdown).
close_steam() {
  command -v steam >/dev/null || return 0
  setsid steam -shutdown >/dev/null 2>&1 < /dev/null &
  local i=0
  while pgrep -x steam >/dev/null && [ $i -lt 60 ]; do sleep 1; i=$((i + 1)); done
}
in_steam=0
if ask "Add Big Picture Co-Op to Steam now, with its artwork?\n\nSteam has to be closed for this. You can let this installer close it." "Add to Steam" "Not now" n; then
  while pgrep -x steam >/dev/null; do
    if [ -n "$GUI" ]; then
      ask "Steam is running and has to be closed first.\n\nClose Steam now? It starts again normally later (on a Steam Deck: Return to Gaming Mode)." "Close Steam" "Skip" y || break
      busy "Closing Steam..." close_steam
    else
      echo "Steam is running. Quit it first: in Steam, the Steam menu > Exit (on a Steam Deck: in Desktop Mode)."
      read -r -p "Press Enter when Steam is closed, or type s to skip: " a || a=s
      [[ "$a" =~ ^[Ss] ]] && break
    fi
  done
  if ! pgrep -x steam >/dev/null; then
    if python3 -I "$DEST/steam-shortcut.py" add "$DEST"; then in_steam=1; else echo "Adding it to Steam did not work; see the message above."; fi
  else
    echo "Steam is still running: not added to Steam (the steps are below)."
  fi
fi

echo
echo "Next:"
if [ "$have_gb" = 1 ]; then
  echo "  1. Goldberg: done ($GB/)."
else
  echo "  1. Goldberg: run $DEST/get-goldberg.sh, or put steam_api64.dll (and steam_api.dll for"
  echo "     32-bit games) from gbe_fork in $GB/ (see README.md, \"What you need\")."
fi
echo "  2. Put handlers (.nc files from https://hub.splitscreen.me) in"
echo "     $DATA/handlers/"
if [ "$in_steam" = 1 ]; then
  echo "  3. Start Steam: Big Picture Co-Op is in your library."
else
  echo "  3. Add it to Steam: in the Steam window, Games (top menu) > Add a Non-Steam Game to My Library,"
  echo "     tick \"Big Picture Co-Op\" in the list, then Add Selected Programs."
  echo "     Not in the list? Click Browse, show all file types and pick"
  echo "     $DEST/big-picture-coop.sh"
  echo "     Artwork, if you like: $DEST/assets/"
  echo "       grid (tall) steam-portrait-600x900.png, wide steam-wide-920x430.png: right-click the game in"
  echo "       your library > Manage > Set custom artwork. Background steam-hero-1920x620.png and logo"
  echo "       steam-logo.png (empty, so Steam doesn't print the name over the title): right-click the top of its page. Icon icon-256.png: Properties."
  echo "     Or run this installer again and let it add it to Steam."
fi
finish
