// SPDX-License-Identifier: GPL-3.0-or-later
//! Screen layouts: which part of which monitor each player gets.

use std::path::Path;
use std::process::Command;

/// x, y, width, height
pub type Rect = (u32, u32, u32, u32);

pub struct Layout {
    pub id: &'static str,
    pub label: &'static str,
    /// Each player's area: monitor, then x, y, width, height in halves of that monitor.
    pub areas: &'static [(usize, [u32; 4])],
}

/// The first layout with a given number of players is that number's default.
pub const LAYOUTS: &[Layout] = &[
    Layout { id: "full", label: "One player", areas: &[(0, [0, 0, 2, 2])] },
    Layout { id: "side-by-side", label: "Side by side", areas: &[(0, [0, 0, 1, 2]), (0, [1, 0, 1, 2])] },
    Layout { id: "top-bottom", label: "Top and bottom", areas: &[(0, [0, 0, 2, 1]), (0, [0, 1, 2, 1])] },
    Layout { id: "3-left", label: "Big left", areas: &[(0, [0, 0, 1, 2]), (0, [1, 0, 1, 1]), (0, [1, 1, 1, 1])] },
    Layout { id: "3-right", label: "Big right", areas: &[(0, [1, 0, 1, 2]), (0, [0, 0, 1, 1]), (0, [0, 1, 1, 1])] },
    Layout { id: "4-grid", label: "Four way", areas: &[(0, [0, 0, 1, 1]), (0, [1, 0, 1, 1]), (0, [0, 1, 1, 1]), (0, [1, 1, 1, 1])] },
    Layout { id: "2-screens", label: "One screen each", areas: &[(0, [0, 0, 2, 2]), (1, [0, 0, 2, 2])] },
    Layout {
        id: "4-screens-side-by-side",
        label: "Side by side, two screens",
        areas: &[(0, [0, 0, 1, 2]), (0, [1, 0, 1, 2]), (1, [0, 0, 1, 2]), (1, [1, 0, 1, 2])],
    },
    Layout {
        id: "4-screens-top-bottom",
        label: "Top and bottom, two screens",
        areas: &[(0, [0, 0, 2, 1]), (0, [0, 1, 2, 1]), (1, [0, 0, 2, 1]), (1, [0, 1, 2, 1])],
    },
];

impl Layout {
    pub fn players(&self) -> usize {
        self.areas.len()
    }

    pub fn monitors(&self) -> usize {
        self.areas.iter().map(|a| a.0 + 1).max().unwrap_or(1)
    }

    /// Each player's rectangle, and the monitor it is on.
    pub fn rects(&self, monitors: &[Rect]) -> Result<Vec<(Rect, Rect)>, String> {
        if monitors.len() < self.monitors() {
            return Err(format!("layout {} needs {} monitors, found {}", self.id, self.monitors(), monitors.len()));
        }
        Ok(self
            .areas
            .iter()
            .map(|(m, [x, y, w, h])| {
                let mon = monitors[*m];
                let (hw, hh) = (mon.2 / 2, mon.3 / 2);
                // Whole width and height from the monitor itself: an odd size keeps its last pixel.
                let size = |n: u32, half: u32, full: u32| if n == 2 { full } else { half };
                ((mon.0 + x * hw, mon.1 + y * hh, size(*w, hw, mon.2), size(*h, hh, mon.3)), mon)
            })
            .collect())
    }
}

pub fn by_id(id: &str) -> Result<&'static Layout, String> {
    LAYOUTS.iter().find(|l| l.id == id).ok_or_else(|| {
        format!("--layout: unknown layout {id} (one of: {})", LAYOUTS.iter().map(|l| l.id).collect::<Vec<_>>().join(", "))
    })
}

pub fn default_for(players: usize) -> Option<&'static Layout> {
    LAYOUTS.iter().find(|l| l.players() == players)
}

/// The monitors of the X display, the primary one first. BPCOOP_MONITORS="X,Y,W,H;..."
/// replaces what is found (testing).
pub fn monitors(tools: Option<&Path>) -> Vec<Rect> {
    let parse = |s: &str, sep: char| {
        let v: Vec<u32> = s.split(sep).filter_map(|n| n.trim().parse().ok()).collect();
        (v.len() == 4 && v[2] > 0 && v[3] > 0).then(|| (v[0], v[1], v[2], v[3]))
    };
    let mut out: Vec<Rect> = vec![];
    if let Ok(s) = std::env::var("BPCOOP_MONITORS") {
        out = s.split(';').filter_map(|m| parse(m, ',')).collect();
    } else if let (Some(t), Ok(_)) = (tools, std::env::var("DISPLAY")) {
        if let Ok(o) = Command::new("python3").arg("-I").arg(t.join("coop-wm.py")).arg("--print-monitors").output() {
            out = String::from_utf8_lossy(&o.stdout).lines().filter_map(|l| parse(l, ' ')).collect();
        }
    }
    if out.is_empty() {
        out.push((0, 0, 1920, 1080));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn areas_fill_their_monitors_without_overlap() {
        let mons = [(0, 0, 1280, 800), (1280, 0, 1920, 1080)];
        for l in LAYOUTS {
            let r = l.rects(&mons).unwrap();
            let area: u32 = r.iter().map(|(r, _)| r.2 * r.3).sum();
            let want: u32 = mons[..l.monitors()].iter().map(|m| m.2 * m.3).sum();
            assert_eq!(area, want, "{}", l.id);
            for (i, (a, _)) in r.iter().enumerate() {
                for (b, _) in &r[i + 1..] {
                    assert!(a.0 + a.2 <= b.0 || b.0 + b.2 <= a.0 || a.1 + a.3 <= b.1 || b.1 + b.3 <= a.1, "{}", l.id);
                }
            }
        }
        assert!(by_id("2-screens").unwrap().rects(&mons[..1]).is_err());
        assert_eq!(default_for(3).unwrap().id, "3-left");
    }
}
