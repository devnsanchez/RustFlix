//! The free channel catalogue is local. Only starting playback needs the network.
use super::*;
use crate::tv_channels::{CHANNELS, Channel};

const RESTRICTED: &str = "TV gratuite indisponible pour ce profil.";
const GAP: f32 = 12.;

#[derive(Clone, Default)]
struct Filters {
    query: String,
    group: Option<&'static str>,
}

enum Action {
    Tuner,
    Watch(&'static Channel),
}

impl Luma {
    pub(super) fn play_tv(&mut self, channel: &'static Channel) -> Result<(), String> {
        if self.tv_restricted() {
            return Err(RESTRICTED.into());
        }
        if !self.playing.is_empty() {
            return Err("Arrêtez la lecture en cours avant de regarder la TV.".into());
        }
        self.api.tv(channel, self.settings.clone())?;
        self.error.clear();
        self.playing = channel.name.to_owned();
        self.can_skip = CHANNELS.len() > 1;
        Ok(())
    }

    pub(super) fn tv_ui(&mut self, ui: &mut Ui) {
        let id = ui.make_persistent_id(("tv-filters", self.serial));
        let mut filters = ui.data(|d| d.get_temp::<Filters>(id)).unwrap_or_default();
        let action = Frame::NONE
            .inner_margin(Margin::symmetric(28, 0))
            .show(ui, |ui| {
                catalogue(
                    ui,
                    id,
                    &mut filters,
                    self.server.is_some(),
                    self.tv_restricted(),
                    &self.playing,
                )
            })
            .inner;
        ui.data_mut(|d| d.insert_temp(id, filters));
        match action {
            Some(Action::Tuner) => self.open(View::new("tuners", "Tuners Plex"), true),
            Some(Action::Watch(channel)) => {
                if let Err(message) = self.play_tv(channel) {
                    self.error = message;
                }
            }
            None => {}
        }
    }
}

fn search_key(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'ç' => 'c',
            'è' | 'é' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            _ => c,
        })
        .collect()
}

impl Filters {
    fn results(&self) -> Vec<&'static Channel> {
        let query = search_key(&self.query);
        CHANNELS
            .iter()
            .filter(|c| {
                self.group.is_none_or(|group| c.group == group)
                    && (query.is_empty() || search_key(c.name).contains(&query))
            })
            .collect()
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let mut groups = vec![None];
        for channel in CHANNELS {
            if !groups.contains(&Some(channel.group)) {
                groups.push(Some(channel.group));
            }
        }
        ui.horizontal_wrapped(|ui| {
            for group in groups {
                let name = group.unwrap_or("Toutes");
                let width = ui
                    .painter()
                    .layout_no_wrap(name.into(), font(14., true), FG)
                    .size()
                    .x
                    + 30.;
                let (tab, _) = ui.allocate_exact_size(vec2(width, 35.), Sense::hover());
                if button(ui, tab, name, name, "", self.group == group) {
                    self.group = group;
                }
            }
        });
    }
}

fn search(ui: &mut Ui, rect: Rect, id: Id, query: &mut String) {
    ui.painter().rect_filled(rect, 9, PANEL);
    icon(ui, rect.left_center() + vec2(20., 0.), SEARCH, 16., DIM);
    let field = rect
        .with_min_x(rect.left() + 38.)
        .with_max_x(rect.right() - if query.is_empty() { 10. } else { 40. });
    let response = ui.put(
        field,
        TextEdit::singleline(query)
            .id(id.with("query"))
            .hint_text("Rechercher une chaîne")
            .font(font(14., false))
            .char_limit(64)
            .desired_width(f32::INFINITY)
            .vertical_align(Align::Center)
            .frame(false),
    );
    if !query.is_empty() {
        let clear = Rect::from_center_size(rect.right_center() - vec2(20., 0.), Vec2::splat(30.));
        if tool(ui, clear, "Effacer la recherche TV", "\u{E711}") {
            query.clear();
        }
    }
    let color = if response.has_focus() { FOCUS } else { LINE };
    ui.painter()
        .rect_stroke(rect, 9, Stroke::new(1_f32, color), StrokeKind::Inside);
}

fn catalogue(
    ui: &mut Ui,
    id: Id,
    filters: &mut Filters,
    plex: bool,
    restricted: bool,
    playing: &str,
) -> Option<Action> {
    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, 38.), Sense::hover());
    let mut caption = row;
    if plex {
        let tuner = row.with_min_x(row.right() - 136.);
        if button(ui, tuner, "tv-plex", "Tuner Plex", SHOW, false) {
            return Some(Action::Tuner);
        }
        caption.max.x = tuner.left() - GAP;
    }
    if restricted {
        clipped(ui, caption, RESTRICTED, 15., false, DIM, 1);
        return None;
    }
    let field = if caption.width() >= 500. {
        let field = caption.with_min_x(caption.right() - (width * 0.3).clamp(228., 340.));
        caption.max.x = field.left() - GAP;
        field
    } else {
        ui.allocate_exact_size(vec2(width, 38.), Sense::hover()).0
    };
    search(ui, field, id, &mut filters.query);
    filters.tabs(ui);
    let channels = filters.results();
    let summary = if channels.len() == CHANNELS.len() {
        format!("{} chaînes gratuites par Internet", channels.len())
    } else {
        format!(
            "{} sur {} chaînes gratuites",
            channels.len(),
            CHANNELS.len()
        )
    };
    clipped(ui, caption, &summary, 15., false, DIM, 1);
    ui.add_space(8.);
    if channels.is_empty() {
        ui.label(RichText::new("Aucune chaîne ne correspond à ces filtres.").color(PALE));
        let (reset, _) = ui.allocate_exact_size(vec2(190., 38.), Sense::hover());
        if button(ui, reset, "tv-reset", "Effacer les filtres", REFRESH, false) {
            *filters = Filters::default();
        }
    }
    let columns = ((width + GAP) / (240. + GAP)).floor().max(1.) as usize;
    let cell = (width + GAP) / columns as f32 - GAP;
    ui.spacing_mut().item_spacing.y = GAP;
    for chunk in channels.chunks(columns) {
        let (row, _) = ui.allocate_exact_size(vec2(width, 82.), Sense::hover());
        if !ui.is_rect_visible(row) {
            continue;
        }
        for (i, channel) in chunk.iter().enumerate() {
            let rect = area(
                row.left() + (cell + GAP) * i as f32,
                row.top(),
                cell,
                row.height(),
            );
            if card(ui, rect, channel, playing == channel.name) {
                return Some(Action::Watch(channel));
            }
        }
    }
    ui.add_space(16.);
    None
}

fn card(ui: &mut Ui, rect: Rect, channel: &Channel, active: bool) -> bool {
    let response = hit(ui, rect, ("tv-station", channel.id));
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::Button, ui.is_enabled(), active, channel.name)
    });
    let over = response.hovered() || response.has_focus();
    let (fill, edge) = if active {
        (SELECTED, ACCENT)
    } else if over {
        (HOVER, BORDER)
    } else {
        (PANEL, LINE)
    };
    let p = ui.painter();
    p.rect(rect, 11, fill, Stroke::new(1_f32, edge), StrokeKind::Inside);
    let left = rect.left() + 16.;
    let title = area(left, rect.top() + 12., rect.width() - 75., 26.);
    clipped(ui, title, channel.name, 16., true, FG, 1);
    let tint = match channel.group {
        _ if active => ACCENT,
        "Information" => Color32::from_rgb(156, 205, 255),
        "Régions" => Color32::from_rgb(136, 222, 198),
        "Découverte" => Color32::from_rgb(218, 180, 255),
        "Sport" => Color32::from_rgb(255, 202, 126),
        _ => PALE,
    };
    let text = if active { "En lecture" } else { channel.group };
    let badge = p.layout_no_wrap(text.into(), medium(12.), tint);
    let tag = area(left, rect.top() + 44., badge.size().x + 18., 23.);
    p.rect_filled(tag, 6, tint.gamma_multiply(0.12));
    p.galley(tag.center() - badge.size() * 0.5, badge, tint);
    let center = rect.right_center() - vec2(32., 0.);
    if active {
        for (x, height) in [(-6., 11.), (0., 22.), (6., 16.)] {
            p.rect_filled(
                Rect::from_center_size(center + vec2(x, 0.), vec2(3., height)),
                2,
                ACCENT,
            );
        }
    } else {
        p.circle_filled(center, 18., if over { ACCENT } else { HOVER });
        icon(
            ui,
            center + vec2(1., 0.),
            PLAY,
            15.,
            if over { ON_ACCENT } else { FG },
        );
    }
    response.on_hover_text(channel.name).clicked() && !active
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn channel_search_handles_french_names_and_respects_the_selected_group() {
        assert_eq!(search_key("viàMatélé"), "viamatele");
        assert_eq!(search_key("Alpe d’Huez TV"), search_key(" ALPE D'HUEZ-TV "));
        let channel = &CHANNELS[0];
        let mut filters = Filters {
            group: Some(channel.group),
            query: channel.name.to_uppercase(),
        };
        assert_eq!(filters.results()[0].id, channel.id);
        filters.group = CHANNELS
            .iter()
            .find(|c| c.group != channel.group)
            .map(|c| c.group);
        assert!(filters.results().iter().all(|c| c.group != channel.group));
    }

    // Exercise layout with egui primitives only, without an application, a
    // window, a player, network access or synthetic input events.
    fn labels(width: f32, plex: bool, restricted: bool, playing: &str) -> Vec<String> {
        let ctx = Context::default();
        install(&ctx);
        let input = RawInput {
            screen_rect: Some(area(0., 0., width, 240. + 100. * CHANNELS.len() as f32)),
            ..Default::default()
        };
        let output = ctx.run(input, |ctx| {
            CentralPanel::default().show(ctx, |ui| {
                let id = ui.id();
                let action = catalogue(ui, id, &mut Filters::default(), plex, restricted, playing);
                assert!(action.is_none());
                assert!(ui.min_rect().right() <= width);
            });
        });
        output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn catalogue_is_visible_without_a_server_and_tuner_remains_available_to_restricted_profiles() {
        for width in [430., 760., 1240., 1920.] {
            let names = labels(width, false, false, CHANNELS[0].name);
            assert!(
                CHANNELS
                    .iter()
                    .all(|ch| names.iter().any(|name| name == ch.name))
            );
            assert!(names.iter().any(|name| name == "En lecture"));
            assert!(names.iter().all(|name| name != "Tuner Plex"));
        }
        let restricted = labels(760., true, true, "");
        assert!(restricted.iter().any(|name| name == RESTRICTED));
        assert!(restricted.iter().any(|name| name == "Tuner Plex"));
        assert!(
            restricted
                .iter()
                .all(|name| !CHANNELS.iter().any(|ch| ch.name == name))
        );
    }
}
