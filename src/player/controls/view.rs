//! All targets come from the same rectangles that we draw, including after resize.
use super::*;

// ASS uses BGR. Keep these in sync with ACCENT and FOCUS in style.rs.
const ACCENT: &str = "F6C892";
const FOCUS: &str = "FFE5C8";

enum Face {
    Quiet,
    Raised,
    Selected,
}

fn centered(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_center_size(pos2(x, y), vec2(w, h))
}

fn bubble(c: &mut Canvas, center: f32, y: f32, text: &str) {
    let width = (text.chars().count() as f32 * 9.0 + 30.).min(c.w - 32.);
    let x = (center - width / 2.).clamp(16., (c.w - 16. - width).max(16.)) + width / 2.;
    c.rect((x - width / 2., y - 17., width, 34.), 8., PANEL, 0.98);
    c.text((x, y), 5, 19., BOLD, WHITE, text);
}

fn end_time(remaining: u64, speed: f64) -> String {
    let secs = (remaining as f64 / 1000. / speed).min(604800.) as i64;
    let end = chrono::Local::now() + chrono::Duration::seconds(secs);
    format!("Fin à {}", end.format("%H:%M"))
}

fn skip_icon(c: &mut Canvas, x: f32, y: f32, back: bool, ink: &str) {
    // One mirrored circular arrow, with the actual seek interval at its centre.
    let path = if back {
        "m 15 0 l 15 11 7 5 m 15 4 b 35 1 36 33 16 33 b 2 33 -3 16 5 9 l 7 11 b 0 18 5 30 16 30 b 32 30 32 5 15 7"
    } else {
        "m 17 0 l 25 5 17 11 m 17 4 l 17 7 b 0 5 0 30 16 30 b 27 30 32 18 25 11 l 27 9 b 35 16 30 33 16 33 b -4 33 -3 1 17 4"
    };
    c.path((x - 16., y - 18.), 1., ink, path);
    c.text(
        (x, y + 0.5),
        5,
        16.,
        BOLD,
        ink,
        if back { "10" } else { "30" },
    );
}

impl Transport<'_> {
    fn register(&mut self, rect: Rect, action: Action) -> bool {
        self.hits.push(Hit { rect, action });
        rect.contains(self.pointer)
    }

    fn button(
        &mut self,
        c: &mut Canvas,
        rect: Rect,
        action: Action,
        face: Face,
    ) -> (&'static str, bool) {
        let hover = self.register(rect, action);
        let pressed = hover && self.pressed.is_some_and(|h| h.action == action);
        let (fill, opacity, ink) = if action == Action::Inactive {
            (WHITE, 0.05, LIGHT)
        } else if pressed {
            (FOCUS, 1., INK)
        } else if hover {
            (ACCENT, 1., INK)
        } else {
            match face {
                Face::Raised => (WHITE, 0.14, WHITE),
                Face::Selected => (ACCENT, 0.24, FOCUS),
                Face::Quiet => return (WHITE, false),
            }
        };
        let r = if pressed { rect.shrink(1.5) } else { rect };
        c.rect(
            (r.left(), r.top(), r.width(), r.height()),
            9.,
            fill,
            opacity,
        );
        (ink, hover)
    }

    fn queue_buttons(&mut self, c: &mut Canvas, mut right: f32, y: f32) -> f32 {
        let text = c.w >= 1_000.;
        let next = self.options.next_title.as_deref();
        let previous = self.options.previous_title.as_deref();
        for (action, label, glyph, width, enabled) in [
            (Action::Next, "Suivant", "\u{E893}", 112., next.is_some()),
            (
                Action::Previous,
                "Précédent",
                "\u{E892}",
                136.,
                previous.is_some(),
            ),
            (
                Action::Download,
                "Télécharger",
                "\u{E896}",
                150.,
                self.options.download_available,
            ),
        ] {
            if action == Action::Download && !enabled {
                continue;
            }
            let width = if text { width } else { 44. };
            let left = right - width;
            let center = right - width / 2.;
            // Disabled neighbours still absorb the click so the film never pauses by mistake.
            let (ink, hover) = self.button(
                c,
                centered(center, y, width, 40.),
                if enabled { action } else { Action::Inactive },
                Face::Raised,
            );
            let next_side = action == Action::Next;
            let icon_x = if next_side { right - 22. } else { left + 22. };
            c.text((icon_x, y), 5, 18., ICON, ink, glyph);
            if text {
                let label_x = center + if next_side { -13. } else { 13. };
                c.text((label_x, y - 1.), 5, 20., BOLD, ink, label);
            }
            if hover {
                let hint = match action {
                    Action::Download => "Télécharger sur ce PC".to_owned(),
                    Action::Previous if !enabled => "Aucun titre précédent".into(),
                    Action::Next if !enabled => "Aucun titre suivant".into(),
                    _ => {
                        let name = if next_side { next } else { previous }.unwrap_or_default();
                        let shortcut = if next_side {
                            "Ctrl + →"
                        } else {
                            "Ctrl + ←"
                        };
                        let title = if name.is_empty() {
                            label.into()
                        } else {
                            shorten(name, 36)
                        };
                        format!("{title}   ·   {shortcut}")
                    }
                };
                bubble(c, center, y + 46., &hint);
            }
            right = left - 8.;
        }
        right - 12.
    }

    fn header(&mut self, c: &mut Canvas, margin: f32) {
        let wide = c.w >= 890.;
        let y = if wide { 54. } else { 40. };
        let x = margin + 14.;
        let (ink, hover) = self.button(c, centered(x, y, 46., 46.), Action::Close, Face::Raised);
        if hover {
            bubble(c, x, y + 48., "Arrêter et revenir au catalogue");
        }
        c.text((x, y), 5, 24., ICON, ink, "\u{E72B}");

        let mut right = c.w - margin;
        if self.menu.is_some() {
            right -= if self.menu == Some(Menu::Speed) {
                255.
            } else {
                388.
            };
        } else if self.options.live {
            c.circle((right - 82., y), 4., ACCENT, 1.);
            c.text((right, y), 6, 20., BOLD, WHITE, "En direct");
            right -= 102.;
        } else {
            right = self.queue_buttons(c, right, y);
        }
        if self.duration > 0 && !self.options.live && self.menu.is_none() && right - x > 590. {
            c.text((right - 96., y), 5, 18., ICON, LIGHT, "\u{E823}");
            c.text(
                (right, y - 1.),
                6,
                21.,
                BOLD,
                WHITE,
                &end_time(self.duration.saturating_sub(self.position), self.speed),
            );
            right -= 130.;
        }
        let start = x + 42.;
        let mut meta = vec![];
        if !self.info.quality.is_empty() {
            meta.push(self.info.quality.as_str());
        }
        if !self.info.codec.is_empty() {
            meta.push(&self.info.codec);
        }
        if let Some(a) = self.info.audio.iter().find(|t| t.id == self.aid) {
            meta.push(a.label.as_str());
        }
        let size = if wide { 36. } else { 28. };
        let available = right - start - 8.;
        let title = if self.info.audio_only && !self.info.artwork {
            "Musique"
        } else {
            self.title
        };
        let text = shorten(title, (available / (size * 0.52)) as usize);
        c.text(
            (start, if meta.is_empty() { y } else { y - 12. }),
            4,
            size,
            BOLD,
            WHITE,
            &text,
        );
        if !meta.is_empty() {
            c.text(
                (start, y + 16.),
                4,
                19.,
                BODY,
                LIGHT,
                &shorten(&meta.join("   ·   "), (available / 9.) as usize),
            );
        }
    }

    fn artwork(&self, c: &mut Canvas) {
        let (x, y) = (c.w / 2., c.h * 0.40);
        let unit = (c.h / 570.).clamp(0.54, 1.3);
        for (i, h) in [16., 34., 24., 52., 39., 68., 27., 48., 29., 19., 9.]
            .iter()
            .enumerate()
        {
            let peak = h * unit;
            c.rect(
                (
                    x + (i as f32 - 5.) * 14. * unit - 3.5 * unit,
                    y - peak,
                    7. * unit,
                    peak * 2.,
                ),
                4. * unit,
                ACCENT,
                0.6 + 0.4 * peak / (68. * unit),
            );
        }
        c.text(
            (x, y + 103. * unit),
            5,
            32.,
            BOLD,
            WHITE,
            &shorten(self.title, ((c.w - 90.) / 17.) as usize),
        );
    }

    fn timeline(&mut self, c: &mut Canvas, margin: f32, y: f32, buffer: u64) {
        let w = c.w - 2. * margin;
        let bar = centered(c.w / 2., y, w, 30.);
        let hover = self.seekable && self.register(bar, Action::Scrub);
        let drag = self.pressed.is_some_and(|h| h.action == Action::Scrub);
        let preview = (f64::from(((self.pointer.x - margin) / w).clamp(0., 1.))
            * self.duration as f64) as u64;
        let at = if drag { preview } else { self.position };
        let total = self.duration.max(1);
        let ratio = |t: u64| (t.min(total) as f64 / total as f64) as f32;
        let fill = w * ratio(at);
        let radius = if hover || drag { 4. } else { 2.5 };
        let track = (margin, y - radius, w, radius * 2.);
        c.rect(track, radius, WHITE, 0.28);
        if self.seekable && buffer > 0 {
            c.rect(
                (
                    margin,
                    y - radius,
                    w * ratio(self.position.saturating_add(buffer)),
                    radius * 2.,
                ),
                radius,
                WHITE,
                0.36,
            );
        }
        if self.duration > 0 && !self.options.live {
            c.rect((margin, y - radius, fill, radius * 2.), radius, ACCENT, 1.);
            let mut last = margin;
            for chapter in &self.info.chapters {
                let x = margin + ratio(chapter.start) * w;
                if x - last > 6. && x < margin + w - 5. {
                    c.rect((x - 1.5, y - radius, 3., radius * 2.), 0., INK, 0.94);
                    last = x;
                }
            }
            if self.seekable {
                c.circle(
                    (margin + fill, y),
                    if hover || drag { 8. } else { 6.5 },
                    ACCENT,
                    1.,
                );
            }
        }
        // Keep the duration toggle entirely above the seek target, including its padding.
        let stamp_y = y - 34.;
        c.text((margin, stamp_y), 4, 21., BOLD, WHITE, &clock(at));
        if self.duration > 0 && !self.options.live && self.menu.is_none() {
            let x = c.w - margin - 44.;
            let (ink, _) = self.button(
                c,
                centered(x, stamp_y, 104., 32.),
                Action::Time,
                Face::Raised,
            );
            let end = if self.remaining {
                format!("−{}", clock(total.saturating_sub(at)))
            } else {
                clock(total)
            };
            c.text((x, stamp_y), 5, 21., BOLD, ink, &end);
        }
        let chapter_at = |pos| {
            self.info
                .chapters
                .iter()
                .enumerate()
                .rev()
                .find(|(_, ch)| ch.start <= pos)
        };
        if hover || drag {
            let x = self.pointer.x.clamp(margin, margin + w);
            c.rect((x - 1., y - 9., 2., 18.), 1., WHITE, 1.);
            let mut hint = clock(preview);
            if let Some((_, ch)) = chapter_at(preview) {
                hint.push_str(&format!("   ·   {}", shorten(&ch.title, 35)));
            }
            bubble(c, x, y - 74., &hint);
        } else if let Some((i, ch)) = chapter_at(at)
            && self.menu.is_none()
        {
            let chapter = shorten(&ch.title, ((w - 270.) / 9.) as usize);
            c.text(
                (c.w / 2., stamp_y),
                5,
                19.,
                BOLD,
                LIGHT,
                &format!("{:02}   ·   {chapter}", i + 1),
            );
        }
    }

    fn transport(&mut self, c: &mut Canvas, y: f32) {
        let x = c.w / 2.;
        let large = c.w >= 890.;
        let r = if large { 29. } else { 24. };
        let hover = self.register(centered(x, y, r * 2. + 6., r * 2. + 6.), Action::Play);
        let pressed = self.pressed.is_some_and(|h| h.action == Action::Play);
        let radius = if pressed {
            r - 1.5
        } else if hover {
            r + 2.
        } else {
            r
        };
        c.circle((x, y), radius, if hover { FOCUS } else { ACCENT }, 1.);
        if self.paused {
            c.path((x - 7., y - 10.), 1., INK, "m 0 0 l 17 10 0 20");
        } else {
            for dx in [-8., 3.] {
                c.rect((x + dx, y - 10., 5., 20.), 1.3, INK, 1.);
            }
        }
        if self.seekable {
            let gap = if large { 75. } else { 57. };
            for (dx, n) in [(-gap, -10), (gap, 30)] {
                let (ink, _) = self.button(
                    c,
                    centered(x + dx, y, 46., 48.),
                    Action::Jump(n),
                    Face::Quiet,
                );
                skip_icon(c, x + dx, y, n < 0, ink);
            }
        }
    }

    fn sound_and_stop(&mut self, c: &mut Canvas, margin: f32, y: f32) {
        let label = c.w >= 1_000.;
        let width = if label { 106. } else { 44. };
        let stop = centered(margin + width / 2., y, width, 42.);
        let (ink, _) = self.button(c, stop, Action::Stop, Face::Raised);
        c.rect((margin + 14., y - 8., 16., 16.), 2.5, ink, 1.);
        if label {
            c.text((margin + 40., y - 1.), 4, 20., BOLD, ink, "Arrêter");
        }
        let x = stop.right() + 33.;
        let silent = self.muted || self.volume <= 0.;
        let (ink, _) = self.button(
            c,
            centered(x, y, 42., 44.),
            Action::Mute,
            if silent { Face::Selected } else { Face::Quiet },
        );
        let glyph = if silent {
            "\u{E74F}"
        } else if self.volume < 35. {
            "\u{E993}"
        } else if self.volume < 70. {
            "\u{E994}"
        } else {
            "\u{E995}"
        };
        c.text((x, y), 5, 23., ICON, ink, glyph);
        let width = (c.w * 0.10).clamp(74., 128.);
        let start = x + 31.;
        let hover = self.register(centered(start + width / 2., y, width, 36.), Action::Volume)
            || self.pressed.is_some_and(|h| h.action == Action::Volume);
        let amount = if silent { 0. } else { self.volume.min(100.) };
        let fill = amount * width / 100.;
        c.rect((start, y - 2., width, 4.), 2., WHITE, 0.32);
        c.rect(
            (start, y - 2., fill, 4.),
            2.,
            if hover { ACCENT } else { WHITE },
            1.,
        );
        c.circle(
            (start + fill, y),
            if hover { 6. } else { 5. },
            if hover { ACCENT } else { WHITE },
            1.,
        );
        if (hover && c.w >= 730.) || c.w > 940. {
            c.text(
                (start + width + 16., y),
                4,
                18.,
                BOLD,
                if hover { ACCENT } else { LIGHT },
                &format!("{amount:.0} %"),
            );
        }
    }

    fn tools(&mut self, c: &mut Canvas, margin: f32, y: f32) {
        let mut right = c.w - margin;
        let spacing = (c.w / 17.).clamp(37., 52.);
        let speed = speed_label((self.speed * 100.).round() / 100.);
        let speed_width = if speed.chars().count() > 3 { 16. } else { 0. };
        let tools = [
            (
                Action::Full,
                if self.full { "\u{E73F}" } else { "\u{E740}" },
                "",
                spacing,
                true,
            ),
            (
                Action::Menu(Menu::Speed),
                &speed,
                "",
                spacing + speed_width,
                !self.options.live,
            ),
            (
                Action::Menu(Menu::Captions),
                "\u{E7F0}",
                "Sous-titres",
                134.,
                !self.info.subs.is_empty() || !self.external.is_empty(),
            ),
            (
                Action::Menu(Menu::Audio),
                "\u{E7F6}",
                "Audio",
                94.,
                !self.info.audio.is_empty(),
            ),
            (
                Action::Menu(Menu::Chapters),
                "\u{E8FD}",
                "Chapitres",
                122.,
                self.seekable && !self.info.chapters.is_empty(),
            ),
        ];
        // Fit all available labels together, leaving space for the centred 30 s jump.
        let needed: f32 = tools.iter().filter(|t| t.4).map(|t| t.3).sum();
        let labels = right - needed >= c.w / 2. + if self.seekable { 112. } else { 48. };
        for (action, icon, label, slot, show) in tools {
            if !show {
                continue;
            }
            let rate = action == Action::Menu(Menu::Speed);
            let slot = if labels || rate { slot } else { spacing };
            let rect = centered(right - slot / 2., y, slot - 3., 44.);
            let selected = matches!(action, Action::Menu(m) if self.menu == Some(m));
            let face = if selected {
                Face::Selected
            } else if labels && !label.is_empty() {
                Face::Raised
            } else {
                Face::Quiet
            };
            let (ink, hover) = self.button(c, rect, action, face);
            let color = if rate && self.speed != 1. && !hover {
                ACCENT
            } else {
                ink
            };
            let show_label = labels && !label.is_empty();
            let x = if show_label {
                rect.left() + 21.
            } else {
                rect.center().x
            };
            c.text(
                (x, y),
                5,
                if rate || show_label { 20. } else { 23. },
                if rate { BOLD } else { ICON },
                color,
                icon,
            );
            if show_label {
                c.text((x + 18., y - 1.), 4, 18., BOLD, color, label);
            }
            if self.sub > 0 && action == Action::Menu(Menu::Captions) {
                c.rect(
                    (x - 8., y + 16., 16., 2.5),
                    1.,
                    if hover { INK } else { ACCENT },
                    1.,
                );
            }
            right -= slot;
        }
    }

    fn hint(&self, c: &mut Canvas, y: f32) {
        let Some(hit) = self.hit() else { return };
        let label = match hit.action {
            Action::Jump(-10) => "Reculer de 10 s  ·  ←",
            Action::Jump(_) => "Avancer de 30 s  ·  →",
            Action::Play if self.paused => "Lecture  ·  Espace",
            Action::Play => "Pause  ·  Espace",
            Action::Stop => "Arrêter la lecture et la file  ·  Q",
            Action::Mute if self.volume <= 0. => "Rétablir le son à 25 %  ·  M",
            Action::Mute if self.muted => "Réactiver le son  ·  M",
            Action::Mute => "Couper le son  ·  M",
            Action::Volume => "Volume  ·  ↑  ↓",
            Action::Full if self.full => "Quitter le plein écran  ·  F ou F11",
            Action::Full => "Plein écran  ·  F ou F11",
            Action::Menu(Menu::Speed) => "Vitesse de lecture",
            Action::Menu(Menu::Chapters) => "Chapitres",
            Action::Menu(Menu::Audio) => "Piste audio",
            Action::Menu(Menu::Captions) => "Changer de sous-titres  ·  J ou Maj + J",
            Action::Time if self.remaining => "Afficher la durée",
            Action::Time => "Afficher le temps restant",
            _ => return,
        };
        bubble(c, hit.rect.center().x, y - 74., label);
    }

    fn row(&self, menu: Menu, index: usize) -> (String, String) {
        match menu {
            Menu::Speed => (
                if index == 2 {
                    "Normale".to_owned()
                } else {
                    speed_label(SPEEDS[index])
                },
                if index == 2 {
                    "1×".to_owned()
                } else {
                    String::new()
                },
            ),
            Menu::Chapters => {
                let ch = &self.info.chapters[index];
                (format!("{:02}    {}", index + 1, ch.title), clock(ch.start))
            }
            Menu::Audio => {
                let t = &self.info.audio[index];
                (t.label.clone(), t.detail.clone())
            }
            Menu::Captions if index == 0 => ("Désactivés".into(), String::new()),
            Menu::Captions => {
                if let Some(sub) = self.info.subs.get(index - 1) {
                    (sub.label.clone(), sub.detail.clone())
                } else {
                    (
                        self.external[index - self.info.subs.len() - 1].clone(),
                        "Plex".into(),
                    )
                }
            }
        }
    }

    fn setting_row(&mut self, c: &mut Canvas, setting: Setting, x: f32, y: f32, width: f32) {
        let (label, value) = match setting {
            Setting::AudioDelay => (
                "Décalage audio",
                format!("{:+.0} ms", self.offsets[0] * 1000.),
            ),
            Setting::SubDelay => ("Décalage", format!("{:+.0} ms", self.offsets[1] * 1000.)),
            Setting::SubSize => (
                "Taille du texte",
                format!("{:.0} %", self.offsets[2] * 100.),
            ),
        };
        let mut hint = label;
        for (step, dx, text) in [(-1, 165., "−"), (0, 98., value.as_str()), (1, 31., "+")] {
            let center = x + width - dx;
            let w = if step == 0 { 93. } else { 32. };
            let (ink, hover) = self.button(
                c,
                centered(center, y, w, 32.),
                Action::Adjust(setting, step),
                Face::Raised,
            );
            if hover && step == 0 {
                hint = match setting {
                    Setting::SubSize => "Rétablir 100 %",
                    Setting::SubDelay | Setting::AudioDelay => "Rétablir 0 ms",
                };
            }
            c.text(
                (center, y - 1.),
                5,
                if step == 0 { 18. } else { 23. },
                BOLD,
                ink,
                text,
            );
        }
        c.text((x + 21., y), 4, 19., BODY, LIGHT, hint);
    }

    fn panel(&mut self, c: &mut Canvas, menu: Menu, margin: f32, bottom: f32) {
        let count = self.count(menu);
        let current = self.selected(menu);
        let row_height = if c.h < 500. { 33. } else { 44. };
        let settings: &[Setting] = match menu {
            Menu::Captions if self.sub > 0 => &[Setting::SubSize, Setting::SubDelay],
            Menu::Audio if !self.info.audio_only => &[Setting::AudioDelay],
            _ => &[],
        };
        let setting_height = if c.h < 500. { 33. } else { 38. };
        let extra = if settings.is_empty() {
            0.
        } else {
            settings.len() as f32 * setting_height + 6.
        };
        self.rows = (((bottom - 72. - extra) / row_height) as usize)
            .max(1)
            .min(count);
        self.scroll = self.scroll.min(count.saturating_sub(self.rows));
        let height = 65. + self.rows as f32 * row_height + extra;
        let width = if menu == Menu::Speed { 245. } else { 378. };
        let x = c.w - width - margin;
        let top = bottom - height;
        self.register(
            centered(x + width / 2., top + height / 2., width, height),
            Action::Panel,
        );
        c.rect(
            (x - 1., top - 1., width + 2., height + 2.),
            16.,
            WHITE,
            0.16,
        );
        c.rect((x, top, width, height), 15., PANEL, 0.99);
        let heading = match menu {
            Menu::Audio => "Piste audio",
            Menu::Speed if self.rows < count => "Vitesse",
            Menu::Speed => "Vitesse de lecture",
            Menu::Captions => "Sous-titres",
            Menu::Chapters => "Chapitres",
        };
        c.text((x + 20., top + 27.), 4, 24., BOLD, WHITE, heading);
        if self.rows < count {
            for (direction, dx, icon) in [(-1, 63., "\u{E70E}"), (1, 25., "\u{E70D}")] {
                let active = if direction < 0 {
                    self.scroll > 0
                } else {
                    self.scroll + self.rows < count
                };
                let center = x + width - dx;
                let ink = if active {
                    self.button(
                        c,
                        centered(center, top + 27., 36., 38.),
                        Action::Page(direction),
                        Face::Raised,
                    )
                    .0
                } else {
                    "737373"
                };
                c.text((center, top + 27.), 5, 16., ICON, ink, icon);
            }
            if menu != Menu::Speed {
                c.text(
                    (x + width - 88., top + 27.),
                    6,
                    17.,
                    BODY,
                    LIGHT,
                    &format!("{}–{} / {count}", self.scroll + 1, self.scroll + self.rows),
                );
            }
        } else if menu != Menu::Speed {
            c.text(
                (x + width - 18., top + 27.),
                6,
                17.,
                BODY,
                LIGHT,
                "↑ ↓   ·   Entrée   ·   Échap",
            );
        }
        if extra > 0. {
            c.rect(
                (x + 14., bottom - extra - 3., width - 28., 1.),
                0.,
                WHITE,
                0.13,
            );
            for (i, setting) in settings.iter().enumerate() {
                self.setting_row(
                    c,
                    *setting,
                    x,
                    bottom - extra + 16. + i as f32 * setting_height,
                    width,
                );
            }
        }
        c.rect((x + 14., top + 51., width - 28., 1.), 0., WHITE, 0.13);
        for row in 0..self.rows {
            let i = row + self.scroll;
            let y = top + 57. + (row as f32 + 0.5) * row_height;
            let hover = self.register(
                centered(x + width / 2., y, width - 16., row_height - 1.),
                Action::Pick(i),
            );
            let focused = self.focus == Some(i);
            if focused || self.focus.is_none() && hover || i == current {
                c.rect(
                    (
                        x + 8.,
                        y - row_height / 2. + 1.,
                        width - 16.,
                        row_height - 2.,
                    ),
                    8.,
                    if i == current { ACCENT } else { WHITE },
                    if focused || hover { 0.19 } else { 0.10 },
                );
            }
            if focused {
                c.rect((x + 8., y - 10., 3., 20.), 1.5, FOCUS, 1.);
            }
            let ink = if current == i { ACCENT } else { WHITE };
            if current == i {
                c.text((x + 26., y), 5, 16., ICON, ink, "\u{E73E}");
            }
            let (label, detail) = self.row(menu, i);
            let limit = ((width - 88. - detail.chars().count() as f32 * 8.5) / 9.) as usize;
            c.text((x + 47., y), 4, 20., BOLD, ink, &shorten(&label, limit));
            c.text(
                (x + width - 20., y),
                6,
                18.,
                BODY,
                if current == i { ACCENT } else { LIGHT },
                &detail,
            );
        }
    }

    pub(super) fn draw(&mut self, c: &mut Canvas, buffer: u64) {
        self.hits.clear();
        let margin = (c.w * 0.036).clamp(22., 64.);
        let compact = c.h < 490. || c.w < 890.;
        let y = c.h - if compact { 44. } else { 56. };
        let track = y - if compact { 48. } else { 60. };
        self.header(c, margin);
        if self.info.audio_only && !self.info.artwork {
            self.artwork(c);
        }
        self.timeline(c, margin, track, buffer);
        self.sound_and_stop(c, margin, y);
        self.transport(c, y);
        self.tools(c, margin, y);
        if self.buffering {
            let progress;
            let label = if let Some(percent) = self.buffer_percent {
                progress = format!("Mise en mémoire tampon · {percent} %");
                &progress
            } else {
                "Mise en mémoire tampon…"
            };
            bubble(c, c.w / 2., c.h * 0.46, label);
        } else if let Some((at, text)) = &self.feedback
            && at.elapsed().as_millis() < 650
        {
            bubble(c, c.w / 2., c.h * 0.48, text);
        }
        if let Some(m) = self.menu {
            // Leave room for subtitles while their text size and timing are adjusted.
            let clearance = if self.sub > 0 {
                if c.h < 490. {
                    99.
                } else {
                    (55. + c.h * 0.12).min(160.)
                }
            } else {
                16.
            };
            self.panel(c, m, margin, (track - clearance).max(183.));
        } else if self.pressed.is_none() {
            self.hint(c, track);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player::media_info::{Chapter, Track};

    fn controls(options: &PlaybackOptions) -> Transport<'_> {
        let track = || Track {
            id: 1,
            label: "Français".into(),
            detail: String::new(),
        };
        let info = MediaInfo {
            audio: vec![track()],
            subs: vec![track()],
            chapters: vec![Chapter {
                start: 0,
                title: "Prologue".into(),
            }],
            quality: String::new(),
            codec: String::new(),
            audio_only: false,
            artwork: false,
        };
        let mut ui = Transport::for_media("Film", options, info, Vec::new());
        ui.duration = 7_200_000;
        ui.seekable = true;
        ui.speed = 1.25;
        ui
    }

    #[test]
    fn refill_progress_is_shown_only_while_buffering() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        for (waiting, percent, expected) in [
            (true, Some(37), "Mise en mémoire tampon · 37 %"),
            (true, None, "Mise en mémoire tampon…"),
            (false, Some(37), ""),
        ] {
            ui.buffering = waiting;
            ui.buffer_percent = percent;
            let mut canvas = Canvas::new(720., 400., 1.);
            ui.draw(&mut canvas, 0);
            assert_eq!(canvas.events.contains("Mise en mémoire tampon"), waiting);
            assert!(canvas.events.contains(expected));
        }
    }

    #[test]
    fn transport_and_menu_targets_do_not_overlap_at_layout_breakpoints() {
        let options = PlaybackOptions {
            previous_title: Some("A".into()),
            next_title: Some("C".into()),
            download_available: true,
            ..Default::default()
        };
        let mut ui = controls(&options);
        ui.sub = 1;
        for (w, h) in [
            (400., 200.),
            (630., 325.),
            (889., 489.),
            (890., 489.),
            (999., 490.),
            (1000., 500.),
            (1254., 720.),
            (1255., 720.),
            (3840., 2160.),
        ] {
            for menu in [
                None,
                Some(Menu::Captions),
                Some(Menu::Audio),
                Some(Menu::Speed),
            ] {
                ui.menu = menu;
                let mut c = Canvas::new(w, h, 1.);
                ui.draw(&mut c, 0);
                let bounds = Rect::from_min_size(Pos2::ZERO, vec2(c.w, c.h));
                for (i, hit) in ui.hits.iter().enumerate() {
                    assert!(
                        bounds.contains_rect(hit.rect),
                        "{:?} at {w} × {h}",
                        hit.action
                    );
                    // The menu backdrop deliberately absorbs presses between rows.
                    if hit.action == Action::Panel {
                        continue;
                    }
                    for other in &ui.hits[i + 1..] {
                        assert!(
                            !hit.rect.intersects(other.rect),
                            "{:?} intersects {:?} at {w} × {h}",
                            hit.action,
                            other.action
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn compact_tools_keep_the_same_menus_as_their_labelled_counterparts() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        for (width, labelled) in [(630., false), (1280., true)] {
            let mut canvas = Canvas::new(width, 720., 1.);
            ui.draw(&mut canvas, 0);
            for (menu, title) in [
                (Menu::Chapters, "Chapitres"),
                (Menu::Audio, "Audio"),
                (Menu::Captions, "Sous-titres"),
            ] {
                assert!(ui.hits.iter().any(|h| h.action == Action::Menu(menu)));
                assert_eq!(
                    canvas.events.contains(title),
                    labelled,
                    "{title} at {width}"
                );
            }
        }
    }
}
