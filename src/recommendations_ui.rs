use super::*;
use crate::{library, recommendations};

const CACHE_TIME: Duration = Duration::from_secs(30 * 60);
const RETRY_TIME: Duration = Duration::from_secs(5 * 60);
const MARGIN: f32 = 30.;
const GAP: f32 = 16.;

impl Luma {
    pub(super) fn load_recommendations(&mut self, force: bool) {
        self.loading = false;
        if self.info["profileRestricted"] == true || self.extra.local {
            self.error = "Recommandations indisponibles pour ce profil.".into();
            return;
        }
        if self.view.mode == "recommendation" {
            let item = self.recommendations.as_ref().and_then(|(_, catalog)| {
                rows(&catalog[self.view.term.as_str()])
                    .iter()
                    .find(|m| m["id"] == self.view.id)
            });
            if let Some(item) = item {
                self.data = Arc::new(item.clone());
                self.check_membership();
            } else {
                self.error = "Ce titre a quitté la sélection. Revenez aux recommandations.".into();
            }
            return;
        }
        if let Some((_, catalog)) = &self.recommendations {
            self.data = Arc::new(recommendations::page(catalog, &self.view.term));
        }
        if force || self.data.is_null() || self.refresh_delay(Instant::now()).is_zero() {
            self.request_recommendations();
        }
    }

    fn refresh_delay(&self, now: Instant) -> Duration {
        if let Some(retry) = self.recommendations_retry {
            return retry.saturating_duration_since(now);
        }
        self.recommendations
            .as_ref()
            .map_or(Duration::ZERO, |(at, _)| {
                CACHE_TIME.saturating_sub(now.saturating_duration_since(*at))
            })
    }

    // One wake-up at the deadline, even when the page receives no input.
    pub(super) fn schedule_recommendations(&mut self, ctx: &Context) {
        if self.recommendations_pending
            || self.extra.local
            || self.info["profileRestricted"] == true
            || self.server.is_none()
        {
            return;
        }
        let delay = self.refresh_delay(Instant::now());
        if delay.is_zero() {
            self.request_recommendations();
        } else {
            ctx.request_repaint_after(delay);
        }
    }

    fn request_recommendations(&mut self) {
        let serial = self.serial;
        self.loading = self.data.is_null();
        self.recommendations_pending = true;
        self.api
            .recommendations(move || Update::Recommendations(serial, recommendations::fetch()));
    }

    pub(super) fn finish_recommendations(&mut self, result: Result<Value, String>) {
        self.loading = false;
        self.recommendations_pending = false;
        let now = Instant::now();
        match result {
            Ok(mut data) => {
                self.error.clear();
                let partial = recommendations::PLATFORMS
                    .iter()
                    .any(|(key, ..)| rows(&data[*key]).len() < 10);
                self.recommendations_retry = partial.then_some(now + RETRY_TIME);
                if let Some((_, previous)) = &self.recommendations {
                    recommendations::retain_rankings(&mut data, previous);
                }
                self.data = Arc::new(recommendations::page(&data, &self.view.term));
                self.recommendations = Some((now, data));
            }
            Err(e) => {
                self.recommendations_retry = Some(now + RETRY_TIME);
                if self.data.is_null() {
                    self.error = e;
                }
            }
        }
    }

    pub(super) fn open_recommendation(&mut self, item: &Value) {
        let mut view = View::new("recommendation", value(item, "title")).with_id(value(item, "id"));
        // Keep the correct rank of a title shared by several services.
        view.term = value(item, "group").to_owned();
        self.open(view, true);
    }

    pub(super) fn check_recommendation(&mut self, plex: &Value) {
        let serial = self.serial;
        let guid = value(plex, "id").to_owned();
        Arc::make_mut(&mut self.data)["plexId"] = guid.clone().into();
        if let Some(server) = self.server.clone() {
            let guid = guid.clone();
            Arc::make_mut(&mut self.data)["availability"] = "checking".into();
            self.api.recommendations(move || {
                Update::RecommendationServer(serial, library::resolve_watchlist(&server, &guid))
            });
        }
        if let Some(listed) = plex["inWatchlist"].as_bool() {
            self.membership = Membership::Known { guid, listed };
        } else if let Some(list) = self.watchlist.clone() {
            self.api.watchlist(move || {
                Update::Membership(
                    serial,
                    list.contains(&guid).map(|listed| Some((guid, listed))),
                )
            });
        }
    }

    pub(super) fn open_recommendation_copy(&mut self, item: &Value) -> Result<(), String> {
        if item["availability"] != "available" {
            return Err("Aucune copie confirmée sur le serveur.".into());
        }
        let id = library::checked(value(item, "serverId"))?;
        let mode = if item["kind"] == "show" {
            "children"
        } else {
            "detail"
        };
        self.open(View::new(mode, value(item, "title")).with_id(id), true);
        Ok(())
    }

    pub(super) fn recommendations_ui(&mut self, ui: &mut Ui, data: &Value) {
        let width = ui.available_width();
        let (header, _) = ui.allocate_exact_size(vec2(width, 60.), Sense::hover());
        label(
            ui,
            header.left_center() + vec2(MARGIN, 0.),
            "Recommandations",
            31.,
            true,
            FG,
        );
        let note = if self.recommendations_pending {
            "Actualisation en cours…"
        } else if self.recommendations_retry.is_some() {
            "Nouvel essai automatique"
        } else {
            "Actualisation toutes les 30 min"
        };
        for (dy, text) in [
            (
                -10.,
                format!("JustWatch France   ·   {}", value(data, "updated")),
            ),
            (10., note.to_owned()),
        ] {
            ui.painter().text(
                header.right_center() + vec2(-MARGIN, dy),
                Align2::RIGHT_CENTER,
                text,
                font(13., false),
                DIM,
            );
        }
        let current = self.view.term.clone();
        let section = current.as_str();
        let ranking = !matches!(section, "" | "popular");
        let mut next = None;
        let (tabs, _) = ui.allocate_exact_size(vec2(width, 40.), Sense::hover());
        for (key, name, x, w) in [
            ("", "Dernières sorties", 0., 154.),
            ("popular", "Populaires", 162., 120.),
            ("rankings", "Top 10 par plateforme", 290., 194.),
        ] {
            if button(
                ui,
                area(tabs.left() + MARGIN + x, tabs.top(), w, 40.),
                name,
                name,
                "",
                section == key || (ranking && key == "rankings"),
            ) {
                next = Some(key);
            }
        }
        if let Some(key) = next
            && key != section
            && !(ranking && key == "rankings")
        {
            self.view.term = key.into();
            self.reload(false);
            return;
        }

        let items = rows(&data["items"]);
        if ranking {
            let cols = if width >= 1410. { 10 } else { 5 };
            let mut remaining = items;
            for (key, name) in recommendations::rankings(section) {
                let len = remaining.iter().take_while(|m| m["group"] == key).count();
                let (entries, rest) = remaining.split_at(len);
                remaining = rest;
                ui.push_id(key, |ui| {
                    platform_heading(ui, key, name, &data["stale"][key], len);
                    if entries.is_empty() {
                        self.missing_shelf(ui);
                    } else {
                        for chunk in entries.chunks(cols) {
                            self.recommendation_row(ui, chunk, cols);
                        }
                    }
                    ui.add_space(12.);
                });
            }
        } else {
            let popular = section == "popular";
            let split = items.partition_point(|m| m["kind"] == "movie");
            self.recommendation_shelf(
                ui,
                if popular {
                    "Films populaires"
                } else {
                    "Films récemment sortis"
                },
                &items[..split],
            );
            self.recommendation_shelf(
                ui,
                if popular {
                    "Séries populaires"
                } else {
                    "Nouvelles séries"
                },
                &items[split..],
            );
        }
        ui.add_space(12.);
    }

    fn missing_shelf(&mut self, ui: &mut Ui) {
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 62.), Sense::hover());
        label(
            ui,
            r.left_center() + vec2(MARGIN, 0.),
            "Sélection indisponible pour le moment.",
            15.,
            false,
            DIM,
        );
        if button(
            ui,
            area(r.right() - 182., r.top() + 10., 152., 40.),
            "retry",
            "Réessayer",
            REFRESH,
            false,
        ) {
            self.refresh();
        }
    }

    fn recommendation_shelf(&mut self, ui: &mut Ui, heading: &str, items: &[Value]) {
        let width = ui.available_width();
        let cols = ((width - 2. * MARGIN + GAP) / 162.).floor().clamp(4., 12.) as usize;
        let (r, _) = ui.allocate_exact_size(vec2(width, 52.), Sense::hover());
        label(
            ui,
            r.left_center() + vec2(MARGIN, 0.),
            heading,
            22.,
            true,
            FG,
        );
        if items.is_empty() {
            ui.push_id(heading, |ui| self.missing_shelf(ui));
            return;
        }
        let id = ui.make_persistent_id(("shelf", heading));
        let pages = items.len().div_ceil(cols);
        let mut index = ui
            .data(|d| d.get_temp::<usize>(id).unwrap_or_default())
            .min(pages - 1);
        if pages > 1 {
            for (prev, x, hint, symbol) in [
                (true, r.right() - 110., "Titres précédents", BACK),
                (false, r.right() - 66., "Titres suivants", NEXT),
            ] {
                if tool_with_id(
                    ui,
                    area(x, r.center().y - 18., 36., 36.),
                    hint,
                    symbol,
                    (id, prev),
                ) {
                    index = (index + if prev { pages - 1 } else { 1 }) % pages;
                    ui.data_mut(|d| d.insert_temp(id, index));
                }
            }
            ui.painter().text(
                r.right_center() - vec2(128., 0.),
                Align2::RIGHT_CENTER,
                format!("{} / {pages}", index + 1),
                font(14., false),
                DIM,
            );
        }
        self.recommendation_row(
            ui,
            &items[index * cols..((index + 1) * cols).min(items.len())],
            cols,
        );
    }

    fn recommendation_row(&mut self, ui: &mut Ui, items: &[Value], cols: usize) {
        let width = ui.available_width();
        let cw = (width - 2. * MARGIN + GAP) / cols as f32 - GAP;
        let ch = cw * 1.47;
        let (row, _) = ui.allocate_exact_size(vec2(width, ch + 56.), Sense::hover());
        if !ui.is_rect_visible(row) {
            return;
        }
        for (i, m) in items.iter().enumerate() {
            let r = area(
                row.left() + MARGIN + i as f32 * (cw + GAP),
                row.top(),
                cw,
                ch,
            );
            let name = value(m, "title");
            let click = hit(
                ui,
                r.with_max_y(r.bottom() + 50.),
                ("recommendation", value(m, "group"), value(m, "id")),
            );
            click.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
            self.recommendation_poster(ui, r, m);
            if let Some(rank) = m["rank"].as_u64() {
                let badge = area(r.left() + 8., r.top() + 8., 42., 38.);
                ui.painter()
                    .rect_filled(badge, 5, if rank == 1 { ACCENT } else { BG });
                ui.painter().text(
                    badge.center(),
                    Align2::CENTER_CENTER,
                    rank.to_string(),
                    font(24., true),
                    if rank == 1 { ON_ACCENT } else { FG },
                );
            }
            let over = click.hovered() || click.has_focus();
            if over {
                ui.painter()
                    .rect_stroke(r, 5, Stroke::new(2_f32, ACCENT), StrokeKind::Inside);
            }
            clipped(
                ui,
                area(r.left(), r.bottom() + 5., cw, 23.),
                name,
                15.,
                true,
                if over { ACCENT } else { FG },
                1,
            );
            let subtitle = if value(m, "group").starts_with("new") {
                release_date(m)
            } else {
                media_label(m)
            };
            clipped(
                ui,
                area(r.left(), r.bottom() + 28., cw, 20.),
                &subtitle,
                13.,
                false,
                DIM,
                1,
            );
            if click.on_hover_text(name).clicked() {
                self.open_recommendation(m);
            }
        }
    }

    fn recommendation_poster(&mut self, ui: &Ui, r: Rect, item: &Value) {
        if let Some(tex) = self
            .art
            .get(self.server.as_ref(), value(item, "thumb"), false)
        {
            paint_texture(ui, r, &tex, 5);
        } else {
            ui.painter().rect_filled(r, 5, PANEL);
            icon(
                ui,
                r.center(),
                if item["kind"] == "movie" { VIDEO } else { SHOW },
                32.,
                DIM,
            );
        }
    }

    pub(super) fn recommendation_detail(&mut self, ui: &mut Ui, m: &Value) {
        let width = ui.available_width();
        let (header, _) = ui.allocate_exact_size(vec2(width, 56.), Sense::hover());
        if button(
            ui,
            area(header.left() + MARGIN, header.top() + 8., 205., 40.),
            "back-to-recommendations",
            "Recommandations",
            BACK,
            false,
        ) {
            self.back();
            return;
        }
        let pw = (width * 0.245).clamp(144., 294.);
        let (r, _) = ui.allocate_exact_size(vec2(width, (pw * 1.5).max(340.)), Sense::hover());
        let poster = area(r.left() + MARGIN, r.top() + 10., pw, pw * 1.5);
        self.recommendation_poster(ui, poster, m);
        let x = poster.right() + 26.;
        let tw = (r.right() - x - MARGIN).min(840.);
        let y = poster.top();
        let source = if let Some(name) = recommendations::platform(value(m, "group")) {
            format!(
                "{name}   ·   N° {} du Top 10   ·   JustWatch France",
                num(m, "rank")
            )
        } else {
            "JustWatch France".into()
        };
        label(ui, pos2(x, y + 12.), &source, 14., true, ACCENT);
        let size = (width * 0.038).clamp(27., 43.);
        clipped(
            ui,
            area(x, y + 27., tw, size * 2.7),
            value(m, "title"),
            size,
            true,
            FG,
            2,
        );
        let meta_y = y + 34. + size * 2.7;
        let mut meta = media_label(m);
        if !value(m, "date").is_empty() {
            meta.push_str(&format!("    ·    Sortie originale le {}", release_date(m)));
        }
        clipped(ui, area(x, meta_y, tw, 24.), &meta, 15., false, PALE, 1);
        let action_y = meta_y + 46.;
        let matched = matches!(self.membership, Membership::Known { .. });
        if matched {
            self.watchlist_button(ui, area(x, action_y, 233., 44.));
        } else if button(
            ui,
            area(x, action_y, 233., 44.),
            "search-plex",
            "Rechercher sur Plex",
            SEARCH,
            true,
        ) {
            self.search_server = false;
            self.search = value(m, "title").into();
            self.submit_search();
            return;
        }
        let available = m["availability"] == "available";
        if button(
            ui,
            area(x + 245., action_y, (tw - 245.).min(230.), 44.),
            "search-server",
            if tw < 455. {
                "Mon serveur"
            } else if available {
                "Voir sur mon serveur"
            } else {
                "Chercher sur le serveur"
            },
            SERVER,
            false,
        ) {
            if available {
                if let Err(e) = self.open_recommendation_copy(m) {
                    self.error = e;
                }
            } else {
                self.search_server = true;
                self.search = value(m, "title").into();
                self.submit_search();
            }
            return;
        }
        let status = match (&self.membership, value(m, "availability")) {
            (Membership::Checking, _) => "Vérification de la fiche Plex…",
            (_, "available") => "Disponible sur votre serveur.",
            (Membership::Known { listed: true, .. }, "missing") => {
                "Introuvable sur ce serveur. Ce titre figure dans votre Watchlist."
            }
            (Membership::Known { .. }, "missing") => {
                "Introuvable sur ce serveur. Gardez cette idée dans votre Watchlist Plex."
            }
            (_, "missing") => "Introuvable sur ce serveur. La Watchlist est indisponible.",
            (_, "checking") => "Vérification sur votre serveur…",
            (_, "unknown") => "Disponibilité sur le serveur inconnue.",
            (Membership::Failed(_), _) => {
                "Vérification Plex indisponible. Réessayez avec Actualiser ou recherchez le titre."
            }
            _ => {
                "Recherchez le titre sur Plex pour choisir la bonne fiche et l’ajouter à votre Watchlist."
            }
        };
        clipped(
            ui,
            area(x, action_y + 58., tw, 55.),
            status,
            15.,
            false,
            if available { ACCENT } else { DIM },
            2,
        );
        let summary = value(m, "summary");
        if m["plexId"].is_string() {
            let (line, _) = ui.allocate_exact_size(vec2(width, 48.), Sense::hover());
            if button(
                ui,
                area(line.left() + MARGIN, line.top() + 4., 232., 40.),
                "credits",
                "Distribution et détails",
                PERSON,
                false,
            ) {
                let mut seed = m.clone();
                seed["id"] = m["plexId"].clone();
                if let Membership::Known { listed, .. } = self.membership {
                    seed["inWatchlist"] = listed.into();
                }
                self.open_plex_title(&seed);
                return;
            }
        }
        if !summary.is_empty() {
            Frame::NONE.inner_margin(Margin::same(30)).show(ui, |ui| {
                ui.set_max_width((width - 65.).min(940.));
                ui.label(RichText::new(summary).font(font(17., false)).color(PALE));
            });
        }
    }
}

fn platform_heading(ui: &mut Ui, key: &str, name: &str, stale: &Value, count: usize) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.), Sense::hover());
    if !ui.is_rect_visible(row) {
        return;
    }
    let tint = match key {
        "netflix" => Color32::from_rgb(240, 62, 73),
        "disney" => Color32::from_rgb(67, 216, 218),
        "prime" => Color32::from_rgb(72, 174, 255),
        "hbo" => Color32::from_rgb(181, 148, 255),
        "apple" => PALE,
        "canal" => Color32::from_rgb(245, 207, 120),
        "paramount" => Color32::from_rgb(119, 148, 255),
        "crunchyroll" => Color32::from_rgb(255, 154, 80),
        _ => ACCENT,
    };
    let x = row.left() + MARGIN;
    let y = row.center().y + 4.;
    ui.painter().hline(
        x..=row.right() - MARGIN,
        row.top() + 3.,
        Stroke::new(1_f32, LINE),
    );
    let tag = area(x, y - 15., 70., 30.);
    ui.painter().rect_filled(tag, 5, tint);
    ui.painter().text(
        tag.center(),
        Align2::CENTER_CENTER,
        "TOP 10",
        font(14., true),
        ON_ACCENT,
    );
    label(ui, pos2(x + 84., y), name, 24., true, FG);
    let status = if let Some(date) = stale.as_str() {
        format!("Dernier classement du {date}")
    } else if count < 10 {
        format!("{count} / 10 disponibles")
    } else {
        "Films et séries".into()
    };
    ui.painter().text(
        pos2(row.right() - MARGIN, y),
        Align2::RIGHT_CENTER,
        status,
        font(14., false),
        DIM,
    );
}

fn release_date(m: &Value) -> String {
    chrono::NaiveDate::parse_from_str(value(m, "date"), "%Y-%m-%d")
        .map(|date| date.format("%d/%m/%Y").to_string())
        .unwrap_or_default()
}

fn media_label(m: &Value) -> String {
    let kind = if m["kind"] == "movie" {
        "Film"
    } else {
        "Série"
    };
    match m["year"].as_u64() {
        Some(year) => format!("{kind}  ·  {year}"),
        None => kind.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn refresh_retains_visible_data_and_retries_until_complete() {
        let ctx = Context::default();
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/qa")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir).unwrap();
        app.view = View::new("recommendations", "Recommandations");
        app.view.term = "rankings".into();
        let mut full = json!({"updated":"08:00"});
        for (key, ..) in recommendations::PLATFORMS {
            full[key] = Value::Array(
                (1..=10)
                    .map(|rank| json!({"group":key,"rank":rank,"title":"Avant"}))
                    .collect(),
            );
        }
        app.finish_recommendations(Ok(full.clone()));
        let start = app.recommendations.as_ref().unwrap().0;
        assert_eq!(app.refresh_delay(start), Duration::from_secs(1800));
        assert_eq!(app.refresh_delay(start + CACHE_TIME), Duration::ZERO);
        let visible = app.data.clone();
        app.recommendations_pending = true;
        app.finish_recommendations(Err("coupure".into()));
        assert!(Arc::ptr_eq(&visible, &app.data));
        assert!(!app.loading && !app.recommendations_pending);
        let retry = app.recommendations_retry.unwrap();
        assert!(app.refresh_delay(retry - Duration::from_secs(1)) > Duration::ZERO);
        assert_eq!(app.refresh_delay(retry), Duration::ZERO);
        full["updated"] = "08:35".into();
        full["disney"][0]["title"] = "Après".into();
        let mut partial = full.clone();
        partial["netflix"] = json!([]);
        app.finish_recommendations(Ok(partial.clone()));
        app.finish_recommendations(Ok(partial));
        assert_eq!(app.data["total"], 80);
        assert_eq!(app.data["stale"]["netflix"], "08:00");
        assert_eq!(app.data["items"][10]["title"], "Après");
        app.finish_recommendations(Ok(full));
        assert!(app.recommendations_retry.is_none());
        assert!(app.data["stale"].is_null());
        assert_eq!(app.view.term, "rankings");
    }
}
