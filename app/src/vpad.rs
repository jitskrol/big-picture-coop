// SPDX-License-Identifier: GPL-3.0-or-later
//! One virtual controller per player (uinput), fed from the player's real one.
//!
//! The game gets a controller that is always there: a real one that loses its connection, runs
//! out of battery or is unplugged comes back to the same player, without the game noticing more
//! than released buttons. It also means no game ever sees a real controller, so a reconnected one
//! cannot show up in another player's game.
//!
//! It looks like the pads Steam Input makes (an Xbox 360 controller to games), which the Steam
//! client itself leaves alone.

use crate::osk::Room;
use crate::pads::{self, Pad};
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

unsafe extern "C" {
    fn ioctl(fd: i32, req: u64, ...) -> i32;
    fn poll(fds: *mut PollFd, n: u64, timeout: i32) -> i32;
}

const EV_KEY: u16 = 1;
const EV_ABS: u16 = 3;
const EV_FF: u16 = 0x15;
const EV_UINPUT: u16 = 0x101;
const BUTTONS: [u16; 11] = [304, 305, 307, 308, 310, 311, 314, 315, 316, 317, 318];
/// Axis, lowest and highest value: sticks, triggers, D-pad.
const AXES: [(u16, i32, i32); 8] =
    [(0, -32768, 32767), (1, -32768, 32767), (3, -32768, 32767), (4, -32768, 32767), (2, 0, 255), (5, 0, 255), (16, -1, 1), (17, -1, 1)];

/// What makes a controller the same one after a reconnect.
#[derive(Clone, Debug, PartialEq)]
struct Id {
    /// Bluetooth address or serial number; often empty over USB.
    uniq: String,
    ids: String,
    name: String,
    steam_virtual: bool,
}

impl Id {
    fn of(p: &Pad) -> Id {
        let read = |f: &str| std::fs::read_to_string(format!("/sys/class/input/{}/device/{f}", p.event)).unwrap_or_default().trim().to_string();
        Id { uniq: read("uniq"), ids: format!("{}:{}", read("id/vendor"), read("id/product")), name: p.name.clone(), steam_virtual: p.steam_virtual }
    }

    fn same(&self, o: &Id) -> bool {
        if self.uniq.is_empty() || o.uniq.is_empty() { self == o } else { self.uniq == o.uniq }
    }
}

/// What every player uses: the controller, and the event node while it is connected.
type Users = Arc<Mutex<Vec<(Id, Option<String>)>>>;

/// The X screen each player's game is on (display name, where the keyboard goes), once it is there.
pub type Screens = Arc<Mutex<HashMap<usize, (String, Room)>>>;

/// Two buttons that open and close the on-screen keyboard: hold the first, press the second.
/// The game of a player who types gets no buttons meanwhile.
pub struct Keyboard {
    pub buttons: Option<(u16, u16)>,
    /// coop-wm.py reads who types from here ("keyboard N", 0: nobody).
    pub players_file: PathBuf,
    pub open: Mutex<Open>,
    pub screens: Screens,
}

/// Who types, and the keyboard's process (osk.rs).
type Open = HashMap<usize, Child>;

/// Choices for --keyboard-button, the first one is the default.
pub const KEYBOARD_BUTTONS: [(&str, &str, Option<(u16, u16)>); 6] = [
    ("l3+r3", "Both sticks pressed", Some((317, 318))),
    ("select+x", "Select + X", Some((314, 307))),
    ("select+y", "Select + Y", Some((314, 308))),
    ("select+a", "Select + A", Some((314, 304))),
    ("select+b", "Select + B", Some((314, 305))),
    ("off", "Off", None),
];

/// What a press means for the on-screen keyboard.
#[derive(Debug, PartialEq)]
enum Press {
    Game,
    Toggle,
    Dismiss,
}

fn press(buttons: Option<(u16, u16)>, held: &[u16], code: u16, typing: bool) -> Press {
    let hit = buttons.is_some_and(|(a, b)| code == b && held.contains(&a) || (a, b) == (317, 318) && code == a && held.contains(&b));
    if typing && (code == 305 || code == 316) {
        Press::Dismiss // B and Guide
    } else if hit {
        Press::Toggle
    } else {
        Press::Game
    }
}

impl Keyboard {
    /// Tells coop-wm.py: the one who opened a keyboard last, else another who still types.
    fn note(&self, player: usize) {
        if let Ok(mut f) = std::fs::OpenOptions::new().append(true).open(&self.players_file) {
            writeln!(f, "keyboard {player}").ok();
        }
    }

    fn close(&self, open: &mut Open, player: usize) {
        let Some(mut c) = open.remove(&player) else { return };
        self.note(open.keys().min().copied().unwrap_or(0));
        drop(c.stdin.take()); // it stops then
        std::thread::spawn(move || c.wait());
    }

    fn open(&self, open: &mut Open, player: usize) {
        let screens = self.screens.lock().unwrap();
        let Some((display, room)) = screens.get(&player) else { return };
        println!("On-screen keyboard: open for player {player} on {display}");
        // Two keyboards never cover each other, or type on the same screen (the desktop itself:
        // the text goes to the one player coop-wm.py gives the keyboard).
        let under: Vec<usize> =
            open.keys().filter(|p| screens.get(p).is_some_and(|s| s.0 == *display || s.1.overlaps(room))).copied().collect();
        under.into_iter().for_each(|p| self.close(open, p));
        let started = std::env::current_exe()
            .and_then(|me| crate::launch::command(me).args(["keyboard", display]).args(room.args()).stdin(Stdio::piped()).spawn());
        match started {
            Ok(c) => {
                open.insert(player, c);
                self.note(player);
            }
            Err(e) => println!("On-screen keyboard: {e}"),
        }
    }

    /// Takes what belongs to the on-screen keyboard out of a player's events.
    fn filter(&self, player: usize, b: &mut Buttons, events: Vec<(u16, u16, i32)>) -> Vec<(u16, u16, i32)> {
        let mut out = vec![];
        for e in events {
            let mut open = self.open.lock().unwrap();
            // The keyboard stopped by itself (its Close key).
            if open.get_mut(&player).is_some_and(|c| !matches!(c.try_wait(), Ok(None))) {
                self.close(&mut open, player);
            }
            let typing = open.contains_key(&player);
            let pressed = e.0 == EV_KEY && e.2 == 1 && !b.held.contains(&e.1);
            let released = e.0 == EV_KEY && e.2 == 0 && b.held.contains(&e.1);
            let what = if pressed { press(self.buttons, &b.held, e.1, typing) } else { Press::Game };
            if pressed {
                b.held.push(e.1);
                if b.release.take_if(|r| r.0 == e.1).is_some() {
                    out.push((EV_KEY, e.1, 0));
                }
            } else if released {
                b.held.retain(|h| *h != e.1);
            }
            // Let go too early, or another button: the waiting one was meant for the game.
            if let Some((code, _)) = b.waiting.take_if(|_| pressed || released).filter(|_| !typing) {
                out.push((EV_KEY, code, 1));
                if code == e.1 {
                    b.release = Some((code, Instant::now() + TAP));
                    continue;
                }
            }
            match what {
                Press::Toggle => b.waiting = Some((e.1, Instant::now() + HOLD)),
                Press::Dismiss => self.close(&mut open, player),
                Press::Game if typing => {
                    if let Some(to) = open.get_mut(&player).and_then(|c| c.stdin.as_mut()) {
                        writeln!(to, "{} {} {}", e.0, e.1, e.2).ok();
                    }
                }
                Press::Game => out.push(e),
            }
        }
        out
    }

    /// What has waited long enough.
    fn due(&self, player: usize, b: &mut Buttons) -> Vec<(u16, u16, i32)> {
        let now = Instant::now();
        let mut out = vec![];
        if let Some((code, _)) = b.release.take_if(|r| r.1 <= now) {
            out.push((EV_KEY, code, 0));
        }
        if let Some((code, _)) = b.waiting.take_if(|w| w.1 <= now) {
            let mut open = self.open.lock().unwrap();
            let ready = self.screens.lock().unwrap().contains_key(&player); // else the game is still starting
            if open.contains_key(&player) {
                self.close(&mut open, player);
            } else if ready {
                self.open(&mut open, player);
                out.extend(neutral());
            } else {
                out.push((EV_KEY, code, 1));
            }
        }
        out
    }
}

/// How long the keyboard's two buttons must be held together.
const HOLD: Duration = Duration::from_millis(400);
/// A press that is passed on late lasts this long, so that games see it.
const TAP: Duration = Duration::from_millis(60);

/// A player's buttons. The first of the keyboard's two buttons goes to the game at once; the
/// second waits until it is clear whether it is for the keyboard.
#[derive(Default)]
struct Buttons {
    held: Vec<u16>,
    waiting: Option<(u16, Instant)>,
    release: Option<(u16, Instant)>,
}

impl Buttons {
    /// Milliseconds until Keyboard::due() has something.
    fn wait(&self) -> Option<i32> {
        let t = self.waiting.into_iter().chain(self.release).map(|w| w.1).min()?;
        Some(t.saturating_duration_since(Instant::now()).as_millis() as i32 + 1)
    }
}

/// How a real controller's buttons and axes translate.
#[derive(Debug, PartialEq)]
struct Map {
    swap_xy: bool,
    right: (u16, u16),
    /// Trigger axes; None: they are buttons (312, 313).
    triggers: Option<(u16, u16)>,
    /// The axes 16 and 17 are the D-pad.
    hat: bool,
}

impl Map {
    /// None: not a controller we know the layout of.
    fn new(ids: &str, key: impl Fn(u16) -> bool, abs: impl Fn(u16) -> bool) -> Option<Map> {
        if !key(304) || !abs(0) || !abs(1) {
            return None;
        }
        // Sony and Nintendo drivers name the buttons by place, Xbox drivers by letter.
        let swap_xy = ids.starts_with("054c") || ids.starts_with("057e");
        if ids.starts_with("28de") && abs(20) && abs(21) {
            return Some(Map { swap_xy, right: (3, 4), triggers: Some((21, 20)), hat: false }); // Steam Deck, Steam Controller
        }
        let rx = abs(3) && abs(4);
        let triggers = if abs(9) && abs(10) {
            Some((10, 9)) // Xbox over Bluetooth: brake and gas
        } else if rx && abs(2) && abs(5) {
            Some((2, 5))
        } else {
            None
        };
        Some(Map { swap_xy, right: if rx { (3, 4) } else { (2, 5) }, triggers, hat: abs(16) })
    }

    /// The event for the virtual controller; `range` is the real axis' lowest and highest value.
    fn event(&self, kind: u16, code: u16, value: i32, range: (i32, i32)) -> Option<(u16, u16, i32)> {
        match kind {
            EV_KEY if value > 1 => None, // key repeat
            EV_KEY => match code {
                307 | 308 if self.swap_xy => Some((EV_KEY, 615 - code, value)),
                158 => Some((EV_KEY, 314, value)), // "View" on older Xbox firmware
                312 | 313 if self.triggers.is_none() => Some((EV_ABS, if code == 312 { 2 } else { 5 }, value * 255)),
                544 | 545 => Some((EV_ABS, 17, if code == 544 { -value } else { value })),
                546 | 547 => Some((EV_ABS, 16, if code == 546 { -value } else { value })),
                c if BUTTONS.contains(&c) => Some((EV_KEY, c, value)),
                _ => None,
            },
            EV_ABS => {
                let to = match code {
                    0 | 1 => code,
                    16 | 17 if self.hat => return Some((EV_ABS, code, value.signum())),
                    c if c == self.right.0 => 3,
                    c if c == self.right.1 => 4,
                    c if self.triggers.is_some_and(|t| c == t.0) => 2,
                    c if self.triggers.is_some_and(|t| c == t.1) => 5,
                    _ => return None,
                };
                let (_, lo, hi) = AXES.iter().find(|a| a.0 == to)?;
                let (rlo, rhi) = (range.0 as i64, (range.1 as i64).max(range.0 as i64 + 1));
                let v = *lo as i64 + ((value as i64).clamp(rlo, rhi) - rlo) * (*hi as i64 - *lo as i64) / (rhi - rlo);
                Some((EV_ABS, to, v as i32))
            }
            _ => None,
        }
    }
}

struct Source {
    file: File,
    map: Map,
    ranges: [(i32, i32); 64],
    /// Effects of the virtual controller -> of this one.
    effects: HashMap<i16, i16>,
}

impl Source {
    fn open(event: &str, id: &Id) -> Option<Source> {
        let path = format!("/dev/input/{event}");
        let open = |w| std::fs::OpenOptions::new().read(true).write(w).custom_flags(0o4000).open(&path); // O_NONBLOCK
        let file = open(true).or_else(|_| open(false)).ok()?; // read only: no rumble
        let fd = file.as_raw_fd();
        let (mut keys, mut abs) = ([0u8; 96], [0u8; 8]);
        unsafe {
            ioctl(fd, 0x8060_4521, keys.as_mut_ptr()); // EVIOCGBIT(EV_KEY)
            ioctl(fd, 0x8008_4523, abs.as_mut_ptr()); // EVIOCGBIT(EV_ABS)
        }
        let bit = |b: &[u8], n: u16| b[n as usize / 8] >> (n % 8) & 1 == 1;
        let map = Map::new(&id.ids, |k| bit(&keys, k), |a| bit(&abs, a))?;
        let mut ranges = [(-1, 1); 64];
        for a in (0..64).filter(|a| bit(&abs, *a)) {
            let v = absinfo(fd, a);
            ranges[a as usize] = (v[1], v[2]);
        }
        Some(Source { file, map, ranges, effects: HashMap::new() })
    }

    /// Everything as it is right now (after events were lost).
    fn state(&self) -> Vec<(u16, u16, i32)> {
        let fd = self.file.as_raw_fd();
        let mut keys = [0u8; 96];
        unsafe { ioctl(fd, 0x8060_4518, keys.as_mut_ptr()) }; // EVIOCGKEY
        let down: Vec<u16> = (0..768u16).filter(|k| keys[*k as usize / 8] >> (k % 8) & 1 == 1).collect();
        let mut out: Vec<(u16, u16, i32)> = neutral();
        out.extend(self.axes());
        out.extend(down.into_iter().filter_map(|k| self.map.event(EV_KEY, k, 1, (0, 1))));
        out
    }

    fn axes(&self) -> Vec<(u16, u16, i32)> {
        (0..64u16)
            .filter(|a| self.ranges[*a as usize] != (-1, 1))
            .filter_map(|a| self.map.event(EV_ABS, a, absinfo(self.file.as_raw_fd(), a)[0], self.ranges[a as usize]))
            .collect()
    }

    /// Rumble: hand an effect of the virtual controller on to this one.
    fn upload(&mut self, effect: &[u8; 48]) {
        let id = i16::from_ne_bytes([effect[2], effect[3]]);
        let mut e = *effect;
        e[2..4].copy_from_slice(&self.effects.get(&id).copied().unwrap_or(-1).to_ne_bytes());
        if unsafe { ioctl(self.file.as_raw_fd(), 0x4030_4580, e.as_mut_ptr()) } >= 0 { // EVIOCSFF
            self.effects.insert(id, i16::from_ne_bytes([e[2], e[3]]));
        }
    }
}

/// value, minimum, maximum, fuzz, flat, resolution
fn absinfo(fd: i32, axis: u16) -> [i32; 6] {
    let mut v = [0i32; 6];
    unsafe { ioctl(fd, 0x8018_4540 + axis as u64, v.as_mut_ptr()) }; // EVIOCGABS
    v
}

fn event(kind: u16, code: u16, value: i32) -> [u8; 24] {
    let mut e = [0u8; 24];
    e[16..18].copy_from_slice(&kind.to_ne_bytes());
    e[18..20].copy_from_slice(&code.to_ne_bytes());
    e[20..24].copy_from_slice(&value.to_ne_bytes());
    e
}

fn send(f: &mut File, events: &[(u16, u16, i32)]) {
    if events.is_empty() {
        return;
    }
    let mut b: Vec<u8> = events.iter().flat_map(|e| event(e.0, e.1, e.2)).collect();
    b.extend(event(0, 0, 0));
    f.write_all(&b).ok();
}

/// Nothing pressed, sticks in the middle.
fn neutral() -> Vec<(u16, u16, i32)> {
    let mut v: Vec<(u16, u16, i32)> = BUTTONS.iter().map(|b| (EV_KEY, *b, 0)).collect();
    v.extend(AXES.iter().map(|a| (EV_ABS, a.0, 0)));
    v
}

/// The virtual device, and its event and js nodes.
fn create(player: usize) -> Option<(File, String, String)> {
    let mut f = std::fs::OpenOptions::new().read(true).write(true).custom_flags(0o4000).open("/dev/uinput").ok()?;
    let fd = f.as_raw_fd();
    let set = |req: u64, v: u16| unsafe { ioctl(fd, req, v as i32) } >= 0;
    let mut ok = [EV_KEY, EV_ABS, EV_FF].iter().all(|e| set(0x4004_5564, *e));
    ok &= BUTTONS.iter().all(|b| set(0x4004_5565, *b));
    ok &= [0x50, 0x60].iter().all(|e| set(0x4004_556b, *e)); // FF_RUMBLE, FF_GAIN
    for (code, lo, hi) in AXES {
        let (fuzz, flat) = if hi > 255 { (16, 128) } else { (0, 0) };
        let mut a = [0i32; 7]; // struct uinput_abs_setup: code, then input_absinfo
        a[0] = code as i32;
        a[2..6].copy_from_slice(&[lo, hi, fuzz, flat]);
        ok &= set(0x4004_5567, code) && unsafe { ioctl(fd, 0x401c_5504, a.as_ptr()) } >= 0;
    }
    let mut s = [0u8; 92]; // struct uinput_setup: bus, vendor, product, version, name, effects
    for (i, v) in [3u16, 0x28de, 0x11ff, 0x110].iter().enumerate() {
        s[i * 2..i * 2 + 2].copy_from_slice(&v.to_ne_bytes());
    }
    let name = format!("{NAME} {player}");
    s[8..8 + name.len()].copy_from_slice(name.as_bytes());
    s[88..92].copy_from_slice(&16u32.to_ne_bytes());
    ok &= unsafe { ioctl(fd, 0x405c_5503, s.as_ptr()) >= 0 && ioctl(fd, 0x5501) >= 0 };
    let mut sys = [0u8; 64];
    ok &= unsafe { ioctl(fd, 0x8040_552c, sys.as_mut_ptr()) } >= 0; // UI_GET_SYSNAME
    if !ok {
        return None;
    }
    let sys = String::from_utf8_lossy(&sys).trim_end_matches('\0').to_string();
    let dir = Path::new("/sys/devices/virtual/input").join(sys);
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let names: Vec<String> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        let node = |p: &str| names.iter().find(|n| n.starts_with(p)).cloned();
        if let (Some(e), Some(j)) = (node("event"), node("js")) {
            // udev gives us access to them a moment later.
            if [&e, &j].iter().all(|n| File::open(format!("/dev/input/{n}")).is_ok()) {
                send(&mut f, &neutral());
                return Some((f, e, j));
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    None
}

pub const NAME: &str = "big-picture-coop player";

/// A virtual controller for every player that has one we know. None: that player's game gets the
/// real one. The devices live as long as this process.
pub fn start(players: &[(usize, Option<Pad>)], keyboard: Keyboard) -> Vec<Option<Pad>> {
    let real: Vec<(usize, Pad)> = players.iter().filter_map(|(n, p)| p.clone().map(|p| (*n, p))).collect();
    let users: Users = Arc::new(Mutex::new(real.iter().map(|(_, p)| (Id::of(p), Some(p.event.clone()))).collect()));
    let keyboard = Arc::new(keyboard);
    let mut out = vec![];
    for (n, pad) in players {
        let made = pad.as_ref().and_then(|pad| {
            let me = real.iter().position(|r| r.0 == *n)?;
            let source = Source::open(&pad.event, &Id::of(pad))?;
            let (dev, event, js) = create(*n)?;
            let (users, keyboard) = (users.clone(), keyboard.clone());
            let n = *n;
            std::thread::spawn(move || feed(dev, source, me, n, users, &keyboard));
            Some(Pad { event, js, name: pad.name.clone(), steam_virtual: true, deck_controls: pad.deck_controls })
        });
        if let (None, Some(p)) = (&made, pad) {
            println!("Player {n}: no virtual controller, the game gets {} itself", p.name);
        }
        out.push(made);
    }
    out
}

/// A lost controller that is back, or else another real one that nobody uses and that was not
/// there when this one was lost (the same one on a cable, a spare).
fn find(users: &Users, me: usize, before: &[String]) -> Option<(Id, String, Source)> {
    let all: Vec<(Id, Pad)> = pads::list().into_iter().filter(|p| !p.name.starts_with(NAME)).map(|p| (Id::of(&p), p)).collect();
    let mut users = users.lock().unwrap();
    let mine = users[me].0.clone();
    let free = |p: &Pad| !users.iter().any(|u| u.1.as_deref() == Some(p.event.as_str()));
    let others = |id: &Id| users.iter().enumerate().any(|(i, u)| i != me && u.1.is_none() && u.0.same(id));
    let hit = all.iter().find(|(id, p)| free(p) && mine.same(id)).or_else(|| {
        all.iter().find(|(id, p)| free(p) && !p.steam_virtual && !mine.steam_virtual && !before.contains(&p.event) && !others(id))
    })?;
    let source = Source::open(&hit.1.event, &hit.0)?; // not yet, when udev is still busy with it
    users[me] = (hit.0.clone(), Some(hit.1.event.clone()));
    Some((hit.0.clone(), hit.1.event.clone(), source))
}

fn feed(mut dev: File, first: Source, me: usize, player: usize, users: Users, keyboard: &Keyboard) {
    let mut source = Some(first);
    let mut effects: HashMap<i16, [u8; 48]> = HashMap::new();
    let mut before: Vec<String> = vec![];
    let mut buf = [0u8; 24 * 64];
    let mut buttons = Buttons::default();
    if let Some(s) = &source {
        send(&mut dev, &s.axes());
    }
    loop {
        let mut fds = [PollFd { fd: dev.as_raw_fd(), events: 1, revents: 0 }, PollFd { fd: -1, events: 1, revents: 0 }];
        if let Some(s) = &source {
            fds[1].fd = s.file.as_raw_fd();
        }
        let wait = buttons.wait().unwrap_or(if source.is_some() { -1 } else { 300 });
        unsafe { poll(fds.as_mut_ptr(), 2, wait) };
        send(&mut dev, &keyboard.due(player, &mut buttons));

        // From the real controller to the game.
        let mut lost = false;
        if let Some(s) = source.as_mut().filter(|_| fds[1].revents != 0) {
            match s.file.read(&mut buf) {
                Ok(n) if n > 0 => {
                    let mut out = vec![];
                    let mut dropped = false;
                    for e in buf[..n].chunks_exact(24) {
                        let (kind, code) = (u16::from_ne_bytes([e[16], e[17]]), u16::from_ne_bytes([e[18], e[19]]));
                        let value = i32::from_ne_bytes([e[20], e[21], e[22], e[23]]);
                        dropped |= (kind, code) == (0, 3);
                        if (kind, code) == (0, 0) {
                            let now = keyboard.filter(player, &mut buttons, std::mem::take(&mut out));
                            send(&mut dev, &now);
                        } else {
                            out.extend(s.map.event(kind, code, value, s.ranges[code as usize % 64]));
                        }
                    }
                    if dropped {
                        out = s.state();
                    }
                    let now = keyboard.filter(player, &mut buttons, out);
                    send(&mut dev, &now);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock || e.kind() == std::io::ErrorKind::Interrupted => {}
                _ => lost = true,
            }
        }
        if lost {
            source = None;
            buttons = Buttons::default();
            keyboard.close(&mut keyboard.open.lock().unwrap(), player); // it would miss released buttons
            send(&mut dev, &neutral());
            before = pads::list().into_iter().map(|p| p.event).collect();
            let mut u = users.lock().unwrap();
            if let Some(e) = u[me].1.take() {
                before.retain(|b| *b != e); // the same node number can come back as another one
            }
            println!("Player {player}: {} is disconnected, waiting for it (or another controller)", u[me].0.name);
        } else if source.is_none() {
            // A node that goes away may come back as a new controller.
            let now: Vec<String> = pads::list().into_iter().map(|p| p.event).collect();
            before.retain(|b| now.contains(b));
            if let Some((id, event, mut s)) = find(&users, me, &before) {
                println!("Player {player}: {} is connected ({event})", id.name);
                effects.values().for_each(|e| s.upload(e));
                send(&mut dev, &s.axes());
                source = Some(s);
            }
        }

        // From the game to the real controller: rumble.
        while fds[0].revents != 0 {
            let Ok(n) = dev.read(&mut buf) else { break };
            if n == 0 {
                break;
            }
            for e in buf[..n].to_vec().chunks_exact(24) {
                let (kind, code) = (u16::from_ne_bytes([e[16], e[17]]), u16::from_ne_bytes([e[18], e[19]]));
                let value = i32::from_ne_bytes([e[20], e[21], e[22], e[23]]);
                let fd = dev.as_raw_fd();
                match (kind, code) {
                    (EV_UINPUT, 1) => {
                        #[repr(align(8))]
                        struct Upload([u8; 104]); // request, result, effect, old effect
                        let mut u = Upload([0; 104]);
                        u.0[..4].copy_from_slice(&value.to_ne_bytes());
                        unsafe {
                            if ioctl(fd, 0xc068_55c8, u.0.as_mut_ptr()) < 0 {
                                continue;
                            }
                            u.0[4..8].fill(0);
                            ioctl(fd, 0x4068_55c9, u.0.as_mut_ptr());
                        }
                        let effect: [u8; 48] = u.0[8..56].try_into().unwrap();
                        effects.insert(i16::from_ne_bytes([effect[2], effect[3]]), effect);
                        if let Some(s) = &mut source {
                            s.upload(&effect);
                        }
                    }
                    (EV_UINPUT, 2) => {
                        let mut u = [value as u32, 0, 0]; // request, result, effect id
                        unsafe {
                            if ioctl(fd, 0xc00c_55ca, u.as_mut_ptr()) < 0 {
                                continue;
                            }
                            u[1] = 0;
                            ioctl(fd, 0x400c_55cb, u.as_mut_ptr());
                        }
                        effects.remove(&(u[2] as i16));
                        if let Some((s, id)) = source.as_mut().and_then(|s| s.effects.remove(&(u[2] as i16)).map(|id| (s, id))) {
                            unsafe { ioctl(s.file.as_raw_fd(), 0x4004_4581, id as i32) }; // EVIOCRMFF
                        }
                    }
                    (EV_FF, code) => {
                        if let Some(s) = &mut source {
                            let to = if code == 0x60 { Some(code) } else { s.effects.get(&(code as i16)).map(|i| *i as u16) };
                            if let Some(c) = to {
                                s.file.write_all(&event(EV_FF, c, value)).ok();
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(ids: &str, abs: &[u16]) -> Map {
        Map::new(ids, |k| k == 304, |a| abs.contains(&a)).unwrap()
    }

    fn child(c: &str) -> Child {
        std::process::Command::new(c).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap()
    }

    #[test]
    fn keyboard_buttons() {
        let x = Some((314, 307));
        assert_eq!(press(x, &[314], 307, false), Press::Toggle);
        assert_eq!(press(x, &[], 307, false), Press::Game);
        assert_eq!(press(x, &[314], 315, false), Press::Game); // Select+Start
        assert_eq!(press(x, &[], 305, true), Press::Dismiss);
        assert_eq!(press(Some((317, 318)), &[318], 317, false), Press::Toggle);
        assert_eq!(press(None, &[314], 307, false), Press::Game);
    }

    #[test]
    fn typing_player_is_muted() {
        let k = Keyboard { buttons: Some((314, 307)), players_file: "/nonexistent".into(), open: Mutex::new([(1, child("cat"))].into()), screens: Default::default() };
        let mut b = Buttons::default();
        assert!(k.filter(1, &mut b, vec![(EV_KEY, 304, 1), (EV_ABS, 0, 900), (EV_KEY, 304, 0)]).is_empty());
        assert_eq!(k.filter(2, &mut Buttons::default(), vec![(EV_KEY, 304, 1)]), vec![(EV_KEY, 304, 1)]);
        assert!(k.filter(1, &mut b, vec![(EV_KEY, 305, 1)]).is_empty()); // B closes the keyboard
        assert_eq!(k.filter(1, &mut b, vec![(EV_KEY, 305, 0), (EV_KEY, 304, 1)]).len(), 2);
    }

    #[test]
    fn own_keyboard_gets_the_presses() {
        let k = Keyboard { buttons: None, players_file: "/nonexistent".into(), open: Mutex::new([(1, child("cat"))].into()), screens: Default::default() };
        let mut b = Buttons::default();
        assert!(k.filter(1, &mut b, vec![(EV_KEY, 304, 1), (EV_ABS, 17, -1)]).is_empty());
        let mut heard = String::new();
        let mut c = k.open.lock().unwrap().remove(&1).unwrap();
        drop(c.stdin.take());
        c.stdout.take().unwrap().read_to_string(&mut heard).unwrap();
        assert_eq!(heard, "1 304 1\n3 17 -1\n");
        c.wait().unwrap();
        k.open.lock().unwrap().insert(1, c); // closed by itself: the game gets the controller back
        assert_eq!(k.filter(1, &mut b, vec![(EV_KEY, 304, 0)]).len(), 1);
        assert!(k.open.lock().unwrap().is_empty());
    }

    #[test]
    fn keyboard_needs_a_hold() {
        let k = Keyboard { buttons: Some((314, 307)), players_file: "/nonexistent".into(), open: Default::default(), screens: Default::default() };
        let mut b = Buttons::default();
        let (select, x) = ((EV_KEY, 314, 1), (EV_KEY, 307, 1));
        assert_eq!(k.filter(1, &mut b, vec![select, x]), vec![select]); // Select at once, X waits
        assert!(b.wait().is_some_and(|t| t > 300));
        assert!(k.due(1, &mut b).is_empty());
        assert_eq!(k.filter(1, &mut b, vec![(EV_KEY, 307, 0)]), vec![x]); // a short X is the game's
        assert!(b.waiting.is_none() && b.release.is_some());
        assert_eq!(k.filter(1, &mut b, vec![x]), vec![(EV_KEY, 307, 0)]);
        assert_eq!(k.filter(1, &mut b, vec![(EV_KEY, 314, 0)]), vec![x, (EV_KEY, 314, 0)]); // Select let go first
        assert_eq!(k.filter(1, &mut b, vec![(EV_KEY, 307, 0)]), vec![(EV_KEY, 307, 0)]);
        assert_eq!(k.filter(1, &mut b, vec![select, (EV_KEY, 315, 1)]).len(), 2); // Select+Start
    }

    #[test]
    fn layouts_of_known_controllers() {
        let xbox = map("045e:028e", &[0, 1, 2, 3, 4, 5, 16, 17]);
        assert_eq!(xbox.event(EV_KEY, 307, 1, (0, 1)), Some((EV_KEY, 307, 1)));
        assert_eq!(xbox.event(EV_ABS, 2, 1023, (0, 1023)), Some((EV_ABS, 2, 255)));
        assert_eq!(xbox.event(EV_ABS, 0, -32768, (-32768, 32767)), Some((EV_ABS, 0, -32768)));
        let bluetooth = map("045e:0b13", &[0, 1, 2, 5, 9, 10, 16, 17]);
        assert_eq!(bluetooth.event(EV_ABS, 5, 65535, (0, 65535)), Some((EV_ABS, 4, 32767)));
        assert_eq!(bluetooth.event(EV_ABS, 10, 1023, (0, 1023)), Some((EV_ABS, 2, 255)));
        assert_eq!(bluetooth.event(EV_ABS, 9, 0, (0, 1023)), Some((EV_ABS, 5, 0)));
        let sony = map("054c:0ce6", &[0, 1, 2, 3, 4, 5, 16, 17]);
        assert_eq!(sony.event(EV_KEY, 308, 1, (0, 1)), Some((EV_KEY, 307, 1))); // square is X
        let nintendo = map("057e:2009", &[0, 1, 3, 4, 16, 17]);
        assert_eq!(nintendo.event(EV_KEY, 313, 1, (0, 1)), Some((EV_ABS, 5, 255)));
        let deck = map("28de:1205", &[0, 1, 3, 4, 16, 17, 18, 19, 20, 21]);
        assert_eq!(deck.event(EV_ABS, 16, 900, (-32767, 32767)), None); // touchpad
        assert_eq!(deck.event(EV_KEY, 544, 1, (0, 1)), Some((EV_ABS, 17, -1)));
        assert!(Map::new("0079:0006", |k| k == 288, |_| true).is_none());
    }
}
