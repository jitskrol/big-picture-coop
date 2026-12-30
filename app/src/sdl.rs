// SPDX-License-Identifier: GPL-3.0-or-later
//! SDL3 with its image and font libraries, loaded at run time from the Steam client's own folder
//! (every user has Steam), or from the system. Nothing to install, nothing linked at build time.

use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::path::{Path, PathBuf};

unsafe extern "C" {
    fn dlopen(file: *const c_char, mode: c_int) -> *mut c_void;
    fn dlsym(lib: *mut c_void, name: *const c_char) -> *mut c_void;
    fn dlerror() -> *const c_char;
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FRect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct IRect {
    pub x: c_int,
    pub y: c_int,
    pub w: c_int,
    pub h: c_int,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Color8 {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// SDL_Vertex: position, color (0 to 1), texture position (0 to 1).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: [f32; 2],
    pub color: [f32; 4],
    pub tex: [f32; 2],
}

/// SDL_Event is a 128-byte union; fields are read by offset (see `Api::poll`).
#[repr(C, align(8))]
pub struct RawEvent([u8; 128]);

type P = *mut c_void;

macro_rules! api {
    ($($lib:ident $name:ident($($t:ty),*) $(-> $r:ty)?;)*) => {
        #[allow(non_snake_case)]
        pub struct Api { $(pub $name: unsafe extern "C" fn($($t),*) $(-> $r)?,)* }
        impl Api {
            fn load(sdl: P, ttf: P, img: P) -> Result<Api, String> {
                Ok(Api { $($name: unsafe {
                    let n = CString::new(stringify!($name)).unwrap();
                    let f = dlsym($lib!(sdl ttf img), n.as_ptr());
                    if f.is_null() { return Err(format!("{} is missing from the SDL libraries", stringify!($name))); }
                    std::mem::transmute::<P, unsafe extern "C" fn($($t),*) $(-> $r)?>(f)
                },)* })
            }
        }
    };
}
macro_rules! sdl { ($a:ident $b:ident $c:ident) => { $a }; }
macro_rules! ttf { ($a:ident $b:ident $c:ident) => { $b }; }
macro_rules! img { ($a:ident $b:ident $c:ident) => { $c }; }

api! {
    sdl SDL_Init(u32) -> bool;
    sdl SDL_Quit();
    sdl SDL_GetError() -> *const c_char;
    sdl SDL_SetHint(*const c_char, *const c_char) -> bool;
    sdl SDL_CreateWindow(*const c_char, c_int, c_int, u64) -> P;
    sdl SDL_DestroyWindow(P);
    sdl SDL_SetWindowPosition(P, c_int, c_int) -> bool;
    sdl SDL_ShowWindow(P) -> bool;
    sdl SDL_CreateRenderer(P, *const c_char) -> P;
    sdl SDL_DestroyRenderer(P);
    sdl SDL_SetRenderVSync(P, c_int) -> bool;
    sdl SDL_GetRenderOutputSize(P, *mut c_int, *mut c_int) -> bool;
    sdl SDL_GetWindowSize(P, *mut c_int, *mut c_int) -> bool;
    sdl SDL_SetRenderDrawColor(P, u8, u8, u8, u8) -> bool;
    sdl SDL_SetRenderDrawBlendMode(P, u32) -> bool;
    sdl SDL_RenderClear(P) -> bool;
    sdl SDL_RenderPresent(P) -> bool;
    sdl SDL_SetRenderClipRect(P, *const IRect) -> bool;
    sdl SDL_RenderTexture(P, P, *const FRect, *const FRect) -> bool;
    sdl SDL_RenderGeometry(P, P, *const Vertex, c_int, *const c_int, c_int) -> bool;
    sdl SDL_RenderReadPixels(P, *const IRect) -> P;
    sdl SDL_CreateTextureFromSurface(P, P) -> P;
    sdl SDL_GetTextureSize(P, *mut f32, *mut f32) -> bool;
    sdl SDL_SetTextureColorMod(P, u8, u8, u8) -> bool;
    sdl SDL_SetTextureAlphaMod(P, u8) -> bool;
    sdl SDL_SetTextureBlendMode(P, u32) -> bool;
    sdl SDL_DestroyTexture(P);
    sdl SDL_DestroySurface(P);
    sdl SDL_PollEvent(*mut RawEvent) -> bool;
    sdl SDL_GetClipboardText() -> *mut c_char;
    sdl SDL_free(P);
    sdl SDL_StartTextInput(P) -> bool;
    sdl SDL_StopTextInput(P) -> bool;
    sdl SDL_ShowCursor() -> bool;
    sdl SDL_HideCursor() -> bool;
    ttf TTF_Init() -> bool;
    ttf TTF_OpenFont(*const c_char, f32) -> P;
    ttf TTF_GetStringSize(P, *const c_char, usize, *mut c_int, *mut c_int) -> bool;
    ttf TTF_RenderText_Blended(P, *const c_char, usize, Color8) -> P;
    img IMG_Load(*const c_char) -> P;
    img IMG_SavePNG(P, *const c_char) -> bool;
}

pub fn cstr(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

fn open(dir: Option<&Path>, name: &str) -> Result<P, String> {
    let file = dir.map(|d| d.join(name)).unwrap_or_else(|| PathBuf::from(name));
    // RTLD_NOW | RTLD_GLOBAL: the image and font libraries use the SDL that is already loaded.
    let p = unsafe { dlopen(cstr(&file.to_string_lossy()).as_ptr(), 2 | 0x100) };
    if p.is_null() {
        let e = unsafe { dlerror() };
        return Err(if e.is_null() { name.into() } else { unsafe { CStr::from_ptr(e) }.to_string_lossy().into_owned() });
    }
    Ok(p)
}

impl Api {
    pub fn find() -> Result<Api, String> {
        let mut dirs: Vec<Option<PathBuf>> = vec![];
        if let Some(root) = crate::steam::find_root() {
            dirs.extend(["steamrt64", "ubuntu12_64"].map(|d| Some(root.join(d))));
        }
        dirs.push(None); // the system's own
        let mut last = String::new();
        for d in dirs {
            if d.as_ref().map(|d| !d.join("libSDL3.so.0").is_file()).unwrap_or(false) {
                continue;
            }
            let d = d.as_deref();
            let all = open(d, "libSDL3.so.0")
                .and_then(|s| Ok((s, open(d, "libSDL3_ttf.so.0")?, open(d, "libSDL3_image.so.0")?)))
                .and_then(|(s, t, i)| Api::load(s, t, i));
            match all {
                Ok(a) => return Ok(a),
                Err(e) => last = e,
            }
        }
        Err(format!("SDL3 not found in the Steam client or on the system ({last}). Start Steam once so it can update itself."))
    }

    pub fn error(&self) -> String {
        unsafe { CStr::from_ptr((self.SDL_GetError)()) }.to_string_lossy().into_owned()
    }

    pub fn poll(&self) -> Option<Event> {
        loop {
            let mut raw = RawEvent([0; 128]);
            if !unsafe { (self.SDL_PollEvent)(&mut raw) } {
                return None;
            }
            let b = &raw.0;
            let u = |o: usize| u32::from_ne_bytes(b[o..o + 4].try_into().unwrap());
            let f = |o: usize| f32::from_bits(u(o));
            return Some(match u(0) {
                0x100 | 0x210 => Event::Quit,
                0x300 => Event::Key(u(28)),
                0x303 => {
                    let p = u64::from_ne_bytes(b[24..32].try_into().unwrap()) as *const c_char;
                    if p.is_null() {
                        continue;
                    }
                    Event::Text(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
                }
                0x400 => Event::Motion(f(28), f(32)),
                0x401 => Event::Click(b[24], f(28), f(32)),
                0x403 => Event::Wheel(f(28)),
                _ => continue,
            });
        }
    }
}

pub enum Event {
    Quit,
    /// SDL key code
    Key(u32),
    Text(String),
    Motion(f32, f32),
    /// button (1 left, 3 right), x, y
    Click(u8, f32, f32),
    Wheel(f32),
}
