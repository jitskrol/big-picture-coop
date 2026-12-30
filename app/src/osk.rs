// SPDX-License-Identifier: GPL-3.0-or-later
//! The on-screen keyboard: its keys, laid out as Steam's (also used by the menu), and the one a player opens over the
//! game.
//!
//! Steam's own keyboard is not used. On a desktop, Steam draws it in the overlay of the game it started,
//! which is our menu (closed during a game), or in Big Picture behind the players.
//!
//! This one is a small process (`big-picture-coop keyboard`), started by vpad.rs, that gets the
//! player's controller events on stdin and types on the X screen that player's game is on.

use crate::gfx::{alpha, rect, rgb, Color, Gfx};
use crate::layout::Rect;
use crate::padinput::{Action, Presses};
use crate::sdl::{cstr, Api, FRect};
use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void};
use std::io::BufRead;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};

const BACK: Color = rgb(0x23_262e);
const KEY: Color = rgb(0x0e_141b);
const SPECIAL: Color = rgb(0x00_0000);
const LIGHT: Color = rgb(0xff_ffff);
const HINT: Color = rgb(0xb8_bcbf);
const BLUE: Color = rgb(0x1a_9fff);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Key {
    /// Without and with Shift.
    Char(char, char),
    Backspace,
    Tab,
    Caps,
    Enter,
    Shift,
    Space,
    LeftUp,
    RightDown,
    Paste,
    /// With Shift: Move.
    Close,
    /// Instead of Close in the menu.
    Done,
}

/// What a pressed key asks for.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Press {
    /// An X key symbol; a Latin character is its own.
    Type(u32),
    Paste,
    Move,
    Close,
    Done,
    None,
}

pub const BACKSPACE: u32 = 0xff08;
pub const ENTER: u32 = 0xff0d;
const TAB: u32 = 0xff09;
const LEFT: u32 = 0xff51;
const UP: u32 = 0xff52;
const RIGHT: u32 = 0xff53;
const DOWN: u32 = 0xff54;

/// The keys of a row with their left edge and width in percent: the layout of Steam's keyboard.
fn row(r: usize, menu: bool) -> Vec<(Key, f32, f32)> {
    let pairs = |s: &str| -> Vec<(Key, f32)> {
        let c: Vec<char> = s.chars().collect();
        c.chunks(2).map(|c| (Key::Char(c[0], c[1]), 0.0)).collect() // 0: shares what is left
    };
    let around = |first: (Key, f32), middle: &str, last: Option<(Key, f32)>| [vec![first], pairs(middle), last.into_iter().collect()].concat();
    let keys = match r {
        0 => around((Key::Char('`', '~'), 3.3), "1!2@3#4$5%6^7&8*9(0)-_=+", Some((Key::Backspace, 11.7))),
        1 => around((Key::Tab, 7.0), "qQwWeErRtTyYuUiIoOpP[{]}\\|", None),
        2 => around((Key::Caps, 9.4), "aAsSdDfFgGhHjJkKlL;:'\"", Some((Key::Enter, 11.7))),
        3 => around((Key::Shift, 14.0), "zZxXcCvVbBnNmM,<.>/?", Some((Key::Shift, 14.0))),
        _ if menu => vec![(Key::Space, 0.0), (Key::Done, 11.7)],
        _ => vec![(Key::Space, 0.0), (Key::LeftUp, 8.2), (Key::RightDown, 8.2), (Key::Paste, 8.2), (Key::Close, 8.2)],
    };
    let left = 100.0 - keys.iter().map(|k| k.1).sum::<f32>();
    let share = left / keys.iter().filter(|k| k.1 == 0.0).count() as f32;
    let mut x = 0.0;
    keys.into_iter()
        .map(|(k, w)| {
            let w = if w == 0.0 { share } else { w };
            x += w;
            (k, x - w, w)
        })
        .collect()
}

const ROWS: usize = 5;

/// A keyboard on the screen: which key is selected, and what Shift and Caps Lock do.
pub struct Board {
    /// In the menu: no keys that only a game has a use for, and only hints for A, B, X and Y.
    menu: bool,
    at: (usize, usize),
    /// Where the selection moves up and down, in percent.
    x: f32,
    /// The Shift key: for one character, or (pressed twice) until it is pressed again.
    once: bool,
    locked: bool,
    caps: bool,
    /// The controller's Shift button is down.
    pub held: bool,
    /// The key pressed last lights up for a moment.
    lit: Option<(Key, Instant)>,
}

impl Board {
    pub fn new(menu: bool) -> Board {
        let mut b = Board { menu, at: (0, 0), x: 0.0, once: false, locked: false, caps: false, held: false, lit: None };
        b.select(2, 5);
        b
    }

    pub fn select(&mut self, r: usize, c: usize) {
        self.at = (r, c);
        let (_, x, w) = row(r, self.menu)[c];
        self.x = x + w / 2.0;
    }

    pub fn step(&mut self, a: Action) {
        let (r, c) = self.at;
        let n = row(r, self.menu).len();
        match a {
            Action::Up | Action::Down => {
                let r = (r + if a == Action::Up { ROWS - 1 } else { 1 }) % ROWS;
                self.at = (r, row(r, self.menu).iter().rposition(|k| k.1 <= self.x).unwrap_or(0));
            }
            Action::Left => self.select(r, (c + n - 1) % n),
            Action::Right => self.select(r, (c + 1) % n),
            _ => {}
        }
    }

    fn shift(&self) -> bool {
        self.once || self.locked || self.held
    }

    /// The character on a key now.
    fn char(&self, low: char, high: char) -> char {
        let shift = self.shift() != (self.caps && low.is_ascii_lowercase());
        if shift { high } else { low }
    }

    pub fn press(&mut self) -> Press {
        let (r, c) = self.at;
        self.hit(row(r, self.menu)[c].0)
    }

    fn hit(&mut self, k: Key) -> Press {
        self.lit = Some((k, Instant::now() + Duration::from_millis(150)));
        let shift = self.shift();
        let done = match k {
            Key::Shift => {
                (self.once, self.locked) = (!self.once && !self.locked, self.once);
                return Press::None;
            }
            Key::Caps => {
                self.caps = !self.caps;
                return Press::None;
            }
            Key::Char(low, high) => Press::Type(self.char(low, high) as u32),
            Key::Backspace => Press::Type(BACKSPACE),
            Key::Tab => Press::Type(TAB),
            Key::Enter => Press::Type(ENTER),
            Key::Space => Press::Type(' ' as u32),
            Key::LeftUp => Press::Type(if shift { UP } else { LEFT }),
            Key::RightDown => Press::Type(if shift { DOWN } else { RIGHT }),
            Key::Paste => Press::Paste,
            Key::Close if shift => Press::Move,
            Key::Close => Press::Close,
            Key::Done => Press::Done,
        };
        self.once = false;
        done
    }

    /// Draws the keys in `area`; returns where each one is.
    pub fn draw(&self, g: &mut Gfx, area: FRect) -> Vec<(FRect, usize, usize)> {
        let u = area.h / (ROWS as f32 * 44.0); // Steam's keys are 44 high
        let shift = self.shift();
        let lit = self.lit.filter(|l| Instant::now() < l.1).map(|l| l.0);
        let mut out = vec![];
        for r in 0..ROWS {
            for (c, (key, x, w)) in row(r, self.menu).into_iter().enumerate() {
                let k = rect(area.x + x / 100.0 * area.w + u, area.y + r as f32 * 44.0 * u + u, w / 100.0 * area.w - 3.0 * u, 41.0 * u);
                let on = (r, c) == self.at;
                let toggled = key == Key::Shift && (self.locked || self.held) || key == Key::Caps && self.caps;
                let special = !matches!(key, Key::Char(..) | Key::Space);
                let bg = if toggled || lit == Some(key) { BLUE } else if on { LIGHT } else if special { SPECIAL } else { KEY };
                let text = match bg {
                    LIGHT if key == Key::Shift && self.once => BLUE,
                    LIGHT => KEY,
                    BLUE => LIGHT,
                    _ if key == Key::Shift && self.once => BLUE,
                    _ => LIGHT,
                };
                g.fill(k, 2.0 * u, bg);
                if on && bg == BLUE {
                    // Still show where the selection is.
                    g.fill(rect(k.x, k.y + k.h - 3.0 * u, k.w, 3.0 * u), 0.0, LIGHT);
                }
                let (cx, cy, small) = (k.x + k.w / 2.0, k.y + k.h / 2.0, alpha(text, 0.45));
                let mid = |g: &mut Gfx, t: &str, y: f32, size: f32, c: Color| g.text_mid(t, cx, k.y + (y - size * 0.68) * u, size * u, false, c);
                let hint = if bg == LIGHT { KEY } else if bg == BLUE { LIGHT } else { HINT };
                // A name at the bottom left or right, and the button that does the same opposite.
                let name = |g: &mut Gfx, t: &str, right: bool, button: Option<&str>| {
                    let size = 12.0 * u;
                    let y = k.y + k.h - 5.0 * u - size * 1.25;
                    let tx = if right { k.x + k.w - 7.0 * u - g.text_width(t, size, false) } else { k.x + 7.0 * u };
                    g.text(t, tx, y, size, toggled, text);
                    if let Some(b) = button {
                        draw_button(g, b, if right { k.x + 7.0 * u } else { k.x + k.w - 7.0 * u }, right, k.y + k.h - 13.0 * u, u, hint, bg);
                    }
                };
                let button = |b: &'static str| Some(b).filter(|_| !self.menu || b.len() == 1);
                match key {
                    Key::Char(low, high) if low.is_ascii_lowercase() => mid(g, &self.char(low, high).to_string(), 20.5, 18.0, text),
                    Key::Char(_, high) if shift => mid(g, &high.to_string(), 20.5, 18.0, text),
                    Key::Char(low, high) => {
                        mid(g, &high.to_string(), 10.0, 14.0, small);
                        mid(g, &low.to_string(), 28.0, 18.0, text);
                    }
                    Key::Backspace => name(g, "Backspace", true, button("X")),
                    Key::Tab => name(g, "Tab", false, None),
                    Key::Caps => name(g, "Caps", false, button("L3")),
                    Key::Enter => name(g, "Enter", true, button("RT")),
                    Key::Shift => name(g, "Shift", c > 0, button("LT")),
                    Key::Space => draw_button(g, "Y", k.x + 7.0 * u, true, cy, u, hint, bg),
                    Key::LeftUp | Key::RightDown => {
                        let d = if key == Key::LeftUp { -1.0 } else { 1.0 };
                        if shift {
                            g.triangle(cx, cy, 9.0 * u, (0.0, d), text);
                        } else {
                            g.triangle(cx, k.y + 10.0 * u, 5.0 * u, (0.0, d), small);
                            g.triangle(cx, k.y + 27.0 * u, 9.0 * u, (d, 0.0), text);
                        }
                    }
                    Key::Paste => mid(g, "Paste", 20.5, 12.0, text),
                    Key::Close if shift => mid(g, "Move", 20.5, 12.0, text),
                    Key::Close => {
                        mid(g, "Move", 10.0, 11.0, small);
                        name(g, "Close", true, button("B"));
                    }
                    Key::Done => mid(g, "Done", 20.5, 12.0, text),
                }
                out.push((k, r, c));
            }
        }
        out
    }
}

/// A controller button's sign with its left (or right) side at x.
fn draw_button(g: &mut Gfx, name: &str, x: f32, left: bool, cy: f32, u: f32, c: Color, bg: Color) {
    let (w, h) = (if name.len() > 1 { 21.0 * u } else { 16.0 * u }, 16.0 * u);
    let x = if left { x } else { x - w };
    g.fill(rect(x, cy - h / 2.0, w, h), if name.len() > 1 { 4.0 * u } else { h / 2.0 }, c);
    g.text_mid(name, x + w / 2.0, cy - 11.0 * u * 0.68, 11.0 * u, true, bg);
}

/// Where a player's keyboard goes: the setting.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Place {
    /// In the player's own area.
    Own,
    /// As wide as the monitor.
    Full,
    /// On a monitor nobody plays on, else over the nearest other player.
    Other,
}

/// Choices for --keyboard-place, the first one is the default.
pub const PLACES: [(&str, &str, Place); 3] =
    [("own", "On the player's own screen", Place::Own), ("full", "Full width", Place::Full), ("other", "Over another screen", Place::Other)];

/// The area a keyboard is in (it is at the bottom or the top of it).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Room {
    pub area: Rect,
    /// As wide as the area, however low that is.
    pub wide: bool,
    pub top: bool,
}

impl Room {
    /// For one player of a layout: `rects` has every player's area and monitor.
    pub fn new(place: Place, player: usize, rects: &[(Rect, Rect)], monitors: &[Rect]) -> Room {
        let (mine, mon) = rects[player];
        let own = Room { area: mine, wide: false, top: false };
        match place {
            Place::Own => own,
            Place::Full => Room { area: mon, wide: true, top: false },
            Place::Other => {
                if let Some(m) = monitors.iter().find(|m| rects.iter().all(|r| r.1 != **m)) {
                    // The same part of that monitor as the player has here, so that all fit.
                    let part = |v: u32, from: u32, size: u32, to: u32| (v - from) * to / size;
                    let area = (m.0 + part(mine.0, mon.0, mon.2, m.2), m.1 + part(mine.1, mon.1, mon.3, m.3),
                                mine.2 * m.2 / mon.2, mine.3 * m.3 / mon.3);
                    return Room { area, ..own };
                }
                let far = |r: &Rect| {
                    let d = |a: u32, b: u32, a2: u32, b2: u32| (2 * a + b).abs_diff(2 * a2 + b2) as u64;
                    d(r.0, r.2, mine.0, mine.2) + d(r.1, r.3, mine.1, mine.3)
                };
                let near = rects.iter().enumerate().filter(|(i, _)| *i != player).map(|(_, r)| r.0).min_by_key(far);
                // Next to the player's own area when the other one is below it.
                near.map(|area| Room { area, wide: false, top: area.1 >= mine.1 + mine.3 }).unwrap_or(own)
            }
        }
    }

    pub fn overlaps(&self, o: &Room) -> bool {
        let (a, b) = (self.area, o.area);
        a.0 < b.0 + b.2 && b.0 < a.0 + a.2 && a.1 < b.1 + b.3 && b.1 < a.1 + a.3
    }

    /// The keyboard's window. Steam's has keys of 66 on a screen 1280 wide.
    fn window(&self) -> (i32, i32, i32, i32) {
        let (x, y, w, h) = self.area;
        let (kw, kh) = if self.wide { (w, (w * 21 / 80).min(h * 2 / 5)) } else { (w.min(h * 40 / 21), w.min(h * 40 / 21) * 21 / 80) };
        ((x + (w - kw) / 2) as i32, (if self.top { y } else { y + h - kh }) as i32, kw as i32, kh as i32)
    }

    pub fn args(&self) -> Vec<String> {
        let (x, y, w, h) = self.area;
        [x, y, w, h, self.wide as u32, self.top as u32].map(|v| v.to_string()).to_vec()
    }
}

type P = *mut c_void;

unsafe extern "C" {
    fn dlopen(file: *const c_char, flags: c_int) -> P;
    fn dlsym(lib: P, name: *const c_char) -> P;
}

/// Types on an X screen, as if on a real keyboard there (XTest).
struct Typist {
    dpy: P,
    keycode: unsafe extern "C" fn(P, c_ulong) -> u8,
    keysym: unsafe extern "C" fn(P, u8, c_int, c_int) -> c_ulong,
    fake: unsafe extern "C" fn(P, c_uint, c_int, c_ulong) -> c_int,
    flush: unsafe extern "C" fn(P) -> c_int,
}

const SHIFT: c_ulong = 0xffe1;
const ALT_GR: c_ulong = 0xfe03;

impl Typist {
    fn new(display: &str) -> Result<Typist, String> {
        let find = |lib: &str, name: &str| unsafe {
            let l = dlopen(cstr(lib).as_ptr(), 2);
            let f = if l.is_null() { l } else { dlsym(l, cstr(name).as_ptr()) };
            if f.is_null() { Err(format!("{name} not found in {lib}")) } else { Ok(f) }
        };
        let (x11, xtst) = ("libX11.so.6", "libXtst.so.6");
        // SAFETY: the signatures are those of Xlib.h, XKBlib.h and XTest.h.
        unsafe {
            let open: unsafe extern "C" fn(*const c_char) -> P = std::mem::transmute(find(x11, "XOpenDisplay")?);
            let t = Typist {
                dpy: open(cstr(display).as_ptr()),
                keycode: std::mem::transmute::<P, unsafe extern "C" fn(P, c_ulong) -> u8>(find(x11, "XKeysymToKeycode")?),
                keysym: std::mem::transmute::<P, unsafe extern "C" fn(P, u8, c_int, c_int) -> c_ulong>(find(x11, "XkbKeycodeToKeysym")?),
                fake: std::mem::transmute::<P, unsafe extern "C" fn(P, c_uint, c_int, c_ulong) -> c_int>(find(xtst, "XTestFakeKeyEvent")?),
                flush: std::mem::transmute::<P, unsafe extern "C" fn(P) -> c_int>(find(x11, "XFlush")?),
            };
            if t.dpy.is_null() { Err(format!("cannot open the player's X screen {display}")) } else { Ok(t) }
        }
    }

    /// Presses the key with an X key symbol.
    fn press(&self, sym: u32) {
        let sym = sym as c_ulong;
        unsafe {
            let code = (self.keycode)(self.dpy, sym);
            let level = (0..4).find(|l| code != 0 && (self.keysym)(self.dpy, code, 0, *l) == sym);
            let Some(level) = level else {
                println!("On-screen keyboard: this keyboard layout has no key for {sym:#x}");
                return;
            };
            let mut down: Vec<c_uint> = vec![];
            for (bit, modifier) in [(1, SHIFT), (2, ALT_GR)] {
                if level & bit != 0 {
                    down.push((self.keycode)(self.dpy, modifier) as c_uint);
                }
            }
            down.push(code as c_uint);
            for k in &down {
                (self.fake)(self.dpy, *k, 1, 0);
            }
            (self.flush)(self.dpy);
            std::thread::sleep(Duration::from_millis(30)); // some games only look once per picture
            for k in down.iter().rev() {
                (self.fake)(self.dpy, *k, 0, 0);
            }
            (self.flush)(self.dpy);
        }
    }
}

/// Holding X: the first repeat after 450 ms, then every 200 ms, as in Steam.
const REPEAT: [Duration; 2] = [Duration::from_millis(450), Duration::from_millis(200)];

/// big-picture-coop keyboard DISPLAY X Y W H WIDE TOP: the player's X screen, and a Room. Reads
/// "type code value" lines (evdev numbers of an Xbox 360 controller); stops at the end of them.
pub fn run(args: &[String]) -> Result<(), String> {
    let n: Vec<u32> = args.iter().skip(1).filter_map(|a| a.parse().ok()).collect();
    let &[x, y, w, h, wide, top] = n.as_slice() else { return Err("keyboard: DISPLAY X Y W H WIDE TOP".into()) };
    let mut room = Room { area: (x, y, w, h), wide: wide == 1, top: top == 1 };
    let typist = Typist::new(&args[0])?;
    let mut g = Gfx::above(Api::find()?, room.window())?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for l in std::io::stdin().lock().lines().map_while(Result::ok) {
            let v: Vec<i32> = l.split(' ').filter_map(|v| v.parse().ok()).collect();
            if let &[kind, code, value] = v.as_slice() {
                tx.send((kind as u16, code as u16, value)).ok();
            }
        }
    });
    let mut board = Board::new(false);
    let mut presses = Presses::default();
    let mut triggers = [false; 2];
    let mut bumper = false;
    let mut delete: Option<Instant> = None;
    loop {
        while g.api.poll().is_some() {}
        g.begin(BACK);
        let m = g.h * 3.0 / 224.0;
        let area = rect(m, m, g.w - 2.0 * m, g.h - 2.0 * m);
        board.draw(&mut g, area);
        g.end(None);
        // Everything that came in since: a stick sends far more than one event per picture.
        let mut next = match rx.recv_timeout(Duration::from_millis(30)) {
            Ok(e) => Some(e),
            Err(RecvTimeoutError::Timeout) => None,
            Err(_) => return Ok(()),
        };
        let mut todo = vec![];
        while let Some((kind, code, value)) = next {
            match (kind, code) {
                (3, 2 | 5) => {
                    let t = &mut triggers[(code == 5) as usize];
                    let down = value > if *t { 60 } else { 110 };
                    if down && !*t && code == 5 {
                        todo.push(board.hit(Key::Enter));
                    }
                    *t = down;
                }
                (1, 310) => bumper = value == 1,
                (1, 317) if value == 1 => todo.push(board.hit(Key::Caps)),
                (1, 315) if value == 1 => todo.push(Press::Move),
                (1, 315 | 317) => {}
                (1, 307) => {
                    delete = (value == 1).then(|| Instant::now() + REPEAT[0]);
                    if value == 1 {
                        todo.push(board.hit(Key::Backspace));
                    }
                }
                _ => match presses.event(kind, code, value) {
                    Some(Action::Ok) => todo.push(board.press()),
                    Some(Action::Back) => todo.push(Press::Close),
                    Some(Action::Y) => todo.push(board.hit(Key::Space)),
                    Some(a) => board.step(a),
                    None => {}
                },
            }
            board.held = triggers[0] || bumper;
            next = rx.try_recv().ok();
        }
        if let Some(a) = presses.repeat() {
            board.step(a);
        }
        if delete.is_some_and(|t| Instant::now() >= t) {
            delete = Some(Instant::now() + REPEAT[1]);
            todo.push(board.hit(Key::Backspace));
        }
        for p in todo {
            match p {
                Press::Type(sym) => typist.press(sym),
                Press::Paste => g.clipboard().chars().filter(|c| !c.is_control()).for_each(|c| typist.press(c as u32)),
                Press::Move => {
                    room.top = !room.top;
                    let (x, y, ..) = room.window();
                    g.place(x, y);
                }
                Press::Close | Press::Done => return Ok(()),
                Press::None => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn char_at(b: &Board) -> Option<(char, char)> {
        match row(b.at.0, b.menu)[b.at.1].0 {
            Key::Char(l, h) => Some((l, h)),
            _ => None,
        }
    }

    #[test]
    fn rows_are_full_and_staggered() {
        for (r, menu) in (0..ROWS).flat_map(|r| [(r, true), (r, false)]) {
            let (_, x, w) = *row(r, menu).last().unwrap();
            assert!((x + w - 100.0).abs() < 0.01, "row {r}");
        }
        let starts: Vec<f32> = (0..4).map(|r| (row(r, false)[1].1 * 10.0).round() / 10.0).collect();
        assert_eq!(starts, [3.3, 7.0, 9.4, 14.0]);
        assert_eq!([0, 1, 2, 3].map(|r| row(r, false).len()), [14, 14, 13, 12]);
    }

    #[test]
    fn moves_over_the_keys() {
        let mut b = Board::new(false);
        assert_eq!(char_at(&b), Some(('g', 'G')));
        b.step(Action::Up);
        assert_eq!(char_at(&b), Some(('t', 'T')));
        for _ in 0..3 {
            b.step(Action::Down); // g, v, Space
        }
        assert_eq!(b.at, (4, 0));
        b.step(Action::Up);
        assert_eq!(char_at(&b), Some(('v', 'V'))); // back where it came from
        b.select(1, 0);
        b.step(Action::Left);
        assert_eq!(char_at(&b), Some(('\\', '|')));
    }

    #[test]
    fn shift_and_caps_lock() {
        let mut b = Board::new(false);
        let type_at = |b: &mut Board, r, c| {
            b.select(r, c);
            match b.press() {
                Press::Type(s) => char::from_u32(s).unwrap(),
                _ => '-',
            }
        };
        assert_eq!(type_at(&mut b, 0, 1), '1');
        type_at(&mut b, 3, 0); // Shift, for one character
        assert_eq!(type_at(&mut b, 0, 1), '!');
        assert_eq!(type_at(&mut b, 0, 1), '1');
        type_at(&mut b, 3, 0);
        type_at(&mut b, 3, 0); // locked
        assert_eq!([type_at(&mut b, 1, 1), type_at(&mut b, 1, 1)], ['Q', 'Q']);
        type_at(&mut b, 3, 11); // off
        assert_eq!(type_at(&mut b, 1, 1), 'q');
        type_at(&mut b, 2, 0); // Caps: letters only
        assert_eq!([type_at(&mut b, 1, 1), type_at(&mut b, 0, 1)], ['Q', '1']);
        b.held = true;
        assert_eq!([type_at(&mut b, 1, 1), type_at(&mut b, 0, 1), type_at(&mut b, 0, 1)], ['q', '!', '!']);
        b.select(4, 4);
        assert_eq!(b.press(), Press::Move);
    }

    #[test]
    fn a_place_for_every_setting() {
        let mon = [(0, 0, 1920, 1080), (1920, 0, 2560, 1440)];
        let rects = |id: &str| crate::layout::by_id(id).unwrap().rects(&mon).unwrap();
        let (four, two) = (rects("4-grid"), rects("side-by-side"));
        assert_eq!(Room::new(Place::Own, 1, &two, &mon).window(), (960, 828, 960, 252));
        assert_eq!(Room::new(Place::Own, 0, &rects("top-bottom"), &mon).window(), (446, 271, 1028, 269));
        assert_eq!(Room::new(Place::Full, 1, &two, &mon).window(), (0, 648, 1920, 432));
        // Over another player when there is no spare monitor: across the edge between them.
        assert_eq!(Room::new(Place::Other, 0, &four, &mon[..1]), Room { area: (0, 540, 960, 540), wide: false, top: true });
        assert_eq!(Room::new(Place::Other, 3, &four, &mon[..1]), Room { area: (960, 0, 960, 540), wide: false, top: false });
        assert_eq!(Room::new(Place::Other, 0, &two, &mon[..1]).area, (960, 0, 960, 1080));
        assert_eq!(Room::new(Place::Other, 0, &rects("2-screens"), &mon).area, mon[1]);
        // On the spare monitor everybody has their own part.
        assert_eq!(Room::new(Place::Other, 3, &four, &mon).area, (3200, 720, 1280, 720));
        let all: Vec<Room> = (0..4).map(|p| Room::new(Place::Other, p, &four, &mon)).collect();
        assert!(!all[0].overlaps(&all[1]) && !all[1].overlaps(&all[3]) && all[2].overlaps(&all[2]));
    }
}
