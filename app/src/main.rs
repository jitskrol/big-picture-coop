// SPDX-License-Identifier: GPL-3.0-or-later
//! big-picture-coop: local split-screen co-op on Linux, driven by Nucleus Co-op handlers.

mod addon;
mod engine;
mod features;
mod fsguard;
mod gfx;
mod handler;
mod instance;
mod launch;
mod layout;
mod osk;
mod padinput;
mod pads;
mod programs;
mod sdl;
mod steam;
mod ui;
mod vpad;
mod xml;

use std::path::PathBuf;

const USAGE: &str = "\
Big Picture Co-Op: local split-screen co-op on Linux and the Steam Deck, using Nucleus Co-op handlers

Usage:
  big-picture-coop ui                        the full-screen menu, for a controller, keyboard or mouse
  big-picture-coop install PACKAGE.nc        unpack a handler package from hub.splitscreen.me
  big-picture-coop list                      installed handlers
  big-picture-coop inspect HANDLER           what the handler asks for and what big-picture-coop maps
  big-picture-coop play HANDLER [options]    start the game for every player
  big-picture-coop pads                      the controllers big-picture-coop can see

Handlers: put the .nc files from hub.splitscreen.me in ~/.local/share/big-picture-coop/handlers.
HANDLER is a handler.js file, a folder holding one, or (part of) an installed handler's name.

Play options:
  --players N        number of players (default 2)
  --pads LIST        controllers in player order: event nodes or parts of their names,
                     e.g. 360,wireless or event18,event21 (default: automatic); none = no controller
  --layout NAME      full, side-by-side, top-bottom, 3-left, 3-right, 4-grid, and with two monitors
                     2-screens, 4-screens-side-by-side, 4-screens-top-bottom
  --proton DIR       Proton folder to use (default: newest stable one installed)
  --goldberg FILE    64-bit gbe_fork steam_api64.dll (default: ~/.local/share/big-picture-coop/goldberg/)
  --option KEY=VALUE set a handler option (see inspect)
  --online           let the game reach the internet (default: offline when Goldberg is used)
  --screen MODE      what each player's game sees as its screen:
                       xephyr        a nested X server the size of the player's area
                                     (default on an X11 desktop when Xephyr is installed)
                       wine-desktop  a Wine desktop the size of the player's area
                       gamescope     a gamescope the size of the player's area
                       shared        the real screen; windows are moved and trimmed
  --set KEY=VALUE    an option of the game's Linux add-on (see inspect)
  --ui-scale N       the same as --set ui_scale=N (Don't Starve Together: HUD and crafting menu size)
  --args \"...\"       extra launch arguments for the game
  --keyboard-button B  hold these for the on-screen keyboard: l3+r3 (both sticks
                     pressed, default), select+x, select+y, select+a, select+b or off
  --keyboard-place P where that keyboard appears: own (the player's own area,
                     default), full (the width of the monitor) or other (another monitor,
                     or over another player)
  --yes              accept the handler's own Windows files without asking
  --dry-run          prepare everything and print the commands, start nothing
  -v, --verbose      show every file operation of the handler

Hold Select+Start for 2 seconds, or press Ctrl+Q, to close every player.
";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("Error: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    handler::migrate_old_data();
    let cmd = args.first().map(String::as_str).unwrap_or("help");
    let rest = &args[args.len().min(1)..];
    match cmd {
        "install" => {
            let pkg = rest.first().ok_or("install: which package?")?;
            let dir = handler::install(&PathBuf::from(pkg))?;
            let h = handler::Handler::load(&dir.join("handler.js"), false)?;
            println!("Installed {} as {}", h.name(), dir.display());
            Ok(())
        }
        "ui" => ui::run(rest),
        "keyboard" => osk::run(rest), // started by vpad.rs
        "list" => {
            let (all, problems) = handler::scan();
            for h in &all {
                println!("{}  ({})", h.name(), h.js.parent().unwrap_or(&h.js).display());
            }
            for p in &problems {
                println!("Skipped: {p}");
            }
            if all.is_empty() {
                println!("No handlers found. Put .nc files from hub.splitscreen.me in: {}", handler::drop_dirs().first().unwrap_or(&handler::handlers_dir()).display());
            }
            Ok(())
        }
        "pads" => {
            let all = pads::list();
            if all.is_empty() {
                println!("No controllers found.");
            }
            for p in all {
                println!("{}  {}{}", p.event, p.name, if p.steam_virtual { "  (Steam virtual pad)" } else { "" });
            }
            Ok(())
        }
        "inspect" => {
            let js = handler::resolve(rest.first().ok_or("inspect: which handler?")?)?;
            let h = handler::Handler::load(&js, false)?;
            inspect(&h)
        }
        "play" => {
            let mut o = launch::Opts {
                players: 2,
                pads: None,
                proton: None,
                goldberg: None,
                options: vec![],
                online: false,
                yes: false,
                dry_run: false,
                verbose: false,
                screen: launch::Screen::Auto,
                inner: false,
                layout: None,
                set: vec![],
                args: String::new(),
                keyboard: vpad::KEYBOARD_BUTTONS[0].2,
                keyboard_place: osk::PLACES[0].2,
            };
            let mut target = None;
            let mut it = rest.iter();
            while let Some(a) = it.next() {
                let mut val = || it.next().cloned().ok_or(format!("{a} needs a value"));
                match a.as_str() {
                    "--players" => o.players = val()?.parse().map_err(|_| "--players needs a number")?,
                    "--pads" => o.pads = Some(val()?),
                    "--proton" => o.proton = Some(PathBuf::from(val()?)),
                    "--goldberg" => o.goldberg = Some(PathBuf::from(val()?)),
                    "--option" => {
                        let v = val()?;
                        let (k, x) = v.split_once('=').ok_or("--option needs KEY=VALUE")?;
                        o.options.push((k.to_string(), x.to_string()));
                    }
                    "--online" => o.online = true,
                    "--screen" => {
                        o.screen = match val()?.as_str() {
                            "gamescope" => launch::Screen::Gamescope,
                            "wine-desktop" => launch::Screen::WineDesktop,
                            "xephyr" => launch::Screen::Xephyr,
                            "shared" => launch::Screen::Shared,
                            "auto" => launch::Screen::Auto,
                            v => return Err(format!("--screen: unknown value {v}")),
                        }
                    }
                    "--ui-scale" => o.set.push(("ui_scale".into(), val()?)),
                    "--set" => {
                        let v = val()?;
                        let (k, x) = v.split_once('=').ok_or("--set needs KEY=VALUE")?;
                        o.set.push((k.to_string(), x.to_string()));
                    }
                    "--args" => o.args = val()?,
                    "--keyboard-button" => {
                        let v = val()?.to_lowercase();
                        o.keyboard = vpad::KEYBOARD_BUTTONS.iter().find(|k| k.0 == v).ok_or(format!("--keyboard-button: unknown value {v}"))?.2;
                    }
                    "--keyboard-place" => {
                        let v = val()?.to_lowercase();
                        o.keyboard_place = osk::PLACES.iter().find(|k| k.0 == v).ok_or(format!("--keyboard-place: unknown value {v}"))?.2;
                    }
                    "--layout" => {
                        let v = val()?;
                        o.players = layout::by_id(&v)?.players();
                        o.layout = Some(v);
                    }
                    "--yes" => o.yes = true,
                    "--inner" => o.inner = true,
                    "--dry-run" => o.dry_run = true,
                    "-v" | "--verbose" => o.verbose = true,
                    s if s.starts_with('-') => return Err(format!("unknown option {s}")),
                    s => target = Some(s.to_string()),
                }
            }
            let js = handler::resolve(&target.ok_or("play: which handler?")?)?;
            if !o.inner && launch::needs_nested_kwin() {
                return launch::run_nested(args, o.dry_run);
            }
            let h = handler::Handler::load(&js, o.verbose)?;
            launch::play(&h, &o)
        }
        "help" | "-h" | "--help" => {
            print!("{USAGE}");
            Ok(())
        }
        other => Err(format!("unknown command {other}\n\n{USAGE}")),
    }
}

fn inspect(h: &handler::Handler) -> Result<(), String> {
    let g = &h.game;
    println!("{}  (handler {}, by {})", h.name(), h.id(), h.hub["Maintainer"]["Name"].as_str().unwrap_or("?"));
    println!("File: {}", h.js.display());
    let bin = g["BinariesFolder"].as_str().unwrap_or("").replace('\\', "/");
    let exe = g["ExecutableName"].as_str().unwrap_or("?");
    println!("Steam app: {}   program: {}", g["SteamID"], if bin.is_empty() { exe.to_string() } else { format!("{bin}/{exe}") });
    if let Some(d) = g["Description"].as_str() {
        println!("Handler notes: {d}");
    }
    let opts = h.engine.eval_json("__options()")?;
    for op in opts.as_array().cloned().unwrap_or_default() {
        println!("Option {} = {}  ({}) choices: {}", op["Key"].as_str().unwrap_or(""), op["Default"], op["Name"].as_str().unwrap_or(""), op["List"]);
    }
    let addon = h.appid().map(|a| addon::load(&a)).unwrap_or_default();
    if let Some(t) = &addon.tip {
        println!("Big Picture Co-Op tip: {t}");
    }
    for op in &addon.options {
        println!("Add-on option {} ({}), {} to {}: {}", op.key, op.label, op.values[0], op.values[op.values.len() - 1], op.help);
    }
    let bins = h.shipped_binaries();
    if !bins.is_empty() {
        println!("Ships {} file(s) that run with the game (asked before the first launch):", bins.len());
        for b in bins {
            println!("  {}", b.strip_prefix(&h.script_folder).unwrap_or(&b).display());
        }
    }
    // Which Context members Play() mentions, and which of those big-picture-coop lacks.
    let src = std::fs::read_to_string(&h.js).unwrap_or_default();
    let known = h.engine.eval_json("JSON.stringify(Object.keys(__makeContext({Width:1,Height:1,UserRoot:''})))")?;
    let known: Vec<String> = known.as_array().unwrap().iter().filter_map(|v| v.as_str().map(String::from)).collect();
    let mut used = std::collections::BTreeSet::new();
    let mut rest = src.as_str();
    while let Some(i) = rest.find("Context.") {
        rest = &rest[i + 8..];
        let name: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
        if !name.is_empty() {
            used.insert(name);
        }
    }
    // Names the script assigns itself (Context.filePath = ...) are the handler's own scratch values.
    let assigned = |n: &str| src.contains(&format!("Context.{n} =")) || src.contains(&format!("Context.{n}="));
    let (ok, missing): (Vec<String>, Vec<String>) =
        used.into_iter().filter(|n| !assigned(n) || known.contains(n)).partition(|n| known.contains(n));
    println!();
    let mut notes = vec![];
    if !missing.is_empty() {
        notes.push(format!("Context.{} mentioned in the script but not emulated (handlers may also set their own)", missing.join(", Context.")));
    }
    features::print_summary(g, &h.set_keys, &ok, &[], &[], &notes);
    Ok(())
}
