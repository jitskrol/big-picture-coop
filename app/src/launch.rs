// SPDX-License-Identifier: GPL-3.0-or-later
//! Preparing and starting every player: game copy, Goldberg, Proton prefix, the handler's
//! Play(), then the game inside a sandbox that only shows that player's controller.

use crate::engine::RegEdit;
use crate::features;
use crate::handler::{data_dir, Handler};
use crate::addon;
use crate::instance;
use crate::layout;
use crate::osk::{Place, Room};
use crate::pads::{self, Pad};
use crate::programs::{self, Program};
use crate::steam;
use crate::vpad;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub struct Opts {
    pub players: usize,
    pub pads: Option<String>,
    pub proton: Option<PathBuf>,
    pub goldberg: Option<PathBuf>,
    pub options: Vec<(String, String)>,
    pub online: bool,
    pub yes: bool,
    pub dry_run: bool,
    pub verbose: bool,
    pub screen: Screen,
    /// Already inside the nested KWin window.
    pub inner: bool,
    /// Screen layout (see layout.rs); default: the first one for the number of players.
    pub layout: Option<String>,
    /// Values for the Linux add-on's options.
    pub set: Vec<(String, String)>,
    /// Extra launch arguments for the game.
    pub args: String,
    /// Buttons for the on-screen keyboard (vpad::KEYBOARD_BUTTONS).
    pub keyboard: Option<(u16, u16)>,
    /// Where our own keyboard appears.
    pub keyboard_place: Place,
}

/// What each player's game sees as its screen.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    /// Pick: gamescope inside Game Mode's nested window, a Wine desktop on an X11 desktop.
    Auto,
    /// The real screen; coop-wm.py moves and trims the game windows.
    Shared,
    /// Each player in its own gamescope of the tile's size.
    Gamescope,
    /// Each player in its own Wine virtual desktop of the tile's size.
    WineDesktop,
    /// Each player on its own nested X server (Xephyr) of the tile's size.
    Xephyr,
}

/// Nucleus gives every player a Goldberg Steam id from this base (handlers rely on it: DST's
/// handler finds its settings in the folder named after the account id 1062859710 + player).
const STEAM_ID_BASE: u64 = 76561199023125438;

/// Extra height of a player's own screen, kept hidden below the player's area. A windowed game
/// sized to the area puts its title bar above the screen's top edge, and Wine limits a window to
/// the screen height + 12 px: without this room the game area would stop about 22 px short of
/// the bottom. coop-wm.py shows only the top W x H. (A Wine desktop cannot be taller than the
/// real screen, so there the room only exists for players stacked in quadrants.)
const SCREEN_SPARE: u32 = 48;

pub static STOP: AtomicBool = AtomicBool::new(false);
unsafe extern "C" {
    pub fn signal(signum: i32, handler: extern "C" fn(i32)) -> usize;
    pub fn kill(pid: i32, sig: i32) -> i32;
}
pub extern "C" fn on_signal(_: i32) {
    STOP.store(true, Ordering::SeqCst);
}
pub const SIGHUP: i32 = 1;
pub const SIGINT: i32 = 2;
const SIGKILL: i32 = 9;
pub const SIGTERM: i32 = 15;

/// A program to start, without the Steam overlay and Steam's idea of which game this is: only the
/// menu's own window has those (big-picture-coop.sh), which Remote Play needs to show it.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let mut c = Command::new(program);
    for v in ["LD_PRELOAD", "SteamAppId", "SteamGameId"] {
        c.env_remove(v);
    }
    c
}

/// Steam's number for a non-Steam entry, from the SteamGameId it starts that entry with. None for a
/// normal game's id, which has nothing in the upper half.
fn shortcut_app_id(game_id: &str) -> Option<u64> {
    game_id.parse::<u64>().ok().map(|id| id >> 32).filter(|&id| id != 0)
}

/// Keeps Steam on the menu's controller layout until this is dropped. Steam picks the layout of the
/// window in front. It doesn't know the players' windows, so it would use its Desktop layout, where
/// every controller (all of them while streaming with Remote Play) moves the mouse.
pub struct PadLayout(std::process::Child);

impl PadLayout {
    /// None if Steam didn't start us on a desktop (big-picture-coop.sh drops SteamGameId in Game Mode).
    pub fn keep() -> Option<Self> {
        let id = shortcut_app_id(&std::env::var("SteamGameId").ok()?)?;
        println!("Steam keeps the controller layout of this menu ({id}) during the game");
        Self::ask(id).map(Self)
    }

    fn ask(id: u64) -> Option<std::process::Child> {
        let url = format!("steam://forceinputappid/{id}");
        let r = command("steam").args(["-ifrunning", &url]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        r.map_err(|e| println!("Controller layout: cannot run steam: {e}")).ok()
    }
}

impl Drop for PadLayout {
    fn drop(&mut self) {
        self.0.wait().ok(); // the requests must arrive in order
        if let Some(mut c) = Self::ask(0) {
            std::thread::spawn(move || c.wait());
        }
    }
}

/// Steam's Game Mode (a gamescope session, e.g. a Steam Deck) shows one window at a time.
pub fn in_gamemode() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").map(|v| v == "gamescope").unwrap_or(false)
        || std::env::var("GAMESCOPE_WAYLAND_DISPLAY").is_ok()
}

/// Game Mode, or a Wayland desktop with KWin (SteamOS desktop mode): coop-wm.py cannot place
/// windows there, so everything runs inside a nested KWin window instead.
pub fn needs_nested_kwin() -> bool {
    in_gamemode() || (std::env::var("XDG_SESSION_TYPE").map(|v| v == "wayland").unwrap_or(false) && have("kwin_wayland"))
}

/// Start a nested KWin compositor as one full-screen window (KWin's X11 windowed backend on the
/// outer display, with its own Xwayland), and run big-picture-coop again inside it with --inner.
pub fn run_nested(args: &[String], dry_run: bool) -> Result<(), String> {
    if !have("kwin_wayland") {
        return Err("Game Mode needs kwin_wayland (part of SteamOS)".into());
    }
    let display = std::env::var("DISPLAY").map_err(|_| "Game Mode: no DISPLAY to open the nested KWin window on")?;
    let (_, _, w, h) = layout::monitors(tools_dir().as_deref())[0];
    let data = data_dir();
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let me = std::env::current_exe().map_err(|e| e.to_string())?;
    let q = |a: &str| format!("'{}'", a.replace('\'', "'\\''"));
    let inner = data.join("inner.sh");
    // The nested KWin gets its own settings. With the desktop's, it takes over the scale of the
    // last screen used there (kwinrc, [Xwayland] Scale): 1.35 on a TV made every player's screen
    // 1.35 times too big, scaled down again. The games get the normal settings folder back.
    let conf = data.join("kwin-config");
    std::fs::remove_dir_all(&conf).ok();
    std::fs::create_dir_all(&conf).map_err(|e| e.to_string())?;
    std::fs::write(conf.join("kwinrc"), "[Xwayland]\nScale=1\n").map_err(|e| e.to_string())?;
    let restore = match std::env::var("XDG_CONFIG_HOME") {
        Ok(d) => format!("export XDG_CONFIG_HOME={}", q(&d)),
        Err(_) => "unset XDG_CONFIG_HOME".into(),
    };
    let mut sh = format!("#!/usr/bin/env bash\nunset LD_PRELOAD  # the players do not get the Steam overlay\n{restore}\nexec ");
    sh.push_str(&q(&me.to_string_lossy()));
    for a in args {
        sh.push(' ');
        sh.push_str(&q(a));
    }
    sh.push_str(" --inner\n");
    std::fs::write(&inner, sh).map_err(|e| e.to_string())?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&inner, std::fs::Permissions::from_mode(0o755)).map_err(|e| e.to_string())?;
    let kwin: Vec<String> = vec![
        "kwin_wayland".into(), "--x11-display".into(), display.clone(), "--width".into(), w.to_string(),
        "--height".into(), h.to_string(), "--fullscreen".into(), "true".into(),
        // Own socket name: the outer session may already use wayland-0.
        "--socket".into(), "bpcoop-0".into(), "--no-lockscreen".into(), "--no-global-shortcuts".into(),
        "--xwayland".into(), "--exit-with-session".into(), inner.to_string_lossy().into_owned(),
    ];
    println!("Nested KWin window {w}x{h} on {display} (Game Mode or Wayland desktop)");
    if dry_run {
        println!("  dbus-run-session {}", kwin.join(" "));
    }
    let mut c = command("dbus-run-session");
    c.args(&kwin).env("XDG_CONFIG_HOME", &conf);
    // Game Mode exports the Gamescope WSI Vulkan layer for the outer gamescope. Our windows live
    // on the nested KWin (and each player's own gamescope), so that layer must stay out:
    // otherwise a player's gamescope fails with "CreateSwapchainKHR: Hooking has failed somewhere".
    c.env_remove("GAMESCOPE_WAYLAND_DISPLAY").env("ENABLE_GAMESCOPE_WSI", "0");
    // Game Mode also asks every program to use Steam's on-screen keyboard, which kept popping up
    // and taking the controllers. The real trigger: each player's gamescope uses SDL3, which on a
    // Steam Deck opens it through steam://open/keyboard as soon as text input starts.
    for v in ["GTK_IM_MODULE", "QT_IM_MODULE", "XMODIFIERS", "SDL_ENABLE_STEAM_SCREEN_KEYBOARD", "LD_PRELOAD"] {
        c.env_remove(v);
    }
    c.env("SDL_ENABLE_SCREEN_KEYBOARD", "0");
    if dry_run {
        return Ok(());
    }
    // Stopping big-picture-coop (Steam's stop button, systemctl stop, Ctrl+C) stops the nested session:
    // the inner big-picture-coop gets SIGTERM too and closes every player.
    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
        signal(SIGHUP, on_signal);
    }
    use std::os::unix::process::CommandExt;
    let mut child = c.process_group(0).spawn().map_err(|e| format!("could not start the nested KWin: {e}"))?;
    let mut sent = None;
    loop {
        if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
            if !st.success() && sent.is_none() {
                return Err(format!("the nested KWin session ended with {st}"));
            }
            return Ok(());
        }
        if STOP.load(Ordering::SeqCst) {
            match sent {
                None => {
                    // Ask the inner big-picture-coop to close the players; KWin then ends with it.
                    // (Stopping KWin first kills the inner one before it has cleaned up.)
                    let inner_pid = std::fs::read_to_string(data.join("inner.pid")).ok().and_then(|t| t.trim().parse::<i32>().ok());
                    match inner_pid {
                        Some(pid) if Path::new(&format!("/proc/{pid}")).exists() => unsafe { kill(pid, SIGTERM) },
                        _ => unsafe { kill(-(child.id() as i32), SIGTERM) },
                    };
                    sent = Some(Instant::now());
                }
                Some(t) if t.elapsed() > Duration::from_secs(20) => {
                    unsafe { kill(-(child.id() as i32), SIGKILL) };
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// The folder with the shell scripts and coop-wm.py (the repository), found from the program's
/// location or the current folder.
pub const NO_NETWORK: &str = "Players find each other's game over the local network, even on one device, so \
most games (Don't Starve Together, Valheim) need Wi-Fi or a network cable on to join. No internet is needed.";

/// Whether any network other than the device's own loopback is up. Without one, games that look
/// for each other with a LAN broadcast find nothing: on 2026-12-17 a Deck with Wi-Fi off hosted a
/// DST world that the other player never saw.
pub fn local_network_up() -> bool {
    std::fs::read_dir("/sys/class/net").into_iter().flatten().flatten().any(|e| {
        e.file_name() != "lo"
            && std::fs::read_to_string(e.path().join("operstate")).map(|s| s.trim() == "up").unwrap_or(false)
    })
}

pub fn tools_dir() -> Option<PathBuf> {
    if let Ok(d) = std::env::var("BPCOOP_HOME") {
        return Some(PathBuf::from(d));
    }
    let mut starts = vec![];
    if let Ok(exe) = std::env::current_exe() {
        starts.push(exe);
    }
    if let Ok(cwd) = std::env::current_dir() {
        starts.push(cwd.join("x"));
    }
    for s in starts {
        let mut d = s.as_path();
        while let Some(p) = d.parent() {
            if p.join("coop-wm.py").is_file() {
                return Some(p.to_path_buf());
            }
            d = p;
        }
    }
    None
}

pub fn have(cmd: &str) -> bool {
    std::env::var("PATH")
        .unwrap_or_default()
        .split(':')
        .any(|d| Path::new(d).join(cmd).is_file())
}

/// Split a Windows-style argument string, keeping "quoted parts" together.
fn split_args(s: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let (mut quoted, mut any) = (false, false);
    for ch in s.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any || !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            c => cur.push(c),
        }
    }
    if any || !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn reg_file(edits: &[RegEdit]) -> String {
    let mut out = String::from("REGEDIT4\r\n");
    // No line breaks from a handler: they would start new registry lines.
    let one_line = |s: &str| s.replace(['\r', '\n'], " ");
    let esc = |s: &str| one_line(s).replace('\\', "\\\\").replace('"', "\\\"");
    let mut last = String::new();
    for e in edits {
        let base = match e.base.to_uppercase().as_str() {
            "HKCU" => "HKEY_CURRENT_USER".to_string(),
            "HKLM" => "HKEY_LOCAL_MACHINE".to_string(),
            b => b.to_string(),
        };
        let section = format!("[{}\\{}]", one_line(&base), one_line(e.key.trim_matches('\\')));
        if section != last {
            out.push_str(&format!("\r\n{section}\r\n"));
            last = section;
        }
        let data = match e.kind.as_str() {
            "DWord" => format!("dword:{:08x}", e.value.trim().parse::<i64>().unwrap_or(0) as u32),
            "QWord" => {
                let v = e.value.trim().parse::<i64>().unwrap_or(0) as u64;
                format!("hex(b):{}", v.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(","))
            }
            "Raw" => one_line(&e.value),
            _ => format!("\"{}\"", esc(&e.value)),
        };
        out.push_str(&format!("\"{}\"={}\r\n", esc(&e.name), data));
    }
    out
}

/// The 64-bit Goldberg dll; its folder also has the 32-bit one when the game needs that.
fn goldberg_dll(given: Option<&Path>, exe: &Path) -> Result<PathBuf, String> {
    let mut cands: Vec<PathBuf> = given.into_iter().map(Path::to_path_buf).collect();
    if let Some(t) = tools_dir() {
        cands.extend([t.join("goldberg/steam_api64.dll"), t.join("steam_api64.dll")]);
    }
    cands.push(data_dir().join("goldberg/steam_api64.dll"));
    // Windows programs say in their header what they are: 0x14c is 32-bit.
    let is32 = || -> Option<bool> {
        use std::os::unix::fs::FileExt;
        let (f, mut b) = (std::fs::File::open(exe).ok()?, [0u8; 4]);
        f.read_exact_at(&mut b, 0x3c).ok()?;
        let header = u32::from_le_bytes(b) as u64;
        f.read_exact_at(&mut b[..2], header + 4).ok()?;
        Some(b[0] == 0x4c && b[1] == 0x01)
    };
    let name = if is32().unwrap_or(false) { "steam_api.dll" } else { "steam_api64.dll" };
    cands.into_iter().find(|p| p.with_file_name(name).is_file()).ok_or(format!(
        "This game needs the Goldberg file {name} ({}-bit, from gbe_fork). Put it in ~/.local/share/big-picture-coop/goldberg/.",
        if name == "steam_api.dll" { 32 } else { 64 }
    ))
}

/// Everything needed to start this game is there; otherwise what is missing.
pub fn ready(h: &Handler, root: &Path) -> Result<(), String> {
    let at = locate(h, root)?;
    if h.game["UseGoldberg"].as_bool().unwrap_or(false) {
        goldberg_dll(None, &at.root.join(&at.exe_rel))?;
    }
    if !have("bwrap") {
        return Err("bwrap (bubblewrap) is not installed".into());
    }
    steam::default_proton(root).map(|_| ()).ok_or("No Proton found. Install one in Steam: Library > Tools.".into())
}

struct PlayerPlan {
    n: usize, // 1-based
    dir: PathBuf,
    rect: (u32, u32, u32, u32),
    /// Where the on-screen keyboard goes.
    keyboard: Room,
    pad: Option<Pad>,
    /// What is started: the game's program, or the handler's launcher.
    exe: PathBuf,
    launcher: bool,
    args: Vec<String>,
    /// WINEDLLOVERRIDES entries (dll names to load native-first).
    dll_overrides: Vec<String>,
    /// Programs of the handler that start before this player's game.
    programs: Vec<Program>,
}

/// The Steam game a handler is for.
pub struct Located {
    pub appid: String,
    /// Where Steam installed it.
    pub install: PathBuf,
    /// The game folder as the handler means it: on Windows, Nucleus users pick the program itself, and
    /// its folder (without the handler's BinariesFolder) is the game folder. Often the same as
    /// `install`, but Elden Ring for example has everything in a folder "Game" inside it.
    pub root: PathBuf,
    /// The program, relative to `root`.
    pub exe_rel: String,
}

pub fn locate(h: &Handler, steam_root: &Path) -> Result<Located, String> {
    let (g, name) = (&h.game, h.name());
    let appid = h.appid().ok_or("the handler has no SteamID (only Steam games are supported so far)")?;
    let install = steam::app_dir(steam_root, &appid).ok_or(format!("{name} is not installed in Steam"))?;
    let bin = g["BinariesFolder"].as_str().unwrap_or("").replace('\\', "/");
    let exe_name = g["ExecutableName"].as_str().ok_or("the handler has no ExecutableName")?;
    let exe_rel = if bin.is_empty() { exe_name.to_string() } else { format!("{}/{exe_name}", bin.trim_matches('/')) };
    let Some((root, exe_rel)) = find_program(&install, &exe_rel) else {
        let what = match linux_build(&install, &exe_rel) {
            Some(elf) => format!(
                "{name} is installed as its Linux version ({}), but this handler is made for Windows.",
                elf.file_name().unwrap_or_default().to_string_lossy()
            ),
            None => format!("The Windows version of {name} is not installed ({exe_rel} is missing)."),
        };
        return Err(format!("{what} To download the Windows version, go to {SWITCH_TO_WINDOWS}").replace("{name}", &name));
    };
    Ok(Located { appid, install, root, exe_rel })
}

/// How deep below the game folder programs are looked for.
const PROGRAM_DEPTH: usize = 6;

/// Every file under `dir` whose path ends with `rel` (upper and lower case are the same, as on
/// Windows), nearest first. Linked folders are only followed when `links` is set.
fn files_ending_with(dir: &Path, rel: &str, links: bool) -> Vec<PathBuf> {
    let want: Vec<String> = rel.split('/').filter(|c| !c.is_empty()).map(str::to_lowercase).collect();
    let mut found = vec![];
    let mut level = vec![dir.to_path_buf()];
    for _ in 0..PROGRAM_DEPTH + want.len() {
        let mut next = vec![];
        for d in &level {
            for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    if links || !p.is_symlink() {
                        next.push(p);
                    }
                    continue;
                }
                let have: Vec<String> =
                    p.strip_prefix(dir).unwrap_or(&p).components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect();
                if !want.is_empty() && have.ends_with(&want) && p.is_file() {
                    found.push(p);
                }
            }
        }
        level = next;
    }
    // Side by side in folders like Win32 and Win64: the 64-bit one.
    found.sort_by_key(|p| {
        let r = p.strip_prefix(dir).unwrap_or(p);
        (r.components().count(), !r.to_string_lossy().contains("64"), p.clone())
    });
    found
}

/// The game folder and the program inside it, for a program the handler calls `exe_rel`: right in the
/// install folder, or else in the nearest folder below that has it (Game, Bin, ...).
fn find_program(install: &Path, exe_rel: &str) -> Option<(PathBuf, String)> {
    if install.join(exe_rel).is_file() {
        return Some((install.to_path_buf(), exe_rel.to_string()));
    }
    let exe = files_ending_with(install, exe_rel, false).into_iter().next()?;
    let mut root = exe.as_path();
    for _ in exe_rel.split('/').filter(|c| !c.is_empty()) {
        root = root.parent()?;
    }
    let rel = exe.strip_prefix(root).ok()?.to_string_lossy().into_owned();
    Some((root.to_path_buf(), rel))
}

/// The program the handler wants started in place of the game's own (which that program then starts):
/// ExecutableToLaunch, or else LauncherExe. For example the launcher of a co-op mod.
fn launcher_name(game: &Value) -> Option<String> {
    ["ExecutableToLaunch", "LauncherExe"]
        .iter()
        .filter_map(|k| game[*k].as_str())
        .map(|v| v.trim().replace('\\', "/").trim_matches('/').to_string())
        .find(|v| !v.is_empty())
}

/// The launcher inside a player's game folder. Looked up after the handler's Play(), which often puts it there.
fn find_launcher(game: &Value, inst: &Path, root: &Path, files: &Path) -> Result<Option<PathBuf>, String> {
    let Some(name) = launcher_name(game) else { return Ok(None) };
    if name.contains(':') || name.contains("NucleusDefined") || name.split('/').any(|c| c == "..") {
        // A program elsewhere on a Windows PC, or one Nucleus asks the user for.
        println!("  launcher {name}: only launchers inside the game folder are supported, starting the game itself");
        return Ok(None);
    }
    if let Some(p) = Some(inst.join(&name)).filter(|p| p.is_file()).or_else(|| files_ending_with(inst, &name, true).into_iter().next()) {
        return Ok(Some(p));
    }
    // Some handlers bring the launcher and leave the one in the game folder out of the players' copies.
    let file = name.rsplit('/').next().unwrap_or(&name);
    let left_out = game["FileSymlinkExclusions"].as_array().into_iter().flatten().filter_map(|v| v.as_str()).any(|v| v.eq_ignore_ascii_case(file));
    let fix = if left_out {
        format!("It normally comes with the handler: download the handler again, or put the files of the mod it belongs to in {}.", files.display())
    } else {
        format!("If it belongs to a mod, install that mod in {} (see the handler's notes).", root.display())
    };
    Err(format!("{name} is missing. This handler starts the game through it. {fix}"))
}

const SWITCH_TO_WINDOWS: &str = "{name} > Properties > Compatibility in Steam, tick \"Force the use of a specific \
Steam Play compatibility tool\", pick a Proton version, and let Steam download it.";

fn is_elf(p: &Path) -> bool {
    let mut b = [0u8; 4];
    std::fs::File::open(p).and_then(|mut f| std::io::Read::read_exact(&mut f, &mut b)).is_ok() && b == *b"\x7fELF"
}

/// A Linux program of the game, if this install looks like the game's Linux version: an ELF file that is
/// not a library (no ".so" in its name), in the game folder, the Windows program's folder, or one folder
/// down from either. Libraries alone don't count: some Windows versions ship a few.
pub fn linux_build(orig: &Path, exe_rel: &str) -> Option<PathBuf> {
    let mut dirs = vec![orig.to_path_buf()];
    if let Some(d) = Path::new(exe_rel).parent().filter(|d| !d.as_os_str().is_empty()) {
        dirs.push(orig.join(d));
    }
    let mut look = dirs.clone();
    for d in &dirs {
        if let Ok(rd) = std::fs::read_dir(d) {
            look.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
        }
    }
    for d in look {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        let mut found: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| !p.file_name().map(|n| n.to_string_lossy().contains(".so")).unwrap_or(true))
            .filter(|p| is_elf(p))
            .collect();
        found.sort();
        if let Some(p) = found.into_iter().next() {
            return Some(p);
        }
    }
    None
}

/// A warning when the Windows program is there but the install looks like the Linux version (as happens
/// when Steam kept a few Windows files after switching): the game would most likely crash without a word.
/// None when the user forced a compatibility tool for this game in Steam.
pub fn linux_warning(h: &Handler, root: &Path) -> Option<String> {
    let at = locate(h, root).ok()?;
    let forced = steam::forced_compat_tool(root, &at.appid).filter(|t| !t.to_lowercase().contains("linuxruntime"));
    if forced.is_some() {
        return None;
    }
    let exe = at.root.join(&at.exe_rel);
    let elf = linux_build(&at.install, &exe.strip_prefix(&at.install).unwrap_or(&exe).to_string_lossy())?;
    let name = h.name();
    let file = elf.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Some(format!(
        "It looks like you are trying to launch the Linux version of {name} ({file}) using a handler made for \
         Windows. This will likely result in a crash. To download the Windows version, go to {SWITCH_TO_WINDOWS}"
    ).replace("{name}", &name))
}

pub fn play(h: &Handler, o: &Opts) -> Result<(), String> {
    let g = &h.game;
    let name = h.name();
    println!("{name}: handler {} by {}", h.id(), h.hub["Maintainer"]["Name"].as_str().unwrap_or("?"));
    if let Some(d) = g["Description"].as_str() {
        println!("Handler notes: {d}");
    }
    let addon = h.appid().map(|a| addon::load(&a)).unwrap_or_default();
    if let Some(tip) = &addon.tip {
        println!("Big Picture Co-Op tip: {tip}");
    }
    if !local_network_up() {
        println!("No network is up (Wi-Fi off?). {NO_NETWORK}");
    }
    if let Some((k, _)) = o.set.iter().find(|(k, _)| !addon.options.iter().any(|a| a.key == *k)) {
        return Err(format!("--set: {name} has no option {k}"));
    }
    let max = g["MaxPlayersOneMonitor"].as_u64().or(g["MaxPlayers"].as_u64()).unwrap_or(4) as usize;
    if o.players < 1 || o.players > max.min(4) {
        return Err(format!("--players must be between 1 and {}", max.min(4)));
    }
    if !h.engine.has_play() {
        println!("(this handler has no Play function)");
    }
    h.confirm_binaries(o.yes)?;

    // Game, Proton, Goldberg
    let root = steam::find_root().ok_or("Steam folder not found")?;
    let Located { appid, install, root: orig, exe_rel } = locate(h, &root)?;
    if orig != install {
        println!("Game folder: {} (where {exe_rel} is)", orig.display());
    }
    if let Some(w) = linux_warning(h, &root) {
        println!("Warning: {w}");
    }
    let proton = match &o.proton {
        Some(p) => p.clone(),
        None => steam::default_proton(&root).ok_or("no Proton found (install one from Steam > Library > Tools)")?,
    };
    if !proton.join("proton").is_file() {
        return Err(format!("{} is not a Proton folder", proton.display()));
    }
    let tools = tools_dir();
    let use_goldberg = g["UseGoldberg"].as_bool().unwrap_or(false);
    let goldberg = if use_goldberg { Some(goldberg_dll(o.goldberg.as_deref(), &orig.join(&exe_rel))?) } else { None };
    if !have("bwrap") {
        return Err("bwrap (bubblewrap) is not installed".into());
    }
    let screen = match o.screen {
        // Inside the nested KWin, Wine does not follow window resizes: one gamescope per player.
        Screen::Auto if o.inner && have("gamescope") => Screen::Gamescope,
        Screen::Auto if have("Xephyr") && std::env::var("DISPLAY").is_ok() => Screen::Xephyr,
        Screen::Auto => Screen::WineDesktop,
        s => s,
    };
    if screen == Screen::Xephyr && !have("Xephyr") {
        return Err("Xephyr is not installed".into());
    }
    if screen == Screen::Gamescope && !have("gamescope") {
        return Err("gamescope is not installed".into());
    }
    // With a screen of its own, the game's screen is exactly the player's tile.
    let own = screen != Screen::Shared;

    // Controllers and layout
    let all = pads::list();
    println!("Controllers found:");
    for p in &all {
        println!("  {} {}{}", p.event, p.name, if p.steam_virtual { " (Steam virtual pad)" } else { "" });
    }
    let chosen = pads::choose(&all, o.players, o.pads.as_deref())?;
    let with_pad = chosen.iter().flatten().count();
    if with_pad < o.players {
        println!("Warning: fewer controllers than players. Extra players get no controller.");
    }
    let lay = match &o.layout {
        Some(id) => layout::by_id(id)?,
        None => layout::default_for(o.players).ok_or("no layout for this number of players")?,
    };
    if lay.players() != o.players {
        return Err(format!("layout {} is for {} players", lay.id, lay.players()));
    }
    let monitors = layout::monitors(tools.as_deref());
    let rects = lay.rects(&monitors)?;
    let sizes: Vec<String> = rects.iter().map(|((x, y, w, h), _)| format!("{w}x{h}+{x}+{y}")).collect();
    println!("Layout {}: {}{}", lay.id, sizes.join(" "), match screen {
        Screen::Gamescope => ", each in its own gamescope",
        Screen::WineDesktop => ", each in its own Wine desktop",
        Screen::Xephyr => ", each on its own X screen (Xephyr)",
        _ => "",
    });

    // Options (Game.AddOption): defaults, then --option key=value
    let opts_list = h.engine.eval_json("__options()")?;
    let mut options = serde_json::Map::new();
    for op in opts_list.as_array().cloned().unwrap_or_default() {
        let key = op["Key"].as_str().unwrap_or("").to_string();
        let mut val = op["Default"].clone();
        if let Some((_, v)) = o.options.iter().find(|(k, _)| *k == key) {
            val = match &op["List"] {
                Value::Array(l) => l.iter().find(|x| x.as_str().map(|s| s == v).unwrap_or(x.to_string() == *v)).cloned().unwrap_or(json!(v)),
                _ => match v.as_str() {
                    "true" => json!(true),
                    "false" => json!(false),
                    _ => v.parse::<f64>().map(|n| json!(n)).unwrap_or(json!(v)),
                },
            };
        }
        println!("Option {key} = {val}  ({})", op["Name"].as_str().unwrap_or(""));
        options.insert(key, val);
    }

    // Per-player setup
    let gdir = data_dir().join("games").join(h.slug());
    // Where the game keeps the user's own settings when it is played normally.
    let steam_user = steam::user_folder(&root, &appid).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let mut ctx_players = vec![];
    for i in 0..o.players {
        let ((x, y, w, hgt), (_, _, sw, sh)) = rects[i];
        let pdir = gdir.join(format!("p{}", i + 1));
        let drive_c = pdir.join("pfx/pfx/drive_c");
        let (cx, cy) = if own { (0, 0) } else { (x, y) };
        ctx_players.push(json!({
            "PlayerID": i, "Nickname": format!("Player{}", i + 1),
            "Width": w, "Height": hgt, "PosX": cx, "PosY": cy, "MonitorWidth": if own { w } else { sw },
            "MonitorHeight": if own { hgt } else { sh },
            "GamepadId": if chosen[i].is_some() { json!(0) } else { json!(-1) },
            "NumControllers": with_pad, "NumberOfPlayers": o.players,
            "SteamID": (STEAM_ID_BASE + i as u64).to_string(), "SteamLang": "english",
            "Options": options.clone(),
            "RootInstallFolder": orig.to_string_lossy(), "InstanceFolder": pdir.join("game").to_string_lossy(),
            "ScriptFolder": h.script_folder.to_string_lossy(),
            "HandlersFolder": h.js.parent().unwrap_or(Path::new(".")).to_string_lossy(),
            "NucleusFolder": data_dir().to_string_lossy(),
            "UserRoot": drive_c.join("users/steamuser").to_string_lossy(), "DriveC": drive_c.to_string_lossy(),
            "SteamUser": steam_user,
        }));
    }
    let all_ctx = Value::Array(ctx_players.clone());
    let mut plans = vec![];
    for i in 0..o.players {
        let n = i + 1;
        let pdir = gdir.join(format!("p{n}"));
        let inst = pdir.join("game");
        std::fs::create_dir_all(pdir.join("pfx")).map_err(|e| e.to_string())?;
        print!("Player {n}: building game folder... ");
        let built = instance::build(&orig, &inst, g, &addon.copy, use_goldberg)?;
        print!("{} links, {} copies", built.links, built.copies);
        let exe = inst.join(&exe_rel);
        if let Some(dll) = &goldberg {
            let who = instance::Identity {
                name: format!("Player{n}"),
                steam_id: STEAM_ID_BASE + i as u64,
                appid: appid.clone(),
                language: "english".into(),
            };
            instance::goldberg(&inst, &built.steam_apis, dll, exe.parent().unwrap(), &who)?;
            print!(", Goldberg as {} ({})", who.name, who.steam_id);
        }
        println!();
        // The handler's Play() for this player; its file access is limited to this player's folder.
        {
            let mut st = h.engine.state.borrow_mut();
            st.guard = Default::default();
            st.guard.allow(&pdir);
            st.reg.clear();
            st.writes.clear();
            st.written.clear();
            st.programs.clear();
        }
        h.engine.set_player(&ctx_players[i], &all_ctx)?;
        if h.engine.has_play() {
            h.engine.eval("Game.Play();", "Game.Play").map_err(|e| format!("player {n}: {e}"))?;
        }
        let out = h.engine.eval_json("__contextOut()")?;
        let (reg, writes, written, wanted) = {
            let st = h.engine.state.borrow();
            (st.reg.clone(), st.writes.clone(), st.written.clone(), st.programs.clone())
        };
        // DLLs the handler puts into the game (proxy dlls such as winmm.dll or version.dll) load on
        // Windows because they sit next to the game; Wine prefers its own builtin ones unless told.
        let mut overrides: Vec<String> = written
            .iter()
            .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()))
            .filter(|n| n.ends_with(".dll") && !n.starts_with("steam_api"))
            .map(|n| n.trim_end_matches(".dll").to_string())
            .collect();
        overrides.sort();
        overrides.dedup();
        if !overrides.is_empty() {
            println!("  handler dlls preferred over Wine's own: {}", overrides.join(", "));
        }
        for wl in &writes {
            println!("  handler {wl}");
        }
        let mut programs = vec![];
        for r in &wanted {
            match programs::prepare(r, h.files_folder(), &pdir, &addon.program_files) {
                Ok((p, lines)) => {
                    println!("  handler program {}, starts before this player's game", p.exe.display());
                    lines.iter().for_each(|l| println!("    {l}"));
                    programs.push(p);
                }
                Err(e) => println!("  Warning: handler program {e}"),
            }
        }
        if let Some(w) = &addon.widescreen {
            let c = &ctx_players[i];
            let (width, height) = (c["Width"].as_f64().unwrap_or(0.0), c["Height"].as_f64().unwrap_or(0.0));
            if let Some(line) = w.apply(&orig, &inst, &c["Options"], width, height)? {
                println!("  {line}");
            }
        }
        if !reg.is_empty() {
            println!("  handler registry settings: {} value(s)", reg.len());
        }
        let mut reg = reg;
        if screen == Screen::WineDesktop {
            // Black Wine desktop: any area the game leaves uncovered matches the black backdrop.
            reg.push(RegEdit {
                base: "HKEY_CURRENT_USER".into(),
                key: "Control Panel\\Colors".into(),
                name: "Background".into(),
                value: "0 0 0".into(),
                kind: "String".into(),
            });
        }
        if screen == Screen::Xephyr {
            // Xephyr's RandR reports modes Wine turns into a 0 Hz monitor; Windrose (Unreal) then
            // crashed with a division by zero. Without RandR Wine reports one plain 60 Hz monitor.
            reg.push(RegEdit {
                base: "HKEY_CURRENT_USER".into(),
                key: "Software\\Wine\\X11 Driver".into(),
                name: "UseXRandR".into(),
                value: "N".into(),
                kind: "String".into(),
            });
        }
        // Unity settings of the game's Linux add-on. The game may have saved its own value since:
        // then the prefix's registry no longer has ours, and everything is imported again.
        let mut again = false;
        for (k, v) in &o.set {
            let keys: Vec<&str> = reg.iter().map(|e| e.key.as_str()).collect();
            let Some((hits, name, data)) = addon.options.iter().find(|a| a.key == *k).and_then(|a| a.unity_float(v, &keys)) else { continue };
            let now = std::fs::read(pdir.join("pfx/pfx/user.reg")).unwrap_or_default();
            again |= String::from_utf8_lossy(&now).matches(&format!("\"{name}\"={data}\n")).count() < hits.len();
            let add: Vec<RegEdit> = hits
                .iter()
                .map(|h| RegEdit { base: "HKEY_CURRENT_USER".into(), key: h.to_string(), name: name.clone(), value: data.clone(), kind: "Raw".into() })
                .collect();
            reg.extend(add);
        }
        if !reg.is_empty() {
            // Imported with Wine's regedit, only when it changed since the last launch.
            let text = reg_file(&reg);
            let f = pdir.join("settings.reg");
            if (again || std::fs::read_to_string(&f).ok().as_deref() != Some(&text)) && !o.dry_run {
                std::fs::write(&f, &text).map_err(|e| e.to_string())?;
                let winpath = format!("Z:{}", f.to_string_lossy().replace('/', "\\"));
                let log = std::fs::File::create(pdir.join("setup-log.txt")).map_err(|e| e.to_string())?;
                print!("  importing registry settings into the Proton prefix... ");
                std::io::Write::flush(&mut std::io::stdout()).ok();
                let st = command(proton.join("proton"))
                    .args(["run", "regedit", "/S", &winpath])
                    .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", &root)
                    .env("STEAM_COMPAT_DATA_PATH", pdir.join("pfx"))
                    .env("SteamAppId", &appid)
                    .stdout(log.try_clone().unwrap())
                    .stderr(log)
                    .status()
                    .map_err(|e| e.to_string())?;
                if st.success() {
                    println!("done");
                } else {
                    std::fs::remove_file(&f).ok();
                    println!("failed (see {})", pdir.join("setup-log.txt").display());
                }
            }
        }
        let launcher = find_launcher(&h.engine.eval_json("__gameJSON()")?, &inst, &orig, h.files_folder())?;
        if let Some(l) = &launcher {
            println!("  starts through {}", l.strip_prefix(&inst).unwrap_or(l).display());
        }
        let mut extra = vec![];
        for (k, v) in o.set.iter().filter(|_| !o.dry_run) {
            if let Some(opt) = addon.options.iter().find(|a| a.key == *k) {
                let (more, log) = opt.apply(&pdir.join("pfx/pfx/drive_c"), v)?;
                println!("  {log}");
                extra.extend(split_args(&more));
            }
        }
        let mut args = split_args(g["StartArguments"].as_str().unwrap_or(""));
        let ctx_args = out["StartArguments"].as_str().unwrap_or("");
        if !ctx_args.is_empty() {
            args = split_args(ctx_args);
        }
        args.extend(extra);
        args.extend(split_args(&o.args));
        plans.push(PlayerPlan { n, dir: pdir, rect: rects[i].0, keyboard: Room::new(o.keyboard_place, i, &rects, &monitors), pad: chosen[i].clone(), launcher: launcher.is_some(), exe: launcher.unwrap_or(exe), args, dll_overrides: overrides, programs });
    }

    // What the handler asked for, and what big-picture-coop did with it.
    let rec = h.engine.eval_json("__record()")?;
    let keys = |v: &Value| -> Vec<String> {
        let mut k: Vec<String> = v.as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        k.sort();
        k
    };
    let mut notes: Vec<String> = rec["notes"].as_array().map(|a| a.iter().filter_map(|n| n.as_str().map(String::from)).collect()).unwrap_or_default();
    if use_goldberg && !o.online {
        notes.push("Goldberg in use: the game gets no internet names (offline mode); LAN between players works".into());
    }
    println!();
    features::print_summary(g, &h.set_keys, &keys(&rec["contextUsed"]), &keys(&rec["contextUnknown"]), &keys(&rec["systemUsed"]), &notes);
    println!();

    run(o, &plans, &root, &proton, &appid, use_goldberg && !o.online, screen, tools.as_deref(), g)
}

/// A nested X server for one player: an ordinary window on the desktop (placed by coop-wm.py,
/// which finds it through COOP_PLAYER) that is a whole screen of the player's size for the game.
fn start_xephyr(p: &PlayerPlan) -> Result<(Child, String), String> {
    use std::os::unix::process::CommandExt;
    // A display is free when no live X server holds its lock file (Xephyr removes stale ones).
    let in_use = |n: u32| {
        std::fs::read_to_string(format!("/tmp/.X{n}-lock"))
            .ok()
            .and_then(|t| t.trim().parse::<u32>().ok())
            .map(|pid| Path::new(&format!("/proc/{pid}")).exists())
            .unwrap_or(false)
    };
    let n = (20..100).find(|&n| !in_use(n)).ok_or("no free X display number")?;
    let log = std::fs::File::create(p.dir.join("xephyr-log.txt")).map_err(|e| e.to_string())?;
    let child = command("Xephyr")
        .arg(format!(":{n}"))
        .args(["-screen", &format!("{}x{}", p.rect.2, p.rect.3 + SCREEN_SPARE)])
        .args(["-title", &format!("big-picture-coop player {}", p.n), "-glamor", "-nolisten", "tcp", "-no-host-grab"])
        // A real-looking monitor: some games divide by its refresh rate or size (Windrose did).
        .args(["-dpi", "96", "-fakescreenfps", "60"])
        .env("COOP_PLAYER", p.n.to_string())
        // NVIDIA "render offload" settings (set when Steam was started with "Launch using Discrete
        // Graphics Card") make Xephyr draw nothing: its windows showed an old picture of the desktop.
        // Xephyr draws on the desktop's own graphics card; the games keep these settings.
        .env_remove("__NV_PRIME_RENDER_OFFLOAD")
        .env_remove("__NV_PRIME_RENDER_OFFLOAD_PROVIDER")
        .env_remove("__GLX_VENDOR_LIBRARY_NAME")
        .env_remove("__VK_LAYER_NV_optimus")
        .env_remove("DRI_PRIME")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .map_err(|e| format!("could not start Xephyr: {e}"))?;
    let sock = PathBuf::from(format!("/tmp/.X11-unix/X{n}"));
    let until = Instant::now() + Duration::from_secs(10);
    while !sock.exists() {
        if Instant::now() > until {
            return Err(format!("Xephyr did not start (see {})", p.dir.join("xephyr-log.txt").display()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok((child, format!(":{n}")))
}

/// Stop every Wine process of the players' prefixes (also leftovers of an earlier run).
fn stop_wine(proton: &Path, plans: &[PlayerPlan]) {
    for p in plans {
        programs::stop_leftovers(&proton.join("files/bin/wineserver"), &p.dir.join("programs/pfx"));
        let _ = command(proton.join("files/bin/wineserver"))
            .arg("-k")
            .env("WINEPREFIX", p.dir.join("pfx/pfx"))
            .stderr(Stdio::null())
            .status();
    }
}

/// bwrap arguments: the whole system visible, but /dev is a new one with only `nodes`. `offline`: an empty
/// resolv.conf, so there is no DNS.
fn sandbox(nodes: &[String], offline: Option<&Path>) -> Vec<String> {
    let mut b: Vec<String> = ["--dev-bind", "/", "/", "--dev", "/dev"].iter().map(|s| s.to_string()).collect();
    for n in nodes {
        b.extend(["--dev-bind-try".into(), format!("/dev/{n}"), format!("/dev/{n}")]);
    }
    if let Some(resolv) = offline {
        b.extend(["--ro-bind".into(), resolv.to_string_lossy().into_owned(), "/etc/resolv.conf".into()]);
        // SteamOS also resolves through systemd-resolved's socket.
        if Path::new("/run/systemd/resolve/io.systemd.Resolve").exists() {
            b.extend(["--ro-bind".into(), "/dev/null".into(), "/run/systemd/resolve/io.systemd.Resolve".into()]);
        }
    }
    b
}

/// What games get in their own /dev besides the basics: graphics, sound, shared memory.
fn sandbox_devices() -> Vec<String> {
    let keep = ["dri", "snd", "shm", "mqueue", "kfd", "ntsync", "fuse", "dma_heap", "udmabuf"];
    let mut v: Vec<String> = std::fs::read_dir("/dev")
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| keep.contains(&n.as_str()) || n.starts_with("nvidia"))
        .collect();
    v.sort();
    v
}

fn run(o: &Opts, plans: &[PlayerPlan], root: &Path, proton: &Path, appid: &str, offline: bool, screen: Screen,
       tools: Option<&Path>, g: &Value) -> Result<(), String> {
    let data = data_dir();
    let resolv = data.join("offline-resolv.conf");
    if offline {
        std::fs::write(&resolv, "# big-picture-coop: no DNS for offline play\n").map_err(|e| e.to_string())?;
    }
    if !o.dry_run {
        stop_wine(proton, plans);
    }
    let players_file = data.join("players.txt");
    std::fs::write(&players_file, "").map_err(|e| e.to_string())?;

    unsafe {
        signal(SIGINT, on_signal);
        signal(SIGTERM, on_signal);
        signal(SIGHUP, on_signal);
    }
    // What each player's game sees: a virtual controller that stays when the real one drops out.
    let own_screens = vpad::Screens::default();
    let virt = if o.dry_run { vec![None; plans.len()] } else { {
        let keyboard = vpad::Keyboard { buttons: o.keyboard, players_file: players_file.clone(), open: Default::default(),
                                        screens: own_screens.clone() };
        vpad::start(&plans.iter().map(|p| (p.n, p.pad.clone())).collect::<Vec<_>>(), keyboard)
    } };
    let shown: Vec<Option<&Pad>> = plans.iter().zip(&virt).map(|(p, v)| v.as_ref().or(p.pad.as_ref())).collect();
    let mut wm: Option<Child> = None;
    if !o.dry_run && std::env::var("DISPLAY").is_ok() {
        if let Some(t) = tools {
            let mut c = command("python3");
            c.arg("-I").arg(t.join("coop-wm.py")).arg("--script-pid").arg(std::process::id().to_string());
            c.arg("--players-file").arg(&players_file);
            for (p, pad) in plans.iter().zip(&shown) {
                if let Some(pad) = pad {
                    c.arg("--pad").arg(format!("{}:/dev/input/{}", p.n, pad.event));
                }
            }
            if shown.iter().all(|s| s.is_some()) {
                c.arg("--keyboard-follows-pads"); // nobody plays on the keyboard itself
            }
            wm = c.spawn().ok();
        }
    }
    if wm.is_none() && !o.dry_run {
        println!("coop-wm.py not found or no X11: no Ctrl+Q hotkey or automatic window placement.");
    }

    if o.inner {
        std::fs::write(data.join("inner.pid"), std::process::id().to_string()).ok();
    }
    let pause = g["PauseBetweenStarts"].as_u64().unwrap_or(10).max(1);
    let pause_ctx = g["PauseBetweenContextAndLaunch"].as_u64().unwrap_or(0);
    let mut kids: Vec<(usize, Child)> = vec![];
    let mut servers: Vec<Child> = vec![];
    let mut helpers = programs::Running::new(proton);
    let devices = sandbox_devices();
    for (p, pad) in plans.iter().zip(&shown) {
        // Of the controllers the sandbox has this player's only, also when others are connected later.
        let mut nodes = devices.clone();
        if let Some(pad) = pad {
            nodes.extend([format!("input/{}", pad.event), format!("input/{}", pad.js)]);
            // A physical controller's hidraw too (rumble, gyro), except Valve's own: with Steam
            // closed, a game that opens the Steam Deck's hidraw (Proton's SDL) switches off the
            // Deck's built-in mouse and keyboard ("lizard mode"), and a game that is stopped never
            // switches it back: the Deck's controls stay dead until Steam starts.
            if !pad.steam_virtual && !pads::is_valve(&pad.event) {
                nodes.extend(pads::hidraw_for(&pad.event));
            }
        }
        let mut b = sandbox(&nodes, offline.then_some(resolv.as_path()));
        b.extend(["--chdir".into(), p.exe.parent().unwrap().to_string_lossy().into_owned()]);

        let mut game: Vec<String> = vec![];
        if p.launcher {
            // A launcher may close as soon as the game runs: then wait for the rest of the prefix, or this
            // player would count as finished (and their gamescope would close with the game in it).
            game.extend(["sh", "-c", "\"$@\"; WINEPREFIX=\"$STEAM_COMPAT_DATA_PATH/pfx\" exec \"$0\" -w"].map(String::from));
            game.push(proton.join("files/bin/wineserver").to_string_lossy().into_owned());
        }
        game.extend([proton.join("proton").to_string_lossy().into_owned(), "waitforexitandrun".into()]);
        if screen == Screen::WineDesktop {
            // Wine's explorer.exe opens a desktop window of the tile's size and runs the game in it.
            game.push("explorer.exe".into());
            game.push(format!("/desktop=bpcoop-p{},{}x{}", p.n, p.rect.2, p.rect.3 + SCREEN_SPARE));
            game.push(format!("Z:{}", p.exe.to_string_lossy().replace('/', "\\")));
        } else {
            game.push(p.exe.to_string_lossy().into_owned());
        }
        game.extend(p.args.iter().cloned());

        // The on-screen keyboard types on the player's gamescope: its first program writes down
        // which X screen that is.
        let display_file = p.dir.join("x-display.txt");
        let (prog, mut argv): (String, Vec<String>) = if screen == Screen::Gamescope {
            let (w, h) = (p.rect.2.to_string(), p.rect.3.to_string());
            let mut a: Vec<String> = ["--backend", "sdl", "-W", &w, "-H", &h, "-w", &w, "-h", &h, "--", "sh", "-c",
                                      "echo \"$DISPLAY\" > \"$0\"; exec \"$@\"", &display_file.to_string_lossy(), "bwrap"]
                .iter().map(|s| s.to_string()).collect();
            a.extend(b);
            ("gamescope".into(), a)
        } else {
            ("bwrap".into(), b)
        };
        argv.extend(game);

        let mut c = command(&prog);
        c.args(&argv)
            .env("COOP_PLAYER", p.n.to_string())
            .env("STEAM_COMPAT_CLIENT_INSTALL_PATH", root)
            .env("STEAM_COMPAT_DATA_PATH", p.dir.join("pfx"))
            .env("SteamAppId", appid)
            .env("SteamGameId", appid);
        if screen == Screen::Gamescope {
            c.env("SDL_VIDEODRIVER", "x11");
        }
        if offline && !o.inner {
            // Proton tells Steam which game this is. Steam then sees a second game next to the menu, and
            // while streaming (Remote Play) waits for that game's window: a black picture. With Goldberg
            // the game does not need Steam, so Proton gets an address where no Steam answers, as when
            // Steam is closed. Not on SteamOS (inner), where this has not been tried.
            c.env("Steam3Master", "127.0.0.1:1024");
        }
        if !p.dll_overrides.is_empty() {
            let mut v: Vec<String> = p.dll_overrides.iter().map(|d| format!("{d}=n,b")).collect();
            if let Ok(old) = std::env::var("WINEDLLOVERRIDES") {
                v.push(old);
            }
            c.env("WINEDLLOVERRIDES", v.join(";"));
        }
        // Games that look for a Steam Deck then want its own screen: Valheim made its picture
        // 960x960 on a 960x1080 half of a TV.
        c.env_remove("SteamDeck");
        if pad.map(|d| !d.steam_virtual).unwrap_or(false) {
            // A real controller: Steam's list of controllers for games to ignore (it expects
            // them to use its virtual pads) would hide it.
            c.env_remove("SDL_GAMECONTROLLER_IGNORE_DEVICES");
        }
        if pad.map(|d| d.steam_virtual).unwrap_or(false) {
            c.env("SDL_GAMECONTROLLER_ALLOW_STEAM_VIRTUAL_GAMEPAD", "1");
            // With this variable set, Proton reports a Steam virtual pad as the controller behind
            // it; the Deck's own controls then show up as a Deck, which games ignore. Without it
            // every virtual pad is a plain Xbox 360 controller.
            c.env_remove("SteamVirtualGamepadInfo");
        }
        println!("Player {}: {}", p.n, p.pad.as_ref().map(|d| format!("{} {}", d.event, d.name)).unwrap_or("no controller".into()));
        println!("  log: {}", p.dir.join("log.txt").display());
        if o.dry_run || o.verbose {
            println!("  {} {}", prog, argv.iter().map(|a| if a.contains(' ') { format!("'{a}'") } else { a.clone() }).collect::<Vec<_>>().join(" "));
        }
        if o.dry_run {
            p.programs.iter().for_each(|r| println!("  first: {} (its own Proton prefix)", r.exe.display()));
            continue;
        }
        let starter = programs::Starter { proton, steam_root: root, sandbox: sandbox(&devices, offline.then_some(resolv.as_path())) };
        starter.start(&p.programs, &mut helpers);
        if STOP.load(Ordering::SeqCst) {
            break;
        }
        if pause_ctx > 0 {
            std::thread::sleep(Duration::from_secs(pause_ctx));
        }
        use std::os::unix::process::CommandExt;
        let mut own_display = String::new();
        if screen == Screen::Xephyr {
            let (server, display) = start_xephyr(p)?;
            own_display = display.clone();
            own_screens.lock().unwrap().insert(p.n, (display.clone(), p.keyboard));
            servers.push(server);
            c.env("DISPLAY", &display);
            c.env_remove("WAYLAND_DISPLAY");
            println!("  own X screen {display} ({}x{})", p.rect.2, p.rect.3 + SCREEN_SPARE);
        } else if screen == Screen::Gamescope {
            std::fs::remove_file(&display_file).ok(); // of the last time
            let (screens, n, room) = (own_screens.clone(), p.n, p.keyboard);
            std::thread::spawn(move || {
                while !STOP.load(Ordering::SeqCst) {
                    if let Some(d) = std::fs::read_to_string(&display_file).ok().filter(|t| t.ends_with('\n')) {
                        println!("Player {n}: own X screen {} (gamescope)", d.trim());
                        screens.lock().unwrap().insert(n, (d.trim().to_string(), room));
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        } else if let Ok(d) = std::env::var("DISPLAY") {
            own_screens.lock().unwrap().insert(p.n, (d, p.keyboard));
        }
        let log = std::fs::File::create(p.dir.join("log.txt")).map_err(|e| e.to_string())?;
        // When memory runs out, Linux stops the program with the highest score. Raise the
        // game's (its children inherit it) so a player's game goes first, not the desktop
        // or Steam: losing the desktop ends every player's game at once.
        // SAFETY: only a write to /proc after fork; no allocation (the short path uses a stack buffer).
        unsafe {
            c.pre_exec(|| {
                let _ = std::fs::write("/proc/self/oom_score_adj", b"700");
                Ok(())
            });
        }
        let child = c
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(log.try_clone().unwrap())
            .stderr(log)
            .spawn()
            .map_err(|e| format!("could not start {prog}: {e}"))?;
        kids.push((p.n, child));
        let (x, y, w, h) = p.rect;
        let line = if screen == Screen::Xephyr {
            format!("{} {x} {y} {w} {h} 0 0 0 {SCREEN_SPARE} {own_display}\n", p.n)
        } else if screen == Screen::WineDesktop {
            format!("{} {x} {y} {w} {h} 0 0 0 {SCREEN_SPARE}\n", p.n)
        } else {
            format!("{} {x} {y} {w} {h}\n", p.n)
        };
        let mut f = std::fs::OpenOptions::new().append(true).open(&players_file).map_err(|e| e.to_string())?;
        std::io::Write::write_all(&mut f, line.as_bytes()).ok();
        if p.n < plans.len() {
            println!("  waiting {pause}s before the next player (handler's PauseBetweenStarts)...");
            let until = Instant::now() + Duration::from_secs(pause);
            while Instant::now() < until && !STOP.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(200));
            }
            if STOP.load(Ordering::SeqCst) {
                break;
            }
        }
    }
    if o.dry_run {
        return Ok(());
    }
    println!();
    println!("All players started. Press Ctrl+Q (anywhere), hold Select+Start, or Ctrl+C here to close every player.");
    while !STOP.load(Ordering::SeqCst) {
        let mut running = 0;
        for (_, k) in kids.iter_mut() {
            if let Ok(None) = k.try_wait() {
                running += 1;
            }
        }
        if running == 0 {
            break;
        }
        helpers.check();
        std::thread::sleep(Duration::from_millis(300));
    }
    println!();
    println!("Stopping all players...");
    drop(helpers);
    // Wine first: its helper processes (winedevice.exe, ...) are not all in the players' groups.
    stop_wine(proton, plans);
    for (_, k) in &kids {
        unsafe { kill(-(k.id() as i32), SIGTERM) };
    }
    if let Some(mut w) = wm {
        // SIGTERM first: coop-wm then turns the desktop's key repeat back on.
        unsafe { kill(w.id() as i32, SIGTERM) };
        let until = Instant::now() + Duration::from_secs(2);
        while matches!(w.try_wait(), Ok(None)) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
        }
        let _ = w.kill();
        let _ = w.wait();
    }
    for s in &servers {
        unsafe { kill(s.id() as i32, SIGTERM) }; // lets Xephyr remove its socket and lock file
    }
    std::thread::sleep(Duration::from_secs(2));
    for (_, k) in kids.iter_mut() {
        unsafe { kill(-(k.id() as i32), SIGKILL) };
        let _ = k.wait();
    }
    for mut s in servers {
        if let Ok(None) = s.try_wait() {
            let _ = s.kill();
        }
        let _ = s.wait();
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn app_id_of_a_non_steam_entry() {
        assert_eq!(shortcut_app_id("12952465082264059904"), Some(3015730782));
        assert_eq!(shortcut_app_id("322330"), None);
        assert_eq!(shortcut_app_id(""), None);
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("bpcoop-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn linux_build_found() {
        let g = tmp("linux-build");
        std::fs::create_dir_all(g.join("bin64")).unwrap();
        std::fs::write(g.join("bin64/game.exe"), b"MZ\x90\x00").unwrap();
        // Windows version with a few Linux libraries: not the Linux version.
        std::fs::write(g.join("bin64/libSDL2-2.0.so.0"), b"\x7fELF....").unwrap();
        std::fs::write(g.join("run.sh"), b"#!/bin/sh\n").unwrap();
        assert_eq!(linux_build(&g, "bin64/game.exe"), None);
        // A Linux program next to it, or one folder down: the Linux version.
        std::fs::create_dir_all(g.join("bin/linux")).unwrap();
        std::fs::write(g.join("bin/game_linux"), b"\x7fELF....").unwrap();
        assert_eq!(linux_build(&g, "bin64/game.exe"), Some(g.join("bin/game_linux")));
        std::fs::remove_file(g.join("bin/game_linux")).unwrap();
        std::fs::write(g.join("Game.x86_64"), b"\x7fELF....").unwrap();
        assert_eq!(linux_build(&g, "game.exe"), Some(g.join("Game.x86_64")));
        std::fs::remove_dir_all(&g).unwrap();
    }

    #[test]
    fn program_found_in_any_folder() {
        let g = tmp("program");
        let put = |p: &str| {
            std::fs::create_dir_all(g.join(p).parent().unwrap()).unwrap();
            std::fs::write(g.join(p), b"MZ").unwrap();
        };
        let at = |rel: &str| find_program(&g, rel).map(|(r, e)| (r.strip_prefix(&g).unwrap().to_string_lossy().into_owned(), e));
        let is = |r: &str, e: &str| Some((r.to_string(), e.to_string()));
        assert_eq!(at("game.exe"), None);
        put("Engine/Deep/Win32/Game.exe");
        put("Engine/Deep/Win64/Game.exe");
        assert_eq!(at("game.exe"), is("Engine/Deep/Win64", "Game.exe"));
        // With the handler's BinariesFolder the game folder is the one above it.
        assert_eq!(at("deep/win32/game.exe"), is("Engine", "Deep/Win32/Game.exe"));
        assert_eq!(at("bin/game.exe"), None);
        put("Bin/game.exe");
        assert_eq!(at("game.exe"), is("Bin", "game.exe")); // nearest
        assert_eq!(at("Bin/game.exe"), is("", "Bin/game.exe"));
        put("game.exe");
        assert_eq!(at("game.exe"), is("", "game.exe"));
        std::fs::remove_dir_all(&g).unwrap();
    }

    #[test]
    fn launcher_of_the_handler() {
        let g = tmp("launcher");
        let find = |game: Value| find_launcher(&game, &g, Path::new("/game"), Path::new("/files"));
        assert_eq!(find(json!({"ExecutableName": "game.exe"})), Ok(None));
        assert_eq!(find(json!({"LauncherExe": "", "ExecutableToLaunch": null})), Ok(None));
        let e = find(json!({"LauncherExe": "mod_launcher.exe"})).unwrap_err();
        assert!(e.starts_with("mod_launcher.exe is missing.") && e.contains("/game"), "{e}");
        let e = find(json!({"LauncherExe": "mod_launcher.exe", "FileSymlinkExclusions": ["Mod_Launcher.exe"]})).unwrap_err();
        assert!(e.contains("/files") && !e.contains("/game"), "{e}");
        std::fs::create_dir_all(g.join("Sub")).unwrap();
        std::fs::write(g.join("Sub/Mod_Launcher.exe"), b"MZ").unwrap();
        std::fs::write(g.join("other.exe"), b"MZ").unwrap();
        assert_eq!(find(json!({"LauncherExe": "mod_launcher.exe"})), Ok(Some(g.join("Sub/Mod_Launcher.exe"))));
        assert_eq!(find(json!({"LauncherExe": "sub\\mod_launcher.exe"})), Ok(Some(g.join("Sub/Mod_Launcher.exe"))));
        assert_eq!(find(json!({"LauncherExe": "mod_launcher.exe", "ExecutableToLaunch": "other.exe"})), Ok(Some(g.join("other.exe"))));
        assert_eq!(find(json!({"LauncherExe": "C:\\Tools\\x.exe"})), Ok(None));
        assert_eq!(find(json!({"LauncherExe": "Pick a file|NucleusDefined"})), Ok(None));
        std::fs::remove_dir_all(&g).unwrap();
    }

    #[test]
    fn forced_compat_tool_read() {
        let r = tmp("steam-root");
        std::fs::create_dir_all(r.join("config")).unwrap();
        std::fs::write(
            r.join("config/config.vdf"),
            "\"InstallConfigStore\"\n{\n\t\"Software\"\n\t{\n\t\t\"CompatToolMapping\"\n\t\t{\n\t\t\t\"0\"\n\t\t\t{\n\t\t\t\t\"name\"\t\t\"proton_experimental\"\n\t\t\t}\n\t\t\t\"322330\"\n\t\t\t{\n\t\t\t\t\"name\"\t\t\"proton_10\"\n\t\t\t\t\"config\"\t\t\"\"\n\t\t\t}\n\t\t\t\"892970\"\n\t\t\t{\n\t\t\t\t\"name\"\t\t\"\"\n\t\t\t}\n\t\t}\n\t\t\"Other\"\n\t\t{\n\t\t\t\"427520\"\n\t\t\t{\n\t\t\t\t\"name\"\t\t\"x\"\n\t\t\t}\n\t\t}\n\t}\n}\n",
        )
        .unwrap();
        assert_eq!(steam::forced_compat_tool(&r, "322330").as_deref(), Some("proton_10"));
        assert_eq!(steam::forced_compat_tool(&r, "892970"), None); // ticked off again
        assert_eq!(steam::forced_compat_tool(&r, "427520"), None); // outside CompatToolMapping
        assert_eq!(steam::forced_compat_tool(&r, "105600"), None);
        std::fs::remove_dir_all(&r).unwrap();
    }
}
