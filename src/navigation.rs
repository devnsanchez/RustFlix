//! Single top bar shared by the library, search, settings and offline views.
use super::*;

fn tab(ui: &mut Ui, r: Rect, key: &str, text: &str, active: bool) -> Response {
    let response = hit(ui, r, ("navigation", key));
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, text)
    });
    if active {
        selection(ui, r, true);
    }
    ui.painter().text(
        r.center(),
        Align2::CENTER_CENTER,
        text,
        font(14., active),
        if active || response.hovered() {
            FG
        } else {
            DIM
        },
    );
    response
}

impl Luma {
    fn browse_menu(&mut self, ui: &mut Ui, r: Rect) {
        let response = tab(
            ui,
            r,
            "browse",
            "Parcourir",
            self.screen == Screen::Library
                && matches!(self.view.mode, "history" | "section" | "playlists" | "tv"),
        );
        icon(ui, r.right_center() - vec2(6., 0.), "\u{E70D}", 10., DIM);
        let popup = response.id.with("sections");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let mut next = None;
        popup_below_widget(
            ui,
            popup,
            &response,
            PopupCloseBehavior::CloseOnClick,
            |ui| {
                ui.set_width(265.);
                ui.style_mut().spacing.item_spacing.y = 3.;
                let server = value(&self.info, "name");
                let title = if server.is_empty() {
                    "Changer de serveur"
                } else {
                    server
                };
                if catalog::nav_row(ui, "choose", SERVER, title, false) {
                    self.leave(Job::Servers);
                    return;
                }
                ui.separator();
                ScrollArea::vertical()
                    .max_height((ui.ctx().screen_rect().height() - 190.).max(100.))
                    .show(ui, |ui| {
                        for (mode, id, name, symbol) in catalog::navigation(&self.info, false)
                            .filter(|(mode, ..)| matches!(*mode, "section" | "history"))
                            .chain([
                                ("playlists", "", "Listes de lecture", LIST),
                                ("tv", "", "TV en direct", SHOW),
                            ])
                        {
                            if catalog::nav_row(
                                ui,
                                if id.is_empty() { mode } else { id },
                                symbol,
                                name,
                                self.view.mode == mode && self.view.id == id,
                            ) {
                                next = Some(View::new(mode, name).with_id(id));
                            }
                        }
                    });
            },
        );
        if let Some(view) = next {
            self.open(view, false);
        }
    }

    pub(super) fn submit_search(&mut self) {
        let term = self.search.trim();
        if term.is_empty() || self.extra.local {
            return;
        }
        let mut view = View::new(
            if self.search_server {
                "search"
            } else {
                "discover"
            },
            format!("« {term} »"),
        );
        view.term = term.to_owned();
        self.open(view, true);
    }

    fn search_field(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 4, BG);
        let scope = area(r.left(), r.top(), 106., r.height());
        let response = hit(ui, scope, "search-scope");
        let text = if self.search_server {
            "Mon serveur"
        } else {
            "Tout Plex"
        };
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text));
        label(ui, scope.left_center() + vec2(12., 0.), text, 13., true, FG);
        icon(
            ui,
            scope.right_center() - vec2(15., 0.),
            "\u{E70D}",
            10.,
            DIM,
        );
        ui.painter().vline(
            scope.right(),
            (r.top() + 9.)..=(r.bottom() - 9.),
            Stroke::new(1_f32, HOVER),
        );
        let popup = response.id.with("scope");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let before = self.search_server;
        popup_below_widget(
            ui,
            popup,
            &response,
            PopupCloseBehavior::CloseOnClick,
            |ui| {
                ui.set_width(170.);
                for (local, title, sym) in
                    [(false, "Tout Plex", SEARCH), (true, "Mon serveur", SERVER)]
                {
                    if catalog::nav_row(ui, title, sym, title, self.search_server == local) {
                        self.search_server = local;
                    }
                }
            },
        );
        let field = ui.put(
            area(scope.right() + 10., r.top() + 4., r.width() - 156., 32.),
            TextEdit::singleline(&mut self.search)
                // A different profile must never inherit the previous undo history.
                .id_salt(("rustflix-query", self.serial))
                .hint_text(if self.search_server {
                    "Ma bibliothèque"
                } else {
                    "Films, séries"
                })
                .char_limit(150)
                .font(font(14., false))
                .frame(false)
                .vertical_align(Align::Center),
        );
        if ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::K)) {
            field.request_focus();
        }
        ui.painter().rect_stroke(
            r,
            4,
            Stroke::new(
                1_f32,
                if field.has_focus() {
                    FOCUS
                } else if field.hovered() {
                    BORDER
                } else {
                    HOVER
                },
            ),
            StrokeKind::Inside,
        );
        let submit = tool(
            ui,
            area(r.right() - 38., r.top() + 2., 36., 36.),
            "Rechercher",
            SEARCH,
        );
        if submit
            || (field.lost_focus() && ui.input(|s| s.key_pressed(Key::Enter)))
            || (before != self.search_server && matches!(self.view.mode, "search" | "discover"))
        {
            self.submit_search();
        }
    }

    pub(super) fn top(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, BAR);
        let y = r.top() + 16.;
        let recommendations = self.info["profileRestricted"] != true;
        let compact = r.width() < if recommendations { 1280. } else { 980. };
        let margin = if compact { 14. } else { 28. };
        let mut x = r.left() + margin;
        if compact {
            brand_mark(ui, pos2(x + 19., y + 20.), 42.);
            x += 44.;
        } else {
            logo(ui, pos2(x, y + 20.), 21.);
            x += 159.;
        }
        if tool(ui, area(x, y, 36., 40.), "Retour", BACK) {
            self.back();
        }
        if tool(ui, area(x + 36., y, 36., 40.), "Actualiser", REFRESH) {
            self.refresh();
        }
        x += 78.;
        let right = r.right() - margin;
        if tool(ui, area(right - 36., y, 36., 40.), "Réglages", GEAR) {
            self.screen = if self.screen == Screen::Settings {
                Screen::Library
            } else {
                Screen::Settings
            };
        }
        if self.extra.local {
            label(ui, pos2(x + 10., y + 20.), "Hors connexion", 17., true, FG);
            if button(
                ui,
                area(right - 263., y, 205., 40.),
                "online",
                "Se reconnecter",
                SERVER,
                false,
            ) {
                self.leave(Job::Restore);
            }
            return;
        }
        let mut next = None;
        let mut link = |mode: &'static str, id: &str, name: &str, width: f32| {
            if tab(
                ui,
                area(x, y, width, 40.),
                name,
                name,
                self.screen == Screen::Library
                    && ((self.view.mode == mode && self.view.id == id)
                        || (mode == "recommendations" && self.view.mode == "recommendation")),
            )
            .clicked()
            {
                next = Some(View::new(mode, name).with_id(id));
            }
            x += width;
        };
        link("home", "", "Accueil", 70.);
        if r.width() >= 1150. {
            for (kind, name) in [("movie", "Films"), ("show", "Séries")] {
                let mut sections = rows(&self.info["sections"])
                    .iter()
                    .filter(|s| s["kind"] == kind);
                if let Some(section) = sections.next()
                    && sections.next().is_none()
                {
                    link("section", value(section, "id"), name, 62.);
                }
            }
        }
        if recommendations {
            if r.width() < 740. {
                link("recommendations", "", "Idées", 58.);
            } else {
                link("recommendations", "", "Recommandations", 152.);
            }
        }
        link("watchlist", "", "Watchlist", 88.);
        if let Some(view) = next {
            self.open(view, false);
        }
        self.browse_menu(ui, area(x, y, 94., 40.));
        x += 109.;
        if tool(
            ui,
            area(right - 74., y, 36., 40.),
            "Changer de profil",
            PERSON,
        ) {
            self.leave(Job::Profiles);
        }
        if tool(
            ui,
            area(right - 112., y, 36., 40.),
            "Téléchargements",
            DOWNLOAD,
        ) {
            if self.extra.root.is_some() {
                self.open(View::new("offline", "Téléchargements"), true);
            } else {
                self.error = self.download_problem().into();
            }
        }
        let mut end = right - 122.;
        if self.screen == Screen::Library && self.view.mode == "home" {
            if tool(ui, area(right - 150., y, 36., 40.), "Mode grille", GRID) {
                self.grid_editor = Some(GridEditor::new(self.home_grid));
            }
            end -= 38.;
        }
        let search = if r.height() > 72. {
            area(r.left() + margin, y + 48., r.width() - 2. * margin, 40.)
        } else {
            let width = (end - x).min(460.);
            area(end - width, y, width, 40.)
        };
        self.search_field(ui, search);
    }
}
