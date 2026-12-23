#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Gets the two Goldberg Steam emulator files Big Picture Co-Op needs (steam_api64.dll and steam_api.dll)
# from gbe_fork's own release on GitHub, checks the download against a fixed SHA-256, and puts just those
# two files in ~/.local/share/big-picture-coop/goldberg/. No root rights; nothing else is kept.
# Doing it by hand instead: README.md, "What you need".
set -euo pipefail

TAG=release-2026_09_27
FILE=emu-win-release-vs22.7z
SHA256=300186c34f49a9ea75b33ce2af299267cc1dad0225cf45e81a229578d4e11c85
URL="https://github.com/Detanup01/gbe_fork/releases/download/$TAG/$FILE"
GB="${XDG_DATA_HOME:-$HOME/.local/share}/big-picture-coop/goldberg"

manual() {
  echo "Get them by hand instead: download $FILE from"
  echo "  https://github.com/Detanup01/gbe_fork/releases/tag/$TAG"
  echo "unpack it, and copy release/regular/x64/steam_api64.dll and release/regular/x86/steam_api.dll to"
  echo "  $GB/"
  exit 1
}

# A 7z archive: bsdtar (libarchive, on SteamOS and most desktops) or 7-Zip.
unpack=""
for t in bsdtar 7z 7za 7zz; do command -v "$t" >/dev/null && { unpack=$t; break; }; done
[ -n "$unpack" ] || { echo "No program to unpack a .7z file here (bsdtar or 7z)."; manual; }
if command -v curl >/dev/null; then get() { curl -fL --proto '=https' --tlsv1.2 --progress-bar -o "$1" "$URL"; }
elif command -v wget >/dev/null; then get() { wget -q --show-progress --https-only -O "$1" "$URL"; }
else echo "Neither curl nor wget is installed."; manual; fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
echo "Downloading Goldberg (gbe_fork $TAG, $FILE, 13 MB) from github.com/Detanup01/gbe_fork ..."
get "$tmp/$FILE" || { echo "The download did not work."; manual; }
echo "$SHA256  $tmp/$FILE" | sha256sum -c --quiet - >/dev/null 2>&1 \
  || { echo "The download is not the expected file (SHA-256 differs), so it is not used."; manual; }

mkdir "$tmp/x"
case $unpack in
  bsdtar) bsdtar -xf "$tmp/$FILE" -C "$tmp/x" ;;
  *) "$unpack" x -y -o"$tmp/x" "$tmp/$FILE" >/dev/null ;;
esac
x64="$(find "$tmp/x" -path '*/regular/x64/steam_api64.dll' -type f | head -1)"
x86="$(find "$tmp/x" -path '*/regular/x86/steam_api.dll' -type f | head -1)"
[ -n "$x64" ] && [ -n "$x86" ] || { echo "The two files are not where expected in the archive."; manual; }
mkdir -p "$GB"
install -m 644 "$x64" "$GB/steam_api64.dll"
install -m 644 "$x86" "$GB/steam_api.dll"
echo "Goldberg is in $GB/ (steam_api64.dll and steam_api.dll)."
