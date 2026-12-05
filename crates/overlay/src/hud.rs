//! The in-game panel: one collapsible, clickable layered window in a corner of the
//! target's client area. It shows the performance readout and a frame-time sparkline, a
//! motion-blur toggle and the pack list, and slides open and shut from an arrow tab at the
//! screen edge. Nothing here touches the Roblox process; it is drawn from the outside with
//! GDI into a per-pixel-alpha bitmap, exactly like the old readout, and never takes focus.
//!
//! Interaction. When collapsed, only the arrow tab is a hit target and everything else
//! clicks through to the game (`WM_NCHITTEST` returns `HTTRANSPARENT` outside the tab).
//! When open, the panel area also takes clicks — picking a pack or toggling blur — while
//! the rest still clicks through. The window is `WS_EX_NOACTIVATE` and answers
//! `WM_MOUSEACTIVATE` with `MA_NOACTIVATE`, so a click never steals focus from the game.
//!
//! Hotkeys (global, so they work even when the game has locked the mouse):
//!   Ctrl+Alt+F      show / hide the whole panel
//!   Ctrl+Alt+Left   previous pack
//!   Ctrl+Alt+Right  next pack
//!   Ctrl+Alt+B      toggle motion blur

use anyhow::{anyhow, Context, Result};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, DeleteDC, DeleteObject, EnumFontFamiliesExW,
    GdiFlush, GetTextExtentPoint32W, GetTextMetricsW, ScreenToClient, SelectObject, SetBkMode, SetTextColor,
    TextOutW, ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DEFAULT_CHARSET,
    DIB_RGB_COLORS, HBITMAP, HDC, HFONT, HGDIOBJ, LOGFONTW, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_B, VK_F, VK_LEFT, VK_RIGHT,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetWindowLongPtrW, RegisterClassW, SetWindowLongPtrW,
    SetWindowPos, ShowWindow, UpdateLayeredWindow, GWLP_USERDATA, HTCLIENT, HTTRANSPARENT, HWND_TOPMOST,
    MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SW_HIDE,
    SW_SHOWNOACTIVATE, ULW_ALPHA, WM_HOTKEY, WM_LBUTTONDOWN, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW,
    WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_POPUP,
};

use crate::dump::{trace, write_png};
use crate::stats::FrameGraph;
use crate::win::Geometry;
use crate::Corner;

// Palette (0..255 per channel), matching the old readout.
const PANEL: [f32; 3] = [0x0d as f32, 0x14 as f32, 0x22 as f32];
const PANEL_ALPHA: f32 = 0.9;
const TEXT: [f32; 3] = [0xe7 as f32, 0xed as f32, 0xf7 as f32];
const LABEL: [f32; 3] = [0x9a as f32, 0xa7 as f32, 0xbf as f32];
const ACCENT: [f32; 3] = [0x6e as f32, 0xa8 as f32, 0xff as f32];
const TRACK_OFF: [f32; 3] = [0x33 as f32, 0x3e as f32, 0x55 as f32];
const CHIP_ON: [f32; 3] = [0x1c as f32, 0x2b as f32, 0x47 as f32];
const SEP: [f32; 3] = [0x27 as f32, 0x31 as f32, 0x46 as f32];

/// Cost-dot colour by a pack's cost word.
fn cost_colour(cost: &str) -> [f32; 3] {
    match cost {
        "free" => [0x57 as f32, 0xc7 as f32, 0x7a as f32],
        "light" => [0x6e as f32, 0xa8 as f32, 0xff as f32],
        "medium" => [0xe0 as f32, 0xa9 as f32, 0x3b as f32],
        _ => [0xe0 as f32, 0x60 as f32, 0x3b as f32], // heavy / unknown
    }
}

const PERF_LABELS: [&str; 6] = ["FPS", "Frame", "1% low", "CPU", "GPU", "RAM"];

/// The performance numbers the panel shows. FPS at the display ceiling is shown as `60+`.
#[derive(Clone, Copy, Default)]
pub(crate) struct Values {
    pub fps: f32,
    pub fps_at_ceiling: bool,
    pub frame_ms: f32,
    pub low1_fps: f32,
    pub cpu: f32,
    pub gpu: f32,
    pub ram_mb: f32,
}

impl Values {
    fn rows(&self) -> [String; 6] {
        let or_dash = |v: f32, text: String| if v.is_finite() { text } else { "--".to_string() };
        [
            format!("{:.0}{}", self.fps.clamp(0.0, 9999.0), if self.fps_at_ceiling { "+" } else { "" }),
            format!("{:.1} ms", self.frame_ms.clamp(0.0, 999.9)),
            format!("{:.0}", self.low1_fps.clamp(0.0, 9999.0)),
            or_dash(self.cpu, format!("{:.0}%", self.cpu)),
            or_dash(self.gpu, format!("{:.0}%", self.gpu)),
            or_dash(self.ram_mb, format!("{:.0} MB", self.ram_mb.clamp(0.0, 99999.0))),
        ]
    }
}

/// One pack the panel offers.
#[derive(Clone)]
pub(crate) struct PackChip {
    pub id: String,
    pub name: String,
    pub cost: String,
}

/// What the session tells the panel each update.
#[derive(Clone, Copy)]
pub(crate) struct HudState<'a> {
    pub blur_on: bool,
    pub current_pack: &'a str,
    /// The game appears to hold the mouse (first-person lock): clicks may not reach the
    /// panel, so show the keyboard hint.
    pub mouse_locked: bool,
}

/// An action the user asked for, read by the session.
pub(crate) enum HudEvent {
    Pick(String),
    ToggleBlur,
}

/// What the window proc records for `take_events` to turn into a [`HudEvent`].
enum RawEvent {
    Pick(usize),
    Cycle(i32),
    Blur,
}

#[derive(Clone, Copy, Default)]
struct Hit {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
}

impl Hit {
    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// State shared with the window proc. Single-threaded (the proc runs only while this
/// thread pumps messages), so a raw pointer is enough; no locking.
struct Shared {
    tab: Hit,
    toggle: Hit,
    chips: Vec<(Hit, usize)>,
    panel: Hit,
    open: bool,
    visible: bool,
    events: Vec<RawEvent>,
}

fn lo_word(l: LPARAM) -> i32 {
    (l.0 & 0xffff) as i16 as i32
}
fn hi_word(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xffff) as i16 as i32
}

unsafe extern "system" fn hud_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    let shared = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Shared;
    if shared.is_null() {
        return DefWindowProcW(hwnd, message, wparam, lparam);
    }
    let shared = &mut *shared;
    match message {
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        WM_NCHITTEST => {
            let mut pt = POINT { x: lo_word(lparam), y: hi_word(lparam) };
            let _ = ScreenToClient(hwnd, &mut pt);
            let interactive = shared.visible
                && (shared.tab.contains(pt.x, pt.y) || (shared.open && shared.panel.contains(pt.x, pt.y)));
            LRESULT(if interactive { HTCLIENT as isize } else { HTTRANSPARENT as isize })
        }
        WM_LBUTTONDOWN => {
            let (x, y) = (lo_word(lparam), hi_word(lparam));
            if shared.tab.contains(x, y) {
                shared.open = !shared.open;
            } else if shared.open {
                if shared.toggle.contains(x, y) {
                    shared.events.push(RawEvent::Blur);
                } else if let Some((_, i)) = shared.chips.iter().find(|(r, _)| r.contains(x, y)) {
                    shared.events.push(RawEvent::Pick(*i));
                }
            }
            LRESULT(0)
        }
        WM_HOTKEY => {
            match wparam.0 {
                1 => shared.visible = !shared.visible,
                2 => shared.events.push(RawEvent::Cycle(-1)),
                3 => shared.events.push(RawEvent::Cycle(1)),
                4 => shared.events.push(RawEvent::Blur),
                _ => {}
            }
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// A software canvas: straight-alpha RGBA in floats, composited src-over.
struct Canvas {
    px: Vec<[f32; 4]>,
    w: i32,
    h: i32,
}

impl Canvas {
    fn new(w: i32, h: i32) -> Self {
        Self { px: vec![[0.0; 4]; (w * h).max(1) as usize], w, h }
    }

    fn blend(&mut self, x: i32, y: i32, c: [f32; 3], a: f32) {
        if a <= 0.0 || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return;
        }
        let p = &mut self.px[(y * self.w + x) as usize];
        let out_a = a + p[3] * (1.0 - a);
        if out_a <= 0.0 {
            return;
        }
        for i in 0..3 {
            p[i] = (c[i] * a + p[i] * p[3] * (1.0 - a)) / out_a;
        }
        p[3] = out_a;
    }

    fn fill_rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: [f32; 3], a: f32) {
        for yy in y..y + h {
            for xx in x..x + w {
                self.blend(xx, yy, c, a);
            }
        }
    }

    /// A rounded rectangle, one-pixel-soft edges.
    fn round_rect(&mut self, rect: Hit, r: f32, c: [f32; 3], a: f32) {
        let (fw, fh) = (rect.w as f32, rect.h as f32);
        for yy in 0..rect.h {
            for xx in 0..rect.w {
                let (px, py) = (xx as f32 + 0.5, yy as f32 + 0.5);
                let dx = ((px - fw / 2.0).abs() - (fw / 2.0 - r)).max(0.0);
                let dy = ((py - fh / 2.0).abs() - (fh / 2.0 - r)).max(0.0);
                let cover = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
                self.blend(rect.x + xx, rect.y + yy, c, a * cover);
            }
        }
    }

    /// A filled disc with a soft edge.
    fn disc(&mut self, cx: f32, cy: f32, r: f32, c: [f32; 3], a: f32) {
        let (x0, x1) = ((cx - r - 1.0) as i32, (cx + r + 1.0) as i32);
        let (y0, y1) = ((cy - r - 1.0) as i32, (cy + r + 1.0) as i32);
        for yy in y0..=y1 {
            for xx in x0..=x1 {
                let d = ((xx as f32 + 0.5 - cx).powi(2) + (yy as f32 + 0.5 - cy).powi(2)).sqrt();
                let cover = (r - d + 0.5).clamp(0.0, 1.0);
                self.blend(xx, yy, c, a * cover);
            }
        }
    }

    /// A filled triangle (used for the arrow), via per-pixel barycentric coverage.
    fn triangle(&mut self, p: [(f32, f32); 3], c: [f32; 3], a: f32) {
        let minx = p.iter().map(|v| v.0).fold(f32::MAX, f32::min).floor() as i32;
        let maxx = p.iter().map(|v| v.0).fold(f32::MIN, f32::max).ceil() as i32;
        let miny = p.iter().map(|v| v.1).fold(f32::MAX, f32::min).floor() as i32;
        let maxy = p.iter().map(|v| v.1).fold(f32::MIN, f32::max).ceil() as i32;
        let area = edge(p[0], p[1], p[2]);
        if area.abs() < 1e-3 {
            return;
        }
        for yy in miny..=maxy {
            for xx in minx..=maxx {
                let q = (xx as f32 + 0.5, yy as f32 + 0.5);
                let (w0, w1, w2) = (edge(p[1], p[2], q) / area, edge(p[2], p[0], q) / area, edge(p[0], p[1], q) / area);
                if w0 >= -0.02 && w1 >= -0.02 && w2 >= -0.02 {
                    self.blend(xx, yy, c, a);
                }
            }
        }
    }
}

fn edge(a: (f32, f32), b: (f32, f32), c: (f32, f32)) -> f32 {
    (c.0 - a.0) * (b.1 - a.1) - (c.1 - a.1) * (b.0 - a.0)
}

/// Fonts, the GDI bitmaps and the pixel measurements for one DPI.
struct Surface {
    dpi: u32,
    scale: f32,
    /// The GDI DC and its two bitmaps: `out` is the premultiplied bitmap shown by the
    /// layered window; `text` is a scratch used to read GDI text coverage.
    dc: HDC,
    out_bitmap: HBITMAP,
    out_bits: *mut u32,
    text_bitmap: HBITMAP,
    text_bits: *mut u32,
    old_bitmap: HGDIOBJ,
    selected_text: bool,
    label_font: HFONT,
    value_font: HFONT,
    label_h: i32,
    width: i32,
    height: i32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            let _ = DeleteObject(self.out_bitmap.into());
            let _ = DeleteObject(self.text_bitmap.into());
            let _ = DeleteObject(self.label_font.into());
            let _ = DeleteObject(self.value_font.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

fn face(name: &str) -> [u16; 32] {
    let mut out = [0u16; 32];
    for (slot, unit) in out.iter_mut().take(31).zip(name.encode_utf16()) {
        *slot = unit;
    }
    out
}

unsafe extern "system" fn font_found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, lparam: LPARAM) -> i32 {
    *(lparam.0 as *mut bool) = true;
    0
}

impl Surface {
    unsafe fn new(dpi: u32, width: i32, height: i32) -> Result<Self> {
        let scale = dpi as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;
        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(anyhow!("no memory DC"));
        }
        let mut probe = LOGFONTW { lfCharSet: DEFAULT_CHARSET, lfFaceName: face("Segoe UI Variable Text"), ..Default::default() };
        let mut has_variable = false;
        EnumFontFamiliesExW(dc, &probe, Some(font_found), LPARAM(&mut has_variable as *mut bool as isize), 0);
        probe.lfFaceName = face(if has_variable { "Segoe UI Variable Text" } else { "Segoe UI" });
        probe.lfHeight = -px(12.5);
        probe.lfQuality = ANTIALIASED_QUALITY;
        probe.lfWeight = 400;
        let label_font = CreateFontIndirectW(&probe);
        probe.lfWeight = 600;
        let value_font = CreateFontIndirectW(&probe);

        let old = SelectObject(dc, label_font.into());
        let mut metrics = TEXTMETRICW::default();
        let _ = GetTextMetricsW(dc, &mut metrics);
        SelectObject(dc, old);
        let label_h = metrics.tmHeight;

        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let section = |bits: &mut *mut std::ffi::c_void| CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, bits, None, 0);
        let (mut ob, mut tb) = (std::ptr::null_mut(), std::ptr::null_mut());
        let out_bitmap = section(&mut ob);
        let text_bitmap = section(&mut tb);
        let (out_bitmap, text_bitmap) = match (out_bitmap, text_bitmap) {
            (Ok(o), Ok(t)) if !ob.is_null() && !tb.is_null() => (o, t),
            _ => {
                let _ = DeleteObject(label_font.into());
                let _ = DeleteObject(value_font.into());
                let _ = DeleteDC(dc);
                return Err(anyhow!("no bitmap for the panel"));
            }
        };
        let old_bitmap = SelectObject(dc, out_bitmap.into());
        SetBkMode(dc, TRANSPARENT);
        Ok(Self {
            dpi,
            scale,
            dc,
            out_bitmap,
            out_bits: ob as *mut u32,
            text_bitmap,
            text_bits: tb as *mut u32,
            old_bitmap,
            selected_text: false,
            label_font,
            value_font,
            label_h,
            width,
            height,
        })
    }

    fn px(&self, v: f32) -> i32 {
        (v * self.scale).round() as i32
    }

    /// Clears the scratch text bitmap, draws every text in `which` group on it, then returns
    /// its per-pixel coverage (0..1) so the caller can composite the group's colour.
    unsafe fn text_coverage(&mut self, texts: &[TextItem], group: u8) -> Vec<f32> {
        let count = (self.width * self.height) as usize;
        std::slice::from_raw_parts_mut(self.text_bits, count).fill(0);
        if !self.selected_text {
            SelectObject(self.dc, self.text_bitmap.into());
            self.selected_text = true;
        }
        SetTextColor(self.dc, COLORREF(0x00ff_ffff));
        for t in texts.iter().filter(|t| t.group == group) {
            let wide: Vec<u16> = t.s.encode_utf16().collect();
            let font = if t.bold { self.value_font } else { self.label_font };
            let old = SelectObject(self.dc, font.into());
            let x = if t.right {
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
                t.x - size.cx
            } else {
                t.x
            };
            let _ = TextOutW(self.dc, x, t.y, &wide);
            SelectObject(self.dc, old);
        }
        let _ = GdiFlush();
        let bits = std::slice::from_raw_parts(self.text_bits, count);
        bits.iter().map(|&p| (p & 0xff) as f32 / 255.0).collect()
    }
}

struct TextItem {
    s: String,
    x: i32,
    y: i32,
    right: bool,
    bold: bool,
    group: u8, // 0 = label grey, 1 = value light, 2 = accent
}

pub(crate) struct Hud {
    hwnd: HWND,
    corner: Corner,
    left_side: bool,
    show_graph: bool,
    packs: Vec<PackChip>,
    shared: *mut Shared,
    surface: Option<Surface>,
    /// Slide animation: 0 = shut, 1 = open.
    slide: f32,
    last_anim: std::time::Instant,
    last_paint: std::time::Instant,
    position: (i32, i32),
    shown: bool,
    hotkeys: bool,
    // Last state, for change detection and cycle resolution.
    current: usize,
    rows: Option<[String; 6]>,
    blur_on: bool,
    mouse_locked: bool,
}

/// Panel metrics in logical pixels.
const PANEL_W: f32 = 212.0;
const TAB_W: f32 = 15.0;
const TAB_H: f32 = 56.0;
const PAD: f32 = 12.0;
const PERF_ROW: f32 = 17.0;
const GRAPH_H: f32 = 40.0;
const TOGGLE_ROW: f32 = 28.0;
const CHIP_H: f32 = 23.0;
const CHIP_GAP: f32 = 3.0;
const GAP: f32 = 9.0;
const HINT_H: f32 = 28.0;

impl Hud {
    pub(crate) fn new(corner: Corner, packs: Vec<PackChip>, show_graph: bool) -> Result<Self> {
        let left_side = matches!(corner, Corner::TopLeft | Corner::BottomLeft);
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(hud_proc),
                hInstance: instance.into(),
                lpszClassName: w!("FeatherstrapHudPanel"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("FeatherstrapHudPanel"),
                w!("Featherstrap panel"),
                WS_POPUP,
                0,
                0,
                16,
                16,
                None,
                None,
                Some(instance.into()),
                None,
            )
            .context("panel window")?;

            let shared = Box::into_raw(Box::new(Shared {
                tab: Hit::default(),
                toggle: Hit::default(),
                chips: Vec::new(),
                panel: Hit::default(),
                open: false,
                visible: true,
                events: Vec::new(),
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, shared as isize);

            // Global hotkeys (work even while the game holds keyboard focus). MOD_NOREPEAT
            // so a held key does not fire repeatedly.
            let mods = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
            let hk = |id, vk: u32| RegisterHotKey(Some(hwnd), id, mods, vk).is_ok();
            let hotkeys = hk(1, VK_F.0 as u32) & hk(2, VK_LEFT.0 as u32) & hk(3, VK_RIGHT.0 as u32) & hk(4, VK_B.0 as u32);
            if !hotkeys {
                trace!("panel: some hotkeys could not be registered");
            }

            Ok(Self {
                hwnd,
                corner,
                left_side,
                show_graph,
                packs,
                shared,
                surface: None,
                slide: 0.0,
                last_anim: std::time::Instant::now(),
                last_paint: std::time::Instant::now() - std::time::Duration::from_secs(1),
                position: (i32::MIN, i32::MIN),
                shown: false,
                hotkeys,
                current: 0,
                rows: None,
                blur_on: false,
                mouse_locked: false,
            })
        }
    }

    pub(crate) fn hide(&mut self) {
        if self.shown {
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.shown = false;
        }
    }

    /// Puts the panel back above the blur overlay (both are topmost; last raised wins).
    pub(crate) fn raise(&self) {
        if self.shown {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// The user's requested actions since the last call (clicks and hotkeys turned into
    /// concrete picks and toggles).
    pub(crate) fn take_events(&mut self) -> Vec<HudEvent> {
        let raw = std::mem::take(unsafe { &mut (*self.shared).events });
        let mut out = Vec::new();
        for ev in raw {
            match ev {
                RawEvent::Blur => out.push(HudEvent::ToggleBlur),
                RawEvent::Pick(i) => {
                    if let Some(p) = self.packs.get(i) {
                        out.push(HudEvent::Pick(p.id.clone()));
                    }
                }
                RawEvent::Cycle(d) => {
                    if !self.packs.is_empty() {
                        let n = self.packs.len() as i32;
                        let i = ((self.current as i32 + d) % n + n) % n;
                        out.push(HudEvent::Pick(self.packs[i as usize].id.clone()));
                        // Open the panel on a cycle so the change is visible.
                        unsafe {
                            (*self.shared).open = true;
                            (*self.shared).visible = true;
                        }
                    }
                }
            }
        }
        out
    }

    /// Lays the panel out, animates the slide, repaints when needed and keeps the window in
    /// its corner. Called every loop turn while the target is active.
    pub(crate) fn update(&mut self, geo: &Geometry, dpi: u32, refresh_hz: f32, values: Option<&Values>, graph: &FrameGraph, state: HudState) {
        unsafe {
            let visible = (*self.shared).visible;
            if !visible {
                self.hide();
                return;
            }
            if self.surface.as_ref().is_none_or(|s| s.dpi != dpi) {
                self.surface = None;
                match Surface::new(dpi, self.px_w(dpi), self.px_h(dpi)) {
                    Ok(s) => self.surface = Some(s),
                    Err(e) => {
                        trace!("panel: {e:#}");
                        return;
                    }
                }
                self.last_paint = std::time::Instant::now() - std::time::Duration::from_secs(1);
            }

            // Follow the live state and detect changes.
            self.current = self.packs.iter().position(|p| p.id == state.current_pack).unwrap_or(self.current);
            let mut dirty = self.blur_on != state.blur_on || self.mouse_locked != state.mouse_locked;
            self.blur_on = state.blur_on;
            self.mouse_locked = state.mouse_locked;
            if let Some(values) = values {
                let rows = values.rows();
                if self.rows.as_ref() != Some(&rows) {
                    self.rows = Some(rows);
                    dirty = true;
                }
            }

            // Advance the slide animation.
            let now = std::time::Instant::now();
            let dt = (now - self.last_anim).as_secs_f32();
            self.last_anim = now;
            let target = if (*self.shared).open { 1.0 } else { 0.0 };
            let animating = (self.slide - target).abs() > 0.001;
            if animating {
                // ~5 Hz exponential-ish step; reaches the end in ~0.2 s.
                let step = (dt / 0.2).min(1.0);
                self.slide += (target - self.slide) * (step * 4.0).min(1.0);
                if (self.slide - target).abs() <= 0.01 {
                    self.slide = target;
                }
            }

            let due = now.duration_since(self.last_paint) >= std::time::Duration::from_millis(100);
            if dirty || animating || due || !self.shown {
                self.last_paint = now;
                self.repaint(refresh_hz, graph);
            }
            self.place(geo);
        }
    }

    fn px_w(&self, dpi: u32) -> i32 {
        ((PANEL_W + TAB_W) * dpi as f32 / 96.0).round() as i32
    }
    fn px_h(&self, dpi: u32) -> i32 {
        let packs = self.packs.len() as f32;
        let logical = PAD
            + 6.0 * PERF_ROW
            + if self.show_graph { GAP + GRAPH_H } else { 0.0 }
            + GAP
            + TOGGLE_ROW
            + GAP
            + packs * (CHIP_H + CHIP_GAP)
            + HINT_H
            + PAD;
        (logical * dpi as f32 / 96.0).round() as i32
    }

    /// Positions the window flush to the client's chosen edge and keeps the hit rects in the
    /// shared state in step with the current slide.
    unsafe fn place(&mut self, geo: &Geometry) {
        let Some(s) = self.surface.as_ref() else { return };
        let m = s.px(8.0);
        let (ww, wh) = (s.width, s.height);
        let x = if self.left_side { geo.x } else { geo.x + geo.w - ww };
        let y = match self.corner {
            Corner::TopLeft | Corner::TopRight => geo.y + m,
            _ => geo.y + geo.h - wh - m,
        };
        if self.position != (x, y) {
            let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
            self.position = (x, y);
        }
        if !self.shown {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            self.shown = true;
            self.raise();
        }
    }

    /// Group-local x of the panel's left edge, and of the tab's left edge, plus the slide
    /// offset applied to both.
    fn offsets(&self, s: &Surface) -> (i32, i32, i32) {
        let panel_w = s.px(PANEL_W);
        let tab_w = s.px(TAB_W);
        let slide_px = ((1.0 - self.slide) * panel_w as f32).round() as i32;
        if self.left_side {
            // panel at 0.., tab to its right; shut slides left.
            (0 - slide_px, panel_w - slide_px, panel_w)
        } else {
            // tab at 0.., panel to its right; shut slides right.
            (tab_w + slide_px, slide_px, panel_w)
        }
    }

    unsafe fn repaint(&mut self, refresh_hz: f32, graph: &FrameGraph) {
        // Snapshot everything the drawing and layout need before borrowing the surface.
        let rows = self.rows.clone().unwrap_or_else(|| core::array::from_fn(|_| "--".to_string()));
        let blur_on = self.blur_on;
        let current = self.current;
        let mouse_locked = self.mouse_locked;
        let show_graph = self.show_graph;
        let packs = self.packs.clone();
        let samples = graph.ordered();
        let graph_max = graph.max();

        let Some(s) = self.surface.as_ref() else { return };
        let (panel_x, tab_x, panel_w_px) = self.offsets(s);
        let (w, h) = (s.width, s.height);
        let panel_w = panel_w_px;
        let tab_w = s.px(TAB_W);
        let pad = s.px(PAD);
        let mut canvas = Canvas::new(w, h);

        // ---- panel background ----
        canvas.round_rect(Hit { x: panel_x, y: 0, w: panel_w, h }, s.px(11.0) as f32, PANEL, PANEL_ALPHA);

        let inner_x = panel_x + pad;
        let inner_w = panel_w - pad * 2;
        let mut texts: Vec<TextItem> = Vec::new();
        let mut y = s.px(PAD);

        // ---- performance rows ----
        let row_h = s.px(PERF_ROW);
        for (label, value) in PERF_LABELS.iter().zip(&rows) {
            texts.push(TextItem { s: label.to_string(), x: inner_x, y, right: false, bold: false, group: 0 });
            let accent = *label == "FPS";
            texts.push(TextItem { s: value.clone(), x: inner_x + inner_w, y, right: true, bold: true, group: if accent { 2 } else { 1 } });
            y += row_h;
        }

        // ---- frame-time graph ----
        if show_graph {
            y += s.px(GAP);
            let gh = s.px(GRAPH_H);
            self.draw_graph(&mut canvas, s, Hit { x: inner_x, y, w: inner_w, h: gh }, &samples, graph_max, refresh_hz);
            y += gh;
        }

        // ---- separator + motion-blur toggle ----
        y += s.px(GAP);
        canvas.fill_rect(inner_x, y, inner_w, s.px(1.0).max(1), SEP, 0.8);
        y += s.px(GAP);
        let toggle_h = s.px(16.0);
        let toggle_w = s.px(32.0);
        let tgl_x = panel_x + panel_w - pad - toggle_w;
        let tgl_y = y + (s.px(TOGGLE_ROW) - toggle_h) / 2 - s.px(4.0);
        texts.push(TextItem { s: "Motion blur".to_string(), x: inner_x, y: tgl_y - s.px(1.0), right: false, bold: false, group: 1 });
        self.draw_toggle(&mut canvas, s, Hit { x: tgl_x, y: tgl_y, w: toggle_w, h: toggle_h }, blur_on);
        // Hit rect for the toggle (a bit padded for easy clicking).
        (*self.shared).toggle = Hit { x: tgl_x - s.px(6.0), y: tgl_y - s.px(6.0), w: toggle_w + s.px(12.0), h: toggle_h + s.px(12.0) };
        y += s.px(TOGGLE_ROW);

        // ---- pack chips ----
        y += s.px(GAP) / 2;
        let chip_h = s.px(CHIP_H);
        let chip_gap = s.px(CHIP_GAP);
        let dot_r = s.px(4.0) as f32;
        let mut chips: Vec<(Hit, usize)> = Vec::new();
        for (i, pack) in packs.iter().enumerate() {
            let cy = y;
            let hit = Hit { x: panel_x + s.px(6.0), y: cy, w: panel_w - s.px(12.0), h: chip_h };
            if i == current {
                canvas.round_rect(hit, s.px(6.0) as f32, CHIP_ON, 1.0);
            }
            let dcx = inner_x as f32 + dot_r + s.px(1.0) as f32;
            let dcy = cy as f32 + chip_h as f32 / 2.0;
            canvas.disc(dcx, dcy, dot_r, cost_colour(&pack.cost), 1.0);
            let name_x = inner_x + s.px(16.0);
            let name_y = cy + (chip_h - s.label_h) / 2;
            texts.push(TextItem { s: pack.name.clone(), x: name_x, y: name_y, right: false, bold: i == current, group: if i == current { 2 } else { 1 } });
            chips.push((hit, i));
            y += chip_h + chip_gap;
        }
        (*self.shared).chips = chips;

        // ---- hint when the game holds the mouse ----
        if mouse_locked {
            y += s.px(4.0);
            texts.push(TextItem { s: "Mouse held: Ctrl+Alt+<-/-> packs, Ctrl+Alt+B blur".to_string(), x: inner_x, y, right: false, bold: false, group: 0 });
        }

        // ---- arrow tab ----
        self.draw_tab(&mut canvas, s, tab_x, tab_w);
        let tab_h = s.px(TAB_H);
        (*self.shared).tab = Hit { x: tab_x, y: (h - tab_h) / 2, w: tab_w, h: tab_h };
        (*self.shared).panel = Hit { x: panel_x, y: 0, w: panel_w, h };

        // ---- composite text groups over the shapes ----
        let surface = self.surface.as_mut().unwrap();
        for (group, colour) in [(0u8, LABEL), (1, TEXT), (2, ACCENT)] {
            let cover = surface.text_coverage(&texts, group);
            for (i, &cov) in cover.iter().enumerate() {
                if cov > 0.0 {
                    let (x, yy) = ((i as i32 % w), (i as i32 / w));
                    // A touch of lift so light text on the dark panel does not read thin.
                    canvas.blend(x, yy, colour, cov.powf(0.85));
                }
            }
        }

        // ---- pack into the premultiplied output bitmap ----
        let count = (w * h) as usize;
        let out = std::slice::from_raw_parts_mut(surface.out_bits, count);
        for (i, p) in canvas.px.iter().enumerate() {
            let a = p[3].clamp(0.0, 1.0);
            let b = |c: f32| (c * a).round().clamp(0.0, 255.0) as u32;
            out[i] = ((a * 255.0).round() as u32) << 24 | b(p[0]) << 16 | b(p[1]) << 8 | b(p[2]);
        }
        // The scratch text bitmap is currently selected; put the output bitmap back so
        // UpdateLayeredWindow shows the right one.
        SelectObject(surface.dc, surface.out_bitmap.into());
        surface.selected_text = false;

        let size = SIZE { cx: w, cy: h };
        let origin = POINT::default();
        let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
        let _ = UpdateLayeredWindow(self.hwnd, None, None, Some(&size), Some(surface.dc), Some(&origin), COLORREF(0), Some(&blend), ULW_ALPHA);

        if let Some(path) = crate::dump::panel_due() {
            let mut rgba = Vec::with_capacity(count * 4);
            for p in &canvas.px {
                let a = p[3].clamp(0.0, 1.0);
                let c = |v: f32| v.round().clamp(0.0, 255.0) as u8;
                rgba.extend_from_slice(&[c(p[0]), c(p[1]), c(p[2]), (a * 255.0) as u8]);
            }
            let _ = write_png(&path, w as u32, h as u32, 4, &rgba);
        }
    }

    fn draw_graph(&self, canvas: &mut Canvas, s: &Surface, rect: Hit, samples: &[f32], max: f32, refresh_hz: f32) {
        let Hit { x, y, w, h } = rect;
        canvas.round_rect(rect, s.px(4.0) as f32, [0x08 as f32, 0x0e as f32, 0x1a as f32], 0.6);
        let refresh_ms = if refresh_hz > 1.0 { 1000.0 / refresh_hz } else { 16.67 };
        // Scale so both the samples and the refresh line fit, with a little headroom.
        let top_ms = max.max(refresh_ms * 1.6).max(refresh_ms + 4.0);
        let inner = h - s.px(6.0);
        let base_y = y + h - s.px(3.0);
        let to_y = |ms: f32| base_y - ((ms / top_ms).clamp(0.0, 1.0) * inner as f32) as i32;
        // Faint reference line at the display's frame interval.
        let ry = to_y(refresh_ms);
        for xx in (x + s.px(2.0))..(x + w - s.px(2.0)) {
            canvas.blend(xx, ry, LABEL, 0.33);
        }
        // One thin bar per sample, newest at the right.
        if !samples.is_empty() {
            let plot_x0 = x + s.px(2.0);
            let plot_w = (w - s.px(4.0)).max(1);
            let n = samples.len().min(plot_w as usize);
            let shown = &samples[samples.len() - n..];
            for (i, &ms) in shown.iter().enumerate() {
                let bx = plot_x0 + (i as i64 * (plot_w - 1) as i64 / (n.max(2) - 1) as i64) as i32;
                let sy = to_y(ms);
                let over = ms > refresh_ms * 1.5;
                let col = if over { [0xe0 as f32, 0x60 as f32, 0x3b as f32] } else { ACCENT };
                for yy in sy..=base_y {
                    canvas.blend(bx, yy, col, if over { 0.9 } else { 0.7 });
                }
            }
        }
    }

    fn draw_toggle(&self, canvas: &mut Canvas, s: &Surface, rect: Hit, on: bool) {
        let Hit { x, y, w, h } = rect;
        let track = if on { ACCENT } else { TRACK_OFF };
        canvas.round_rect(rect, h as f32 / 2.0, track, if on { 0.95 } else { 0.8 });
        let r = h as f32 / 2.0 - s.px(2.0) as f32;
        let cx = if on { x as f32 + w as f32 - r - s.px(2.0) as f32 } else { x as f32 + r + s.px(2.0) as f32 };
        canvas.disc(cx, y as f32 + h as f32 / 2.0, r, [0xf2 as f32, 0xf6 as f32, 0xff as f32], 1.0);
    }

    /// The arrow tab, with a chevron pointing the way a click will move the panel.
    fn draw_tab(&self, canvas: &mut Canvas, s: &Surface, tab_x: i32, tab_w: i32) {
        let tab_h = s.px(TAB_H);
        let ty = (s.height - tab_h) / 2;
        // Round only the outer corners by drawing a rounded rect then clipping visually is
        // awkward; a plain rounded rect reads fine at this size.
        canvas.round_rect(Hit { x: tab_x, y: ty, w: tab_w, h: tab_h }, s.px(5.0) as f32, PANEL, PANEL_ALPHA);
        // Chevron: open -> tip points toward the screen edge (click to close); shut -> tip
        // points inward (click to open).
        let open = unsafe { (*self.shared).open };
        let cx = tab_x as f32 + tab_w as f32 / 2.0;
        let cy = s.height as f32 / 2.0;
        let a = s.px(4.0) as f32;
        let tip_left = if self.left_side { open } else { !open };
        let (x_tip, x_base) = if tip_left { (cx - a, cx + a) } else { (cx + a, cx - a) };
        canvas.triangle([(x_tip, cy), (x_base, cy - a * 1.4), (x_base, cy + a * 1.4)], ACCENT, 0.95);
    }
}

impl Drop for Hud {
    fn drop(&mut self) {
        unsafe {
            if self.hotkeys {
                for id in 1..=4 {
                    let _ = UnregisterHotKey(Some(self.hwnd), id);
                }
            }
            SetWindowLongPtrW(self.hwnd, GWLP_USERDATA, 0);
            let _ = DestroyWindow(self.hwnd);
            if !self.shared.is_null() {
                drop(Box::from_raw(self.shared));
            }
        }
    }
}
