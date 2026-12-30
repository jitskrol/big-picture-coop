// SPDX-License-Identifier: GPL-3.0-or-later
// The Nucleus Co-op handler API, emulated for Linux.
//
// A Nucleus handler is JavaScript written for Jint on Windows. It sets properties on a global
// `Game` object, and Nucleus calls `Game.Play()` once per player with a `Context` describing that
// player. Handlers also call some .NET classes directly (System.IO.File, Path, ...).
//
// Everything here is plain JavaScript on top of one native function, __host(op, json), that
// big-picture-coop provides for file access. Paths from handlers use Windows backslashes; __lx() turns
// them into Linux paths (C:\ is the player's Proton prefix, Z:\ is /).
//
// The emulation records what a handler uses, so big-picture-coop can show which features are mapped to
// Linux and which are ignored (see __report()).

"use strict";

var __rec = { gameSet: {}, contextUsed: {}, contextUnknown: {}, systemUsed: {}, notes: [] };
var __drive_c = ""; // set per player

function __call(op, args) {
  var r = __host(op, JSON.stringify(args === undefined ? null : args));
  return r === "" ? undefined : JSON.parse(r);
}

function __lx(p) {
  if (p === undefined || p === null) return p;
  p = String(p).replace(/\\/g, "/");
  var m = /^([A-Za-z]):(\/|$)(.*)$/.exec(p);
  if (m) {
    var d = m[1].toUpperCase();
    if (d === "Z") p = "/" + m[3];
    else if (d === "C" && __drive_c) p = __drive_c + "/" + m[3];
  }
  return p.replace(/\/{2,}/g, "/");
}

var console = {
  log: function () { __call("log", Array.prototype.slice.call(arguments).join(" ")); },
};
console.warn = console.log;
console.error = console.log;

// ---- Hub (handler metadata) ------------------------------------------------------------------
var Hub = { Handler: {}, Maintainer: {} };

// ---- Game: a recording object, like Nucleus' GenericGameInfo --------------------------------
function __recording(target, prefix) {
  return new Proxy(target, {
    set: function (t, k, v) {
      t[k] = v;
      if (typeof k === "string") __rec.gameSet[prefix + k] = true;
      return true;
    },
  });
}

var __gameOptions = [];
var __game = {
  Hook: __recording({}, "Hook."),
  ProtoInput: __recording({}, "ProtoInput."),
  AddOption: function (name, description, key, value, defaultValue) {
    __rec.gameSet["AddOption()"] = true;
    var list = Array.isArray(value) ? value.slice() : null;
    var def = defaultValue !== undefined ? defaultValue : list ? list[0] : value;
    __gameOptions.push({ Name: name, Description: description, Key: key, List: list, Default: def });
  },
};
var Game = __recording(__game, "");

// ---- Nucleus enums and helper classes ---------------------------------------------------------
var Nucleus = {
  Folder: { Documents: "Documents", MainGameFolder: "MainGameFolder", InstancedGameFolder: "InstancedGameFolder" },
  SaveType: { INI: "INI", CFG: "CFG", SCR: "SCR" },
  SearchType: { StartsWith: "StartsWith", Contains: "Contains", Full: "Full" },
  RegType: { String: "String", DWord: "DWord", QWord: "QWord", Binary: "Binary", MultiString: "MultiString", ExpandString: "ExpandString" },
  DPIHandling: { True: "True", Scaled: "Scaled", InvScaled: "InvScaled" },
  IniSaveInfo: function (section, key, value) {
    this.Section = section; this.Key = key; this.Value = value;
  },
  CfgSaveInfo: function (section, key, value) {
    this.Section = section; this.Key = key; this.Value = value;
  },
};

// ---- .NET classes handlers call directly ------------------------------------------------------
function __sys(name, fn) {
  return function () {
    __rec.systemUsed[name] = true;
    return fn.apply(null, arguments);
  };
}
var System = {
  IO: {
    Path: {
      Combine: __sys("IO.Path.Combine", function () {
        var out = "";
        for (var i = 0; i < arguments.length; i++) {
          var a = String(arguments[i]);
          if (/^([A-Za-z]:)?[\\\/]/.test(a)) out = a;
          else out = out === "" ? a : out.replace(/[\\\/]+$/, "") + "\\" + a;
        }
        return out;
      }),
      GetFileName: __sys("IO.Path.GetFileName", function (p) { return String(p).split(/[\\\/]/).pop(); }),
      GetDirectoryName: __sys("IO.Path.GetDirectoryName", function (p) {
        return String(p).replace(/[\\\/][^\\\/]*$/, "");
      }),
      GetFileNameWithoutExtension: __sys("IO.Path.GetFileNameWithoutExtension", function (p) {
        return String(p).split(/[\\\/]/).pop().replace(/\.[^.]*$/, "");
      }),
    },
    File: {
      Exists: __sys("IO.File.Exists", function (p) { return __call("exists", __lx(p)) === "file"; }),
      Copy: __sys("IO.File.Copy", function (s, d, overwrite) { __call("copy", [__lx(s), __lx(d), !!overwrite]); }),
      Delete: __sys("IO.File.Delete", function (p) { __call("delete", __lx(p)); }),
      Move: __sys("IO.File.Move", function (s, d) { __call("copy", [__lx(s), __lx(d), false]); __call("delete", __lx(s)); }),
      ReadAllText: __sys("IO.File.ReadAllText", function (p) { return __call("read", __lx(p)); }),
      ReadAllLines: __sys("IO.File.ReadAllLines", function (p) { return __splitLines(__call("read", __lx(p)) || ""); }),
      WriteAllText: __sys("IO.File.WriteAllText", function (p, t) { __call("write", [__lx(p), String(t)]); }),
      WriteAllLines: __sys("IO.File.WriteAllLines", function (p, l) { __call("write", [__lx(p), __joinLines(l)]); }),
      GetAttributes: __sys("IO.File.GetAttributes", function () { return 0; }),
      SetAttributes: __sys("IO.File.SetAttributes", function () {}),
    },
    FileAttributes: { ReadOnly: 1, Normal: 128 },
    Directory: {
      Exists: __sys("IO.Directory.Exists", function (p) { return __call("exists", __lx(p)) === "dir"; }),
      CreateDirectory: __sys("IO.Directory.CreateDirectory", function (p) { __call("mkdir", __lx(p)); }),
      Delete: __sys("IO.Directory.Delete", function (p) { __call("rmdir", __lx(p)); }),
      GetFiles: __sys("IO.Directory.GetFiles", function (p) { return __call("list", [__lx(p), "file"]); }),
      GetDirectories: __sys("IO.Directory.GetDirectories", function (p) { return __call("list", [__lx(p), "dir"]); }),
    },
  },
  Threading: {
    Thread: { Sleep: __sys("Threading.Thread.Sleep", function (ms) { __call("sleep", ms | 0); }) },
  },
};
function importNamespace(name) {
  if (name === "Nucleus.Gaming") return Nucleus;
  var o = { System: System };
  name.split(".").forEach(function (p) { o = o ? o[p] : undefined; });
  return o || {};
}

// ---- byte helpers ---------------------------------------------------------------------------
function __bytes(v) {
  if (typeof v === "string") {
    var u = unescape(encodeURIComponent(v)), out = [];
    for (var i = 0; i < u.length; i++) out.push(u.charCodeAt(i));
    return out;
  }
  return Array.prototype.slice.call(v).map(function (b) { return Number(b) & 255; });
}
function __hex(s) {
  return String(s).trim().split(/\s+/).filter(function (t) { return t !== ""; }).map(function (t) { return parseInt(t, 16) & 255; });
}

// ---- text helpers ---------------------------------------------------------------------------
function __splitLines(t) {
  var l = String(t).split(/\r?\n/);
  if (l.length > 0 && l[l.length - 1] === "") l.pop();
  return l;
}
function __joinLines(lines) {
  // File.WriteAllLines on Windows: CRLF after every line.
  return Array.prototype.map.call(lines, String).map(function (s) { return s + "\r\n"; }).join("");
}
function __hasCRLF(t) { return /\r\n/.test(t); }

function __iniSet(text, section, key, value) {
  var crlf = text === "" || __hasCRLF(text);
  var lines = __splitLines(text);
  var spaced = lines.some(function (l) { return / = /.test(l); });
  var sec = "[" + section.toLowerCase() + "]";
  var inSec = false, secAt = -1, lastInSec = -1, done = false;
  for (var i = 0; i < lines.length && !done; i++) {
    var t = lines[i].trim();
    if (/^\[.*\]$/.test(t)) {
      inSec = t.toLowerCase() === sec;
      if (inSec) { secAt = i; lastInSec = i; }
      continue;
    }
    if (!inSec) continue;
    if (t !== "") lastInSec = i;
    var eq = lines[i].indexOf("=");
    if (eq < 0) continue;
    if (lines[i].slice(0, eq).trim().toLowerCase() === String(key).toLowerCase()) {
      var m = /^(\s*[^=]*?)(\s*=\s*)/.exec(lines[i]);
      lines[i] = m[1] + m[2] + value;
      done = true;
    }
  }
  if (!done) {
    var line = key + (spaced ? " = " : "=") + value;
    if (secAt < 0) {
      if (lines.length && lines[lines.length - 1].trim() !== "") lines.push("");
      lines.push("[" + section + "]", line);
    } else lines.splice(lastInSec + 1, 0, line);
  }
  return lines.join(crlf ? "\r\n" : "\n") + (crlf ? "\r\n" : "\n");
}

// XML settings files. "own" is the same file of the user's normal install, for a player who has none yet.
function __xml(p, path, xpath, kind, attribute, value) {
  var file = __lx(path), user = __lx(p.UserRoot) + "/";
  var own = p.SteamUser && file.indexOf(user) === 0 ? p.SteamUser + "/" + file.slice(user.length) : "";
  var note = __call("xml", [file, own, String(xpath), kind, String(attribute), String(value)]);
  if (note && __rec.notes.indexOf(note) < 0) __rec.notes.push(note);
  return !note;
}

// Context.RunAdditionalFiles. Nucleus has three forms of it:
//   (files, changeWorkingDir, seconds)
//   (files, changeWorkingDir, seconds, runAsAdmin, promptBetween)
//   (files, changeWorkingDir, customText, seconds, showFilePath, runAsAdmin, promptBetween, confirm)
function __runFiles(p, files, changeDir, a) {
  var note = function (t) { t = "RunAdditionalFiles: " + t; if (__rec.notes.indexOf(t) < 0) __rec.notes.push(t); };
  var long = typeof a[0] === "string";
  var seconds = Number(long ? a[1] : a[0]) || 0, admin = long ? a[3] : a[1], prompt = long ? a[4] || a[5] : a[2];
  if (admin) note("programs run without administrator rights");
  if (prompt) note("the handler's questions between programs are skipped");
  if (changeDir) note("programs run in their own folder, not in Nucleus' AdditionalFiles");
  Array.prototype.forEach.call(typeof files === "string" ? [files] : files, function (f) {
    var file = __call("program", [p.PlayerID, String(f)]);
    if (file && file.problem) note(file.problem);
    else if (file) __call("start", [__lx(file), Math.max(0, Math.round(seconds))]);
  });
}

// ---- Context: one per player, like Nucleus' GenericContext ------------------------------------
function __makeContext(p) {
  var used = function (name) { __rec.contextUsed[name] = true; };
  var ctx = {
    PlayerID: p.PlayerID,
    Nickname: p.Nickname,
    Width: p.Width, Height: p.Height, PosX: p.PosX, PosY: p.PosY,
    MonitorWidth: p.MonitorWidth, MonitorHeight: p.MonitorHeight,
    AspectRatioDecimal: p.Width / p.Height,
    AspectRatio: p.Width + ":" + p.Height,
    IsKeyboardPlayer: p.GamepadId < 0, // no controller: handlers then keep the keyboard controls on
    IsFullscreen: false,
    HasKeyboardPlayer: false,
    GamepadId: p.GamepadId,
    NumControllers: p.NumControllers,
    NumberOfPlayers: p.NumberOfPlayers,
    NumKeyboards: 0,
    PlayerSteamID: p.SteamID,
    SteamLang: p.SteamLang,
    EpicLang: "en",
    LocalIP: "127.0.0.1",
    StartArguments: "",
    Options: p.Options,
    RootInstallFolder: p.RootInstallFolder,
    OrigRootFolder: p.RootInstallFolder,
    RootFolder: p.InstanceFolder,
    ScriptFolder: p.ScriptFolder,
    HandlersFolder: p.HandlersFolder,
    NucleusFolder: p.NucleusFolder,
    NucleusUserRoot: p.UserRoot,
    EnvironmentPlayer: p.UserRoot + "\\", // Nucleus: ends with a backslash
    DocumentsPlayer: p.UserRoot + "\\Documents",
    UserProfileConfigPath: Game.UserProfileConfigPath || "",
    UserProfileSavePath: Game.UserProfileSavePath || "",
    DocumentsConfigPath: Game.DocumentsConfigPath || "",
    DocumentsSavePath: Game.DocumentsSavePath || "",
    Hook: Game.Hook,

    GetFolder: function (f) {
      if (f === Nucleus.Folder.Documents) return p.UserRoot + "\\Documents";
      if (f === Nucleus.Folder.MainGameFolder) return p.RootInstallFolder;
      if (f === Nucleus.Folder.InstancedGameFolder) return p.InstanceFolder;
      __rec.notes.push("GetFolder(" + f + ") is unknown");
      return p.InstanceFolder;
    },
    Wait: function (ms) { __call("sleep", ms | 0); },
    WriteTextFile: function (path, lines) { __call("write", [__lx(path), __joinLines(lines)]); },
    ModifySaveFile: function (src, dst, type, infos) {
      if (type !== Nucleus.SaveType.INI) { __rec.notes.push("ModifySaveFile type " + type + " not supported"); return; }
      var text = __call("read", __lx(src)) || "";
      infos.forEach(function (i) { text = __iniSet(text, i.Section, i.Key, String(i.Value)); });
      __call("write", [__lx(dst), text]);
    },
    FindLineNumberInTextFile: function (path, search, type) {
      var lines = __splitLines(__call("read", __lx(path)) || "");
      for (var i = 0; i < lines.length; i++) {
        var l = lines[i];
        if (type === Nucleus.SearchType.Contains ? l.indexOf(search) >= 0
            : type === Nucleus.SearchType.Full ? l === search : l.indexOf(search) === 0) return i + 1;
      }
      return -1;
    },
    ReplaceLinesInTextFile: function (path, changes) {
      var text = __call("read", __lx(path));
      if (text === null || text === undefined) return;
      var crlf = __hasCRLF(text), lines = __splitLines(text);
      Array.prototype.forEach.call(changes, function (c) {
        var bar = String(c).indexOf("|"), n = parseInt(String(c).slice(0, bar), 10);
        if (n >= 1 && n <= lines.length) lines[n - 1] = String(c).slice(bar + 1);
      });
      __call("write", [__lx(path), lines.join(crlf ? "\r\n" : "\n") + (crlf ? "\r\n" : "\n")]);
    },
    ReplacePartialLinesInTextFile: function (path, changes) {
      var text = __call("read", __lx(path));
      if (text === null || text === undefined) return;
      var crlf = __hasCRLF(text), lines = __splitLines(text);
      Array.prototype.forEach.call(changes, function (c) {
        var parts = String(c).split("|"), n = parseInt(parts[0], 10);
        if (n >= 1 && n <= lines.length) lines[n - 1] = lines[n - 1].replace(new RegExp(parts[1]), parts[2]);
      });
      __call("write", [__lx(path), lines.join(crlf ? "\r\n" : "\n") + (crlf ? "\r\n" : "\n")]);
    },
    RemoveLineInTextFile: function (path, n) {
      var text = __call("read", __lx(path));
      if (text === null || text === undefined) return;
      var crlf = __hasCRLF(text), lines = __splitLines(text);
      if (n >= 1 && n <= lines.length) lines.splice(n - 1, 1);
      __call("write", [__lx(path), lines.join(crlf ? "\r\n" : "\n") + (crlf ? "\r\n" : "\n")]);
    },
    RunAdditionalFiles: function (files, changeDir) {
      __runFiles(p, files, changeDir, Array.prototype.slice.call(arguments, 2));
    },
    CopyFolder: function (src, dst) { __call("copydir", [__lx(src), __lx(dst)]); },
    CopyScriptFolder: function (dst) { __call("copydir", [__lx(p.ScriptFolder), __lx(dst)]); },
    EditRegKey: function (base, key, name, value, type) {
      __call("reg", [String(base), String(key), String(name), String(value), String(type)]);
    },
    EditRegKeyNoBackup: function (base, key, name, value, type) {
      __call("reg", [String(base), String(key), String(name), String(value), String(type)]);
    },
    ChangeXmlNodeInnerTextValue: function (path, xpath, value) { return __xml(p, path, xpath, "inner", "", value); },
    ChangeXmlNodeValue: function (path, xpath, value) { return __xml(p, path, xpath, "value", "", value); },
    ChangeXmlAttributeValue: function (path, xpath, name, value) { return __xml(p, path, xpath, "attribute", name, value); },
    ConvertToBytes: function (v) {
      // Nucleus: the float as 4 little-endian bytes, used with PatchFile.
      return __call("floatbytes", Number(v));
    },
    // Byte arrays, or strings (patched as their UTF-8 bytes). PatchFile changes the first match.
    PatchFile: function (src, dst, find, replace) {
      __call("patch", [__lx(src), __lx(dst), __bytes(find), __bytes(replace), false]);
    },
    PatchFileFindAll: function (src, dst, find, replace) {
      __call("patch", [__lx(src), __lx(dst), __bytes(find), __bytes(replace), true]);
    },
    // Hex strings like "57 00 69 00"; the last argument says whether to patch every match.
    PatchFileFindPattern: function (src, dst, search, patch, a5, a6) {
      if (typeof patch !== "string") {
        __rec.notes.push("PatchFileFindPattern with a number to write is not supported yet (file left as is)");
        return;
      }
      __call("patch", [__lx(src), __lx(dst), __hex(search), __hex(patch), a5 !== false]);
    },
  };
  return new Proxy(ctx, {
    get: function (t, k) {
      if (typeof k !== "string") return t[k];
      if (k in t) { used(k); return t[k]; }
      __rec.contextUnknown[k] = true;
      return function () {};
    },
    set: function (t, k, v) { t[k] = v; return true; },
  });
}

var Context = null, Player = null, PlayerList = [];

// Called by big-picture-coop before each player's Play().
function __setPlayer(p, all) {
  __drive_c = p.DriveC;
  __game.Folder = p.ScriptFolder; // Nucleus: the handler's own folder of extra files
  Context = __makeContext(p);
  PlayerList = all.map(function (q) {
    return {
      PlayerID: q.PlayerID, Nickname: q.Nickname, IsKeyboardPlayer: q.GamepadId < 0, IsRawKeyboard: false,
      IsRawMouse: false, GamepadId: q.GamepadId, SteamID: q.SteamID,
      MonitorBounds: { X: q.PosX, Y: q.PosY, Width: q.Width, Height: q.Height },
      Owner: { IsFullscreen: function () { return false; }, IsDualHorizontal: function () { return all.length === 2; },
               IsDualVertical: function () { return false; } },
    };
  });
  PlayerList.Count = PlayerList.length;
  Player = PlayerList[p.PlayerID];
}

// What big-picture-coop needs back after loading the handler and after each Play().
function __gameJSON() {
  var o = {};
  Object.keys(__game).forEach(function (k) {
    var v = __game[k];
    if (typeof v === "function") o[k] = "function";
    else o[k] = v;
  });
  return JSON.stringify(o);
}
function __options() { return JSON.stringify(__gameOptions); }
function __record() { return JSON.stringify(__rec); }
function __contextOut() {
  return JSON.stringify({ StartArguments: Context.StartArguments });
}
