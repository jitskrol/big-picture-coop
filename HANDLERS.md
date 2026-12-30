# Fixing a game that does not work out of the box

Big Picture Co-Op runs the same per-game handlers as Nucleus Co-op (from https://hub.splitscreen.me).
Those handlers were written for Windows. Most of what they ask for has a Linux equivalent, but not all,
and some games need a Linux-specific tweak. This guide is for people and for coding agents who want to
find out why a game fails and fix it, without changing the program itself.

Everything below happens in your home folder. Nothing here changes the real game install or Steam.

## Where things are

| What | Where |
|---|---|
| Your handlers (`.nc` downloads, and the folders they unpack to) | `~/.local/share/big-picture-coop/handlers/` |
| Linux add-ons that come with the program | `~/.local/share/big-picture-coop/app/handlers/*.json` (in the source: `handlers/`) |
| Your settings per game | `~/.local/share/big-picture-coop/settings.json` |
| Each player's copy of the game, Proton prefix and saves | `~/.local/share/big-picture-coop/games/<game>/p1`, `p2`, ... |
| Log of a start from Steam | `~/.local/share/big-picture-coop/launcher.log` (previous run: `launcher.log.1`) |
| Each player's game output | `~/.local/share/big-picture-coop/games/<game>/pN/log.txt` |
| Goldberg (gbe_fork) dlls | `~/.local/share/big-picture-coop/goldberg/` (also looked for in the program folder's `goldberg/`, then the program folder itself) |
| A handler's own extra files (dlls, mods, configs; `Game.Folder` in the handler) | `handlers/<handler>/<GUID>/` next to its `.js` file; shown on the game's page under Read more > Handler files |
| Nucleus' own folder (`Context.NucleusFolder`, e.g. its `utils\` tools) | `~/.local/share/big-picture-coop/` |

### Adding a file a handler needs

Some handlers expect a file they don't ship (a dll from another download, a mod, a config file). Put it
in the handler's own folder: `~/.local/share/big-picture-coop/handlers/<handler>/<GUID>/`, where `<GUID>`
is the `Game.GUID` from the handler (if no such folder exists but one named after the `.js` file does, that
one; in an unpacked `.nc` with a single subfolder, that subfolder). The game's page in the menu shows the
exact path (Read more > Handler files), and `big-picture-coop inspect <game>` lists the files it finds
there. A handler that asks for `Context.NucleusFolder + "\\utils\\..."` looks in
`~/.local/share/big-picture-coop/utils/...`.

Whenever the Windows files in that folder change (added, removed or replaced, by hand or by a new version
of the handler), the program shows them and asks again before the next start.

The command is `~/.local/share/big-picture-coop/app/bin/big-picture-coop` (or `app/target/release/big-picture-coop`
when you built it yourself). Below it is written as `big-picture-coop`.

## Step 1: see what the handler asks for

    big-picture-coop inspect <part of the game's name>

This prints the handler's notes, the files it ships (dlls that run inside the game), and every setting the
handler uses, sorted into:

- **Mapped to Linux**: done, the Linux way.
- **Not needed on Linux**: Windows-only work (window hooks, input locking, process tracking) that Big Picture
  Coop does differently. Usually harmless.
- **Not supported yet**: the game may need this. This is the first place to look.
- **Unknown**: a setting Big Picture Co-Op has never seen. Tell us about it.

## Step 2: try it without starting anything

    big-picture-coop play <game> --dry-run -v

`--dry-run` builds every player's folder, runs the handler's `Play()` and prints the commands it would
run. `-v` lists every file operation of the handler. Look for `refused:` (the handler tried to write
outside the player folders) and errors from the handler's JavaScript (with line numbers).

## Step 3: start it and read the logs

    big-picture-coop play <game> --players 2

Then read `games/<game>/p1/log.txt` and `p2/log.txt` (Wine and the game write there) and the game's own
log files inside the player's prefix (`games/<game>/pN/pfx/pfx/drive_c/users/steamuser/...`).

## Common problems and their fixes

| What you see | Likely cause | Fix |
|---|---|---|
| The second player gets "already running" or the same account | The game talks to Steam directly | Make sure the Goldberg dlls are in `goldberg/`; the handler should have `UseGoldberg` |
| Players cannot find each other | The game wants its online service | Host with "LAN", "Direct IP" or "local only" and join `127.0.0.1` (see the game's tip) |
| The game hangs at start offline | It waits for an online login | Turn "Internet access" on in the game options, or pick an offline mode in the game |
| Hosting changes a file in the real game folder | The game writes next to its program | Add the file to `copy` in the game's add-on (below) |
| Text or menus far too small on a TV | The game's own UI scale is too small | Add an `options` entry that sets its ini or Unity value (below) |
| "... is missing. This handler starts the game through it" | The handler starts a launcher (`ExecutableToLaunch` or `LauncherExe`), often from a co-op mod, and it is not there | Install the mod the handler's notes ask for, or put its files where the message says |
| A dll from the handler does not load | It needs a Windows-only feature | Check "Not supported yet" in `inspect`; report it |
| "Couldn't connect to any LuxonServer", or players cannot connect in a Photon game | The handler's own server did not start, or its config has another computer's address | Look for `handler program` and `Warning` in `launcher.log`, then `games/<game>/p1/programs/<program>-log.txt`; set the address with `program_files` in an add-on (`handlers/peak.json`) |
| Controller moves both players | The game reads every controller | Report it with the game's name; each player should only see their own |

## Fixing with a Linux add-on (no code)

A small `.json` file next to the handlers adds what the handler does not know. It is found by the game's
Steam app id, cannot run code, and only changes files inside the players' own folders. Put your own in
`~/.local/share/big-picture-coop/handlers/`; it replaces the one that came with the program.

    {
      "steam_app": "322330",
      "name": "Don't Starve Together",
      "tip": "Shown on the game's page before you play.",
      "copy": ["SomeFolder/FileTheGameWrites.json"],
      "options": [
        {
          "key": "ui_scale", "label": "UI size", "help": "Shown under the label.",
          "min": 0, "max": 25, "start": 15,
          "ini": { "file": "users/steamuser/Documents/Klei/DoNotStarveTogether/*/client.ini",
                   "section": "graphics", "keys": ["HUDSize", "CraftingMenuSize"] }
        }
      ]
    }

All fields are described in [handlers/README.md](handlers/README.md). The ones in this repository
(`handlers/*.json`) are working examples for Don't Starve Together, Hollow Knight, PEAK, Valheim and Windrose.

## Fixing the handler itself

When the add-on is not enough, change the handler's JavaScript:

1. In `~/.local/share/big-picture-coop/handlers/`, copy the unpacked folder of the game (the one with
   `handler.js`) to a new name, for example `Windrose-fixed`.
2. In the copy, delete the file `.bpcoop-source` (it ties the folder to the download).
3. Move the original `.nc` download out of the handlers folder; its unpacked folder then goes away
   by itself. Otherwise the two compete and the one with the higher version wins.
4. Edit `handler.js` in the copy. Run `big-picture-coop inspect <game>` and `play <game> --dry-run -v`
   after every change.

The game folder a handler sees (`Context.RootInstallFolder`, and the root of each player's copy) is the folder
its `ExecutableName` is in, without `BinariesFolder`, as in Nucleus. That can be a folder inside the Steam
install: `ELDEN RING/Game`, for example.

XML settings files (`Context.ChangeXmlNodeInnerTextValue`, `ChangeXmlAttributeValue`, `ChangeXmlNodeValue`): a
player who has no such file yet gets a copy of the one from the user's normal game (its Proton folder in Steam).
If there is none either, these settings are skipped, with a note, until the game has made the file.

Programs a handler starts (`Context.RunAdditionalFiles`), such as a small server: they start right before the game
of the player they are for (`1|`, `2|`, ...; `all|` for everyone; without it player 1) and stop when the game
stops. They run from a copy in `games/<game>/pN/programs/`, with Proton prefix `pfx` there and one log per
program. Only `.exe` programs without a window of their own, from the handler's files or the player's folder;
others are skipped with a warning. Administrator rights and questions in between are skipped too.

What a handler can do here: set the `Game.*` settings that `inspect` lists, and in `Game.Play` use the
`Context` functions (file copies, ini and registry edits, text replacement in files). Big Picture Co-Op
runs it in a JavaScript engine without network, only starts the programs described above, and only allows writes inside the
player's own folders, so a mistake cannot damage your real game.

## Notes for coding agents

- Do not change the real game install, the user's Steam folder or Steam's settings. Everything you need
  is in `~/.local/share/big-picture-coop/`.
- Prefer a Linux add-on (`.json`) over editing `handler.js`, and an edited copy of the handler over
  changing the program.
- Work in this order: `inspect`, `play --dry-run -v`, a real start with two players, then the logs. Say
  which of these you ran and what each showed.
- Handlers are other people's work: keep the author's name in the file and note what you changed at the
  top of `handler.js`.
- When something can only be fixed in the program itself, describe the handler setting involved (from
  `inspect`) and what the game did, and open an issue instead of working around it.
