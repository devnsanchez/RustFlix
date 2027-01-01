//! All targets come from the same rectangles that we draw, including after resize.
use super::*;

// ASS uses BGR. Convert the catalogue accents once, at compile time.
const fn bgr(color: eframe::egui::Color32) -> [u8; 6] {
    const HEX: &[u8] = b"0123456789ABCDEF";
    let [r, g, b, _] = color.to_array();
    let mut out = [0; 6];
    let mut i = 0;
    while i < 3 {
        let channel = [b, g, r][i] as usize;
        out[2 * i] = HEX[channel >> 4];
        out[2 * i + 1] = HEX[channel & 15];
        i += 1;
    }
    out
}

const fn hex_text(bytes: &[u8; 6]) -> &str {
    match str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => unreachable!(),
    }
}

const ACCENT: &str = hex_text(&bgr(crate::style::ACCENT));
const FOCUS: &str = hex_text(&bgr(crate::style::FOCUS));

impl Menu {
    fn title(self) -> &'static str {
        match self {
            Self::Options => "Options",
            Self::Audio => "Piste audio",
            Self::Speed => "Vitesse de lecture",
            Self::Captions => "Sous-titres",
            Self::Chapters => "Chapitres",
        }
    }

    fn glyph(self) -> &'static str {
        match self {
            Self::Options => "\u{E713}",
            Self::Audio => "\u{E7F6}",
            Self::Speed => "\u{E916}",
            Self::Captions => "\u{E7F0}",
            Self::Chapters => "\u{E8FD}",
        }
    }

    fn width(self) -> f32 {
        match self {
            Self::Speed => 336.,
            Self::Options => 366.,
            _ => 424.,
        }
    }
}

enum Face {
    Quiet,
    Raised,
    Selected,
}

fn centered(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_center_size(pos2(x, y), vec2(w, h))
}

// ASS gives us no text metrics. Budget more space for wide glyphs before the
// right-aligned metadata, while keeping language and accessibility labels legible.
fn glyph_width(ch: char) -> f32 {
    match ch {
        ' ' | '·' | '.' | 'i' | 'j' | 'l' | 'I' | 't' | 'f' | 'r' => 0.3,
        'M' | 'W' | 'm' | 'w' => 0.78,
        _ if ch.is_ascii_uppercase() => 0.58,
        _ if ch <= '\u{024f}' => 0.45,
        _ => 1.,
    }
}

fn fit_label(text: &str, width: f32, size: f32) -> String {
    let mut room = width / size - 0.8;
    let limit = text
        .chars()
        .take_while(|&ch| {
            room -= glyph_width(ch);
            room >= 0.
        })
        .count();
    shorten(text, limit)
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
    c.path((x - 12., y - 13.), 0.75, ink, path);
    c.text(
        (x, y + 0.5),
        5,
        13.,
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
        let (fill, opacity, ink) = if pressed {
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

    fn header(&mut self, c: &mut Canvas, margin: f32) {
        let y = if c.h < 490. { 30. } else { 38. };
        let x = margin + 14.;
        let embedded = self.options.embedded();
        let back = if embedded {
            Action::Reduce
        } else {
            Action::Stop
        };
        let (ink, hover) = self.button(c, centered(x, y, 40., 40.), back, Face::Quiet);
        if hover {
            bubble(
                c,
                x,
                y + 42.,
                if embedded {
                    "Réduire le lecteur"
                } else {
                    "Arrêter  ·  Q"
                },
            );
        }
        c.text((x, y), 5, 20., ICON, ink, "\u{E72B}");
        let mut right = c.w - margin;
        if let Some(menu) = self.menu {
            right -= menu.width() + 12.;
        } else {
            if embedded {
                let close = right - 14.;
                let (ink, hover) =
                    self.button(c, centered(close, y, 40., 40.), Action::Stop, Face::Quiet);
                c.text((close, y), 5, 17., ICON, ink, "\u{E711}");
                if hover {
                    bubble(c, close, y + 42., "Arrêter la lecture  ·  Q");
                }
                right -= 54.;
            }
            if self.options.live {
                c.circle((right - 74., y), 3.5, ACCENT, 1.);
                c.text((right, y), 6, 18., BOLD, WHITE, "En direct");
                right -= 90.;
            }
        }
        let start = x + 32.;
        let size = if c.w >= 890. { 24. } else { 21. };
        let title = if self.info.audio_only && !self.info.artwork {
            "Musique"
        } else {
            self.title
        };
        c.text(
            (start, y),
            4,
            size,
            BOLD,
            WHITE,
            &fit_label(title, right - start, size),
        );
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

    fn timeline(&mut self, c: &mut Canvas, margin: f32, y: f32, controls_y: f32, buffer: u64) {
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
        let radius = if hover || drag { 3. } else { 1.75 };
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
                    if hover || drag { 6.5 } else { 4.5 },
                    ACCENT,
                    1.,
                );
            }
        }
        // A separate line on narrow windows leaves the queue controls reachable.
        let inline = c.w >= 980.;
        if inline || self.menu.is_none() {
            let stamp_y = if inline { controls_y } else { y - 32. };
            let start = if inline { margin + 154. } else { margin };
            let mut time = clock(at);
            let toggle = self.duration > 0 && !self.options.live;
            let ink = if toggle {
                let end = if self.remaining {
                    format!("−{}", clock(total.saturating_sub(at)))
                } else {
                    clock(total)
                };
                time.push_str(&format!("  /  {end}"));
                let width = (time.chars().count() as f32 * 8. + 10.).min(184.);
                let rect = centered(start + width / 2. - 5., stamp_y, width, 30.);
                self.button(c, rect, Action::Time, Face::Quiet).0
            } else {
                WHITE
            };
            c.text((start, stamp_y), 4, 17., BOLD, ink, &time);
        }
        if hover || drag {
            let x = self.pointer.x.clamp(margin, margin + w);
            c.rect((x - 1., y - 9., 2., 18.), 1., WHITE, 1.);
            let mut hint = clock(preview);
            if let Some(ch) = self
                .info
                .chapters
                .iter()
                .rev()
                .find(|ch| ch.start <= preview)
            {
                hint.push_str(&format!("   ·   {}", shorten(&ch.title, 35)));
            }
            bubble(c, x, if inline { y - 32. } else { y - 70. }, &hint);
        }
    }

    fn transport(&mut self, c: &mut Canvas, y: f32) {
        let x = c.w / 2.;
        let r = if c.w >= 890. { 20. } else { 18. };
        let hover = self.register(centered(x, y, 46., 46.), Action::Play);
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
            c.path((x - 5., y - 7.), 0.7, INK, "m 0 0 l 17 10 0 20");
        } else {
            for dx in [-5.5, 2.] {
                c.rect((x + dx, y - 7., 3.5, 14.), 1., INK, 1.);
            }
        }
        if self.seekable {
            let gap = 54.;
            for (dx, n) in [(-gap, -10), (gap, 30)] {
                let (ink, _) = self.button(
                    c,
                    centered(x + dx, y, 40., 40.),
                    Action::Jump(n),
                    Face::Quiet,
                );
                skip_icon(c, x + dx, y, n < 0, ink);
            }
        }
        let offset = if self.seekable { 100. } else { 54. };
        for (dx, action, glyph, title) in [
            (
                -offset,
                Action::Previous,
                "\u{E892}",
                &self.options.previous_title,
            ),
            (offset, Action::Next, "\u{E893}", &self.options.next_title),
        ] {
            if title.is_some() {
                let (ink, _) = self.button(c, centered(x + dx, y, 38., 40.), action, Face::Quiet);
                c.text((x + dx, y), 5, 17., ICON, ink, glyph);
            }
        }
    }

    fn sound(&mut self, c: &mut Canvas, margin: f32, y: f32) {
        let x = margin + 14.;
        let silent = self.muted || self.volume <= 0.;
        let (ink, _) = self.button(
            c,
            centered(x, y, 38., 40.),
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
        c.text((x, y), 5, 19., ICON, ink, glyph);
        let width = (c.w * 0.11).clamp(74., 92.);
        let start = x + 26.;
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
    }

    fn tools(&mut self, c: &mut Canvas, margin: f32, y: f32) {
        let right = c.w - margin - 14.;
        let (ink, _) = self.button(c, centered(right, y, 40., 40.), Action::Full, Face::Quiet);
        c.text(
            (right, y),
            5,
            19.,
            ICON,
            ink,
            if self.full { "\u{E73F}" } else { "\u{E740}" },
        );
        if self.options_menu().next().is_some() {
            let x = right - 46.;
            let face = if self.menu.is_some() {
                Face::Selected
            } else {
                Face::Quiet
            };
            let (ink, _) = self.button(
                c,
                centered(x, y, 40., 40.),
                Action::Menu(Menu::Options),
                face,
            );
            c.text((x, y), 5, 20., ICON, ink, "\u{E713}");
        }
    }

    fn hint(&self, c: &mut Canvas, y: f32) {
        let Some(hit) = self.hit() else { return };
        let summary;
        let label = match hit.action {
            Action::Jump(-10) => "Reculer de 10 s  ·  ←",
            Action::Jump(_) => "Avancer de 30 s  ·  →",
            Action::Play if self.paused => "Lecture  ·  Espace",
            Action::Play => "Pause  ·  Espace",
            Action::Next | Action::Previous => {
                let (title, label, key) = if hit.action == Action::Next {
                    (&self.options.next_title, "Suivant", "→")
                } else {
                    (&self.options.previous_title, "Précédent", "←")
                };
                let title = title.as_deref().filter(|s| !s.is_empty()).unwrap_or(label);
                summary = format!("{}  ·  Ctrl + {key}", shorten(title, 36));
                &summary
            }
            Action::Mute if self.volume <= 0. => "Rétablir le son à 25 %  ·  M",
            Action::Mute if self.muted => "Réactiver le son  ·  M",
            Action::Mute => "Couper le son  ·  M",
            Action::Volume => {
                summary = format!("Volume  ·  {:.0} %", self.volume);
                &summary
            }
            Action::Full if self.full => "Quitter le plein écran  ·  F ou F11",
            Action::Full => "Plein écran  ·  F ou F11",
            Action::Menu(Menu::Options) => "Options de lecture",
            Action::Time if self.remaining => "Afficher la durée",
            Action::Time => "Afficher le temps restant",
            _ => return,
        };
        bubble(
            c,
            hit.rect.center().x,
            if c.w < 980. { y - 70. } else { y - 32. },
            label,
        );
    }

    fn row(&self, menu: Menu, index: usize) -> (String, String) {
        match menu {
            Menu::Options => {
                let action = self.row_action(menu, index);
                let Action::Menu(submenu) = action else {
                    return ("Télécharger".into(), "Sur ce PC".into());
                };
                let detail = match submenu {
                    Menu::Speed => speed_label(self.speed),
                    _ => self
                        .selected(submenu)
                        .map(|i| self.row(submenu, i).0)
                        .unwrap_or_default(),
                };
                (submenu.title().into(), detail)
            }
            Menu::Speed => {
                let speed = SPEEDS[index];
                let name = if speed == 1. {
                    "1× · Normale".to_owned()
                } else {
                    speed_label(speed)
                };
                let remaining = self.duration.saturating_sub(self.position);
                let detail = if remaining > 0 && !self.options.live {
                    format!("Reste {}", clock((remaining as f64 / speed) as u64))
                } else {
                    String::new()
                };
                (name, detail)
            }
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
        let delay = |seconds: f64| {
            let ms = (seconds * 1000.).round() as i64;
            if ms == 0 {
                "0 ms".to_owned()
            } else {
                format!("{ms:+} ms")
            }
        };
        let (label, value) = match setting {
            Setting::AudioDelay => ("Décalage audio", delay(self.offsets[0])),
            Setting::SubDelay => ("Décalage", delay(self.offsets[1])),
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

    fn fit_menu_rows(&mut self, count: usize, capacity: usize, current: Option<usize>) {
        let rows = capacity.max(1).min(count);
        if let Some(i) = self.focus.or(current) {
            if self.rows == 0 {
                self.scroll = i.saturating_sub(rows / 2);
            } else if self.focus.is_some() || (self.scroll..self.scroll + self.rows).contains(&i) {
                // Keep a visible selection on resize, without undoing manual paging.
                self.scroll = self.scroll.min(i).max((i + 1).saturating_sub(rows));
            }
        }
        self.rows = rows;
        self.scroll = self.scroll.min(count.saturating_sub(rows));
    }

    fn panel_header(&mut self, c: &mut Canvas, menu: Menu, panel: Rect, count: usize) {
        let x = panel.left();
        let right = panel.right();
        let y = panel.top() + 25.;
        let paged = self.rows < count;
        let heading = if menu == Menu::Speed && paged {
            "Vitesse"
        } else {
            menu.title()
        };
        if menu == Menu::Options {
            c.text((x + 27., y), 5, 19., ICON, ACCENT, menu.glyph());
        } else {
            let (ink, _) = self.button(
                c,
                centered(x + 25., y, 34., 34.),
                Action::Menu(Menu::Options),
                Face::Quiet,
            );
            c.text((x + 25., y), 5, 17., ICON, ink, "\u{E72B}");
        }
        c.text((x + 48., y - 1.), 4, 23., BOLD, WHITE, heading);
        let (ink, _) = self.button(
            c,
            centered(right - 28., y, 34., 34.),
            Action::DismissMenu,
            Face::Raised,
        );
        c.text((right - 28., y), 5, 16., ICON, ink, "\u{E711}");
        if paged {
            for (direction, dx, glyph) in [(-1, 110., "\u{E70E}"), (1, 70., "\u{E70D}")] {
                let active = if direction < 0 {
                    self.scroll > 0
                } else {
                    self.scroll + self.rows < count
                };
                let center = right - dx;
                let ink = if active {
                    self.button(
                        c,
                        centered(center, y, 34., 34.),
                        Action::Page(direction),
                        Face::Raised,
                    )
                    .0
                } else {
                    "808080"
                };
                c.text((center, y), 5, 16., ICON, ink, glyph);
            }
            if menu == Menu::Captions && self.sub > 0 && self.scroll > 0 {
                // The normal "Désactivés" row may be many pages away.
                let center = right - 196.;
                let (ink, _) = self.button(
                    c,
                    centered(center, y, 108., 34.),
                    Action::Pick(0),
                    Face::Raised,
                );
                c.text((center, y), 5, 17., BOLD, ink, "Désactiver");
            } else {
                let range = if self.rows == 1 {
                    format!("{} / {count}", self.scroll + 1)
                } else {
                    format!("{}–{} / {count}", self.scroll + 1, self.scroll + self.rows)
                };
                c.text((right - 139., y), 6, 17., BODY, LIGHT, &range);
            }
        } else if menu != Menu::Speed && panel.bottom() < 310. {
            c.text((right - 55., y), 6, 17., BODY, LIGHT, "Échap");
        }
        c.rect((x + 15., y + 24., panel.width() - 30., 1.), 0., WHITE, 0.14);
    }

    fn panel_row(&mut self, c: &mut Canvas, menu: Menu, i: usize, selected: bool, rect: Rect) {
        let action = self.row_action(menu, i);
        let hover = self.register(rect, action);
        let focused = self.focus == Some(i);
        let highlighted = focused || self.focus.is_none() && hover;
        let y = rect.center().y;
        let x = rect.left();
        if selected || highlighted {
            c.rect(
                (x, rect.top(), rect.width(), rect.height()),
                8.,
                if selected { ACCENT } else { WHITE },
                if highlighted { 0.2 } else { 0.12 },
            );
        }
        if focused {
            c.rect((x, y - 11., 3., 22.), 1.5, FOCUS, 1.);
        }
        if selected {
            c.circle((x + 20., y), 11., ACCENT, 1.);
            c.text((x + 20., y), 5, 13., ICON, INK, "\u{E73E}");
        }
        let (label, detail) = self.row(menu, i);
        let label_x = x + 40.;
        let mut right = rect.right() - 13.;
        if menu == Menu::Options {
            let glyph = if let Action::Menu(submenu) = action {
                c.text((right - 4., y), 5, 12., ICON, LIGHT, "\u{E76C}");
                right -= 22.;
                submenu.glyph()
            } else {
                "\u{E896}"
            };
            c.text((x + 20., y), 5, 16., ICON, LIGHT, glyph);
        }
        let available = right - label_x;
        let ink = if selected { FOCUS } else { WHITE };
        if rect.height() >= 50. && !(menu == Menu::Captions && i == 0) {
            let number = if menu == Menu::Audio { i + 1 } else { i };
            let track = if detail.is_empty() {
                format!("Piste {number}")
            } else {
                format!("Piste {number}  ·  {detail}")
            };
            c.text(
                (label_x, y - 10.),
                4,
                20.,
                BOLD,
                ink,
                &fit_label(&label, available, 20.),
            );
            c.text(
                (label_x, y + 11.),
                4,
                17.,
                BODY,
                LIGHT,
                &fit_label(&track, available, 17.),
            );
        } else {
            let detail = fit_label(&detail, 144., 17.);
            let budget = if detail.is_empty() {
                available
            } else {
                available - 16. - detail.chars().map(glyph_width).sum::<f32>() * 17.
            };
            c.text(
                (label_x, y),
                4,
                19.,
                BOLD,
                ink,
                &fit_label(&label, budget, 19.),
            );
            if !detail.is_empty() {
                c.text(
                    (right, y),
                    6,
                    17.,
                    BODY,
                    if selected { FOCUS } else { LIGHT },
                    &detail,
                );
            }
        }
    }

    fn panel(&mut self, c: &mut Canvas, menu: Menu, margin: f32, bottom: f32) {
        let count = self.count(menu);
        let current = self.selected(menu);
        let settings: &[Setting] = match menu {
            Menu::Captions if self.sub > 0 => &[Setting::SubSize, Setting::SubDelay],
            Menu::Audio if !self.info.audio_only => &[Setting::AudioDelay],
            _ => &[],
        };
        let compact = bottom < 310.;
        let row_height = if compact {
            36.
        } else if matches!(menu, Menu::Audio | Menu::Captions) {
            54.
        } else {
            43.
        };
        let setting_height = if compact { 35. } else { 40. };
        let extra = if settings.is_empty() {
            0.
        } else {
            settings.len() as f32 * setting_height + 8.
        };
        let footer = if compact && menu != Menu::Options {
            0.
        } else {
            31.
        };
        let fixed = 54. + 8. + extra + footer;
        self.fit_menu_rows(
            count,
            ((bottom - 8. - fixed) / row_height) as usize,
            current,
        );
        let height = fixed + self.rows as f32 * row_height;
        let width = menu.width();
        let x = c.w - width - margin;
        let top = bottom - height;
        let panel = Rect::from_min_size(pos2(x, top), vec2(width, height));
        self.register(panel, Action::Panel);
        c.rect(
            (x - 1., top - 1., width + 2., height + 2.),
            16.,
            WHITE,
            0.18,
        );
        c.rect((x, top, width, height), 15., PANEL, 0.99);
        self.panel_header(c, menu, panel, count);
        for row in 0..self.rows {
            let i = row + self.scroll;
            let y = top + 54. + (row as f32 + 0.5) * row_height;
            let rect = centered(panel.center().x, y, width - 16., row_height - 2.);
            self.panel_row(c, menu, i, current == Some(i), rect);
        }
        if !settings.is_empty() {
            let start = bottom - footer - extra;
            c.rect((x + 15., start - 4., width - 30., 1.), 0., WHITE, 0.14);
            for (i, setting) in settings.iter().enumerate() {
                self.setting_row(
                    c,
                    *setting,
                    x,
                    start + (i as f32 + 0.5) * setting_height,
                    width,
                );
            }
        }
        if footer > 0. {
            c.rect((x + 15., bottom - footer, width - 30., 1.), 0., WHITE, 0.14);
            let summary;
            let hint = match self.hit().map(|h| h.action) {
                Some(Action::Adjust(Setting::SubSize, 0)) => "Rétablir la taille du texte à 100 %",
                Some(Action::Adjust(_, 0)) => "Annuler le décalage",
                Some(Action::Adjust(Setting::AudioDelay, step)) => {
                    if step < 0 {
                        "Avancer le son de 50 ms"
                    } else {
                        "Retarder le son de 50 ms"
                    }
                }
                Some(Action::Adjust(Setting::SubDelay, step)) => {
                    if step < 0 {
                        "Avancer les sous-titres de 100 ms"
                    } else {
                        "Retarder les sous-titres de 100 ms"
                    }
                }
                Some(Action::Adjust(Setting::SubSize, step)) => {
                    if step < 0 {
                        "Réduire le texte"
                    } else {
                        "Agrandir le texte"
                    }
                }
                Some(Action::Page(-1)) => "Page précédente",
                Some(Action::Page(_)) => "Page suivante",
                Some(Action::DismissMenu) => "Fermer les options",
                Some(Action::Menu(Menu::Options)) => "Retour aux options",
                Some(Action::Menu(Menu::Captions)) => "Changer de piste  ·  J ou Maj + J",
                _ if menu == Menu::Options => {
                    let mut details = vec![self.info.quality.as_str(), self.info.codec.as_str()];
                    let end;
                    if self.duration > 0 && !self.options.live {
                        end = end_time(self.duration.saturating_sub(self.position), self.speed);
                        details.push(&end);
                    }
                    details.retain(|s| !s.is_empty());
                    summary = fit_label(&details.join("   ·   "), width - 24., 16.);
                    if summary.is_empty() {
                        "↑ ↓ Choisir   ·   Entrée Valider"
                    } else {
                        &summary
                    }
                }
                _ => "↑ ↓ Choisir   ·   Entrée Valider   ·   Échap Fermer",
            };
            c.text((panel.center().x, bottom - 16.), 5, 16., BODY, LIGHT, hint);
        }
    }

    pub(super) fn draw(&mut self, c: &mut Canvas, buffer: u64) {
        self.hits.clear();
        let margin = (c.w * 0.03).clamp(22., 48.);
        let compact = c.h < 490. || c.w < 890.;
        let y = c.h - if compact { 34. } else { 40. };
        let track = y - 43.;
        self.header(c, margin);
        if self.info.audio_only && !self.info.artwork {
            self.artwork(c);
        }
        self.timeline(c, margin, track, y, buffer);
        self.sound(c, margin, y);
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
    fn captions_show_the_active_track_and_a_single_off_target_even_on_one_row() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        ui.external = (1..=24).map(|i| format!("Traduction {i}")).collect();
        ui.menu = Some(Menu::Captions);
        ui.sub = 17;
        for (w, h) in [(630., 325.), (1280., 720.), (720., 405.), (3840., 2160.)] {
            let mut canvas = Canvas::new(w, h, 1.);
            ui.draw(&mut canvas, 0);
            assert!(canvas.events.contains("Traduction 16"));
            assert!(canvas.events.contains("Désactiver"));
            assert!(canvas.events.contains('\u{E73E}'));
            for action in [
                Action::Pick(17),
                Action::Pick(0),
                Action::DismissMenu,
                Action::Page(-1),
                Action::Page(1),
            ] {
                assert_eq!(
                    ui.hits.iter().filter(|h| h.action == action).count(),
                    1,
                    "{action:?} at {w} × {h}"
                );
            }
        }
        ui.scroll = 0;
        let mut canvas = Canvas::new(630., 325., 1.);
        ui.draw(&mut canvas, 0);
        assert_eq!(ui.rows, 1);
        assert!(canvas.events.contains("Désactivés"));
        assert!(!canvas.events.contains("Désactiver"));
        assert_eq!(
            ui.hits
                .iter()
                .filter(|h| h.action == Action::Pick(0))
                .count(),
            1
        );
    }

    #[test]
    fn focused_track_stays_visible_when_the_panel_shrinks() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        ui.fit_menu_rows(24, 8, Some(15));
        assert_eq!(ui.scroll, 11);
        ui.focus = Some(18);
        ui.fit_menu_rows(24, 1, Some(15));
        assert_eq!(ui.scroll, 18);
        ui.focus = None;
        ui.scroll = 3;
        ui.fit_menu_rows(24, 1, Some(15));
        assert_eq!(ui.scroll, 3);
    }

    #[test]
    fn menu_checks_only_match_real_selections() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        ui.speed = 1.2;
        ui.info.chapters[0].start = 30_000;
        for menu in [Menu::Speed, Menu::Audio, Menu::Chapters] {
            assert_eq!(ui.selected(menu), None);
        }
        ui.aid = 1;
        ui.position = 30_000;
        ui.speed = 1.25;
        assert_eq!(ui.selected(Menu::Speed), Some(3));
        assert_eq!(ui.selected(Menu::Audio), Some(0));
        assert_eq!(ui.selected(Menu::Chapters), Some(0));
        assert_eq!(ui.selected(Menu::Captions), Some(0));
    }

    #[test]
    fn speed_rows_use_the_unplayed_duration_and_omit_unknown_durations() {
        let options = PlaybackOptions::default();
        let mut ui = controls(&options);
        ui.position = 3_600_000;
        assert_eq!(ui.row(Menu::Speed, 0).1, "Reste 2:00:00");
        assert_eq!(ui.row(Menu::Speed, 2).1, "Reste 1:00:00");
        assert_eq!(ui.row(Menu::Speed, 6).1, "Reste 30:00");
        ui.duration = 0;
        assert!(ui.row(Menu::Speed, 2).1.is_empty());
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
        ui.remaining = true;
        ui.position = 3_600_000;
        for (w, h) in [
            (400., 200.),
            (630., 325.),
            (979., 490.),
            (980., 490.),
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
                Some(Menu::Options),
                Some(Menu::Captions),
                Some(Menu::Audio),
                Some(Menu::Chapters),
                Some(Menu::Speed),
            ] {
                ui.menu = menu;
                ui.rows = 0;
                ui.scroll = 0;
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
    fn secondary_controls_share_one_menu_at_every_width() {
        let options = PlaybackOptions {
            download_available: true,
            ..Default::default()
        };
        let mut ui = controls(&options);
        for width in [630., 1280.] {
            let mut canvas = Canvas::new(width, 720., 1.);
            ui.draw(&mut canvas, 0);
            assert!(
                ui.hits
                    .iter()
                    .any(|h| h.action == Action::Menu(Menu::Options))
            );
            assert!(!ui.hits.iter().any(|h| matches!(
                h.action,
                Action::Download
                    | Action::Menu(Menu::Speed | Menu::Captions | Menu::Audio | Menu::Chapters)
            )));
            assert!(!canvas.events.contains("Prologue"));
            ui.toggle_menu(Menu::Options);
            ui.draw(&mut canvas, 0);
            for (menu, title) in [
                (Menu::Chapters, "Chapitres"),
                (Menu::Audio, "Piste audio"),
                (Menu::Captions, "Sous-titres"),
                (Menu::Speed, "Vitesse de lecture"),
            ] {
                assert!(ui.hits.iter().any(|h| h.action == Action::Menu(menu)));
                assert!(canvas.events.contains(title), "{title} at {width}");
            }
            assert!(ui.hits.iter().any(|h| h.action == Action::Download));
            ui.toggle_menu(Menu::Options);
        }
    }

    #[test]
    fn live_channel_controls_require_neighbors_and_do_not_offer_seeking() {
        for zapping in [false, true] {
            let options = PlaybackOptions {
                live: true,
                previous_title: zapping.then(|| "A".into()),
                next_title: zapping.then(|| "C".into()),
                ..Default::default()
            };
            let mut ui = controls(&options);
            ui.seekable = false;
            for width in [400., 720., 1280.] {
                ui.draw(&mut Canvas::new(width, 420., 1.), 0);
                for action in [Action::Previous, Action::Next] {
                    assert_eq!(ui.hits.iter().any(|h| h.action == action), zapping);
                }
                assert!(!ui.hits.iter().any(|h| matches!(
                    h.action,
                    Action::Scrub | Action::Jump(_) | Action::Time | Action::Download
                )));
            }
        }
    }

    #[test]
    fn live_options_only_offer_available_tracks() {
        let options = PlaybackOptions {
            live: true,
            ..Default::default()
        };
        let mut ui = controls(&options);
        ui.seekable = false;
        ui.info.subs.clear();
        assert_eq!(
            ui.options_menu().collect::<Vec<_>>(),
            [Action::Menu(Menu::Audio)]
        );
        ui.info.audio.clear();
        assert_eq!(ui.count(Menu::Options), 0);
        let mut c = Canvas::new(720., 405., 1.);
        ui.draw(&mut c, 0);
        assert!(!ui.hits.iter().any(|h| matches!(h.action, Action::Menu(_))));
        assert!(c.events.contains("En direct"));
    }
}
