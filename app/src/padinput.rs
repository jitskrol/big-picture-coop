// SPDX-License-Identifier: GPL-3.0-or-later
//! Controller input for the menu, read straight from the kernel (evdev).
//!
//! Not through SDL: the menu has to know which device node a press came from, to give exactly that
//! controller to a player. With Steam running one press can arrive three times: from the real
//! controller, from Steam's virtual copy of it, and as a key press of Steam's desktop layout.

use crate::pads::{self, Pad};
use std::collections::HashMap;
use std::fs::File;
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Action {
    Up,
    Down,
    Left,
    Right,
    Ok,
    Back,
    X,
    Y,
}

unsafe extern "C" {
    fn ioctl(fd: i32, req: u64, ...) -> i32;
}

struct Dev {
    pad: Pad,
    file: File,
    presses: Presses,
}

/// Turns a controller's events into presses.
pub struct Presses {
    /// Left stick x and y: middle and half range.
    stick: [(f32, f32); 2],
    stick_at: [i8; 2],
    held: Option<(Action, Instant)>,
}

/// For a virtual controller (vpad.rs).
impl Default for Presses {
    fn default() -> Self {
        Presses { stick: [(0.0, 32767.0); 2], stick_at: [0, 0], held: None }
    }
}

#[derive(Default)]
pub struct PadInput {
    devs: Vec<Dev>,
    scanned: Option<Instant>,
}

const DIRS: [[Action; 2]; 2] = [[Action::Left, Action::Right], [Action::Up, Action::Down]];

impl PadInput {
    /// Connected controllers (looked up again every 2 seconds).
    pub fn pads(&self) -> Vec<Pad> {
        self.devs.iter().map(|d| d.pad.clone()).collect()
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Is a button down on any controller right now?
    pub fn any_down(&self) -> bool {
        self.devs.iter().any(|d| {
            let mut keys = [0u8; 96];
            unsafe { ioctl(d.file.as_raw_fd(), 0x8060_4518, keys.as_mut_ptr()) }; // EVIOCGKEY
            (304..=318usize).any(|k| keys[k / 8] >> (k % 8) & 1 == 1)
        })
    }

    fn scan(&mut self) {
        if self.scanned.map(|t| t.elapsed() < Duration::from_secs(2)).unwrap_or(false) {
            return;
        }
        self.scanned = Some(Instant::now());
        let now = pads::list();
        self.devs.retain(|d| now.iter().any(|p| p.event == d.pad.event && p.name == d.pad.name));
        for pad in now {
            if let Some(d) = self.devs.iter_mut().find(|d| d.pad.event == pad.event) {
                d.pad = pad;
                continue;
            }
            let path = format!("/dev/input/{}", pad.event);
            let Ok(file) = std::fs::OpenOptions::new().read(true).custom_flags(0o4000).open(&path) else { continue }; // O_NONBLOCK
            let stick = [0u64, 1].map(|axis| {
                let mut abs = [0i32; 6]; // value, minimum, maximum, fuzz, flat, resolution
                let ok = unsafe { ioctl(file.as_raw_fd(), 0x8018_4540 + axis, abs.as_mut_ptr()) } >= 0; // EVIOCGABS
                let (lo, hi) = if ok && abs[2] > abs[1] { (abs[1] as f32, abs[2] as f32) } else { (-32768.0, 32767.0) };
                ((lo + hi) / 2.0, (hi - lo) / 2.0)
            });
            self.devs.push(Dev { pad, file, presses: Presses { stick, ..Default::default() } });
        }
        // Same order as the kernel's list.
        self.devs.sort_by_key(|d| d.pad.event.trim_start_matches("event").parse::<u32>().unwrap_or(0));
    }

    /// New presses (and repeats of a held direction) with the controller they came from.
    pub fn poll(&mut self) -> Vec<(Action, Pad)> {
        self.scan();
        let mut out = vec![];
        self.devs.retain_mut(|d| {
            let mut buf = [0u8; 24 * 64];
            loop {
                let n = match d.file.read(&mut buf) {
                    Ok(0) => return false,
                    Ok(n) => n,
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(_) => return false, // unplugged
                };
                for ev in buf[..n].chunks_exact(24) {
                    let kind = u16::from_ne_bytes([ev[16], ev[17]]);
                    let code = u16::from_ne_bytes([ev[18], ev[19]]);
                    let value = i32::from_ne_bytes([ev[20], ev[21], ev[22], ev[23]]);
                    if let Some(action) = d.presses.event(kind, code, value) {
                        out.push((action, d.pad.clone()));
                    }
                }
            }
            if let Some(action) = d.presses.repeat() {
                out.push((action, d.pad.clone()));
            }
            true
        });
        out
    }
}

impl Presses {
    fn decode(&mut self, kind: u16, code: u16, value: i32) -> Option<(Action, bool)> {
        match (kind, code) {
            (1, _) if value < 2 => {
                let a = match code {
                    304 => Action::Ok,
                    305 => Action::Back,
                    307 => Action::X,
                    308 => Action::Y,
                    315 => Action::Ok, // Start
                    544 => Action::Up,
                    545 => Action::Down,
                    546 => Action::Left,
                    547 => Action::Right,
                    _ => return None,
                };
                Some((a, value == 1))
            }
            // D-pad as a hat
            (3, 16 | 17) => Some((DIRS[code as usize - 16][(value > 0) as usize], value != 0)),
            // Left stick
            (3, 0 | 1) => {
                let i = code as usize;
                let v = (value as f32 - self.stick[i].0) / self.stick[i].1;
                let was = self.stick_at[i];
                let at = if v.abs() > 0.6 { v.signum() as i8 } else if v.abs() < 0.4 { 0 } else { was };
                self.stick_at[i] = at;
                (at != was).then(|| (DIRS[i][(at > 0) as usize], at != 0))
            }
            _ => None,
        }
    }

    /// The press in an event, if any; a direction then repeats (see `repeat`) until it is let go.
    pub fn event(&mut self, kind: u16, code: u16, value: i32) -> Option<Action> {
        let (action, down) = self.decode(kind, code, value)?;
        let direction = matches!(action, Action::Up | Action::Down | Action::Left | Action::Right);
        self.held = (down && direction).then(|| (action, Instant::now() + Duration::from_millis(400)));
        down.then_some(action)
    }

    pub fn repeat(&mut self) -> Option<Action> {
        let (action, _) = self.held.filter(|h| Instant::now() >= h.1)?;
        self.held = Some((action, Instant::now() + Duration::from_millis(110)));
        Some(action)
    }
}

/// Lets one press through once, when it arrives from several sources at nearly the same time.
#[derive(Default)]
pub struct Once(HashMap<Action, (String, Instant)>);

impl Once {
    pub fn accept(&mut self, a: Action, source: &str) -> bool {
        if let Some((s, t)) = self.0.get(&a) {
            if s != source && t.elapsed() < Duration::from_millis(120) {
                return false;
            }
        }
        self.0.insert(a, (source.to_string(), Instant::now()));
        true
    }
}
