# Handlers and Linux add-ons

## Adding a game

1. Go to https://hub.splitscreen.me, find your game and download its handler.
2. Put the downloaded file (`.nc` or `.zip`) in `~/.local/share/big-picture-coop/handlers/`. No need to
   unpack it. (Running from the source folder, this `handlers` folder works too.)
3. Start Big Picture Co-Op: the game is in the list. (`big-picture-coop list` shows it in a terminal.)

To update a handler, put the newer file there too; the newest version is used. To remove a game,
delete its file. An unpacked handler (a folder with `handler.js`, or a single `.js` file) works too.
When a game does not work, see [HANDLERS.md](../HANDLERS.md).

## Linux add-ons (`.json`)

The `.json` files add what big-picture-coop knows about a game on top of its Nucleus handler: a tip shown
before playing, and extra options for the game options screen. One file per game, found by Steam app
id; one in `~/.local/share/big-picture-coop/handlers/` replaces the one that comes with the program. They cannot run code: an option changes a key in one of the game's own ini files or a
Unity setting inside the players' folders, or adds launch arguments, and `widescreen` changes one number
in the players' own copy of a game file. `program_files` changes text files of a program that the handler starts. Example: `dont-starve-together.json`.

| Field | Meaning |
|---|---|
| `steam_app` | Steam app id of the game |
| `tip` | Shown on the game's page |
| `copy` | Files of the game (path or name) every player gets a copy of, because the game writes to them |
| `widescreen` | For a game locked to 16:9: in each player's copy of `file`, that number (as a 4-byte float) becomes the shape of the player's area. Only for areas wider than 16:9. `unless`: bytes (hex) that mark a game version to leave alone. `option`: only with this value of the handler's own option, such as `{"Pillar": "Yes"}`. Example: `hollow-knight.json` |
| `program_files` | For a program the handler starts (`Context.RunAdditionalFiles`): in the player's copy of `file` (next to the program), on every line with both, what is between `after` and `until` becomes `value`. Without `until`: up to the end of the line. `{lan_ip}` is this device's own network address (127.0.0.1 without a network). Example: `peak.json` |
| `options[].key` | Name for the command line: `--set key=value` |
| `options[].label`, `help` | Shown in the options screen |
| `options[].min`, `max`, `step`, `start` | A whole number; `start` is the first value when it is switched on |
| `options[].choices` | Instead of a number: a list of values to choose from |
| `options[].ini` | `file` (below the player's `drive_c`, `*` for one folder name), `section`, `keys` |
| `options[].unity_float` | For Unity games: `name` of the PlayerPrefs value, `under` (registry key above the game's own), `divide` (100 for a percentage) |
| `options[].args` | Launch arguments, with `{value}` for the chosen value |
