// SPDX-License-Identifier: GPL-3.0-or-later
//! A player's own copy of the game, built the way Nucleus does it: symlinks into the real
//! install, following the handler's exclusion and copy rules. The real install is only read.

use serde_json::Value;
use std::path::{Path, PathBuf};

pub struct Rules {
    symlink_folders: bool,
    symlink_exe: bool,
    exe_rel: String,
    dir_exclusions: Vec<String>,
    dir_symlink_exclusions: Vec<String>,
    dir_copy: Vec<String>,
    file_exclusions: Vec<String>,
    file_copy: Vec<String>,
}

fn list(game: &Value, key: &str) -> Vec<String> {
    game[key]
        .as_array()
        .map(|a| a.iter().filter_map(|v| v.as_str()).map(|s| s.replace('\\', "/").trim_matches('/').to_lowercase()).collect())
        .unwrap_or_default()
}

impl Rules {
    pub fn from_game(game: &Value) -> Self {
        let bin = game["BinariesFolder"].as_str().unwrap_or("").replace('\\', "/");
        let exe = game["ExecutableName"].as_str().unwrap_or("");
        let exe_rel = if bin.is_empty() { exe.to_string() } else { format!("{}/{exe}", bin.trim_matches('/')) };
        let symlink_exe = game["SymlinkExe"].as_bool().unwrap_or(false);
        let mut file_copy = list(game, "FileSymlinkCopyInstead");
        if !symlink_exe {
            // Like the game's own program: a launcher looks for its files in the folder it is in.
            for k in ["ExecutableToLaunch", "LauncherExe"] {
                let l = game[k].as_str().unwrap_or("").replace('\\', "/").trim_matches('/').to_lowercase();
                if !l.is_empty() {
                    file_copy.push(l);
                }
            }
        }
        Rules {
            symlink_folders: game["SymlinkFolders"].as_bool().unwrap_or(false),
            symlink_exe,
            exe_rel: exe_rel.to_lowercase(),
            dir_exclusions: list(game, "DirExclusions"),
            dir_symlink_exclusions: list(game, "DirSymlinkExclusions"),
            dir_copy: list(game, "DirSymlinkCopyInstead"),
            file_exclusions: list(game, "FileSymlinkExclusions"),
            file_copy,
        }
    }
}

/// An entry matches a rule by name, or by its path relative to the game when the rule has a '/'.
fn matches(rules: &[String], rel: &str) -> bool {
    let rel = rel.to_lowercase();
    let name = rel.rsplit('/').next().unwrap_or(&rel);
    rules.iter().any(|r| if r.contains('/') { rel == *r || rel.ends_with(&format!("/{r}")) } else { name == r })
}

fn is_steam_api(name: &str) -> bool {
    let n = name.to_lowercase();
    n == "steam_api.dll" || n == "steam_api64.dll"
}

/// Everything below `dir` (relative paths) that needs per-file treatment, so that `dir` itself
/// cannot be one folder symlink.
fn has_special(src: &Path, rel: &str, r: &Rules) -> bool {
    if r.exe_rel.starts_with(&format!("{}/", rel.to_lowercase())) {
        return true;
    }
    let Ok(rd) = std::fs::read_dir(src) else { return false };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let erel = format!("{rel}/{name}");
        let is_dir = e.path().is_dir();
        if is_dir {
            if matches(&r.dir_exclusions, &erel) || matches(&r.dir_copy, &erel) || matches(&r.dir_symlink_exclusions, &erel) {
                return true;
            }
            if has_special(&e.path(), &erel, r) {
                return true;
            }
        } else if matches(&r.file_exclusions, &erel) || matches(&r.file_copy, &erel) || is_steam_api(&name) {
            return true;
        }
    }
    false
}

pub struct Built {
    pub links: usize,
    pub copies: usize,
    /// Relative paths of the steam_api dlls of the original game (left out, for Goldberg).
    pub steam_apis: Vec<String>,
}

fn copy_tree(src: &Path, dst: &Path, b: &mut Built) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let d = dst.join(e.file_name());
        if e.path().is_dir() {
            copy_tree(&e.path(), &d, b)?;
        } else {
            std::fs::copy(e.path(), d)?;
            b.copies += 1;
        }
    }
    Ok(())
}

fn build_dir(src: &Path, dst: &Path, rel: &str, r: &Rules, use_goldberg: bool, b: &mut Built) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for e in std::fs::read_dir(src)?.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let erel = if rel.is_empty() { name.clone() } else { format!("{rel}/{name}") };
        let (s, d) = (e.path(), dst.join(&name));
        if s.is_dir() {
            if matches(&r.dir_exclusions, &erel) {
                continue;
            }
            if matches(&r.dir_copy, &erel) {
                copy_tree(&s, &d, b)?;
            } else if r.symlink_folders && !matches(&r.dir_symlink_exclusions, &erel) && !has_special(&s, &erel, r) {
                std::os::unix::fs::symlink(&s, &d)?;
                b.links += 1;
            } else {
                build_dir(&s, &d, &erel, r, use_goldberg, b)?;
            }
        } else {
            if use_goldberg && is_steam_api(&name) {
                b.steam_apis.push(erel.clone());
                continue;
            }
            if matches(&r.file_exclusions, &erel) {
                continue;
            }
            if matches(&r.file_copy, &erel) || (!r.symlink_exe && erel.to_lowercase() == r.exe_rel) {
                std::fs::copy(&s, &d)?;
                b.copies += 1;
            } else {
                std::os::unix::fs::symlink(&s, &d)?;
                b.links += 1;
            }
        }
    }
    Ok(())
}

/// Build (or rebuild) a player's game folder. `inst` must be inside big-picture-coop's data folder.
pub fn build(orig: &Path, inst: &Path, game: &Value, copy: &[String], use_goldberg: bool) -> Result<Built, String> {
    if inst.symlink_metadata().is_ok() {
        // Only links and copies live here; removing never follows a link into the real game.
        std::fs::remove_dir_all(inst).map_err(|e| format!("could not clear {}: {e}", inst.display()))?;
    }
    let mut r = Rules::from_game(game);
    r.file_copy.extend(copy.iter().map(|c| c.to_lowercase()));
    let mut b = Built { links: 0, copies: 0, steam_apis: vec![] };
    build_dir(orig, inst, "", &r, use_goldberg, &mut b).map_err(|e| format!("building {}: {e}", inst.display()))?;
    Ok(b)
}

pub struct Identity {
    pub name: String,
    pub steam_id: u64,
    pub appid: String,
    pub language: String,
}

/// Goldberg (gbe_fork): our dll in place of every steam_api64.dll (and 32-bit steam_api.dll) of
/// the game, with a Steam identity of its own for this player. Settings go next to each dll,
/// like Nucleus. The 32-bit dll is looked for next to the 64-bit one.
pub fn goldberg(inst: &Path, steam_apis: &[String], dll64: &Path, exe_dir: &Path, who: &Identity) -> Result<(), String> {
    let mut dirs: Vec<PathBuf> = vec![];
    for rel in steam_apis {
        let p = inst.join(rel);
        let dll = if rel.to_lowercase().ends_with("steam_api.dll") { dll64.with_file_name("steam_api.dll") } else { dll64.to_path_buf() };
        if !dll.is_file() {
            // A 64-bit game may carry a 32-bit dll it never loads; a game with only that one needs it.
            if steam_apis.iter().all(|r| r.to_lowercase().ends_with("steam_api.dll")) {
                return Err(format!("This is a 32-bit game: it needs the 32-bit Goldberg steam_api.dll (gbe_fork) in {}", dll.parent().unwrap().display()));
            }
            continue;
        }
        std::fs::copy(&dll, &p).map_err(|e| format!("Goldberg dll -> {}: {e}", p.display()))?;
        dirs.push(p.parent().unwrap().to_path_buf());
    }
    if !dirs.contains(&exe_dir.to_path_buf()) {
        dirs.push(exe_dir.to_path_buf());
    }
    for d in &dirs {
        std::fs::write(d.join("steam_appid.txt"), format!("{}\n", who.appid)).map_err(|e| e.to_string())?;
        let s = d.join("steam_settings");
        std::fs::create_dir_all(&s).map_err(|e| e.to_string())?;
        std::fs::write(
            s.join("configs.user.ini"),
            format!(
                "[user::general]\naccount_name={}\naccount_steamid={}\nlanguage={}\n",
                who.name, who.steam_id, who.language
            ),
        )
        .map_err(|e| e.to_string())?;
        // Older Goldberg builds read these instead.
        std::fs::write(s.join("account_name.txt"), &who.name).map_err(|e| e.to_string())?;
        std::fs::write(s.join("user_steam_id.txt"), who.steam_id.to_string()).map_err(|e| e.to_string())?;
        std::fs::write(s.join("language.txt"), &who.language).map_err(|e| e.to_string())?;
    }
    Ok(())
}
