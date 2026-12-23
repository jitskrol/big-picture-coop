---
name: Bug report
about: Something doesn't work: a game, the menu, the installer
labels: bug
---

**What happened, and what did you expect?**


**Your system**
- Steam Deck (Game Mode or Desktop Mode), or desktop Linux: distro and version
- Desktop: X11 or Wayland? GNOME, KDE, other?
- Steam installed from: your distro, Valve's installer, Flatpak, Snap

**The game**
- Game, and the handler file name (`.nc`):
- Number of players, and which controllers (or keyboard and mouse):
- Did you change the handler or add an add-on? (see HANDLERS.md)

**Logs**
Attach `~/.local/share/big-picture-coop/launcher.log` (and `launcher.log.1` from the run before).
For one player's game: `~/.local/share/big-picture-coop/games/<game>/p1/log.txt`.
They can contain your user name and folder paths; remove anything you don't want to share.
