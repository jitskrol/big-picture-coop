// SPDX-License-Identifier: GPL-3.0-or-later
//! Keeps every write inside folders big-picture-coop owns.
//!
//! A player's game folder is mostly symlinks into the real install (files, and whole folders when
//! the handler allows it). Writing through such a link would change the real game, so before any
//! write the path is "materialized": a symlinked folder on the way becomes a real folder of
//! symlinks, and a symlinked file is replaced instead of written through. Paths outside the
//! allowed roots are refused.

use std::path::{Component, Path, PathBuf};

#[derive(Default, Clone)]
pub struct Guard {
    roots: Vec<PathBuf>,
}

/// Lexically clean a path (resolve "." and ".." without touching the disk).
pub fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

impl Guard {
    pub fn allow(&mut self, root: &Path) {
        let _ = std::fs::create_dir_all(root);
        let r = std::fs::canonicalize(root).unwrap_or_else(|_| clean(root));
        if !self.roots.contains(&r) {
            self.roots.push(r);
        }
    }

    fn root_of(&self, p: &Path) -> Result<PathBuf, String> {
        let p = clean(p);
        self.roots
            .iter()
            .filter(|r| p.starts_with(r))
            .max_by_key(|r| r.as_os_str().len())
            .cloned()
            .ok_or_else(|| format!("refused: {} is outside the player folders", p.display()))
    }

    /// Make every folder between the root and `dir` (inclusive) a real folder.
    fn materialize(&self, root: &Path, dir: &Path) -> Result<(), String> {
        let rel = dir.strip_prefix(root).map_err(|_| "bad path".to_string())?;
        let mut cur = root.to_path_buf();
        for c in rel.components() {
            cur.push(c);
            match cur.symlink_metadata() {
                Ok(m) if m.file_type().is_symlink() => {
                    let target = std::fs::canonicalize(&cur).map_err(|e| format!("{}: {e}", cur.display()))?;
                    if !target.is_dir() {
                        return Err(format!("{} is a file, not a folder", cur.display()));
                    }
                    std::fs::remove_file(&cur).map_err(|e| e.to_string())?;
                    std::fs::create_dir(&cur).map_err(|e| e.to_string())?;
                    for e in std::fs::read_dir(&target).map_err(|e| e.to_string())?.flatten() {
                        std::os::unix::fs::symlink(e.path(), cur.join(e.file_name())).map_err(|e| e.to_string())?;
                    }
                }
                Ok(m) if m.is_dir() => {}
                Ok(_) => return Err(format!("{} is a file, not a folder", cur.display())),
                Err(_) => std::fs::create_dir(&cur).map_err(|e| format!("{}: {e}", cur.display()))?,
            }
        }
        // Final check: the real location must still be inside the root.
        let real = std::fs::canonicalize(&cur).map_err(|e| e.to_string())?;
        if !real.starts_with(root) {
            return Err(format!("refused: {} leads outside the player folders", dir.display()));
        }
        Ok(())
    }

    pub fn prepare_dir(&self, dir: &Path) -> Result<(), String> {
        let dir = clean(dir);
        let root = self.root_of(&dir)?;
        self.materialize(&root, &dir)
    }

    /// Get ready to write a file: real parent folders, and no symlink at the file itself.
    pub fn prepare_write(&self, file: &Path) -> Result<(), String> {
        let file = clean(file);
        let root = self.root_of(&file)?;
        let parent = file.parent().ok_or("no parent folder")?;
        self.materialize(&root, parent)?;
        if file.is_symlink() {
            std::fs::remove_file(&file).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn delete(&self, p: &Path, dir: bool) -> Result<(), String> {
        let p = clean(p);
        let root = self.root_of(&p)?;
        if p == root {
            return Err("refused: cannot delete a player folder itself".into());
        }
        let Ok(m) = p.symlink_metadata() else { return Ok(()) };
        self.materialize(&root, p.parent().ok_or("no parent folder")?)?;
        if m.file_type().is_symlink() || !m.is_dir() {
            std::fs::remove_file(&p).map_err(|e| e.to_string())
        } else if dir {
            std::fs::remove_dir_all(&p).map_err(|e| e.to_string())
        } else {
            Err(format!("{} is a folder", p.display()))
        }
    }
}
