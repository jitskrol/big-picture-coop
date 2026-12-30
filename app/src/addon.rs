// SPDX-License-Identifier: GPL-3.0-or-later
//! Linux add-ons: small .json files in the handlers folder with what big-picture-coop knows about a game
//! on top of its Nucleus handler (a tip, extra options). Data only: an option sets keys in the
//! game's own ini files or Unity settings inside a player's prefix, or adds launch arguments. See handlers/README.md.

use serde_json::Value;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug)]
pub struct Opt {
    pub key: String,
    pub label: String,
    pub help: String,
    /// The values to choose from, in order.
    pub values: Vec<String>,
    /// The first value when the option is switched on.
    pub start: usize,
    ini: Option<(String, String, Vec<String>)>,
    args: Option<String>,
    /// Unity settings (PlayerPrefs): registry key above the game's own, value name, divide by.
    unity: Option<(String, String, f64)>,
}

#[derive(Clone, Debug, Default)]
pub struct Addon {
    pub tip: Option<String>,
    pub options: Vec<Opt>,
    /// Files of the game that every player gets a copy of: the game writes to them, and through a
    /// link that would change the real install.
    pub copy: Vec<String>,
    pub widescreen: Option<Widescreen>,
    /// Changes to the text files of a program the handler starts (programs.rs), in the player's copy.
    pub program_files: Vec<TextEdit>,
}

/// In every line of a text file: what is between `after` and `until` becomes `value`. Lines without both
/// stay. `{lan_ip}` in the value is this computer's own network address.
#[derive(Clone, Debug)]
pub struct TextEdit {
    pub file: String,
    pub after: String,
    pub until: String,
    pub value: String,
}

/// A game locked to 16:9: that number in one of its files becomes the shape of the player's area.
#[derive(Clone, Debug)]
pub struct Widescreen {
    pub file: String,
    /// Bytes of a game version that needs something else: with these in the file, nothing changes.
    unless: Vec<u8>,
    /// Only with this value of the handler's own option.
    option: Option<(String, String)>,
}

fn text(v: &Value) -> String {
    v.as_str().map(String::from).unwrap_or_else(|| if v.is_null() { String::new() } else { v.to_string() })
}

fn parse(v: &Value) -> Addon {
    let mut options = vec![];
    for o in v["options"].as_array().into_iter().flatten() {
        let values: Vec<String> = match o["choices"].as_array() {
            Some(c) => c.iter().map(text).collect(),
            None => {
                let min = o["min"].as_i64().unwrap_or(0);
                let max = o["max"].as_i64().unwrap_or(min).min(min.saturating_add(1000));
                (min..=max).step_by(o["step"].as_u64().unwrap_or(1).max(1) as usize).map(|n| n.to_string()).collect()
            }
        };
        let key = text(&o["key"]);
        if key.is_empty() || values.is_empty() {
            continue;
        }
        let start = values.iter().position(|x| *x == text(&o["start"])).unwrap_or(0);
        let ini = o["ini"].is_object().then(|| {
            let keys = o["ini"]["keys"].as_array().into_iter().flatten().map(text).collect();
            (text(&o["ini"]["file"]), text(&o["ini"]["section"]), keys)
        });
        let unity = o["unity_float"].is_object().then(|| {
            let u = &o["unity_float"];
            (text(&u["under"]).to_lowercase(), text(&u["name"]), u["divide"].as_f64().filter(|d| *d > 0.0).unwrap_or(1.0))
        });
        let label = if o["label"].is_string() { text(&o["label"]) } else { key.clone() };
        options.push(Opt { key, label, help: text(&o["help"]), values, start, ini, args: o["args"].as_str().map(String::from), unity });
    }
    let mut copy: Vec<String> = v["copy"].as_array().into_iter().flatten().map(text).collect();
    let w = &v["widescreen"];
    let widescreen = w["file"].as_str().map(|file| {
        copy.push(file.to_string());
        Widescreen {
            file: file.to_string(),
            unless: text(&w["unless"]).split_whitespace().filter_map(|b| u8::from_str_radix(b, 16).ok()).collect(),
            option: w["option"].as_object().and_then(|o| o.iter().next()).map(|(k, v)| (k.clone(), text(v))),
        }
    });
    let program_files = v["program_files"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| TextEdit { file: text(&e["file"]), after: text(&e["after"]), until: text(&e["until"]), value: text(&e["value"]) })
        .filter(|e| !e.file.is_empty() && !e.after.is_empty())
        .collect();
    Addon { tip: v["tip"].as_str().map(String::from), options, copy, widescreen, program_files }
}

/// The add-on for a Steam app. Your own handlers folder (~/.local/share/big-picture-coop/handlers)
/// comes first, so a .json there replaces the one that comes with the program.
pub fn load(appid: &str) -> Addon {
    for dir in crate::handler::drop_dirs().into_iter().rev() {
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().map(|x| x != "json").unwrap_or(true) {
                continue;
            }
            match std::fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
                Some(v) if text(&v["steam_app"]) == appid => return parse(&v),
                Some(_) => {}
                None => println!("{}: not valid JSON, ignored", p.display()),
            }
        }
    }
    Addon::default()
}

/// This computer's address on the local network, the one its internet traffic leaves from;
/// 127.0.0.1 without a network.
fn lan_ip() -> String {
    // Connecting a UDP socket sends nothing; it only picks the route (192.0.2.1 is a documentation address).
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| s.connect("192.0.2.1:9").and_then(|_| s.local_addr()))
        .map(|a| a.ip())
        .ok()
        .filter(|ip| !ip.is_unspecified())
        .map_or("127.0.0.1".into(), |ip| ip.to_string())
}

impl TextEdit {
    /// Change the file in `dir`, a folder of the player's. Returns a line for the log.
    pub fn apply(&self, dir: &Path) -> Result<Option<String>, String> {
        let value = self.value.replace("{lan_ip}", &lan_ip());
        let Some(path) = find(dir, &self.file)?.pop() else { return Ok(None) };
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let old = std::fs::read_to_string(&path).map_err(err)?;
        let (new, n) = self.change(&old, &value);
        if new != old {
            std::fs::write(&path, new).map_err(err)?;
        }
        Ok(Some(format!("{}: {n} place(s) set to {value}", self.file)))
    }

    fn change(&self, old: &str, value: &str) -> (String, usize) {
        let mut n = 0;
        let one = |line: &str| {
            let body = line.trim_end_matches(['\r', '\n']);
            let from = body.find(&self.after)? + self.after.len();
            let to = if self.until.is_empty() { body.len() } else { from + body[from..].find(&self.until)? };
            n += 1;
            Some(format!("{}{value}{}", &line[..from], &line[to..]))
        };
        let mut one = one;
        let new = old.split_inclusive('\n').map(|l| one(l).unwrap_or_else(|| l.to_string())).collect();
        (new, n)
    }
}

impl Widescreen {
    /// Change the player's own copy (in `inst`) of the file; `orig` is the real game. Only for areas
    /// wider than 16:9. Returns a line for the log.
    pub fn apply(&self, orig: &Path, inst: &Path, handler_options: &Value, width: f64, height: f64) -> Result<Option<String>, String> {
        let locked = 16.0f32 / 9.0;
        let shape = (width / height) as f32;
        let off = self.option.as_ref().is_some_and(|(k, v)| text(&handler_options[k]) != *v);
        if off || shape.is_nan() || shape < locked + 0.01 {
            return Ok(None);
        }
        // find() also keeps a bad path, or a link to the real install, out.
        let (Some(from), Some(to)) = (find(orig, &self.file)?.pop(), find(inst, &self.file)?.pop()) else {
            return Ok(Some(format!("wider picture: no {} in this game, left as is", self.file)));
        };
        let read = |p: &Path| std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()));
        if !self.unless.is_empty() && read(&from)?.windows(self.unless.len()).any(|w| w == self.unless) {
            return Ok(None);
        }
        let mut data = read(&to)?;
        let n = crate::engine::patch_bytes(&mut data, &locked.to_le_bytes(), &shape.to_le_bytes(), true);
        if n > 0 {
            std::fs::write(&to, data).map_err(|e| format!("{}: {e}", to.display()))?;
        }
        Ok(Some(format!("wider picture: 16:9 changed to this player's shape in {} ({n} place(s))", self.file)))
    }
}

impl Opt {
    /// For a Unity setting: the value's name and data, for those of the registry keys (the ones the
    /// handler itself writes to) that belong to the game. Unity keeps a float as 8 bytes (a double).
    pub fn unity_float<'a>(&self, value: &str, keys: &[&'a str]) -> Option<(Vec<&'a str>, String, String)> {
        let (under, name, divide) = self.unity.as_ref()?;
        let v = (value.parse::<f64>().ok().filter(|_| self.values.iter().any(|x| x == value))? / divide) as f32 as f64;
        let data = v.to_le_bytes().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(",");
        let mut hits: Vec<&str> = vec![];
        for k in keys {
            let low = k.trim_matches('\\').to_lowercase();
            if low.rsplit_once('\\').is_some_and(|(up, _)| up == under) && !hits.iter().any(|h| h.eq_ignore_ascii_case(k)) {
                hits.push(k);
            }
        }
        Some((hits, name.clone(), format!("hex(4):{data}")))
    }

    /// Apply a value for one player. Returns extra launch arguments, and a line for the log.
    pub fn apply(&self, drive_c: &Path, value: &str) -> Result<(String, String), String> {
        if !self.values.iter().any(|v| v == value) {
            return Err(format!("{}: {value} is not one of the values {} to {}", self.key, self.values[0], self.values[self.values.len() - 1]));
        }
        let mut log = format!("{} = {value}", self.label);
        if let Some((pattern, section, keys)) = &self.ini {
            let files = find(drive_c, pattern)?;
            if files.is_empty() {
                log = format!("{}: the game has no settings file yet, start it once first", self.label);
            }
            for f in files {
                for k in keys {
                    ini_set(&f, section, k, value).map_err(|e| format!("{}: {e}", f.display()))?;
                }
            }
        }
        Ok((self.args.as_deref().map(|a| a.replace("{value}", value)).unwrap_or_default(), log))
    }
}

/// Files below `root` for a relative path whose parts may be `*`. Never leaves `root`.
fn find(root: &Path, pattern: &str) -> Result<Vec<PathBuf>, String> {
    let mut at = vec![root.to_path_buf()];
    for part in pattern.split('/') {
        if part.is_empty() || part == ".." || part == "." {
            return Err(format!("bad path in the add-on: {pattern}"));
        }
        at = at
            .into_iter()
            .flat_map(|d| match part {
                "*" => std::fs::read_dir(&d).map(|rd| rd.flatten().map(|e| e.path()).collect()).unwrap_or_default(),
                _ => vec![d.join(part)],
            })
            .filter(|p| p.exists())
            .collect();
    }
    let Ok(root) = std::fs::canonicalize(root) else { return Ok(vec![]) };
    Ok(at.into_iter().filter(|p| p.is_file() && std::fs::canonicalize(p).map(|c| c.starts_with(&root)).unwrap_or(false)).collect())
}

/// Set a key in an ini file's section, adding it when missing.
fn ini_set(path: &Path, section: &str, key: &str, value: &str) -> std::io::Result<()> {
    let text = std::fs::read_to_string(path)?;
    let (mut out, mut in_sec, mut done) = (vec![], false, false);
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') {
            if in_sec && !done {
                out.push(format!("{key} = {value}"));
                done = true;
            }
            in_sec = t.eq_ignore_ascii_case(&format!("[{section}]"));
        } else if in_sec && t.split('=').next().map(|k| k.trim() == key).unwrap_or(false) {
            out.push(format!("{key} = {value}"));
            done = true;
            continue;
        }
        out.push(line.to_string());
    }
    if !done {
        if !in_sec {
            out.push(format!("[{section}]"));
        }
        out.push(format!("{key} = {value}"));
    }
    let new = out.join("\n") + "\n";
    if new != text {
        std::fs::write(path, new)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unity_float_only_for_the_games_keys() {
        let v = serde_json::json!({"options": [{"key": "ui", "min": 100, "max": 200, "step": 5,
            "unity_float": {"under": "Software\\IronGate", "name": "GuiScale_h1", "divide": 100}}]});
        let o = &parse(&v).options[0];
        let keys = ["SOFTWARE\\IronGate\\Valheim", "SOFTWARE\\IronGate\\Valheim", "Software\\Wine\\X11 Driver", "SOFTWARE\\IronGate\\P2"];
        let (hits, name, data) = o.unity_float("115", &keys).unwrap();
        assert_eq!((hits, name.as_str()), (vec![keys[0], keys[3]], "GuiScale_h1"));
        assert_eq!(data, "hex(4):00,00,00,60,66,66,f2,3f");
        assert!(o.unity_float("117", &keys).is_none());
    }

    #[test]
    fn text_edit_between_two_marks() {
        let v = serde_json::json!({"program_files": [{"file": "config.yml", "after": "address: ", "until": ":", "value": "{lan_ip}"}, {"file": ""}]});
        let e = parse(&v).program_files;
        assert_eq!(e.len(), 1);
        let old = "- port: 5058\r\n  external_address: 26.1.2.3:5058\r\n      address: 26.1.2.3:4533\n  address: 0.0.0.0\nlast address: a:1";
        let new = "- port: 5058\r\n  external_address: 10.0.0.5:5058\r\n      address: 10.0.0.5:4533\n  address: 0.0.0.0\nlast address: 10.0.0.5:1";
        assert_eq!(e[0].change(old, "10.0.0.5"), (new.to_string(), 3));
        assert_eq!(e[0].change(new, "10.0.0.5"), (new.to_string(), 3));
        assert!(lan_ip().parse::<std::net::Ipv4Addr>().is_ok());
    }

    #[test]
    fn widescreen_only_where_it_fits() {
        let d = std::env::temp_dir().join(format!("lc-wide-{}", std::process::id()));
        for s in ["orig/D", "p1/D"] {
            std::fs::create_dir_all(d.join(s)).unwrap();
        }
        let (orig, inst) = (d.join("orig"), d.join("p1"));
        let old = [&[1u8, 2][..], &[0x39, 0x8e, 0xe3, 0x3f], &[3]].concat();
        let put = |data: &[u8]| {
            std::fs::write(orig.join("D/a.dll"), data).unwrap();
            std::fs::write(inst.join("D/a.dll"), data).unwrap();
        };
        let got = || std::fs::read(inst.join("D/a.dll")).unwrap();
        let a = parse(&serde_json::json!({"widescreen": {"file": "D/a.dll", "unless": "11 11 19 40", "option": {"Pillar": "Yes"}}}));
        assert_eq!(a.copy, ["D/a.dll"]);
        let (w, yes) = (a.widescreen.unwrap(), serde_json::json!({"Pillar": "Yes"}));
        put(&old);
        for (o, x, y) in [(&yes, 960.0, 1080.0), (&yes, 1920.0, 1080.0), (&serde_json::json!({"Pillar": "No"}), 1920.0, 540.0)] {
            assert!(w.apply(&orig, &inst, o, x, y).unwrap().is_none());
            assert_eq!(got(), old);
        }
        assert!(w.apply(&orig, &inst, &yes, 1920.0, 540.0).unwrap().unwrap().contains("1 place"));
        assert_eq!(got(), [1, 2, 0x39, 0x8e, 0x63, 0x40, 3]);
        assert_eq!(std::fs::read(orig.join("D/a.dll")).unwrap(), old);
        // The newer game version.
        let new = [&old[..], &[0x11, 0x11, 0x19, 0x40]].concat();
        put(&new);
        assert!(w.apply(&orig, &inst, &yes, 1920.0, 540.0).unwrap().is_none());
        assert_eq!(got(), new);
        // A link to the real install is never written through.
        std::fs::remove_file(inst.join("D/a.dll")).unwrap();
        put_link(&orig.join("D/a.dll"), &inst.join("D/a.dll"));
        std::fs::write(orig.join("D/a.dll"), &old).unwrap();
        w.apply(&orig, &inst, &yes, 1920.0, 540.0).unwrap();
        assert_eq!(std::fs::read(orig.join("D/a.dll")).unwrap(), old);
        std::fs::remove_dir_all(d).ok();
    }

    fn put_link(to: &Path, at: &Path) {
        std::os::unix::fs::symlink(to, at).unwrap();
    }

    #[test]
    fn option_edits_ini_inside_the_prefix_only() {
        let d = std::env::temp_dir().join(format!("lc-addon-{}", std::process::id()));
        std::fs::create_dir_all(d.join("c/docs/77")).unwrap();
        let f = d.join("c/docs/77/client.ini");
        std::fs::write(&f, "[MISC]\na = 1\n[GRAPHICS]\nHUDSize = 10\n[audio]\nx = 2\n").unwrap();
        std::fs::write(d.join("outside.ini"), "[g]\n").unwrap();
        std::os::unix::fs::symlink(d.join("outside.ini"), d.join("c/link.ini")).unwrap();
        let v = serde_json::json!({"options": [{"key": "ui", "min": 0, "max": 25, "start": 15, "args": "-ui {value}",
            "ini": {"file": "docs/*/client.ini", "section": "graphics", "keys": ["HUDSize", "Craft"]}}]});
        let o = &parse(&v).options[0];
        assert_eq!(o.values[o.start], "15");
        assert_eq!(o.apply(&d.join("c"), "16").unwrap().0, "-ui 16");
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "[MISC]\na = 1\n[GRAPHICS]\nHUDSize = 16\nCraft = 16\n[audio]\nx = 2\n");
        assert!(o.apply(&d.join("c"), "99").is_err());
        assert!(find(&d.join("c"), "../outside.ini").is_err());
        assert!(find(&d.join("c"), "link.ini").unwrap().is_empty());
        std::fs::remove_dir_all(d).ok();
    }
}
