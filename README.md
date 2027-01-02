<img width="640" height="360" alt="Big Picture Co-Op main screen" src="https://github.com/user-attachments/assets/cbfd6973-b8f3-45f1-a6fe-72d9959e542e" /><img width="640" height="360" alt="Big Picture Co-Op Options" src="https://github.com/user-attachments/assets/974c26a3-2ad7-41fb-b73a-333134aaebe5" /><img width="640" height="360" alt="Screenshot from 2026-12-30 13-29-39" src="https://github.com/user-attachments/assets/b737fe26-3a50-4d29-b3ef-e5780bfb9897" /><img width="640" height="360" alt="Screenshot from 2026-12-29 11-30-58" src="https://github.com/user-attachments/assets/7b4bcebc-5f09-48cd-97e3-3ab9f994eff4" />

# Big Picture Co-Op
Big Picture Co-Op enables certain Windows games with LAN multiplayer to run in local split screen on Linux and Steam Deck/Machine using Proton and
the Goldberg emulator. It is intended to be used through Steam's Big Picture Mode (Gaming Mode on SteamOS) with a controller to facilitate the world's 
best form of gaming: couch co-op.

**Key features:** 
1. Up to four player split screen multiplayer over two screens using a single Steam copy of the game via LAN.
2. Technically compatible with all handlers from [Nucleus Co-op](https://github.com/SplitScreen-Me/splitscreenme-nucleus) 
from [hub.splitscreen.me](https://hub.splitscreen.me), though results will vary from game to game.
3. Big Picture inspired UI that's easy to navigate with a controller on a big screen.
4. Stream from a gaming PC to a Linux device (like a docked Steam Deck) using Remote Play
5. On-screen keyboards for every player for creating characters, entering passwords, etc.  

This project is inspired by Nucleus Coop and similar projects like [PartyDeck](https://github.com/partydeck/partydeck),
which you might also want to check out. 

**Status: mostly feature complete, still testing various games** 

Verified games: Don't Starve Together (with handler add-on for UI scaling), Valheim (with handler add-on for UI scaling), 
Windrose, Left 4 Dead 2, Peak, RV There Yet, Hollow Knight (with KHMP or HollowConnect mod), Factorio, Elden Ring (with Seamless Coop mod). Tested something else? Let me know!

Tested on Steam Deck and a Wayland and X11 desktop (Zorin OS, GNOME).

## How it works
Like similar projects, Big Picture Co-Op uses the Goldberg emulator to emulate multiple instances of Steam that communicate via LAN. Supported games
must be installed through Steam and need a handler from [hub.splitscreen.me](https://hub.splitscreen.me) (a `.nc` file). Once this handler is 
copied to the installation folder (default: home/local/share/big-picture-coop/handlers) and the game is installed on Steam BPCO can be opened from 
Big Picture Mode and the game (with artwork) should show up. For streaming, see instructions below. 

It is primarily intended to be used for docked Steam Decks and Machines, but all modern (2022+) Linux distros should work. 
They will need `python3` and `bwrap` (bubblewrap). On a desktop Linux (X11 or Wayland) also `Xephyr` (package `xserver-xephyr` 
on Debian/Ubuntu, `xorg-x11-server-Xephyr` on Fedora, `xorg-server-xephyr` on Arch).

## Install
Download `big-picture-coop-VERSION-x86_64.tar.gz` and `SHA256SUMS` from the
[latest release](../../releases/latest). On the Steam Deck, do this in Desktop Mode.

### Option 1: using the automated installer

    sha256sum -c SHA256SUMS
    tar xzf big-picture-coop-*-x86_64.tar.gz
    cd big-picture-coop-*-x86_64
    ./install.sh

Or open the file explorer (Dolphin in SteamOS), extract the package, and double-click `install.sh` (choose "Execute" or "Run"). The installer will copy the program 
to your selected folder, and asks to add it to Steam as a "non-Steam game" with (hand drawn) artwork. The Goldberg emulator isn't included in
this program, but the installer can fetch it for you from [gbe_fork](https://github.com/Detanup01/gbe_fork)'s GitHub page. For security 
the installer will check it against a fixed SHA-256 checksum. You can also do this manually from [gbe_fork release 2026_09_27](https://github.com/Detanup01/gbe_fork/releases/tag/release-2026_09_27) and copy them in the folder yourself. 

### Option 2: manual install
**A) Through the terminal**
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
**B) Through file explorer (like in Windows)**
1. Go to your downloads folder, and extract the download to a folder (like home/.local/share/big-picture-coop). If you can't see .local, check "see hidden files".
2. Download the Goldberg emulator from this page: [gbe_fork release 2026_09_27](https://github.com/Detanup01/gbe_fork/releases/tag/release-2026_09_27). You should get two .DLLs called steamAPI.dll and steamAPI64.dll. Extract both to the goldberg folder in your installation directory. 

**In both cases**
4. Add it to Steam: Games > Add a Non-Steam Game to My Library > Browse. Set the file type to
   "All files", pick `~/.local/share/big-picture-coop/app/big-picture-coop.sh` (or the folder you selected), then Add Selected Programs.
   Rename the shortcut to "Big Picture Co-Op" in its Properties if you like.
   (Hidden folders such as `.local`: right-click in the file picker > Show Hidden Files, or Ctrl+H.)

5. Artwork, if you like, from `~/.local/share/big-picture-coop/app/assets/`:
   - Right-click the game in your library > Manage > Set custom artwork: `steam-portrait-600x900.png`
     (the tall card) and `steam-wide-920x430.png` (the wide card).
   - On the game's page, right-click the top banner: Set Custom Background `steam-hero-1920x620.png`,
     Set Custom Logo `steam-logo.png`
     (it is empty on purpose: the title is part of the background, and Steam would otherwise print the name over it).
   - Properties: click the empty square next to the name for the icon, `icon-256.png`.

6. Check the system programs from "How it works" above: `command -v python3 bwrap Xephyr` (on SteamOS:
   `command -v python3 bwrap gamescope kwin_wayland`) should list every one.

### Update and remove

To update, install the new version the same way; your handlers, settings and saves stay.

To remove it, run `uninstall.sh` in the program folder or double-click it. It removes the program and its menu entry, and with Steam
closed also the Steam shortcut and its artwork. Your handlers, settings and the
players' saves stay unless you choose to delete them too (`--all` in a terminal).

By hand: remove the shortcut in Steam (right-click > Manage > Remove non-Steam game from your library), then

    rm -rf ~/.local/share/big-picture-coop/app ~/.local/share/applications/big-picture-coop.desktop

and, to delete your handlers, settings and every player's saves too: `rm -rf ~/.local/share/big-picture-coop`, or do so manually via file explorer. THIS CANNOT BE UNDONE!

## Adding games
Check [hub.splitscreen.me](https://hub.splitscreen.me) or the Handlers folder in this repo for a list of supported games. Download the handler and copy it to 
`~/.local/share/big-picture-coop/handlers/` (handlers in the program folder are removed when you uninstall). Read the instructions if additional files are required. These go in `handlers/<handler-name>/<game-id>/`, where the game ID is usually the game's name; the game's page in the menu shows the exact folder (Read more > Handler files).

Many Nucleus handlers will work out of the box, but some titles require additional tweaking to run on Linux. In the Handlers folder on this repo there are add-ons that you can copy in the handler folder 
besides the Nucleus handler. 

Then download the game through steam. Use compatibility > force compatibility > a recent Proton version to force Steam to download the Windows version of the game. It should now turn up when you next launch BPCO. I will list games that are verified to work on at least one machine in the header of this README. Let me know if you verify a different game. Also let me know if something doesn't work - I can't make any guarantees, especially for game that require mods to even support co-op, but it may be possible that a future update will support them. 

## Playing

Start "Big Picture Co-Op" from Steam. Pick a game, a screen layout, assign controllers, and press Play. 

Each handler will include a short manual with tips how to load a game. Some may be specific to Windows and include
additional steps that may or may not work on Linux. Games with an add-on in this repo's handlers/ folder are tested with the handler from the hub. 

It may take a while for each instance to start, and it's generally best to wait for each player to be loaded in 
before starting a server. Then, one player can host a LAN game. Once this game is loaded, other players should be able to see it. 

Each game has its own settings screen where handlers adjusted for this tool can make additional adjustments and Steam launch options 
can be configured. For example, the handlers for Don't Starve Together and Valheim allow the player HUD to be scaled up further
than normal settings allow, to compensate for the smaller screen. These settings are game-specific, however, and require tweaks to the handler.

Controls
- **Both sticks pressed** (held for 0.4 s) opens the on-screen keyboard (can be changed in Options)
- **Select + Start** held for 2 seconds, or **Ctrl+Q**, closes every player.
- Keyboard and mouse: keyboard control follows the mouse, **Ctrl+Tab** cycles between players. 
- A handler that brings its own Windows files (dlls) lists them and asks before the first launch, and again whenever those files change.

If a game does not work, see [HANDLERS.md](HANDLERS.md): how to find out why and fix it with a small
add-on file or an edited copy of the handler. The add-ons that come with this project are in
[handlers/](handlers/).

## Steam Remote Play
BPCO supports Steam Remote play to allow streaming from a gaming PC to a device in your living room. This is intended for running heavier games
that your docked device (like a Steam Deck) would struggle to run multiple instances of simultaneously. 

Add BPCO to the same Steam account as is logged in on your device. With Steam running on both machines, BPCO should turn up under "non-steam games"
on the device with "Stream from [GAMING PC]" instead of the regular play button. If BPCO is also installed on the device you may see two versions. 
The version you can stream will be the one without artwork. This requires a fast connection, ideally with both machines connected to an Ethernet cable. 

Controllers can connect to the docked device as usual, BPCO will forward them to the streaming PC. They will show up labelled "Steam Controller 1-4", regardless 
of the type of controller, so assign them to the correct player to be sure. 

Known limitation: turning on internet access under game options (off by default) may cause a black screen. 

## Limitations
-The Goldberg emulator only works on games that support LAN multiplayer. Games with online only multiplayer 
  may still work, but will require separate accounts. Instances can be given internet access via settings. 

-Each game needs a handler. The talented folks at hub.splitscreen.me have created hundreds for Windows machines,
 and are still adding more. While some will work out of the box on Linux, many will not. Instructions for how to create or
 adjust handlers that can be followed by humans or AI agents are included in this repo. If you want a handler for a game
 that doesn't exist yet, support the Nucleus Coop team. Better yet, do so anyways. 

-UIs will be small. This is sadly unavoidable, especially on smaller screens. Some games allow the UI to be scaled dynamically,
 which can then be included in the handler. But otherwise you may need to sit a little closer to your TV. 

-Saves are stored by this program for each player. So no Steam cloud saves, and no continuing a single-player game: all players will need 
to start a new playthrough. If you want to continue a co-op session in single player, start as that player in a multi-screen setup 
and close the other instance. 

## Disclosure
This program is provided as-is and was developed primarily as a learning experience for agentic engineering. Use entirely at your own risk. 
The Goldberg emulator (not included in this repo) emulates Steam, so even if this program is intended to be used with legal Steam games, downloading it may be considered 
a circumvention of DRM. Use only if you are aware of any possible consequences and are prepared to accept them yourself. 

## How it works under the hood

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
