#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""X11 helper for big-picture-coop. Python 3 standard library only (ctypes + libX11).

1. Global stop hotkey: Ctrl+Q anywhere sends SIGTERM to the launcher script.
2. Window placement: every top-level window that belongs to a player's processes
   loses its window manager frame and is kept at that player's rectangle.
   Works for any game, not only Don't Starve Together.

3. Controller quit combo: holding Select+Start (Back+Start, View+Menu, ...) for 2 seconds
   on any player's controller (--pad PLAYER:/dev/input/eventN) does the same as Ctrl+Q.
4. Keyboard: the player whose area the mouse pointer is over gets the keyboard; Ctrl+Tab
   moves keyboard and pointer to the next player. With --keyboard-follows-pads (everyone has a
   controller) it also goes to the player who uses their controller: Steam's on-screen keyboard
   types into the window that has it.
5. Mouse look: while a game on its own X screen (Xephyr) holds the mouse, see MouseLook.

Usage: coop-wm.py --script-pid PID --players-file FILE [--pad DEV ...] [--no-hotkey]
       coop-wm.py --print-size      (print the X screen size as WxH and exit)
       coop-wm.py --print-monitors  (print X Y W H of every monitor, the primary first, and exit)
FILE holds one line per started player: N X Y W H [L T R B [DISPLAY]] (re-read while running).
The optional L T R B are margins of the window to keep hidden around the W x H area, and
DISPLAY the player's own X server (Xephyr), whose main window is kept at 0,0 W x H.
Player processes are recognised by COOP_PLAYER=N in their environment.
"""
import argparse, ctypes, ctypes.util, os, select, signal, struct, sys, threading, time
from ctypes import (POINTER, Structure, byref, c_char_p, c_int, c_long, c_uint,
                    c_ulong, c_void_p, c_ubyte)

Window = Atom = c_ulong


class XKeyEvent(Structure):
    _fields_ = [("type", c_int), ("serial", c_ulong), ("send_event", c_int),
                ("display", c_void_p), ("window", Window), ("root", Window),
                ("subwindow", Window), ("time", c_ulong), ("x", c_int), ("y", c_int),
                ("x_root", c_int), ("y_root", c_int), ("state", c_uint),
                ("keycode", c_uint), ("same_screen", c_int)]


class XClientMessageEvent(Structure):
    _fields_ = [("type", c_int), ("serial", c_ulong), ("send_event", c_int),
                ("display", c_void_p), ("window", Window), ("message_type", Atom),
                ("format", c_int), ("data", c_long * 5)]


class XEvent(ctypes.Union):
    _fields_ = [("type", c_int), ("xkey", XKeyEvent), ("xclient", XClientMessageEvent),
                ("pad", c_long * 24)]


class XWindowAttributes(Structure):
    _fields_ = [("x", c_int), ("y", c_int), ("width", c_int), ("height", c_int),
                ("border_width", c_int), ("depth", c_int), ("visual", c_void_p),
                ("root", Window), ("c_class", c_int), ("bit_gravity", c_int),
                ("win_gravity", c_int), ("backing_store", c_int),
                ("backing_planes", c_ulong), ("backing_pixel", c_ulong),
                ("save_under", c_int), ("colormap", c_ulong),
                ("map_installed", c_int), ("map_state", c_int),
                ("all_event_masks", c_long), ("your_event_mask", c_long),
                ("do_not_propagate_mask", c_long), ("override_redirect", c_int),
                ("screen", c_void_p)]


KeyPress = 2
ShiftMask, LockMask, ControlMask, Mod2Mask = 1, 2, 4, 16
GrabModeAsync = 1
XA_ATOM, XA_CARDINAL, XA_WINDOW = 4, 6, 33
PropModeReplace = 0
IsViewable = 2

libname = ctypes.util.find_library("X11") or "libX11.so.6"
x = ctypes.CDLL(libname)
x.XOpenDisplay.restype = c_void_p
x.XOpenDisplay.argtypes = [c_char_p]
x.XDefaultRootWindow.restype = Window
x.XDefaultRootWindow.argtypes = [c_void_p]
x.XInternAtom.restype = Atom
x.XInternAtom.argtypes = [c_void_p, c_char_p, c_int]
x.XFetchName.argtypes = [c_void_p, Window, POINTER(c_char_p)]
x.XKeysymToKeycode.restype = c_ubyte
x.XKeysymToKeycode.argtypes = [c_void_p, c_ulong]
x.XStringToKeysym.restype = c_ulong
x.XStringToKeysym.argtypes = [c_char_p]
x.XGrabKey.argtypes = [c_void_p, c_int, c_uint, Window, c_int, c_int, c_int]
x.XPending.argtypes = [c_void_p]
x.XNextEvent.argtypes = [c_void_p, POINTER(XEvent)]
x.XGetWindowProperty.argtypes = [c_void_p, Window, Atom, c_long, c_long, c_int, Atom,
                                 POINTER(Atom), POINTER(c_int), POINTER(c_ulong),
                                 POINTER(c_ulong), POINTER(c_void_p)]
x.XChangeProperty.argtypes = [c_void_p, Window, Atom, Atom, c_int, c_int, c_void_p, c_int]
x.XDeleteProperty.argtypes = [c_void_p, Window, Atom]
x.XFree.argtypes = [c_void_p]
x.XGetWindowAttributes.argtypes = [c_void_p, Window, POINTER(XWindowAttributes)]
x.XTranslateCoordinates.argtypes = [c_void_p, Window, Window, c_int, c_int,
                                    POINTER(c_int), POINTER(c_int), POINTER(Window)]
x.XMoveResizeWindow.argtypes = [c_void_p, Window, c_int, c_int, c_uint, c_uint]
x.XRaiseWindow.argtypes = [c_void_p, Window]
x.XSetInputFocus.argtypes = [c_void_p, Window, c_int, c_ulong]
x.XGetInputFocus.argtypes = [c_void_p, POINTER(Window), POINTER(c_int)]
x.XQueryPointer.argtypes = [c_void_p, Window, POINTER(Window), POINTER(Window), POINTER(c_int),
                            POINTER(c_int), POINTER(c_int), POINTER(c_int), POINTER(c_uint)]
x.XQueryKeymap.argtypes = [c_void_p, c_char_p]
x.XWarpPointer.argtypes = [c_void_p, Window, Window, c_int, c_int, c_uint, c_uint, c_int, c_int]
x.XFlush.argtypes = [c_void_p]
x.XSync.argtypes = [c_void_p, c_int]
x.XSelectInput.argtypes = [c_void_p, Window, c_long]
x.XQueryTree.argtypes = [c_void_p, Window, POINTER(Window), POINTER(Window),
                         POINTER(POINTER(Window)), POINTER(c_uint)]
x.XCreateSimpleWindow.restype = Window
x.XCreateSimpleWindow.argtypes = [c_void_p, Window, c_int, c_int, c_uint, c_uint, c_uint,
                                  c_ulong, c_ulong]
x.XMapWindow.argtypes = [c_void_p, Window]
x.XDestroyWindow.argtypes = [c_void_p, Window]
x.XStoreName.argtypes = [c_void_p, Window, c_char_p]
x.XSetTransientForHint.argtypes = [c_void_p, Window, Window]
x.XDisplayWidth.argtypes = x.XDisplayHeight.argtypes = [c_void_p, c_int]


class XRRMonitorInfo(Structure):
    _fields_ = [("name", Atom), ("primary", c_int), ("automatic", c_int), ("noutput", c_int),
                ("x", c_int), ("y", c_int), ("width", c_int), ("height", c_int),
                ("mwidth", c_int), ("mheight", c_int), ("outputs", c_void_p)]


class XWMHints(Structure):
    _fields_ = [("flags", c_long), ("input", c_int), ("initial_state", c_int),
                ("icon_pixmap", c_ulong), ("icon_window", Window), ("icon_x", c_int),
                ("icon_y", c_int), ("icon_mask", c_ulong), ("window_group", c_ulong)]


x.XSetWMHints.argtypes = [c_void_p, Window, POINTER(XWMHints)]


class XKeyboardState(Structure):
    _fields_ = [("key_click_percent", c_int), ("bell_percent", c_int), ("bell_pitch", c_uint),
                ("bell_duration", c_uint), ("led_mask", c_ulong), ("global_auto_repeat", c_int),
                ("auto_repeats", ctypes.c_char * 32)]


x.XGetKeyboardControl.argtypes = [c_void_p, POINTER(XKeyboardState)]
x.XSendEvent.argtypes = [c_void_p, Window, c_int, c_long, POINTER(XEvent)]
ClientMessage = 33
SubstructureNotifyMask, SubstructureRedirectMask = 1 << 19, 1 << 20

class XRectangle(Structure):
    _fields_ = [("x", ctypes.c_short), ("y", ctypes.c_short),
                ("width", ctypes.c_ushort), ("height", ctypes.c_ushort)]


xext = ctypes.CDLL(ctypes.util.find_library("Xext") or "libXext.so.6")
xext.XShapeCombineRectangles.argtypes = [c_void_p, Window, c_int, c_int, c_int,
                                         POINTER(XRectangle), c_int, c_int, c_int]
ShapeBounding, ShapeInput, ShapeSet = 0, 2, 0

# Windows window styles, as Wine publishes them in _WINE_HWND_STYLE / _WINE_HWND_EXSTYLE.
WS_CAPTION, WS_BORDER, WS_DLGFRAME, WS_THICKFRAME = 0x00C00000, 0x00800000, 0x00400000, 0x00040000
WS_EX_DLGMODALFRAME, WS_EX_CLIENTEDGE = 0x1, 0x200
MAXIMIZED_TITLE = 19  # height Wine leaves for the title bar of a maximized window (96 dpi)


def wine_frame(style, exstyle):
    """Size (left, top, right, bottom) of the title bar and borders Wine draws itself around
    a game's window, from the Windows window style (Wine's default theme metrics)."""
    if style & WS_THICKFRAME:
        b = 4
    elif style & WS_DLGFRAME or exstyle & WS_EX_DLGMODALFRAME:
        b = 3
    elif style & WS_BORDER:
        b = 1
    else:
        b = 0
    if exstyle & WS_EX_CLIENTEDGE:
        b += 2
    top = b + (26 if style & WS_CAPTION == WS_CAPTION else 0)
    return b, top, b, b


def client_child(dpy, win, wa):
    """Wine renders Vulkan/OpenGL games (DXVK, VKD3D, ...) into a child X window placed
    exactly on the game's client area. Its position gives the real frame size."""
    rootw, parent, kids, n = Window(), Window(), POINTER(Window)(), c_uint()
    if not x.XQueryTree(dpy, win, byref(rootw), byref(parent), byref(kids), byref(n)):
        return None
    best = None
    try:
        for i in range(n.value):
            ca = XWindowAttributes()
            if x.XGetWindowAttributes(dpy, kids[i], byref(ca)) and ca.map_state == IsViewable \
                    and ca.width * ca.height > 0.5 * wa.width * wa.height:
                if best is None or ca.width * ca.height > best[2] * best[3]:
                    best = (ca.x, ca.y, ca.width, ca.height)
    finally:
        if kids:
            x.XFree(kids)
    if best is None:
        return None
    cx, cy, cw, ch = best
    frame = (cx, cy, wa.width - cx - cw, wa.height - cy - ch)
    return frame if all(0 <= v <= 64 for v in frame) else None  # mid-resize: ignore


def top_level_unmanaged(dpy, root, managed):
    """Mapped override-redirect children of the root window (not in _NET_CLIENT_LIST)."""
    rootw, parent, kids, n = Window(), Window(), POINTER(Window)(), c_uint()
    out = []
    if x.XQueryTree(dpy, root, byref(rootw), byref(parent), byref(kids), byref(n)):
        try:
            for i in range(n.value):
                w = kids[i]
                if w in managed:
                    continue
                wa = XWindowAttributes()
                if x.XGetWindowAttributes(dpy, w, byref(wa)) and wa.override_redirect \
                        and wa.map_state == IsViewable:
                    out.append(w)
        finally:
            if kids:
                x.XFree(kids)
    return out


# Ignore X errors (windows can vanish between calls; a grab can be taken already).
ERRHANDLER = ctypes.CFUNCTYPE(c_int, c_void_p, c_void_p)
_err = ERRHANDLER(lambda d, e: 0)
x.XSetErrorHandler(_err)


def log(*a):
    print("[coop-wm]", *a, flush=True)


def get_prop(dpy, win, atom, ptype, count=64):
    t, fmt, n, after, data = Atom(), c_int(), c_ulong(), c_ulong(), c_void_p()
    if x.XGetWindowProperty(dpy, win, atom, 0, count, 0, ptype, byref(t), byref(fmt),
                            byref(n), byref(after), byref(data)) != 0 or not data.value:
        return []
    try:
        if fmt.value != 32:
            return []
        arr = ctypes.cast(data, POINTER(c_ulong))
        return [arr[i] for i in range(n.value)]
    finally:
        x.XFree(data)


def env_player(pid):
    """COOP_PLAYER of a process: a number, 0 when its environment has none, None when the
    environment cannot be read (hidden)."""
    try:
        with open(f"/proc/{pid}/environ", "rb") as f:
            env = f.read()
    except OSError:
        return None
    if not env:
        return None
    for kv in env.split(b"\0"):
        if kv.startswith(b"COOP_PLAYER="):
            try:
                return int(kv[12:])
            except ValueError:
                return 0
    return 0


_player_cache = {}
_title_cache = {}
TITLE = "big-picture-coop player "  # app/src/launch.rs, start_xephyr


def player_by_title(dpy, win):
    """Player number of a window titled "big-picture-coop player N" (big-picture-coop's Xephyr screens)."""
    if win not in _title_cache:
        name = c_char_p()
        n = None
        if x.XFetchName(dpy, win, byref(name)) and name.value:
            t = name.value.decode(errors="replace")
            if t.startswith(TITLE) and t[len(TITLE):].isdigit():
                n = int(t[len(TITLE):])
            x.XFree(ctypes.cast(name, c_void_p))
        _title_cache[win] = n
    return _title_cache[win]


def player_of(pid):
    """Cached; "not found" only for 2 s: gamescope maps its window before it starts the game
    process whose environment names the player."""
    hit = _player_cache.get(pid)
    if hit is None or (hit[0] is None and time.time() - hit[1] > 2):
        hit = _player_cache[pid] = (_find_player(pid), time.time())
    return hit[0]


def _find_player(pid):
    """Player number from the COOP_PLAYER variable the launcher puts in every player's
    environment. Wine re-parents and re-groups game processes, but keeps the environment.
    Some programs (gamescope with file capabilities) hide their environment; then look at
    their child processes, which inherit it."""
    n = env_player(pid)
    if n is not None:
        # Readable environment: a player, or not ours (0). Never look at children here: the
        # program that started big-picture-coop (a terminal, an IDE) is a parent of every player.
        return n or None
    children = {}
    for d in os.listdir("/proc"):
        if d.isdigit():
            try:
                with open(f"/proc/{d}/stat") as f:
                    ppid = int(f.read().rsplit(")", 1)[1].split()[1])
                children.setdefault(ppid, []).append(int(d))
            except (OSError, IndexError, ValueError):
                pass
    todo = list(children.get(pid, []))
    for _ in range(200):
        if not todo:
            break
        c = todo.pop(0)
        n = env_player(c)
        if n is not None:
            return n
        todo.extend(children.get(c, []))
    return None


class QuitCombo:
    """Reads controller events (Linux evdev) and reports when Select and Start have both
    been held for HOLD seconds on the same controller. Read-only: the game still gets them."""
    EV_KEY, BTN_SELECT, BTN_START, BTN_MODE = 1, 0x13a, 0x13b, 0x13c
    EVENT = struct.Struct("llHHi")  # struct input_event on 64-bit Linux
    HOLD = 2.0

    def __init__(self, paths):
        self.fds, self.held, self.since = {}, {}, {}
        self.seen = set()
        self.player = {}  # fd -> player
        self.pressed = []  # (player, Guide button?) since the last look
        for p in paths:
            n, _, p = p.rpartition(":")
            try:
                fd = os.open(p, os.O_RDONLY | os.O_NONBLOCK)
                self.fds[fd], self.player[fd] = p, int(n or 0)
            except OSError as e:
                log(f"cannot read {p} for the quit combo: {e.strerror}")
        for fd in self.fds:
            self.held[fd] = set()
        if self.fds:
            log("hold Select+Start for 2 seconds on a controller to stop all players")

    def poll(self):
        if self.fds:
            ready, _, _ = select.select(list(self.fds), [], [], 0)
            for fd in ready:
                try:
                    data = os.read(fd, self.EVENT.size * 64)
                except OSError:
                    data = b""
                if not data:  # controller unplugged
                    os.close(fd)
                    del self.fds[fd]
                    continue
                for i in range(0, len(data) - self.EVENT.size + 1, self.EVENT.size):
                    _, _, etype, code, value = self.EVENT.unpack_from(data, i)
                    if etype == self.EV_KEY and value and self.fds[fd] not in self.seen:
                        self.seen.add(self.fds[fd])  # once per controller: helps match pads to players
                        log(f"first button press on {self.fds[fd]}")
                    if etype == self.EV_KEY and value == 1 or etype == 3 and code in (16, 17) and value:
                        self.pressed.append((self.player[fd], code == self.BTN_MODE))  # buttons, D-pad
                    if etype == self.EV_KEY and code in (self.BTN_SELECT, self.BTN_START):
                        (self.held[fd].add if value else self.held[fd].discard)(code)
                both = {self.BTN_SELECT, self.BTN_START} <= self.held[fd]
                if both and fd not in self.since:
                    self.since[fd] = time.time()
                elif not both:
                    self.since.pop(fd, None)
        return any(time.time() - t >= self.HOLD for t in self.since.values())


class XGenericEventCookie(Structure):
    _fields_ = [("type", c_int), ("serial", c_ulong), ("send_event", c_int), ("display", c_void_p),
                ("extension", c_int), ("evtype", c_int), ("cookie", c_uint), ("data", c_void_p)]


class XIRawEvent(Structure):
    _fields_ = XGenericEventCookie._fields_[:6] + [
        ("time", c_ulong), ("deviceid", c_int), ("sourceid", c_int), ("detail", c_int), ("flags", c_int),
        ("mask_len", c_int), ("mask", POINTER(c_ubyte)), ("values", POINTER(ctypes.c_double)),
        ("raw_values", POINTER(ctypes.c_double))]


class XIEventMask(Structure):
    _fields_ = [("deviceid", c_int), ("mask_len", c_int), ("mask", POINTER(c_ubyte))]


class XFixesCursorImage(Structure):
    _fields_ = [("x", ctypes.c_short), ("y", ctypes.c_short), ("width", ctypes.c_ushort),
                ("height", ctypes.c_ushort), ("xhot", ctypes.c_ushort), ("yhot", ctypes.c_ushort),
                ("serial", c_ulong), ("pixels", POINTER(c_ulong)), ("atom", Atom), ("name", c_char_p)]


class MouseLook(threading.Thread):
    """Xephyr only passes on where the desktop's pointer is. A game with mouse look hides the
    pointer and keeps putting it back in the middle; Xephyr cannot move the desktop's pointer
    along, so every event looks like a big jump and the camera ends up at the floor.
    So while a game shows no pointer, its Xephyr window does not get the desktop's mouse at all
    (empty input shape), and when that player has the keyboard, the desktop's pointer is kept
    (hidden) inside the player's area and the real movement and buttons go to the player's
    X screen (XTest). Games that draw their own pointer also get that; they do not put the
    pointer back, so there it may leave over the edge, as without all this."""
    GenericEvent, XI_RawButtonPress, XI_RawButtonRelease, XI_RawMotion = 35, 15, 16, 17

    def __init__(self):
        super().__init__(daemon=True)
        self.areas = {}  # player -> (X, Y, W, H, window on this screen, own X display, L, T)
        self.closed = {}  # player -> window that does not get the desktop's mouse now
        self.nested = {}  # X display name -> connection
        self.cursor = {}  # X display name -> (cursor serial, hidden)
        self.player = None  # whose game holds the mouse
        self.release = threading.Event()  # set by Ctrl+Tab: let go of the mouse
        self.down = set()
        self.at = (0, 0)  # where the player's pointer was at the last check
        self.moved = [0, 0]  # what was sent since
        self.locks = False  # the game puts the pointer back

    def open(self):
        find = lambda n, so: ctypes.CDLL(ctypes.util.find_library(n) or so)
        self.xi, self.fixes, self.xtst = find("Xi", "libXi.so.6"), find("Xfixes", "libXfixes.so.3"), find("Xtst", "libXtst.so.6")
        self.xi.XIQueryVersion.argtypes = [c_void_p, POINTER(c_int), POINTER(c_int)]
        self.xi.XISelectEvents.argtypes = [c_void_p, Window, POINTER(XIEventMask), c_int]
        self.fixes.XFixesQueryExtension.argtypes = [c_void_p, POINTER(c_int), POINTER(c_int)]
        self.fixes.XFixesSelectCursorInput.argtypes = [c_void_p, Window, c_ulong]
        self.fixes.XFixesGetCursorImage.argtypes = [c_void_p]
        self.fixes.XFixesGetCursorImage.restype = POINTER(XFixesCursorImage)
        self.xtst.XTestFakeRelativeMotionEvent.argtypes = [c_void_p, c_int, c_int, c_ulong]
        self.xtst.XTestFakeButtonEvent.argtypes = [c_void_p, c_uint, c_int, c_ulong]
        x.XGetEventData.argtypes = x.XFreeEventData.argtypes = [c_void_p, c_void_p]
        x.XConnectionNumber.argtypes = [c_void_p]
        x.XUngrabPointer.argtypes = [c_void_p, c_ulong]
        x.XGrabPointer.argtypes = [c_void_p, Window, c_int, c_uint, c_int, c_int, Window, c_ulong, c_ulong]
        x.XCreateBitmapFromData.argtypes = [c_void_p, Window, c_char_p, c_uint, c_uint]
        x.XCreateBitmapFromData.restype = x.XCreatePixmapCursor.restype = c_ulong
        x.XCreatePixmapCursor.argtypes = [c_void_p, c_ulong, c_ulong, c_void_p, c_void_p, c_uint, c_uint]
        self.dpy = x.XOpenDisplay(None)
        self.raw = x.XOpenDisplay(None)  # the connection that grabs gets no raw events
        if not self.dpy or not self.raw:
            raise OSError("cannot open the X display")
        self.root = x.XDefaultRootWindow(self.dpy)
        # 2.2: raw events keep coming while the pointer is grabbed.
        major, minor = c_int(2), c_int(2)
        if self.xi.XIQueryVersion(self.raw, byref(major), byref(minor)) != 0:
            raise OSError("no XInput 2")
        bits = x.XCreateBitmapFromData(self.dpy, self.root, b"\0", 1, 1)
        color = ctypes.create_string_buffer(16)  # XColor, black
        self.blank = x.XCreatePixmapCursor(self.dpy, bits, bits, color, color, 0, 0)

    def listen(self, on):
        bits = (c_ubyte * 3)()
        if on:
            for e in (self.XI_RawButtonPress, self.XI_RawButtonRelease, self.XI_RawMotion):
                bits[e >> 3] |= 1 << (e & 7)
        self.xi.XISelectEvents(self.raw, self.root, byref(XIEventMask(1, 3, bits)), 1)  # master devices
        x.XFlush(self.raw)

    @staticmethod
    def pointer(dpy):
        rw, cw, rx, ry, wx, wy, m = Window(), Window(), c_int(), c_int(), c_int(), c_int(), c_uint()
        x.XQueryPointer(dpy, x.XDefaultRootWindow(dpy), byref(rw), byref(cw), byref(rx), byref(ry),
                        byref(wx), byref(wy), byref(m))
        return rx.value, ry.value

    def hidden(self, name):
        """Does the player's X screen show no pointer at the moment?"""
        img = self.fixes.XFixesGetCursorImage(self.nested[name])
        if not img:
            return False
        c = img.contents
        if self.cursor.get(name, (None,))[0] != c.serial:
            self.cursor[name] = (c.serial, not any(c.pixels[i] & 0xFF000000 for i in range(c.width * c.height)))
        x.XFree(ctypes.cast(img, c_void_p))
        return self.cursor[name][1]

    def mouse_for(self, n, closed):
        X, Y, W, H, win, name, l, t = self.areas[n]
        if closed == (self.closed.get(n) == win):
            return
        area = XRectangle(l, t, W, H)
        xext.XShapeCombineRectangles(self.dpy, win, ShapeInput, 0, 0, byref(area), 0 if closed else 1, ShapeSet, 0)
        self.closed[n] = win if closed else None

    def holder(self):
        """The player whose game holds the mouse now: it has the keyboard and shows no pointer."""
        fw, rev = Window(), c_int()
        x.XGetInputFocus(self.dpy, byref(fw), byref(rev))
        found = None
        for n, (X, Y, W, H, win, name, l, t) in list(self.areas.items()):
            if name not in self.nested:
                d = x.XOpenDisplay(name.encode())
                if not d:
                    continue
                self.fixes.XFixesQueryExtension(d, byref(c_int()), byref(c_int()))
                self.fixes.XFixesSelectCursorInput(d, x.XDefaultRootWindow(d), 1)  # cursor changed
                self.nested[name] = d
            hidden = self.hidden(name)
            if hidden or self.player != n:  # else: let_go() first puts the pointer in the right place
                self.mouse_for(n, hidden)
            if hidden and win == fw.value:
                hx, hy = self.pointer(self.dpy)
                if self.player == n or (X <= hx < X + W and Y <= hy < Y + H):
                    found = n
        return found

    def take(self, n):
        # Fails while a button is still down (Xephyr has the mouse then): tried again later.
        if x.XGrabPointer(self.dpy, self.root, 0, 0, GrabModeAsync, GrabModeAsync, self.areas[n][4], self.blank, 0) != 0:
            return
        self.player, self.locks, self.moved = n, False, [0, 0]
        self.at = self.pointer(self.nested[self.areas[n][5]])
        self.listen(True)
        log(f"player {n}: the game holds the mouse (Ctrl+Tab: next player)")

    def over_edge(self):
        """Where the desktop's pointer goes when the player moves a pointer that the game does
        not hold out of their area; None otherwise."""
        X, Y, W, H, win, name, l, t = self.areas[self.player]
        (ox, oy), (mx, my), p = self.at, self.moved, self.pointer(self.nested[name])
        self.at, self.moved = p, [0, 0]
        want = min(max(ox + mx, 0), W - 1), min(max(oy + my, 0), H - 1)
        if abs(min(p[0], W - 1) - want[0]) > 2 or abs(min(p[1], H - 1) - want[1]) > 2:
            self.locks = True
        if self.locks:
            return None
        dx = -1 if p[0] <= 0 and mx < 0 else 1 if p[0] >= W - 1 and mx > 0 else 0
        dy = -1 if p[1] <= 0 and my < 0 else 1 if p[1] >= H - 1 and my > 0 else 0
        to = (X + (-3 if dx < 0 else W + 2 if dx else p[0]), Y + (-3 if dy < 0 else H + 2 if dy else min(p[1], H - 1)))
        # Only to another player: at the edge of the screen there is nowhere to go.
        return to if (dx or dy) and any(a[0] <= to[0] < a[0] + a[2] and a[1] <= to[1] < a[1] + a[3]
                                        for a in self.areas.values()) else None

    def let_go(self, to=None, warp=True):
        n, self.player = self.player, None
        self.listen(False)
        x.XUngrabPointer(self.dpy, 0)
        if n in self.areas:
            X, Y, W, H, win, name, l, t = self.areas[n]
            d = self.nested[name]
            for b in self.down:
                self.xtst.XTestFakeButtonEvent(d, b, 0, 0)
            x.XFlush(d)
            if warp:  # the pointer goes on where the game shows it
                nx, ny = self.pointer(d)
                to = to or (X + min(nx, W - 1), Y + min(ny, H - 1))
                x.XWarpPointer(self.dpy, 0, self.root, 0, 0, 0, 0, *to)
        self.down.clear()
        x.XSync(self.dpy, 0)

    def run(self):
        try:
            self.open()
        except (OSError, AttributeError) as e:
            log(f"mouse look on the players' own X screens is off: {e}")
            return
        fd, ev = x.XConnectionNumber(self.raw), XEvent()
        rest = [0.0, 0.0]  # movement not sent yet
        check = 0

        def move(d):
            dx, dy = int(rest[0]), int(rest[1])
            if dx or dy:
                self.xtst.XTestFakeRelativeMotionEvent(d, dx, dy, 0)
                rest[0] -= dx
                rest[1] -= dy
                self.moved[0] += dx
                self.moved[1] += dy

        while True:
            if not x.XPending(self.raw):
                select.select([fd, *map(x.XConnectionNumber, self.nested.values())], [], [], 0.05)
            for own in self.nested.values():
                while x.XPending(own):  # a game showed, hid or changed its pointer: look now
                    x.XNextEvent(own, byref(ev))
                    check = 0
            area = self.areas.get(self.player)
            d = self.nested.get(area[5]) if area else None
            while x.XPending(self.raw):
                x.XNextEvent(self.raw, byref(ev))
                if ev.type != self.GenericEvent or not x.XGetEventData(self.raw, byref(ev)):
                    continue
                c = ctypes.cast(byref(ev), POINTER(XGenericEventCookie)).contents
                e = ctypes.cast(c.data, POINTER(XIRawEvent)).contents
                if d and c.evtype == self.XI_RawMotion:
                    i = 0
                    for axis in (0, 1):  # the others are the wheel: it comes as buttons
                        if e.mask_len and e.mask[0] >> axis & 1:
                            rest[axis] += e.values[i]
                            i += 1
                elif d:
                    move(d)
                    press = c.evtype == self.XI_RawButtonPress
                    if press or e.detail in self.down:
                        (self.down.add if press else self.down.discard)(e.detail)
                        self.xtst.XTestFakeButtonEvent(d, e.detail, press, 0)
                x.XFreeEventData(self.raw, byref(ev))
            if d:
                move(d)
                x.XFlush(d)
            if self.release.is_set():
                if self.player is not None:
                    self.let_go(warp=False)
                self.release.clear()
                continue
            if time.time() < check:
                continue
            check = time.time() + 0.05
            n = self.holder()
            if self.player is not None:
                to = self.over_edge() if n == self.player else None
                if n != self.player or to:
                    self.let_go(to)
                    rest[:] = 0.0, 0.0
            elif n is not None:
                self.take(n)
            x.XFlush(self.dpy)


def print_size():
    dpy = x.XOpenDisplay(None)
    if not dpy:
        return 1
    print(f"{x.XDisplayWidth(dpy, 0)}x{x.XDisplayHeight(dpy, 0)}")
    return 0


def monitors(dpy):
    """(x, y, w, h) of every monitor, the primary one first."""
    out = []
    try:
        rr = ctypes.CDLL(ctypes.util.find_library("Xrandr") or "libXrandr.so.2")
        rr.XRRGetMonitors.restype = POINTER(XRRMonitorInfo)
        rr.XRRGetMonitors.argtypes = [c_void_p, Window, c_int, POINTER(c_int)]
        rr.XRRFreeMonitors.argtypes = [c_void_p]
        n = c_int()
        m = rr.XRRGetMonitors(dpy, x.XDefaultRootWindow(dpy), 1, byref(n))
        if m:
            for i in sorted(range(n.value), key=lambda i: (not m[i].primary, m[i].x, m[i].y)):
                if m[i].width > 0 and (m[i].x, m[i].y) not in [o[:2] for o in out]:  # not mirrored
                    out.append((m[i].x, m[i].y, m[i].width, m[i].height))
            rr.XRRFreeMonitors(m)
    except (OSError, AttributeError):
        pass
    return out or [(0, 0, x.XDisplayWidth(dpy, 0), x.XDisplayHeight(dpy, 0))]


def print_monitors():
    dpy = x.XOpenDisplay(None)
    if not dpy:
        return 1
    for m in monitors(dpy):
        print(*m)
    return 0


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--script-pid", type=int)
    ap.add_argument("--players-file")
    ap.add_argument("--pad", action="append", default=[])
    ap.add_argument("--keyboard-follows-pads", action="store_true")
    ap.add_argument("--no-hotkey", action="store_true")
    ap.add_argument("--print-size", action="store_true")
    ap.add_argument("--print-monitors", action="store_true")
    args = ap.parse_args()
    if args.print_size:
        return print_size()
    if args.print_monitors:
        return print_monitors()
    if args.script_pid is None or args.players_file is None:
        ap.error("--script-pid and --players-file are required")
    signal.signal(signal.SIGINT, signal.SIG_IGN)  # the launcher handles Ctrl+C
    x.XInitThreads()

    nested = {}  # player -> own X display (":20"), from the players file
    nested_dpy = {}  # display name -> open connection
    nested_done = {}  # (display, window) -> last time it was resized

    def place_nested(n, W, H):
        """On a player's own X screen there is no window manager: do what Nucleus does on
        Windows after a start and put the game's main window at 0,0 with the player's size."""
        name = nested.get(n)
        if not name:
            return
        d = nested_dpy.get(name)
        if d is None:
            d = x.XOpenDisplay(name.encode())
            if not d:
                return
            nested_dpy[name] = d
            # The player's screen is taller than the area on view (launch.rs: SCREEN_SPARE). A game
            # that opens maximized (Factorio) fills what it is told is free, less its title bar.
            area = (c_ulong * 4)(0, 0, W, H + MAXIMIZED_TITLE)
            x.XChangeProperty(d, x.XDefaultRootWindow(d), x.XInternAtom(d, b"_NET_WORKAREA", 0),
                              XA_CARDINAL, 32, PropModeReplace, area, 4)
            x.XFlush(d)
        r = x.XDefaultRootWindow(d)
        rootw, parent, kids, cnt = Window(), Window(), POINTER(Window)(), c_uint()
        if not x.XQueryTree(d, r, byref(rootw), byref(parent), byref(kids), byref(cnt)):
            return
        best = None
        try:
            for i in range(cnt.value):
                wa = XWindowAttributes()
                if x.XGetWindowAttributes(d, kids[i], byref(wa)) and wa.map_state == IsViewable \
                        and not wa.override_redirect and wa.width >= 200 and wa.height >= 150:
                    if best is None or wa.width * wa.height > best[1]:
                        best = (kids[i], wa.width * wa.height, (wa.x, wa.y, wa.width, wa.height))
        finally:
            if kids:
                x.XFree(kids)
        if best and best[2] != (0, 0, W, H) and time.time() - nested_done.get((name, best[0]), 0) > 2:
            x.XMoveResizeWindow(d, best[0], 0, 0, W, H)
            x.XFlush(d)
            log(f"player {n}: game window {best[2][2]}x{best[2][3]}+{best[2][0]}+{best[2][1]} -> {W}x{H}+0+0 on {name}")
            nested_done[(name, best[0])] = time.time()
        if best:
            # No window manager gives the game focus on its own X screen, and Wine only treats a
            # window as active (Unity games then read the controller) after a FocusIn: this is
            # what Nucleus' fake focus does on Windows. Only when nothing else holds the focus.
            fw, rev = Window(), c_int()
            x.XGetInputFocus(d, byref(fw), byref(rev))
            if fw.value in (0, 1, r):
                x.XSetInputFocus(d, best[0], 2, 0)  # RevertToParent, CurrentTime
                x.XFlush(d)
                log(f"player {n}: focus to the game window on {name}")

    typing = [0]  # player who opened the on-screen keyboard (big-picture-coop: "keyboard N"), 0: nobody

    def read_players():
        players, types = {}, 0
        try:
            with open(args.players_file) as f:
                for line in f:
                    v = line.split()
                    if v[:1] == ["keyboard"]:
                        types = int(v[1])
                        continue
                    if len(v) == 10:  # big-picture-coop: + the player's own X display (Xephyr)
                        nested[int(v[0])] = v[9]
                        v = v[:9]
                    if len(v) in (5, 9):
                        players[int(v[0])] = tuple(int(n) for n in v[1:])
            typing[0] = types
        except (OSError, ValueError, IndexError):
            pass
        return players

    dpy = x.XOpenDisplay(None)
    if not dpy:
        log("cannot open the X display; hotkey and window placement disabled")
        return 1
    root = x.XDefaultRootWindow(dpy)
    A = lambda n: x.XInternAtom(dpy, n.encode(), 0)
    NET_CLIENT_LIST, NET_WM_PID = A("_NET_CLIENT_LIST"), A("_NET_WM_PID")
    MOTIF = A("_MOTIF_WM_HINTS")
    WINE_STYLE, WINE_EXSTYLE = A("_WINE_HWND_STYLE"), A("_WINE_HWND_EXSTYLE")
    WM_TYPE, WM_TYPE_DOCK = A("_NET_WM_WINDOW_TYPE"), A("_NET_WM_WINDOW_TYPE_DOCK")
    WM_TRANSIENT_FOR = A("WM_TRANSIENT_FOR")
    NET_WM_STATE = A("_NET_WM_STATE")
    BIG_STATES = [A("_NET_WM_STATE_FULLSCREEN"), A("_NET_WM_STATE_MAXIMIZED_VERT"),
                  A("_NET_WM_STATE_MAXIMIZED_HORZ")]

    def drop_state(win, state):
        """Ask the window manager to take a window out of fullscreen / maximized."""
        ev = XEvent()
        ev.xclient.type, ev.xclient.window = ClientMessage, win
        ev.xclient.message_type, ev.xclient.format = NET_WM_STATE, 32
        ev.xclient.data[0], ev.xclient.data[1], ev.xclient.data[3] = 0, state, 2  # remove, from pager
        x.XSendEvent(dpy, root, 0, SubstructureNotifyMask | SubstructureRedirectMask, byref(ev))

    kc_q = x.XKeysymToKeycode(dpy, x.XStringToKeysym(b"q"))
    kc_tab = x.XKeysymToKeycode(dpy, x.XStringToKeysym(b"Tab"))
    if not args.no_hotkey:
        for kc in (kc_q, kc_tab):
            for extra in (0, LockMask, Mod2Mask, LockMask | Mod2Mask):
                x.XGrabKey(dpy, kc, ControlMask | extra, root, 0, GrabModeAsync, GrabModeAsync)
        x.XSync(dpy, 0)
        log("Ctrl+Q stops all players; the keyboard goes to the player under the mouse, "
            "Ctrl+Tab moves it (and the mouse) to the next player")

    # Keyboard and mouse: the player whose area the mouse pointer enters gets the keyboard,
    # because a player's window is a "dock" that the window manager never focuses on a click.
    player_win = {}  # player -> its window on this screen
    # "pad": the player who has it because of their controller, until the mouse really moves.
    kb = {"player": None, "pointer": None, "pad": None, "pad_at": 0, "pad_pointer": (0, 0)}

    def pointer():
        rw, cw, rx, ry, wx, wy, m = Window(), Window(), c_int(), c_int(), c_int(), c_int(), c_uint()
        x.XQueryPointer(dpy, root, byref(rw), byref(cw), byref(rx), byref(ry), byref(wx), byref(wy), byref(m))
        return rx.value, ry.value

    lock_keys = bytearray(32)  # some X servers keep these "down" while the lock is on
    for name in (b"Num_Lock", b"Caps_Lock", b"Scroll_Lock"):
        kc = x.XKeysymToKeycode(dpy, x.XStringToKeysym(name))
        lock_keys[kc >> 3] |= 1 << (kc & 7)

    def key_down():
        keys = ctypes.create_string_buffer(32)
        x.XQueryKeymap(dpy, keys)
        return any(b & ~skip for b, skip in zip(keys.raw, lock_keys))

    def keyboard_to(n, why):
        win = player_win.get(n)
        if win is None:
            return
        x.XSetInputFocus(dpy, win, 2, 0)  # RevertToParent, CurrentTime
        x.XFlush(dpy)
        if kb["player"] != n:
            log(f"keyboard -> player {n} ({why})")
        kb["player"] = n

    def follow_pads(players):
        """The keyboard goes to whoever presses a button; someone else who pressed one in the last
        3 seconds (typing on the on-screen keyboard) keeps it. The Guide button, which opens that
        keyboard together with X, always takes it."""
        pressed, combo.pressed = combo.pressed, []
        if typing[0] in player_win:
            if kb["pad"] != typing[0]:
                kb["pad"], kb["pad_pointer"] = typing[0], None
            kb["pad_at"] = time.time()
            return
        if not args.keyboard_follows_pads:
            return
        now = time.time()
        for n, guide in pressed:
            if n not in players or n not in player_win:
                continue
            if n != kb["pad"] and not guide and now - kb["pad_at"] < 3:
                continue
            if n != kb["pad"]:
                kb["pad_pointer"] = None
            kb["pad"], kb["pad_at"] = n, now

    def follow_pointer(players):
        """Every round: the keyboard belongs to the player under the pointer. The window
        manager may give it to a newly mapped player window; take it back then. Another
        program keeps it until the mouse moves. Never while a key is down: the old player's
        screen would miss the release and that key would stay pressed there."""
        p = pointer()
        moved = p != kb["pointer"]
        kb["pointer"] = p
        fw, rev = Window(), c_int()
        x.XGetInputFocus(dpy, byref(fw), byref(rev))
        ours = fw.value in (0, 1, root, *backdrops.values()) or fw.value in player_win.values()
        if kb["pad"] in players:
            if kb["pad_pointer"] is None or look.player is not None:
                kb["pad_pointer"] = p
            if typing[0] != kb["pad"] and max(abs(p[0] - kb["pad_pointer"][0]), abs(p[1] - kb["pad_pointer"][1])) > 8:
                kb["pad"] = None  # somebody uses the mouse
            else:
                if player_win.get(kb["pad"]) not in (None, fw.value) and ours and not key_down():
                    keyboard_to(kb["pad"], "controller")
                return
        for n, r in players.items():
            if r[0] <= p[0] < r[0] + r[2] and r[1] <= p[1] < r[1] + r[3]:
                if player_win.get(n) == fw.value:
                    kb["player"] = n
                if player_win.get(n) not in (None, fw.value) and (ours or moved):
                    if key_down():
                        if not ours:
                            kb["pointer"] = None  # still "moved" next time
                    else:
                        keyboard_to(n, "mouse")
                return

    def next_player(players):
        order = sorted(n for n in players if n in player_win)
        if not order:
            return
        n = order[(order.index(kb["player"]) + 1) % len(order)] if kb["player"] in order else order[0]
        X, Y, W, H = players[n][:4]
        if look.is_alive():  # the mouse may be held by the current player's game
            look.release.set()
            until = time.time() + 0.5
            while look.release.is_set() and time.time() < until:
                time.sleep(0.005)
        x.XWarpPointer(dpy, 0, root, 0, 0, 0, 0, X + W // 2, Y + H // 2)
        kb["player"], kb["pad"] = n, None
        log(f"keyboard -> player {n} (Ctrl+Tab)")  # follow_pointer does it once Ctrl is released

    # Black fullscreen backdrop behind the players, one per monitor that has a player. A fullscreen window makes the desktop
    # hide its panels and taskbar (GNOME Shell, KDE, ...). The player windows are made
    # transient for it, so the window manager keeps them above it and still counts the
    # screen as fullscreen. It also hides the desktop in unused areas (3 players).
    screens = monitors(dpy)
    backdrops = {}  # monitor -> window
    bd_states = (c_ulong * 3)(A("_NET_WM_STATE_FULLSCREEN"), A("_NET_WM_STATE_SKIP_TASKBAR"),
                              A("_NET_WM_STATE_SKIP_PAGER"))
    no_focus = XWMHints(flags=1, input=0)  # InputHint: never take keyboard focus

    def backdrop_for(X, Y):
        """The backdrop of the monitor at this point (shown the first time)."""
        mon = next((m for m in screens if m[0] <= X < m[0] + m[2] and m[1] <= Y < m[1] + m[3]), screens[0])
        if mon not in backdrops:
            w = backdrops[mon] = x.XCreateSimpleWindow(dpy, root, *mon, 0, 0, 0)
            x.XStoreName(dpy, w, b"Big Picture Co-Op backdrop")
            x.XChangeProperty(dpy, w, A("_NET_WM_STATE"), XA_ATOM, 32, PropModeReplace, bd_states, 3)
            x.XSetWMHints(dpy, w, byref(no_focus))
            if len(screens) > 1:  # or the window manager puts it where it likes
                size = (c_long * 18)(1 | 4, *mon)  # USPosition, PPosition
                x.XChangeProperty(dpy, w, A("WM_NORMAL_HINTS"), A("WM_SIZE_HINTS"), 32, PropModeReplace, size, 18)
            x.XMapWindow(dpy, w)
            x.XRaiseWindow(dpy, w)
        return backdrops[mon]

    # Motif hints: flags=MWM_HINTS_DECORATIONS(2), decorations=0 -> no frame at all.
    hints = (c_ulong * 5)(2, 0, 0, 0, 0)
    done = {}  # window -> last time we fixed it
    placed = {}  # window -> last geometry we logged
    script_alive = lambda: os.path.exists(f"/proc/{args.script_pid}")
    combo = QuitCombo(args.pad)
    stopping = False

    def stop(why):
        nonlocal stopping
        if not stopping:
            log(f"{why}: stopping all players")
            os.kill(args.script_pid, signal.SIGTERM)
            stopping = True

    # Key repeat. Xephyr passes the desktop's repeat of a held key on as a release and a new
    # press every 30 ms, so a game sees the key tapped quickly (a walking character
    # stutters after half a second). Off while players have their own X screen; back on
    # when coop-wm stops (big-picture-coop asks it to with SIGTERM).
    repeat = {"off": False}

    def repeat_back(*_):
        if repeat["off"]:
            x.XAutoRepeatOn(dpy)
            x.XFlush(dpy)
            repeat["off"] = False
            log("key repeat of the desktop back on")

    def on_term(*_):
        repeat_back()
        os._exit(0)

    signal.signal(signal.SIGTERM, on_term)
    look = MouseLook()
    tab = False
    while script_alive():
        if nested and not repeat["off"]:
            ks = XKeyboardState()
            x.XGetKeyboardControl(dpy, byref(ks))
            if ks.global_auto_repeat:
                x.XAutoRepeatOff(dpy)
                x.XFlush(dpy)
                repeat["off"] = True
                log("key repeat of the desktop off while playing (Xephyr turns it into fast tapping)")
        if combo.poll():
            stop("Select+Start held")
        while x.XPending(dpy):
            ev = XEvent()
            x.XNextEvent(dpy, byref(ev))
            if ev.type == KeyPress and ev.xkey.keycode == kc_tab:
                tab = True
            elif ev.type == KeyPress:
                stop("Ctrl+Q pressed")

        players = read_players()
        if tab:
            next_player(players)
            tab = False
        follow_pads(players)
        follow_pointer(players)
        for n, rect in players.items():
            place_nested(n, rect[2], rect[3])
        look.areas = {n: (*r[:4], player_win[n], nested[n], *r[4:6]) for n, r in players.items()
                      if n in player_win and n in nested}
        if look.areas and look.ident is None:
            look.start()
        managed = get_prop(dpy, root, NET_CLIENT_LIST, XA_WINDOW, 1024)
        for win in managed + top_level_unmanaged(dpy, root, managed):
            pid = get_prop(dpy, win, NET_WM_PID, XA_CARDINAL, 1) or [0]
            n = player_by_title(dpy, win)  # big-picture-coop's Xephyr screens (no _NET_WM_PID)
            if n is None and pid[0]:
                n = player_of(pid[0])
            rect = players.get(n)
            if rect is None:
                continue
            wa = XWindowAttributes()
            if not x.XGetWindowAttributes(dpy, win, byref(wa)) or wa.map_state != IsViewable:
                continue
            if wa.width < 200 or wa.height < 150:
                continue  # splash screens, tooltips, small dialogs: leave them alone
            if player_win.get(n) != win:
                player_win[n] = win
                kb["pointer"] = None  # look again at who the mouse is over
            rx, ry, child = c_int(), c_int(), Window()
            x.XTranslateCoordinates(dpy, win, root, 0, 0, byref(rx), byref(ry), byref(child))
            X, Y, W, H = rect[:4]
            # Wine draws a Windows title bar and borders inside the X window of a windowed
            # game. Make the X window bigger by that frame so only the game area is on screen,
            # then clip the frame away with a shape so it never covers the other player.
            style = (get_prop(dpy, win, WINE_STYLE, XA_CARDINAL, 1) or [0])[0]
            exstyle = (get_prop(dpy, win, WINE_EXSTYLE, XA_CARDINAL, 1) or [0])[0]
            # A players-file line with 9 fields gives the hidden margins itself (big-picture-coop's
            # Wine desktop is taller than the player's area: see app/src/launch.rs).
            l, t, r, b = rect[4:] if len(rect) == 8 else (client_child(dpy, win, wa) or wine_frame(style, exstyle))
            want = (X - l, Y - t, W + l + r, H + t + b)
            have = (rx.value, ry.value, wa.width, wa.height)
            unmanaged = bool(wa.override_redirect)  # Wine "Managed=N": no window manager
            backdrop = backdrop_for(X, Y)
            trans = get_prop(dpy, win, WM_TRANSIENT_FOR, XA_WINDOW, 1)
            wrong = have != want or (not unmanaged and (trans != [backdrop] or
                                     get_prop(dpy, win, MOTIF, MOTIF, 5)[:3] != [2, 0, 0]))
            if wrong and time.time() - done.get(win, 0) > 2 and unmanaged:
                x.XMoveResizeWindow(dpy, win, *want)
                clip = XRectangle(l, t, W, H)
                for kind in (ShapeBounding, ShapeInput):
                    xext.XShapeCombineRectangles(dpy, win, kind, 0, 0, byref(clip), 1, ShapeSet, 0)
                x.XRaiseWindow(dpy, win)
                x.XFlush(dpy)
                look.closed.pop(n, None)
            elif wrong and time.time() - done.get(win, 0) > 2:  # at most every 2 s, no fights
                x.XChangeProperty(dpy, win, MOTIF, MOTIF, 32, PropModeReplace, hints, 5)
                # A game in fullscreen mode covers the whole monitor: shrink it to its rectangle.
                states = get_prop(dpy, win, NET_WM_STATE, XA_ATOM, 32)
                for st in BIG_STATES:
                    if st in states:
                        drop_state(win, st)
                # Transient for the fullscreen backdrop (see above): stays above it. Typed as a
                # "dock" so the window manager does not push it inside the work area (above
                # the taskbar strut) or onto the screen when its hidden frame sticks out.
                x.XSetTransientForHint(dpy, win, backdrop)
                dock = (c_ulong * 1)(WM_TYPE_DOCK)
                x.XChangeProperty(dpy, win, WM_TYPE, XA_ATOM, 32, PropModeReplace, dock, 1)
                x.XMoveResizeWindow(dpy, win, *want)
                clip = XRectangle(l, t, W, H)
                for kind in (ShapeBounding, ShapeInput):
                    xext.XShapeCombineRectangles(dpy, win, kind, 0, 0, byref(clip), 1, ShapeSet, 0)
                x.XRaiseWindow(dpy, win)
                x.XFlush(dpy)
                look.closed.pop(n, None)
                if placed.get(win) != want:
                    log(f"player window 0x{win:x} (pid {pid[0]}) -> {W}x{H}+{X}+{Y}, "
                        f"hidden Wine frame {l},{t},{r},{b}")
                    placed[win] = want
                done[win] = time.time()
        for _ in range(5):  # the keyboard follows the mouse quickly, the rest can wait
            time.sleep(0.05)
            follow_pointer(players)
    repeat_back()
    for w in backdrops.values():
        x.XDestroyWindow(dpy, w)
    x.XFlush(dpy)
    return 0


if __name__ == "__main__":
    sys.exit(main())
