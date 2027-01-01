use eframe::egui::{
    self,
    epaint::{Mesh, text::LayoutJob},
    *,
};
pub const BG: Color32 = Color32::from_rgb(14, 15, 20);
pub const BAR: Color32 = BG;
pub const LINE: Color32 = Color32::from_rgb(48, 49, 59);
pub const PANEL: Color32 = Color32::from_rgb(26, 27, 35);
pub const HOVER: Color32 = Color32::from_rgb(43, 44, 54);
pub const FG: Color32 = Color32::from_rgb(248, 248, 250);
pub const DIM: Color32 = Color32::from_rgb(180, 181, 194);
pub const FOCUS: Color32 = Color32::from_rgb(255, 202, 198);
pub const BORDER: Color32 = Color32::from_rgb(144, 145, 159);
pub const SELECTED: Color32 = Color32::from_rgb(64, 36, 44);
const OUTLINE: Color32 = Color32::from_rgb(76, 77, 91);
const PRESSED: Color32 = Color32::from_rgb(237, 96, 95);
const BRAND_RED: Color32 = Color32::from_rgb(242, 21, 37);
pub const ACCENT: Color32 = Color32::from_rgb(255, 119, 112);
pub const ON_ACCENT: Color32 = Color32::from_rgb(33, 12, 17);
pub const PALE: Color32 = Color32::from_rgb(224, 224, 232);
pub const ERROR: Color32 = Color32::from_rgb(255, 182, 152);
pub const DOWNLOAD: &str = "\u{E896}";
pub const PHOTO: &str = "\u{EB9F}";
pub const PLAY: &str = "\u{E768}";
pub const BACK: &str = "\u{E72B}";
pub const HOME: &str = "\u{E80F}";
pub const GRID: &str = "\u{E80A}";
pub const LIST: &str = "\u{E8FD}";
pub const PERSON: &str = "\u{E77B}";
pub const SERVER: &str = "\u{E968}";
pub const GEAR: &str = "\u{E713}";
pub const REFRESH: &str = "\u{E72C}";
pub const SEARCH: &str = "\u{E721}";
pub const CLOCK: &str = "\u{E823}";
pub const VIDEO: &str = "\u{E714}";
pub const MUSIC: &str = "\u{E8D6}";
pub const SHOW: &str = "\u{E7F4}";
pub const NEXT: &str = "\u{E72A}";
pub const CHECK: &str = "\u{E73E}";
pub const STOP: &str = "\u{E71A}";

// Only RustFlix's own caption and border. Older Windows versions can decline
// the per-window colors without preventing the client from starting.
pub fn install_frame(cc: &eframe::CreationContext<'_>) -> bool {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Graphics::Dwm::*;
    let Some(RawWindowHandle::Win32(win)) = cc.window_handle().ok().map(|h| h.as_raw()) else {
        return false;
    };
    let set = |attribute: i32, value: u32| {
        // SAFETY: this is the live HWND provided at creation. All attributes
        // below accept a single 32-bit BOOL or COLORREF, copied by DWM.
        unsafe {
            DwmSetWindowAttribute(
                win.hwnd.get() as _,
                attribute as u32,
                std::ptr::from_ref(&value).cast(),
                size_of::<u32>() as u32,
            ) >= 0
        }
    };
    let rgb = |c: Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    let caption = set(DWMWA_CAPTION_COLOR, rgb(BAR));
    let border = set(DWMWA_BORDER_COLOR, rgb(LINE));
    let text = set(DWMWA_TEXT_COLOR, rgb(FG));
    caption && border && text
}

pub fn install(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let dir = std::env::var_os("WINDIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| "C:\\Windows".into())
        .join("Fonts");
    for (name, file) in [
        ("body", "segoeui.ttf"),
        ("bold", "segoeuib.ttf"),
        ("medium", "seguisb.ttf"),
        ("brand", "ariblk.ttf"),
        ("icons", "segmdl2.ttf"),
    ] {
        let mut fallback = fonts.families[&FontFamily::Proportional].clone();
        if let Ok(data) = std::fs::read(dir.join(file)) {
            fonts
                .font_data
                .insert(name.into(), FontData::from_owned(data).into());
            fallback.insert(0, name.into());
        }
        let family = if name == "body" {
            FontFamily::Proportional
        } else {
            FontFamily::Name(name.into())
        };
        fonts.families.insert(family, fallback);
    }
    ctx.set_fonts(fonts);
    let mut visuals = Visuals::dark();
    visuals.panel_fill = BG;
    visuals.window_fill = PANEL;
    visuals.window_stroke = Stroke::new(1_f32, LINE);
    visuals.extreme_bg_color = BG;
    visuals.text_cursor.stroke.color = FOCUS;
    visuals.hyperlink_color = ACCENT;
    visuals.override_text_color = Some(FG);
    visuals.selection.bg_fill = SELECTED;
    visuals.selection.stroke = Stroke::new(1.5_f32, ACCENT);
    visuals.widgets.active.bg_fill = SELECTED;
    visuals.widgets.hovered.bg_fill = HOVER;
    visuals.widgets.inactive.bg_fill = PANEL;
    visuals.widgets.inactive.weak_bg_fill = PANEL;
    visuals.widgets.hovered.weak_bg_fill = HOVER;
    visuals.widgets.active.weak_bg_fill = SELECTED;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1_f32, OUTLINE);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1_f32, BORDER);
    visuals.widgets.active.bg_stroke = Stroke::new(1_f32, ACCENT);
    for state in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        state.corner_radius = CornerRadius::same(6);
    }
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.menu_corner_radius = CornerRadius::same(12);
    ctx.set_theme(Theme::Dark);
    ctx.set_visuals(visuals);
    ctx.style_mut(|s| {
        s.animation_time = 0.16;
        s.spacing.menu_margin = Margin::same(10);
        s.spacing.item_spacing = vec2(8., 8.);
        s.text_styles
            .insert(TextStyle::Body, FontId::proportional(14.));
    });
}
pub fn area(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w.max(0.), h.max(0.)))
}
pub fn font(size: f32, bold: bool) -> FontId {
    FontId::new(
        size,
        if bold {
            FontFamily::Name("bold".into())
        } else {
            FontFamily::Proportional
        },
    )
}
pub fn medium(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("medium".into()))
}
pub fn icon(ui: &Ui, at: Pos2, symbol: &str, size: f32, color: Color32) {
    ui.painter().text(
        at,
        Align2::CENTER_CENTER,
        symbol,
        FontId::new(size, FontFamily::Name("icons".into())),
        color,
    );
}
pub fn label(ui: &Ui, at: Pos2, value: &str, size: f32, bold: bool, color: Color32) {
    ui.painter()
        .text(at, Align2::LEFT_CENTER, value, font(size, bold), color);
}
pub fn clipped(
    ui: &Ui,
    rect: Rect,
    value: &str,
    size: f32,
    bold: bool,
    color: Color32,
    rows: usize,
) {
    let mut job = LayoutJob::simple(value.to_owned(), font(size, bold), color, rect.width());
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = rows == 1;
    let galley = ui.painter().layout_job(job);
    let start = if rows == 1 {
        pos2(rect.left(), rect.center().y - galley.size().y * 0.5)
    } else {
        rect.min
    };
    ui.painter()
        .with_clip_rect(ui.clip_rect().intersect(rect))
        .galley(start, galley, color);
}
pub fn brand_mark(ui: &Ui, at: Pos2, size: f32) {
    let id = Id::new("rustflix-icon");
    let handle = ui
        .ctx()
        .data(|d| d.get_temp::<TextureHandle>(id))
        .or_else(|| {
            let image = image::load_from_memory(crate::WINDOW_ICON)
                .ok()?
                .into_rgba8();
            let pixels = ColorImage::from_rgba_unmultiplied(
                [image.width() as usize, image.height() as usize],
                image.as_raw(),
            );
            let texture = ui
                .ctx()
                .load_texture("RustFlix", pixels, TextureOptions::LINEAR);
            ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
            Some(texture)
        });
    if let Some(texture) = handle {
        paint_texture(
            ui,
            Rect::from_center_size(at, Vec2::splat(size)),
            &texture,
            0,
        );
    }
}
pub fn logo(ui: &Ui, at: Pos2, size: f32) {
    brand_mark(ui, at + vec2(size * 0.62, 0.), size * 1.65);
    ui.painter().text(
        at + vec2(size * 1.57, -1.),
        Align2::LEFT_CENTER,
        "RUSTFLIX",
        FontId::new(size, FontFamily::Name("brand".into())),
        BRAND_RED,
    );
}
pub fn paint_texture(ui: &Ui, rect: Rect, tex: &TextureHandle, round: u8) {
    let [tw, th] = tex.size();
    let ratio = rect.aspect_ratio() * th as f32 / tw as f32;
    let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(ratio.min(1.), (1. / ratio).min(1.)));
    egui::Image::new(tex)
        .uv(uv)
        .corner_radius(round)
        .paint_at(ui, rect);
}
pub fn gradient(ui: &Ui, rect: Rect, left: Color32, right: Color32, vertical: bool) {
    let mut mesh = Mesh::default();
    for (point, tint) in [
        (rect.left_top(), left),
        (rect.right_top(), if vertical { left } else { right }),
        (rect.right_bottom(), right),
        (rect.left_bottom(), if vertical { right } else { left }),
    ] {
        mesh.colored_vertex(point, tint);
    }
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    ui.painter().add(Shape::mesh(mesh));
}
pub fn fade(ui: &Ui, rect: Rect) {
    let base = area(rect.left(), rect.top(), rect.width() * 0.21, rect.height());
    ui.painter().rect_filled(base, 0, BG);
    let shade = Color32::from_black_alpha(155);
    let middle = base.right() + rect.width() * 0.36;
    gradient(
        ui,
        area(
            base.right(),
            rect.top(),
            middle - base.right(),
            rect.height(),
        ),
        BG,
        shade,
        false,
    );
    gradient(
        ui,
        area(middle, rect.top(), rect.width() * 0.24, rect.height()),
        shade,
        Color32::TRANSPARENT,
        false,
    );
    gradient(
        ui,
        area(
            rect.left(),
            rect.bottom() - rect.height() * 0.32,
            rect.width(),
            rect.height() * 0.32,
        ),
        Color32::TRANSPARENT,
        BG,
        true,
    );
}
pub fn selection(ui: &Ui, rect: Rect, tab: bool) {
    let p = ui.painter();
    p.rect_filled(rect, 7, SELECTED);
    let mark = if tab {
        Rect::from_center_size(
            rect.center_bottom() - vec2(0., 1.5),
            vec2((rect.width() * 0.46).clamp(20., 52.), 3.),
        )
    } else {
        Rect::from_center_size(rect.left_center() + vec2(1.5, 0.), vec2(3., 20.))
    };
    p.rect_filled(mark, 2, ACCENT);
}

pub const PROGRESS_HEIGHT: f32 = 5.;

/// Unknown totals use their preparation or byte-count label without an empty bar.
pub fn progress_track(ui: &Ui, track: Rect, fraction: f32, background: Color32) {
    if !track.is_positive() {
        return;
    }
    ui.painter().rect_filled(track, 2, background);
    if fraction > 0. {
        let filled = track.width() * fraction.min(1.);
        ui.painter()
            .rect_filled(track.with_max_x(track.left() + filled), 2, ACCENT);
    }
}

pub fn hit(ui: &mut Ui, rect: Rect, key: impl std::hash::Hash) -> Response {
    let response = ui
        .interact(rect, ui.make_persistent_id(key), Sense::click())
        .on_hover_cursor(CursorIcon::PointingHand);
    if response.has_focus() {
        ui.painter().rect_stroke(
            rect.expand(3.),
            10,
            Stroke::new(2_f32, FOCUS),
            StrokeKind::Inside,
        );
    }
    response
}
pub fn button(ui: &mut Ui, rect: Rect, key: &str, text: &str, symbol: &str, primary: bool) -> bool {
    button_response(ui, rect, key, text, symbol, primary).clicked()
}
pub fn button_response(
    ui: &mut Ui,
    rect: Rect,
    key: &str,
    text: &str,
    symbol: &str,
    primary: bool,
) -> Response {
    let res = hit(ui, rect, key);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), text));
    let active = res.hovered() || res.has_focus();
    let down = res.is_pointer_button_down_on();
    let (fill, color) = match (primary, down, active) {
        (true, true, _) => (PRESSED, ON_ACCENT),
        (true, false, true) => (FOCUS, ON_ACCENT),
        (true, false, false) => (ACCENT, ON_ACCENT),
        (false, true, _) => (SELECTED, FG),
        (false, false, true) => (HOVER, FG),
        (false, false, false) => (PANEL, FG),
    };
    let stroke = if primary {
        Stroke::NONE
    } else {
        Stroke::new(1_f32, if active { ACCENT } else { OUTLINE })
    };
    ui.painter().rect(rect, 9, fill, stroke, StrokeKind::Inside);
    // Keep the entire label legible on compact actions before resorting to an ellipsis.
    let width = (rect.width() - 14.).max(1.);
    let size = if rect.height() >= 45. { 16. } else { 14. };
    let layout = |size| {
        ui.painter()
            .layout_no_wrap(text.to_owned(), font(size, true), color)
    };
    let mut galley = layout(size);
    let mut offset = if symbol.is_empty() { 0. } else { 24. };
    if galley.size().x + offset > width && !text.is_empty() {
        galley = layout(13.);
        if galley.size().x + offset > width {
            offset = 0.;
        }
    }
    let y = rect.center().y + if down { 1. } else { 0. };
    let x = rect.center().x - (galley.size().x + offset) * 0.5;
    if offset > 0. {
        let at = if text.is_empty() {
            rect.center().x
        } else {
            x + 8.
        };
        icon(
            ui,
            pos2(at, y),
            symbol,
            16.,
            if primary { color } else { ACCENT },
        );
    }
    if galley.size().x > width {
        clipped(ui, rect.shrink2(vec2(7., 0.)), text, 13., true, color, 1);
        return res.on_hover_text(text);
    }
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(pos2(x + offset, y - galley.size().y * 0.5), galley, color);
    res
}
pub fn tool(ui: &mut Ui, rect: Rect, hint: &str, symbol: &str) -> bool {
    tool_with_id(ui, rect, hint, symbol, hint)
}
pub fn tool_with_id(
    ui: &mut Ui,
    rect: Rect,
    hint: &str,
    symbol: &str,
    id: impl std::hash::Hash,
) -> bool {
    let res = hit(ui, rect, id);
    res.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
    let active = res.hovered() || res.has_focus();
    let down = res.is_pointer_button_down_on();
    if active || down {
        ui.painter()
            .rect_filled(rect, 7, if down { SELECTED } else { HOVER });
    }
    icon(
        ui,
        rect.center() + vec2(0., if down { 1. } else { 0. }),
        symbol,
        18.,
        if active || down { ACCENT } else { PALE },
    );
    res.on_hover_text(hint).clicked()
}
pub fn value<'a>(item: &'a serde_json::Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or("")
}
pub fn num(item: &serde_json::Value, key: &str) -> u64 {
    item[key].as_u64().unwrap_or(0)
}
pub fn clock(ms: u64) -> String {
    let s = ms / 1000;
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}
pub fn rows(v: &serde_json::Value) -> &[serde_json::Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_uses_the_same_height_and_clamps_to_the_track() {
        let ctx = Context::default();
        let output = ctx.run(RawInput::default(), |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                for (i, fraction) in [0., 0.25, 1.2].into_iter().enumerate() {
                    let track = area(20., 20. + 10. * i as f32, 120., PROGRESS_HEIGHT);
                    progress_track(ui, track, fraction, BAR);
                }
            });
        });
        let fills: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r) if r.fill == ACCENT => Some(r.rect.size()),
                _ => None,
            })
            .collect();
        assert_eq!(fills, [vec2(30., 5.), vec2(120., 5.)]);
    }

    #[test]
    fn cinema_palette_keeps_text_and_controls_distinct() {
        assert_ne!(SELECTED, HOVER);
        assert_eq!(BAR, BG);
        let contrast = |a: Color32, b: Color32| {
            let lum = |c: Color32| {
                let rgb = Rgba::from(c);
                0.2126 * rgb.r() + 0.7152 * rgb.g() + 0.0722 * rgb.b()
            };
            (lum(a) + 0.05) / (lum(b) + 0.05)
        };
        for bg in [BG, PANEL, HOVER, SELECTED] {
            for text in [ACCENT, FG, DIM, PALE, ERROR] {
                assert!(contrast(text, bg) >= 4.5, "{text:?} on {bg:?}");
            }
            assert!(contrast(FOCUS, bg) >= 3.);
        }
        for bg in [ACCENT, PRESSED, FOCUS] {
            assert!(contrast(bg, ON_ACCENT) >= 4.5);
        }
        assert!(BG.r() < PANEL.r() && PANEL.r() < HOVER.r());
        assert!(FG.g() > DIM.g() && DIM.g() > HOVER.g() + 100);
        assert!(BRAND_RED.r() > 225 && BRAND_RED.g() < 45 && BRAND_RED.b() < 60);
        let icon = image::load_from_memory(crate::WINDOW_ICON)
            .unwrap()
            .into_rgba8();
        assert_eq!(icon.dimensions(), (256, 256));
        assert_eq!(icon.get_pixel(0, 0)[3], 0);
        assert!(
            icon.pixels()
                .any(|p| p[0] > 200 && p[1] < 60 && p[3] == 255)
        );
    }
}
