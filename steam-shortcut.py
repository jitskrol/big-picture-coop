#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Adds Big Picture Co-Op to Steam as a non-Steam game, with its artwork, or removes it again.

    steam-shortcut.py add    APP_FOLDER     the folder with big-picture-coop.sh and assets/
    steam-shortcut.py remove APP_FOLDER

Steam must be closed: it keeps its shortcut list in memory and writes it back when it exits.
Only the most recently logged-in Steam user is changed. Before shortcuts.vdf is changed, a copy is
saved next to it (shortcuts.vdf.bak-DATE). Other shortcuts are kept as they are.
For testing: --steam-root DIR uses another Steam folder (a copy) and skips the "Steam is closed" check.
"""
import os, re, shutil, struct, subprocess, sys, time, zlib

NAME = "Big Picture Co-Op"
SCRIPT = "big-picture-coop.sh"
ART = {"p.png": "steam-portrait-600x900.png", ".png": "steam-wide-920x430.png",
       "_hero.png": "steam-hero-1920x620.png", "_logo.png": "steam-logo.png"}

# Binary VDF: a map is a list of (type, key, value); 0 map, 1 string, 2 int32, 3 float, 7 uint64, 8 end.
def parse(buf, i=0):
    out = []
    while True:
        t = buf[i]; i += 1
        if t == 8:
            return out, i
        end = buf.index(b"\0", i); key = buf[i:end].decode("utf-8", "surrogateescape"); i = end + 1
        if t == 0:
            val, i = parse(buf, i)
        elif t == 1:
            end = buf.index(b"\0", i); val = buf[i:end].decode("utf-8", "surrogateescape"); i = end + 1
        elif t in (2, 3):
            val = buf[i:i + 4]; i += 4
        elif t == 7:
            val = buf[i:i + 8]; i += 8
        else:
            raise ValueError(f"unknown field type {t} in shortcuts.vdf")
        out.append((t, key, val))

def write(items):
    b = bytearray()
    for t, key, val in items:
        b += bytes([t]) + key.encode("utf-8", "surrogateescape") + b"\0"
        if t == 0:
            b += write(val)
        elif t == 1:
            b += val.encode("utf-8", "surrogateescape") + b"\0"
        else:
            b += val
    return bytes(b + b"\x08")

def get(items, key, default=None):
    return next((v for t, k, v in items if k.lower() == key.lower()), default)

def steam_root():
    for p in ["~/.local/share/Steam", "~/.steam/steam", "~/.var/app/com.valvesoftware.Steam/.local/share/Steam"]:
        p = os.path.realpath(os.path.expanduser(p))
        if os.path.isdir(os.path.join(p, "userdata")):
            return p
    sys.exit("Steam was not found (no userdata folder). Start Steam and log in once first.")

def user_dir(root):
    """The Steam user to add it for: the one Steam logs in as. loginusers.vdf marks it with MostRecent
    on most systems; SteamOS leaves that out, then AutoLogin, then the latest login (timestamp). Last
    resort: the user folder Steam wrote to most recently."""
    users = [d for d in os.listdir(os.path.join(root, "userdata")) if d.isdigit() and d != "0"]
    if not users:
        sys.exit("Steam has no user yet: start Steam and log in once, then run this again.")
    try:
        text = open(os.path.join(root, "config", "loginusers.vdf"), encoding="utf-8", errors="replace").read()
        known = []
        for sid, body in re.findall(r'"(\d{17})"\s*\{([^}]*)\}', text):
            acc = str(int(sid) - 76561197960265728)
            if acc not in users:
                continue
            val = lambda k: (re.search(r'"%s"\s*"([^"]*)"' % k, body, re.I) or [None, ""])[1]
            ts = int(val("timestamp")) if val("timestamp").isdigit() else 0
            known.append((val("MostRecent") == "1", val("AutoLogin") == "1", ts, acc))
        if known:
            return os.path.join(root, "userdata", max(known)[3])
    except OSError:
        pass
    def written(u):
        c = os.path.join(root, "userdata", u, "config")
        return max((os.path.getmtime(os.path.join(c, f)) for f in os.listdir(c)), default=0) if os.path.isdir(c) else 0
    return os.path.join(root, "userdata", max(users, key=written))

def steam_running():
    return subprocess.run(["pgrep", "-x", "steam"], stdout=subprocess.DEVNULL).returncode == 0

def main():
    args = sys.argv[1:]
    root = os.environ.get("BPCOOP_STEAM_ROOT") or None  # for tests, like --steam-root
    if "--steam-root" in args:
        i = args.index("--steam-root"); root = os.path.abspath(args[i + 1]); del args[i:i + 2]
    if len(args) != 2 or args[0] not in ("add", "remove"):
        sys.exit(__doc__)
    action, app = args[0], os.path.abspath(args[1])
    if root is None:
        if steam_running():
            sys.exit("Steam is running. Quit Steam first (Steam menu > Exit), then try again.")
        root = steam_root()
    user = user_dir(root)
    cfg = os.path.join(user, "config"); grid = os.path.join(cfg, "grid")
    vdf = os.path.join(cfg, "shortcuts.vdf")

    items = [(0, "shortcuts", [])]
    if os.path.exists(vdf):
        data = open(vdf, "rb").read()
        items, _ = parse(data)
        if write(items) != data:  # never write back what we could not read exactly
            sys.exit("shortcuts.vdf has a layout this tool does not know; nothing was changed.")
    shortcuts = get(items, "shortcuts")
    if shortcuts is None:
        sys.exit("shortcuts.vdf has no shortcut list; nothing was changed.")
    exe = f'"{os.path.join(app, SCRIPT)}"'
    # This install's own shortcut; a Big Picture Co-Op shortcut to another folder is another install's
    # (or this one's before it moved: add takes that one over).
    ours = [e for e in shortcuts if e[0] == 0 and get(e[2], "Exe", "") == exe]
    moved = [e for e in shortcuts if e[0] == 0 and e not in ours
             and get(e[2], "Exe", "").strip('"').endswith("/" + SCRIPT)
             and not os.path.exists(get(e[2], "Exe", "").strip('"'))]
    if action == "remove":
        if not ours:
            print("Big Picture Co-Op is not in Steam's shortcut list; nothing to remove.")
            return
        for e in ours:
            appid = struct.unpack("<I", get(e[2], "appid"))[0]
            for suffix in ART:
                p = os.path.join(grid, f"{appid}{suffix}")
                if os.path.exists(p):
                    os.remove(p)
        kept = [e for e in shortcuts if e not in ours]
        shortcuts[:] = [(0, str(n), e[2]) for n, e in enumerate(kept)]
    else:
        if not ours and moved:
            # The program was installed elsewhere before and is gone from there: point that shortcut
            # here (same id, so its artwork and play time stay).
            e = moved[0]
            fix = {"exe": exe, "startdir": f'"{app}/"', "icon": os.path.join(app, "assets", "icon-256.png")}
            e[2][:] = [(t, k, fix.get(k.lower(), v)) for t, k, v in e[2]]
            appid = struct.unpack("<I", get(e[2], "appid"))[0]
            print(f"{NAME} was in Steam from another folder; the shortcut now starts it from {app}.")
        elif ours:
            appid = struct.unpack("<I", get(ours[0][2], "appid"))[0]
        else:
            # The id Steam itself gives a non-Steam game, so its artwork files are found.
            appid = (zlib.crc32((exe + NAME).encode()) & 0xffffffff) | 0x80000000
            i32 = lambda n: struct.pack("<I", n)
            entry = [(2, "appid", i32(appid)), (1, "AppName", NAME), (1, "Exe", exe),
                     (1, "StartDir", f'"{app}/"'), (1, "icon", os.path.join(app, "assets", "icon-256.png")),
                     (1, "ShortcutPath", ""), (1, "LaunchOptions", ""), (2, "IsHidden", i32(0)),
                     (2, "AllowDesktopConfig", i32(1)), (2, "AllowOverlay", i32(1)), (2, "OpenVR", i32(0)),
                     (2, "Devkit", i32(0)), (1, "DevkitGameID", ""), (2, "DevkitOverrideAppID", i32(0)),
                     (2, "LastPlayTime", i32(0)), (1, "FlatpakAppID", ""), (1, "sortas", ""), (0, "tags", [])]
            shortcuts.append((0, str(len(shortcuts)), entry))
        os.makedirs(grid, exist_ok=True)
        for suffix, src in ART.items():
            shutil.copyfile(os.path.join(app, "assets", src), os.path.join(grid, f"{appid}{suffix}"))
        if ours:
            print(f"{NAME} was already in Steam; its artwork is updated, the shortcut list is unchanged.")
            return

    os.makedirs(cfg, exist_ok=True)
    if os.path.exists(vdf):
        backup = f"{vdf}.bak-{time.strftime('%Y%m%d-%H%M%S')}"
        n = 1
        while os.path.exists(backup):  # never replace an earlier copy
            n += 1; backup = f"{vdf}.bak-{time.strftime('%Y%m%d-%H%M%S')}-{n}"
        shutil.copy2(vdf, backup)
        print(f"Saved a copy of Steam's shortcut list: {backup}")
    tmp = vdf + ".tmp"
    with open(tmp, "wb") as f:
        f.write(write(items))
    os.replace(tmp, vdf)
    print(f"{NAME} {'removed from' if action == 'remove' else 'added to'} Steam for user {os.path.basename(user)}.")

if __name__ == "__main__":
    main()
