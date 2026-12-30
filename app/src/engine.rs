// SPDX-License-Identifier: GPL-3.0-or-later
//! Runs a Nucleus Co-op handler (JavaScript) in QuickJS, with the API emulation from prelude.js.
//!
//! The JavaScript side reaches the system through one native function, `__host(op, json)`.
//! File writes are only allowed inside the player folders big-picture-coop owns (see `fsguard`), so a
//! handler can never change the real game install or anything else on the system.

use crate::fsguard::Guard;
use crate::programs::{self, Request};
use crate::xml::{self, Change};
use rquickjs::{Context, Ctx, Exception, Function, Runtime};
use serde_json::Value;
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const PRELUDE: &str = include_str!("prelude.js");

/// A registry value a handler wants (Context.EditRegKey), applied to the player's prefix later.
#[derive(Debug, Clone)]
pub struct RegEdit {
    pub base: String,
    pub key: String,
    pub name: String,
    pub value: String,
    pub kind: String,
}

#[derive(Default)]
pub struct HostState {
    pub guard: Guard,
    pub reg: Vec<RegEdit>,
    pub writes: Vec<String>,
    /// Files the handler created or replaced (for DLL overrides).
    pub written: Vec<PathBuf>,
    /// Programs the handler wants started for this player (Context.RunAdditionalFiles).
    pub programs: Vec<Request>,
    pub verbose: bool,
}

pub struct Engine {
    _rt: Runtime,
    ctx: Context,
    pub state: Rc<RefCell<HostState>>,
}

fn js_err(ctx: &Ctx<'_>, msg: String) -> rquickjs::Error {
    Exception::throw_message(ctx, &msg)
}

fn arg_str(v: &Value, i: usize) -> String {
    match &v[i] {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn bytes_of(v: &Value) -> Vec<u8> {
    v.as_array().map(|a| a.iter().map(|b| b.as_i64().unwrap_or(0) as u8).collect()).unwrap_or_default()
}

/// One host operation. Returns the JSON result (or "" for undefined).
fn host_op(st: &mut HostState, op: &str, a: &Value) -> Result<String, String> {
    let s = |v: &Value| v.as_str().map(PathBuf::from).ok_or_else(|| format!("{op}: path expected"));
    let ok = Ok(String::new());
    match op {
        "log" => {
            println!("  [handler] {}", a.as_str().unwrap_or(""));
            ok
        }
        "sleep" => {
            let ms = a.as_u64().unwrap_or(0).min(60_000);
            std::thread::sleep(std::time::Duration::from_millis(ms));
            ok
        }
        "exists" => {
            let p = s(a)?;
            Ok(match std::fs::metadata(&p) {
                Ok(m) if m.is_dir() => "\"dir\"".into(),
                Ok(_) => "\"file\"".into(),
                Err(_) => "null".into(),
            })
        }
        "read" => {
            let p = s(a)?;
            Ok(match std::fs::read(&p) {
                Ok(b) => {
                    // Windows tools often write UTF-8 with a BOM.
                    let b = b.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&b);
                    serde_json::to_string(&String::from_utf8_lossy(b)).unwrap()
                }
                Err(_) => "null".into(),
            })
        }
        "list" => {
            let dir = PathBuf::from(arg_str(a, 0));
            let want_dir = arg_str(a, 1) == "dir";
            let mut out = vec![];
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for e in rd.flatten() {
                    if e.path().is_dir() == want_dir {
                        out.push(e.path().to_string_lossy().into_owned());
                    }
                }
            }
            out.sort();
            Ok(serde_json::to_string(&out).unwrap())
        }
        "write" => {
            let p = PathBuf::from(arg_str(a, 0));
            let text = arg_str(a, 1);
            st.guard.prepare_write(&p)?;
            std::fs::write(&p, text).map_err(|e| format!("write {}: {e}", p.display()))?;
            st.writes.push(format!("wrote {}", p.display()));
            ok
        }
        "mkdir" => {
            let p = s(a)?;
            st.guard.prepare_dir(&p)?;
            ok
        }
        "copy" => {
            let (src, dst) = (PathBuf::from(arg_str(a, 0)), PathBuf::from(arg_str(a, 1)));
            let overwrite = a[2].as_bool().unwrap_or(false);
            if !overwrite && dst.symlink_metadata().is_ok() && !dst.is_symlink() {
                return Err(format!("File.Copy: {} already exists", dst.display()));
            }
            st.guard.prepare_write(&dst)?;
            std::fs::copy(&src, &dst).map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
            st.writes.push(format!("copied {} -> {}", src.display(), dst.display()));
            st.written.push(dst.clone());
            ok
        }
        "copydir" => {
            let (src, dst) = (PathBuf::from(arg_str(a, 0)), PathBuf::from(arg_str(a, 1)));
            if !src.is_dir() {
                return Err(format!("CopyFolder: {} is not a folder", src.display()));
            }
            copy_tree(st, &src, &dst)?;
            st.writes.push(format!("copied folder {} -> {}", src.display(), dst.display()));
            ok
        }
        "delete" | "rmdir" => {
            let p = s(a)?;
            st.guard.delete(&p, op == "rmdir")?;
            st.writes.push(format!("deleted {}", p.display()));
            ok
        }
        "reg" => {
            st.reg.push(RegEdit {
                base: arg_str(a, 0),
                key: arg_str(a, 1),
                name: arg_str(a, 2),
                value: arg_str(a, 3),
                kind: arg_str(a, 4),
            });
            ok
        }
        "program" => {
            // Only written down: the programs start right before this player's game.
            let n = a[0].as_u64().unwrap_or(0) as usize + 1;
            Ok(match programs::for_player(&arg_str(a, 1), n) {
                Ok(file) => serde_json::to_string(&file).unwrap(),
                Err(e) => serde_json::to_string(&serde_json::json!({ "problem": e })).unwrap(),
            })
        }
        "start" => {
            st.programs.push(Request { path: PathBuf::from(arg_str(a, 0)), pause: a[1].as_u64().unwrap_or(0) });
            ok
        }
        "floatbytes" => {
            let f = a.as_f64().unwrap_or(0.0) as f32;
            Ok(serde_json::to_string(&f.to_le_bytes().to_vec()).unwrap())
        }
        "patch" => {
            let (src, dst) = (PathBuf::from(arg_str(a, 0)), PathBuf::from(arg_str(a, 1)));
            let (find, repl, all) = (bytes_of(&a[2]), bytes_of(&a[3]), a[4].as_bool().unwrap_or(false));
            let mut data = std::fs::read(&src).map_err(|e| format!("PatchFile {}: {e}", src.display()))?;
            let n = patch_bytes(&mut data, &find, &repl, all);
            st.guard.prepare_write(&dst)?;
            std::fs::write(&dst, &data).map_err(|e| format!("PatchFile {}: {e}", dst.display()))?;
            st.writes.push(format!("patched {} ({n} place(s))", dst.display()));
            ok
        }
        "xml" => {
            // Returns a note for the user when nothing could be changed; the game then keeps its own values.
            let (path, own) = (PathBuf::from(arg_str(a, 0)), PathBuf::from(arg_str(a, 1)));
            let (xpath, value) = (arg_str(a, 2), arg_str(a, 5));
            let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let note = |t: String| Ok(serde_json::to_string(&t).unwrap());
            if !path.is_file() {
                if !own.is_file() {
                    return note(format!(
                        "{name} is not there yet, so the handler's settings in it are skipped this time. The game makes it \
                         the first time it runs."
                    ));
                }
                // As Nucleus does: a new player starts with the settings of the user's own game.
                st.guard.prepare_write(&path)?;
                let data = std::fs::read(&own).map_err(|e| format!("{}: {e}", own.display()))?;
                std::fs::write(&path, data).map_err(|e| format!("write {}: {e}", path.display()))?;
                st.writes.push(format!("copied {} -> {}", own.display(), path.display()));
            }
            let kind = arg_str(a, 3);
            let attribute = arg_str(a, 4);
            let what = match kind.as_str() {
                "attribute" => Change::Attribute(&attribute),
                "value" => Change::Value,
                _ => Change::InnerText,
            };
            let data = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let (new, n) = match xml::change(&data, &xpath, what, &value) {
                Ok(r) => r,
                Err(e) => return note(format!("{name} is left as it is: {e}")),
            };
            if n == 0 {
                return note(format!("{name} has no setting {xpath}{}", if attribute.is_empty() { String::new() } else { format!(" {attribute}") }));
            }
            if new != data {
                st.guard.prepare_write(&path)?;
                // Some handlers and players write-protect this file.
                if let Ok(m) = std::fs::metadata(&path) {
                    use std::os::unix::fs::PermissionsExt;
                    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(m.permissions().mode() | 0o200)).ok();
                }
                std::fs::write(&path, new).map_err(|e| format!("write {}: {e}", path.display()))?;
                st.writes.push(format!("set {xpath} to {value} in {}", path.display()));
            }
            ok
        }
        _ => Err(format!("unknown host operation {op}")),
    }
}

fn copy_tree(st: &mut HostState, src: &Path, dst: &Path) -> Result<(), String> {
    st.guard.prepare_dir(dst)?;
    for e in std::fs::read_dir(src).map_err(|e| e.to_string())?.flatten() {
        let (s, d) = (e.path(), dst.join(e.file_name()));
        if s.is_dir() {
            copy_tree(st, &s, &d)?;
        } else {
            st.guard.prepare_write(&d)?;
            std::fs::copy(&s, &d).map_err(|e| format!("copy {}: {e}", s.display()))?;
            st.written.push(d.clone());
        }
    }
    Ok(())
}

/// Replace `find` with `repl` (same length or not) once, or everywhere. Returns the count.
pub fn patch_bytes(data: &mut Vec<u8>, find: &[u8], repl: &[u8], all: bool) -> usize {
    if find.is_empty() {
        return 0;
    }
    let mut out = Vec::with_capacity(data.len());
    let (mut i, mut n) = (0, 0);
    while i < data.len() {
        if (all || n == 0) && data[i..].starts_with(find) {
            out.extend_from_slice(repl);
            i += find.len();
            n += 1;
        } else {
            out.push(data[i]);
            i += 1;
        }
    }
    *data = out;
    n
}

impl Engine {
    pub fn new(verbose: bool) -> Result<Self, String> {
        let rt = Runtime::new().map_err(|e| e.to_string())?;
        let ctx = Context::full(&rt).map_err(|e| e.to_string())?;
        let state = Rc::new(RefCell::new(HostState { verbose, ..Default::default() }));
        let st = state.clone();
        ctx.with(|ctx| -> Result<(), String> {
            let f = Function::new(ctx.clone(), move |ctx: Ctx<'_>, op: String, args: String| {
                let a: Value = serde_json::from_str(&args).unwrap_or(Value::Null);
                let mut st = st.borrow_mut();
                if st.verbose && op != "log" {
                    eprintln!("  [host] {op} {args}");
                }
                host_op(&mut st, &op, &a).map_err(|m| js_err(&ctx, m))
            })
            .map_err(|e| e.to_string())?;
            ctx.globals().set("__host", f).map_err(|e| e.to_string())?;
            Ok(())
        })?;
        let e = Engine { _rt: rt, ctx, state };
        e.eval(PRELUDE, "prelude.js")?;
        Ok(e)
    }

    /// Evaluate a script; on a JavaScript exception return its message and stack.
    pub fn eval(&self, src: &str, name: &str) -> Result<(), String> {
        self.ctx.with(|ctx| {
            let r: rquickjs::Result<()> = ctx.eval(src);
            r.map_err(|e| describe(&ctx, e, name))
        })
    }

    /// Evaluate an expression that returns a string (usually JSON).
    pub fn eval_string(&self, src: &str) -> Result<String, String> {
        self.ctx.with(|ctx| {
            let r: rquickjs::Result<String> = ctx.eval(src);
            r.map_err(|e| describe(&ctx, e, "big-picture-coop"))
        })
    }

    pub fn eval_json(&self, src: &str) -> Result<Value, String> {
        let s = self.eval_string(src)?;
        serde_json::from_str(&s).map_err(|e| format!("{src}: {e}"))
    }

    /// Give the next player to the handler: sets Context, Player and PlayerList.
    pub fn set_player(&self, player: &Value, all: &Value) -> Result<(), String> {
        self.eval(&format!("__setPlayer({player}, {all});"), "big-picture-coop")
    }

    pub fn has_play(&self) -> bool {
        self.eval_string("typeof Game.Play").map(|t| t == "function").unwrap_or(false)
    }
}

fn describe(ctx: &Ctx<'_>, e: rquickjs::Error, name: &str) -> String {
    if let rquickjs::Error::Exception = e {
        let v = ctx.catch();
        if let Some(ex) = v.as_exception() {
            let msg = ex.message().unwrap_or_default();
            let stack = ex.stack().unwrap_or_default();
            return format!("{name}: {msg}\n{stack}");
        }
        if let Ok(s) = ctx.json_stringify(v) {
            return format!("{name}: thrown {}", s.and_then(|s| s.to_string().ok()).unwrap_or_default());
        }
    }
    format!("{name}: {e}")
}
