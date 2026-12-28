//! All targets come from the same rectangles that we draw, including after resize.
use super::*;

// ASS uses BGR. Keep these in sync with ACCENT and FOCUS in style.rs.
const ACCENT: &str = "F6C892";
const FOCUS: &str = "FFE5C8";

fn centered(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_center_size(pos2(x, y), vec2(w, h))
}

fn bubble(c: &mut Canvas, center: f32, y: f32, text: &str) {
    let width = (text.chars().count() as f32 * 8.0 + 30.).min(c.w - 32.);
    let x = center.clamp(16. + width / 2., c.w - 16. - width / 2.);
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
            let hover = self.register(
                centered(center, y, width, 40.),
                if enabled { action } else { Action::Inactive },
            );
            let lit = enabled && hover;
            c.rect(
                (left, y - 20., width, 40.),
                10.,
                if lit { ACCENT } else { WHITE },
                if lit {
                    1.
                } else if enabled {
                    0.14
                } else {
                    0.05
                },
            );
            let ink = if lit {
                INK
            } else if enabled {
                WHITE
            } else {
                LIGHT
            };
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
        let hover = self.register(centered(x, y, 46., 46.), Action::Close);
        if hover {
            c.circle((x, y), 22., WHITE, 0.15);
            bubble(c, x, y + 48., "Retour à la bibliothèque");
        }
        c.text(
            (x, y),
            5,
            26.,
            ICON,
            if hover { ACCENT } else { WHITE },
            "\u{E72B}",
        );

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
        let stamp_y = y - 26.;
        c.text((margin, stamp_y), 4, 21., BOLD, WHITE, &clock(at));
        if self.duration > 0 && !self.options.live && self.menu.is_none() {
            let hover = self.register(
                centered(c.w - margin - 38., stamp_y, 88., 25.),
                Action::Time,
            );
            let end = if self.remaining {
                format!("−{}", clock(total.saturating_sub(at)))
            } else {
                clock(total)
            };
            c.text(
                (c.w - margin, stamp_y),
                6,
                21.,
                BOLD,
                if hover { ACCENT } else { WHITE },
                &end,
            );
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
            bubble(c, x, y - 65., &hint);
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
                let hover = self.register(centered(x + dx, y, 46., 48.), Action::Jump(n));
                skip_icon(c, x + dx, y, n < 0, if hover { ACCENT } else { WHITE });
            }
        }
    }

    fn sound_and_stop(&mut self, c: &mut Canvas, margin: f32, y: f32) {
        let label = c.w >= 1_000.;
        let width = if label { 106. } else { 44. };
        let stop = centered(margin + width / 2., y, width, 42.);
        let hover = self.register(stop, Action::Stop);
        c.rect(
            (margin, stop.top(), width, stop.height()),
            10.,
            if hover { ACCENT } else { WHITE },
            if hover { 1. } else { 0.14 },
        );
        let ink = if hover { INK } else { WHITE };
        c.rect((margin + 14., y - 8., 16., 16.), 2.5, ink, 1.);
        if label {
            c.text((margin + 40., y - 1.), 4, 20., BOLD, ink, "Arrêter");
        }
        let x = stop.right() + 33.;
        let silent = self.muted || self.volume <= 0.;
        let hover = self.register(centered(x, y, 42., 44.), Action::Mute);
        let glyph = if silent {
            "\u{E74F}"
        } else if self.volume < 35. {
            "\u{E993}"
        } else if self.volume < 70. {
            "\u{E994}"
        } else {
            "\u{E995}"
        };
        c.text(
            (x, y),
            5,
            23.,
            ICON,
            if hover { ACCENT } else { WHITE },
            glyph,
        );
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
        let mut x = c.w - margin - 12.;
        let spacing = (c.w / 17.).clamp(36., 54.);
        let speed = speed_label(self.speed);
        for (action, icon, show) in [
            (
                Action::Full,
                if self.full { "\u{E73F}" } else { "\u{E740}" },
                true,
            ),
            (Action::Menu(Menu::Speed), &speed, !self.options.live),
            (
                Action::Menu(Menu::Captions),
                "\u{E7F0}",
                !self.info.subs.is_empty() || !self.external.is_empty(),
            ),
            (
                Action::Menu(Menu::Audio),
                "\u{E7F6}",
                !self.info.audio.is_empty(),
            ),
            (
                Action::Menu(Menu::Chapters),
                "\u{E8FD}",
                self.seekable && !self.info.chapters.is_empty(),
            ),
        ] {
            if !show {
                continue;
            }
            let rate = action == Action::Menu(Menu::Speed);
            let pad = if rate && speed.chars().count() > 3 {
                8.
            } else {
                0.
            };
            x -= pad;
            let hover = self.register(centered(x, y, spacing.min(46.) + pad * 2., 44.), action);
            let selected = matches!(action,Action::Menu(m) if self.menu==Some(m));
            if hover || selected {
                c.rect(
                    (
                        x - spacing.min(42.) / 2. - pad,
                        y - 21.,
                        spacing.min(42.) + pad * 2.,
                        42.,
                    ),
                    9.,
                    WHITE,
                    0.13,
                );
            }
            let color = if hover || selected || rate && self.speed != 1. {
                ACCENT
            } else {
                WHITE
            };
            c.text(
                (x, y),
                5,
                if rate { 22. } else { 23. },
                if rate { BOLD } else { ICON },
                color,
                icon,
            );
            if self.sub > 0 && action == Action::Menu(Menu::Captions) {
                c.rect((x - 8., y + 16., 16., 2.5), 1., ACCENT, 1.);
            }
            x -= spacing + pad;
        }
    }

    fn hint(&self, c: &mut Canvas, y: f32) {
        let Some(hit) = self.hit() else { return };
        let label = match hit.action {
            Action::Jump(-10) => "Reculer de 10 s  ·  ←",
            Action::Jump(_) => "Avancer de 30 s  ·  →",
            Action::Play if self.paused => "Lecture  ·  Espace",
            Action::Play => "Pause  ·  Espace",
            Action::Stop => "Arrêter la lecture  ·  Q",
            Action::Mute if self.muted => "Réactiver le son  ·  M",
            Action::Mute => "Couper le son  ·  M",
            Action::Full if self.full => "Quitter le plein écran  ·  F",
            Action::Full => "Plein écran  ·  F",
            Action::Menu(Menu::Speed) => "Vitesse de lecture",
            Action::Menu(Menu::Chapters) => "Chapitres",
            Action::Menu(Menu::Audio) => "Piste audio",
            Action::Menu(Menu::Captions) => "Sous-titres  ·  J",
            Action::Time if self.remaining => "Afficher la durée",
            Action::Time => "Afficher le temps restant",
            _ => return,
        };
        bubble(c, hit.rect.center().x, y - 63., label);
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
        c.text((x + 21., y), 4, 19., BODY, LIGHT, label);
        for (step, dx, text) in [(-1, 165., "−"), (0, 98., value.as_str()), (1, 31., "+")] {
            let center = x + width - dx;
            let w = if step == 0 { 93. } else { 32. };
            let hover = self.register(centered(center, y, w, 32.), Action::Adjust(setting, step));
            if hover || step != 0 {
                c.rect(
                    (center - w / 2., y - 15., w, 30.),
                    7.,
                    WHITE,
                    if hover { 0.17 } else { 0.07 },
                );
            }
            c.text(
                (center, y - 1.),
                5,
                if step == 0 { 18. } else { 23. },
                BOLD,
                if hover { ACCENT } else { WHITE },
                text,
            );
        }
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
                let hover = active
                    && self.register(
                        centered(center, top + 27., 36., 38.),
                        Action::Page(direction),
                    );
                c.text(
                    (center, top + 27.),
                    5,
                    16.,
                    ICON,
                    if hover {
                        ACCENT
                    } else if active {
                        WHITE
                    } else {
                        "737373"
                    },
                    icon,
                );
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
                centered(x + width / 2., y, width - 16., row_height),
                Action::Pick(i),
            );
            if self.focus.map_or(hover, |f| i == f) {
                c.rect(
                    (x + 8., y - row_height / 2., width - 16., row_height),
                    8.,
                    WHITE,
                    0.10,
                );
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
            bubble(c, c.w / 2., c.h * 0.46, "Mise en mémoire tampon…");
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
