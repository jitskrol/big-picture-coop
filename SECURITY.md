# Security

## Reporting a problem

Please report security problems privately through GitHub's "Report a vulnerability" button on the
Security tab of this repository, not in a public issue. Include what you ran, what happened, and the
handler or game involved. You should get an answer within a week.

## What big-picture-coop does, and what that means for you

big-picture-coop starts several copies of a Windows game through Proton, each as a different player. To do
that it runs code that does not come from this project:

- **Nucleus Co-op handlers** (`.nc` packages from the Nucleus hub) contain a JavaScript file. big-picture-coop
  runs it in an embedded QuickJS engine that has no network and cannot start programs. Its file
  operations go through big-picture-coop: it may read files (handlers read game and settings files), but it
  may write, copy to or delete only inside the players' own folders (`~/.local/share/big-picture-coop/games/...`);
  paths that lead elsewhere, also through symlinks or `..`, are refused. Packages are unpacked without
  symlinks and without paths outside their folder.
- **Windows files that a handler ships** (dlls, sometimes a program such as a small server) run with the game. big-picture-coop lists them and asks once
  before the first launch. They come from the handler's author, not from this project. Only accept
  handlers you trust.
- **The Goldberg Steam emulator** (gbe_fork) is not included. You download it yourself.
- **The games** run in a bubblewrap sandbox. It hides the other players' controllers and blocks name
  lookups (DNS) so games stay offline unless you turn internet access on for a game; the players still
  reach each other over the local network. The game can still read and write your home folder, like
  any game started from Steam. It is not a security boundary against a malicious game.

big-picture-coop itself needs no root rights, installs nothing system-wide, opens no network connections and
sends no data anywhere. It changes your real game installs and Steam settings never; it writes to
`~/.local/share/big-picture-coop` (also its log).

While players are on screen on an X11 desktop, it turns the desktop's key repeat off and back on when
they stop. If big-picture-coop is killed hard, run `xset r on` or log out and back in.
