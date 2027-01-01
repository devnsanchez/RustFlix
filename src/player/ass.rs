//! Small drawing primitives for mpv's native, resolution-independent ASS overlay.
//! Coordinates are logical pixels. Colours are written in ASS order (BGR).
use super::Player;
use std::ffi::{CStr, CString};
use std::fmt::Write;

pub const WHITE: &str = "F8F5F2";
pub const LIGHT: &str = "C2B5AA";
pub const INK: &str = "251B10";
pub const PANEL: &str = "231D19";
pub const BODY: &str = "Segoe UI";
pub const BOLD: &str = "Segoe UI Semibold";
pub const ICON: &str = "Segoe MDL2 Assets";

pub struct Canvas {
    pub w: f32,
    pub h: f32,
    pub scale: f32,
    pub opacity: f32,
    pub(super) events: String,
}

pub fn shorten(text: &str, max: usize) -> String {
    let mut chars = text.chars();
    let mut out: String = chars.by_ref().take(max).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

// Titles, chapter names and track names are not trusted drawing instructions.
fn plain(text: &str) -> String {
    text.chars()
        .map(|ch| match ch {
            '{' => '｛',
            '}' => '｝',
            '\\' => '＼',
            c if c.is_control() => ' ',
            c => c,
        })
        .collect()
}

impl Canvas {
    pub fn new(width: f32, height: f32, opacity: f32) -> Self {
        // Keep usable hit targets in small windows, grow proportionally on TVs.
        let scale = (width / 1280.)
            .min(height / 720.)
            .max(1.)
            .min(width / 630.)
            .min(height / 325.)
            .max(0.01);
        Self {
            w: width / scale,
            h: height / scale,
            scale,
            opacity,
            events: String::with_capacity(8000),
        }
    }

    pub fn send(&self, p: &Player, id: &CStr) -> bool {
        let w = CString::new(format!("{:.0}", self.w * self.scale)).unwrap();
        let h = CString::new(format!("{:.0}", self.h * self.scale)).unwrap();
        let data = CString::new(self.events.as_str()).expect("sanitized overlay");
        p.run(&[c"osd-overlay", id, c"ass-events", &data, &w, &h, id])
    }

    fn begin(&mut self, xy: (f32, f32), color: &str, alpha: f32, align: u8) {
        let (x, y) = (xy.0 * self.scale, xy.1 * self.scale);
        let a = ((1. - self.opacity * alpha) * 255.).round() as u8;
        if !self.events.is_empty() {
            self.events.push('\n');
        }
        let _ = write!(
            self.events,
            r"{{\an{align}\pos({x:.2},{y:.2})\bord0\shad0\1c&H{color}&\alpha&H{a:02X}&"
        );
    }

    pub fn text(
        &mut self,
        xy: (f32, f32),
        align: u8,
        size: f32,
        face: &str,
        color: &str,
        value: &str,
    ) {
        self.begin(xy, color, 1., align);
        let px = size * self.scale;
        let _ = write!(self.events, r"\q2\fn{face}\fs{px:.2}}}{}", plain(value));
    }

    pub fn path(&mut self, xy: (f32, f32), factor: f32, color: &str, path: &str) {
        self.begin(xy, color, 1., 7);
        let zoom = self.scale * factor * 100.;
        let _ = write!(self.events, r"\p1\fscx{zoom:.2}\fscy{zoom:.2}}}{path}");
    }

    pub fn rect(&mut self, bounds: (f32, f32, f32, f32), radius: f32, color: &str, alpha: f32) {
        let (x, y, w, h) = bounds;
        if w <= 0. || h <= 0. {
            return;
        }
        self.begin((x, y), color, alpha, 7);
        // Quarter pixels keep small circles and slim sliders smooth.
        let f = self.scale * 4.;
        let (w, h) = ((w * f).round() as i32, (h * f).round() as i32);
        let r = ((radius * f).round() as i32).min(w / 2).min(h / 2);
        self.events.push_str(r"\p3}");
        if r == 0 {
            let _ = write!(self.events, "m 0 0 l {w} 0 {w} {h} 0 {h}");
        } else {
            let k = (r as f32 * 0.448).round() as i32;
            let (a, b, c, d) = (w - r, w - k, h - r, h - k);
            let _ = write!(
                self.events,
                "m {r} 0 l {a} 0 b {b} 0 {w} {k} {w} {r} l {w} {c} b {w} {d} {b} {h} {a} {h} l {r} {h} b {k} {h} 0 {d} 0 {c} l 0 {r} b 0 {k} {k} 0 {r} 0"
            );
        }
    }

    pub fn circle(&mut self, center: (f32, f32), r: f32, color: &str, alpha: f32) {
        self.rect(
            (center.0 - r, center.1 - r, r * 2., r * 2.),
            r,
            color,
            alpha,
        );
    }

    pub fn shade(&mut self) {
        // Pixel-aligned bands prevent seams at fractional display scales. This
        // overlay stays cached in libass while the interactive layer changes.
        for bottom in [false, true] {
            let depth = if bottom {
                (self.h * 0.48).min(214.)
            } else {
                (self.h * 0.36).min(136.)
            };
            let mut last = 0.;
            for i in 1..=64 {
                let t = i as f32 / 64.;
                let end = (t * depth * self.scale).round() / self.scale;
                let y = if bottom { self.h - end } else { last };
                let opacity = (1. - t * t * (3. - 2. * t)) * if bottom { 0.92 } else { 0.77 };
                self.rect((0., y, self.w, end - last), 0., "000000", opacity);
                last = end;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn metadata_cannot_inject_events() {
        assert_eq!(plain("Été\n{\\b1}東京\0"), "Été ｛＼b1｝東京 ");
        assert_eq!(shorten("🎵🎵abc", 2), "🎵🎵…");
    }
}
