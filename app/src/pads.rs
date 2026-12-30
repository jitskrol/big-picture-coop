// SPDX-License-Identifier: GPL-3.0-or-later
//! Game controllers, found through /proc and /sys only.

use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Pad {
    pub event: String,
    pub js: String,
    pub name: String,
    /// A Steam Input virtual pad (uinput) rather than a physical controller.
    pub steam_virtual: bool,
    /// The Steam Deck's own controls, seen through a Steam virtual pad.
    pub deck_controls: bool,
}

impl Pad {
    /// A short name for people.
    pub fn label(&self) -> String {
        let n = self.name.to_lowercase();
        if self.deck_controls || n.contains("steam deck") {
            "Steam Deck controls".into()
        } else if self.steam_virtual {
            format!("Steam controller {}", self.name.rsplit(' ').next().and_then(|n| n.parse::<u32>().ok()).unwrap_or(0) + 1)
        } else if n.contains("360") {
            "Xbox 360 controller".into()
        } else {
            self.name.trim_start_matches("Microsoft ").to_string()
        }
    }
}

pub fn list() -> Vec<Pad> {
    // BPCOOP_INPUT_DEVICES: another file in the same format (testing).
    let file = std::env::var("BPCOOP_INPUT_DEVICES").unwrap_or("/proc/bus/input/devices".into());
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut out = vec![];
    let deck = deck_slots();
    for block in text.split("\n\n") {
        let mut name = String::new();
        let mut handlers = String::new();
        for l in block.lines() {
            if let Some(n) = l.strip_prefix("N: Name=") {
                name = n.trim_matches('"').to_string();
            } else if let Some(h) = l.strip_prefix("H: Handlers=") {
                handlers = h.to_string();
            }
        }
        let words: Vec<&str> = handlers.split_whitespace().collect();
        let js = words.iter().find(|w| w.starts_with("js")).map(|s| s.to_string());
        let ev = words.iter().find(|w| w.starts_with("event")).map(|s| s.to_string());
        // A controller's accelerometer/gyro (the Steam Deck's, a DualSense's) is its own joystick
        // device but no controller to give a player.
        if name.ends_with("Motion Sensors") {
            continue;
        }
        if let (Some(js), Some(event)) = (js, ev) {
            let dev = std::fs::canonicalize(format!("/sys/class/input/{event}/device")).unwrap_or_default();
            let steam_virtual = dev.starts_with("/sys/devices/virtual/input");
            let deck_controls = steam_virtual && deck.iter().any(|s| Some(s.as_str()) == name.rsplit(' ').next());
            out.push(Pad { event, js, name, steam_virtual, deck_controls });
        }
    }
    out
}

/// The controllers to name on screen. Steam makes a virtual copy of every controller, so those only
/// count when there are more of them than real ones: controllers of the device that Steam Remote Play
/// streams to exist here as a virtual one only.
pub fn found(all: &[Pad]) -> Vec<&Pad> {
    let (copies, mut out): (Vec<&Pad>, Vec<&Pad>) = all.iter().partition(|p| p.steam_virtual && !p.deck_controls);
    let real = out.iter().filter(|p| !p.steam_virtual).count();
    out.extend(copies.into_iter().skip(real));
    out
}

/// A Valve device (Steam Deck, Steam Controller): the hid-steam kernel driver owns it.
pub fn is_valve(event: &str) -> bool {
    std::fs::read_to_string(format!("/sys/class/input/{event}/device/id/vendor"))
        .map(|v| v.trim() == "28de")
        .unwrap_or(false)
}

/// hidraw nodes of the same physical device as an event node.
pub fn hidraw_for(event: &str) -> Vec<String> {
    let mut cur: PathBuf = match std::fs::canonicalize(format!("/sys/class/input/{event}/device")) {
        Ok(p) => p,
        Err(_) => return vec![],
    };
    while cur != Path::new("/") {
        let h = cur.join("hidraw");
        if h.is_dir() {
            return std::fs::read_dir(h)
                .map(|rd| rd.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
        }
        if !cur.pop() {
            break;
        }
    }
    vec![]
}

/// Controllers named by the user, in player order: each item is an event node (event18) or part
/// of a controller's name ("360", "wireless", case ignored). A real controller is preferred
/// over a Steam virtual pad of the same name, and no controller is used twice.
///
/// "none" gives a player no controller (keyboard and mouse).
fn pick(all: &[Pad], list: &str) -> Result<Vec<Option<Pad>>, String> {
    let mut out: Vec<Option<Pad>> = vec![];
    for item in list.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let want = item.to_lowercase();
        if want == "none" {
            out.push(None);
            continue;
        }
        let free = |p: &&Pad| !out.iter().flatten().any(|o| o.event == p.event);
        let hit = all.iter().filter(free).find(|p| p.event == item).or_else(|| {
            let named = |virt: bool| all.iter().filter(free).find(|p| p.steam_virtual == virt && p.name.to_lowercase().contains(&want));
            named(false).or_else(|| named(true))
        });
        match hit {
            Some(p) => out.push(Some(p.clone())),
            None => return Err(format!("--pads: no free controller matches \"{item}\" (see: big-picture-coop pads)")),
        }
    }
    Ok(out)
}

/// Started by Steam with Steam Input on: the virtual pads ("X-Box 360 pad N", slot N) that carry
/// the Deck's own controls, as Steam's list says right now (it can change after a game starts).
fn deck_slots() -> Vec<String> {
    let text = std::env::var("SteamVirtualGamepadInfo").ok().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_default();
    let (mut slot, mut out) = ("", vec![]);
    for l in text.lines() {
        if let Some(s) = l.strip_prefix("[slot ") {
            slot = s.trim_end_matches(']');
        } else if l == "type=steam" {
            out.push(slot.to_string());
        }
    }
    out
}

/// Pick controllers in player order: the ones named with --pads, else the real controllers
/// (the Deck's own controls last) when there are enough. Otherwise, started by Steam in Game
/// Mode, the Steam virtual pads, the Deck's own controls last.
///
/// Real controllers are preferred: the game's environment then loses Steam's list of
/// controllers to ignore (launch.rs). Matching a real controller to its virtual twin through
/// Steam's slot list is not reliable: Steam rewrites that list after the game has started (seen
/// on the Deck: the slot of the Xbox Wireless pad became the Deck's controls).
/// One entry per player; None is no controller.
pub fn choose(all: &[Pad], players: usize, wanted: Option<&str>) -> Result<Vec<Option<Pad>>, String> {
    let mut v = match wanted {
        Some(list) => pick(all, list)?,
        None => automatic(all, players).into_iter().map(Some).collect(),
    };
    v.resize(players, None);
    Ok(v)
}

fn automatic(all: &[Pad], players: usize) -> Vec<Pad> {
    let mut real: Vec<Pad> = all.iter().filter(|p| !p.steam_virtual).cloned().collect();
    real.sort_by_key(|p| p.name.to_lowercase().contains("steam deck"));
    let virt: Vec<Pad> = all.iter().filter(|p| p.steam_virtual).cloned().collect();
    if real.len() >= players || virt.len() <= real.len() {
        return real;
    }
    println!("Using Steam Input virtual pads (not enough real controllers visible).");
    let mut out = virt;
    out.sort_by_key(|v| v.deck_controls);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pad(event: &str, steam_virtual: bool, deck_controls: bool) -> Pad {
        Pad { event: event.into(), js: String::new(), name: event.into(), steam_virtual, deck_controls }
    }

    fn names(all: &[Pad]) -> Vec<String> {
        found(all).iter().map(|p| p.event.clone()).collect()
    }

    #[test]
    fn streamed_controllers_are_found() {
        let (real, copy, streamed, deck) = (pad("real", false, false), pad("copy", true, false), pad("streamed", true, false), pad("deck", true, true));
        assert_eq!(names(&[real.clone(), copy.clone()]), ["real"]); // Steam's copy is not another one
        assert_eq!(names(&[streamed.clone()]), ["streamed"]);
        assert_eq!(names(&[real.clone(), copy, streamed]), ["real", "streamed"]);
        assert_eq!(names(&[deck.clone(), real]), ["deck", "real"]);
        assert!(names(&[]).is_empty());
    }
}
