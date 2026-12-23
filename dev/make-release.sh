#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds the release archive in dist/: big-picture-coop-VERSION-x86_64.tar.gz and SHA256SUMS.
set -euo pipefail
ROOT="$(cd "$(dirname "$(readlink -f "$0")")/.." && pwd)"
cd "$ROOT/app"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
cargo test --release --locked
cargo build --release --locked
NAME="big-picture-coop-$VERSION-x86_64"
STAGE="$ROOT/dist/$NAME"
rm -rf "$STAGE" "$ROOT/dist/$NAME.tar.gz"
mkdir -p "$STAGE/bin" "$STAGE/handlers"
cp target/release/big-picture-coop "$STAGE/bin/"
strip "$STAGE/bin/big-picture-coop" 2>/dev/null || true
cd "$ROOT"
mkdir -p "$STAGE/assets"
cp assets/*.png "$STAGE/assets/"
cp big-picture-coop.sh coop-wm.py steam-shortcut.py get-goldberg.sh install.sh uninstall.sh LICENSE README.md HANDLERS.md SECURITY.md "$STAGE/"
cp handlers/*.json handlers/README.md "$STAGE/handlers/"
# Same bytes for the same sources: fixed owner, order and times.
tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-0}" \
    -C "$ROOT/dist" -czf "$ROOT/dist/$NAME.tar.gz" "$NAME"
(cd "$ROOT/dist" && sha256sum "$NAME.tar.gz" > SHA256SUMS && cat SHA256SUMS)
