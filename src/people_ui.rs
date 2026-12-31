//! Title credits, series metadata and the filmography of one selected person.
use super::*;
use crate::{credits, library, watchlist};
use serde_json::json;
use std::collections::HashMap;

const EDGE: f32 = 30.;
const GAP: f32 = 14.;

fn caption(person: &Value) -> &str {
    let role = value(person, "role");
    if role.is_empty() {
        credits::job_label(value(person, "job"))
    } else {
        role
    }
}

fn progress_note(data: &Value) -> &'static str {
    let remote = &data["global"];
    if data["serverPending"] == true || data["plexPending"] == true {
        "Recherche des films et des séries…"
    } else if data["local"]["failed"] == true && !remote["items"].is_array() {
        "Filmographie indisponible. Plex n’a pas pu identifier les titres de cette personne."
    } else if data["local"]["failed"] == true {
        "La disponibilité de ces titres sur votre serveur reste à vérifier."
    } else if remote["failed"] == true {
        "Catalogue Plex indisponible. Seuls les titres du serveur sont affichés."
    } else if data["local"]["partial"] == true || remote["partial"] == true {
        "Filmographie partielle. Plex n’a pas fourni tous les crédits."
    } else if !remote["items"].is_array() {
        "Filmographie limitée aux titres de votre serveur."
    } else {
        ""
    }
}

fn lookup_key(item: &Value) -> &str {
    let id = value(item, "id");
    if watchlist::kind(id).is_some() {
        id
    } else {
        value(item, "watchlistGuid")
    }
}

// A public credit can only be joined to a playable copy by its exact Plex GUID.
// Rebuild once per response, never per frame. A late server reply wins either way.
fn combine(data: &mut Value) {
    let mut titles = Vec::new();
    let mut seen = HashMap::<String, usize>::new();
    for group in ["local", "global"] {
        for item in rows(&data[group]["items"]) {
            let guid = lookup_key(item);
            let key = if guid.is_empty() {
                value(item, "id")
            } else {
                guid
            }
            .to_ascii_lowercase();
            if let Some(&index) = seen.get(&key) {
                let local: &mut Value = &mut titles[index];
                let mut labels = Vec::new();
                for label in [value(local, "credit"), value(item, "credit")]
                    .into_iter()
                    .flat_map(|s| s.split(" · "))
                    .filter(|s| !s.is_empty())
                {
                    if !labels.contains(&label) {
                        labels.push(label);
                    }
                }
                local["credit"] = labels.join(" · ").into();
                continue;
            }
            seen.insert(key, titles.len());
            titles.push(item.clone());
        }
    }
    titles.sort_by_key(|m| std::cmp::Reverse(num(m, "year")));
    data["total"] = titles.len().into();
    data["items"] = Value::Array(titles);
}

impl Luma {
    // The season list is already usable. A failed series lookup must never
    // prevent opening a season or acting on a known Watchlist identifier.
    pub(super) fn load_series(&mut self) -> bool {
        if self.view.mode != "children"
            || !(self.data["watchlistGuid"].is_string()
                || rows(&self.data["items"])
                    .iter()
                    .any(|m| m["kind"] == "season")
                || self
                    .view
                    .subject
                    .as_ref()
                    .is_some_and(|s| s["kind"] == "show"))
        {
            return false;
        }
        let Some(server) = self.server.clone() else {
            return false;
        };
        let id = self.view.id.clone();
        let serial = self.serial;
        Arc::make_mut(&mut self.data)["seriesPending"] = true.into();
        self.api
            .recommendations(move || Update::SeriesInfo(serial, library::details(&server, &id)));
        if self.data["watchlistGuid"].is_string() {
            self.check_membership();
        } else if self.watchlist.is_some() {
            self.membership = Membership::Checking;
        }
        true
    }

    pub(super) fn finish_series(&mut self, result: Result<Value, String>) {
        let data = Arc::make_mut(&mut self.data);
        data["seriesPending"] = false.into();
        let known = data["watchlistGuid"].is_string();
        if let Ok(show) = result
            && show["kind"] == "show"
        {
            if !known {
                data["watchlistGuid"] = show["watchlistGuid"].clone();
            }
            data["series"] = show;
        }
        if !known && self.watchlist.is_some() {
            if self.data["watchlistGuid"].is_string() {
                self.check_membership();
            } else {
                self.membership = if self.data["series"].is_object() {
                    Membership::Unmatched
                } else {
                    Membership::Failed("Fiche de série indisponible.".into())
                };
            }
        }
    }

    pub(super) fn open_plex_title(&mut self, item: &Value) {
        let guid = value(item, "id");
        if watchlist::kind(guid).is_none() {
            return;
        }
        let mut view = View::new("plex-title", value(item, "title")).with_id(guid);
        view.subject = Some(Arc::new(item.clone()));
        self.open(view, true);
    }

    pub(super) fn load_plex_title(&mut self) {
        self.loading = false;
        if let Some(item) = self.view.subject.clone() {
            self.data = Arc::new(json!({"items":[item.as_ref()],"total":1}));
            self.show_discover_item(&item);
        }
    }

    pub(super) fn open_person(&mut self, person: &Value) {
        let name = value(person, "name");
        let id = credits::person_key(person).unwrap_or_else(|| {
            if value(person, "id").is_empty() {
                name
            } else {
                value(person, "id")
            }
        });
        let mut view = View::new("person", name).with_id(id);
        view.subject = Some(Arc::new(person.clone()));
        // The inline Discover detail normally returns to its search results.
        // Preserve that extra level when following a credit to another page.
        if self.view.mode == "discover"
            && let Some(id) = &self.discover_detail
            && let Some(item) = rows(&self.data["items"]).iter().find(|m| m["id"] == *id)
        {
            let mut title = View::new("plex-title", value(item, "title")).with_id(id);
            title.subject = Some(Arc::new(item.clone()));
            self.open(view, true);
            self.push_history(title);
            return;
        }
        self.open(view, true);
    }

    pub(super) fn load_filmography(&mut self, source: Source) {
        self.loading = false;
        let Some(person) = self.view.subject.clone() else {
            return;
        };
        let serial = self.serial;
        let mut data = json!({"items":[],"total":0,"serverPending":true,"plexPending":false});
        if self.info["profileRestricted"] != true
            && let Some(list) = self.watchlist.clone()
            && let Source::Remote(server) = &source
            && (credits::person_key(&person).is_some() || !value(&person, "id").is_empty())
        {
            let server = server.clone();
            data["plexPending"] = true.into();
            self.api.watchlist(move || {
                let key = credits::person_key(&person)
                    .map(str::to_owned)
                    .or_else(|| library::person_key(&server, &person));
                let response = match key {
                    Some(key) => list.filmography(&key),
                    None => Ok(Value::Null),
                };
                Update::Filmography(serial, true, response)
            });
        }
        self.data = Arc::new(data);
        self.api.fetch(source, self.view.clone(), serial);
    }

    pub(super) fn finish_filmography(&mut self, global: bool, result: Result<Value, String>) {
        let data = Arc::make_mut(&mut self.data);
        let (source, pending) = if global {
            ("global", "plexPending")
        } else {
            ("local", "serverPending")
        };
        data[pending] = false.into();
        data[source] = result.unwrap_or_else(|_| json!({"failed":true}));
        combine(data);
    }

    fn portrait(&mut self, ui: &Ui, r: Rect, name: &str, path: &str) {
        if !ui.is_rect_visible(r) {
            return;
        }
        if let Some(tex) = self.art.get(self.server.as_ref(), path, false) {
            paint_texture(ui, r, &tex, 8);
        } else {
            let initials = name
                .split_whitespace()
                .take(2)
                .filter_map(|s| s.chars().next())
                .flat_map(char::to_uppercase)
                .collect::<String>();
            ui.painter().rect_filled(r, 8, SELECTED);
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                initials,
                font(r.width() * 0.32, true),
                ACCENT,
            );
        }
    }

    fn credit_group(&mut self, ui: &mut Ui, title: &str, people: &[&Value], cast: bool) {
        if people.is_empty() {
            return;
        }
        let w = ui.available_width();
        let columns = ((w + GAP) / if cast { 146. } else { 258. })
            .floor()
            .clamp(1., if cast { 10. } else { 6. }) as usize;
        let cw = (w + GAP) / columns as f32 - GAP;
        let key = ui.make_persistent_id(("credits", &self.view.id, &self.discover_detail, cast));
        let mut expanded = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
        let (head, _) = ui.allocate_exact_size(vec2(w, 52.), Sense::hover());
        label(ui, head.left_center(), title, 22., true, FG);
        if people.len() > columns {
            let text = if expanded {
                "Réduire".to_owned()
            } else {
                format!("Tout voir ({})", people.len())
            };
            if button(
                ui,
                area(head.right() - 146., head.top() + 8., 146., 36.),
                if cast { "expand-cast" } else { "expand-crew" },
                &text,
                "",
                false,
            ) {
                expanded = !expanded;
                ui.data_mut(|d| d.insert_temp(key, expanded));
            }
        }
        let h = if cast { (cw * 1.12).min(202.) } else { 77. };
        let height = if cast { h + 72. } else { h + 8. };
        for (row_no, chunk) in people
            .chunks(columns)
            .take(if expanded { usize::MAX } else { 1 })
            .enumerate()
        {
            let (row, _) = ui.allocate_exact_size(vec2(w, height), Sense::hover());
            if !ui.is_rect_visible(row) {
                continue;
            }
            for (col, p) in chunk.iter().enumerate() {
                let x = row.left() + col as f32 * (cw + GAP);
                let r = area(x, row.top(), cw, height - 6.);
                let name = value(p, "name");
                let role = caption(p);
                let response = hit(ui, r, (key, row_no, col))
                    .on_hover_text(format!("{name} · {role}\nVoir la filmographie"));
                response.widget_info(|| {
                    WidgetInfo::labeled(
                        WidgetType::Button,
                        true,
                        format!("{name}, {role}, filmographie"),
                    )
                });
                let active = response.hovered() || response.has_focus();
                let photo = area(x, row.top(), if cast { cw } else { 59. }, h);
                self.portrait(ui, photo, name, value(p, "thumb"));
                if active {
                    ui.painter().rect_stroke(
                        photo,
                        8,
                        Stroke::new(2_f32, ACCENT),
                        StrokeKind::Inside,
                    );
                }
                let (tx, ty, tw) = if cast {
                    (x, photo.bottom() + 7., cw)
                } else {
                    (x + 71., row.top() + 9., cw - 72.)
                };
                clipped(
                    ui,
                    area(tx, ty, tw, 37.),
                    name,
                    15.,
                    true,
                    if active { ACCENT } else { FG },
                    2,
                );
                clipped(ui, area(tx, ty + 37., tw, 20.), role, 14., false, DIM, 1);
                if response.clicked() {
                    self.open_person(p);
                    return;
                }
            }
        }
        ui.add_space(12.);
    }

    pub(super) fn credits_ui(&mut self, ui: &mut Ui, m: &Value) {
        if !matches!(value(m, "kind"), "movie" | "show" | "episode") {
            return;
        }
        Frame::NONE
            .inner_margin(Margin::symmetric(30, 8))
            .show(ui, |ui| {
                let people = rows(&m["people"]);
                let (cast, crew): (Vec<_>, Vec<_>) =
                    people.iter().partition(|p| p["job"] == "Role");
                self.credit_group(ui, "Distribution", &cast, true);
                self.credit_group(ui, "Équipe", &crew, false);
                if people.is_empty() {
                    ui.label(
                        RichText::new("Plex ne fournit pas de générique pour ce titre.").color(DIM),
                    );
                }
                let facts = rows(&m["facts"]);
                if !facts.is_empty() {
                    ui.add_space(10.);
                    ui.label(RichText::new("Détails").font(font(22., true)));
                    ui.add_space(10.);
                    let columns = (ui.available_width() / 275.).floor().clamp(1., 4.) as usize;
                    for line in facts.chunks(columns) {
                        ui.columns(columns, |cols| {
                            for (col, fact) in cols.iter_mut().zip(line) {
                                col.label(
                                    RichText::new(fact[0].as_str().unwrap_or_default())
                                        .color(DIM)
                                        .size(14.),
                                );
                                col.label(
                                    RichText::new(fact[1].as_str().unwrap_or_default())
                                        .color(FG)
                                        .size(16.),
                                );
                            }
                        });
                        ui.add_space(14.);
                    }
                }
                ui.add_space(24.);
            });
    }

    pub(super) fn series_ui(&mut self, ui: &mut Ui, data: &Arc<Value>) {
        let series = &data["series"];
        let w = ui.available_width();
        let (banner, _) = ui.allocate_exact_size(vec2(w, 198.), Sense::hover());
        let x = banner.left() + EDGE;
        let y = banner.top();
        let mut jump = false;
        if ui.is_rect_visible(banner) {
            if let Some(tex) = self
                .art
                .get(self.server.as_ref(), value(series, "art"), true)
            {
                paint_texture(ui, banner, &tex, 0);
                fade(ui, banner);
            }
            let mut tags = vec!["SÉRIE".to_owned()];
            if num(series, "year") > 0 {
                tags.push(num(series, "year").to_string());
            }
            if !value(series, "genres").is_empty() {
                tags.push(value(series, "genres").to_owned());
            }
            clipped(
                ui,
                area(x, y + 13., w - EDGE * 2., 22.),
                &tags.join("   ·   "),
                14.,
                true,
                ACCENT,
                1,
            );
            clipped(
                ui,
                area(x, y + 36., w - EDGE * 2., 48.),
                value(series, "title"),
                33.,
                true,
                FG,
                1,
            );
            clipped(
                ui,
                area(x, y + 84., (w - EDGE * 2.).min(760.), 48.),
                value(series, "summary"),
                16.,
                false,
                PALE,
                2,
            );
            jump = button(
                ui,
                area(x, y + 143., 222., 40.),
                "cast",
                "Distribution et détails",
                PERSON,
                true,
            );
            self.watchlist_button(ui, area(x + 234., y + 143., 232., 40.));
        }
        let (r, _) = ui.allocate_exact_size(vec2(w, 55.), Sense::hover());
        label(
            ui,
            r.left_center() + vec2(EDGE, 0.),
            "Saisons",
            22.,
            true,
            FG,
        );
        let items = rows(&data["items"]);
        if items.is_empty() {
            ui.indent("no-seasons", |ui| {
                ui.label("Aucune saison disponible sur ce serveur.")
            });
        } else {
            self.cards(ui, items, None);
        }
        if self.view.start > 0 || data["next"].is_number() {
            self.pagination(ui, data);
        }
        if jump {
            ui.scroll_to_cursor(Some(Align::Min));
        }
        self.credits_ui(ui, series);
        if !value(series, "summary").is_empty() {
            Frame::NONE.inner_margin(Margin::same(30)).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(860.));
                ui.label(RichText::new("Synopsis").font(font(22., true)));
                ui.label(
                    RichText::new(value(series, "summary"))
                        .size(17.)
                        .color(PALE),
                );
            });
        }
    }

    pub(super) fn filmography_ui(&mut self, ui: &mut Ui, data: &Value) {
        let Some(person) = self.view.subject.clone() else {
            return;
        };
        let bio = &data["global"];
        let name = value(&person, "name");
        let (header, _) = ui.allocate_exact_size(vec2(ui.available_width(), 195.), Sense::hover());
        let photo = area(header.left() + EDGE, header.top() + 16., 124., 166.);
        let image = [value(bio, "thumb"), value(&person, "thumb")]
            .into_iter()
            .find(|path| !path.is_empty())
            .unwrap_or_default();
        self.portrait(ui, photo, name, image);
        let x = photo.right() + 24.;
        let w = header.right() - x - EDGE;
        let y = photo.top();
        label(
            ui,
            pos2(x, y + 12.),
            credits::job_label(value(&person, "job")),
            14.,
            true,
            ACCENT,
        );
        clipped(ui, area(x, y + 25., w, 83.), name, 32., true, FG, 2);
        let mut facts = vec![];
        if !value(bio, "born").is_empty() {
            facts.push(format!("Naissance le {}", value(bio, "born")));
        }
        if !value(bio, "birthplace").is_empty() {
            facts.push(value(bio, "birthplace").to_owned());
        }
        if !value(bio, "died").is_empty() {
            facts.push(format!("Décès le {}", value(bio, "died")));
        }
        clipped(
            ui,
            area(x, y + 107., w, 56.),
            &facts.join("  ·  "),
            15.,
            false,
            PALE,
            2,
        );
        let mut filter = self.view.term.clone();
        let mut retry = false;
        Frame::NONE
            .inner_margin(Margin::symmetric(30, 8))
            .show(ui, |ui| {
                if !value(bio, "bio").is_empty() {
                    ui.collapsing("Biographie", |ui| {
                        ui.set_max_width(ui.available_width().min(820.));
                        ui.label(RichText::new(value(bio, "bio")).color(PALE).size(16.));
                    });
                    ui.add_space(12.);
                }
                let items = rows(&data["items"]);
                let films = items.iter().filter(|m| m["kind"] == "movie").count();
                let local = items
                    .iter()
                    .filter(|m| library::checked(value(m, "id")).is_ok())
                    .count();
                ui.label(RichText::new("Filmographie").font(font(24., true)));
                ui.add_space(6.);
                ui.horizontal_wrapped(|ui| {
                    for (id, text, n) in [
                        ("", "Tout", items.len()),
                        ("movie", "Films", films),
                        ("show", "Séries", items.len() - films),
                        ("local", "Mon serveur", local),
                    ] {
                        if ui
                            .selectable_label(
                                filter == id,
                                RichText::new(format!("{text}  {n}")).size(16.),
                            )
                            .clicked()
                        {
                            filter = id.to_owned();
                        }
                    }
                });
                let note = progress_note(data);
                if !note.is_empty() {
                    ui.add_space(6.);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(note).size(14.).color(DIM));
                        if (bio["failed"] == true || data["local"]["failed"] == true)
                            && data["serverPending"] != true
                            && data["plexPending"] != true
                        {
                            retry = ui.link("Réessayer").clicked();
                        }
                    });
                }
                ui.add_space(6.);
            });
        self.view.term = filter;
        if retry {
            self.refresh();
            return;
        }
        let mut count = 0;
        for m in rows(&data["items"]) {
            let id = value(m, "id");
            let local = library::checked(id).is_ok();
            if !match self.view.term.as_str() {
                "local" => local,
                "movie" | "show" => m["kind"] == self.view.term,
                _ => true,
            } {
                continue;
            }
            count += 1;
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 94.), Sense::hover());
            if !ui.is_rect_visible(line) {
                continue;
            }
            let r = line.shrink2(vec2(EDGE - 8., 0.));
            let hit = hit(ui, r, ("work", id)).on_hover_text(format!(
                "{}\n{}",
                value(m, "title"),
                value(m, "credit")
            ));
            let active = hit.hovered() || hit.has_focus();
            if active {
                ui.painter().rect_filled(r, 6, HOVER);
            }
            let cover = area(r.left() + 8., r.top() + 7., 54., 80.);
            if let Some(tex) = self.art.get(self.server.as_ref(), value(m, "thumb"), false) {
                paint_texture(ui, cover, &tex, 4);
            } else {
                ui.painter().rect_filled(cover, 4, PANEL);
                icon(
                    ui,
                    cover.center(),
                    if m["kind"] == "movie" { VIDEO } else { SHOW },
                    19.,
                    DIM,
                );
            }
            let x = cover.right() + 17.;
            let w = r.right() - x - 146.;
            let kind = if m["kind"] == "movie" {
                "Film"
            } else {
                "Série"
            };
            let meta = if num(m, "year") > 0 {
                format!("{kind}  ·  {}", num(m, "year"))
            } else {
                kind.into()
            };
            label(ui, pos2(x, r.top() + 21.), &meta, 13., true, DIM);
            clipped(
                ui,
                area(x, r.top() + 30., w, 28.),
                value(m, "title"),
                18.,
                true,
                if active { ACCENT } else { FG },
                1,
            );
            clipped(
                ui,
                area(x, r.top() + 59., w, 23.),
                value(m, "credit"),
                15.,
                false,
                PALE,
                1,
            );
            ui.painter().text(
                r.right_center() - vec2(34., 0.),
                Align2::RIGHT_CENTER,
                if local { "Mon serveur" } else { "Plex" },
                font(14., true),
                if local { ACCENT } else { DIM },
            );
            icon(ui, r.right_center() - vec2(14., 0.), NEXT, 13., DIM);
            if hit.clicked() {
                if local {
                    self.open(catalog::next_view(m), true);
                } else {
                    self.open_plex_title(m);
                }
                return;
            }
        }
        if count == 0 && data["serverPending"] != true && data["plexPending"] != true {
            ui.indent("empty-filmography", |ui| {
                ui.label("Aucun titre dans cette sélection.")
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_guid_combines_a_local_copy_and_all_its_credits() {
        let guid = "plex://movie/1234567890abcdefabcdefab";
        let mut data = json!({"global":{"items":[
            {"kind":"movie","id":guid,"year":2024,"title":"Les pins","credit":"Sophie · Scénario"},
            {"kind":"show","id":"plex://show/1234567890abcdefabcdefab","year":2025,"title":"Les pins"}
        ]}});
        combine(&mut data);
        assert_eq!(data["total"], 2);
        data["local"] = json!({"items":[
            {"kind":"movie","id":"17","watchlistGuid":guid,"year":2024,"credit":"Sophie · Réalisation"},
            {"kind":"movie","id":"42","year":2024,"title":"Les pins"}
        ]});
        combine(&mut data);
        assert_eq!(data["total"], 3);
        assert_eq!(data["items"][0]["kind"], "show");
        assert_eq!(data["items"][1]["id"], "17");
        assert_eq!(
            data["items"][1]["credit"],
            "Sophie · Réalisation · Scénario"
        );
        assert_eq!(data["items"][2]["id"], "42");
    }
}
