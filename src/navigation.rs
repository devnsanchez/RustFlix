//! Single top bar shared by the library, search, settings and offline views.
use super::*;

fn tab(ui: &mut Ui, r: Rect, key: &str, text: &str, active: bool) -> Response {
    let response = hit(ui, r, ("navigation", key));
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, text)
    });
    let highlighted = response.hovered() || response.has_focus();
    if active {
        selection(ui, r, true);
    } else if response.is_pointer_button_down_on() {
        ui.painter().rect_filled(r, 6, SELECTED);
    } else if highlighted {
        ui.painter().rect_filled(r, 6, HOVER);
    }
    let center = if key == "browse" {
        r.center() - vec2(8., 0.)
    } else {
        r.center()
    };
    ui.painter().text(
        center,
        Align2::CENTER_CENTER,
        text,
        font(14., active),
        if active {
            ACCENT
        } else if highlighted {
            FG
        } else {
            DIM
        },
    );
    response
}

impl Luma {
    fn browse_menu(&mut self, ui: &mut Ui, r: Rect, active: bool) {
        let response = tab(ui, r, "browse", "Parcourir", active);
        let popup = response.id.with("sections");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let open = ui.memory(|m| m.is_popup_open(popup));
        icon(
            ui,
            r.right_center() - vec2(12., 0.),
            if open { "\u{E70E}" } else { "\u{E70D}" },
            10.,
            if active || open { ACCENT } else { DIM },
        );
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
                if !server.is_empty() {
                    ui.label(RichText::new("Changer de serveur").color(DIM).size(13.));
                }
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
        if self.view == view && self.discover_detail.is_none() {
            self.refresh();
        } else {
            self.open(view, true);
        }
    }

    fn search_field(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 8, PANEL);
        let scope = area(r.left() + 2., r.top() + 2., 108., r.height() - 4.);
        let response = hit(ui, scope, "search-scope");
        let popup = response.id.with("scope");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let open = ui.memory(|m| m.is_popup_open(popup));
        if open || response.hovered() || response.has_focus() {
            ui.painter().rect_filled(scope, 6, HOVER);
        }
        let text = if self.search_server {
            "Mon serveur"
        } else {
            "Tout Plex"
        };
        response.widget_info(|| {
            WidgetInfo::labeled(
                WidgetType::Button,
                ui.is_enabled(),
                format!("Zone de recherche · {text}"),
            )
        });
        label(ui, scope.left_center() + vec2(12., 0.), text, 13., true, FG);
        icon(
            ui,
            scope.right_center() - vec2(15., 0.),
            if open { "\u{E70E}" } else { "\u{E70D}" },
            10.,
            DIM,
        );
        ui.painter().vline(
            scope.right(),
            (r.top() + 9.)..=(r.bottom() - 9.),
            Stroke::new(1_f32, LINE),
        );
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
        let submit_rect = area(r.right() - 38., r.top() + 2., 36., 36.);
        let clear = area(submit_rect.left() - 36., submit_rect.top(), 34., 36.);
        let has_query = !self.search.is_empty();
        let end = if has_query {
            clear.left()
        } else {
            submit_rect.left()
        };
        let query = area(
            scope.right() + 6.,
            r.top() + 4.,
            end - scope.right() - 8.,
            32.,
        );
        let shortcut = ui.is_enabled()
            && self.extra.confirm.is_none()
            && self.extra.protection.is_none()
            && ui.input_mut(|input| {
                input.consume_key(Modifiers::CTRL, Key::F)
                    || input.consume_key(Modifiers::CTRL, Key::K)
            });
        let field = ui.put(
            query,
            TextEdit::singleline(&mut self.search)
                // A different profile must never inherit the previous undo history.
                .id(ui.make_persistent_id(("rustflix-query", self.serial)))
                .hint_text(if query.width() < 130. {
                    "Rechercher"
                } else if self.search_server {
                    "Ma bibliothèque"
                } else {
                    "Films, séries"
                })
                .desired_width(f32::INFINITY)
                .char_limit(150)
                .font(font(14., false))
                .frame(false)
                .vertical_align(Align::Center),
        );
        if shortcut {
            ui.memory_mut(|m| m.close_popup());
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), field.id) {
                state.cursor.set_char_range(Some(text::CCursorRange::two(
                    text::CCursor::new(0),
                    text::CCursor::new(self.search.chars().count()),
                )));
                TextEdit::store_state(ui.ctx(), field.id, state);
            }
            field.request_focus();
        }
        if has_query && tool(ui, clear, "Effacer la recherche", "\u{E711}") {
            self.search.clear();
            field.request_focus();
        }
        if !has_query && query.width() >= 188. && !field.has_focus() && self.search.is_empty() {
            let key = Rect::from_center_size(query.right_center() - vec2(29., 0.), vec2(54., 22.));
            ui.painter().rect_filled(key, 4, HOVER);
            ui.painter().text(
                key.center(),
                Align2::CENTER_CENTER,
                "Ctrl+F",
                font(12., true),
                PALE,
            );
        }
        ui.painter().rect_stroke(
            r,
            8,
            Stroke::new(
                if field.has_focus() { 1.5_f32 } else { 1_f32 },
                if field.has_focus() {
                    FOCUS
                } else if field.hovered() || open {
                    BORDER
                } else {
                    LINE
                },
            ),
            StrokeKind::Inside,
        );
        let submit = tool_with_id(
            ui,
            submit_rect,
            "Rechercher (Ctrl+F ou Ctrl+K)",
            SEARCH,
            "Rechercher",
        );
        if submit && self.search.trim().is_empty() {
            field.request_focus();
        }
        if submit
            || (field.lost_focus() && ui.input(|s| s.key_pressed(Key::Enter)))
            || (before != self.search_server && matches!(self.view.mode, "search" | "discover"))
        {
            self.submit_search();
        }
    }

    // Keep room for editable text beside the scope, clear and
    // submit controls, even on the home page with its extra grid shortcut.
    pub(super) fn bar_height(&self, width: f32) -> f32 {
        let breakpoint = if self.info["profileRestricted"] == true {
            850.
        } else {
            1000.
        };
        if self.extra.local || width >= breakpoint {
            72.
        } else {
            120.
        }
    }

    fn back_target(&self) -> Option<&str> {
        if self.extra.confirm.is_some() {
            return Some("Annuler");
        }
        if self.screen == Screen::Settings
            || (self.discover_detail.is_some() && self.view.mode != "plex-title")
        {
            return Some(&self.view.title);
        }
        if let Some(view) = self.history.last() {
            return Some(&view.title);
        }
        if self.extra.local {
            (self.view.mode != "offline").then_some("Téléchargements")
        } else {
            (self.view.mode != "home").then_some("Accueil")
        }
    }

    fn back_button(&mut self, ui: &mut Ui, rect: Rect) {
        let show_label = rect.width() > 40.;
        let Some(target) = self.back_target() else {
            // The root has no previous page. Keep the toolbar in place without
            // adding a nonfunctional button to keyboard navigation.
            if show_label {
                label(
                    ui,
                    rect.left_center() + vec2(36., 0.),
                    "Retour",
                    14.,
                    true,
                    BORDER,
                );
            }
            icon(ui, rect.left_center() + vec2(18., 0.), BACK, 17., BORDER);
            return;
        };
        let clicked = if show_label {
            button_response(ui, rect, "Retour", "Retour", BACK, false)
                .on_hover_ui(|ui| {
                    ui.set_max_width(320.);
                    ui.label(format!("Retour · {target}"));
                })
                .clicked()
        } else {
            tool_with_id(ui, rect, &format!("Retour · {target}"), BACK, "Retour")
        };
        if clicked {
            self.back();
        }
    }

    pub(super) fn top(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, BAR);
        ui.painter()
            .hline(r.x_range(), r.bottom() - 1., Stroke::new(1_f32, LINE));
        let y = r.top() + 16.;
        let recommendations = self.info["profileRestricted"] != true;
        let compact = r.width() < if recommendations { 1280. } else { 980. };
        let roomy = r.width() >= 1360.;
        let margin = if roomy { 28. } else { 14. };
        let mut x = r.left() + margin;
        if compact {
            brand_mark(ui, pos2(x + 19., y + 20.), 42.);
            x += 44.;
        } else if roomy {
            logo(ui, pos2(x, y + 20.), 21.);
            x += 159.;
        } else {
            logo(ui, pos2(x, y + 20.), 18.);
            x += 136.;
        }
        let back_width = if r.width() >= 1280.
            || (r.width() >= 820. && (r.height() > 72. || self.extra.local))
        {
            94.
        } else {
            36.
        };
        self.back_button(ui, area(x, y, back_width, 40.));
        x += back_width + 3.;
        if tool(ui, area(x, y, 36., 40.), "Actualiser", REFRESH) {
            self.refresh();
        }
        x += 39.;
        let right = r.right() - margin;
        let settings = area(right - 36., y, 36., 40.);
        if self.screen == Screen::Settings {
            selection(ui, settings, true);
        }
        if tool(ui, settings, "Réglages", GEAR) {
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
        let mut direct_tab = false;
        let mut link = |mode: &'static str, id: &str, name: &str, width: f32| {
            let active = self.screen == Screen::Library
                && ((self.view.mode == mode && self.view.id == id)
                    || (mode == "recommendations" && self.view.mode == "recommendation"));
            direct_tab |= active;
            if tab(ui, area(x, y, width, 40.), name, name, active).clicked() {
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
        let browsing = self.screen == Screen::Library
            && !direct_tab
            && matches!(
                self.view.mode,
                "history" | "section" | "playlists" | "playlist" | "tv"
            );
        self.browse_menu(ui, area(x, y, 98., 40.), browsing);
        x += 109.;
        if tool(
            ui,
            area(right - 74., y, 36., 40.),
            "Changer de profil",
            PERSON,
        ) {
            self.leave(Job::Profiles);
        }
        let downloads = area(right - 112., y, 36., 40.);
        if self.screen == Screen::Library && matches!(self.view.mode, "offline" | "file") {
            selection(ui, downloads, true);
        }
        if tool(ui, downloads, "Téléchargements", DOWNLOAD) {
            if self.view.mode == "offline" {
                self.view.start = 0;
                self.extra.reveal_download = true;
                self.refresh();
            } else if self.extra.root.is_some() {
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn with_app(test: impl FnOnce(&Context, &mut Luma)) {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        app.screen = Screen::Library;
        test(&ctx, &mut app);
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn back_target_follows_history_settings_and_offline_root() {
        with_app(|_, app| {
            assert_eq!(app.back_target(), None);
            app.view = View::new("section", "Séries");
            assert_eq!(app.back_target(), Some("Accueil"));
            app.open(View::new("children", "Les îles"), true);
            assert_eq!(app.back_target(), Some("Séries"));
            app.screen = Screen::Settings;
            assert_eq!(app.back_target(), Some("Les îles"));
            app.back();
            assert_eq!(app.back_target(), Some("Séries"));
            app.back();
            assert_eq!(app.view.title, "Séries");
            app.extra.local = true;
            app.view = View::new("file", "Le phare");
            assert_eq!(app.back_target(), Some("Téléchargements"));
            app.view = View::new("offline", "Téléchargements");
            assert_eq!(app.back_target(), None);
        });
    }

    #[test]
    fn same_search_keeps_one_step_back_and_respects_the_selected_scope() {
        with_app(|_, app| {
            app.search = "  L’île  ".into();
            app.search_server = true;
            app.submit_search();
            app.submit_search();
            assert_eq!(app.view.mode, "search");
            assert_eq!(app.view.term, "L’île");
            assert_eq!(app.history.len(), 1);
            app.search_server = false;
            app.submit_search();
            assert_eq!(app.view.mode, "discover");
            assert_eq!(app.history.len(), 2);
            app.back();
            assert_eq!(app.view.mode, "search");
            app.back();
            assert_eq!(app.view.mode, "home");
        });
    }

    #[test]
    fn filled_query_and_toolbar_fit_at_layout_breakpoints() {
        with_app(|ctx, app| {
            app.info = json!({"sections":[{"id":"11","kind":"movie"},{"id":"12","kind":"show"}]});
            app.search = "Été ".repeat(35);
            app.search_server = true;
            for restricted in [false, true] {
                app.info["profileRestricted"] = restricted.into();
                for width in [
                    640., 740., 820., 850., 980., 1000., 1150., 1280., 1360., 1920.,
                ] {
                    let bar = area(0., 0., width, app.bar_height(width));
                    let input = RawInput {
                        screen_rect: Some(area(0., 0., width, 640.)),
                        ..Default::default()
                    };
                    let _ = ctx.run(input, |ctx| {
                        CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                            app.top(ui, bar);
                            let rect = |id| ctx.read_response(id).unwrap().rect;
                            let query = rect(ui.make_persistent_id(("rustflix-query", app.serial)));
                            assert!(query.width() >= 76., "{width} {restricted} {query:?}");
                            let mut controls =
                                vec![query, rect(ui.make_persistent_id(("navigation", "browse")))];
                            for name in [
                                "search-scope",
                                "Effacer la recherche",
                                "Rechercher",
                                "Mode grille",
                                "Téléchargements",
                                "Changer de profil",
                                "Réglages",
                            ] {
                                let button = rect(ui.make_persistent_id(name));
                                assert!(bar.contains_rect(button), "{width} {name} {button:?}");
                                assert!(
                                    controls.iter().all(|other| !other.intersects(button)),
                                    "{width} {name} {button:?} {controls:?}"
                                );
                                controls.push(button);
                            }
                        });
                    });
                }
            }
        });
    }
}
