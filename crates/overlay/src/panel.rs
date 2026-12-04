//! The stats readout: a tiny click-through layered window in a corner of the target's
//! client area, drawn with GDI into a 32-bit bitmap. Works with or without the blur.

use anyhow::{anyhow, Context, Result};
use windows::core::w;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontIndirectW, DeleteDC, DeleteObject, EnumFontFamiliesExW,
    GdiFlush, GetTextExtentPoint32W, GetTextMetricsW, SelectObject, SetBkMode, SetTextColor, TextOutW,
    ANTIALIASED_QUALITY, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, BLENDFUNCTION, DEFAULT_CHARSET, DIB_RGB_COLORS,
    HBITMAP, HDC, HFONT, HGDIOBJ, LOGFONTW, TEXTMETRICW, TRANSPARENT,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, SetWindowPos, ShowWindow, UpdateLayeredWindow,
    HTTRANSPARENT, HWND_TOPMOST, MA_NOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE,
    SWP_NOZORDER, SW_HIDE, SW_SHOWNOACTIVATE, ULW_ALPHA, WM_MOUSEACTIVATE, WM_NCHITTEST, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};

use crate::dump::{trace, write_png};
use crate::win::Geometry;
use crate::Corner;

const PANEL: [f32; 3] = [0x0d as f32, 0x14 as f32, 0x22 as f32];
const PANEL_ALPHA: f32 = 0.85;
const TEXT: [f32; 3] = [0xe7 as f32, 0xed as f32, 0xf7 as f32];
const LABEL: [f32; 3] = [0x9a as f32, 0xa7 as f32, 0xbf as f32];
const ACCENT: [f32; 3] = [0x6e as f32, 0xa8 as f32, 0xff as f32];

const LABELS: [&str; 6] = ["FPS", "Frame", "1% low", "CPU", "GPU", "RAM"];
/// Widest value each row can show; the panel is sized for these so it never changes size.
const WIDEST: [&str; 6] = ["0000", "000.0 ms", "0000", "100%", "100%", "00000 MB"];

#[derive(Clone, Copy, Default)]
pub(crate) struct Values {
    pub fps: f32,
    /// The rate is at the display's refresh rate, the most the capture can count.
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

unsafe extern "system" fn panel_proc(hwnd: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match message {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, message, wparam, lparam),
    }
}

/// Fonts, bitmap and measurements for one DPI.
struct Surface {
    dpi: u32,
    dc: HDC,
    bitmap: HBITMAP,
    old_bitmap: HGDIOBJ,
    bits: *mut u32,
    width: i32,
    height: i32,
    label_font: HFONT,
    value_font: HFONT,
    pad_x: i32,
    pad_y: i32,
    row_pitch: i32,
    radius: f32,
    margin: i32,
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old_bitmap);
            let _ = DeleteObject(self.bitmap.into());
            let _ = DeleteObject(self.label_font.into());
            let _ = DeleteObject(self.value_font.into());
            let _ = DeleteDC(self.dc);
        }
    }
}

pub(crate) struct Panel {
    hwnd: HWND,
    corner: Corner,
    surface: Option<Surface>,
    rows: Option<[String; 6]>,
    painted: bool,
    position: (i32, i32),
    shown: bool,
}

impl Panel {
    pub(crate) fn new(corner: Corner) -> Result<Self> {
        unsafe {
            let instance = GetModuleHandleW(None)?;
            let class = WNDCLASSW {
                lpfnWndProc: Some(panel_proc),
                hInstance: instance.into(),
                lpszClassName: w!("FeatherstrapStatsPanel"),
                ..Default::default()
            };
            RegisterClassW(&class); // fails harmlessly when already registered
            let hwnd = CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("FeatherstrapStatsPanel"),
                w!("Featherstrap stats"),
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
            .context("stats window")?;
            Ok(Self { hwnd, corner, surface: None, rows: None, painted: false, position: (i32::MIN, i32::MIN), shown: false })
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

    /// Puts the panel back above the blur overlay (both are topmost; the last one raised wins).
    pub(crate) fn raise(&self) {
        if self.shown {
            unsafe {
                let _ = SetWindowPos(self.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
    }

    /// Keeps the panel in its corner of the client area. `values` is given about four
    /// times a second; the bitmap is redrawn only when a shown number changed.
    pub(crate) fn update(&mut self, geo: &Geometry, dpi: u32, values: Option<&Values>) {
        unsafe {
            if self.surface.as_ref().is_none_or(|s| s.dpi != dpi) {
                self.surface = None;
                self.painted = false;
                match Surface::new(dpi) {
                    Ok(surface) => self.surface = Some(surface),
                    Err(e) => {
                        trace!("stats panel: {e:#}");
                        return;
                    }
                }
            }
            if let Some(values) = values {
                let rows = values.rows();
                if self.rows.as_ref() != Some(&rows) {
                    self.rows = Some(rows);
                    self.painted = false;
                }
            }
            let (Some(surface), Some(rows)) = (self.surface.as_mut(), self.rows.as_ref()) else { return };

            let (w, h, m) = (surface.width, surface.height, surface.margin);
            let x = match self.corner {
                Corner::TopLeft | Corner::BottomLeft => geo.x + m,
                Corner::TopRight | Corner::BottomRight => geo.x + geo.w - m - w,
            };
            let y = match self.corner {
                Corner::TopLeft | Corner::TopRight => geo.y + m,
                Corner::BottomLeft | Corner::BottomRight => geo.y + geo.h - m - h,
            };

            if !self.painted {
                surface.paint(rows);
                let size = SIZE { cx: w, cy: h };
                let origin = POINT::default();
                let place = POINT { x, y };
                let blend = BLENDFUNCTION { BlendOp: 0, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: 1 };
                let updated = UpdateLayeredWindow(
                    self.hwnd,
                    None,
                    Some(&place),
                    Some(&size),
                    Some(surface.dc),
                    Some(&origin),
                    COLORREF(0),
                    Some(&blend),
                    ULW_ALPHA,
                );
                if updated.is_ok() {
                    self.painted = true;
                    self.position = (x, y);
                }
                if let Some(path) = crate::dump::panel_due() {
                    let _ = write_png(&path, w as u32, h as u32, 4, &surface.straight_rgba());
                }
            }
            if self.position != (x, y) {
                let _ = SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER);
                self.position = (x, y);
            }
            if !self.shown && self.painted {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
                self.shown = true;
                self.raise();
            }
        }
    }
}

impl Drop for Panel {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe extern "system" fn font_found(_: *const LOGFONTW, _: *const TEXTMETRICW, _: u32, lparam: LPARAM) -> i32 {
    *(lparam.0 as *mut bool) = true;
    0
}

fn face(name: &str) -> [u16; 32] {
    let mut out = [0u16; 32];
    for (slot, unit) in out.iter_mut().take(31).zip(name.encode_utf16()) {
        *slot = unit;
    }
    out
}

impl Surface {
    unsafe fn new(dpi: u32) -> Result<Self> {
        let scale = dpi as f32 / 96.0;
        let px = |v: f32| (v * scale).round() as i32;

        let dc = CreateCompatibleDC(None);
        if dc.is_invalid() {
            return Err(anyhow!("no memory DC"));
        }

        // Windows 11 has the variable Segoe UI; fall back to the classic one.
        let mut probe = LOGFONTW { lfCharSet: DEFAULT_CHARSET, lfFaceName: face("Segoe UI Variable Text"), ..Default::default() };
        let mut has_variable = false;
        EnumFontFamiliesExW(dc, &probe, Some(font_found), LPARAM(&mut has_variable as *mut bool as isize), 0);
        probe.lfFaceName = face(if has_variable { "Segoe UI Variable Text" } else { "Segoe UI" });
        probe.lfHeight = -px(13.0);
        probe.lfQuality = ANTIALIASED_QUALITY;
        probe.lfWeight = 400;
        let label_font = CreateFontIndirectW(&probe);
        probe.lfWeight = 600;
        let value_font = CreateFontIndirectW(&probe);

        let measure = |font: HFONT, texts: &[&str]| -> (i32, i32) {
            let old = SelectObject(dc, font.into());
            let mut widest = 0;
            for text in texts {
                let wide: Vec<u16> = text.encode_utf16().collect();
                let mut size = SIZE::default();
                let _ = GetTextExtentPoint32W(dc, &wide, &mut size);
                widest = widest.max(size.cx);
            }
            let mut metrics = TEXTMETRICW::default();
            let _ = GetTextMetricsW(dc, &mut metrics);
            SelectObject(dc, old);
            (widest, metrics.tmHeight)
        };
        let (label_w, label_h) = measure(label_font, &LABELS);
        let (value_w, value_h) = measure(value_font, &WIDEST);
        let (pad_x, pad_y) = (px(12.0), px(9.0));
        let row_pitch = label_h.max(value_h) + px(3.0);
        let width = pad_x * 2 + label_w + px(18.0) + value_w;
        let height = pad_y * 2 + row_pitch * LABELS.len() as i32 - px(3.0);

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
        let mut bits = std::ptr::null_mut();
        let bitmap = match CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0) {
            Ok(bitmap) if !bits.is_null() => bitmap,
            _ => {
                let _ = DeleteObject(label_font.into());
                let _ = DeleteObject(value_font.into());
                let _ = DeleteDC(dc);
                return Err(anyhow!("no bitmap for the stats panel"));
            }
        };
        let old_bitmap = SelectObject(dc, bitmap.into());
        SetBkMode(dc, TRANSPARENT);
        Ok(Self {
            dpi,
            dc,
            bitmap,
            old_bitmap,
            bits: bits as *mut u32,
            width,
            height,
            label_font,
            value_font,
            pad_x,
            pad_y,
            row_pitch,
            radius: 9.0 * scale,
            margin: px(12.0),
        })
    }

    unsafe fn pixels(&self) -> &[u32] {
        std::slice::from_raw_parts(self.bits, (self.width * self.height) as usize)
    }

    unsafe fn pixels_mut(&mut self) -> &mut [u32] {
        std::slice::from_raw_parts_mut(self.bits, (self.width * self.height) as usize)
    }

    /// Draws the panel as premultiplied BGRA. GDI text has no alpha, so the text is first
    /// drawn as coverage masks (labels in the red channel, values in green, the FPS value
    /// in blue, on black) and the real colours are composed from those per pixel.
    unsafe fn paint(&mut self, rows: &[String; 6]) {
        self.pixels_mut().fill(0);
        let draw = |font: HFONT, mask: u32, text: &str, right_edge: Option<i32>, y: i32| {
            let wide: Vec<u16> = text.encode_utf16().collect();
            let old = SelectObject(self.dc, font.into());
            SetTextColor(self.dc, COLORREF(mask));
            let x = match right_edge {
                Some(right) => {
                    let mut size = SIZE::default();
                    let _ = GetTextExtentPoint32W(self.dc, &wide, &mut size);
                    right - size.cx
                }
                None => self.pad_x,
            };
            let _ = TextOutW(self.dc, x, y, &wide);
            SelectObject(self.dc, old);
        };
        for (i, (label, value)) in LABELS.iter().zip(rows).enumerate() {
            let y = self.pad_y + self.row_pitch * i as i32;
            draw(self.label_font, 0x0000_00ff, label, None, y);
            draw(self.value_font, if i == 0 { 0x00ff_0000 } else { 0x0000_ff00 }, value, Some(self.width - self.pad_x), y);
        }
        let _ = GdiFlush();

        let (w, h, r) = (self.width as f32, self.height as f32, self.radius);
        let width = self.width as usize;
        for (i, pixel) in self.pixels_mut().iter_mut().enumerate() {
            let (x, y) = ((i % width) as f32 + 0.5, (i / width) as f32 + 0.5);
            // Coverage of the rounded rectangle at this pixel (distance to the edge, one pixel soft).
            let dx = ((x - w / 2.0).abs() - (w / 2.0 - r)).max(0.0);
            let dy = ((y - h / 2.0).abs() - (h / 2.0 - r)).max(0.0);
            let inside = (r - (dx * dx + dy * dy).sqrt() + 0.5).clamp(0.0, 1.0);
            let panel_alpha = inside * PANEL_ALPHA;

            // Light text on a dark panel looks thin when blended on encoded values; lift the coverage a little.
            let lift = |c: u32| ((c & 0xff) as f32 / 255.0).powf(0.8);
            let (label, value, accent) = (lift(*pixel >> 16), lift(*pixel >> 8), lift(*pixel));
            let text_alpha = (label + value + accent).min(1.0) * inside;
            let mut out = [0f32; 3];
            for (c, slot) in out.iter_mut().enumerate() {
                let text = (LABEL[c] * label + TEXT[c] * value + ACCENT[c] * accent) * inside;
                *slot = text + PANEL[c] * panel_alpha * (1.0 - text_alpha);
            }
            let alpha = text_alpha + panel_alpha * (1.0 - text_alpha);
            let byte = |v: f32| v.round().clamp(0.0, 255.0) as u32;
            *pixel = byte(alpha * 255.0) << 24 | byte(out[0]) << 16 | byte(out[1]) << 8 | byte(out[2]);
        }
    }

    /// Debug: the bitmap as straight-alpha RGBA bytes.
    unsafe fn straight_rgba(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.pixels().len() * 4);
        for &pixel in self.pixels().iter() {
            let a = pixel >> 24;
            let un = |c: u32| ((c & 0xff) * 255).checked_div(a).unwrap_or(0).min(255) as u8;
            out.extend_from_slice(&[un(pixel >> 16), un(pixel >> 8), un(pixel), a as u8]);
        }
        out
    }
}
