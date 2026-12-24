// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding, installing and loading Nucleus Co-op handlers.
//!
//! A handler package from the Nucleus hub (.nc, a zip) holds handler.js and, for some games, a
//! folder of extra files (often Windows dlls) that the handler copies into the game.

use crate::engine::Engine;
use serde_json::Value;
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

pub fn data_dir() -> PathBuf {
    let base = std::env::var("XDG_DATA_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| crate::steam::home().join(".local/share"));
    base.join("big-picture-coop")
}

/// The project was called linux-coop first: move its folder's contents (settings, handlers,
/// approvals, the players' Proton prefixes and saves) to the new folder, once. Anything already
/// in the new folder stays; the old folder is removed when it is empty.
pub fn migrate_old_data() {
    let new = data_dir();
    let old = new.with_file_name("linux-coop");
    // Approvals name the handler's path: the same handlers, now in the new folder.
    let approved = new.join("approved-handlers.txt");
    if let Ok(t) = std::fs::read_to_string(&approved) {
        let (from, to) = (format!("{}/", old.join("handlers").display()), format!("{}/", new.join("handlers").display()));
        if t.contains(&from) {
            std::fs::write(&approved, t.replace(&from, &to)).ok();
        }
    }
    let Ok(entries) = std::fs::read_dir(&old) else { return };
    if std::fs::create_dir_all(&new).is_err() {
        return;
    }
    let mut moved = 0;
    for e in entries.flatten() {
        let to = new.join(e.file_name());
        if to.symlink_metadata().is_err() && std::fs::rename(e.path(), &to).is_ok() {
            moved += 1;
        }
    }
    // Handler folders remember their package in a file that had the old name.
    for h in std::fs::read_dir(new.join("handlers")).into_iter().flatten().flatten() {
        let (from, to) = (h.path().join(".linux-coop-source"), h.path().join(SOURCE));
        if from.is_file() && !to.exists() {
            std::fs::rename(from, to).ok();
        }
    }
    if std::fs::remove_dir(&old).is_ok() || moved > 0 {
        println!("Moved {moved} items from {} to {}", old.display(), new.display());
    }
    if moved > 0 {
        migrate_old_data(); // the approvals file has just arrived
    }
}

pub fn handlers_dir() -> PathBuf {
    data_dir().join("handlers")
}

/// Where users put handlers: the handlers folder next to the scripts, then the data folder's.
pub fn drop_dirs() -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = crate::launch::tools_dir().map(|t| t.join("handlers")).into_iter().collect();
    v.push(handlers_dir());
    v.retain(|d| d.is_dir());
    v
}

/// Every handler that can be used, newest version per handler, sorted by game name. Packages
/// (.nc, .zip) in the handlers folders are unpacked on the way. Problems come back as text.
pub fn scan() -> (Vec<Handler>, Vec<String>) {
    let mut problems = vec![];
    for dir in drop_dirs() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
            if p.is_file() && (ext == "nc" || ext == "zip") {
                if let Err(e) = unpack_if_new(&p) {
                    problems.push(e);
                }
            }
        }
    }
    let mut out: Vec<Handler> = vec![];
    for dir in drop_dirs() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            let js = if p.is_dir() { p.join("handler.js") } else { p.clone() };
            if !js.is_file() || js.extension().map(|x| x != "js").unwrap_or(true) {
                continue;
            }
            // Unpacked from a package the user has since deleted: the game is gone too.
            if let Ok(src) = std::fs::read_to_string(p.join(SOURCE)) {
                if !Path::new(src.lines().next().unwrap_or("")).is_file() {
                    std::fs::remove_dir_all(&p).ok();
                    continue;
                }
            }
            match Handler::load(&js, false) {
                Ok(h) => match out.iter_mut().find(|o| o.same_handler(&h)) {
                    Some(o) if o.version() < h.version() => *o = h,
                    Some(_) => {}
                    None => out.push(h),
                },
                Err(e) => problems.push(e),
            }
        }
    }
    out.sort_by_key(|h| h.name().to_lowercase());
    (out, problems)
}

/// Marks a folder unpacked by scan(): the package's path, then its size and time.
const SOURCE: &str = ".bpcoop-source";

fn unpack_if_new(pkg: &Path) -> Result<(), String> {
    let m = std::fs::metadata(pkg).map_err(|e| e.to_string())?;
    let time = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
    let mark = format!("{}\n{} {time}\n", pkg.display(), m.len());
    if std::fs::read_to_string(package_dir(pkg).join(SOURCE)).ok().as_deref() == Some(&mark) {
        return Ok(());
    }
    let dir = install(pkg)?;
    std::fs::write(dir.join(SOURCE), mark).map_err(|e| e.to_string())
}

fn package_dir(pkg: &Path) -> PathBuf {
    // Hub file names look like handler-<id>-v<version>; a renamed download keeps its name.
    let stem = pkg.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    handlers_dir().join(stem.replace(|c: char| c == '/' || c == '\\', "_"))
}

/// A handler argument: a .js file, a folder with handler.js, or the name of an installed handler.
pub fn resolve(arg: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(arg);
    if p.is_file() {
        return Ok(p);
    }
    if p.join("handler.js").is_file() {
        return Ok(p.join("handler.js"));
    }
    let plain = |s: &str| s.to_lowercase().replace(|c: char| !c.is_alphanumeric(), "");
    let want = plain(arg);
    let (all, problems) = scan();
    for p in problems {
        println!("Handler skipped: {p}");
    }
    let mut hits: Vec<PathBuf> = all
        .iter()
        .filter(|h| plain(&h.name()).contains(&want) || plain(&h.js.parent().and_then(|d| d.file_name()).unwrap_or_default().to_string_lossy()).contains(&want))
        .map(|h| h.js.clone())
        .collect();
    match hits.len() {
        1 => Ok(hits.remove(0)),
        0 => Err(format!("no handler found for \"{arg}\" (put its .nc file from hub.splitscreen.me in the handlers folder)")),
        _ => Err(format!("\"{arg}\" matches several installed handlers: {hits:?}")),
    }
}

/// Unpack a hub package into the handlers folder. Returns the handler's folder.
pub fn install(pkg: &Path) -> Result<PathBuf, String> {
    let dest = package_dir(pkg);
    if dest.exists() {
        std::fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
    }
    std::fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
    // Python's zipfile, not unzip: it never creates symlinks from the package and drops ".." and
    // absolute paths, so a package cannot write outside its folder.
    let ok = Command::new("python3")
        .args(["-I", "-m", "zipfile", "-e"])
        .arg(pkg)
        .arg(&dest)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok || !dest.join("handler.js").is_file() {
        std::fs::remove_dir_all(&dest).ok();
        return Err(format!("{} is not a Nucleus handler package (no handler.js inside)", pkg.display()));
    }
    Ok(dest)
}

pub struct Handler {
    pub js: PathBuf,
    pub engine: Engine,
    pub game: Value,
    pub hub: Value,
    pub set_keys: Vec<String>,
    pub script_folder: PathBuf,
}

impl Handler {
    pub fn load(js: &Path, verbose: bool) -> Result<Self, String> {
        let src = std::fs::read_to_string(js).map_err(|e| format!("{}: {e}", js.display()))?;
        let engine = Engine::new(verbose)?;
        engine.eval(&src, &js.display().to_string())?;
        let game = engine.eval_json("__gameJSON()")?;
        let hub = engine.eval_json("JSON.stringify(Hub)")?;
        let rec = engine.eval_json("__record()")?;
        let mut set_keys: Vec<String> = rec["gameSet"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
        set_keys.sort();
        // The handler's extra files: a folder next to handler.js named after the game's GUID
        // or the .js file (Nucleus' ScriptFolder), or the package's only folder.
        let dir = js.parent().unwrap_or(Path::new(".")).to_path_buf();
        let guid = game["GUID"].as_str().unwrap_or("").to_string();
        let stem = js.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut script_folder = dir.join(if guid.is_empty() { &stem } else { &guid });
        if !script_folder.is_dir() && dir.join(&stem).is_dir() {
            script_folder = dir.join(&stem);
        }
        if !script_folder.is_dir() && js.file_name().map(|n| n == "handler.js").unwrap_or(false) {
            let subdirs: Vec<PathBuf> = std::fs::read_dir(&dir)
                .map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
                .unwrap_or_default();
            if subdirs.len() == 1 {
                script_folder = subdirs[0].clone();
            }
        }
        Ok(Handler { js: js.to_path_buf(), engine, game, hub, set_keys, script_folder })
    }

    pub fn name(&self) -> String {
        self.game["GameName"].as_str().unwrap_or("?").to_string()
    }

    pub fn id(&self) -> String {
        let id = self.hub["Handler"]["Id"].as_str().unwrap_or("local");
        let v = self.hub["Handler"]["Version"].to_string();
        format!("{id}-v{v}")
    }

    pub fn appid(&self) -> Option<String> {
        self.game["SteamID"].as_str().map(String::from).or_else(|| self.game["SteamID"].as_u64().map(|n| n.to_string()))
    }

    /// Name for this game's data folder and saved settings.
    pub fn slug(&self) -> String {
        let name = self.name();
        self.game["GUID"].as_str().unwrap_or(&name).replace(|c: char| !c.is_alphanumeric() && c != '-' && c != '_', "_")
    }

    fn version(&self) -> u64 {
        self.hub["Handler"]["Version"].as_u64().unwrap_or(0)
    }

    fn same_handler(&self, o: &Handler) -> bool {
        match self.hub["Handler"]["Id"].as_str().filter(|s| !s.is_empty()) {
            Some(id) => o.hub["Handler"]["Id"].as_str() == Some(id),
            None => self.slug() == o.slug(),
        }
    }

    /// Files the handler ships that run inside the game on Windows (dlls and the like).
    pub fn shipped_binaries(&self) -> Vec<PathBuf> {
        let mut out = vec![];
        fn walk(d: &Path, out: &mut Vec<PathBuf>) {
            if let Ok(rd) = std::fs::read_dir(d) {
                for e in rd.flatten() {
                    let p = e.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else {
                        let ext = p.extension().map(|x| x.to_string_lossy().to_lowercase()).unwrap_or_default();
                        if ["dll", "asi", "exe", "so", "bat", "cmd", "ps1", "vpk", "pak"].contains(&ext.as_str()) {
                            out.push(p);
                        }
                    }
                }
            }
        }
        if self.script_folder.is_dir() {
            walk(&self.script_folder, &mut out);
        }
        out.sort();
        out
    }

    /// The handler and exactly the files that were shown: a file added, removed or changed later
    /// (by hand or by a new version of the handler) needs a new yes.
    fn approval_key(&self) -> String {
        format!("{} {} files:{}", self.id(), self.js.display(), files_hash(&self.script_folder, &self.shipped_binaries()))
    }

    /// The handler's own folder of extra files (Nucleus' ScriptFolder, Game.Folder in the handler).
    pub fn files_folder(&self) -> &Path {
        &self.script_folder
    }

    /// Whether the user still has to agree to the handler's own Windows files.
    pub fn needs_approval(&self) -> bool {
        !self.shipped_binaries().is_empty()
            && !std::fs::read_to_string(data_dir().join("approved-handlers.txt")).unwrap_or_default().lines().any(|l| l == self.approval_key())
    }

    /// Remember that the user agreed to the handler's own Windows files.
    pub fn approve(&self) -> Result<(), String> {
        std::fs::create_dir_all(data_dir()).ok();
        let file = data_dir().join("approved-handlers.txt");
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&file).map_err(|e| e.to_string())?;
        writeln!(f, "{}", self.approval_key()).map_err(|e| e.to_string())
    }

    /// Before running a handler that ships its own Windows files, list them and ask once.
    pub fn confirm_binaries(&self, yes: bool) -> Result<(), String> {
        if !self.needs_approval() {
            return Ok(());
        }
        let bins = self.shipped_binaries();
        println!("This handler ships files that run inside the game (from the Nucleus hub, not checked by big-picture-coop):");
        for b in &bins {
            let size = std::fs::metadata(b).map(|m| m.len()).unwrap_or(0);
            println!("  {}  ({} KB)", b.strip_prefix(&self.script_folder).unwrap_or(b).display(), size / 1024);
        }
        println!("They only go into the players' own game copies, never into your real install.");
        let ok = if yes {
            true
        } else if std::io::stdin().is_terminal() && std::io::stdout().is_terminal() {
            print!("Use them? [y/N] ");
            std::io::stdout().flush().ok();
            let mut line = String::new();
            std::io::stdin().lock().read_line(&mut line).ok();
            line.trim().eq_ignore_ascii_case("y") || line.trim().eq_ignore_ascii_case("yes")
        } else {
            return Err("not approved yet: start the game once from the big-picture-coop screen (big-picture-coop ui) or in a terminal".into());
        };
        if !ok {
            return Err("cancelled".into());
        }
        self.approve()
    }
}

/// A fingerprint of files: their names (relative to `base`) and contents (64-bit FNV-1a). It only has
/// to notice a change; whoever can change these files can change the approvals file as well.
fn files_hash(base: &Path, files: &[PathBuf]) -> String {
    let mut h: u64 = 0xcbf29ce484222325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
    };
    let mut files: Vec<&PathBuf> = files.iter().collect();
    files.sort();
    for f in files {
        let rel = f.strip_prefix(base).unwrap_or(f);
        eat(rel.to_string_lossy().as_bytes());
        eat(&[0]);
        let data = std::fs::read(f).unwrap_or_default();
        eat(&(data.len() as u64).to_le_bytes());
        eat(&data);
    }
    format!("{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::files_hash;

    #[test]
    fn files_hash_notices_changes() {
        let dir = std::env::temp_dir().join(format!("bpcoop-hash-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let a = dir.join("a.dll");
        let b = dir.join("sub/b.dll");
        std::fs::write(&a, b"one").unwrap();
        let first = files_hash(&dir, &[a.clone()]);
        assert_eq!(first, files_hash(&dir, &[a.clone()]));
        std::fs::write(&a, b"two").unwrap();
        let changed = files_hash(&dir, &[a.clone()]);
        assert_ne!(first, changed);
        std::fs::write(&b, b"").unwrap();
        assert_ne!(changed, files_hash(&dir, &[a.clone(), b.clone()]));
        // The same files somewhere else (the handler folder moved) keep their fingerprint.
        let moved = std::env::temp_dir().join(format!("bpcoop-hash-test-moved-{}", std::process::id()));
        std::fs::create_dir_all(&moved).unwrap();
        std::fs::write(moved.join("a.dll"), b"two").unwrap();
        assert_eq!(changed, files_hash(&moved, &[moved.join("a.dll")]));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&moved).ok();
    }
}
