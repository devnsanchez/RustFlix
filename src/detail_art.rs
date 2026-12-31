//! Shared framing for Plex Discover, the server library, seasons and episodes.
use super::*;

pub(super) struct DetailArt {
    poster: Option<Rect>,
    pub text: Rect,
}

impl DetailArt {
    fn layout(r: Rect, has_poster: bool, bottom: f32) -> Self {
        let inset = (r.width() * 0.042).clamp(28., 76.);
        let gap = (r.width() * 0.026).clamp(18., 44.);
        let y = (r.height() * 0.09).clamp(14., 40.);
        let left = r.left() + inset;
        let poster = has_poster.then(|| {
            let h = (r.height() - y - bottom.max(y))
                .min(390.)
                .min(r.width() * 0.335);
            let center_y = r.top() + (r.height() + y - bottom.max(y)) * 0.5;
            area(left, center_y - h * 0.5, h / 1.5, h)
        });
        let x = poster.map_or(left, |p| p.right() + gap);
        let width = (r.right() - inset - x).min((r.width() * 0.51).clamp(474., 820.));
        Self {
            poster,
            text: area(x, r.top(), width, r.height()),
        }
    }
}

impl Luma {
    /// Reserve the same space before and after the network response. Never
    /// turn a portrait into a landscape when Plex has no background artwork.
    pub(super) fn detail_art(&mut self, ui: &Ui, r: Rect, m: &Value, bottom: f32) -> DetailArt {
        let thumb = value(m, "thumb");
        let still = value(m, "still");
        let poster = !thumb.is_empty() && thumb != still;
        let layout = DetailArt::layout(r, poster, bottom);
        if !ui.is_rect_visible(r) {
            return layout;
        }
        let wide = [value(m, "art"), still]
            .into_iter()
            .find(|path| !path.is_empty() && (!poster || *path != thumb));
        // Limit vertical cropping on ultra-wide displays and short season headers.
        let frame = r.with_min_x(r.right() - (r.height() * 2.45).min(r.width() * 0.84));
        if let Some(texture) = wide.and_then(|path| {
            self.art.backdrop(
                self.server.as_ref(),
                path,
                // Allow some headroom for centered crops on high-DPI displays.
                (frame.width() * 1.5).min(r.width()) * ui.ctx().pixels_per_point(),
            )
        }) {
            paint_texture(ui, frame, &texture, 0);
            let edge = frame.left() + (frame.width() * 0.42).min(480.);
            gradient(ui, frame.with_max_x(edge), BG, Color32::TRANSPARENT, false);
            let text_end = (layout.text.right() + 16.).min(r.right());
            let shade = Color32::from_black_alpha(162);
            ui.painter().rect_filled(r.with_max_x(text_end), 0, shade);
            gradient(
                ui,
                r.with_min_x(text_end),
                shade,
                Color32::TRANSPARENT,
                false,
            );
            gradient(
                ui,
                r.with_min_y(r.bottom() - r.height() * 0.23),
                Color32::TRANSPARENT,
                BG,
                true,
            );
        } else {
            gradient(ui, r, PANEL, BG, false);
            gradient(ui, r, Color32::TRANSPARENT, BG, true);
        }
        if let Some(slot) = layout.poster {
            let Some(texture) = self.art.poster(self.server.as_ref(), thumb) else {
                ui.painter().rect_filled(slot, 8, PANEL);
                icon(
                    ui,
                    slot.center(),
                    if m["kind"] == "movie" { VIDEO } else { SHOW },
                    28.,
                    DIM,
                );
                return layout;
            };
            // Fit, including nonstandard ratios. Keep the entire cover and its type.
            let size = texture.size_vec2();
            let rect = Rect::from_center_size(
                slot.center(),
                size * (slot.width() / size.x).min(slot.height() / size.y),
            );
            let shadow = epaint::Shadow {
                offset: [0, 7],
                blur: 20,
                spread: 0,
                color: Color32::from_black_alpha(140),
            };
            ui.painter().add(shadow.as_shape(rect, 8));
            Image::new(&texture).corner_radius(8).paint_at(ui, rect);
            ui.painter().rect_stroke(
                rect,
                8,
                Stroke::new(1_f32, Color32::from_white_alpha(48)),
                StrokeKind::Inside,
            );
        }
        layout
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portrait_and_copy_do_not_overlap_at_any_detail_breakpoint() {
        for width in [612., 626., 800., 980., 1280., 1920., 2560., 3840.] {
            for (height, bottom) in [(156., 0.), (216., 0.), (400., 96.), (490., 0.)] {
                let r = area(20., -56., width, height);
                let layout = DetailArt::layout(r, true, bottom);
                let cover = layout.poster.unwrap();
                assert!(r.contains_rect(cover) && r.contains_rect(layout.text));
                assert!((cover.aspect_ratio() - 2. / 3.).abs() < 0.001);
                assert!(layout.text.left() >= cover.right() + 17.);
                assert!(cover.bottom() <= r.bottom() - bottom + 0.01);
                assert!(DetailArt::layout(r, false, bottom).poster.is_none());
            }
        }
    }
}
