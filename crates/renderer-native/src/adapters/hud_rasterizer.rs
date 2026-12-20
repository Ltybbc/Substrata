//! Win32 GDI offscreen rasterizer producing crisp anti-aliased RGBA8 glass HUD cards.
//!
//! All text uses `shared_protocol::i18n` for 100% EN/RU localization and full Cyrillic support.

use crate::adapters::system_metrics::SystemMetrics;
use crate::domain::hud::{
    HudHoverTarget, HudMoodState, HudNowPlayingState, HudSceneInfoState, BRUSH_BTN_CLEAR,
    BRUSH_BTN_OBSTACLE, BRUSH_BTN_OFF, BRUSH_BTN_REPEL, BRUSH_BTN_VORTEX, HUD_BRUSH_BASE_H,
    HUD_BRUSH_BASE_W, HUD_CLOCK_BASE_H, HUD_CLOCK_BASE_W, HUD_MOOD_WAVE_BASE_H,
    HUD_MOOD_WAVE_BASE_W, HUD_NOW_PLAYING_BASE_H, HUD_NOW_PLAYING_BASE_W,
    HUD_NOW_PLAYING_EXPANDED_H, HUD_NOW_PLAYING_EXPANDED_W, HUD_SCENE_BASE_H, HUD_SCENE_BASE_W,
    HUD_SYSTEM_BASE_H, HUD_SYSTEM_BASE_W, HUD_THUMBNAIL_SIZE, HUD_TOGGLE_BASE_H,
    HUD_TOGGLE_BASE_W, LocalRect, NP_BTN_NEXT, NP_BTN_PLAY_PAUSE, NP_BTN_PREV, NP_BTN_VOL_DOWN,
    NP_BTN_VOL_UP, NP_THUMB_RECT, NP_VOL_TRACK, TOGGLE_BTN_INTERACTIVE, TOGGLE_BTN_LOCK_POS,
};
use chrono::{Datelike, Local, Timelike};
use shared_protocol::config::{
    AppLocale, AtmosphereCycleConfig, CanvasBrushMode, ClockFormat, ShaderId,
};
use shared_protocol::i18n::{
    localized_month, localized_preset_name, localized_weekday, tr, tr_format, TextKey,
};
use shared_protocol::ipc::{AudioMoodState, MediaPlaybackStatus};
use shared_protocol::mood_catalog::mood_display_name;
use windows::core::w;
use windows::Win32::Foundation::RECT;
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, CreateFontW, DeleteDC, DeleteObject, DrawTextW,
    GdiFlush, SelectObject, SetBkMode, SetTextColor, ANTIALIASED_QUALITY, BITMAPINFO,
    BITMAPINFOHEADER, BI_RGB, CLIP_DEFAULT_PRECIS, DEFAULT_CHARSET, DIB_RGB_COLORS,
    DRAW_TEXT_FORMAT, DT_CENTER, DT_END_ELLIPSIS, DT_LEFT, DT_NOPREFIX, DT_SINGLELINE, DT_VCENTER,
    HBITMAP, HDC, HFONT, HGDIOBJ, OUT_DEFAULT_PRECIS, TRANSPARENT,
};

use std::cell::RefCell;
use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};

struct CompatibleDc(HDC);

impl CompatibleDc {
    fn new() -> Option<Self> {
        let hdc = unsafe { CreateCompatibleDC(None) };
        if hdc.0.is_null() {
            None
        } else {
            Some(Self(hdc))
        }
    }

    fn raw(&self) -> HDC {
        self.0
    }
}

impl Drop for CompatibleDc {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteDC(self.0);
        }
    }
}

struct GdiCache {
    dc: Option<CompatibleDc>,
    fonts: HashMap<(i32, i32), GdiFont>,
    utf16_scratch: Vec<u16>,
}

impl GdiCache {
    fn new() -> Self {
        Self {
            dc: CompatibleDc::new(),
            fonts: HashMap::with_capacity(16),
            utf16_scratch: Vec::with_capacity(128),
        }
    }

    fn dc(&mut self) -> Option<HDC> {
        if self.dc.is_none() {
            self.dc = CompatibleDc::new();
        }
        self.dc.as_ref().map(CompatibleDc::raw)
    }

    fn get_or_create_font(&mut self, font_px: i32, weight: i32) -> Option<HGDIOBJ> {
        let key = (font_px, weight);
        if !self.fonts.contains_key(&key) {
            if self.fonts.len() >= 64 {
                self.fonts.clear();
            }
            let font = GdiFont::create(font_px, weight)?;
            self.fonts.insert(key, font);
        }
        self.fonts.get(&key).map(GdiFont::as_gdi_obj)
    }
}

thread_local! {
    static GDI_CACHE: RefCell<GdiCache> = RefCell::new(GdiCache::new());
}

#[inline]
fn hash_quantized_color(h: &mut impl Hasher, c: [f32; 4]) {
    let r = ((c[0].clamp(0.0, 1.0) * 255.0) as u8) & 0xFC;
    let g = ((c[1].clamp(0.0, 1.0) * 255.0) as u8) & 0xFC;
    let b = ((c[2].clamp(0.0, 1.0) * 255.0) as u8) & 0xFC;
    (r, g, b).hash(h);
}

#[inline]
fn hash_rgb8(h: &mut impl Hasher, c: [f32; 4]) {
    color_to_rgb8(c).hash(h);
}

struct DibBitmap(HBITMAP);

impl DibBitmap {
    fn create(hdc: HDC, w: i32, h: i32) -> Option<(Self, *mut std::ffi::c_void)> {
        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down DIB
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        match unsafe { CreateDIBSection(Some(hdc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0) } {
            Ok(h) if !h.0.is_null() && !bits.is_null() => Some((Self(h), bits)),
            _ => None,
        }
    }

    fn as_gdi_obj(&self) -> HGDIOBJ {
        self.0.into()
    }
}

impl Drop for DibBitmap {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

struct GdiFont(HFONT);

impl GdiFont {
    fn create(font_px: i32, weight: i32) -> Option<Self> {
        let hfont = unsafe {
            CreateFontW(
                -font_px,
                0,
                0,
                0,
                weight,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                ANTIALIASED_QUALITY,
                0,
                w!("Segoe UI"),
            )
        };
        if hfont.0.is_null() {
            None
        } else {
            Some(Self(hfont))
        }
    }

    fn as_gdi_obj(&self) -> HGDIOBJ {
        self.0.into()
    }
}

impl Drop for GdiFont {
    fn drop(&mut self) {
        unsafe {
            let _ = DeleteObject(self.0.into());
        }
    }
}

struct SelectedObject {
    hdc: HDC,
    prev: HGDIOBJ,
}

impl SelectedObject {
    fn select(hdc: HDC, obj: HGDIOBJ) -> Self {
        let prev = unsafe { SelectObject(hdc, obj) };
        Self { hdc, prev }
    }
}

impl Drop for SelectedObject {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.hdc, self.prev);
        }
    }
}

/// Premultiplied-alpha RGBA8 card canvas.
pub struct HudCanvas {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl HudCanvas {
    fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            rgba: vec![0u8; (width * height * 4) as usize],
        }
    }

    /// Draws an anti-aliased rounded frosted glass card background with 1px highlight border.
    fn draw_glass_card(&mut self, radius: f32) {
        let w = self.width as f32;
        let h = self.height as f32;
        let hw = w * 0.5 - 1.5;
        let hh = h * 0.5 - 1.5;

        for y in 0..self.height {
            for x in 0..self.width {
                let px = x as f32 + 0.5 - w * 0.5;
                let py = y as f32 + 0.5 - h * 0.5;
                let qx = px.abs() - hw + radius;
                let qy = py.abs() - hh + radius;
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;

                if d > 1.2 {
                    continue;
                }
                let cov = (1.0 - (d + 0.5).clamp(0.0, 1.0)).clamp(0.0, 1.0);
                // Vertical subtle tint from top to bottom.
                let v = y as f32 / h;
                let mut r = 10.0 + (1.0 - v) * 8.0;
                let mut g = 14.0 + (1.0 - v) * 10.0;
                let mut b = 22.0 + (1.0 - v) * 14.0;
                let mut a = cov * 168.0;

                // Crisp 1px top/perimeter glass edge.
                let border = (1.0 - (d + 0.6).abs() / 1.25).clamp(0.0, 1.0);
                if border > 0.01 {
                    let edge_boost = if py < 0.0 { 0.42 } else { 0.24 };
                    let ba = border * edge_boost * cov;
                    r = r * (1.0 - ba) + 215.0 * ba;
                    g = g * (1.0 - ba) + 232.0 * ba;
                    b = b * (1.0 - ba) + 255.0 * ba;
                    a = a.max(ba * 235.0);
                }

                let af = (a / 255.0).clamp(0.0, 1.0);
                let idx = ((y * self.width + x) * 4) as usize;
                self.rgba[idx] = (r * af).round().clamp(0.0, 255.0) as u8;
                self.rgba[idx + 1] = (g * af).round().clamp(0.0, 255.0) as u8;
                self.rgba[idx + 2] = (b * af).round().clamp(0.0, 255.0) as u8;
                self.rgba[idx + 3] = (af * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }

    fn blend_pixel(&mut self, x: i32, y: i32, col: [u8; 3], alpha: f32) {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 || alpha <= 0.002 {
            return;
        }
        let idx = ((y as u32 * self.width + x as u32) * 4) as usize;
        let src_a = alpha.clamp(0.0, 1.0);
        let inv_a = 1.0 - src_a;
        let dst_a = self.rgba[idx + 3] as f32 / 255.0;
        let out_a = (src_a + dst_a * inv_a).clamp(0.0, 1.0);
        if out_a <= 1e-5 {
            return;
        }
        for c in 0..3 {
            let src_p = (col[c] as f32 / 255.0) * src_a;
            let dst_p = self.rgba[idx + c] as f32 / 255.0;
            let out_p = (src_p + dst_p * inv_a).min(out_a);
            self.rgba[idx + c] = (out_p * 255.0).round().clamp(0.0, 255.0) as u8;
        }
        self.rgba[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    fn draw_rounded_rect(&mut self, x0: f32, y0: f32, w: f32, h: f32, radius: f32, col: [u8; 3], opacity: f32) {
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let hw = w * 0.5;
        let hh = h * 0.5;
        let min_x = (x0.floor() as i32 - 1).max(0);
        let max_x = ((x0 + w).ceil() as i32 + 1).min(self.width as i32);
        let min_y = (y0.floor() as i32 - 1).max(0);
        let max_y = ((y0 + h).ceil() as i32 + 1).min(self.height as i32);

        for y in min_y..max_y {
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let py = y as f32 + 0.5 - cy;
                let qx = px.abs() - hw + radius;
                let qy = py.abs() - hh + radius;
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                if d <= 1.0 {
                    let cov = (1.0 - (d + 0.5).clamp(0.0, 1.0)) * opacity;
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    fn draw_rounded_border(
        &mut self,
        x0: f32,
        y0: f32,
        w: f32,
        h: f32,
        radius: f32,
        thickness: f32,
        col: [u8; 3],
        opacity: f32,
    ) {
        let cx = x0 + w * 0.5;
        let cy = y0 + h * 0.5;
        let hw = w * 0.5;
        let hh = h * 0.5;
        let min_x = (x0.floor() as i32 - 2).max(0);
        let max_x = ((x0 + w).ceil() as i32 + 2).min(self.width as i32);
        let min_y = (y0.floor() as i32 - 2).max(0);
        let max_y = ((y0 + h).ceil() as i32 + 2).min(self.height as i32);
        let half_t = thickness * 0.5;
        for y in min_y..max_y {
            for x in min_x..max_x {
                let px = x as f32 + 0.5 - cx;
                let py = y as f32 + 0.5 - cy;
                let qx = px.abs() - hw + radius;
                let qy = py.abs() - hh + radius;
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                let edge_d = d.abs() - half_t;
                if edge_d <= 1.0 {
                    let cov = (1.0 - (edge_d + 0.5).clamp(0.0, 1.0)) * opacity;
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    fn draw_circle(&mut self, cx: f32, cy: f32, r: f32, col: [u8; 3], opacity: f32) {
        let min_x = ((cx - r).floor() as i32 - 1).max(0);
        let max_x = ((cx + r).ceil() as i32 + 1).min(self.width as i32);
        let min_y = ((cy - r).floor() as i32 - 1).max(0);
        let max_y = ((cy + r).ceil() as i32 + 1).min(self.height as i32);
        for y in min_y..max_y {
            for x in min_x..max_x {
                let d = (x as f32 + 0.5 - cx).hypot(y as f32 + 0.5 - cy) - r;
                if d <= 1.0 {
                    let cov = (1.0 - (d + 0.5).clamp(0.0, 1.0)) * opacity;
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    fn draw_line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, col: [u8; 3], opacity: f32) {
        let dx = x1 - x0;
        let dy = y1 - y0;
        let len_sq = dx * dx + dy * dy;
        let half_w = width * 0.5;
        let min_x = (x0.min(x1) - half_w - 2.0).floor().max(0.0) as i32;
        let max_x = (x0.max(x1) + half_w + 2.0).ceil().min(self.width as f32) as i32;
        let min_y = (y0.min(y1) - half_w - 2.0).floor().max(0.0) as i32;
        let max_y = (y0.max(y1) + half_w + 2.0).ceil().min(self.height as f32) as i32;
        for y in min_y..max_y {
            for x in min_x..max_x {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let t = if len_sq > 1e-6 {
                    (((px - x0) * dx + (py - y0) * dy) / len_sq).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let d = (px - (x0 + dx * t)).hypot(py - (y0 + dy * t)) - half_w;
                if d <= 1.0 {
                    let cov = (1.0 - (d + 0.5).clamp(0.0, 1.0)) * opacity;
                    self.blend_pixel(x, y, col, cov);
                }
            }
        }
    }

    fn draw_triangle(&mut self, a: (f32, f32), b: (f32, f32), c: (f32, f32), col: [u8; 3], opacity: f32) {
        let min_x = a.0.min(b.0).min(c.0).floor().max(0.0) as i32;
        let max_x = a.0.max(b.0).max(c.0).ceil().min(self.width as f32) as i32;
        let min_y = a.1.min(b.1).min(c.1).floor().max(0.0) as i32;
        let max_y = a.1.max(b.1).max(c.1).ceil().min(self.height as f32) as i32;
        let edge = |p0: (f32, f32), p1: (f32, f32), p: (f32, f32)| -> f32 {
            (p.0 - p0.0) * (p1.1 - p0.1) - (p.1 - p0.1) * (p1.0 - p0.0)
        };
        let area = edge(a, b, c);
        if area.abs() < 1e-4 {
            return;
        }
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let p = (x as f32 + 0.5, y as f32 + 0.5);
                let w0 = edge(b, c, p) / area;
                let w1 = edge(c, a, p) / area;
                let w2 = edge(a, b, p) / area;
                if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    self.blend_pixel(x, y, col, opacity);
                }
            }
        }
    }

    fn draw_lock_icon(&mut self, cx: f32, cy: f32, unlocked: bool, col: [u8; 3], opacity: f32) {
        // Lock body
        self.draw_rounded_rect(cx - 7.5, cy - 1.5, 15.0, 11.5, 2.5, col, opacity);
        // Shackle arc (raised & shifted right when unlocked)
        let sx = if unlocked { cx + 2.0 } else { cx };
        let sy = if unlocked { cy - 6.0 } else { cy - 4.0 };
        let steps = 16;
        for i in 0..steps {
            let t0 = std::f32::consts::PI + (i as f32 / steps as f32) * std::f32::consts::PI;
            let t1 = std::f32::consts::PI + ((i + 1) as f32 / steps as f32) * std::f32::consts::PI;
            self.draw_line(
                sx + t0.cos() * 4.5,
                sy + t0.sin() * 4.5,
                sx + t1.cos() * 4.5,
                sy + t1.sin() * 4.5,
                2.0,
                col,
                opacity,
            );
        }
        // Left vertical leg
        self.draw_line(sx - 4.5, sy, sx - 4.5, cy - 1.0, 2.0, col, opacity);
        if !unlocked {
            self.draw_line(sx + 4.5, sy, sx + 4.5, cy - 1.0, 2.0, col, opacity);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn blit_rgba_rounded(
        &mut self,
        src: &[u8],
        src_w: u32,
        src_h: u32,
        rect: LocalRect,
        radius: f32,
    ) {
        if src_w == 0 || src_h == 0 || src.len() < (src_w as usize * src_h as usize * 4) {
            return;
        }
        let cx = rect.x + rect.w * 0.5;
        let cy = rect.y + rect.h * 0.5;
        let hw = rect.w * 0.5;
        let hh = rect.h * 0.5;
        let x0 = rect.x.floor().max(0.0) as i32;
        let x1 = (rect.x + rect.w).ceil().min(self.width as f32) as i32;
        let y0 = rect.y.floor().max(0.0) as i32;
        let y1 = (rect.y + rect.h).ceil().min(self.height as f32) as i32;

        for y in y0..y1 {
            let py = y as f32 + 0.5;
            let sy = (((py - rect.y) / rect.h) * (src_h as f32 - 1.0))
                .clamp(0.0, (src_h - 1) as f32) as u32;
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let qx = (px - cx).abs() - hw + radius;
                let qy = (py - cy).abs() - hh + radius;
                let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - radius;
                if d > 1.0 {
                    continue;
                }
                let cov = (1.0 - (d + 0.5).clamp(0.0, 1.0)).clamp(0.0, 1.0);
                let sx = (((px - rect.x) / rect.w) * (src_w as f32 - 1.0))
                    .clamp(0.0, (src_w - 1) as f32) as u32;
                let sidx = ((sy * src_w + sx) * 4) as usize;
                let sa = (src[sidx + 3] as f32 / 255.0) * cov;
                self.blend_pixel(x, y, [src[sidx], src[sidx + 1], src[sidx + 2]], sa);
            }
        }
    }

    fn draw_button_bg(&mut self, rect: LocalRect, radius: f32, active: bool, hovered: bool, acc: [u8; 3], enabled: bool) {
        let alpha_mul = if enabled { 1.0 } else { 0.48 };
        if active {
            self.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, radius, acc, 0.90 * alpha_mul);
        } else if hovered && enabled {
            self.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, radius, [255, 255, 255], 0.16);
            self.draw_rounded_border(rect.x, rect.y, rect.w, rect.h, radius, 1.2, acc, 0.72);
        } else {
            self.draw_rounded_rect(rect.x, rect.y, rect.w, rect.h, radius, [255, 255, 255], 0.08 * alpha_mul);
            self.draw_rounded_border(rect.x, rect.y, rect.w, rect.h, radius, 1.0, [220, 232, 248], 0.16 * alpha_mul);
        }
    }

    /// Renders UTF-8 text into a tight rectangle using GDI anti-aliased luminance alpha.
    #[allow(clippy::too_many_arguments)]
    fn draw_text(
        &mut self,
        text: &str,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        font_px: i32,
        weight: i32,
        col: [u8; 3],
        alpha_mul: f32,
        align_flags: DRAW_TEXT_FORMAT,
    ) {
        if text.is_empty() || w <= 2 || h <= 2 {
            return;
        }
        let tw = w as usize;
        let th = h as usize;

        GDI_CACHE.with(|cache_cell| {
            let mut cache = cache_cell.borrow_mut();
            let Some(hdc) = cache.dc() else {
                return;
            };
            let Some((dib, bits)) = DibBitmap::create(hdc, w, h) else {
                return;
            };
            let _sel_bm = SelectedObject::select(hdc, dib.as_gdi_obj());
            let font_obj = cache.get_or_create_font(font_px, weight);
            let _sel_font = font_obj.map(|obj| SelectedObject::select(hdc, obj));

            cache.utf16_scratch.clear();
            cache.utf16_scratch.extend(text.encode_utf16());

            unsafe {
                let _ = SetBkMode(hdc, TRANSPARENT);
                let _ = SetTextColor(hdc, windows::Win32::Foundation::COLORREF(0x00FF_FFFF));

                let mut rc = RECT {
                    left: 0,
                    top: 0,
                    right: w,
                    bottom: h,
                };
                let flags = align_flags | DT_SINGLELINE | DT_NOPREFIX | DT_END_ELLIPSIS;
                DrawTextW(hdc, &mut cache.utf16_scratch, &mut rc, flags);
                let _ = GdiFlush();

                let pixels = std::slice::from_raw_parts(bits.cast::<u8>(), tw * th * 4);
                for row in 0..th {
                    for col_x in 0..tw {
                        let s_idx = (row * tw + col_x) * 4;
                        let lum = (pixels[s_idx] as f32 * 0.114
                            + pixels[s_idx + 1] as f32 * 0.587
                            + pixels[s_idx + 2] as f32 * 0.299)
                            / 255.0;
                        if lum > 0.01 {
                            self.blend_pixel(x + col_x as i32, y + row as i32, col, lum * alpha_mul);
                        }
                    }
                }
            }
        });
    }
}

fn color_to_rgb8(c: [f32; 4]) -> [u8; 3] {
    [
        (c[0].clamp(0.0, 1.0) * 255.0) as u8,
        (c[1].clamp(0.0, 1.0) * 255.0) as u8,
        (c[2].clamp(0.0, 1.0) * 255.0) as u8,
    ]
}

/// Builds a zero-allocation hash key for the Clock & Date widget from a cached timestamp.
pub fn build_clock_card_key(
    now: &chrono::DateTime<Local>,
    locale: AppLocale,
    format: ClockFormat,
    accent: [f32; 4],
) -> u64 {
    let mut h = DefaultHasher::new();
    0xC10Cu16.hash(&mut h);
    now.year().hash(&mut h);
    now.month().hash(&mut h);
    now.day().hash(&mut h);
    now.hour().hash(&mut h);
    now.minute().hash(&mut h);
    locale.as_u8().hash(&mut h);
    (format as u8).hash(&mut h);
    hash_rgb8(&mut h, accent);
    h.finish()
}

/// Formats localized time and date strings (called only when the clock hash changes).
pub fn format_clock_strings(
    now: &chrono::DateTime<Local>,
    locale: AppLocale,
    format: ClockFormat,
) -> (String, String) {
    let time_str = match format {
        ClockFormat::H24 => format!("{:02}:{:02}", now.hour(), now.minute()),
        ClockFormat::H12 => {
            let (is_pm, hour12) = now.hour12();
            format!(
                "{:02}:{:02} {}",
                hour12,
                now.minute(),
                if is_pm { "PM" } else { "AM" }
            )
        }
    };
    let wd = localized_weekday(locale, now.weekday().num_days_from_monday());
    let mo = localized_month(locale, now.month());
    let date_str = match locale {
        AppLocale::En => format!("{wd}, {mo} {}", now.day()),
        AppLocale::Ru => format!("{wd}, {} {mo}", now.day()),
    };
    (time_str, date_str)
}

pub fn rasterize_clock_card(time_str: &str, date_str: &str, accent: [f32; 4]) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_CLOCK_BASE_W, HUD_CLOCK_BASE_H);
    c.draw_glass_card(22.0);
    let acc = color_to_rgb8(accent);
    c.draw_rounded_rect(22.0, 32.0, 5.0, 86.0, 2.5, acc, 0.92);
    c.draw_text(
        time_str,
        42,
        18,
        HUD_CLOCK_BASE_W as i32 - 60,
        78,
        68,
        600,
        [244, 248, 255],
        0.98,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        date_str,
        44,
        96,
        HUD_CLOCK_BASE_W as i32 - 62,
        34,
        22,
        400,
        [190, 206, 224],
        0.90,
        DT_LEFT | DT_VCENTER,
    );
    c
}

/// Builds a zero-allocation hash key for the Now Playing (SMTC) widget.
pub fn build_now_playing_key(
    locale: AppLocale,
    np: &HudNowPlayingState,
    accent: [f32; 4],
    effective_palette: [[f32; 4]; 4],
) -> u64 {
    let mut h = DefaultHasher::new();
    1u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    np.available.hash(&mut h);
    np.title.hash(&mut h);
    (np.status as u8).hash(&mut h);
    np.artist.hash(&mut h);
    hash_quantized_color(&mut h, accent);
    for c in effective_palette {
        hash_quantized_color(&mut h, c);
    }
    h.finish()
}

pub fn rasterize_now_playing_card(
    locale: AppLocale,
    np: &HudNowPlayingState,
    accent: [f32; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_NOW_PLAYING_BASE_W, HUD_NOW_PLAYING_BASE_H);
    c.draw_glass_card(18.0);
    let acc = color_to_rgb8(accent);
    c.draw_rounded_rect(18.0, 18.0, 5.0, HUD_NOW_PLAYING_BASE_H as f32 - 36.0, 2.5, acc, 0.96);

    let (header, title, subtitle) = if np.available && !np.title.trim().is_empty() {
        let hdr = if np.status == MediaPlaybackStatus::Paused {
            tr(locale, TextKey::HudPausedHeader)
        } else {
            tr(locale, TextKey::HudNowPlayingHeader)
        };
        let sub = if np.artist.trim().is_empty() {
            ""
        } else {
            np.artist.as_str()
        };
        (hdr, np.title.as_str(), sub)
    } else {
        (
            tr(locale, TextKey::HudNowPlayingHeader),
            tr(locale, TextKey::HudNoMediaTitle),
            tr(locale, TextKey::HudNoMediaSubtitle),
        )
    };

    c.draw_text(
        header,
        36,
        14,
        HUD_NOW_PLAYING_BASE_W as i32 - 54,
        18,
        12,
        700,
        acc,
        0.96,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        title,
        36,
        34,
        HUD_NOW_PLAYING_BASE_W as i32 - 54,
        32,
        24,
        600,
        [244, 248, 255],
        0.98,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        subtitle,
        36,
        66,
        HUD_NOW_PLAYING_BASE_W as i32 - 54,
        24,
        16,
        400,
        [182, 198, 218],
        0.88,
        DT_LEFT | DT_VCENTER,
    );
    c
}

/// Builds a zero-allocation hash key for the System Monitor widget.
pub fn build_system_monitor_key(locale: AppLocale, metrics: SystemMetrics) -> u64 {
    let mut h = DefaultHasher::new();
    2u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    (metrics.cpu_percent.round() as i32).hash(&mut h);
    (metrics.ram_percent.round() as i32).hash(&mut h);
    h.finish()
}

fn bar_color_for_pct(pct: f32) -> [u8; 3] {
    if pct >= 85.0 {
        [244, 96, 96]
    } else if pct >= 65.0 {
        [245, 182, 74]
    } else {
        [52, 216, 200]
    }
}

pub fn rasterize_system_monitor_card(locale: AppLocale, metrics: SystemMetrics) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_SYSTEM_BASE_W, HUD_SYSTEM_BASE_H);
    c.draw_glass_card(18.0);

    let cpu_label = tr(locale, TextKey::HudCpuLabel);
    let ram_label = tr(locale, TextKey::HudRamLabel);
    let cpu_val = format!("{:.0}%", metrics.cpu_percent.clamp(0.0, 100.0));
    let ram_val = format!("{:.0}%", metrics.ram_percent.clamp(0.0, 100.0));

    let bar_x = 84.0f32;
    let bar_w = HUD_SYSTEM_BASE_W as f32 - 154.0;

    // CPU row
    c.draw_text(cpu_label, 22, 18, 56, 28, 17, 700, [196, 210, 228], 0.94, DT_LEFT | DT_VCENTER);
    c.draw_rounded_rect(bar_x, 27.0, bar_w, 10.0, 5.0, [255, 255, 255], 0.14);
    let cpu_fill = (metrics.cpu_percent.clamp(0.0, 100.0) / 100.0) * bar_w;
    if cpu_fill > 2.0 {
        c.draw_rounded_rect(bar_x, 27.0, cpu_fill.max(8.0), 10.0, 5.0, bar_color_for_pct(metrics.cpu_percent), 0.95);
    }
    c.draw_text(&cpu_val, HUD_SYSTEM_BASE_W as i32 - 62, 18, 46, 28, 17, 600, [244, 248, 255], 0.98, DT_LEFT | DT_VCENTER);

    // RAM row
    c.draw_text(ram_label, 22, 58, 56, 28, 17, 700, [196, 210, 228], 0.94, DT_LEFT | DT_VCENTER);
    c.draw_rounded_rect(bar_x, 67.0, bar_w, 10.0, 5.0, [255, 255, 255], 0.14);
    let ram_fill = (metrics.ram_percent.clamp(0.0, 100.0) / 100.0) * bar_w;
    if ram_fill > 2.0 {
        c.draw_rounded_rect(bar_x, 67.0, ram_fill.max(8.0), 10.0, 5.0, bar_color_for_pct(metrics.ram_percent), 0.95);
    }
    c.draw_text(&ram_val, HUD_SYSTEM_BASE_W as i32 - 62, 58, 46, 28, 17, 600, [244, 248, 255], 0.98, DT_LEFT | DT_VCENTER);

    c
}

/// Builds a zero-allocation hash key for the Scene & Atmosphere quick-indicator HUD badge.
pub fn build_scene_badge_key(
    now_hour: u32,
    locale: AppLocale,
    info: &HudSceneInfoState,
    shader: &ShaderId,
    cycle: &AtmosphereCycleConfig,
    accent: [f32; 4],
) -> u64 {
    let hour = if cycle.enabled { now_hour } else { 0 };
    let resolved_tod = cycle.time_of_day.resolve_for_hour(hour);
    let mut h = DefaultHasher::new();
    3u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    info.preset_id.hash(&mut h);
    info.preset_name.hash(&mut h);
    info.active_voices.hash(&mut h);
    shader.hash(&mut h);
    cycle.enabled.hash(&mut h);
    (resolved_tod as u8).hash(&mut h);
    (cycle.weather as u8).hash(&mut h);
    hash_rgb8(&mut h, accent);
    h.finish()
}

pub fn rasterize_scene_badge_card(
    locale: AppLocale,
    info: &HudSceneInfoState,
    shader: &ShaderId,
    cycle: &AtmosphereCycleConfig,
    accent: [f32; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_SCENE_BASE_W, HUD_SCENE_BASE_H);
    c.draw_glass_card(18.0);
    let acc = color_to_rgb8(accent);
    c.draw_rounded_rect(18.0, 18.0, 5.0, HUD_SCENE_BASE_H as f32 - 36.0, 2.5, acc, 0.94);

    let header = tr(locale, TextKey::HudSceneHeader);
    let preset_title = localized_preset_name(locale, &info.preset_id, &info.preset_name);
    let count_str = info.active_voices.to_string();
    let voices = tr_format(locale, TextKey::HudSceneVoices, &[("count", &count_str)]);
    let subtitle = if cycle.enabled {
        let tod = cycle
            .time_of_day
            .resolve_for_hour(Local::now().hour())
            .display_name_localized(locale);
        let wx = cycle.weather.display_name_localized(locale);
        format!("{tod} · {wx} · {voices}")
    } else {
        format!("{} · {voices}", shader.display_name_localized(locale))
    };

    c.draw_text(
        header,
        36,
        14,
        HUD_SCENE_BASE_W as i32 - 54,
        18,
        12,
        700,
        acc,
        0.96,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        preset_title,
        36,
        34,
        HUD_SCENE_BASE_W as i32 - 54,
        32,
        22,
        600,
        [244, 248, 255],
        0.98,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        &subtitle,
        36,
        66,
        HUD_SCENE_BASE_W as i32 - 54,
        24,
        15,
        400,
        [182, 198, 218],
        0.88,
        DT_LEFT | DT_VCENTER,
    );
    c
}

/// Builds a zero-allocation hash key for the dual-action Master Control Pill.
pub fn build_interactive_toggle_key(
    locale: AppLocale,
    interactive: bool,
    lock_positions: bool,
    hovered: Option<HudHoverTarget>,
    accent: [f32; 4],
) -> u64 {
    let mut h = DefaultHasher::new();
    4u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    interactive.hash(&mut h);
    lock_positions.hash(&mut h);
    hovered.map(|v| v as u8).hash(&mut h);
    hash_rgb8(&mut h, accent);
    h.finish()
}

pub fn rasterize_interactive_toggle_card(
    locale: AppLocale,
    interactive: bool,
    lock_positions: bool,
    hovered: Option<HudHoverTarget>,
    accent: [f32; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_TOGGLE_BASE_W, HUD_TOGGLE_BASE_H);
    c.draw_glass_card(24.0);
    let acc = color_to_rgb8(accent);
    let hov_int = hovered == Some(HudHoverTarget::InteractiveToggle);
    let hov_lock = hovered == Some(HudHoverTarget::LockPositions);

    // Subtle divider separating the two pill controls.
    c.draw_rounded_rect(154.0, 11.0, 1.0, 30.0, 0.5, [255, 255, 255], 0.14);

    // Left half: Interactive click-capture toggle.
    if hov_int {
        c.draw_rounded_rect(
            TOGGLE_BTN_INTERACTIVE.x,
            TOGGLE_BTN_INTERACTIVE.y,
            TOGGLE_BTN_INTERACTIVE.w,
            TOGGLE_BTN_INTERACTIVE.h,
            19.0,
            [255, 255, 255],
            0.12,
        );
    }
    let int_col = if interactive { acc } else { [164, 180, 202] };
    c.draw_circle(24.0, 26.0, 5.0, int_col, if interactive { 0.95 } else { 0.55 });
    let label = if interactive {
        tr(locale, TextKey::HudInteractiveOn)
    } else {
        tr(locale, TextKey::HudInteractiveOff)
    };
    c.draw_text(
        label,
        36,
        10,
        112,
        32,
        12,
        600,
        if interactive {
            [244, 248, 255]
        } else {
            [184, 198, 218]
        },
        0.96,
        DT_LEFT | DT_VCENTER,
    );

    // Right half: Desktop HUD position Lock / Unlock button.
    let unlocked = !lock_positions;
    if unlocked {
        c.draw_rounded_rect(
            TOGGLE_BTN_LOCK_POS.x,
            TOGGLE_BTN_LOCK_POS.y,
            TOGGLE_BTN_LOCK_POS.w,
            TOGGLE_BTN_LOCK_POS.h,
            19.0,
            acc,
            if hov_lock { 0.34 } else { 0.24 },
        );
        c.draw_rounded_border(
            TOGGLE_BTN_LOCK_POS.x,
            TOGGLE_BTN_LOCK_POS.y,
            TOGGLE_BTN_LOCK_POS.w,
            TOGGLE_BTN_LOCK_POS.h,
            19.0,
            1.2,
            acc,
            0.78,
        );
    } else if hov_lock {
        c.draw_rounded_rect(
            TOGGLE_BTN_LOCK_POS.x,
            TOGGLE_BTN_LOCK_POS.y,
            TOGGLE_BTN_LOCK_POS.w,
            TOGGLE_BTN_LOCK_POS.h,
            19.0,
            [255, 255, 255],
            0.12,
        );
    }
    let lock_col = if unlocked { acc } else { [176, 192, 214] };
    c.draw_lock_icon(178.0, 27.0, unlocked, lock_col, 0.96);
    let lock_label = if unlocked {
        tr(locale, TextKey::HudLockPosUnlocked)
    } else {
        tr(locale, TextKey::HudLockPosLocked)
    };
    c.draw_text(
        lock_label,
        196,
        10,
        80,
        32,
        12,
        600,
        if unlocked {
            [244, 248, 255]
        } else {
            [184, 198, 218]
        },
        0.96,
        DT_LEFT | DT_VCENTER,
    );
    c
}

/// Builds a content key for the `mood_wave` Desktop HUD widget (quantizing palette RGB to step 4
/// so smooth morphing updates live dots/bar smoothly without excessive GDI rasterization).
pub fn build_mood_wave_key(
    locale: AppLocale,
    mood: &HudMoodState,
    palette: [[f32; 4]; 4],
) -> u64 {
    let mut h = DefaultHasher::new();
    5u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    (mood.state as u8).hash(&mut h);
    mood.mood_index.hash(&mut h);
    for c in palette {
        hash_quantized_color(&mut h, c);
    }
    h.finish()
}

/// Rasterizes the static glass card, localized mood title, live 4-color palette dots & gradient bar,
/// and waveform trough backdrop for the `mood_wave` widget (waveform drawn live in WGSL Mode 2).
pub fn rasterize_mood_wave_card(
    locale: AppLocale,
    mood: &HudMoodState,
    palette: [[f32; 4]; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_MOOD_WAVE_BASE_W, HUD_MOOD_WAVE_BASE_H);
    c.draw_glass_card(18.0);
    let p1 = color_to_rgb8(palette[1]);

    // Header
    c.draw_text(
        tr(locale, TextKey::HudMoodWaveHeader),
        22,
        11,
        240,
        16,
        10,
        700,
        p1,
        0.95,
        DT_LEFT | DT_VCENTER,
    );

    // Mood display name from the 100-mood catalog (localized via i18n) or status fallback.
    let label = match (mood.state, mood.mood_index) {
        (AudioMoodState::Disabled, _) => tr(locale, TextKey::HudMoodDisabled),
        (_, Some(idx)) => mood_display_name(locale, idx as usize),
        (AudioMoodState::OverriddenByCoverArt, None) => tr(locale, TextKey::HudMoodCoverSync),
        _ => tr(locale, TextKey::HudMoodWaiting),
    };
    c.draw_text(
        label,
        22,
        27,
        304,
        24,
        19,
        600,
        [244, 248, 255],
        0.98,
        DT_LEFT | DT_VCENTER,
    );

    // 4 live palette indicator dots (top-right).
    let dot_start_x = HUD_MOOD_WAVE_BASE_W as f32 - 90.0;
    for (i, &col) in palette.iter().enumerate() {
        let rgb = color_to_rgb8(col);
        let cx = dot_start_x + i as f32 * 22.0;
        let cy = 34.0;
        c.draw_circle(cx, cy, 7.5, rgb, 0.98);
        c.draw_rounded_border(cx - 7.5, cy - 7.5, 15.0, 15.0, 7.5, 1.0, [255, 255, 255], 0.34);
    }

    // Smooth 4-stop horizontal palette ribbon bar.
    let bar_x = 22usize;
    let bar_w = (HUD_MOOD_WAVE_BASE_W - 44) as usize;
    let bar_y0 = 55i32;
    let bar_y1 = 59i32;
    for dx in 0..bar_w {
        let t = dx as f32 / (bar_w.saturating_sub(1).max(1) as f32);
        let scaled = t * 3.0;
        let seg = (scaled.floor() as usize).min(2);
        let frac = scaled - seg as f32;
        let a = palette[seg];
        let b = palette[seg + 1];
        let r = ((a[0] + (b[0] - a[0]) * frac).clamp(0.0, 1.0) * 255.0) as u8;
        let g = ((a[1] + (b[1] - a[1]) * frac).clamp(0.0, 1.0) * 255.0) as u8;
        let bl = ((a[2] + (b[2] - a[2]) * frac).clamp(0.0, 1.0) * 255.0) as u8;
        let end_fade = (dx.min(bar_w - 1 - dx) as f32 / 6.0).clamp(0.25, 1.0);
        for y in bar_y0..bar_y1 {
            c.blend_pixel((bar_x + dx) as i32, y, [r, g, bl], 0.92 * end_fade);
        }
    }

    // Subtle recessed trough backing for the live GPU waveform (WGSL Mode 2 draws on top).
    c.draw_rounded_rect(
        18.0,
        66.0,
        HUD_MOOD_WAVE_BASE_W as f32 - 36.0,
        46.0,
        10.0,
        [255, 255, 255],
        0.045,
    );
    c.draw_rounded_border(
        18.0,
        66.0,
        HUD_MOOD_WAVE_BASE_W as f32 - 36.0,
        46.0,
        10.0,
        1.0,
        [255, 255, 255],
        0.10,
    );

    c
}

/// Builds a zero-allocation hash key for the Desktop Brush Controls HUD widget.
pub fn build_brush_controls_key(
    locale: AppLocale,
    brush_mode: CanvasBrushMode,
    hovered: Option<HudHoverTarget>,
    interactive: bool,
    accent: [f32; 4],
) -> u64 {
    let mut h = DefaultHasher::new();
    6u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    (brush_mode as u8).hash(&mut h);
    hovered.map(|v| v as u8).hash(&mut h);
    interactive.hash(&mut h);
    hash_rgb8(&mut h, accent);
    h.finish()
}

pub fn rasterize_brush_controls_card(
    locale: AppLocale,
    brush_mode: CanvasBrushMode,
    hovered: Option<HudHoverTarget>,
    interactive: bool,
    accent: [f32; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_BRUSH_BASE_W, HUD_BRUSH_BASE_H);
    c.draw_glass_card(16.0);
    let acc = color_to_rgb8(accent);
    c.draw_text(
        tr(locale, TextKey::HudBrushHeader),
        18,
        10,
        HUD_BRUSH_BASE_W as i32 - 36,
        20,
        11,
        700,
        if interactive { acc } else { [152, 168, 190] },
        if interactive { 0.96 } else { 0.72 },
        DT_LEFT | DT_VCENTER,
    );

    let defs = [
        (
            BRUSH_BTN_OFF,
            tr(locale, TextKey::BrushModeOff),
            brush_mode == CanvasBrushMode::Off,
            hovered == Some(HudHoverTarget::BrushOff),
            false,
        ),
        (
            BRUSH_BTN_VORTEX,
            tr(locale, TextKey::BrushModeVortex),
            brush_mode == CanvasBrushMode::Vortex,
            hovered == Some(HudHoverTarget::BrushVortex),
            false,
        ),
        (
            BRUSH_BTN_REPEL,
            tr(locale, TextKey::BrushModeRepel),
            brush_mode == CanvasBrushMode::Repel,
            hovered == Some(HudHoverTarget::BrushRepel),
            false,
        ),
        (
            BRUSH_BTN_OBSTACLE,
            tr(locale, TextKey::HudBrushObstacleShort),
            brush_mode == CanvasBrushMode::Obstacle,
            hovered == Some(HudHoverTarget::BrushObstacle),
            false,
        ),
        (
            BRUSH_BTN_CLEAR,
            tr(locale, TextKey::HudBrushClearShort),
            false,
            hovered == Some(HudHoverTarget::BrushClear),
            true,
        ),
    ];

    for (rect, label, active, is_hov, is_clear) in defs {
        let btn_acc = if is_clear && is_hov { [244, 92, 108] } else { acc };
        c.draw_button_bg(rect, 9.0, active, is_hov, btn_acc, interactive);
        let text_col = if active {
            [10, 20, 24]
        } else if is_clear && is_hov && interactive {
            [255, 168, 178]
        } else if interactive {
            [236, 242, 250]
        } else {
            [168, 180, 198]
        };
        c.draw_text(
            label,
            rect.x as i32 + 4,
            rect.y as i32,
            rect.w as i32 - 8,
            rect.h as i32,
            13,
            if active { 700 } else { 500 },
            text_col,
            0.96,
            DT_CENTER | DT_VCENTER,
        );
    }

    c
}

/// Builds a zero-allocation hash key for the Expanded Now Playing (SMTC) widget.
pub fn build_now_playing_expanded_key(
    locale: AppLocale,
    np: &HudNowPlayingState,
    hovered: Option<HudHoverTarget>,
    interactive: bool,
    accent: [f32; 4],
    effective_palette: [[f32; 4]; 4],
) -> u64 {
    let thumb_hash: u64 = np
        .thumbnail_rgba
        .as_ref()
        .map(|b| {
            b.iter()
                .step_by(97)
                .fold(0u64, |acc, &v| acc.wrapping_mul(131).wrapping_add(v as u64))
        })
        .unwrap_or(0);
    let vol_pct = (np.system_volume.clamp(0.0, 1.0) * 100.0).round() as i32;
    let mut h = DefaultHasher::new();
    7u8.hash(&mut h);
    locale.as_u8().hash(&mut h);
    np.available.hash(&mut h);
    np.title.hash(&mut h);
    np.artist.hash(&mut h);
    (np.status as u8).hash(&mut h);
    thumb_hash.hash(&mut h);
    vol_pct.hash(&mut h);
    hovered.map(|v| v as u8).hash(&mut h);
    interactive.hash(&mut h);
    hash_quantized_color(&mut h, accent);
    for c in effective_palette {
        hash_quantized_color(&mut h, c);
    }
    h.finish()
}

pub fn rasterize_now_playing_expanded_card(
    locale: AppLocale,
    np: &HudNowPlayingState,
    hovered: Option<HudHoverTarget>,
    interactive: bool,
    accent: [f32; 4],
) -> HudCanvas {
    let mut c = HudCanvas::new(HUD_NOW_PLAYING_EXPANDED_W, HUD_NOW_PLAYING_EXPANDED_H);
    c.draw_glass_card(18.0);
    let acc = color_to_rgb8(accent);

    // Album art thumbnail or stylish fallback plate.
    if let Some(ref thumb) = np.thumbnail_rgba {
        if thumb.len() >= (HUD_THUMBNAIL_SIZE * HUD_THUMBNAIL_SIZE * 4) as usize {
            c.blit_rgba_rounded(
                thumb,
                HUD_THUMBNAIL_SIZE,
                HUD_THUMBNAIL_SIZE,
                NP_THUMB_RECT,
                12.0,
            );
            c.draw_rounded_border(
                NP_THUMB_RECT.x,
                NP_THUMB_RECT.y,
                NP_THUMB_RECT.w,
                NP_THUMB_RECT.h,
                12.0,
                1.0,
                [255, 255, 255],
                0.20,
            );
        } else {
            draw_thumb_placeholder(&mut c, acc);
        }
    } else {
        draw_thumb_placeholder(&mut c, acc);
    }

    let (header, title, subtitle) = if np.available && !np.title.trim().is_empty() {
        let hdr = if np.status == MediaPlaybackStatus::Paused {
            tr(locale, TextKey::HudPausedHeader)
        } else {
            tr(locale, TextKey::HudNowPlayingHeader)
        };
        (hdr, np.title.as_str(), np.artist.as_str())
    } else {
        (
            tr(locale, TextKey::HudNowPlayingHeader),
            tr(locale, TextKey::HudNoMediaTitle),
            tr(locale, TextKey::HudNoMediaSubtitle),
        )
    };

    c.draw_text(
        header,
        112,
        20,
        HUD_NOW_PLAYING_EXPANDED_W as i32 - 130,
        18,
        11,
        700,
        acc,
        0.96,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        title,
        112,
        40,
        HUD_NOW_PLAYING_EXPANDED_W as i32 - 130,
        30,
        21,
        600,
        [244, 248, 255],
        0.98,
        DT_LEFT | DT_VCENTER,
    );
    c.draw_text(
        subtitle,
        112,
        70,
        HUD_NOW_PLAYING_EXPANDED_W as i32 - 130,
        24,
        15,
        400,
        [182, 198, 218],
        0.88,
        DT_LEFT | DT_VCENTER,
    );

    // Subtle divider between track info and controls.
    c.draw_rounded_rect(
        18.0,
        106.0,
        HUD_NOW_PLAYING_EXPANDED_W as f32 - 36.0,
        1.0,
        0.5,
        [255, 255, 255],
        0.11,
    );

    let icon_col = if interactive { [244, 248, 255] } else { [170, 182, 198] };
    // Previous button
    c.draw_button_bg(
        NP_BTN_PREV,
        9.0,
        false,
        hovered == Some(HudHoverTarget::NpPrev),
        acc,
        interactive,
    );
    let px = NP_BTN_PREV.x + NP_BTN_PREV.w * 0.5;
    let py = NP_BTN_PREV.y + NP_BTN_PREV.h * 0.5;
    c.draw_rounded_rect(px - 7.5, py - 6.0, 2.5, 12.0, 0.8, icon_col, 0.96);
    c.draw_triangle((px - 4.0, py), (px + 6.5, py - 6.0), (px + 6.5, py + 6.0), icon_col, 0.96);

    // Play / Pause primary button
    c.draw_button_bg(
        NP_BTN_PLAY_PAUSE,
        10.0,
        true,
        hovered == Some(HudHoverTarget::NpPlayPause),
        acc,
        interactive,
    );
    let cx = NP_BTN_PLAY_PAUSE.x + NP_BTN_PLAY_PAUSE.w * 0.5;
    let cy = NP_BTN_PLAY_PAUSE.y + NP_BTN_PLAY_PAUSE.h * 0.5;
    let pp_col = [10, 20, 24];
    if np.status == MediaPlaybackStatus::Playing {
        c.draw_rounded_rect(cx - 6.0, cy - 6.5, 4.0, 13.0, 1.0, pp_col, 0.98);
        c.draw_rounded_rect(cx + 2.0, cy - 6.5, 4.0, 13.0, 1.0, pp_col, 0.98);
    } else {
        c.draw_triangle((cx - 4.5, cy - 7.0), (cx - 4.5, cy + 7.0), (cx + 7.0, cy), pp_col, 0.98);
    }

    // Next button
    c.draw_button_bg(
        NP_BTN_NEXT,
        9.0,
        false,
        hovered == Some(HudHoverTarget::NpNext),
        acc,
        interactive,
    );
    let nx = NP_BTN_NEXT.x + NP_BTN_NEXT.w * 0.5;
    let ny = NP_BTN_NEXT.y + NP_BTN_NEXT.h * 0.5;
    c.draw_triangle((nx - 6.5, ny - 6.0), (nx - 6.5, ny + 6.0), (nx + 4.0, ny), icon_col, 0.96);
    c.draw_rounded_rect(nx + 5.0, ny - 6.0, 2.5, 12.0, 0.8, icon_col, 0.96);

    // Volume minus button
    c.draw_button_bg(
        NP_BTN_VOL_DOWN,
        7.0,
        false,
        hovered == Some(HudHoverTarget::NpVolDown),
        acc,
        interactive,
    );
    c.draw_text(
        "−",
        NP_BTN_VOL_DOWN.x as i32,
        NP_BTN_VOL_DOWN.y as i32 - 1,
        NP_BTN_VOL_DOWN.w as i32,
        NP_BTN_VOL_DOWN.h as i32,
        17,
        600,
        icon_col,
        0.95,
        DT_CENTER | DT_VCENTER,
    );

    // Volume slider track & thumb
    let track_x = NP_VOL_TRACK.x + 8.0;
    let track_w = NP_VOL_TRACK.w - 16.0;
    let track_y = NP_VOL_TRACK.y + NP_VOL_TRACK.h * 0.5 - 3.0;
    let vol = np.system_volume.clamp(0.0, 1.0);
    c.draw_rounded_rect(track_x, track_y, track_w, 6.0, 3.0, [255, 255, 255], 0.16);
    if vol > 0.01 {
        c.draw_rounded_rect(
            track_x,
            track_y,
            (track_w * vol).max(6.0),
            6.0,
            3.0,
            acc,
            if interactive { 0.95 } else { 0.58 },
        );
    }
    let knob_x = track_x + track_w * vol;
    let knob_y = track_y + 3.0;
    let knob_r = if hovered == Some(HudHoverTarget::NpVolTrack) && interactive {
        7.5
    } else {
        6.0
    };
    c.draw_circle(
        knob_x,
        knob_y,
        knob_r,
        if interactive { [244, 248, 255] } else { [180, 194, 212] },
        0.98,
    );

    // Volume plus button
    c.draw_button_bg(
        NP_BTN_VOL_UP,
        7.0,
        false,
        hovered == Some(HudHoverTarget::NpVolUp),
        acc,
        interactive,
    );
    c.draw_text(
        "+",
        NP_BTN_VOL_UP.x as i32,
        NP_BTN_VOL_UP.y as i32 - 1,
        NP_BTN_VOL_UP.w as i32,
        NP_BTN_VOL_UP.h as i32,
        16,
        600,
        icon_col,
        0.95,
        DT_CENTER | DT_VCENTER,
    );

    // Volume percentage readout
    let vol_str = format!("{}%", (vol * 100.0).round() as i32);
    c.draw_text(
        &vol_str,
        394,
        118,
        38,
        28,
        12,
        600,
        [198, 212, 230],
        0.92,
        DT_CENTER | DT_VCENTER,
    );

    c
}

fn draw_thumb_placeholder(c: &mut HudCanvas, acc: [u8; 3]) {
    c.draw_rounded_rect(
        NP_THUMB_RECT.x,
        NP_THUMB_RECT.y,
        NP_THUMB_RECT.w,
        NP_THUMB_RECT.h,
        12.0,
        [28, 38, 56],
        0.92,
    );
    c.draw_rounded_border(
        NP_THUMB_RECT.x,
        NP_THUMB_RECT.y,
        NP_THUMB_RECT.w,
        NP_THUMB_RECT.h,
        12.0,
        1.2,
        acc,
        0.38,
    );
    let cx = NP_THUMB_RECT.x + NP_THUMB_RECT.w * 0.5;
    let cy = NP_THUMB_RECT.y + NP_THUMB_RECT.h * 0.5;
    c.draw_circle(cx - 7.0, cy + 12.0, 6.0, acc, 0.85);
    c.draw_circle(cx + 10.0, cy + 9.0, 6.0, acc, 0.85);
    c.draw_line(cx - 2.0, cy + 12.0, cx - 2.0, cy - 12.0, 2.5, acc, 0.85);
    c.draw_line(cx + 15.0, cy + 9.0, cx + 15.0, cy - 15.0, 2.5, acc, 0.85);
    c.draw_line(cx - 2.0, cy - 12.0, cx + 15.0, cy - 15.0, 3.0, acc, 0.85);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hud_card_pixels_satisfy_premultiplied_alpha_invariant() {
        let card = rasterize_clock_card("12:34", "Sat, Dec 19", [0.18, 0.86, 0.72, 1.0]);
        assert_eq!(card.rgba.len(), (card.width * card.height * 4) as usize);
        for px in card.rgba.chunks_exact(4) {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            assert!(
                r <= a && g <= a && b <= a,
                "premultiplied invariant violated: rgba=({r}, {g}, {b}, {a})"
            );
        }
    }

    #[test]
    fn mood_wave_card_satisfies_premultiplied_alpha_invariant() {
        let mood = HudMoodState {
            state: AudioMoodState::MusicDetectedLatched,
            mood_index: Some(15),
            confidence: 0.84,
            palette: [
                [0.05, 0.03, 0.04, 1.0],
                [0.92, 0.56, 0.16, 1.0],
                [0.98, 0.82, 0.34, 1.0],
                [0.24, 0.84, 0.78, 1.0],
            ],
        };
        let card = rasterize_mood_wave_card(AppLocale::Ru, &mood, mood.palette);
        assert_eq!(card.rgba.len(), (card.width * card.height * 4) as usize);
        for px in card.rgba.chunks_exact(4) {
            let (r, g, b, a) = (px[0], px[1], px[2], px[3]);
            assert!(
                r <= a && g <= a && b <= a,
                "mood_wave premultiplied invariant violated: rgba=({r}, {g}, {b}, {a})"
            );
        }
    }
}
