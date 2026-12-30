// SPDX-License-Identifier: GPL-3.0-or-later
//! Drawing for the menu: rounded shapes, pictures and text on an SDL3 renderer.
//! Everything is laid out on a screen 1080 units high (and at least 1700 wide), scaled to fit.

use crate::sdl::{cstr, Api, Color8, FRect, IRect, Vertex};
use std::collections::HashMap;
use std::ffi::{c_void, CStr};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};

type P = *mut c_void;

/// Red, green, blue, alpha, 0 to 1.
pub type Color = [f32; 4];

pub const fn rgb(hex: u32) -> Color {
    [((hex >> 16) & 255) as f32 / 255.0, ((hex >> 8) & 255) as f32 / 255.0, (hex & 255) as f32 / 255.0, 1.0]
}

pub fn alpha(c: Color, a: f32) -> Color {
    [c[0], c[1], c[2], c[3] * a]
}

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> FRect {
    FRect { x, y, w, h }
}

pub fn grow(r: FRect, by: f32) -> FRect {
    rect(r.x - by, r.y - by, r.w + 2.0 * by, r.h + 2.0 * by)
}

pub fn inside(r: FRect, x: f32, y: f32) -> bool {
    x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h
}

struct Tex {
    p: P,
    w: f32,
    h: f32,
}

pub struct Gfx {
    pub api: Api,
    win: P,
    ren: P,
    /// Size in units, and pixels per unit.
    pub w: f32,
    pub h: f32,
    s: f32,
    /// Window coordinates (mouse) to pixels.
    mouse: f32,
    fonts: HashMap<(u32, bool), P>,
    font_files: [PathBuf; 2],
    texts: HashMap<(String, u32, bool), Tex>,
    images: HashMap<PathBuf, Option<Tex>>,
}

fn font_files() -> Result<[PathBuf; 2], String> {
    // Noto Sans is on SteamOS and most distributions; otherwise whatever fontconfig suggests.
    let find = |style: &str| {
        for d in ["/usr/share/fonts/noto", "/usr/share/fonts/truetype/noto", "/usr/share/fonts/google-noto"] {
            let p = Path::new(d).join(format!("NotoSans-{style}.ttf"));
            if p.is_file() {
                return Some(p);
            }
        }
        let o = crate::launch::command("fc-match").args(["-f", "%{file}", &format!("sans:style={style}")]).output().ok()?;
        let p = PathBuf::from(String::from_utf8_lossy(&o.stdout).trim());
        p.is_file().then_some(p)
    };
    let regular = find("Regular").ok_or("no font found")?;
    let bold = find("Bold").unwrap_or(regular.clone());
    Ok([regular, bold])
}

impl Gfx {
    /// `size`: a window of this size instead of the full screen; `hidden`: not shown (tests).
    pub fn new(api: Api, size: Option<(i32, i32)>, hidden: bool) -> Result<Gfx, String> {
        let mut g = Self::init(api)?;
        g.open(size, hidden)?;
        Ok(g)
    }

    /// A window (x, y, width, height) on an X11 desktop that stays above everything, also full
    /// screen games, and never takes the keyboard.
    pub fn above(api: Api, r: (i32, i32, i32, i32)) -> Result<Gfx, String> {
        for (k, v) in [("SDL_VIDEO_DRIVER", "x11"), ("SDL_X11_FORCE_OVERRIDE_REDIRECT", "1")] {
            unsafe { (api.SDL_SetHint)(cstr(k).as_ptr(), cstr(v).as_ptr()) };
        }
        let mut g = Self::init(api)?;
        g.window("Big Picture Co-Op keyboard", (r.2, r.3), 0x8000_0018)?; // no focus, no border, hidden
        g.place(r.0, r.1);
        unsafe { (g.api.SDL_ShowWindow)(g.win) };
        Ok(g)
    }

    /// Moves the window.
    pub fn place(&self, x: i32, y: i32) {
        unsafe { (self.api.SDL_SetWindowPosition)(self.win, x, y) };
    }

    /// The text on the desktop's clipboard.
    pub fn clipboard(&self) -> String {
        unsafe {
            let p = (self.api.SDL_GetClipboardText)();
            if p.is_null() {
                return String::new();
            }
            let t = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.SDL_free)(p as P);
            t
        }
    }

    fn init(api: Api) -> Result<Gfx, String> {
        let font_files = font_files()?;
        unsafe {
            for (k, v) in [
                ("SDL_ENABLE_SCREEN_KEYBOARD", "0"), // the menu has its own
                ("SDL_APP_ID", "big-picture-coop"),
            ] {
                (api.SDL_SetHint)(cstr(k).as_ptr(), cstr(v).as_ptr());
            }
            if !(api.SDL_Init)(0x20) || !(api.TTF_Init)() {
                return Err(format!("could not open a window: {}", api.error()));
            }
        }
        Ok(Gfx {
            api, win: null_mut(), ren: null_mut(), w: 1920.0, h: 1080.0, s: 1.0, mouse: 1.0,
            fonts: HashMap::new(), font_files, texts: HashMap::new(), images: HashMap::new(),
        })
    }

    pub fn open(&mut self, size: Option<(i32, i32)>, hidden: bool) -> Result<(), String> {
        let flags = if hidden { 0x8 } else if size.is_some() { 0x20 } else { 0x1 }; // hidden, resizable, full screen
        self.window("Big Picture Co-Op", size.unwrap_or((1920, 1080)), flags)
    }

    fn window(&mut self, title: &str, (w, h): (i32, i32), flags: u64) -> Result<(), String> {
        unsafe {
            self.win = (self.api.SDL_CreateWindow)(cstr(title).as_ptr(), w, h, flags);
            if self.win.is_null() {
                return Err(format!("could not open a window: {}", self.api.error()));
            }
            self.ren = (self.api.SDL_CreateRenderer)(self.win, null());
            if self.ren.is_null() {
                return Err(format!("could not draw: {}", self.api.error()));
            }
            (self.api.SDL_SetRenderVSync)(self.ren, 1);
            (self.api.SDL_SetRenderDrawBlendMode)(self.ren, 1);
        }
        Ok(())
    }

    /// Close the window (while a game runs). Textures go with it.
    pub fn close(&mut self) {
        self.texts.clear();
        self.images.clear();
        unsafe {
            (self.api.SDL_DestroyRenderer)(self.ren);
            (self.api.SDL_DestroyWindow)(self.win);
            self.ren = null_mut();
            self.win = null_mut();
            while self.api.poll().is_some() {}
        }
    }

    pub fn typing(&self, on: bool) {
        unsafe { if on { (self.api.SDL_StartTextInput)(self.win) } else { (self.api.SDL_StopTextInput)(self.win) } };
    }

    pub fn cursor(&self, on: bool) {
        unsafe { if on { (self.api.SDL_ShowCursor)() } else { (self.api.SDL_HideCursor)() } };
    }

    pub fn begin(&mut self, bg: Color) {
        let (mut w, mut h, mut ww, mut wh) = (0, 0, 0, 0);
        unsafe {
            (self.api.SDL_GetRenderOutputSize)(self.ren, &mut w, &mut h);
            (self.api.SDL_GetWindowSize)(self.win, &mut ww, &mut wh);
            let b = bg.map(|v| (v * 255.0) as u8);
            (self.api.SDL_SetRenderDrawColor)(self.ren, b[0], b[1], b[2], 255);
            (self.api.SDL_RenderClear)(self.ren);
        }
        let (w, h) = (w.max(1) as f32, h.max(1) as f32);
        self.s = (h / 1080.0).min(w / 1700.0);
        self.w = w / self.s;
        self.h = h / self.s;
        self.mouse = w / ww.max(1) as f32;
        if self.texts.len() > 800 {
            for (_, t) in self.texts.drain() {
                unsafe { (self.api.SDL_DestroyTexture)(t.p) };
            }
        }
    }

    pub fn end(&mut self, shot: Option<&str>) {
        unsafe {
            if let Some(f) = shot {
                let s = (self.api.SDL_RenderReadPixels)(self.ren, null());
                if s.is_null() || !(self.api.IMG_SavePNG)(s, cstr(f).as_ptr()) {
                    println!("screenshot {f}: {}", self.api.error());
                }
                (self.api.SDL_DestroySurface)(s);
            }
            (self.api.SDL_RenderPresent)(self.ren);
        }
    }

    pub fn to_units(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.mouse / self.s, y * self.mouse / self.s)
    }

    pub fn clip(&self, r: Option<FRect>) {
        let s = self.s;
        let i = r.map(|r| IRect { x: (r.x * s) as i32, y: (r.y * s) as i32, w: (r.w * s).ceil() as i32, h: (r.h * s).ceil() as i32 });
        unsafe { (self.api.SDL_SetRenderClipRect)(self.ren, i.as_ref().map(|i| i as *const _).unwrap_or(null())) };
    }

    fn mesh(&self, tex: P, v: &[Vertex], idx: &[i32]) {
        unsafe { (self.api.SDL_RenderGeometry)(self.ren, tex, v.as_ptr(), v.len() as i32, idx.as_ptr(), idx.len() as i32) };
    }

    /// A rounded rectangle with a vertical gradient or a picture, fading out over `soft` units at
    /// its edge (at least one pixel, so edges are smooth).
    fn shape(&self, r: FRect, radius: f32, soft: f32, top: Color, bottom: Color, tex: Option<(P, FRect)>) {
        let s = self.s;
        let soft = (soft * s).max(1.0);
        let (x, y, w, h) = (r.x * s, r.y * s, r.w * s, r.h * s);
        if w < 1.0 || h < 1.0 {
            return;
        }
        let rad = (radius * s).min(w / 2.0).min(h / 2.0).max(0.5);
        let at = |px: f32, py: f32, a: f32| {
            let t = ((py - y) / h).clamp(0.0, 1.0);
            let mut c: Color = std::array::from_fn(|i| top[i] + (bottom[i] - top[i]) * t);
            c[3] *= a;
            let uv = tex.map(|(_, u)| [u.x + u.w * ((px - x) / w).clamp(0.0, 1.0), u.y + u.h * ((py - y) / h).clamp(0.0, 1.0)]).unwrap_or_default();
            Vertex { pos: [px, py], color: c, tex: uv }
        };
        let mut v = vec![at(x + w / 2.0, y + h / 2.0, 1.0)];
        let steps = ((rad / 2.0) as usize).clamp(3, 16);
        let corners = [(x + w - rad, y + rad, -90.0f32), (x + w - rad, y + h - rad, 0.0), (x + rad, y + h - rad, 90.0), (x + rad, y + rad, 180.0)];
        for (cx, cy, from) in corners {
            for i in 0..=steps {
                let (sin, cos) = (from + 90.0 * i as f32 / steps as f32).to_radians().sin_cos();
                v.push(at(cx + cos * (rad - 0.5), cy + sin * (rad - 0.5), 1.0));
                v.push(at(cx + cos * (rad - 0.5 + soft), cy + sin * (rad - 0.5 + soft), 0.0));
            }
        }
        let n = (v.len() as i32 - 1) / 2;
        let mut idx = vec![];
        for i in 0..n {
            let (a, b) = (1 + 2 * i, 1 + 2 * ((i + 1) % n));
            idx.extend([0, a, b, a, a + 1, b, b, a + 1, b + 1]);
        }
        self.mesh(tex.map(|t| t.0).unwrap_or(null_mut()), &v, &idx);
    }

    pub fn fill(&self, r: FRect, radius: f32, c: Color) {
        self.shape(r, radius, 0.0, c, c, None);
    }

    pub fn gradient(&self, r: FRect, radius: f32, top: Color, bottom: Color) {
        self.shape(r, radius, 0.0, top, bottom, None);
    }

    pub fn shadow(&self, r: FRect, radius: f32, size: f32, c: Color) {
        self.shape(r, radius, size, c, c, None);
    }

    pub fn circle(&self, cx: f32, cy: f32, r: f32, c: Color) {
        self.fill(rect(cx - r, cy - r, 2.0 * r, 2.0 * r), r, c);
    }

    /// A triangle pointing right (dir 1) or left (dir -1).
    pub fn arrow(&self, cx: f32, cy: f32, size: f32, dir: f32, c: Color) {
        self.triangle(cx, cy, size, (dir, 0.0), c);
    }

    /// A triangle pointing in a direction.
    pub fn triangle(&self, cx: f32, cy: f32, size: f32, (dx, dy): (f32, f32), c: Color) {
        let p = |x: f32, y: f32| Vertex { pos: [(cx + (x * dx - y * dy) * size) * self.s, (cy + (x * dy + y * dx) * size) * self.s], color: c, tex: [0.0; 2] };
        self.mesh(null_mut(), &[p(-0.45, -0.6), p(0.6, 0.0), p(-0.45, 0.6)], &[0, 1, 2]);
    }

    fn image(&mut self, path: &Path) -> Option<(P, f32, f32)> {
        if !self.images.contains_key(path) {
            let t = unsafe {
                let s = (self.api.IMG_Load)(cstr(&path.to_string_lossy()).as_ptr());
                let t = if s.is_null() { null_mut() } else { (self.api.SDL_CreateTextureFromSurface)(self.ren, s) };
                if !s.is_null() {
                    (self.api.SDL_DestroySurface)(s);
                }
                self.tex(t)
            };
            self.images.insert(path.to_path_buf(), t);
        }
        self.images[path].as_ref().map(|t| (t.p, t.w, t.h))
    }

    fn tex(&self, p: P) -> Option<Tex> {
        if p.is_null() {
            return None;
        }
        let (mut w, mut h) = (0.0, 0.0);
        unsafe {
            (self.api.SDL_GetTextureSize)(p, &mut w, &mut h);
            (self.api.SDL_SetTextureBlendMode)(p, 1);
        }
        Some(Tex { p, w, h })
    }

    /// A picture filling the rectangle (cropped to fit). False when it cannot be loaded.
    pub fn cover(&mut self, path: &Path, r: FRect, radius: f32, a: f32) -> bool {
        let Some((t, w, h)) = self.image(path) else { return false };
        let k = (r.w / w).max(r.h / h);
        let (uw, uh) = (r.w / (w * k), r.h / (h * k));
        if radius == 0.0 {
            let s = self.s;
            let (src, dst) = (rect((1.0 - uw) / 2.0 * w, (1.0 - uh) / 2.0 * h, uw * w, uh * h), rect(r.x * s, r.y * s, r.w * s, r.h * s));
            unsafe {
                (self.api.SDL_SetTextureAlphaMod)(t, (a.clamp(0.0, 1.0) * 255.0) as u8);
                (self.api.SDL_RenderTexture)(self.ren, t, &src, &dst);
            }
            return true;
        }
        let white = [1.0, 1.0, 1.0, a];
        self.shape(r, radius, 0.0, white, white, Some((t, rect((1.0 - uw) / 2.0, (1.0 - uh) / 2.0, uw, uh))));
        true
    }

    /// A whole picture inside the rectangle, at its bottom left. False when it cannot be loaded.
    pub fn contain(&mut self, path: &Path, r: FRect) -> bool {
        let Some((t, w, h)) = self.image(path) else { return false };
        let k = (r.w / w).min(r.h / h);
        let s = self.s;
        let d = rect(r.x * s, (r.y + r.h - h * k) * s, w * k * s, h * k * s);
        unsafe { (self.api.SDL_RenderTexture)(self.ren, t, null(), &d) };
        true
    }

    fn font(&mut self, size: f32, bold: bool) -> (P, u32) {
        let px = ((size * self.s).round() as u32).max(6);
        let file = cstr(&self.font_files[bold as usize].to_string_lossy());
        let api = &self.api;
        (*self.fonts.entry((px, bold)).or_insert_with(|| unsafe { (api.TTF_OpenFont)(file.as_ptr(), px as f32) }), px)
    }

    pub fn text_width(&mut self, t: &str, size: f32, bold: bool) -> f32 {
        let (f, _) = self.font(size, bold);
        let (mut w, mut h) = (0, 0);
        let c = cstr(t);
        if !f.is_null() {
            unsafe { (self.api.TTF_GetStringSize)(f, c.as_ptr(), 0, &mut w, &mut h) };
        }
        w as f32 / self.s
    }

    /// One line of text; `size` is the font size. Returns its width.
    pub fn text(&mut self, t: &str, x: f32, y: f32, size: f32, bold: bool, c: Color) -> f32 {
        if t.is_empty() {
            return 0.0;
        }
        let (f, px) = self.font(size, bold);
        let key = (t.to_string(), px, bold);
        if !self.texts.contains_key(&key) {
            if f.is_null() {
                return 0.0;
            }
            let white = Color8 { r: 255, g: 255, b: 255, a: 255 };
            let made = unsafe {
                // The space: SDL_ttf cuts off the edge of the last letter.
                let s = (self.api.TTF_RenderText_Blended)(f, cstr(&format!("{t} ")).as_ptr(), 0, white);
                if s.is_null() {
                    return 0.0;
                }
                let p = (self.api.SDL_CreateTextureFromSurface)(self.ren, s);
                (self.api.SDL_DestroySurface)(s);
                self.tex(p)
            };
            match made {
                Some(m) => self.texts.insert(key.clone(), m),
                None => return 0.0,
            };
        }
        let e = &self.texts[&key];
        let b = c.map(|v| (v.clamp(0.0, 1.0) * 255.0) as u8);
        let d = rect((x * self.s).round(), (y * self.s).round(), e.w, e.h);
        unsafe {
            (self.api.SDL_SetTextureColorMod)(e.p, b[0], b[1], b[2]);
            (self.api.SDL_SetTextureAlphaMod)(e.p, b[3]);
            (self.api.SDL_RenderTexture)(self.ren, e.p, null(), &d);
        }
        e.w / self.s
    }

    pub fn text_mid(&mut self, t: &str, cx: f32, y: f32, size: f32, bold: bool, c: Color) {
        let w = self.text_width(t, size, bold);
        self.text(t, cx - w / 2.0, y, size, bold, c);
    }

    /// One line, cut off with "..." when too wide.
    pub fn text_fit(&mut self, t: &str, x: f32, y: f32, max: f32, size: f32, bold: bool, c: Color) -> f32 {
        let mut s = t.to_string();
        if self.text_width(&s, size, bold) > max {
            while !s.is_empty() && self.text_width(&format!("{s}..."), size, bold) > max {
                s.pop();
            }
            s.push_str("...");
        }
        self.text(&s, x, y, size, bold, c)
    }

    /// Word wrap.
    pub fn lines(&mut self, t: &str, max: f32, size: f32) -> Vec<String> {
        let mut out = vec![];
        for par in t.lines() {
            let mut line = String::new();
            for word in par.split(' ') {
                let more = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
                if !line.is_empty() && self.text_width(&more, size, false) > max {
                    out.push(std::mem::replace(&mut line, word.to_string()));
                } else {
                    line = more;
                }
            }
            out.push(line);
        }
        out
    }
}

impl Drop for Gfx {
    fn drop(&mut self) {
        if !self.win.is_null() {
            self.close();
        }
        unsafe { (self.api.SDL_Quit)() };
    }
}
