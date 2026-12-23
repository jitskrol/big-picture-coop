# Big Picture Co-Op

Local split-screen co-op for Windows games on Linux and the Steam Deck. Several players each get their own
copy of the game on one screen (or two), each with their own controller, started from Steam as one
non-Steam game with a menu made for a controller.

It runs the per-game handlers of [Nucleus Co-op](https://github.com/SplitScreen-Me/splitscreenme-nucleus)
from [hub.splitscreen.me](https://hub.splitscreen.me), through Proton.

**Status: early test version.** Tested with Don't Starve Together, Valheim, Windrose and Left 4 Dead 2 on a
Steam Deck (Game Mode) and an X11 desktop (Zorin OS, GNOME).

## What you need

- An x86_64 Linux system or a Steam Deck, with Steam and Proton. Tested on SteamOS (Steam Deck) and on
  Zorin OS (Ubuntu-based) with an X11 desktop. Other distros should work but are untested so far.
  - The release archive runs on distros with glibc 2.35 or newer (about 2022 onwards: Ubuntu 22.04,
    Debian 12, Fedora 36, current Arch or openSUSE Tumbleweed). A build of your own needs the glibc of
    the system it was built on.
  - Steam itself must be the normal package (from your distro or Valve's installer). Steam from Flatpak
    or Snap is not supported for now: games started from it run in a sandbox without bwrap and Xephyr.
  - Wayland desktops (other than SteamOS) are not tested yet; if co-op misbehaves there, log in to an
    X11 (Xorg) session.
- The game, installed in Steam.
- The game's handler: download it from [hub.splitscreen.me](https://hub.splitscreen.me) (a `.nc` file).
- The Goldberg Steam emulator (gbe_fork). It lets each player be a different Steam user. The install
  script can download it for you (see below). By hand: from the
  [gbe_fork releases](https://github.com/Detanup01/gbe_fork/releases/latest) download
  `emu-win-release-vs22.7z` (tested with release 2026_09_27) and unpack it (any archive tool that opens
  7z). You need two files from it:
  - `release/regular/x64/steam_api64.dll`
  - `release/regular/x86/steam_api.dll` (for 32-bit games such as Left 4 Dead 2)
- System programs: `python3` and `bwrap` (bubblewrap). On a desktop Linux (X11 or Wayland) also `Xephyr`
  (package `xserver-xephyr` on Debian/Ubuntu, `xorg-x11-server-Xephyr` on Fedora, `xorg-server-xephyr`
  on Arch). SteamOS already has everything.

## Install

Download `big-picture-coop-VERSION-x86_64.tar.gz` and `SHA256SUMS` from the
[latest release](../../releases/latest). On the Steam Deck, do this in Desktop Mode.

### With the install script

    sha256sum -c SHA256SUMS
    tar xzf big-picture-coop-*-x86_64.tar.gz
    cd big-picture-coop-*-x86_64
    ./install.sh

Or double-click `install.sh` (choose "Execute" or "Run"): on a desktop it asks everything with buttons, so
a mouse is enough. That matters on a Steam Deck: in Desktop Mode with Steam closed there is no on-screen
keyboard, but the right trackpad and R2 still work as mouse and click. At the end a window shows what it
did. From a source checkout it installs the program you built.

The script is short: read it first if you like. It copies the program to
`~/.local/share/big-picture-coop/app` (or a folder you pick with Browse), adds "Big Picture Co-Op" to your applications menu, and checks
the system programs above. It needs no root rights and changes nothing outside your home folder.

If Goldberg isn't there yet, it asks whether to download it. `get-goldberg.sh` then downloads
`emu-win-release-vs22.7z` of gbe_fork release 2026_09_27 from gbe_fork's GitHub page, checks it against a
fixed SHA-256 (in the script), and keeps only the two dlls, in `~/.local/share/big-picture-coop/goldberg/`.
It needs `bsdtar` or `7z` to unpack (SteamOS has both). You can run `get-goldberg.sh` again on its own later.

At the end it asks whether to add Big Picture Co-Op to Steam with its artwork. Steam has to be closed for
that: the installer offers to close it for you (on a Steam Deck: do this in Desktop Mode; afterwards,
Return to Gaming Mode starts Steam again). It changes only Steam's list of
non-Steam games (`userdata/<you>/config/shortcuts.vdf`, after saving a copy next to it) and puts the
artwork in `config/grid/`. Answer no, and you add it by hand as below.

### By hand

Everything the script does, step by step. Nothing here needs root rights. On a Steam Deck, do it in
Desktop Mode with Steam running, so Steam's on-screen keyboard works (Steam + X opens it).

1. Check the download and unpack it:

       sha256sum -c SHA256SUMS
       tar xzf big-picture-coop-*-x86_64.tar.gz

   `sha256sum -c` must print `OK` for the archive.

2. Make the folders and copy the program:

       mkdir -p ~/.local/share/big-picture-coop/{app,handlers,goldberg}
       cp -r big-picture-coop-*-x86_64/. ~/.local/share/big-picture-coop/app/

3. Goldberg: download `emu-win-release-vs22.7z` from
   [gbe_fork release 2026_09_27](https://github.com/Detanup01/gbe_fork/releases/tag/release-2026_09_27)
   and check it:

       sha256sum emu-win-release-vs22.7z

   It must print `300186c34f49a9ea75b33ce2af299267cc1dad0225cf45e81a229578d4e11c85`. Unpack it (any archive
   tool that opens 7z; in a terminal `bsdtar -xf emu-win-release-vs22.7z` or `7z x emu-win-release-vs22.7z`)
   and copy the two dlls:

       cp release/regular/x64/steam_api64.dll release/regular/x86/steam_api.dll ~/.local/share/big-picture-coop/goldberg/

4. Add it to Steam: Games > Add a Non-Steam Game to My Library > Browse. Set the file type to
   "All files", pick `~/.local/share/big-picture-coop/app/big-picture-coop.sh`, then Add Selected Programs.
   Rename the shortcut to "Big Picture Co-Op" in its Properties if you like.
   (Hidden folders such as `.local`: right-click in the file picker > Show Hidden Files, or Ctrl+H.)

5. Artwork, if you like, from `~/.local/share/big-picture-coop/app/assets/`:
   - Right-click the game in your library > Manage > Set custom artwork: `steam-portrait-600x900.png`
     (the tall card) and `steam-wide-920x430.png` (the wide card).
   - On the game's page, right-click the top banner: Set Custom Background `steam-hero-1920x620.png`,
     Set Custom Logo `steam-logo.png`
     (it is empty on purpose: the title is part of the background, and Steam would otherwise print the name over it).
   - Properties: click the empty square next to the name for the icon, `icon-256.png`.

6. Check the system programs from "What you need": `command -v python3 bwrap Xephyr` (on SteamOS:
   `command -v python3 bwrap gamescope kwin_wayland`) should list every one.

### Then, either way

1. Put the handlers (`.nc` files) in `~/.local/share/big-picture-coop/handlers/`. They are unpacked by
   themselves.
2. With the install script, if you answered no to adding it to Steam: add it as in step 4 of "By hand"
   (the installer also put it in your applications menu, so it may already be in Steam's list: tick
   "Big Picture Co-Op", Add Selected Programs). Artwork as in step 5.
3. Steam Deck: go back to Game Mode and start Big Picture Co-Op from your library.

### Update and remove

To update, install the new version the same way; your handlers, settings and saves stay.

To remove it, run `uninstall.sh` in the program folder (`~/.local/share/big-picture-coop/app/` unless
you picked another one), or double-click it. It removes the program and its menu entry, and with Steam
closed (it offers to close it) also the Steam shortcut and its artwork. Your handlers, settings and the
players' saves stay unless you choose to delete them too (`--all` in a terminal).

By hand: remove the shortcut in Steam (right-click > Manage > Remove non-Steam game from your library), then

    rm -rf ~/.local/share/big-picture-coop/app ~/.local/share/applications/big-picture-coop.desktop

and, to delete your handlers, settings and every player's saves too (not in Steam Cloud, cannot be
undone): `rm -rf ~/.local/share/big-picture-coop`.

## Playing

Start "Big Picture Co-Op" from Steam. Pick a game, a screen layout and who plays with which controller
(press A on a controller, or Enter for keyboard and mouse), then Play. The game's page shows tips for
that game, and its options screen has settings such as the UI size.

- **Both sticks pressed** (held for 0.4 s) opens Steam's on-screen keyboard for that player.
- **Select + Start** held for 2 seconds, or **Ctrl+Q**, closes every player.
- Keyboard and mouse: the player whose screen the mouse is over gets the keyboard; **Ctrl+Tab** moves
  them to the next player.
- A handler that brings its own Windows files (dlls) lists them and asks once before the first launch.

If a game does not work, see [HANDLERS.md](HANDLERS.md): how to find out why and fix it with a small
add-on file or an edited copy of the handler. The add-ons that come with this project are in
[handlers/](handlers/).

## How it works

Each player gets a linked copy of the game folder (the real install is never changed), Goldberg with its
own Steam identity, its own Proton prefix, and a sandbox (bubblewrap) that only shows that player's
controller. The handler's `Play()` runs for every player and may only write inside that player's
folders. On an X11 desktop each player gets their own X screen (Xephyr); on the Steam Deck everything
runs in a nested KWin window with one gamescope per player.

What it trusts and what it does not is described in [SECURITY.md](SECURITY.md).

## Building from source

You need Rust (from [rustup.rs](https://rustup.rs)).

    git clone https://github.com/jitskrol/big-picture-coop
    cd big-picture-coop/app
    cargo build --release
    cd ..
    ./big-picture-coop.sh            # the menu; add this file to Steam as a non-Steam game

`dev/make-release.sh` builds the same archive as a release (in `dist/`). Without the menu:

    ./big-picture-coop.sh list                       # the games it found
    ./big-picture-coop.sh inspect starve             # what the handler asks for, what is mapped
    ./big-picture-coop.sh play starve --layout top-bottom --pads 360,wireless --dry-run

`./big-picture-coop.sh help` lists every option.

## Credits

- [Nucleus Co-op](https://github.com/SplitScreen-Me/splitscreenme-nucleus) and the authors of its handlers
  on hub.splitscreen.me: the handlers do the per-game work. Each handler's author is shown by `inspect`.
- [gbe_fork](https://github.com/Detanup01/gbe_fork), the Goldberg Steam emulator.
- [QuickJS](https://bellard.org/quickjs/) through [rquickjs](https://github.com/DelSkayn/rquickjs),
  Proton, gamescope, KWin, Xephyr and bubblewrap.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE). Handlers and gbe_fork are not part of this project and keep their
own terms.
