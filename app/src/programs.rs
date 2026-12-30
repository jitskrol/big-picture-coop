// SPDX-License-Identifier: GPL-3.0-or-later
//! Programs a handler starts next to the game (Context.RunAdditionalFiles), such as a small server the
//! players connect through.
//!
//! Each runs with the same Proton as the game and in a sandbox like the game's, but without a screen or a
//! controller, and in a Wine prefix of its own: the player's prefix then still empties when the game
//! closes, which is how the end of a game is noticed. Only programs from the handler's own files (the
//! ones the user agreed to) or the player's folder are started.

use crate::addon::TextEdit;
use crate::fsguard::clean;
use crate::launch::{command, kill, SIGTERM, STOP};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

/// One entry of a RunAdditionalFiles call that is meant for the current player.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub path: PathBuf,
    /// Seconds the handler waits after it.
    pub pause: u64,
}

/// Is this entry for player `n` (from 1)? "2|file": player 2, "all|file": everyone, "file": player 1.
/// Returns the file, or None when it is for someone else.
pub fn for_player(entry: &str, n: usize) -> Result<Option<&str>, String> {
    let (who, file) = match entry.split_once('|') {
        Some((who, rest)) => (who.trim(), rest.split('|').next().unwrap_or("")),
        None => ("1", entry),
    };
    if who.eq_ignore_ascii_case("all") {
        return Ok(Some(file));
    }
    let who: usize = who.parse().map_err(|_| format!("{entry}: \"{who}\" is not a player number"))?;
    Ok((who == n).then_some(file))
}

/// A program that is ready to start.
#[derive(Debug, Clone)]
pub struct Program {
    pub name: String,
    pub exe: PathBuf,
    /// STEAM_COMPAT_DATA_PATH of its own prefix.
    pub compat: PathBuf,
    pub log: PathBuf,
    pub pause: u64,
}

/// A Windows program without a window of its own (PE subsystem "console").
fn is_console_exe(data: &[u8]) -> bool {
    let at = |i: usize, n: usize| data.get(i..i + n);
    let Some(pe) = at(0x3c, 4).map(|b| u32::from_le_bytes(b.try_into().unwrap()) as usize) else { return false };
    data.starts_with(b"MZ") && at(pe, 4) == Some(b"PE\0\0") && at(pe + 24 + 68, 2) == Some(&[3, 0])
}

/// Check a request and give the program a folder it can write in. `files`: the handler's own files,
/// `player`: the player's folder. Changes nothing outside the player's folder.
pub fn prepare(r: &Request, files: &Path, player: &Path, edits: &[TextEdit]) -> Result<(Program, Vec<String>), String> {
    let path = clean(&r.path);
    let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    // No links out of the handler's files. In the player's folder most files are links to the game.
    let shipped = path.starts_with(clean(files)) && (!path.exists() || real(&path).zip(real(files)).is_some_and(|(p, f)| p.starts_with(f)));
    if !path.is_absolute() || !(shipped || path.starts_with(clean(player))) {
        return Err(format!("{}: refused, it is not in the handler's own files or the player's folder", path.display()));
    }
    if !path.is_file() {
        return Err(format!("{} is missing", path.display()));
    }
    if path.extension().is_none_or(|e| !e.eq_ignore_ascii_case("exe")) {
        return Err(format!("{file}: not started, only programs (.exe) are supported"));
    }
    if !is_console_exe(&std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?) {
        return Err(format!("{file}: not started, programs with their own window are not supported"));
    }
    let home = player.join("programs");
    let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let mut lines = vec![];
    let exe = if shipped {
        // A copy of the folder it is in: the handler's own files never change. What the program made
        // itself earlier (a saved world, ...) stays.
        let to = home.join(&name);
        copy_over(path.parent().unwrap_or(files), &to)?;
        to.join(&file)
    } else {
        path
    };
    for e in edits {
        if let Some(l) = e.apply(exe.parent().unwrap_or(&home))? {
            lines.push(l);
        }
    }
    std::fs::create_dir_all(home.join("pfx")).map_err(|e| format!("{}: {e}", home.display()))?;
    Ok((Program { log: home.join(format!("{name}-log.txt")), compat: home.join("pfx"), name, exe, pause: r.pause }, lines))
}

/// Copy a folder over an earlier copy of it. Links in the copy are replaced, never written through.
fn copy_over(from: &Path, to: &Path) -> Result<(), String> {
    let err = |p: &Path, e: std::io::Error| format!("{}: {e}", p.display());
    if to.is_symlink() {
        std::fs::remove_file(to).map_err(|e| err(to, e))?;
    }
    std::fs::create_dir_all(to).map_err(|e| err(to, e))?;
    for e in std::fs::read_dir(from).map_err(|e| err(from, e))?.flatten() {
        let (s, d) = (e.path(), to.join(e.file_name()));
        if s.is_symlink() {
            continue;
        }
        if s.is_dir() {
            copy_over(&s, &d)?;
        } else {
            if d.symlink_metadata().is_ok() {
                std::fs::remove_file(&d).map_err(|e| err(&d, e))?;
            }
            std::fs::copy(&s, &d).map_err(|e| err(&s, e))?;
        }
    }
    Ok(())
}

/// How to start programs: the parts that are the same for every player.
pub struct Starter<'a> {
    pub proton: &'a Path,
    pub steam_root: &'a Path,
    /// bwrap arguments for a sandbox without controllers.
    pub sandbox: Vec<String>,
}

/// The programs that were started; dropping it stops them, also when starting a player fails.
pub struct Running {
    wineserver: PathBuf,
    kids: Vec<(Program, Child, bool)>,
}

impl Starter<'_> {
    fn proton(&self, p: &Program, args: &[&std::ffi::OsStr], log: &std::fs::File) -> std::io::Result<Child> {
        use std::os::unix::process::CommandExt;
        let mut c = command("bwrap");
        c.args(&self.sandbox).arg("--chdir").arg(p.exe.parent().unwrap_or(Path::new("/")));
        // "runinprefix" leaves Steam out of it: to Steam this is not a game.
        c.arg(self.proton.join("proton")).arg("runinprefix").args(args);
        c.env("STEAM_COMPAT_CLIENT_INSTALL_PATH", self.steam_root).env("STEAM_COMPAT_DATA_PATH", &p.compat);
        for v in ["DISPLAY", "WAYLAND_DISPLAY", "WINEDLLOVERRIDES"] {
            c.env_remove(v); // no window can end up over a game
        }
        c.process_group(0).stdin(Stdio::null()).stdout(log.try_clone()?).stderr(log.try_clone()?).spawn()
    }

    /// Start one player's programs. A problem is printed; the game goes on without the program.
    pub fn start(&self, programs: &[Program], running: &mut Running) {
        for p in programs {
            if STOP.load(Ordering::SeqCst) {
                return;
            }
            let child = std::fs::File::create(&p.log).and_then(|log| {
                if !p.compat.join("pfx/system.reg").is_file() {
                    println!("  {}: preparing its Proton prefix (first time only)...", p.name);
                    let mut c = self.proton(p, &["cmd".as_ref(), "/c".as_ref(), "exit".as_ref()], &log)?;
                    let until = Instant::now() + Duration::from_secs(90);
                    while c.try_wait()?.is_none() {
                        if STOP.load(Ordering::SeqCst) || Instant::now() > until {
                            // SAFETY: a signal to the process group made for this child.
                            unsafe { kill(-(c.id() as i32), SIGTERM) };
                            running.stop_prefix(p);
                            c.kill().ok();
                            c.wait()?;
                            return Err(std::io::Error::other("its Proton prefix was not ready in time"));
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                }
                self.proton(p, &[p.exe.as_os_str()], &log)
            });
            match child {
                Ok(c) => {
                    println!("  started {} for the handler, log: {}", p.name, p.log.display());
                    running.kids.push((p.clone(), c, false));
                    let until = Instant::now() + Duration::from_secs(p.pause.clamp(1, 60));
                    while Instant::now() < until && !STOP.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    running.check();
                }
                Err(e) => println!("  Warning: could not start {}: {e} (log: {})", p.name, p.log.display()),
            }
        }
    }
}

impl Running {
    pub fn new(proton: &Path) -> Self {
        Running { wineserver: proton.join("files/bin/wineserver"), kids: vec![] }
    }

    /// Say it once when a program has ended by itself.
    pub fn check(&mut self) {
        for (p, c, told) in self.kids.iter_mut().filter(|k| !k.2) {
            if let Ok(Some(s)) = c.try_wait() {
                *told = true;
                println!("{} has ended ({s}), log: {}", p.name, p.log.display());
            }
        }
    }

    fn stop_prefix(&self, p: &Program) {
        stop_leftovers(&self.wineserver, &p.compat);
    }
}

/// Stop everything in a program's prefix, also of an earlier run that was killed.
pub fn stop_leftovers(wineserver: &Path, compat: &Path) {
    if compat.join("pfx").is_dir() {
        command(wineserver).arg("-k").env("WINEPREFIX", compat.join("pfx")).stderr(Stdio::null()).status().ok();
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        for (p, c, _) in &self.kids {
            self.stop_prefix(p);
            // SAFETY: a signal to the process group made for this child, which is not waited for yet
            // or has ended with nothing left in the group.
            unsafe { kill(-(c.id() as i32), SIGTERM) };
        }
        for (_, c, _) in &mut self.kids {
            let until = Instant::now() + Duration::from_secs(2);
            while matches!(c.try_wait(), Ok(None)) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(50));
            }
            c.kill().ok();
            c.wait().ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn exe(subsystem: u8) -> Vec<u8> {
        let mut d = vec![0u8; 0x200];
        d[..2].copy_from_slice(b"MZ");
        d[0x3c] = 0x80;
        d[0x80..0x84].copy_from_slice(b"PE\0\0");
        d[0x80 + 24 + 68] = subsystem;
        d
    }

    #[test]
    fn entries_per_player() {
        assert_eq!(for_player("Z:\\a.exe", 1), Ok(Some("Z:\\a.exe")));
        assert_eq!(for_player("Z:\\a.exe", 2), Ok(None));
        assert_eq!(for_player("2|a.exe", 2), Ok(Some("a.exe")));
        assert_eq!(for_player("2|a.exe", 1), Ok(None));
        assert_eq!(for_player("All|a.exe", 4), Ok(Some("a.exe")));
        assert!(for_player("x|a.exe", 1).is_err());
    }

    #[test]
    fn only_the_handlers_and_the_players_programs() {
        let d = std::env::temp_dir().join(format!("bpcoop-programs-{}", std::process::id()));
        std::fs::remove_dir_all(&d).ok();
        let (files, player) = (d.join("files"), d.join("p1"));
        std::fs::create_dir_all(files.join("srv/data")).unwrap();
        std::fs::create_dir_all(player.join("game")).unwrap();
        let config = "a:\n  - external_address: 26.1.2.3:5058\n  - address: 0.0.0.0\n";
        std::fs::write(files.join("srv/server.exe"), exe(3)).unwrap();
        std::fs::write(files.join("srv/window.exe"), exe(2)).unwrap();
        std::fs::write(files.join("srv/run.bat"), "x").unwrap();
        std::fs::write(files.join("srv/config.yml"), config).unwrap();
        std::fs::write(files.join("srv/data/x"), "new").unwrap();
        std::fs::write(d.join("outside.exe"), exe(3)).unwrap();
        std::fs::write(player.join("game/own.exe"), exe(3)).unwrap();
        std::os::unix::fs::symlink(d.join("outside.exe"), files.join("srv/link.exe")).unwrap();
        let edits = [TextEdit { file: "config.yml".into(), after: "address: ".into(), until: ":".into(), value: "10.0.0.5".into() }];
        let go = |p: PathBuf| prepare(&Request { path: p, pause: 1 }, &files, &player, &edits);

        for p in [d.join("outside.exe"), files.join("../outside.exe"), files.join("srv/link.exe"), "server.exe".into(), "C:/x.exe".into()] {
            assert!(go(p.clone()).unwrap_err().contains("refused"), "{}", p.display());
        }
        assert!(go(files.join("srv/none.exe")).unwrap_err().contains("missing"));
        assert!(go(files.join("srv/run.bat")).unwrap_err().contains(".exe"));
        assert!(go(files.join("srv/window.exe")).unwrap_err().contains("window"));
        assert_eq!(go(player.join("game/own.exe")).unwrap().0.exe, player.join("game/own.exe"));

        // Something the program made, and a link where a file goes: the first stays, the second is replaced.
        let copy = player.join("programs/server");
        std::fs::create_dir_all(&copy).unwrap();
        std::fs::write(copy.join("world.sav"), "mine").unwrap();
        std::os::unix::fs::symlink(d.join("outside.exe"), copy.join("server.exe")).unwrap();
        for _ in 0..2 {
            let (p, lines) = go(files.join("srv/server.exe")).unwrap();
            assert_eq!((p.name.as_str(), p.exe.clone()), ("server", copy.join("server.exe")));
            assert_eq!(lines.len(), 1);
        }
        assert!(!copy.join("server.exe").is_symlink());
        assert_eq!(std::fs::read_to_string(copy.join("world.sav")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(copy.join("data/x")).unwrap(), "new");
        assert_eq!(std::fs::read_to_string(copy.join("config.yml")).unwrap(), config.replace("26.1.2.3", "10.0.0.5"));
        assert_eq!(std::fs::read_to_string(files.join("srv/config.yml")).unwrap(), config);
        std::fs::remove_dir_all(&d).ok();
    }
}
