// SPDX-License-Identifier: GPL-3.0-or-later
//! The full-screen menu (big-picture-coop ui): pick a game, a screen layout and controllers, play.
//! Works with a controller, a keyboard or a mouse. Starting a game runs "big-picture-coop play" as a
//! separate process; the menu closes its window meanwhile and comes back afterwards.

use crate::addon::{self, Addon};
use crate::gfx::{alpha, grow, inside, rect, rgb, Color, Gfx};
use crate::handler::{self, data_dir, Handler};
use crate::launch;
use crate::layout::{self, Layout, LAYOUTS};
use crate::padinput::{Action, Once, PadInput};
use crate::pads::{self, Pad};
use crate::sdl::{Api, Event, FRect};
use crate::steam;
use crate::vpad::KEYBOARD_BUTTONS;
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

const BG: Color = rgb(0x0e141b);
const PANEL: Color = rgb(0x23262e);
const PANEL_ON: Color = rgb(0x3d4450);
const TEXT: Color = rgb(0xffffff);
const DIM: Color = rgb(0xa5acb8);
const BLUE: Color = rgb(0x1a9fff);
const WHITE: Color = rgb(0xffffff);
const BLACK: Color = rgb(0x000000);
/// Presses this soon after the controller screen opened, or after it took a controller, are ignored.
const ASSIGN_QUIET: Duration = Duration::from_millis(400);
const PLAYER: [Color; 4] = [rgb(0x1a9fff), rgb(0xf0564a), rgb(0x59bf40), rgb(0xf2b632)];
const EDGE: f32 = 80.0;
const FOOT: f32 = 70.0;

/// What the user chose for a game; saved in settings.json.
#[derive(Clone, Default)]
struct Config {
    layout: String,
    /// Add-on options (--set), only the ones switched on.
    set: Map<String, Value>,
    /// The Nucleus handler's own options (--option), only changed ones.
    options: Map<String, Value>,
    args: String,
    proton: String,
    online: bool,
    /// Buttons for the on-screen keyboard; empty is the default.
    keyboard: String,
}

struct Game {
    h: Handler,
    name: String,
    addon: Addon,
    /// Nucleus options: key, label, help, values, default.
    options: Vec<(String, String, String, Vec<String>, String)>,
    /// Why it cannot be played now.
    problem: Option<String>,
    /// Set when the install looks like the Linux version while the handler is for Windows.
    linux: Option<String>,
    capsule: Option<PathBuf>,
    hero: Option<PathBuf>,
    logo: Option<PathBuf>,
    max_players: usize,
    cfg: Config,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Hit {
    Home(usize),
    /// Row and column on the game's page.
    Page(usize, usize),
    Opt(usize),
    /// An option's left (-1) or right (1) arrow.
    Step(usize, i32),
    Key(usize, usize),
    Do(Action),
}

#[derive(PartialEq)]
enum Screen {
    Home,
    Add,
    Page,
    Options,
}

enum Modal {
    /// Players still to get a controller, the current one first; presses of "A" being sorted out.
    Assign(Vec<usize>, Vec<(Pad, Instant)>),
    Approve,
    /// The install looks like the game's Linux version; the warning.
    Linux(String),
    Quit,
    Message(String, String),
    Keyboard(String, usize, usize, bool),
    /// Everything there is to know about a game; the first line on view.
    Notes(usize),
}

const KEYS: [&str; 5] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm_./", "+=:,;\"'\\@%"];
const KEYS_LAST: [&str; 4] = ["Shift", "Space", "Delete", "Done"];

enum Row {
    Addon(usize),
    Nucleus(usize),
    Keyboard,
    Online,
    Proton,
    Args,
}

struct Ui {
    g: Gfx,
    games: Vec<Game>,
    problems: Vec<String>,
    stamp: String,
    screen: Screen,
    modal: Option<Modal>,
    sel: usize,
    at: (usize, usize),
    opt: usize,
    /// The game's options as they were when the options screen opened (B puts them back).
    opt_before: Config,
    /// When the controller screen last opened or took a controller: presses closer to it than
    /// ASSIGN_QUIET are echoes of the press that got there (Steam's virtual copy, a held button).
    assign_since: Instant,
    scroll: f32,
    opt_top: usize,
    layouts: Vec<&'static Layout>,
    /// Who plays with what; None is keyboard and mouse.
    who: Vec<Option<Pad>>,
    /// The user chose the controllers: new ones do not change the assignment any more.
    chosen: bool,
    protons: Vec<(String, PathBuf)>,
    input: PadInput,
    once: Once,
    hits: Vec<(FRect, Hit)>,
    glow: HashMap<Hit, f32>,
    fade: f32,
    fade_for: usize,
    quit: bool,
    /// Back from a game: since when nothing was pressed, and when that started. Presses meant for
    /// the game that just closed (Select+Start, an impatient A) must not start it again.
    quiet: Option<(Instant, Instant)>,
    size: Option<(i32, i32)>,
    test: bool,
}

/// Artwork from Steam's own cache (the user's custom artwork first). Read only.
fn artwork(root: &Path, appid: &str) -> [Option<PathBuf>; 3] {
    let mut grid = vec![];
    for u in std::fs::read_dir(root.join("userdata")).into_iter().flatten().flatten() {
        grid.push(u.path().join("config/grid"));
    }
    // The cache has the pictures in the app's folder, or one folder deeper.
    let app = root.join("appcache/librarycache").join(appid);
    let mut dirs = vec![app.clone()];
    dirs.extend(std::fs::read_dir(&app).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()));
    let find = |custom: &str, names: &[&str]| {
        for d in &grid {
            for ext in ["png", "jpg"] {
                let p = d.join(format!("{appid}{custom}.{ext}"));
                if p.is_file() {
                    return Some(p);
                }
            }
        }
        names.iter().flat_map(|n| dirs.iter().map(move |d| d.join(n))).find(|p| p.is_file())
    };
    [
        find("p", &["library_capsule.jpg", "library_600x900.jpg", "library_capsule.png"]),
        find("_hero", &["library_hero.jpg", "library_hero.png"]),
        find("_logo", &["logo.png"]),
    ]
}

fn keyboard_choice(id: &str) -> usize {
    KEYBOARD_BUTTONS.iter().position(|k| k.0 == id).unwrap_or(0)
}

fn settings_file() -> PathBuf {
    data_dir().join("settings.json")
}

fn settings() -> Value {
    std::fs::read_to_string(settings_file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}))
}

impl Config {
    fn load(slug: &str) -> Config {
        let v = &settings()["games"][slug];
        let s = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let m = |k: &str| v[k].as_object().cloned().unwrap_or_default();
        Config { layout: s("layout"), set: m("set"), options: m("options"), args: s("args"), proton: s("proton"), online: v["online"].as_bool().unwrap_or(false),
                 keyboard: s("keyboard") }
    }

    fn save(&self, slug: &str) {
        let mut all = settings();
        if !all.is_object() || !(all["games"].is_object() || all["games"].is_null()) {
            all = json!({});
        }
        all["games"][slug] = json!({"layout": self.layout, "set": self.set, "options": self.options, "args": self.args,
            "proton": self.proton, "online": self.online, "keyboard": self.keyboard});
        std::fs::create_dir_all(data_dir()).ok();
        if let Err(e) = std::fs::write(settings_file(), serde_json::to_string_pretty(&all).unwrap_or_default()) {
            println!("settings not saved: {e}");
        }
    }
}

fn plain(v: &Value) -> String {
    v.as_str().map(String::from).unwrap_or_else(|| v.to_string())
}

impl Game {
    fn new(h: Handler, root: Option<&Path>) -> Game {
        let appid = h.appid().unwrap_or_default();
        let [capsule, hero, logo] = root.map(|r| artwork(r, &appid)).unwrap_or_default();
        let problem = match root {
            Some(r) => launch::ready(&h, r).err(),
            None => Some("Steam was not found".into()),
        };
        let linux = root.filter(|_| problem.is_none()).and_then(|r| launch::linux_warning(&h, r));
        let list = h.engine.eval_json("__options()").unwrap_or_default();
        let options = list
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| {
                let mut values: Vec<String> = o["List"].as_array().into_iter().flatten().map(plain).collect();
                if values.is_empty() {
                    values = match &o["Default"] {
                        Value::Bool(_) => vec!["false".into(), "true".into()],
                        d => vec![plain(d)],
                    };
                }
                (plain(&o["Key"]), plain(&o["Name"]), o["Description"].as_str().unwrap_or("").to_string(), values, plain(&o["Default"]))
            })
            .collect();
        let max = h.game["MaxPlayersOneMonitor"].as_u64().or(h.game["MaxPlayers"].as_u64()).unwrap_or(4) as usize;
        Game { name: h.name(), addon: addon::load(&appid), options, problem, linux, capsule, hero, logo, max_players: max, cfg: Config::load(&h.slug()), h }
    }

    /// Who made the Nucleus handler.
    fn credit(&self) -> Option<String> {
        let by = self.h.hub["Maintainer"]["Name"].as_str().unwrap_or("");
        (!by.is_empty()).then(|| format!("Nucleus handler by {by}"))
    }

    /// What to know about this game, with headings.
    fn notes(&self) -> Vec<(&'static str, String)> {
        let mut v = vec![];
        v.extend(self.problem.clone().map(|p| ("Not ready", p)));
        v.extend(self.linux.clone().map(|p| ("Linux version installed?", p)));
        if !crate::launch::local_network_up() {
            v.push(("Wi-Fi is off", crate::launch::NO_NETWORK.to_string()));
        }
        v.extend(self.addon.tip.clone().map(|t| ("In Big Picture Co-Op", t)));
        let d = self.h.game["Description"].as_str().unwrap_or("").trim();
        if !d.is_empty() {
            v.push(("Notes from the handler (written for Nucleus Co-op on Windows)", d.to_string()));
        }
        v.extend(self.credit().map(|c| ("Credits", format!("{c}, from hub.splitscreen.me."))));
        let f = self.h.files_folder();
        let state = if f.is_dir() { "" } else { " (not there yet: make the folder)" };
        v.push(("Handler files", format!("Files this handler needs that you add by hand go in {}{state}", f.display())));
        v
    }

    fn rows(&self) -> Vec<Row> {
        let mut r: Vec<Row> = (0..self.addon.options.len()).map(Row::Addon).collect();
        r.extend((0..self.options.len()).map(Row::Nucleus));
        r.extend([Row::Keyboard, Row::Args, Row::Online, Row::Proton]);
        r
    }
}

/// Changes when a file is added to or removed from a handlers folder.
fn folder_stamp() -> String {
    let mut s = String::new();
    for d in handler::drop_dirs() {
        let mut names: Vec<String> = std::fs::read_dir(&d)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| format!("{:?}{:?}", e.file_name(), e.metadata().ok().map(|m| (m.len(), m.modified().ok()))))
            .collect();
        names.sort();
        s.push_str(&names.concat());
    }
    s
}

fn clock() -> String {
    unsafe extern "C" {
        fn time(t: *mut i64) -> i64;
        fn localtime_r(t: *const i64, tm: *mut [i32; 16]) -> *mut [i32; 16];
    }
    let mut tm = [0i32; 16]; // struct tm: seconds, minutes, hours, ...
    unsafe {
        let t = time(std::ptr::null_mut());
        localtime_r(&t, &mut tm);
    }
    format!("{:02}:{:02}", tm[2], tm[1])
}

/// big-picture-coop ui [--window] (and for tests: --test SCRIPT --size WxH)
pub fn run(args: &[String]) -> Result<(), String> {
    let (mut size, mut script) = (None, None);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--window" => size = Some((1280, 720)),
            "--size" => {
                let v = it.next().and_then(|v| v.split_once('x')).ok_or("--size needs WxH")?;
                size = Some((v.0.parse().map_err(|_| "--size needs WxH")?, v.1.parse().map_err(|_| "--size needs WxH")?));
            }
            "--test" => script = it.next().cloned(),
            _ => return Err(format!("ui: unknown option {a}")),
        }
    }
    unsafe {
        launch::signal(launch::SIGINT, launch::on_signal);
        launch::signal(launch::SIGTERM, launch::on_signal);
        launch::signal(launch::SIGHUP, launch::on_signal);
    }
    let g = Gfx::new(Api::find()?, size, script.is_some())?;
    let mut ui = Ui {
        g, games: vec![], problems: vec![], stamp: String::new(), screen: Screen::Home, modal: None, sel: 0, at: (0, 0), opt: 0, opt_before: Config::default(), assign_since: Instant::now(),
        scroll: 0.0, opt_top: 0, layouts: vec![], who: vec![], chosen: false,
        protons: steam::find_root().map(|r| steam::proton_versions(&r)).unwrap_or_default(),
        input: PadInput::default(), once: Once::default(), hits: vec![], glow: HashMap::new(), fade: 0.0, fade_for: 0, quit: false, quiet: None,
        size, test: script.is_some(),
    };
    ui.rescan();
    if let Some(s) = script {
        return ui.script(&s);
    }
    let (mut checked, mut active, mut drawn) = (Instant::now(), Instant::now(), Instant::now());
    while !ui.quit && !launch::STOP.load(Ordering::SeqCst) {
        if ui.events() {
            active = Instant::now();
        }
        if ui.screen != Screen::Page && checked.elapsed() > Duration::from_secs(3) {
            checked = Instant::now();
            if ui.screen != Screen::Options && folder_stamp() != ui.stamp {
                ui.rescan();
            }
        }
        // Nothing moves: one picture a second is enough (the clock, controllers coming and going).
        let idle = active.elapsed() > Duration::from_secs(2);
        if !idle || drawn.elapsed() > Duration::from_secs(1) {
            ui.draw(None);
            drawn = Instant::now();
        }
        std::thread::sleep(Duration::from_millis(if idle { 16 } else { 4 }));
    }
    Ok(())
}

impl Ui {
    fn rescan(&mut self) {
        let root = steam::find_root();
        let keep = self.games.get(self.sel).map(|g| g.name.clone());
        let (all, problems) = handler::scan();
        self.games = all.into_iter().map(|h| Game::new(h, root.as_deref())).collect();
        self.games.sort_by_key(|g| g.problem.is_some()); // playable ones first
        for p in &problems {
            println!("Handler skipped: {p}");
        }
        self.problems = problems;
        self.sel = keep.and_then(|k| self.games.iter().position(|g| g.name == k)).unwrap_or(0);
        self.stamp = folder_stamp();
    }

    // ---- input ----

    fn events(&mut self) -> bool {
        let mut any = false;
        if let Some((since, start)) = self.quiet {
            let mut pressed = !self.input.poll().is_empty() || self.input.any_down();
            while let Some(e) = self.g.api.poll() {
                match e {
                    Event::Quit => self.quit = true,
                    Event::Key(_) | Event::Click(..) => pressed = true,
                    _ => {}
                }
            }
            let since = if pressed { Instant::now() } else { since };
            let done = since.elapsed() > Duration::from_millis(700) || start.elapsed() > Duration::from_secs(8);
            self.quiet = (!done).then_some((since, start));
            return true;
        }
        while let Some(e) = self.g.api.poll() {
            any = true;
            match e {
                Event::Quit => self.quit = true,
                Event::Key(k) => {
                    let a = match k {
                        0x4000_0052 => Action::Up,
                        0x4000_0051 => Action::Down,
                        0x4000_0050 => Action::Left,
                        0x4000_004f => Action::Right,
                        27 => Action::Back,
                        8 if self.typing() => {
                            if let Some(Modal::Keyboard(t, ..)) = &mut self.modal {
                                t.pop();
                            }
                            continue;
                        }
                        8 => Action::Back,
                        13 | 0x4000_0058 if self.typing() => {
                            self.focus(Hit::Key(5, 3)); // Done
                            self.keyboard_press();
                            continue;
                        }
                        13 | 0x4000_0058 => Action::Ok,
                        32 if !self.typing() => Action::Ok,
                        0x78 if !self.typing() => Action::X,
                        0x79 if !self.typing() => Action::Y,
                        _ => continue,
                    };
                    if self.once.accept(a, "keyboard") {
                        self.key(a);
                    }
                    if self.quiet.is_some() {
                        return true; // see below
                    }
                }
                Event::Text(t) => {
                    if let Some(Modal::Keyboard(s, ..)) = &mut self.modal {
                        s.push_str(&t);
                    }
                }
                Event::Motion(x, y) => {
                    self.g.cursor(true);
                    if let Some(h) = self.hit(x, y) {
                        self.focus(h);
                    }
                }
                Event::Click(1, x, y) => {
                    if let Some(h) = self.hit(x, y) {
                        self.focus(h);
                        match h {
                            Hit::Step(_, d) => self.act(if d < 0 { Action::Left } else { Action::Right }, None),
                            Hit::Opt(i) if matches!(self.games[self.sel].rows().get(i), Some(Row::Args)) => self.act(Action::Y, None),
                            Hit::Opt(_) => {} // the arrows change it; the footer confirms
                            Hit::Do(a) => self.key(a),
                            _ => self.key(Action::Ok),
                        }
                        if self.quiet.is_some() {
                            return true; // see below
                        }
                    }
                }
                Event::Click(3, ..) => self.key(Action::Back),
                Event::Click(..) => {}
                Event::Wheel(y) => self.act(if y > 0.0 { Action::Up } else { Action::Down }, None),
            }
        }
        for (a, pad) in self.input.poll() {
            any = true;
            self.g.cursor(false);
            if let (Action::Ok, Some(Modal::Assign(..))) = (a, &self.modal) {
                self.assign_press(pad);
            } else if self.once.accept(a, &pad.event) {
                self.act(a, Some(pad));
            }
            // That was a whole game. The rest of this list is from before it: Steam's copy of the
            // press that started it would start it again.
            if self.quiet.is_some() {
                return true;
            }
        }
        self.settle_assign();
        any
    }

    fn typing(&self) -> bool {
        matches!(self.modal, Some(Modal::Keyboard(..)))
    }

    /// From the keyboard or mouse: "OK" while assigning means this player uses those.
    fn key(&mut self, a: Action) {
        if let (Action::Ok, Some(Modal::Keyboard(..))) = (a, &self.modal) {
            return self.keyboard_press();
        }
        if a == Action::Ok {
            if let Some(Modal::Assign(_, seen)) = &self.modal {
                if seen.is_empty() && self.assign_since.elapsed() >= ASSIGN_QUIET {
                    self.assign(None);
                }
                return;
            }
        }
        self.act(a, None);
    }

    /// A on a controller while the controller screen is open.
    fn assign_press(&mut self, pad: Pad) {
        if self.assign_since.elapsed() < ASSIGN_QUIET {
            return;
        }
        if let Some(Modal::Assign(_, seen)) = &mut self.modal {
            seen.push((pad, Instant::now()));
        }
    }

    /// A press on a real controller also arrives from Steam's virtual copy of it, a moment earlier
    /// or later: wait briefly, then take the real one.
    fn settle_assign(&mut self) {
        let Some(Modal::Assign(_, seen)) = &mut self.modal else { return };
        if seen.first().map(|s| s.1.elapsed() < Duration::from_millis(90)).unwrap_or(true) {
            return;
        }
        let seen = std::mem::take(seen);
        // One press takes one player: the first real controller in it (Steam's virtual copy only
        // when there is no real one). Other presses in the same moment are the same press seen
        // twice; the next player waits for a new press.
        let p = seen.iter().find(|s| !s.0.steam_virtual).unwrap_or(&seen[0]).0.clone();
        self.assign(Some(p));
    }

    fn assign(&mut self, pad: Option<Pad>) {
        let Some(Modal::Assign(queue, _)) = &mut self.modal else { return };
        let i = queue.remove(0);
        let done = queue.is_empty();
        if let Some(p) = &pad {
            // Taken from another player: that one gets what this player had.
            if let Some(j) = self.who.iter().position(|w| w.as_ref().map(|w| w.event == p.event).unwrap_or(false)) {
                self.who[j] = self.who[i].take();
            }
        }
        self.who[i] = pad;
        self.chosen = true;
        self.assign_since = Instant::now();
        if done {
            self.modal = None;
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        let (x, y) = self.g.to_units(x, y);
        self.hits.iter().rev().find(|(r, _)| inside(*r, x, y)).map(|h| h.1)
    }

    fn focus(&mut self, h: Hit) {
        match h {
            Hit::Home(i) => self.sel = i,
            Hit::Page(r, c) => self.at = (r, c),
            Hit::Opt(i) | Hit::Step(i, _) => self.opt = i,
            Hit::Key(r, c) => {
                if let Some(Modal::Keyboard(_, kr, kc, _)) = &mut self.modal {
                    (*kr, *kc) = (r, c);
                }
            }
            Hit::Do(_) => {}
        }
    }

    fn act(&mut self, a: Action, pad: Option<Pad>) {
        if self.modal.is_some() {
            return self.act_modal(a);
        }
        match self.screen {
            Screen::Home => self.act_home(a),
            Screen::Add => {
                if matches!(a, Action::Back | Action::Ok) {
                    self.screen = Screen::Home;
                    self.rescan();
                    self.sel = self.sel.min(self.games.len());
                }
            }
            Screen::Page => self.act_page(a, pad),
            Screen::Options => self.act_options(a),
        }
    }

    fn act_modal(&mut self, a: Action) {
        match (self.modal.take(), a) {
            (Some(Modal::Quit), Action::Ok) => self.quit = true,
            (Some(Modal::Linux(_)), Action::Ok) => self.start_checked(),
            (Some(Modal::Linux(_)), Action::Back) => {}
            (Some(Modal::Approve), Action::Ok) => match self.games[self.sel].h.approve() {
                Ok(()) => self.play(),
                Err(e) => self.modal = Some(Modal::Message("Could not save your choice".into(), e)),
            },
            (Some(Modal::Keyboard(t, r, c, shift)), a) => {
                self.modal = Some(Modal::Keyboard(t, r, c, shift));
                self.act_keyboard(a);
            }
            (Some(Modal::Quit | Modal::Approve | Modal::Assign(..)), Action::Back) => {}
            (Some(Modal::Message(..) | Modal::Notes(_)), Action::Back | Action::Ok) => {}
            (Some(Modal::Notes(n)), a) => {
                // draw_modal keeps it within the text.
                self.modal = Some(Modal::Notes(match a {
                    Action::Up => n.saturating_sub(2),
                    Action::Down => n + 2,
                    _ => n,
                }))
            }
            (m, _) => self.modal = m,
        }
    }

    fn act_keyboard(&mut self, a: Action) {
        let Some(Modal::Keyboard(t, r, c, _)) = &mut self.modal else { return };
        let cols = |r: usize| if r < KEYS.len() { 10 } else { KEYS_LAST.len() };
        match a {
            Action::Up | Action::Down => {
                let was = cols(*r);
                *r = (*r + if a == Action::Up { KEYS.len() } else { 1 }) % (KEYS.len() + 1);
                *c = *c * cols(*r) / was;
            }
            Action::Left => *c = (*c + cols(*r) - 1) % cols(*r),
            Action::Right => *c = (*c + 1) % cols(*r),
            Action::X => {
                t.pop();
            }
            Action::Y => t.push(' '),
            Action::Ok => self.keyboard_press(),
            Action::Back => {
                self.g.typing(false);
                self.modal = None;
            }
        }
    }

    fn keyboard_press(&mut self) {
        let Some(Modal::Keyboard(t, r, c, shift)) = &mut self.modal else { return };
        match (*r, *c) {
            (5, 0) => *shift = !*shift,
            (5, 1) => t.push(' '),
            (5, 2) => {
                t.pop();
            }
            (5, _) => {
                let t = t.trim().to_string();
                self.g.typing(false);
                self.modal = None;
                self.games[self.sel].cfg.args = t; // saved with A (Confirm) on the options screen
            }
            (r, c) => {
                let k = KEYS[r].chars().nth(c).unwrap_or(' ');
                t.push(if *shift { k.to_ascii_uppercase() } else { k });
            }
        }
    }

    fn columns(&self) -> usize {
        (((self.g.w - 2.0 * EDGE + 36.0) / 356.0) as usize).max(1)
    }

    fn act_home(&mut self, a: Action) {
        let (n, cols) = (self.games.len() + 1, self.columns()); // + "Add a game"
        match a {
            Action::Left => self.sel = self.sel.saturating_sub(1),
            Action::Right => self.sel = (self.sel + 1).min(n - 1),
            Action::Up if self.sel >= cols => self.sel -= cols,
            Action::Down if self.sel / cols < (n - 1) / cols => self.sel = (self.sel + cols).min(n - 1),
            Action::Ok if self.sel == self.games.len() => self.screen = Screen::Add,
            Action::Ok => self.open_game(),
            Action::Back => self.modal = Some(Modal::Quit),
            _ => {}
        }
    }

    fn open_game(&mut self) {
        self.input.poll();
        let mons = layout::monitors(launch::tools_dir().as_deref()).len();
        // Game Mode shows everything on one screen.
        let mons = if launch::needs_nested_kwin() { 1 } else { mons };
        let g = &mut self.games[self.sel];
        self.layouts = LAYOUTS.iter().filter(|l| l.id != "full" && l.monitors() <= mons && l.players() <= g.max_players).collect();
        if !self.layouts.iter().any(|l| l.id == g.cfg.layout) {
            g.cfg.layout = self.layouts.first().map(|l| l.id).unwrap_or("full").into();
        }
        self.who.clear();
        self.chosen = false;
        self.screen = Screen::Page;
        self.at = (0, 0);
    }

    fn pads(&self) -> Vec<Pad> {
        if self.test { pads::list() } else { self.input.pads() }
    }

    fn layout(&self) -> &'static Layout {
        layout::by_id(&self.games[self.sel].cfg.layout).unwrap_or(&LAYOUTS[1])
    }

    /// Controllers per player: automatic until the user picks, then only fix what is gone.
    fn refresh_who(&mut self) {
        let (n, pads) = (self.layout().players(), self.pads());
        if !self.chosen {
            self.who = pads::choose(&pads, n, None).unwrap_or_default();
        }
        self.who.resize(n, None);
        for w in self.who.iter_mut() {
            *w = w.take().and_then(|w| pads.iter().find(|p| p.event == w.event && p.name == w.name).cloned());
        }
    }

    fn act_page(&mut self, a: Action, _pad: Option<Pad>) {
        let cols = [3, self.layouts.len().max(1), self.layout().players()];
        let (r, c) = self.at;
        match a {
            Action::Left => self.at.1 = c.saturating_sub(1),
            Action::Right => self.at.1 = (c + 1).min(cols[r] - 1),
            Action::Up | Action::Down => {
                let r = if a == Action::Up { r.saturating_sub(1) } else { (r + 1).min(2) };
                if r != self.at.0 {
                    let on = self.layouts.iter().position(|l| l.id == self.layout().id).unwrap_or(0);
                    self.at = (r, if r == 1 { on } else { 0 });
                }
            }
            Action::Back => self.screen = Screen::Home,
            Action::X => {
                self.modal = Some(Modal::Assign((0..self.layout().players()).collect(), vec![]));
                self.assign_since = Instant::now();
            }
            Action::Ok => match (r, c) {
                (0, 0) => self.start(),
                (0, 2) => self.modal = Some(Modal::Notes(0)),
                (0, _) => {
                    self.screen = Screen::Options;
                    self.opt_before = self.games[self.sel].cfg.clone();
                    self.opt = 0;
                    self.opt_top = 0;
                }
                (1, c) => {
                    if let Some(l) = self.layouts.get(c) {
                        self.games[self.sel].cfg.layout = l.id.into();
                        self.save();
                    }
                }
                (_, c) => {
                    self.modal = Some(Modal::Assign(vec![c], vec![]));
                    self.assign_since = Instant::now();
                }
            },
            Action::Y => {}
        }
    }

    fn save(&self) {
        let g = &self.games[self.sel];
        g.cfg.save(&g.h.slug());
    }

    fn act_options(&mut self, a: Action) {
        let rows = self.games[self.sel].rows();
        match a {
            Action::Up => self.opt = self.opt.saturating_sub(1),
            Action::Down => self.opt = (self.opt + 1).min(rows.len() - 1),
            // A: keep the changes and close. B: put back what was there when the screen opened
            // (and stay). X: the
            // defaults, kept only with A. Y types the launch arguments.
            Action::Ok => {
                self.save();
                self.screen = Screen::Page;
            }
            Action::Back => self.games[self.sel].cfg = self.opt_before.clone(), // nothing is saved before A
            Action::X => {
                let g = &mut self.games[self.sel];
                g.cfg = Config { layout: g.cfg.layout.clone(), ..Config::default() };
            }
            Action::Y if matches!(rows[self.opt], Row::Args) => {
                self.modal = Some(Modal::Keyboard(self.games[self.sel].cfg.args.clone(), 1, 0, false));
                self.g.typing(true);
            }
            Action::Left | Action::Right => {
                let step: i64 = if a == Action::Left { -1 } else { 1 };
                let protons: Vec<String> = self.protons.iter().map(|p| p.0.clone()).collect();
                let g = &mut self.games[self.sel];
                // One step through "not set" and the values; the arrows stop at the ends.
                let turn = |now: Option<usize>, n: usize| -> Option<usize> {
                    let i = now.map(|i| i as i64 + 1).unwrap_or(0) + step;
                    let i = i.clamp(0, n as i64);
                    (i > 0).then(|| i as usize - 1)
                };
                match &rows[self.opt] {
                    Row::Addon(i) => {
                        let o = &g.addon.options[*i];
                        let now = g.cfg.set.get(&o.key).and_then(|v| o.values.iter().position(|x| *x == plain(v)));
                        let next = if now.is_none() && step > 0 { Some(o.start) } else { turn(now, o.values.len()) };
                        match next {
                            Some(n) => g.cfg.set.insert(o.key.clone(), json!(o.values[n])),
                            None => g.cfg.set.remove(&o.key),
                        };
                    }
                    Row::Nucleus(i) => {
                        let (key, _, _, values, default) = &g.options[*i];
                        let now = g.cfg.options.get(key).map(plain).unwrap_or(default.clone());
                        let n = values.len() as i64;
                        let i = values.iter().position(|v| *v == now).unwrap_or(0) as i64 + step;
                        let i = i.clamp(0, n - 1);
                        let v = &values[i as usize];
                        match v == default {
                            true => g.cfg.options.remove(key),
                            false => g.cfg.options.insert(key.clone(), json!(v)),
                        };
                    }
                    Row::Keyboard => {
                        let n = KEYBOARD_BUTTONS.len() as i64;
                        let i = keyboard_choice(&g.cfg.keyboard) as i64 + step;
                        let i = i.clamp(0, n - 1);
                        g.cfg.keyboard = KEYBOARD_BUTTONS[i as usize].0.into();
                    }
                    Row::Online => g.cfg.online = step > 0,
                    Row::Proton => {
                        let now = protons.iter().position(|p| *p == g.cfg.proton);
                        g.cfg.proton = turn(now, protons.len()).map(|i| protons[i].clone()).unwrap_or_default();
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    // ---- starting a game ----

    fn start(&mut self) {
        let g = &self.games[self.sel];
        if let Some(p) = &g.problem {
            self.modal = Some(Modal::Message("This game cannot start yet".into(), p.clone()));
        } else if let Some(w) = &g.linux {
            self.modal = Some(Modal::Linux(w.clone()));
        } else {
            self.start_checked();
        }
    }

    /// After the Linux-version warning, if there was one.
    fn start_checked(&mut self) {
        let g = &self.games[self.sel];
        if g.h.needs_approval() {
            self.modal = Some(Modal::Approve);
        } else {
            self.play();
        }
    }

    fn play_args(&self) -> Vec<String> {
        let g = &self.games[self.sel];
        let pads: Vec<String> = self.who.iter().map(|w| w.as_ref().map(|p| p.event.clone()).unwrap_or("none".into())).collect();
        let mut v: Vec<String> = vec!["play".into(), g.h.js.to_string_lossy().into_owned(), "--layout".into(), g.cfg.layout.clone(), "--pads".into(), pads.join(",")];
        for (flag, map) in [("--set", &g.cfg.set), ("--option", &g.cfg.options)] {
            for (k, x) in map {
                v.extend([flag.to_string(), format!("{k}={}", plain(x))]);
            }
        }
        if let Some((_, p)) = self.protons.iter().find(|p| p.0 == g.cfg.proton) {
            v.extend(["--proton".into(), p.to_string_lossy().into_owned()]);
        }
        if !g.cfg.args.is_empty() {
            v.extend(["--args".into(), g.cfg.args.clone()]);
        }
        if !g.cfg.keyboard.is_empty() {
            v.extend(["--keyboard-button".into(), KEYBOARD_BUTTONS[keyboard_choice(&g.cfg.keyboard)].0.into()]);
        }
        if g.cfg.online {
            v.push("--online".into());
        }
        v
    }

    fn play(&mut self) {
        let args = self.play_args();
        println!("Starting: big-picture-coop {}", args.join(" "));
        if self.test {
            return;
        }
        let name = self.games[self.sel].name.clone();
        if let Err(e) = self.play_and_wait(&args) {
            self.modal = Some(Modal::Message(format!("{name} did not start"), e));
        }
    }

    fn play_and_wait(&mut self, args: &[String]) -> Result<(), String> {
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let mut child = Command::new(me).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        let (tx, rx) = std::sync::mpsc::channel();
        let outputs: [Option<Box<dyn std::io::Read + Send>>; 2] =
            [child.stdout.take().map(|o| Box::new(o) as _), child.stderr.take().map(|o| Box::new(o) as _)];
        for out in outputs.into_iter().flatten() {
            let tx = tx.clone();
            std::thread::spawn(move || {
                for l in std::io::BufReader::new(out).split(b'\n').map_while(Result::ok) {
                    let l = String::from_utf8_lossy(&l).into_owned();
                    println!("{l}"); // to our own log
                    tx.send(l).ok();
                }
            });
        }
        let (mut open, mut error, mut told) = (true, None, false);
        let end = loop {
            for l in rx.try_iter() {
                if let Some(e) = l.strip_prefix("Error: ") {
                    error = Some(e.to_string());
                }
                // From here on the game's own windows appear.
                if open && (l.starts_with("Nested KWin window") || l.starts_with("  log: ")) {
                    self.input.close();
                    self.g.close();
                    open = false;
                }
            }
            if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
                break st;
            }
            if launch::STOP.load(Ordering::SeqCst) && !told {
                unsafe { launch::kill(child.id() as i32, launch::SIGTERM) };
                told = true;
            }
            if open {
                while self.g.api.poll().is_some() {}
                self.draw(Some("Starting..."));
            }
            std::thread::sleep(Duration::from_millis(if open { 15 } else { 200 }));
        };
        std::thread::sleep(Duration::from_millis(100)); // the last lines
        for l in rx.try_iter() {
            if let Some(e) = l.strip_prefix("Error: ") {
                error = Some(e.to_string());
            }
        }
        if !open && !launch::STOP.load(Ordering::SeqCst) {
            self.g.open(self.size, false)?;
        }
        self.input.poll();
        self.quiet = Some((Instant::now(), Instant::now()));
        match (end.success(), error) {
            (true, _) => Ok(()),
            (false, e) => Err(e.unwrap_or(format!("It ended with {end}."))),
        }
    }

    // ---- drawing ----

    /// 0 to 1, moving smoothly towards `on`.
    fn anim(&mut self, h: Hit, on: bool) -> f32 {
        let v = self.glow.entry(h).or_insert(0.0);
        let want = on as u8 as f32;
        *v = if self.test { want } else { *v + (want - *v) * 0.28 };
        *v
    }

    fn draw(&mut self, busy: Option<&str>) {
        self.frame(busy, None);
    }

    fn frame(&mut self, busy: Option<&str>, shot: Option<&str>) {
        self.g.begin(BG);
        self.hits.clear();
        match self.screen {
            Screen::Home => self.draw_home(),
            Screen::Add => self.draw_add(),
            Screen::Page => {
                self.refresh_who();
                self.draw_page();
            }
            Screen::Options => self.draw_options(),
        }
        if self.modal.is_some() {
            self.hits.clear();
            self.draw_modal();
        }
        if let Some(t) = busy {
            let (w, h) = (self.g.w, self.g.h);
            self.g.fill(rect(0.0, 0.0, w, h), 0.0, alpha(BLACK, 0.75));
            let name = self.games.get(self.sel).map(|g| g.name.clone()).unwrap_or_default();
            self.g.text_mid(&name, w / 2.0, h / 2.0 - 70.0, 52.0, true, TEXT);
            self.g.text_mid(t, w / 2.0, h / 2.0 + 10.0, 30.0, false, DIM);
        }
        self.g.end(shot);
    }

    /// Button hints at the bottom; they can be clicked too.
    fn footer(&mut self, hints: &[(Action, &str)]) {
        let (w, y) = (self.g.w, self.g.h - FOOT);
        self.g.fill(rect(0.0, y, w, FOOT), 0.0, rgb(0x0b0f14));
        let mut x = w - EDGE;
        for (a, label) in hints.iter().rev() {
            let tw = self.g.text_width(label, 24.0, true);
            let letter = match a {
                Action::Ok => "A",
                Action::Back => "B",
                Action::X => "X",
                _ => "Y",
            };
            x -= tw + 48.0;
            self.g.circle(x + 18.0, y + 35.0, 18.0, WHITE);
            self.g.text_mid(letter, x + 18.0, y + 19.0, 23.0, true, rgb(0x0b0f14));
            self.g.text(label, x + 46.0, y + 18.0, 24.0, true, TEXT);
            self.hits.push((rect(x - 10.0, y, tw + 66.0, FOOT), Hit::Do(*a)));
            x -= 36.0;
        }
    }

    fn top_right(&mut self) {
        let t = clock();
        let w = self.g.text_width(&t, 28.0, true);
        let x = self.g.w - EDGE - w;
        self.g.text(&t, x, 34.0, 28.0, true, TEXT);
    }

    /// Wide artwork at the top, fading into the background.
    fn hero(&mut self, i: usize, height: f32, strength: f32) {
        let w = self.g.w;
        if let Some(p) = self.games.get(i).and_then(|g| g.hero.clone()) {
            self.g.cover(&p, rect(0.0, 0.0, w, height), 0.0, strength);
        }
        self.g.gradient(rect(0.0, height * 0.35, w, height * 0.65 + 2.0), 0.0, alpha(BG, 0.0), BG);
        self.g.gradient(rect(0.0, 0.0, w, 130.0), 0.0, alpha(BG, 0.75), alpha(BG, 0.0));
    }

    fn draw_home(&mut self) {
        if self.fade_for != self.sel {
            self.fade_for = self.sel;
            self.fade = 0.0;
        }
        self.fade = if self.test { 1.0 } else { self.fade + (1.0 - self.fade) * 0.12 };
        self.hero(self.sel, 620.0, 0.7 * self.fade);
        self.g.text("Big Picture Co-Op", EDGE, 30.0, 34.0, true, TEXT);
        self.top_right();

        let (title, line) = match self.games.get(self.sel) {
            Some(g) => (g.name.clone(), g.problem.clone().or(g.linux.as_ref().map(|_| "Linux version installed: this handler needs the Windows version".into())).unwrap_or(format!("Up to {} players", g.max_players.min(4)))),
            None => ("Add a game".into(), "Download a handler and put it in the handlers folder".into()),
        };
        let w = self.g.w;
        self.g.text_fit(&title, EDGE, 170.0, w - 2.0 * EDGE, 60.0, true, TEXT);
        self.g.text_fit(&line, EDGE, 254.0, w - 2.0 * EDGE, 28.0, false, rgb(0xd6dae0));

        // Tiles
        let (cols, n) = (self.columns(), self.games.len() + 1);
        let row = self.sel / cols;
        let want = row as f32 * 520.0;
        self.scroll = if self.test { want } else { self.scroll + (want - self.scroll) * 0.2 };
        let top = 350.0;
        let view = rect(0.0, top - 35.0, w, self.g.h - FOOT - top + 35.0);
        self.g.clip(Some(view));
        // The selected tile last: it is bigger and covers its neighbours.
        let sel = self.sel;
        let order = (0..n).filter(|i| *i != sel).chain([sel]);
        for i in order {
            let on = i == self.sel;
            let k = self.anim(Hit::Home(i), on);
            let r = rect(EDGE + (i % cols) as f32 * 356.0, top + (i / cols) as f32 * 520.0 - self.scroll, 320.0, 480.0);
            if r.y > self.g.h || r.y + r.h < top - 100.0 {
                continue;
            }
            self.hits.push((r, Hit::Home(i)));
            let big = grow(r, 12.0 * k);
            self.g.shadow(big, 10.0, 18.0 + 22.0 * k, alpha(BLACK, 0.35));
            if k > 0.02 {
                self.g.fill(grow(big, 5.0 * k), 12.0, alpha(WHITE, k));
            }
            self.tile(i, big, if on { 1.0 } else { 0.82 });
        }
        self.g.clip(None);
        self.footer(&[(Action::Ok, "SELECT"), (Action::Back, "QUIT")]);
    }

    fn tile(&mut self, i: usize, r: FRect, bright: f32) {
        self.g.gradient(r, 8.0, rgb(0x2f3640), rgb(0x1b2027));
        let Some(g) = self.games.get(i) else {
            let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0 - 30.0);
            self.g.fill(rect(cx - 45.0, cy - 6.0, 90.0, 12.0), 4.0, DIM);
            self.g.fill(rect(cx - 6.0, cy - 45.0, 12.0, 90.0), 4.0, DIM);
            self.g.text_mid("Add a game", cx, cy + 80.0, 28.0, true, TEXT);
            return;
        };
        let (cap, name, problem) = (g.capsule.clone(), g.name.clone(), g.problem.is_some());
        let a = if problem { 0.35 } else { bright };
        if !cap.map(|p| self.g.cover(&p, r, 8.0, a)).unwrap_or(false) {
            let lines = self.g.lines(&name, r.w - 50.0, 34.0);
            let mut y = r.y + r.h / 2.0 - lines.len() as f32 * 22.0;
            for l in lines {
                self.g.text_mid(&l, r.x + r.w / 2.0, y, 34.0, true, TEXT);
                y += 44.0;
            }
        }
        if problem {
            let b = rect(r.x + 16.0, r.y + r.h - 62.0, r.w - 32.0, 46.0);
            self.g.fill(b, 6.0, alpha(BLACK, 0.8));
            self.g.text_mid("Not ready", b.x + b.w / 2.0, b.y + 8.0, 23.0, true, DIM);
        }
    }

    fn draw_add(&mut self) {
        self.g.text("Add a game", EDGE, 60.0, 52.0, true, TEXT);
        self.top_right();
        let dir = handler::drop_dirs().first().cloned().unwrap_or_else(handler::handlers_dir);
        let steps = [
            ("1", "Install the game in Steam", "If it has a Linux version, force Proton under Properties > Compatibility so Steam downloads the Windows version.".to_string()),
            ("2", "Download its handler", "In a web browser, go to hub.splitscreen.me, find the game and press Download.".into()),
            ("3", "Put the file in the handlers folder", dir.display().to_string()),
        ];
        let w = self.g.w - 2.0 * EDGE;
        let mut y = 170.0;
        for (n, head, body) in steps {
            self.g.fill(rect(EDGE, y, w, 150.0), 10.0, PANEL);
            self.g.circle(EDGE + 65.0, y + 75.0, 32.0, BLUE);
            self.g.text_mid(n, EDGE + 65.0, y + 51.0, 36.0, true, TEXT);
            self.g.text(head, EDGE + 130.0, y + 26.0, 34.0, true, TEXT);
            self.g.text_fit(&body, EDGE + 130.0, y + 82.0, w - 170.0, 26.0, false, DIM);
            y += 170.0;
        }
        self.g.text("No need to unpack it. The game shows up by itself.", EDGE, y + 10.0, 28.0, false, TEXT);
        for p in self.problems.clone().iter().take(3) {
            y += 46.0;
            self.g.text_fit(&format!("Skipped: {p}"), EDGE, y + 16.0, w, 24.0, false, PLAYER[3]);
        }
        self.footer(&[(Action::Back, "BACK")]);
    }

    /// A card that lights up when selected.
    fn card(&mut self, r: FRect, h: Hit, on: bool, marked: bool) {
        let k = self.anim(h, on);
        self.hits.push((r, h));
        if k > 0.02 {
            self.g.shadow(r, 10.0, 24.0, alpha(BLACK, 0.4 * k));
            self.g.fill(grow(r, 5.0 * k), 13.0, alpha(WHITE, k));
        } else if marked {
            self.g.fill(grow(r, 3.0), 12.0, BLUE);
        }
        self.g.fill(r, 9.0, if marked || on { PANEL_ON } else { PANEL });
    }

    fn draw_page(&mut self) {
        self.hero(self.sel, 470.0, 1.0);
        self.top_right();
        let w = self.g.w;
        let g = &self.games[self.sel];
        let (name, logo, problem) = (g.name.clone(), g.logo.clone(), g.problem.clone());
        let (note, credit) = (g.notes().into_iter().find(|n| n.0 != "Credits").map(|n| n.1).unwrap_or_default(), g.credit().unwrap_or_default());
        if !logo.map(|p| self.g.contain(&p, rect(EDGE, 110.0, 560.0, 250.0))).unwrap_or(false) {
            self.g.text_fit(&name, EDGE, 270.0, w - 2.0 * EDGE, 64.0, true, TEXT);
        }

        // Play, options, and what to know about this game
        let y = 415.0;
        let on = |r, c| self.at == (r, c) && self.modal.is_none();
        let (play, opts) = (on(0, 0), on(0, 1));
        let r = rect(EDGE, y, 330.0, 88.0);
        self.card(r, Hit::Page(0, 0), play, false);
        let (a, b) = if problem.is_some() { (PANEL_ON, PANEL) } else { (rgb(0x6fd04c), rgb(0x3f9c2e)) };
        self.g.gradient(r, 9.0, a, b);
        self.g.arrow(r.x + 100.0, y + 44.0, 24.0, 1.0, TEXT);
        self.g.text("Play", r.x + 140.0, y + 19.0, 38.0, true, TEXT);
        let r = rect(EDGE + 354.0, y, 330.0, 88.0);
        self.card(r, Hit::Page(0, 1), opts, false);
        self.g.text_mid("Game options", r.x + r.w / 2.0, y + 25.0, 30.0, true, TEXT);
        // The notes, cut short: selecting them shows everything.
        let r = rect(EDGE + 708.0, y - 14.0, w - 2.0 * EDGE - 708.0, 116.0);
        let on = self.at == (0, 2) && self.modal.is_none();
        self.card(r, Hit::Page(0, 2), on, false);
        let mut lines = self.g.lines(&note.replace('\n', " "), r.w - 44.0, 22.0);
        if lines.len() > 2 {
            lines.truncate(2);
            lines[1] = format!("{}...", lines[1].rsplit_once(' ').map(|l| l.0).unwrap_or(""));
        }
        if lines.iter().all(|l| l.is_empty()) {
            lines = vec!["No notes for this game.".into()];
        }
        for (i, l) in lines.iter().enumerate() {
            self.g.text(l, r.x + 22.0, r.y + 11.0 + i as f32 * 30.0, 22.0, false, if problem.is_some() { PLAYER[3] } else { rgb(0xd6dae0) });
        }
        let more = self.g.text_width("Read more", 21.0, true);
        self.g.text_fit(&credit, r.x + 22.0, r.y + 78.0, r.w - more - 70.0, 21.0, false, DIM);
        self.g.text("Read more", r.x + r.w - 22.0 - more, r.y + 78.0, 21.0, true, if on { WHITE } else { DIM });

        // Layouts
        self.g.text("Screen layout", EDGE, 535.0, 28.0, true, TEXT);
        let n = self.layouts.len();
        let cw = ((w - 2.0 * EDGE - 20.0 * (n.max(8) - 1) as f32) / n.max(8) as f32).min(230.0);
        let cw = if n <= 5 { 230.0 } else { cw };
        let current = self.layout().id;
        for i in 0..n {
            let l = self.layouts[i];
            let r = rect(EDGE + i as f32 * (cw + 20.0), 582.0, cw, 172.0);
            let on = self.at == (1, i) && self.modal.is_none();
            self.card(r, Hit::Page(1, i), on, l.id == current);
            self.diagram(l, rect(r.x, r.y + 14.0, r.w, 92.0));
            let lines = self.g.lines(l.label, cw - 12.0, 20.0);
            let y0 = r.y + if lines.len() > 1 { 112.0 } else { 122.0 };
            for (j, t) in lines.iter().enumerate() {
                self.g.text_mid(t, r.x + r.w / 2.0, y0 + j as f32 * 25.0, 20.0, true, TEXT);
            }
        }

        // Players
        self.g.text("Controllers", EDGE, 782.0, 28.0, true, TEXT);
        let cw = (w - 2.0 * EDGE - 60.0) / 4.0;
        for i in 0..self.who.len() {
            let r = rect(EDGE + i as f32 * (cw + 20.0), 829.0, cw, 140.0);
            let on = self.at == (2, i) && self.modal.is_none();
            self.card(r, Hit::Page(2, i), on, false);
            self.g.fill(rect(r.x + 18.0, r.y + 22.0, 8.0, r.h - 44.0), 4.0, PLAYER[i % 4]);
            self.g.text(&format!("Player {}", i + 1), r.x + 46.0, r.y + 24.0, 32.0, true, TEXT);
            let (label, c) = match &self.who[i] {
                Some(p) => (p.label(), rgb(0xd6dae0)),
                // There is one keyboard: it is for the first player without a controller.
                None if self.who[..i].iter().all(|w| w.is_some()) => ("Keyboard and mouse".into(), rgb(0xd6dae0)),
                None => ("No controller".into(), DIM),
            };
            self.g.text_fit(&label, r.x + 46.0, r.y + 76.0, cw - 66.0, 25.0, false, c);
        }
        let ok = match self.at.0 {
            0 => "SELECT",
            1 => "USE LAYOUT",
            _ => "CHANGE CONTROLLER",
        };
        self.footer(&[(Action::Ok, ok), (Action::X, "ASSIGN ALL"), (Action::Back, "BACK")]);
    }

    /// Small picture of a layout: one or two screens with the players' areas.
    fn diagram(&mut self, l: &Layout, r: FRect) {
        let n = l.monitors() as f32;
        let sw = (r.h * 16.0 / 9.0).min((r.w - 24.0 - (n - 1.0) * 8.0) / n);
        let sh = sw * 9.0 / 16.0;
        let x0 = r.x + (r.w - n * sw - (n - 1.0) * 8.0) / 2.0;
        let y0 = r.y + (r.h - sh) / 2.0;
        for (i, (m, [x, y, w, h])) in l.areas.iter().enumerate() {
            let (hw, hh) = (sw / 2.0, sh / 2.0);
            let a = rect(x0 + *m as f32 * (sw + 8.0) + *x as f32 * hw, y0 + *y as f32 * hh, *w as f32 * hw, *h as f32 * hh);
            self.g.fill(grow(a, -1.5), 3.0, PLAYER[i % 4]);
            let s = (a.h * 0.5).clamp(14.0, 26.0);
            self.g.text_mid(&(i + 1).to_string(), a.x + a.w / 2.0, a.y + a.h / 2.0 - s * 0.68, s, true, TEXT);
        }
    }

    fn draw_options(&mut self) {
        let w = self.g.w;
        let name = self.games[self.sel].name.clone();
        self.g.text_fit(&format!("{name}: game options"), EDGE, 56.0, w - 2.0 * EDGE - 160.0, 46.0, true, TEXT);
        self.top_right();
        let rows = self.games[self.sel].rows();
        let fit = ((self.g.h - FOOT - 160.0) / 112.0) as usize;
        self.opt_top = self.opt_top.clamp((self.opt + 1).saturating_sub(fit), self.opt);
        for (i, row) in rows.iter().enumerate().skip(self.opt_top).take(fit) {
            let g = &self.games[self.sel];
            let (label, help, value) = match row {
                Row::Addon(k) => {
                    let o = &g.addon.options[*k];
                    (o.label.clone(), o.help.clone(), g.cfg.set.get(&o.key).map(plain).unwrap_or("As set in the game".into()))
                }
                Row::Nucleus(k) => {
                    let (key, label, help, _, default) = &g.options[*k];
                    (label.clone(), help.clone(), g.cfg.options.get(key).map(plain).unwrap_or(default.clone()))
                }
                Row::Keyboard => ("On-screen keyboard".into(), "Hold 0.4 seconds to open or close Steam's keyboard for that player.".into(),
                                  KEYBOARD_BUTTONS[keyboard_choice(&g.cfg.keyboard)].1.into()),
                Row::Args => ("Launch arguments".into(), "Extra arguments for the game itself, as in Steam's launch options.".into(),
                              if g.cfg.args.is_empty() { "None".into() } else { g.cfg.args.clone() }),
                Row::Online => ("Internet access".into(), "Off keeps the copies in offline mode, which most games need. They still find each other.".into(),
                                if g.cfg.online { "On".into() } else { "Off".into() }),
                Row::Proton => ("Proton version".into(), "Try another one when a game does not start.".into(),
                                if g.cfg.proton.is_empty() { "Automatic".into() } else { g.cfg.proton.clone() }),
            };
            let on = i == self.opt && self.modal.is_none();
            let r = rect(EDGE, 150.0 + (i - self.opt_top) as f32 * 112.0, w - 2.0 * EDGE, 98.0);
            self.card(r, Hit::Opt(i), on, false);
            let vw = 480.0;
            self.g.text_fit(&label, r.x + 30.0, r.y + 13.0, r.w - vw - 60.0, 30.0, true, TEXT);
            self.g.text_fit(&help, r.x + 30.0, r.y + 56.0, r.w - vw - 60.0, 22.0, false, DIM);
            let cx = r.x + r.w - vw / 2.0;
            let tw = self.g.text_width(&value, 28.0, true).min(vw - 130.0);
            self.g.text_fit(&value, cx - tw / 2.0, r.y + 29.0, vw - 130.0, 28.0, true, TEXT);
            if !matches!(row, Row::Args) {
                for d in [-1, 1] {
                    let ax = cx + d as f32 * (vw / 2.0 - 34.0);
                    self.g.arrow(ax, r.y + 49.0, 15.0, d as f32, if on { WHITE } else { DIM });
                    self.hits.push((rect(ax - 34.0, r.y, 68.0, r.h), Hit::Step(i, d)));
                }
            }
        }
        if matches!(rows.get(self.opt), Some(Row::Args)) {
            self.footer(&[(Action::Ok, "CONFIRM"), (Action::Y, "TYPE"), (Action::X, "DEFAULT"), (Action::Back, "REVERT")]);
        } else {
            self.footer(&[(Action::Ok, "CONFIRM"), (Action::X, "DEFAULT"), (Action::Back, "REVERT")]);
        }
    }

    fn panel(&mut self, w: f32, h: f32) -> FRect {
        let (sw, sh) = (self.g.w, self.g.h);
        self.g.fill(rect(0.0, 0.0, sw, sh), 0.0, alpha(BLACK, 0.72));
        let r = rect((sw - w) / 2.0, (sh - FOOT - h) / 2.0, w, h);
        self.g.shadow(r, 14.0, 40.0, alpha(BLACK, 0.6));
        self.g.fill(r, 14.0, PANEL);
        r
    }

    /// A dialog with a title and wrapped text.
    fn dialog(&mut self, title: &str, body: &str) {
        let lines = self.g.lines(body, 920.0, 27.0);
        let r = self.panel(1040.0, 180.0 + lines.len() as f32 * 38.0);
        self.g.text_fit(title, r.x + 60.0, r.y + 46.0, 920.0, 40.0, true, TEXT);
        for (i, l) in lines.iter().enumerate() {
            self.g.text(l, r.x + 60.0, r.y + 120.0 + i as f32 * 38.0, 27.0, false, rgb(0xd6dae0));
        }
    }

    fn draw_modal(&mut self) {
        match self.modal.take() {
            Some(Modal::Quit) => {
                self.dialog("Quit Big Picture Co-Op?", "You can start it again from your Steam library.");
                self.footer(&[(Action::Ok, "QUIT"), (Action::Back, "STAY")]);
                self.modal = Some(Modal::Quit);
            }
            Some(Modal::Message(t, b)) => {
                self.dialog(&t, &b);
                self.footer(&[(Action::Ok, "OK")]);
                self.modal = Some(Modal::Message(t, b));
            }
            Some(Modal::Notes(top)) => {
                let g = &self.games[self.sel];
                let (name, notes) = (g.name.clone(), g.notes());
                let mut lines: Vec<(String, bool)> = vec![];
                for (head, text) in notes {
                    if !lines.is_empty() {
                        lines.push((String::new(), false));
                    }
                    lines.push((head.into(), true));
                    lines.extend(self.g.lines(&text, 1180.0, 27.0).into_iter().map(|l| (l, false)));
                }
                let fit = (((self.g.h - FOOT - 260.0) / 38.0) as usize).min(lines.len());
                let top = top.min(lines.len() - fit);
                let r = self.panel(1300.0, 170.0 + fit as f32 * 38.0);
                self.g.text_fit(&name, r.x + 60.0, r.y + 40.0, 1180.0, 40.0, true, TEXT);
                for (i, (l, head)) in lines.iter().skip(top).take(fit).enumerate() {
                    self.g.text(l, r.x + 60.0, r.y + 118.0 + i as f32 * 38.0, if *head { 25.0 } else { 27.0 }, *head, if *head { BLUE } else { rgb(0xd6dae0) });
                }
                if fit < lines.len() {
                    let (track, part) = (fit as f32 * 38.0, fit as f32 / lines.len() as f32);
                    let y = r.y + 118.0 + track * top as f32 / lines.len() as f32;
                    self.g.fill(rect(r.x + r.w - 30.0, r.y + 118.0, 8.0, track), 4.0, PANEL_ON);
                    self.g.fill(rect(r.x + r.w - 30.0, y, 8.0, track * part), 4.0, WHITE);
                }
                self.footer(&[(Action::Back, "CLOSE")]);
                self.modal = Some(Modal::Notes(top));
            }
            Some(Modal::Linux(w)) => {
                self.dialog("Windows version needed", &w);
                self.footer(&[(Action::Ok, "START ANYWAY"), (Action::Back, "GO BACK")]);
                self.modal = Some(Modal::Linux(w));
            }
            Some(Modal::Approve) => {
                let h = &self.games[self.sel].h;
                let files = h.shipped_binaries();
                let mut body = String::from("This handler comes with its own files that run inside the game. They are from the Nucleus hub and not checked by big-picture-coop:\n");
                for f in files.iter().take(8) {
                    body.push_str(&format!("    {}\n", f.strip_prefix(&h.script_folder).unwrap_or(f).display()));
                }
                if files.len() > 8 {
                    body.push_str(&format!("    and {} more\n", files.len() - 8));
                }
                body.push_str("They go into the players' own copies, never into your real game. You are asked again if they change.");
                self.dialog("Use this handler's files?", &body);
                self.footer(&[(Action::Ok, "USE THEM AND PLAY"), (Action::Back, "CANCEL")]);
                self.modal = Some(Modal::Approve);
            }
            Some(Modal::Assign(queue, seen)) => {
                let i = queue[0];
                let r = self.panel(1040.0, 520.0);
                let cx = r.x + r.w / 2.0;
                self.g.text_mid(&format!("Player {}", i + 1), cx, r.y + 44.0, 52.0, true, PLAYER[i % 4]);
                self.g.text_mid("Press A on the controller for this player", cx, r.y + 128.0, 32.0, true, TEXT);
                self.g.text_mid("or Enter on the keyboard for keyboard and mouse", cx, r.y + 180.0, 26.0, false, DIM);
                let pads: Vec<String> = self.pads().iter().filter(|p| !p.steam_virtual || p.deck_controls).map(|p| p.label()).collect();
                let found = if pads.is_empty() { "No controllers found".into() } else { pads.join("   ") };
                let l = self.layout();
                self.diagram(l, rect(r.x, r.y + 236.0, r.w, 180.0));
                let fw = self.g.text_width(&found, 23.0, false).min(920.0);
                self.g.text_fit(&found, cx - fw / 2.0, r.y + 448.0, 920.0, 23.0, false, DIM);
                self.footer(&[(Action::Ok, "THIS CONTROLLER"), (Action::Back, "CANCEL")]);
                self.modal = Some(Modal::Assign(queue, seen));
            }
            Some(Modal::Keyboard(t, kr, kc, shift)) => {
                let r = self.panel(1180.0, 690.0);
                self.g.text("Launch arguments", r.x + 50.0, r.y + 32.0, 34.0, true, TEXT);
                let b = rect(r.x + 50.0, r.y + 92.0, r.w - 100.0, 70.0);
                self.g.fill(b, 8.0, rgb(0x0e141b));
                let mut shown = format!("{t}|");
                while self.g.text_width(&shown, 28.0, false) > b.w - 40.0 {
                    shown.remove(0);
                }
                self.g.text(&shown, b.x + 20.0, b.y + 16.0, 28.0, false, TEXT);
                for row in 0..=KEYS.len() {
                    let n = if row < KEYS.len() { 10 } else { KEYS_LAST.len() };
                    let kw = (r.w - 100.0 - (n - 1) as f32 * 10.0) / n as f32;
                    for c in 0..n {
                        let k = rect(r.x + 50.0 + c as f32 * (kw + 10.0), r.y + 184.0 + row as f32 * 80.0, kw, 70.0);
                        let on = (row, c) == (kr, kc);
                        self.hits.push((k, Hit::Key(row, c)));
                        self.g.fill(k, 8.0, if on { WHITE } else { PANEL_ON });
                        let label = match KEYS.get(row) {
                            Some(s) => {
                                let ch = s.chars().nth(c).unwrap_or(' ');
                                (if shift { ch.to_ascii_uppercase() } else { ch }).to_string()
                            }
                            None => KEYS_LAST[c].to_string(),
                        };
                        self.g.text_mid(&label, k.x + kw / 2.0, k.y + 15.0, 29.0, true, if on { BG } else { TEXT });
                    }
                }
                self.footer(&[(Action::X, "DELETE"), (Action::Y, "SPACE"), (Action::Back, "CANCEL")]);
                self.modal = Some(Modal::Keyboard(t, kr, kc, shift));
            }
            None => {}
        }
    }

    // ---- tests ----

    /// Comma-separated steps: up down left right ok back x y, enter (keyboard), pad:eventN (A on
    /// that controller), type:TEXT, shot:FILE.png. Nothing is started.
    fn script(&mut self, s: &str) -> Result<(), String> {
        for step in s.split(',') {
            self.frame(None, None);
            let a = match step {
                "up" => Action::Up,
                "down" => Action::Down,
                "left" => Action::Left,
                "right" => Action::Right,
                "ok" => Action::Ok,
                "back" => Action::Back,
                "x" => Action::X,
                "y" => Action::Y,
                "enter" => {
                    self.key(Action::Ok);
                    continue;
                }
                _ => {
                    let (what, v) = step.split_once(':').ok_or(format!("test: {step}?"))?;
                    match what {
                        "shot" => self.frame(None, Some(v)),
                        "busy" => self.frame(Some("Starting..."), Some(v)),
                        "pad" => {
                            let p = pads::list().into_iter().find(|p| p.event == v).ok_or(format!("test: no {v}"))?;
                            self.assign_press(p);
                        }
                        "wait" => {
                            // Time passes as in the real menu: pending presses settle on the way.
                            let until = Instant::now() + Duration::from_millis(v.parse().map_err(|_| format!("test: {step}?"))?);
                            while Instant::now() < until {
                                std::thread::sleep(Duration::from_millis(10));
                                self.settle_assign();
                            }
                        }
                        "type" => {
                            if let Some(Modal::Keyboard(t, ..)) = &mut self.modal {
                                t.push_str(v);
                            }
                        }
                        _ => return Err(format!("test: {step}?")),
                    }
                    continue;
                }
            };
            self.act(a, None);
        }
        Ok(())
    }
}
