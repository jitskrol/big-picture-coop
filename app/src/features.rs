// SPDX-License-Identifier: GPL-3.0-or-later
//! Which Nucleus handler features big-picture-coop maps to Linux, which it does not need, and which it
//! does not support yet. Printed before every launch, and by `big-picture-coop inspect`.

use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Status {
    Mapped,
    NotNeeded,
    Unsupported,
    Unknown,
}

impl Status {
    pub fn title(self) -> &'static str {
        match self {
            Status::Mapped => "Mapped to Linux",
            Status::NotNeeded => "Not needed on Linux (ignored)",
            Status::Unsupported => "Not supported yet (ignored)",
            Status::Unknown => "Unknown to big-picture-coop (ignored)",
        }
    }
}

/// (Game property, status, how big-picture-coop handles it). Matched exactly, or as a prefix when the
/// name ends with '*'.
const TABLE: &[(&str, Status, &str)] = &[
    // Identity and files
    ("GameName", Status::Mapped, "shown in the launch summary"),
    ("GUID", Status::Mapped, "names the player data folder"),
    ("Description", Status::Mapped, "shown before launch"),
    ("ExecutableName", Status::Mapped, "the program each player runs; found in any folder of the Steam install"),
    ("ExecutableNames", Status::Unsupported, "only ExecutableName is used"),
    ("BinariesFolder", Status::Mapped, "folder of the program inside the game folder"),
    ("SteamID", Status::Mapped, "finds the game in your Steam libraries"),
    ("MaxPlayers", Status::Mapped, "upper limit for --players"),
    ("MaxPlayersOneMonitor", Status::Mapped, "upper limit for --players"),
    ("Play", Status::Mapped, "run for every player before it starts"),
    ("AddOption()", Status::Mapped, "handler options, set with --option key=value"),
    ("StartArguments", Status::Mapped, "passed to the game"),
    ("ExecutableContext", Status::NotNeeded, "Windows-only process context"),
    // Game folder per player
    ("SymlinkGame", Status::Mapped, "each player gets a linked copy of the game"),
    ("SymlinkFolders", Status::Mapped, "whole folders linked where allowed"),
    ("SymlinkExe", Status::Mapped, "program linked, or copied when false"),
    ("DirSymlinkExclusions", Status::Mapped, "these folders are real, their files linked"),
    ("FileSymlinkExclusions", Status::Mapped, "these files are left out of the copy"),
    ("FileSymlinkCopyInstead", Status::Mapped, "these files are copied, not linked"),
    ("DirSymlinkCopyInstead", Status::Mapped, "these folders are copied, not linked"),
    ("DirSymlinkCopyInsteadIncludeSubFolders", Status::Mapped, "copied folders include subfolders"),
    ("DirExclusions", Status::Mapped, "these folders are left out"),
    ("KeepSymLinkOnExit", Status::NotNeeded, "the copy is rebuilt on every launch"),
    ("HardcopyGame", Status::Unsupported, "a linked copy is used instead"),
    // Steam emulation
    ("UseGoldberg", Status::Mapped, "Goldberg (gbe_fork) steam_api dll and a Steam identity per player"),
    ("GoldbergExperimental", Status::Mapped, "the gbe_fork dll is used either way"),
    ("GoldbergNoLocalSave", Status::NotNeeded, "Goldberg settings stay in the player's game folder"),
    ("GoldbergNoWarning", Status::NotNeeded, "no Goldberg warning to show"),
    ("GoldbergIgnoreSteamAppId", Status::Unsupported, "steam_appid.txt is always written"),
    ("GoldbergLobbyConnect", Status::Unsupported, "lobby connect is not available"),
    ("GoldbergExperimentalSteamClient", Status::Unsupported, "steamclient emulation is not available"),
    ("UseGoldbergNoOGSteamDlls", Status::Unsupported, ""),
    ("CustomSteamApiDllPath", Status::Unsupported, "steam_api dlls are found automatically"),
    ("CreateSteamAppIdByExe", Status::Mapped, "steam_appid.txt next to the program"),
    ("UseNemirtingasEpicEmu", Status::Unsupported, "Epic emulator"),
    ("UseSteamless", Status::Unsupported, "Steamless DRM removal"),
    ("SteamlessPatch", Status::Unsupported, "Steamless DRM removal"),
    ("SteamlessArgs", Status::Unsupported, "Steamless DRM removal"),
    ("SteamlessTiming", Status::Unsupported, "Steamless DRM removal"),
    // Separation between players: done by one Proton prefix per player
    ("KillMutex", Status::NotNeeded, "each player has its own Proton prefix (own wineserver)"),
    ("KillMutexType", Status::NotNeeded, "each player has its own Proton prefix"),
    ("PartialMutexSearch", Status::NotNeeded, "each player has its own Proton prefix"),
    ("UserProfileSavePath", Status::NotNeeded, "each player has its own Proton prefix"),
    ("UserProfileSavePathNoCopy", Status::NotNeeded, "each player has its own Proton prefix"),
    ("UserProfileConfigPath", Status::NotNeeded, "each player has its own Proton prefix"),
    ("UserProfileConfigPathNoCopy", Status::NotNeeded, "each player has its own Proton prefix"),
    ("DocumentsSavePath", Status::NotNeeded, "each player has its own Proton prefix"),
    ("DocumentsSavePathNoCopy", Status::NotNeeded, "each player has its own Proton prefix"),
    ("DocumentsConfigPath", Status::NotNeeded, "each player has its own Proton prefix"),
    ("DocumentsConfigPathNoCopy", Status::NotNeeded, "each player has its own Proton prefix"),
    ("UseNucleusEnvironment", Status::NotNeeded, "each player has its own Proton prefix"),
    ("LaunchAsDifferentUsers", Status::NotNeeded, "each player has its own Proton prefix"),
    ("BackupFolders", Status::NotNeeded, "nothing outside the player folders is changed"),
    ("RequiresAdmin", Status::NotNeeded, ""),
    ("DPIHandling", Status::NotNeeded, ""),
    // Input: each player's sandbox only shows that player's controller
    ("Hook.*", Status::NotNeeded, "input is split by the sandbox (one controller per player)"),
    ("ProtoInput.*", Status::NotNeeded, "input is split by the sandbox (one controller per player)"),
    ("XInputPlusDll", Status::NotNeeded, "input is split by the sandbox"),
    ("XInputPlusOldDll", Status::NotNeeded, "input is split by the sandbox"),
    ("UseDInputBlocker", Status::NotNeeded, "input is split by the sandbox"),
    ("UseDevReorder", Status::NotNeeded, "input is split by the sandbox"),
    ("InjectHookXinput", Status::NotNeeded, "input is split by the sandbox"),
    ("UseDI8CoopLvlUnlocker", Status::NotNeeded, ""),
    ("Hook*", Status::NotNeeded, "old input hooks: input is split by the sandbox"),
    ("SendNormalMouseInput", Status::NotNeeded, "old input option"),
    ("SendNormalKeyboardInput", Status::NotNeeded, "old input option"),
    ("SendScrollWheel", Status::NotNeeded, "old input option"),
    ("ForwardRawKeyboardInput", Status::NotNeeded, "old input option"),
    ("ForwardRawMouseInput", Status::NotNeeded, "old input option"),
    ("DrawFakeMouseCursor", Status::NotNeeded, "old input option"),
    ("SupportsMultipleKeyboardsAndMice", Status::Unsupported, "keyboards and mice per player: controllers only for now"),
    ("SupportsKeyboard", Status::Unsupported, "keyboard players: controllers only for now"),
    ("LockInputAtStart", Status::NotNeeded, "keyboard/mouse locking"),
    ("LockInputSuspendsExplorer", Status::NotNeeded, "keyboard/mouse locking"),
    ("LockInputToggleKey", Status::NotNeeded, "keyboard/mouse locking"),
    ("ToggleUnfocusOnInputsLock", Status::NotNeeded, "keyboard/mouse locking"),
    ("HideCursor", Status::NotNeeded, ""),
    // Focus and windows: placement is done by big-picture-coop (coop-wm.py or gamescope)
    ("FakeFocus", Status::NotNeeded, "games keep reading their controller without focus"),
    ("FakeFocusInterval", Status::NotNeeded, "games keep reading their controller without focus"),
    ("SendFakeFocusMsg", Status::NotNeeded, "games keep reading their controller without focus"),
    ("SetForegroundWindowElsewhere", Status::NotNeeded, "window focus"),
    ("PreventWindowDeactivation", Status::NotNeeded, "window focus"),
    ("ResetWindows", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("RefreshWindowAfterStart", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("SetWindowHook", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("SetWindowHookStart", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("SetTopMostAtEnd", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("NotTopMost", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("HideTaskbar", Status::NotNeeded, "the taskbar is always hidden by a backdrop"),
    ("DontRemoveBorders", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("DontReposition", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("DontResize", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("IgnoreWindowBorderCheck", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("WindowStyleValues", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("ExtWindowStyleValues", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("WindowStyleEndChanges", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("HasDynamicWindowTitle", Status::NotNeeded, "windows are found by process, not title"),
    ("SupportsPositioning", Status::NotNeeded, "windows are placed by big-picture-coop"),
    ("HandlerInterval", Status::NotNeeded, "Nucleus timer"),
    ("PauseBetweenStarts", Status::Mapped, "wait between starting players"),
    ("PauseBetweenProcessGrab", Status::NotNeeded, "Nucleus process tracking"),
    ("PauseBetweenContextAndLaunch", Status::Mapped, "wait after Play() before starting"),
    ("ForceProcessPick", Status::NotNeeded, "Nucleus process tracking"),
    ("KillProcessesOnClose", Status::NotNeeded, "each player's processes and the programs the handler started are stopped together"),
    // Launch flow
    ("LauncherExe", Status::Mapped, "started in place of the game, which it then starts"),
    ("LauncherExeIgnoreFileCheck", Status::NotNeeded, "the launcher is looked for when the player's files are ready"),
    ("LauncherTitle", Status::NotNeeded, "windows are found by process, not title"),
    ("RunLauncherAndExe", Status::Unsupported, "only the launcher is started"),
    ("ThirdPartyLaunch", Status::Unsupported, ""),
    ("IgnoreThirdPartyPrompt", Status::Unsupported, ""),
    ("ExecutableToLaunch", Status::Mapped, "started in place of ExecutableName"),
    ("PromptBetweenInstances", Status::Unsupported, "prompts between players"),
    ("PromptAfterFirstInstance", Status::Unsupported, "prompts between players"),
    ("PromptProcessChangesAtEnd", Status::Unsupported, ""),
    ("ProcessChangesAtEnd", Status::Unsupported, ""),
    ("PlayersPerInstance", Status::Unsupported, "native split screen inside one game"),
    ("UseForceBindIP", Status::Unsupported, "one network address per player"),
    ("ForceBindIPNoDummy", Status::Unsupported, "one network address per player"),
    ("SDLPaths", Status::Unsupported, ""),
];

pub fn classify(key: &str) -> (Status, &'static str) {
    let mut best: Option<(usize, Status, &'static str)> = None;
    for (k, s, note) in TABLE {
        let hit = if let Some(p) = k.strip_suffix('*') { key.starts_with(p) } else { *k == key };
        if hit {
            let len = k.len();
            if best.map(|b| len > b.0).unwrap_or(true) {
                best = Some((len, *s, note));
            }
        }
    }
    best.map(|b| (b.1, b.2)).unwrap_or((Status::Unknown, ""))
}

/// Is a property value "on"? false, 0, "" and [] count as off.
pub fn is_on(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

/// Print the mapped / not needed / unsupported groups for the properties a handler set.
pub fn print_summary(game: &Value, set_keys: &[String], ctx_used: &[String], ctx_unknown: &[String],
                     sys_used: &[String], notes: &[String]) {
    let lookup = |k: &str| -> Value {
        let mut v = game;
        for part in k.split('.') {
            v = &v[part];
        }
        v.clone()
    };
    let mut groups: BTreeMap<Status, Vec<String>> = BTreeMap::new();
    let mut off = 0;
    for k in set_keys {
        if k == "Play" || k == "Hook" || k == "ProtoInput" {
            if k == "Play" {
                groups.entry(Status::Mapped).or_default().push("Play: run for every player before it starts".into());
            }
            continue;
        }
        let v = lookup(k);
        if k != "AddOption()" && !is_on(&v) {
            off += 1;
            continue;
        }
        let (s, note) = classify(k);
        let mut shown = match &v {
            Value::Null => String::new(),
            other => other.to_string(),
        };
        if shown.chars().count() > 60 {
            shown = format!("{}...", shown.chars().take(57).collect::<String>());
        }
        let line = if k == "AddOption()" || shown.is_empty() { k.clone() } else { format!("{k} = {shown}") };
        groups.entry(s).or_default().push(if note.is_empty() { line } else { format!("{line}: {note}") });
    }
    if !ctx_unknown.is_empty() {
        groups.entry(Status::Unsupported).or_default().push(format!(
            "Context.{} (called by the handler, does nothing here)",
            ctx_unknown.join(", Context.")
        ));
    }
    println!("Handler features:");
    for (s, lines) in &groups {
        println!("  {} ({}):", s.title(), lines.len());
        // Collapse the long lists of input hooks into one line each.
        let mut hooks = (0, 0);
        for l in lines {
            if *s == Status::NotNeeded && l.starts_with("Hook") {
                hooks.0 += 1;
                continue;
            }
            if *s == Status::NotNeeded && l.starts_with("ProtoInput.") {
                hooks.1 += 1;
                continue;
            }
            println!("    - {l}");
        }
        if hooks.0 > 0 {
            println!("    - {} Hook settings: input is split by the sandbox (one controller per player)", hooks.0);
        }
        if hooks.1 > 0 {
            println!("    - {} ProtoInput settings: input is split by the sandbox (one controller per player)", hooks.1);
        }
    }
    if !ctx_used.is_empty() {
        println!("  Context used by Play(), all emulated: {}", ctx_used.join(", "));
    }
    if !sys_used.is_empty() {
        println!("  .NET calls used by Play(), all emulated: System.{}", sys_used.join(", System."));
    }
    if off > 0 {
        println!("  ({off} more settings are set to false/0/empty and change nothing)");
    }
    for n in notes {
        println!("  Note: {n}");
    }
}
