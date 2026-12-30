// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding Steam, its libraries, installed games and Proton versions (reads files only).

use std::path::{Path, PathBuf};

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

pub fn find_root() -> Option<PathBuf> {
    let h = home();
    for c in [
        ".local/share/Steam",
        ".steam/debian-installation",
        ".steam/steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ] {
        let p = h.join(c);
        if p.join("steamapps/libraryfolders.vdf").is_file() || p.join("config/libraryfolders.vdf").is_file() {
            return std::fs::canonicalize(p).ok();
        }
    }
    None
}

/// Values of every `"key" "value"` line with this key in a VDF/ACF file.
fn vdf_values(text: &str, key: &str) -> Vec<String> {
    let want = format!("\"{key}\"");
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            let rest = l.strip_prefix(&want)?.trim();
            let v = rest.strip_prefix('"')?.strip_suffix('"')?;
            Some(v.replace("\\\\", "\\"))
        })
        .collect()
}

/// The compatibility tool the user forced for this game in Steam (Properties > Compatibility), if any.
/// Steam keeps this in `config/config.vdf` under `CompatToolMapping`; "0" is the default for all other
/// titles and is not a choice for this game.
pub fn forced_compat_tool(root: &Path, appid: &str) -> Option<String> {
    let t = std::fs::read_to_string(root.join("config/config.vdf")).ok()?;
    let start = t.find("\"CompatToolMapping\"")?;
    let body = &t[start..];
    let open = body.find('{')?;
    let mut depth = 0;
    let mut end = body.len();
    for (i, c) in body[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = open + i;
                    break;
                }
            }
            _ => {}
        }
    }
    let block = &body[open..end];
    let at = block.find(&format!("\"{appid}\""))?;
    let entry = &block[at..];
    let entry = &entry[..entry.find('}').unwrap_or(entry.len())];
    vdf_values(entry, "name").into_iter().next().filter(|n| !n.is_empty())
}

pub fn libraries(root: &Path) -> Vec<PathBuf> {
    let mut libs = vec![root.to_path_buf()];
    for f in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
        if let Ok(t) = std::fs::read_to_string(root.join(f)) {
            for p in vdf_values(&t, "path") {
                libs.push(PathBuf::from(p));
            }
        }
    }
    let mut out: Vec<PathBuf> = libs
        .into_iter()
        .filter(|p| p.join("steamapps").is_dir())
        .filter_map(|p| std::fs::canonicalize(p).ok())
        .collect();
    out.sort();
    out.dedup();
    out
}

pub fn app_dir(root: &Path, appid: &str) -> Option<PathBuf> {
    for lib in libraries(root) {
        let acf = lib.join(format!("steamapps/appmanifest_{appid}.acf"));
        if let Ok(t) = std::fs::read_to_string(&acf) {
            if let Some(dir) = vdf_values(&t, "installdir").first() {
                let d = lib.join("steamapps/common").join(dir);
                if d.is_dir() {
                    return Some(d);
                }
            }
        }
    }
    None
}

/// The Windows user folder of a game that was played through Proton from Steam.
pub fn user_folder(root: &Path, appid: &str) -> Option<PathBuf> {
    libraries(root)
        .into_iter()
        .map(|l| l.join("steamapps/compatdata").join(appid).join("pfx/drive_c/users/steamuser"))
        .find(|p| p.is_dir())
}

/// Installed Proton versions as (name, folder).
pub fn proton_versions(root: &Path) -> Vec<(String, PathBuf)> {
    let mut out = vec![];
    let mut dirs: Vec<PathBuf> = libraries(root).iter().map(|l| l.join("steamapps/common")).collect();
    dirs.push(root.join("compatibilitytools.d"));
    dirs.push(home().join(".steam/root/compatibilitytools.d"));
    for d in dirs {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                let name = e.file_name().to_string_lossy().into_owned();
                let in_common = d.ends_with("steamapps/common");
                if p.join("proton").is_file() && (!in_common || name.starts_with("Proton")) {
                    if let Ok(c) = std::fs::canonicalize(&p) {
                        if !out.iter().any(|(_, q)| *q == c) {
                            out.push((name, c));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Compare version-ish names: numbers by value.
fn version_key(s: &str) -> Vec<(u64, String)> {
    let mut out = vec![];
    let mut num = String::new();
    let mut txt = String::new();
    for ch in s.chars() {
        if ch.is_ascii_digit() {
            if !txt.is_empty() {
                out.push((0, std::mem::take(&mut txt)));
            }
            num.push(ch);
        } else {
            if !num.is_empty() {
                out.push((num.parse().unwrap_or(0), String::new()));
                num.clear();
            }
            txt.push(ch);
        }
    }
    if !num.is_empty() {
        out.push((num.parse().unwrap_or(0), String::new()));
    }
    if !txt.is_empty() {
        out.push((0, txt));
    }
    out
}

/// Prefer a numbered stable Proton, then Experimental, then anything.
pub fn default_proton(root: &Path) -> Option<PathBuf> {
    let mut v = proton_versions(root);
    v.sort_by(|a, b| version_key(&b.0).cmp(&version_key(&a.0)));
    let stable = v.iter().find(|(n, _)| {
        let l = n.to_lowercase();
        n.starts_with("Proton ") && n[7..].starts_with(|c: char| c.is_ascii_digit()) && !l.contains("beta") && !l.contains("hotfix")
    });
    stable
        .or_else(|| v.iter().find(|(n, _)| n.contains("Experimental")))
        .or_else(|| v.first())
        .map(|(_, p)| p.clone())
}
