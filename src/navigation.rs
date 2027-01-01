//! Single top bar shared by the library, search, settings and offline views.
use super::*;

fn tab(ui: &mut Ui, r: Rect, key: &str, text: &str, active: bool) -> Response {
    let response = hit(ui, r, ("navigation", key));
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, text)
    });
    let highlighted = response.hovered() || response.has_focus();
    if active {
        let line =
            Rect::from_center_size(r.center_bottom() - vec2(0., 1.), vec2(r.width() - 24., 3.));
        ui.painter().rect_filled(line, 2, ACCENT);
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
        if active { font(14., true) } else { medium(14.) },
        if active || highlighted { FG } else { DIM },
    );
    response
}

fn menu_heading(ui: &mut Ui, title: &str) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 30.), Sense::hover());
    label(
        ui,
        row.left_center() + vec2(12., 0.),
        title,
        13.,
        true,
        ACCENT,
    );
}

fn server_summary(ui: &mut Ui, info: &Value) {
    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 56.), Sense::hover());
    ui.painter().rect_filled(row, 8, BAR);
    icon(ui, row.left_center() + vec2(24., 0.), SERVER, 19., ACCENT);
    let server = value(info, "name");
    let mode = value(info, "mode");
    let line = area(row.left() + 46., row.top() + 6., row.width() - 57., 22.);
    clipped(
        ui,
        line,
        if server.is_empty() {
            "Serveur Plex"
        } else {
            server
        },
        15.,
        true,
        FG,
        1,
    );
    clipped(
        ui,
        line.translate(vec2(0., 21.)),
        if mode.is_empty() {
            "Serveur actuel"
        } else {
            mode
        },
        13.,
        false,
        DIM,
        1,
    );
}

impl Luma {
    fn section_context(&self) -> &View {
        std::iter::once(&self.view)
            .chain(self.trail().iter().rev())
            .find(|v| {
                !matches!(
                    v.mode,
                    "detail"
                        | "children"
                        | "season"
                        | "person"
                        | "plex-title"
                        | "collections"
                        | "collection"
                )
            })
            .unwrap_or(&self.view)
    }

    fn browse_menu(&mut self, ui: &mut Ui, r: Rect, active: bool) {
        let response = tab(ui, r, "browse", "Parcourir", active);
        let popup = response.id.with("sections");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let open = ui.memory(|m| m.is_popup_open(popup));
        icon(
            ui,
            r.right_center() - vec2(14., 0.),
            if open { "\u{E70E}" } else { "\u{E70D}" },
            10.,
            if active || open { ACCENT } else { DIM },
        );
        let mut next = None;
        let mut servers = false;
        popup_below_widget(
            ui,
            popup,
            &response,
            PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width(466.);
                ui.spacing_mut().item_spacing.y = 4.;
                let max_h = (ui.ctx().screen_rect().bottom() - r.bottom() - 116.).max(95.);
                ScrollArea::vertical()
                    .id_salt("browse-content")
                    .max_height(max_h)
                    .show(ui, |ui| {
                        ui.columns(2, |cols| {
                            let libraries = &mut cols[0];
                            menu_heading(libraries, "Bibliothèques");
                            let mut sections = catalog::navigation(&self.info, false)
                                .filter(|(mode, ..)| *mode == "section")
                                .peekable();
                            if sections.peek().is_none() {
                                libraries.label(
                                    RichText::new("Aucune bibliothèque accessible.").color(DIM),
                                );
                            }
                            for (mode, id, name, symbol) in sections {
                                if catalog::nav_row(
                                    libraries,
                                    id,
                                    symbol,
                                    name,
                                    self.section_context().mode == mode
                                        && self.section_context().id == id,
                                ) {
                                    next = Some(View::new(mode, name).with_id(id));
                                }
                            }
                            let shortcuts = &mut cols[1];
                            menu_heading(shortcuts, "Accès rapides");
                            for (mode, title, symbol) in [
                                ("resume", "Continuer à regarder", PLAY),
                                ("history", "Historique", CLOCK),
                                ("playlists", "Listes de lecture", LIST),
                                ("tv", "TV en direct", SHOW),
                                ("sessions", "Activité du serveur", SERVER),
                            ] {
                                if mode == "sessions"
                                    && !self.server.as_ref().is_some_and(|s| s.owned)
                                {
                                    continue;
                                }
                                if catalog::nav_row(
                                    shortcuts,
                                    mode,
                                    symbol,
                                    title,
                                    self.view.mode == mode,
                                ) {
                                    next = Some(View::new(mode, title));
                                }
                            }
                        });
                    });
                ui.separator();
                ui.horizontal(|ui| {
                    let (summary, _) = ui.allocate_exact_size(
                        vec2(ui.available_width() - 198., 56.),
                        Sense::hover(),
                    );
                    let mut info = ui.new_child(
                        UiBuilder::new()
                            .max_rect(summary)
                            .layout(Layout::top_down(Align::Min)),
                    );
                    server_summary(&mut info, &self.info);
                    servers = button(
                        ui,
                        area(summary.right() + 10., summary.top() + 8., 188., 40.),
                        "choose",
                        "Changer de serveur",
                        "",
                        false,
                    );
                });
            },
        );
        if next.is_some() || servers {
            ui.memory_mut(|m| m.close_popup());
        }
        if servers {
            self.leave(Job::Servers);
        } else if let Some(view) = next {
            self.open(view, false);
        }
    }

    fn account_menu(&mut self, ui: &mut Ui, rect: Rect) {
        let response = hit(ui, rect, "Changer de profil");
        response.widget_info(|| {
            WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), "Profil et serveur")
        });
        let popup = response.id.with("account");
        if response.clicked() {
            ui.memory_mut(|m| m.toggle_popup(popup));
        }
        let open = ui.memory(|m| m.is_popup_open(popup));
        let active = open || response.hovered() || response.has_focus();
        ui.painter()
            .circle_filled(rect.center(), 17., if active { SELECTED } else { PANEL });
        icon(
            ui,
            rect.center(),
            PERSON,
            17.,
            if active { ACCENT } else { FG },
        );
        popup_below_widget(
            ui,
            popup,
            &response,
            PopupCloseBehavior::CloseOnClickOutside,
            |ui| {
                ui.set_width(262.);
                ui.spacing_mut().item_spacing.y = 4.;
                server_summary(ui, &self.info);
                if self.info["profileRestricted"] == true {
                    ui.label(RichText::new("Profil restreint").color(DIM));
                }
                ui.add_space(4.);
                for (key, name, symbol, job) in [
                    ("profile", "Changer de profil", PERSON, Job::Profiles),
                    ("server", "Changer de serveur", SERVER, Job::Servers),
                ] {
                    if catalog::nav_row(ui, key, symbol, name, false) {
                        ui.memory_mut(|m| m.close_popup());
                        self.leave(job);
                        return;
                    }
                }
                ui.separator();
                if catalog::nav_row(
                    ui,
                    "settings",
                    GEAR,
                    "Réglages",
                    self.screen == Screen::Settings,
                ) {
                    ui.memory_mut(|m| m.close_popup());
                    self.future.clear();
                    self.screen = Screen::Settings;
                }
            },
        );
        if !open {
            response.on_hover_text("Profil et serveur");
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
                ui.set_width(253.);
                menu_heading(ui, "Où rechercher ?");
                for (local, title, sym) in
                    [(false, "Tout Plex", SEARCH), (true, "Mon serveur", SERVER)]
                {
                    if catalog::nav_row(ui, title, sym, title, self.search_server == local) {
                        self.search_server = local;
                    }
                }
                ui.separator();
                ui.label(
                    RichText::new("Tout Plex inclut les titres absents de votre serveur.")
                        .color(DIM)
                        .size(13.),
                );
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
            970.
        } else {
            1120.
        };
        if self.extra.local || width >= breakpoint {
            72.
        } else {
            120.
        }
    }

    fn logo_home(&mut self) {
        let home = if self.extra.local {
            View::new("offline", "Téléchargements")
        } else {
            View::new("home", "Accueil")
        };
        self.open(home, false);
        self.scroll_home_to_top = !self.extra.local;
        self.extra.reveal_download = self.extra.local;
    }

    pub(super) fn top(&mut self, ui: &mut Ui, r: Rect) {
        ui.painter().rect_filled(r, 0, BAR);
        ui.painter()
            .hline(r.x_range(), r.bottom() - 1., Stroke::new(1_f32, LINE));
        let y = r.top() + 16.;
        if self.tv_from_picker() {
            if button(
                ui,
                area(r.left() + 24., y, 184., 40.),
                "back-servers",
                "Serveurs Plex",
                BACK,
                false,
            ) {
                self.back();
            }
            return;
        }
        let recommendations = self.info["profileRestricted"] != true;
        let roomy = r.width() >= 1360.;
        let margin = if roomy { 28. } else { 14. };
        let mark = area(r.left() + margin, y, 44., 40.);
        let home = hit(ui, mark, "home-logo");
        let hint = if self.extra.local {
            "Revenir aux téléchargements"
        } else {
            "Revenir à l’accueil"
        };
        home.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), hint));
        if home.hovered() || home.has_focus() {
            ui.painter().rect_filled(mark, 8, HOVER);
        }
        brand_mark(
            ui,
            mark.center(),
            if home.is_pointer_button_down_on() {
                34.
            } else {
                38.
            },
        );
        if home.on_hover_text(hint).clicked() {
            self.logo_home();
        }
        let mut x = mark.right() + 8.;
        let right = r.right() - margin;
        let settings = area(right - 36., y, 36., 40.);
        if self.screen == Screen::Settings {
            selection(ui, settings, true);
        }
        if tool(ui, settings, "Réglages", GEAR) {
            if self.screen == Screen::Settings {
                self.back();
            } else {
                self.future.clear();
                self.screen = Screen::Settings;
            }
        }
        if self.extra.local {
            if tool(ui, area(right - 306., y, 36., 40.), "Actualiser", REFRESH) {
                self.refresh();
            }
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
        let section = self.section_context();
        let mut link = |mode: &'static str, id: &str, name: &str, width: f32| {
            let active = self.screen == Screen::Library
                && ((section.mode == mode && section.id == id)
                    || (mode == "recommendations" && section.mode == "recommendation"));
            direct_tab |= active;
            if tab(ui, area(x, y, width, 40.), name, name, active).clicked() {
                next = Some(View::new(mode, name).with_id(id));
            }
            x += width;
        };
        link("home", "", "Accueil", 70.);
        if r.width() >= 820. {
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
        let browsing = self.screen == Screen::Library
            && !direct_tab
            && matches!(
                section.mode,
                "history"
                    | "section"
                    | "playlists"
                    | "playlist"
                    | "tv"
                    | "tuners"
                    | "resume"
                    | "sessions"
                    | "channels"
                    | "guide"
                    | "collections"
            );
        if let Some(view) = next {
            self.open(view, false);
        }
        self.browse_menu(ui, area(x, y, 109., 40.), browsing);
        x += 119.;
        self.account_menu(ui, area(right - 74., y, 36., 40.));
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
        let refresh = downloads.translate(vec2(-38., 0.));
        if tool(ui, refresh, "Actualiser", REFRESH) {
            self.refresh();
        }
        let mut end = refresh.left() - 10.;
        if self.screen == Screen::Library && self.view.mode == "home" {
            if tool_with_id(
                ui,
                refresh.translate(vec2(-38., 0.)),
                "Personnaliser l’accueil",
                GRID,
                "Mode grille",
            ) {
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
    fn history_settings_and_offline_root_remain_navigable() {
        with_app(|_, app| {
            app.screen = Screen::Library;
            app.view = View::new("section", "Séries");
            app.open(View::new("children", "Les îles"), true);
            assert_eq!(app.section_context().title, "Séries");
            app.screen = Screen::Settings;
            app.back();
            assert!(app.screen == Screen::Library);
            assert_eq!(app.view.title, "Les îles");
            app.back();
            assert_eq!(app.view.title, "Séries");
            app.extra.local = true;
            app.view = View::new("file", "Le phare");
            app.back();
            assert_eq!(app.view.mode, "offline");
        });
    }

    #[test]
    fn side_buttons_cross_sections_without_mixing_their_breadcrumbs() {
        with_app(|ctx, app| {
            app.starting = false;
            let mut section = View::new("section", "Séries").with_id("2");
            section.term = "unwatched".into();
            section.start = 48;
            app.open(section.clone(), false);
            assert!(app.trail().is_empty());
            app.open(View::new("children", "Les îles").with_id("42"), true);
            app.logo_home();
            assert!(app.trail().is_empty());

            app.history_button(ctx, PointerButton::Extra1);
            assert_eq!(app.view.id, "42");
            assert_eq!(app.trail(), std::slice::from_ref(&section));
            app.history_button(ctx, PointerButton::Extra1);
            assert_eq!(app.view, section);
            assert!(app.trail().is_empty());
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.id, "42");
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.mode, "home");
            assert!(app.trail().is_empty());

            app.back();
            app.open(View::new("season", "Saison 1"), true);
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.mode, "season");
            assert!(app.future.is_empty());
        });
    }

    #[test]
    fn side_buttons_leave_playback_alone_and_respect_overlays() {
        with_app(|ctx, app| {
            app.starting = false;
            app.open(View::new("section", "Films"), false);
            app.playing = "Les pins".into();
            app.history_button(ctx, PointerButton::Extra1);
            app.playing.clear();
            app.busy = true;
            app.history_button(ctx, PointerButton::Extra1);
            app.busy = false;
            app.extra.photo = Some("8".into());
            app.history_button(ctx, PointerButton::Extra1);
            assert!(app.extra.photo.is_none());
            assert!(app.future.is_empty());
            assert_eq!(app.view.mode, "section");
            app.screen = Screen::Settings;
            app.history_button(ctx, PointerButton::Extra1);
            assert!(app.screen == Screen::Library);
            app.history_button(ctx, PointerButton::Extra2);
            assert!(app.screen == Screen::Settings);
            assert_eq!(app.view.mode, "section");
        });
    }

    #[test]
    fn forward_restores_an_inline_title_and_its_latest_watchlist_state() {
        with_app(|ctx, app| {
            app.starting = false;
            app.view = View::new("discover", "Les pins");
            let film = json!({"id":"film", "title":"Les pins", "people":[]});
            app.data = Arc::new(json!({"items":[film]}));
            app.show_discover_item(&film);
            app.back();
            app.watchlist_changed(app.serial, "film".into(), true);
            let page = app.data.clone();
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.discover_detail.as_deref(), Some("film"));
            assert!(Arc::ptr_eq(&page, &app.data));
            assert_eq!(app.data["items"][0]["inWatchlist"], true);
            app.back();
            app.show_discover_item(&film);
            assert!(app.future.is_empty());
        });
    }

    #[test]
    fn offline_navigation_supersedes_stale_loads_and_resets_on_session_change() {
        with_app(|ctx, app| {
            app.starting = false;
            app.extra.local = true;
            app.extra.root = Some(app.prefs.parent().unwrap().to_path_buf());
            app.reset_catalog(View::new("offline", "Téléchargements"));
            app.open(View::new("file", "Les pins").with_id("8"), true);
            let serial = app.serial;
            app.history_button(ctx, PointerButton::Extra1);
            assert_eq!(app.view.mode, "offline");
            assert_eq!(app.serial, serial + 1);
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.id, "8");
            assert_eq!(app.serial, serial + 2);
            app.back();
            app.reset_catalog(View::new("offline", "Téléchargements"));
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.mode, "offline");
            assert!(app.history.is_empty() && app.future.is_empty());
            let deadline = Instant::now() + Duration::from_secs(8);
            while app.loading {
                assert!(Instant::now() < deadline);
                app.messages(ctx);
                std::thread::sleep(Duration::from_millis(3));
            }
            assert!(app.error.is_empty(), "{}", app.error);
            assert_eq!(app.data["total"], 0);
        });
    }

    #[test]
    fn older_sections_expire_without_shifting_the_current_trail() {
        with_app(|ctx, app| {
            app.starting = false;
            for n in 0..40 {
                app.open(View::new("section", format!("Bibliothèque {n}")), false);
                app.open(View::new("children", format!("Série {n}")), true);
                assert_eq!(app.trail().len(), 1);
            }
            assert_eq!(app.history.len(), 24);
            for _ in 0..12 {
                app.history_button(ctx, PointerButton::Extra1);
                assert!(app.trail().is_empty());
                app.history_button(ctx, PointerButton::Extra1);
                assert!(app.trail().len() <= 1);
            }
            assert!(app.history.is_empty());
            for _ in 0..24 {
                app.history_button(ctx, PointerButton::Extra2);
            }
            assert_eq!(app.trail().len(), 1);
            assert_eq!(app.view.title, "Série 39");
            assert!(app.future.is_empty());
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
    fn logo_opens_the_reachable_home_even_from_settings() {
        with_app(|_, app| {
            for (local, mode) in [(false, "home"), (true, "offline")] {
                app.extra.local = local;
                app.screen = Screen::Settings;
                app.view = View::new("file", "Le phare");
                app.logo_home();
                assert!(app.screen == Screen::Library);
                assert_eq!(app.view.mode, mode);
            }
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
                    640., 740., 819., 820., 850., 969., 970., 980., 1000., 1080., 1119., 1120.,
                    1150., 1280., 1360., 1920.,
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
                            assert!(ctx.read_response(ui.make_persistent_id("Retour")).is_none());
                            let refresh = rect(ui.make_persistent_id("Actualiser"));
                            let downloads = rect(ui.make_persistent_id("Téléchargements"));
                            assert_eq!(refresh.right() + 2., downloads.left());
                            assert_eq!(refresh.center().y, downloads.center().y);
                            let mut controls =
                                vec![query, rect(ui.make_persistent_id(("navigation", "browse")))];
                            for name in [
                                "home-logo",
                                "search-scope",
                                "Effacer la recherche",
                                "Rechercher",
                                "Mode grille",
                                "Actualiser",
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
