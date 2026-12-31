use super::*;
use crate::queue::{Queue, title};
use home_grid::Block;

fn check_luma_updates() -> bool {
    let Some(mut assistant) = crate::update::command() else {
        return false;
    };
    assistant
        .output()
        .ok()
        .filter(|reply| reply.status.success())
        .and_then(|reply| serde_json::from_slice::<Value>(&reply.stdout).ok())
        .is_some_and(|reply| reply["opened"] == true)
}

impl Block {
    fn items(self, data: &Value) -> &[Value] {
        let group = match self {
            Self::Banner | Self::Resume => "resume",
            Self::RecentMovies => "recentMovies",
            Self::RecentShows => "recentShows",
        };
        rows(&data[group]["items"])
    }
}

fn subtitle(item: &Value) -> String {
    let mut parts = vec![];
    match value(item, "kind") {
        "movie" if item.get("inWatchlist").is_some() => parts.push("Film".into()),
        "episode" => parts.push(format!(
            "S{:02} E{:02}",
            num(item, "season"),
            num(item, "episode")
        )),
        "show" => parts.push("Série".into()),
        "artist" => parts.push("Artiste".into()),
        "collection" => parts.push("Collection".into()),
        "track" | "album" | "playlist" | "season" => parts.push(value(item, "show").to_string()),
        _ => {}
    }
    if let Some(year) = item["year"].as_u64() {
        parts.push(year.to_string());
    }
    if !value(item, "quality").is_empty() {
        parts.push(value(item, "quality").to_string());
    }
    parts.retain(|p| !p.is_empty());
    parts.join("  ·  ")
}

pub(super) fn next_view(m: &Value) -> View {
    let mode = match value(m, "kind") {
        "show" | "artist" | "album" | "photoalbum" => "children",
        "season" => "season",
        "playlist" => "playlist",
        "collection" => "collection",
        _ => "detail",
    };
    let mut view = View::new(mode, title(m)).with_id(value(m, "id"));
    if m["kind"] == "show" {
        view.subject = Some(Arc::new(m.clone()));
    }
    view
}
pub(super) fn season_view(episode: &Value) -> View {
    let season = match episode["season"].as_u64() {
        Some(0) => "Épisodes spéciaux".to_owned(),
        Some(n) => format!("Saison {n}"),
        None => "Épisodes".to_owned(),
    };
    let show = value(episode, "show");
    let name = if show.is_empty() {
        season
    } else {
        format!("{show} — {season}")
    };
    View::new("season", name).with_id(value(episode, "seasonId"))
}

fn in_progress(item: &Value) -> bool {
    let offset = num(item, "offset");
    offset > 0 && offset < num(item, "duration")
}

// Keep the server's episode order, including specials and multi-part seasons.
fn resume_index(items: &[Value]) -> Option<usize> {
    items
        .iter()
        .position(|m| value(m, "kind") == "episode" && in_progress(m))
}

#[derive(Clone, Copy, Default)]
struct SeasonSummary {
    resume: Option<usize>,
    first_unseen: Option<usize>,
    watched: usize,
    show: Option<usize>,
    playable: bool,
}

impl SeasonSummary {
    fn highlighted(self) -> Option<usize> {
        self.resume.or(self.first_unseen)
    }

    fn status(self, count: usize) -> String {
        match self.watched {
            0 if self.resume.is_some() => "Saison en cours".into(),
            0 => "Saison à découvrir".into(),
            n if n == count => "Saison terminée".into(),
            1 => format!("1 épisode vu sur {count}"),
            n => format!("{n} épisodes vus sur {count}"),
        }
    }
}

// Only cache short labels for a window of rows. A refresh or Arc::make_mut
// invalidates the cache even if the same season has the same number of items.
struct EpisodeLabels {
    index: usize,
    condensed: bool,
    meta: String,
    clock: String,
    play_id: String,
}

#[derive(Default)]
pub(super) struct SeasonCache {
    page: std::sync::Weak<Value>,
    summary: SeasonSummary,
    labels: [Option<EpisodeLabels>; 32],
}

impl SeasonCache {
    fn labels(&mut self, i: usize, item: &Value, compact: bool) -> &EpisodeLabels {
        let slot = &mut self.labels[i % 32];
        if slot
            .as_ref()
            .is_some_and(|s| s.index != i || s.condensed != compact)
        {
            *slot = None;
        }
        slot.get_or_insert_with(|| {
            let number = item["episode"].as_u64().unwrap_or(i as u64 + 1);
            let duration = num(item, "duration");
            let clock = if in_progress(item) {
                format!("{} / {}", clock(num(item, "offset")), clock(duration))
            } else if duration > 0 {
                clock(duration)
            } else {
                String::new()
            };
            let meta = if compact || clock.is_empty() {
                format!("Épisode {number:02}")
            } else {
                format!("Épisode {number:02}   ·   {clock}")
            };
            EpisodeLabels {
                index: i,
                condensed: compact,
                meta,
                clock,
                play_id: format!("play-{i}"),
            }
        })
    }

    fn get(&mut self, data: &Arc<Value>, view: &View) -> SeasonSummary {
        debug_assert_eq!(view.mode, "season");
        if self.page.as_ptr() != Arc::as_ptr(data) {
            self.labels = Default::default();
            let items = rows(&data["items"]);
            let watched = items.iter().filter(|m| m["watched"] == true).count();
            let resume = resume_index(items);
            // Only offer the shortcut between episodes. Keep "Tout lire" as
            // the main action for a new season or a complete rewatch.
            let first_unseen = if resume.is_none() && watched > 0 && watched < items.len() {
                items
                    .iter()
                    .position(|m| m["kind"] == "episode" && m["watched"] == false)
            } else {
                None
            };
            self.summary = SeasonSummary {
                resume,
                first_unseen,
                watched,
                show: items.iter().position(|m| !value(m, "showId").is_empty()),
                playable: Queue::offered(view, items),
            };
            self.page = Arc::downgrade(data);
        }
        self.summary
    }
}

fn progress(ui: &Ui, r: Rect, item: &Value) {
    let (offset, duration) = (num(item, "offset"), num(item, "duration"));
    if offset > 0 && offset < duration {
        let bar = area(
            r.left() + 6.,
            r.bottom() - 10.,
            r.width() - 12.,
            PROGRESS_HEIGHT,
        );
        progress_track(ui, bar, offset as f32 / duration as f32, BAR);
    } else if item["watched"] == true {
        let p = r.right_top() + vec2(-18., 18.);
        ui.painter().circle_filled(p, 10., BAR);
        icon(ui, p, CHECK, 12., FG);
    }
}
fn media_icon(kind: &str) -> &'static str {
    match kind {
        "movie" => VIDEO,
        "photo" | "photoalbum" => PHOTO,
        "artist" | "track" | "album" => MUSIC,
        "playlist" | "collection" => LIST,
        _ => SHOW,
    }
}
// Shared by the navigation bar and RustPilot. Borrow the section names so the
// navigation doesn't build a second list of libraries every frame.
pub(super) fn navigation(
    info: &Value,
    local: bool,
) -> impl Iterator<Item = (&'static str, &str, &str, &'static str)> {
    let home = (!local).then_some(("home", "", "Accueil", HOME));
    let sections = rows(&info["sections"])
        .iter()
        .filter(move |_| !local)
        .map(|s| {
            (
                "section",
                value(s, "id"),
                value(s, "title"),
                media_icon(value(s, "kind")),
            )
        });
    let last = if local {
        ("offline", "", "Téléchargements", DOWNLOAD)
    } else {
        ("history", "", "Historique", CLOCK)
    };
    let watchlist = (!local).then_some(("watchlist", "", "Watchlist", watchlist_ui::BOOKMARK));
    home.into_iter()
        .chain((!local && info["profileRestricted"] != true).then_some((
            "recommendations",
            "",
            "Recommandations",
            VIDEO,
        )))
        .chain(watchlist)
        .chain(sections)
        .chain([last])
}
pub(super) fn nav_row(ui: &mut Ui, key: &str, symbol: &str, title: &str, active: bool) -> bool {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 3., 40.), Sense::hover());
    let response = hit(ui, r, key);
    response.widget_info(|| {
        WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, title)
    });
    let over = response.hovered() || response.has_focus();
    let color = if active {
        ACCENT
    } else if over {
        FG
    } else {
        DIM
    };
    if active {
        selection(ui, r, false);
    } else if over {
        ui.painter().rect_filled(r, 7, HOVER);
    }
    icon(ui, r.left_center() + vec2(23., 0.), symbol, 17., color);
    clipped(
        ui,
        area(r.left() + 45., r.top(), r.width() - 53., r.height()),
        title,
        14.,
        active,
        if active { FG } else { color },
        1,
    );
    response.on_hover_text(title).clicked()
}

impl Luma {
    pub(super) fn catalog(&mut self, ui: &mut Ui, r: Rect) {
        if self.grid_editor.is_some() {
            self.edit_grid(ui, r);
            return;
        }
        if self.extra.photo.is_some() {
            self.gallery(ui, r);
            return;
        }
        let stage = r;
        let bar_height = self.bar_height(stage.width());
        self.top(
            ui,
            area(stage.left(), stage.top(), stage.width(), bar_height),
        );
        if self.screen == Screen::Library && self.view.mode == "recommendations" {
            self.schedule_recommendations(ui.ctx());
        }
        let offset = if self.error.is_empty() { 0. } else { 63. };
        if offset > 0. {
            let banner = area(
                stage.left() + 22.,
                stage.top() + bar_height - 2.,
                stage.width() - 44.,
                54.,
            );
            ui.painter().rect_filled(banner, 8, PANEL);
            clipped(
                ui,
                banner.shrink2(vec2(16., 6.)).translate(vec2(-1., 0.)),
                &self.error,
                14.,
                false,
                ERROR,
                2,
            );
        }
        let downloads = self.screen == Screen::Library && self.view.mode == "offline";
        let mut bottom = 0.;
        if self.extra.downloads.len() > 0 && !downloads {
            bottom += 48.;
            self.transfer_bar(
                ui,
                area(stage.left(), stage.bottom() - bottom, stage.width(), 48.),
            );
        }
        let mut content = area(
            stage.left(),
            stage.top() + bar_height + offset,
            stage.width(),
            stage.height() - bar_height - offset - bottom,
        );
        let trail = self.breadcrumbs(ui, &mut content);
        if downloads {
            // Only completed files scroll. Keep progress and cancellation
            // available even while the local directory is being read.
            content = self.downloads_header(ui, content);
        }
        let mut pane = ui.new_child(UiBuilder::new().id_salt("body").max_rect(content));
        pane.set_clip_rect(content);
        if self.screen == Screen::Settings {
            self.settings_ui(&mut pane, content);
        } else if self.loading {
            label(
                &pane,
                content.left_top() + vec2(32., 40.),
                if downloads {
                    "Chargement des copies locales…"
                } else if matches!(self.view.mode, "watchlist" | "discover" | "plex-title")
                    && !self.data.is_null()
                {
                    "Recherche du titre sur le serveur…"
                } else if self.view.mode == "watchlist" {
                    "Chargement de la Watchlist Plex…"
                } else if self.view.mode == "discover" {
                    "Recherche dans le catalogue Plex…"
                } else if self.view.mode == "recommendations" {
                    "Chargement des recommandations de JustWatch France…"
                } else {
                    "Chargement de la bibliothèque…"
                },
                16.,
                false,
                DIM,
            );
        } else if self.data.is_null() {
            if button(
                &mut pane,
                area(content.left() + 32., content.top() + 24., 155., 42.),
                "again",
                "Réessayer",
                REFRESH,
                false,
            ) {
                self.refresh();
            }
        } else {
            let data = self.data.clone();
            let detail = self
                .discover_detail
                .as_ref()
                .and_then(|id| rows(&data["items"]).iter().find(|m| m["id"] == *id));
            let mut scroll = self.result_scroll();
            if (self.view.mode == "home" && std::mem::take(&mut self.scroll_home_to_top))
                || (downloads && std::mem::take(&mut self.extra.reveal_download))
            {
                scroll = scroll.vertical_scroll_offset(0.);
            }
            let output = scroll.show(&mut pane, |ui| {
                if downloads {
                    self.completed_downloads(ui, &data);
                    if self.view.start > 0 || data["next"].is_number() {
                        self.pagination(ui, &data);
                    }
                } else if let Some(item) = detail {
                    self.plex_detail(ui, item);
                } else if self.view.mode == "person" {
                    self.filmography_ui(ui, &data);
                } else if self.view.mode == "children" && data["series"].is_object() {
                    self.series_ui(ui, &data);
                } else if self.view.mode == "recommendations" {
                    self.recommendations_ui(ui, &data);
                } else if self.view.mode == "recommendation" {
                    self.recommendation_detail(ui, &data);
                } else if self.view.mode == "home" {
                    self.home_ui(ui, &data);
                } else if matches!(self.view.mode, "detail" | "file") {
                    self.feature(ui, &data, true);
                } else {
                    self.grid_ui(ui, &data);
                }
            });
            if let Some(top) = trail
                && output.state.offset.y > 120.
                && button(ui, top, "to-top", "Haut de page", "\u{E74A}", false)
            {
                scroll_area::State::default().store(ui.ctx(), output.id);
                ui.ctx().request_repaint();
            }
        }
        self.notifications(ui, stage);
    }

    fn settings_ui(&mut self, ui: &mut Ui, r: Rect) {
        ScrollArea::vertical()
            .id_salt("settings")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                Frame::NONE.inner_margin(Margin::same(30)).show(ui, |ui| {
                    ui.set_width((r.width() - 72.).min(700.));
                    self.preferences(ui);
                });
            });
    }

    fn preferences(&mut self, ui: &mut Ui) {
        ui.spacing_mut().interact_size.y = 25.;
        ui.style_mut()
            .text_styles
            .insert(TextStyle::Button, font(15., false));
        ui.style_mut().visuals.widgets.inactive.weak_bg_fill = PANEL;
        ui.label(RichText::new("Réglages").font(font(34., true)));
        ui.add_space(12.);
        let heading = |ui: &mut Ui, text: &str| {
            ui.label(RichText::new(text).font(font(16., true)).color(FG));
        };
        if !self.extra.local {
            heading(ui, "Autres vues");
            ui.horizontal_wrapped(|ui| {
                for (mode, name, visible) in [
                    ("playlists", "Listes de lecture", true),
                    ("tv", "TV en direct", true),
                    (
                        "sessions",
                        "Activité",
                        self.server.as_ref().is_some_and(|s| s.owned),
                    ),
                    ("resume", "Reprendre", true),
                ] {
                    if visible
                        && ui
                            .add(Button::new(name).min_size(vec2(115., 36.)).corner_radius(8))
                            .clicked()
                    {
                        self.open(View::new(mode, name), true);
                    }
                }
            });
            ui.add_space(16.);
        }
        heading(ui, "Lecture");
        let mut hw = !self.settings.software_decoding;
        let mut dialogue_stereo = !self.settings.native_audio;
        let mut changed = false;
        for (setting, text) in [
            (&mut hw, "Décodage matériel si disponible"),
            (&mut self.settings.fullscreen, "Ouvrir en plein écran"),
            (
                &mut self.settings.skip_intro,
                "Passer les introductions signalées par Plex en lecture directe",
            ),
            (
                &mut self.settings.original_audio,
                "Privilégier la version originale au lieu du français",
            ),
            (
                &mut self.settings.no_subtitles,
                "Désactiver les sous-titres au démarrage",
            ),
        ] {
            changed |= ui.checkbox(setting, text).changed();
        }
        self.settings.software_decoding = !hw;
        ui.add_space(14.);
        heading(ui, "Son");
        changed |= ui
            .checkbox(&mut dialogue_stereo, "Stéréo avec dialogues renforcés")
            .changed();
        self.settings.native_audio = !dialogue_stereo;
        ui.label(
            RichText::new(
                "Sur les pistes 5.1 et 7.1, les voix du canal central passent à gauche et à droite. Décochez cette option pour utiliser les enceintes de votre home cinéma.",
            )
            .color(DIM),
        );
        ui.add_space(14.);
        heading(ui, "Mémoire");
        changed |= ui
            .checkbox(
                &mut self.settings.small_cache,
                "Réduire les mémoires tampons",
            )
            .changed();
        let ahead = crate::player::ReadAhead::distant(self.settings.small_cache);
        let cache = if self.settings.small_cache { 16 } else { 32 };
        let used = format!("{:.1}", self.art.size_mib()).replace('.', ",");
        let info = format!(
            "À distance, le lecteur peut prendre jusqu’à {} s d’avance dans la limite de {} Mio. Affiches : {used} Mio utilisés sur {cache} Mio.",
            ahead.seconds, ahead.mib
        );
        ui.label(RichText::new(info).color(DIM));
        let hint = if self.settings.small_cache {
            "En cas de coupures, décochez cette option pour augmenter la réserve dès la prochaine lecture."
        } else {
            "Si les coupures persistent, essayez un débit plus faible sur la fiche du titre."
        };
        ui.label(RichText::new(hint).size(14.).color(DIM));
        if changed {
            let result = serde_json::to_vec_pretty(&self.settings)
                .map_err(std::io::Error::other)
                .and_then(|bytes| std::fs::write(&self.prefs, bytes));
            if result.is_err() {
                self.error = "Impossible d’enregistrer les réglages.".into();
            }
        }
        ui.add_space(14.);
        heading(ui, "Windows");
        self.windows.preferences(ui);
        ui.add_space(14.);
        heading(ui, "Compte et serveur");
        if self.server.is_some() && !self.extra.local {
            let mut enabled = self.info["serverRemembered"] == true;
            if ui
                .add_enabled(
                    !self.busy,
                    Checkbox::new(&mut enabled, "Ouvrir ce serveur au démarrage"),
                )
                .changed()
            {
                self.set_server_preference(enabled);
            }
        }
        if self.info["profileRemembered"] == true {
            ui.label(RichText::new(
                "Connexion automatique activée. Pour redemander le PIN, choisissez « Changer de profil ».",
            ).color(DIM));
        }
        ui.add_enabled_ui(self.playing.is_empty(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (text, job) in [
                    ("Changer de profil", Job::Profiles),
                    ("Changer de serveur", Job::Servers),
                    ("Déconnexion", Job::Logout),
                ] {
                    let b = Button::new(text).min_size(vec2(141., 36.)).corner_radius(8);
                    if self.extra.local && !matches!(job, Job::Logout) {
                        continue;
                    }
                    if ui.add(b).clicked() {
                        if matches!(job, Job::Logout) && let Some(root)=self.extra.root.clone(){
                            if self.extra.editing || self.extra.downloads.busy() {
                                self.error="Terminez les opérations et les téléchargements avant de vous déconnecter.".into();
                            } else {
                                self.submit(Job::InspectCopies(root,self.serial));
                            }
                        } else {self.leave(job);}
                    }
                }
            });
        });
        if !self.playing.is_empty() {
            ui.label("Arrêtez la lecture pour changer de profil ou de serveur.");
        }
        let download_note = if self.extra.local {
            "Seules les copies et positions de lecture locales sont utilisées."
        } else if self.info["profileProtected"] == true && self.extra.root.is_some() {
            "Ce profil exige une vérification en ligne. Les nouveaux médias sont protégés par votre compte Windows. Les anciens restent en clair."
        } else if self.extra.root.is_some() {
            "Les nouvelles copies sont protégées par votre compte Windows. Les anciennes restent en clair. La déconnexion permet de choisir les copies à conserver."
        } else {
            self.download_problem()
        };
        ui.label(RichText::new(download_note).size(14.).color(DIM));
        ui.add_space(16.);
        let keys = "Espace   Pause     •     F   Plein écran     •     J   Sous-titres     •     Q   Arrêt";
        ui.label(RichText::new(keys).color(DIM).size(14.));
        let version = concat!(
            "RustFlix ",
            env!("CARGO_PKG_VERSION"),
            "   ·   Client natif Windows"
        );
        ui.label(RichText::new(version).color(DIM).size(13.));
        ui.add_space(8.);
        let id = ui.make_persistent_id("luma_update");
        let pending = ui.data(|d| d.get_temp::<bool>(id));
        if ui
            .add_enabled(
                pending != Some(true),
                Button::new(if pending == Some(true) {
                    "Vérification…"
                } else {
                    "Mettre à jour"
                })
                .min_size(vec2(160., 36.))
                .corner_radius(6),
            )
            .clicked()
        {
            ui.data_mut(|d| d.insert_temp(id, true));
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                let opened = check_luma_updates();
                ctx.data_mut(|d| {
                    if opened {
                        d.remove::<bool>(id);
                    } else {
                        d.insert_temp(id, false);
                    }
                });
                ctx.request_repaint();
            });
        }
        if pending == Some(false) {
            ui.label("Assistant indisponible. Installez RustApps ou téléchargez la mise à jour.");
            ui.hyperlink_to(
                "Télécharger RustFlix",
                "https://github.com/devnsanchez/RustFlix/releases/latest",
            );
        }
    }

    pub(super) fn start_queue(&mut self, queue: Queue) {
        if self.extra.protection.is_some() || (self.extra.editing && self.view.mode == "file") {
            self.error = "Attendez la fin de la modification de la copie locale.".to_owned();
            return;
        }
        if !self.playing.is_empty() {
            self.error = "Arrêtez le média en cours avant de lancer une autre lecture.".into();
            return;
        }
        let source = if self.view.mode == "file" {
            self.extra.root.clone().map(Source::Files)
        } else {
            self.server.clone().map(Source::Remote)
        };
        let Some(source) = source else { return };
        let Some(first) = queue.first() else { return };
        self.error.clear();
        self.playing = first.title.clone();
        let options = PlaybackOptions {
            download_available: self.extra.root.is_some()
                && self.server.as_ref().is_some_and(Server::can_download),
            ..self.settings.clone()
        };
        if let Some(surface) = &options.surface {
            surface.begin(options.fullscreen);
        }
        self.api.play(source, queue, options);
    }

    fn feature(&mut self, ui: &mut Ui, m: &Value, details: bool) {
        let width = ui.available_width();
        let height = if details {
            400.
        } else {
            (width * 0.39)
                .min(ui.ctx().screen_rect().height() * 0.52)
                .clamp(280., 490.)
        };
        let (r, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if ui.is_rect_visible(r) {
            let left = r.left() + (width * 0.042).clamp(30., 76.);
            let separate_actions = details && width < 1040.;
            let text = if details {
                self.detail_art(ui, r, m, if separate_actions { 96. } else { 0. })
                    .text
            } else {
                let path = ["art", "still"]
                    .iter()
                    .map(|k| value(m, k))
                    .find(|path| !path.is_empty() && *path != value(m, "thumb"));
                let frame = r.with_min_x(r.left() + width * 0.2);
                if let Some(tex) = path.and_then(|p| {
                    self.art.backdrop(
                        self.server.as_ref(),
                        p,
                        frame.width() * ui.ctx().pixels_per_point(),
                    )
                }) {
                    paint_texture(ui, frame, &tex, 0);
                    fade(ui, r);
                } else {
                    self.backdrop(ui, r);
                }
                area(
                    left,
                    r.top(),
                    (width * 0.58).max(368.).min(width - 40.),
                    height,
                )
            };
            let offset = num(m, "offset");
            let resume = offset > 0 && offset < num(m, "duration");
            let x = text.left();
            let y = r.top() + height * 0.12;
            let name = if value(m, "kind") == "episode" && !value(m, "show").is_empty() {
                value(m, "show")
            } else {
                value(m, "title")
            };
            let text_width = text.width();
            let size = (width * 0.050).clamp(32., 66.).min(height * 0.15);
            label(
                ui,
                pos2(x, y),
                if resume {
                    "REPRENDRE LA LECTURE"
                } else if details {
                    "Dans ma bibliothèque"
                } else {
                    "À découvrir"
                },
                12.,
                true,
                ACCENT,
            );
            clipped(
                ui,
                area(x, y + 15., text_width, size * 1.35),
                name,
                size,
                true,
                FG,
                1,
            );
            let mut tags = vec![subtitle(m)];
            if num(m, "duration") > 0 {
                tags.push(clock(num(m, "duration")));
            }
            if value(m, "kind") == "episode" {
                tags.push(value(m, "title").to_owned());
            }
            if !value(m, "genres").is_empty() {
                tags.push(value(m, "genres").to_owned());
            }
            let info_y = y + size * 1.4 + 21.;
            clipped(
                ui,
                area(x, info_y, text_width, 24.),
                &tags
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join("   ·   "),
                15.,
                true,
                PALE,
                1,
            );
            let buttons = r.bottom() - if details { 78. } else { 82. };
            if resume && !details {
                progress_track(
                    ui,
                    area(x, buttons + 61., text_width.min(345.), 4.),
                    offset as f32 / num(m, "duration") as f32,
                    HOVER,
                );
            }
            clipped(
                ui,
                area(
                    x,
                    info_y + 35.,
                    text_width.min(568.),
                    buttons - info_y - 43.,
                ),
                value(m, "summary"),
                16.,
                false,
                PALE,
                if height < 350. { 2 } else { 3 },
            );
            if !details && m["kind"] == "show" {
                if button(
                    ui,
                    area(x, buttons, 208., 48.),
                    "show-seasons",
                    "Voir les saisons",
                    LIST,
                    true,
                ) {
                    self.open(next_view(m), true);
                }
                return;
            }
            let text = if resume {
                format!("Reprendre à {}", clock(offset))
            } else {
                "Lecture".to_string()
            };
            let season_link = m["kind"] == "episode"
                && self.view.mode != "file"
                && !value(m, "seasonId").is_empty();
            let x = if separate_actions { left } else { x };
            let bw = if resume {
                if width < 680. && (season_link || details) {
                    200.
                } else {
                    240.
                }
            } else {
                155.
            };
            if button(
                ui,
                area(x, buttons, bw, 48.),
                if details { "play" } else { "resume-first" },
                &text,
                PLAY,
                true,
            ) {
                self.launch(m, false);
            }
            let mut action_x = x + bw + 12.;
            if details && resume {
                if button(
                    ui,
                    area(action_x, buttons, 178., 48.),
                    "restart",
                    "Depuis le début",
                    REFRESH,
                    false,
                ) {
                    self.launch(m, true);
                }
                action_x += 190.;
            } else if !details {
                if button(
                    ui,
                    area(action_x, buttons, 126., 48.),
                    "details",
                    "Détails",
                    NEXT,
                    false,
                ) {
                    self.open(next_view(m), true);
                }
                action_x += 138.;
            }
            if season_link
                && button(
                    ui,
                    area(action_x, buttons, 163., 48.),
                    if details { "season" } else { "resume-season" },
                    "Voir la saison",
                    LIST,
                    false,
                )
            {
                self.open(season_view(m), true);
            }
            if details && m["kind"] == "movie" {
                let width = (r.right() - action_x - 20.).min(232.);
                self.watchlist_button(ui, area(action_x, buttons, width, 48.));
            }
        }
        if details {
            Frame::NONE.inner_margin(Margin::same(30)).show(ui, |ui| {
                self.detail_tools(ui, m);
                ui.add_space(10.);
                ui.set_max_width(ui.available_width().min(860.));
                let tagline = value(m, "tagline");
                if !tagline.is_empty() {
                    ui.label(RichText::new(tagline).font(font(20., true)).color(FG));
                } else if !value(m, "summary").is_empty() {
                    ui.label(RichText::new("Synopsis").font(font(22., true)));
                }
                if !m["facts"].is_array() && m["rating"].as_f64().unwrap_or(0.) > 0. {
                    ui.label(
                        RichText::new(format!(
                            "Note  {:.1} / 10",
                            m["rating"].as_f64().unwrap_or(0.)
                        ))
                        .color(PALE),
                    );
                }
                ui.label(RichText::new(value(m, "summary")).color(PALE).size(17.));
                if m["watched"] == true {
                    ui.label(RichText::new("Déjà vu").color(DIM));
                }
            });
            if self.view.mode == "detail" {
                self.credits_ui(ui, m);
            }
        }
    }
    fn resume_banner(&mut self, ui: &mut Ui, m: &Value, half: bool) {
        let width = ui.available_width();
        let stacked = half || width < 500.;
        let height = if half {
            // Match the height of the adjacent poster shelf.
            let (_, cw) = card_dimensions(width, Some(Block::RecentMovies));
            49. + ui.spacing().item_spacing.y + cw * 1.47 + 62.
        } else if stacked {
            276.
        } else {
            135.
        };
        let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
        if !ui.is_rect_visible(row) {
            return;
        }
        let banner = row.shrink2(vec2(28., 4.));
        ui.painter().rect_filled(banner, 12, BAR);
        let frame = area(
            banner.left() + 9.,
            banner.top() + 9.,
            if stacked {
                banner.width() - 18.
            } else {
                (width - 400.).min(174.)
            },
            banner.height() - if stacked { 126. } else { 18. },
        );
        let image = ["still", "art", "thumb"]
            .iter()
            .map(|k| value(m, k))
            .find(|k| !k.is_empty())
            .unwrap_or_default();
        if let Some(tex) = self.art.get(self.server.as_ref(), image, false) {
            paint_texture(ui, frame, &tex, 8);
        } else {
            self.backdrop(ui, frame);
        }
        progress(ui, frame, m);
        let x = if stacked {
            banner.left()
        } else {
            frame.right()
        } + 18.;
        let space = banner.right() - x - 20.;
        let y = banner.bottom() - 107.;
        let resume = in_progress(m);
        let heading = if resume {
            "En cours"
        } else if m["kind"] == "episode" {
            "À suivre"
        } else {
            "À découvrir"
        };
        label(ui, pos2(x, y), heading, 12., true, ACCENT);
        clipped(
            ui,
            area(x, y + 9., space, 36.),
            &crate::queue::format_title(m, true),
            22.,
            true,
            FG,
            1,
        );
        let offset = num(m, "offset");
        let text = if resume {
            format!("Reprendre à {}", clock(offset))
        } else {
            "Lecture".to_string()
        };
        let top = banner.bottom() - 51.;
        if button(
            ui,
            area(x, top, 195., 37.),
            "resume-first",
            &text,
            PLAY,
            true,
        ) {
            self.launch(m, false);
        }
        let compact = space < 362.;
        let info = if compact {
            tool(ui, area(x + 205., top, 37., 37.), "Détails", NEXT)
        } else {
            button(
                ui,
                area(x + 205., top, 110., 37.),
                "resume-info",
                "Détails",
                NEXT,
                false,
            )
        };
        if info {
            self.open(next_view(m), true);
        }
        if m["kind"] == "episode" && !value(m, "seasonId").is_empty() {
            let season = if space >= 470. {
                button(
                    ui,
                    area(x + 325., top, 145., 37.),
                    "resume-season",
                    "Voir la saison",
                    SHOW,
                    false,
                )
            } else {
                let offset = if compact { 252. } else { 325. };
                tool(ui, area(x + offset, top, 37., 37.), "Voir la saison", SHOW)
            };
            if season {
                self.open(season_view(m), true);
            }
        }
    }

    fn home_ui(&mut self, ui: &mut Ui, data: &Value) {
        let width = ui.available_width();
        let available = |b: Block| !b.items(data).is_empty();
        // A new profile has no resume entry. Feature the latest title
        // without inserting an extra block into a customised grid.
        if width >= 700.
            && self.home_grid == HomeGrid::default()
            && !available(Block::Banner)
            && let Some(item) = Block::RecentMovies
                .items(data)
                .first()
                .or_else(|| Block::RecentShows.items(data).first())
        {
            self.feature(ui, item, false);
        }
        let mut lines = self
            .home_grid
            .visible_rows(width >= 900., available)
            .peekable();
        if lines.peek().is_none() {
            ui.add_space(35.);
            ui.horizontal(|ui| {
                ui.add_space(30.);
                ui.label(
                    RichText::new(if rows(&self.info["sections"]).is_empty() {
                        "Aucune bibliothèque accessible pour ce profil."
                    } else {
                        "Aucun ajout récent. Choisissez une bibliothèque dans le menu."
                    })
                    .color(DIM),
                );
            });
        }
        for line in lines {
            if let [Some(block), Some(other)] = line
                && block == other
            {
                self.home_block(ui, data, block, false);
                continue;
            }
            // Each shelf has 30 points of inner padding. Overlap only the
            // margins, leaving a 28-point gutter between the two columns.
            let origin = ui.next_widget_position();
            let half = (width + 32.) / 2.;
            let mut height = 0_f32;
            for (index, cell) in line.into_iter().enumerate() {
                let Some(block) = cell else { continue };
                let x = origin.x + index as f32 * (width - half);
                let bounds = area(x, origin.y, half, ui.available_height());
                let mut child =
                    ui.new_child(UiBuilder::new().id_salt(block.title()).max_rect(bounds));
                self.home_block(&mut child, data, block, true);
                height = height.max(child.min_rect().height());
            }
            ui.allocate_space(vec2(width, height));
        }
    }

    fn home_block(&mut self, ui: &mut Ui, data: &Value, block: Block, half: bool) {
        let items = block.items(data);
        let (mode, index) = match block {
            Block::Banner => {
                if !half && ui.available_width() >= 700. {
                    self.feature(ui, &items[0], false);
                } else {
                    self.resume_banner(ui, &items[0], half);
                }
                return;
            }
            Block::Resume => ("resume", 0),
            Block::RecentMovies => ("recent-movies", 1),
            Block::RecentShows => ("recent-shows", 2),
        };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 49.), Sense::hover());
        let cols = card_dimensions(r.width(), Some(block)).0;
        let start = &mut self.shelf_starts[index];
        let last = items.len().saturating_sub(cols);
        *start = (*start).min(last);
        let mut right = r.right() - 150.;
        if last > 0 {
            let arrow = |ui: &mut Ui, x, forward, enabled| {
                let rect = area(x, r.top() + 5., 36., 36.);
                let mut control =
                    ui.new_child(UiBuilder::new().id_salt((mode, forward)).max_rect(rect));
                if !enabled {
                    control.disable();
                }
                let (glyph, name) = if forward {
                    ("\u{E76C}", "Titres suivants")
                } else {
                    ("\u{E76B}", "Titres précédents")
                };
                let response = button_response(&mut control, rect, "arrow", "", glyph, false);
                response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, enabled, name));
                response.on_hover_text(name).clicked()
            };
            if arrow(ui, right - 80., false, *start > 0) {
                *start = shelf_step(*start, cols, items.len(), false);
            }
            if arrow(ui, right - 36., true, *start < last) {
                *start = shelf_step(*start, cols, items.len(), true);
            }
            right -= 88.;
            if r.width() >= 640. {
                ui.painter().text(
                    pos2(right - 6., r.center().y),
                    Align2::RIGHT_CENTER,
                    format!("{}–{} sur {}", *start + 1, *start + cols, items.len()),
                    font(13., false),
                    DIM,
                );
                right -= 112.;
            }
        }
        let title_rect = area(r.left() + 30., r.top(), right - r.left() - 32., r.height());
        let heading = hit(ui, title_rect, ("shelf", mode));
        heading.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, block.title()));
        let short = title_rect.width() < 246.;
        clipped(
            ui,
            title_rect,
            match block {
                Block::Resume if short => "En cours",
                Block::RecentMovies if short => "Films récents",
                Block::RecentShows if short => "Séries récentes",
                _ => block.title(),
            },
            if half || short { 16. } else { 20. },
            true,
            if heading.hovered() || heading.has_focus() {
                ACCENT
            } else {
                FG
            },
            1,
        );
        if button(
            ui,
            area(r.right() - 142., r.top() + 5., 114., 36.),
            mode,
            "Tout voir",
            NEXT,
            false,
        ) || heading.on_hover_text(block.title()).clicked()
        {
            self.open(View::new(mode, block.title()), true);
        }
        self.cards(ui, &items[self.shelf_starts[index]..], Some(block));
        ui.add_space(12.);
    }
    fn result_scroll(&self) -> ScrollArea {
        ScrollArea::vertical()
            .id_salt((
                "results",
                self.view.mode,
                &self.view.id,
                &self.view.term,
                self.view.start,
                &self.discover_detail,
            ))
            .auto_shrink([false, false])
    }

    fn season_heading(&mut self, ui: &mut Ui, data: &Value, summary: SeasonSummary) {
        let highlighted = summary.highlighted();
        let items = rows(&data["items"]);
        // A temporary transfer/error banner must not shift a scrolled season.
        let compact = ui.available_width() < 790. || ui.ctx().screen_rect().height() < 640.;
        let height = if compact { 156. } else { 216. };
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        if !ui.is_rect_visible(r) {
            return;
        }
        let item = &items[highlighted.unwrap_or(0)];
        let text = self.detail_art(ui, r, item, 0.).text;
        let x = text.left();
        let text_width = text.width().min(660.);
        let y = r.top() + if compact { 14. } else { 22. };
        let progress = summary.status(items.len());
        let has_episode = highlighted.is_some() && !value(item, "title").trim().is_empty();
        let (context, title) = if has_episode {
            (self.view.title.as_str(), value(item, "title"))
        } else {
            (progress.as_str(), self.view.title.as_str())
        };
        clipped(
            ui,
            area(x, y, text_width, 20.),
            context,
            14.,
            true,
            ACCENT,
            1,
        );
        clipped(
            ui,
            area(x, y + 21., text_width, if compact { 32. } else { 48. }),
            title,
            if compact { 23. } else { 34. },
            true,
            FG,
            1,
        );
        let track_y = y + if compact { 63. } else { 81. };
        if summary.resume.is_some() {
            let offset = num(item, "offset");
            let duration = num(item, "duration");
            let track = area(
                x,
                track_y,
                (text_width - 175.).clamp(96., 270.),
                PROGRESS_HEIGHT,
            );
            progress_track(ui, track, offset as f32 / duration as f32, LINE);
            clipped(
                ui,
                area(
                    track.right() + 12.,
                    track.center().y - 11.,
                    text_width - track.width() - 12.,
                    22.,
                ),
                &format!("{} / {}", clock(offset), clock(duration)),
                14.,
                true,
                FG,
                1,
            );
        } else if has_episode {
            label(ui, pos2(x, track_y + 2.), &progress, 14., false, PALE);
        }
        if !compact {
            clipped(
                ui,
                area(
                    x,
                    y + if highlighted.is_some() { 95. } else { 79. },
                    text_width,
                    40.,
                ),
                value(item, "summary"),
                14.,
                false,
                FG,
                if highlighted.is_some() { 1 } else { 2 },
            );
        }
        let action_y = r.bottom() - 56.;
        if let Some(i) = highlighted {
            let n = item["episode"].as_u64().unwrap_or(i as u64 + 1);
            let text = if summary.resume.is_some() {
                format!("Reprendre l’épisode {n}")
            } else {
                format!("Lire l’épisode {n}")
            };
            if button(
                ui,
                area(x, action_y, 220., 38.),
                "resume-season",
                &text,
                PLAY,
                true,
            ) {
                self.start_queue(Queue::from_season(&self.view, data, item));
            }
        }
        if let Some(index) = summary.show {
            let item = &items[index];
            let show_id = value(item, "showId");
            let show = value(item, "show");
            let b = area(
                x + if highlighted.is_some() { 232. } else { 0. },
                action_y,
                166.,
                38.,
            );
            if button(ui, b, "seasons", "Autres saisons", SHOW, false) {
                let name = if show.is_empty() { "Saisons" } else { show };
                self.open(View::new("children", name).with_id(show_id), true);
            }
        }
    }

    fn episode_rows(&mut self, ui: &mut Ui, data: &Value, current: Option<usize>) {
        // Retain a single scrollbar for the whole season, laying out only visible rows.
        const STEP: f32 = 104.;
        let items = rows(&data["items"]);
        let (list, _) = ui.allocate_exact_size(
            vec2(ui.available_width(), items.len() as f32 * STEP),
            Sense::hover(),
        );
        let visible = |y: f32| ((y - list.top()) / STEP).max(0.) as usize;
        let first = visible(ui.clip_rect().top());
        let end = visible(ui.clip_rect().bottom()).saturating_add(1);
        for (i, m) in items.iter().enumerate().take(end).skip(first) {
            let row = area(
                list.left() + 30.,
                list.top() + i as f32 * STEP,
                list.width() - 60.,
                STEP - 6.,
            );
            let compact = row.width() < 500.;
            let play_width = if compact { 92. } else { 129. };
            let play = area(
                row.right() - play_width - 12.,
                row.center().y - 20.,
                play_width,
                40.,
            );
            let mut details = row;
            let download = area(play.left() - 48., play.top(), 40., 40.);
            details.max.x = download.left() - 6.;
            if current == Some(i) {
                selection(ui, row, false);
            } else if ui.rect_contains_pointer(row) {
                ui.painter().rect_filled(row, 6, HOVER);
            }
            // A child scope here would add spacing after the virtual list for
            // every visible row and change the scroll range while scrolling.
            if tool_with_id(
                ui,
                download,
                "Télécharger l’épisode",
                DOWNLOAD,
                ("episode-download", i),
            ) {
                self.download_title(m.clone());
            }
            let open = hit(ui, details, ("episode", i)).on_hover_ui(|ui| {
                ui.label(format!("Voir la fiche · {}", title(m)));
            });
            open.widget_info(|| WidgetInfo::labeled(WidgetType::Button, ui.is_enabled(), title(m)));
            let over = open.hovered() || open.has_focus();
            let width = (row.width() * 0.20).min(136.);
            let thumb = Rect::from_center_size(
                row.left_center() + vec2(10. + width * 0.5, 0.),
                vec2(width, width * 9. / 16.),
            );
            if let Some(tex) = self.art.get(self.server.as_ref(), value(m, "still"), false) {
                paint_texture(ui, thumb, &tex, 7);
            } else {
                ui.painter().rect_filled(thumb, 7, PANEL);
                icon(ui, thumb.center(), SHOW, 24., DIM);
            }
            progress(ui, thumb, m);

            let resume = in_progress(m);
            let labels = self.season_cache.labels(i, m, compact);
            let x = thumb.right() + 18.;
            let line = |y, h| area(x, row.top() + y, details.right() - x - 8., h);
            clipped(
                ui,
                line(9., 22.),
                &labels.meta,
                13.,
                resume,
                if resume { ACCENT } else { DIM },
                1,
            );
            clipped(
                ui,
                line(32., 26.),
                value(m, "title"),
                16.,
                true,
                if over { ACCENT } else { FG },
                1,
            );
            let extra = if compact && !labels.clock.is_empty() {
                labels.clock.as_str()
            } else {
                value(m, "summary")
            };
            clipped(ui, line(61., 24.), extra, 14., false, DIM, 1);
            if button(
                ui,
                play,
                &labels.play_id,
                if resume { "Reprendre" } else { "Lire" },
                if compact { "" } else { PLAY },
                current == Some(i),
            ) {
                self.start_queue(Queue::from_season(&self.view, data, m));
            } else if open.clicked() {
                self.open(next_view(m), true);
            }
        }
    }

    fn grid_ui(&mut self, ui: &mut Ui, data: &Arc<Value>) {
        let items = rows(&data["items"]);
        let season = self.view.mode == "season" && !items.is_empty();
        let (current, playable, watched) = if season {
            let summary = self.season_cache.get(data, &self.view);
            self.season_heading(ui, data, summary);
            (summary.highlighted(), summary.playable, summary.watched)
        } else {
            (None, Queue::offered(&self.view, items), 0)
        };
        let stacked = season && ui.available_width() < 780.;
        let height = if stacked { 109. } else { 69. };
        let (top, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let mut header = top.shrink2(vec2(28., 2.));
        let play_y = top.top() + if stacked { 59. } else { 14. };
        if self.view.mode == "children" && !matches!(self.membership, Membership::Hidden) {
            let toggle = area(top.right() - 260., play_y, 232., 42.);
            header.max.x = toggle.left() - 12.;
            self.watchlist_button(ui, toggle);
        }
        if playable {
            header.max.x -= 214.;
            if items.len() > 1 {
                header.max.x -= 166.;
                if button(
                    ui,
                    area(top.right() - 390., play_y, 156., 42.),
                    "shuffle",
                    if self.view.start == 0 && data["next"].is_null() {
                        "Lecture aléatoire"
                    } else {
                        "Mélanger la page"
                    },
                    "",
                    false,
                ) {
                    self.start_queue(Queue::shuffled_page(&self.view, data));
                }
            }
            if button(
                ui,
                area(top.right() - 224., play_y, 190., 42.),
                "queue",
                if self.view.start > 0 {
                    "Lire à partir d’ici"
                } else {
                    "Tout lire"
                },
                PLAY,
                current.is_none(),
            ) {
                self.start_queue(Queue::page(&self.view, data));
            }
        }
        if season {
            let right = top.right()
                - if stacked {
                    34.
                } else if items.len() > 1 {
                    400.
                } else {
                    234.
                };
            let download = area(
                right - 205.,
                top.top() + if stacked { 7. } else { 14. },
                205.,
                42.,
            );
            header.max.x = download.left() - 10.;
            if stacked {
                header.max.y = top.top() + 54.;
            }
            if button(
                ui,
                download,
                "download-season",
                "Télécharger la saison",
                DOWNLOAD,
                false,
            ) && let Err(error) = self.enqueue_season(&self.view.id.clone())
            {
                self.error = error;
            }
            let total = items.len();
            let label = if total == 1 {
                "1 épisode".to_owned()
            } else if watched > 0 && current.is_some() && header.width() > 195. {
                let suffix = if watched == 1 { "vu" } else { "vus" };
                format!("{total} épisodes   ·   {watched} {suffix}")
            } else {
                format!("{total} épisodes")
            };
            clipped(ui, header, &label, 16., true, FG, 1);
            self.episode_rows(ui, data, current);
            return;
        }
        if self.view.mode == "watchlist" {
            let count = num(data, "total");
            let name = if count > 1 { "titres" } else { "titre" };
            ui.painter().text(
                header.right_center(),
                Align2::RIGHT_CENTER,
                format!("{count} {name}"),
                font(14., false),
                DIM,
            );
            header.max.x -= 120.;
            if num(data, "skipped") > 0 {
                let (line, _) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 38.), Sense::hover());
                clipped(
                    ui,
                    line.shrink2(vec2(30., 0.)),
                    "Certains titres n’ont pas d’identifiant Plex compatible.",
                    14.,
                    false,
                    PALE,
                    1,
                );
            }
        }
        if matches!(self.view.mode, "discover" | "search") {
            let switch = area(top.right() - 208., play_y, 180., 40.);
            header.max.x = switch.left() - 12.;
            let global = self.view.mode == "discover";
            if button(
                ui,
                switch,
                "switch-scope",
                if global { "Mon serveur" } else { "Tout Plex" },
                if global { SERVER } else { SEARCH },
                false,
            ) {
                self.search_server = global;
                if self.search.trim().is_empty() {
                    self.search.clone_from(&self.view.term);
                }
                self.submit_search();
                return;
            }
            let source = if global { "Tout Plex" } else { "Mon serveur" };
            clipped(
                ui,
                header,
                &format!("{source}   /   « {} »", self.view.term),
                25.,
                true,
                FG,
                1,
            );
        } else {
            clipped(ui, header, &self.view.title, 26., true, FG, 1);
        }
        if self.view.mode == "children" && data["seriesPending"].is_boolean() {
            ui.indent("series-state", |ui| {
                if data["seriesPending"] == true {
                    ui.label(RichText::new("Chargement de la fiche de la série…").color(DIM));
                } else {
                    ui.horizontal_wrapped(|ui| {
                        ui.label("Fiche de série indisponible.");
                        if ui.link("Réessayer").clicked() {
                            self.load_series();
                        }
                    });
                }
            });
        }
        if matches!(self.view.mode, "playlist" | "choose-list") {
            self.list_tools(ui);
        }
        if self.view.mode == "section" {
            let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), 53.), Sense::hover());
            let mut x = line.left() + 30.;
            for (id, name, w) in [
                ("title", "Titre", 66.),
                ("recent", "Récents", 84.),
                ("rating", "Note", 64.),
                ("unwatched", "Non vus", 90.),
            ] {
                let tab = area(x, line.top(), w, 34.);
                let response = hit(ui, tab, id);
                let active = self.view.term == id;
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::SelectableLabel, ui.is_enabled(), active, name)
                });
                if active {
                    selection(ui, tab, true);
                } else if response.hovered() {
                    ui.painter().rect_filled(tab, 6, HOVER);
                }
                ui.painter().text(
                    tab.center(),
                    Align2::CENTER_CENTER,
                    name,
                    font(14., active),
                    if active || response.hovered() {
                        FG
                    } else {
                        DIM
                    },
                );
                if response.clicked() {
                    self.view.term = id.to_owned();
                    self.view.start = 0;
                    self.refresh();
                }
                x += w + 7.;
            }
            if self.server.as_ref().is_some_and(|s| s.owned)
                && tool(
                    ui,
                    area(line.right() - 64., line.top(), 36., 34.),
                    "Analyser cette bibliothèque sur le serveur",
                    REFRESH,
                )
            {
                self.extra.confirm = Some(extras::Confirm::Scan(self.view.id.clone()));
            }
            if button(
                ui,
                area(x, line.top(), 128., 34.),
                "collections",
                "Collections",
                "",
                false,
            ) {
                self.open(
                    View::new("collections", "Collections").with_id(&self.view.id),
                    true,
                );
            }
        }
        if matches!(
            self.view.mode,
            "tv" | "channels" | "guide" | "sessions" | "history" | "choose-list" | "playlist"
        ) {
            self.extra_rows(ui, items);
        } else if items.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 70.), Sense::hover());
            label(
                ui,
                r.left_center() + vec2(30., 0.),
                if self.view.mode == "watchlist" && num(data, "total") == 0 {
                    "Votre Watchlist est vide. Cherchez un film ou une série dans « Tout Plex »."
                } else if self.view.mode == "discover"
                    && (self.view.start > 0 || data["next"].is_number())
                {
                    "Aucun autre titre sur cette page."
                } else if self.view.mode == "discover" {
                    "Aucun titre trouvé dans Plex. Essayez le titre original du film ou de la série."
                } else {
                    "Aucun résultat pour cette sélection."
                },
                17.,
                false,
                DIM,
            );
        } else {
            self.cards(ui, items, None);
        }
        self.pagination(ui, data);
    }

    pub(super) fn pagination(&mut self, ui: &mut Ui, data: &Value) {
        let items = rows(&data["items"]);
        let (foot, _) = ui.allocate_exact_size(vec2(ui.available_width(), 86.), Sense::hover());
        let next = data["next"].as_u64().and_then(|v| u32::try_from(v).ok());
        if self.view.start > 0
            && button(
                ui,
                area(foot.left() + 30., foot.top() + 16., 154., 40.),
                "prev",
                "Précédent",
                BACK,
                false,
            )
        {
            self.view.start = self.view.start.saturating_sub(crate::library::PAGE_SIZE);
            self.refresh();
        }
        if let Some(next) = next
            && button(
                ui,
                area(foot.right() - 175., foot.top() + 16., 145., 40.),
                "next",
                "Suivant",
                NEXT,
                false,
            )
        {
            self.view.start = next;
            self.refresh();
        }
        if self.view.mode == "discover" {
            if self.view.start > 0 || next.is_some() {
                ui.painter().text(
                    foot.center() - vec2(0., 7.),
                    Align2::CENTER_CENTER,
                    format!("Page {}", 1 + self.view.start / crate::library::PAGE_SIZE),
                    font(14., false),
                    DIM,
                );
            }
        } else if !items.is_empty() {
            ui.painter().text(
                foot.center() - vec2(0., 7.),
                Align2::CENTER_CENTER,
                format!(
                    "{} – {}   /   {}",
                    self.view.start + 1,
                    self.view.start as usize + items.len(),
                    if self.view.mode == "recent-shows" && next.is_some() {
                        format!("{}+", num(data, "total"))
                    } else {
                        num(data, "total").to_string()
                    }
                ),
                font(14., false),
                DIM,
            );
        }
    }
    pub(super) fn cards(&mut self, ui: &mut Ui, items: &[Value], shelf: Option<Block>) {
        let width = ui.available_width();
        let one_row = shelf.is_some();
        let wide = shelf == Some(Block::Resume);
        let (cols, cw) = card_dimensions(width, shelf);
        let square = !one_row
            && items
                .iter()
                .all(|m| matches!(value(m, "kind"), "artist" | "album" | "track" | "playlist"));
        let ch = if wide {
            cw * 9. / 16.
        } else if square {
            cw
        } else {
            cw * 1.47
        };
        let discover = self.view.mode == "discover";
        let plex = self.view.mode == "watchlist" || discover;
        for chunk in items
            .chunks(cols)
            .take(if one_row { 1 } else { usize::MAX })
        {
            let footer = if plex { 102. } else { 62. };
            let (row, response) = ui.allocate_exact_size(vec2(width, ch + footer), Sense::hover());
            if !ui.is_rect_visible(row) {
                continue;
            }
            for (i, m) in chunk.iter().enumerate() {
                let r = area(
                    row.left() + 30. + i as f32 * (cw + CARD_GAP),
                    row.top(),
                    cw,
                    ch,
                );
                if !ui.is_rect_visible(r.with_max_y(r.bottom() + footer)) {
                    continue;
                }
                let click = ui
                    .interact(
                        area(r.left(), r.top(), cw, ch + 54.),
                        response.id.with(i),
                        Sense::click(),
                    )
                    .on_hover_cursor(CursorIcon::PointingHand);
                let action = card_action(value(m, "kind"), plex);
                click.widget_info(|| {
                    WidgetInfo::labeled(
                        WidgetType::Button,
                        ui.is_enabled(),
                        format!("{action} · {}", title(m)),
                    )
                });
                ui.painter().rect_filled(r, 5, PANEL);
                let path = if wide {
                    ["still", "art", "thumb"]
                        .iter()
                        .map(|k| value(m, k))
                        .find(|p| !p.is_empty())
                        .unwrap_or_default()
                } else {
                    value(m, "thumb")
                };
                if let Some(tex) = self.art.get(self.server.as_ref(), path, false) {
                    paint_texture(ui, r, &tex, 5);
                } else {
                    icon(
                        ui,
                        r.center() - vec2(0., 16.),
                        media_icon(value(m, "kind")),
                        30.,
                        DIM,
                    );
                    ui.painter()
                        .with_clip_rect(r.shrink(5.).intersect(ui.clip_rect()))
                        .text(
                            r.center() + vec2(0., 24.),
                            Align2::CENTER_CENTER,
                            value(m, "title"),
                            font(13., true),
                            DIM,
                        );
                }
                progress(ui, r, m);
                let over = click.hovered() || click.has_focus();
                if over {
                    poster_action(ui, r, action, click.is_pointer_button_down_on());
                }
                clipped(
                    ui,
                    area(r.left(), r.bottom() + 6., cw, 23.),
                    if wide && !value(m, "show").is_empty() {
                        value(m, "show")
                    } else {
                        value(m, "title")
                    },
                    15.,
                    true,
                    if over { ACCENT } else { FG },
                    1,
                );
                clipped(
                    ui,
                    area(r.left(), r.bottom() + 29., cw, 19.),
                    &subtitle(m),
                    13.,
                    false,
                    DIM,
                    1,
                );
                if click
                    .on_hover_ui(|ui| {
                        ui.set_max_width(320.);
                        ui.label(format!("{action} · {}", title(m)));
                    })
                    .clicked()
                {
                    if discover {
                        self.show_discover_item(m);
                    } else if plex {
                        self.open_plex_title(m);
                    } else if m["kind"] == "photo" {
                        self.extra.photo = Some(value(m, "id").to_owned());
                    } else {
                        self.open(next_view(m), true);
                    }
                }
                if plex {
                    self.plex_toggle(ui, area(r.left(), r.bottom() + 55., cw, 35.), m, false);
                }
            }
        }
    }
}

const CARD_GAP: f32 = 16.;

// Keep the final shelf full without losing the previous page boundary.
fn shelf_step(start: usize, cols: usize, count: usize, forward: bool) -> usize {
    let last = count.saturating_sub(cols);
    if forward {
        (start + cols).min(last)
    } else {
        start.saturating_sub(1) / cols * cols
    }
}

fn card_dimensions(width: f32, shelf: Option<Block>) -> (usize, f32) {
    let cols = match shelf {
        Some(Block::Resume) => ((width - 44.) / 245.).round().clamp(2., 7.) as usize,
        Some(_) => ((width - 44.) / 140.).floor().clamp(3., 8.) as usize,
        None => ((width - 44.) / 164.).floor().clamp(3., 10.) as usize,
    };
    (
        cols,
        (width - 60. - CARD_GAP * (cols - 1) as f32) / cols as f32,
    )
}

fn card_action(kind: &str, plex: bool) -> &'static str {
    match kind {
        _ if plex => "Voir la fiche",
        "show" => "Saisons",
        "season" => "Épisodes",
        "artist" => "Albums",
        "album" => "Pistes",
        "photo" | "playlist" | "photoalbum" | "collection" => "Ouvrir",
        _ => "Voir la fiche",
    }
}

pub(super) fn poster_action(ui: &Ui, r: Rect, action: &str, down: bool) {
    ui.painter()
        .rect_stroke(r, 5, Stroke::new(2_f32, FOCUS), StrokeKind::Outside);
    let badge = Rect::from_center_size(
        pos2(r.center().x, r.bottom() - 32.),
        vec2((r.width() - 12.).min(124.), 29.),
    );
    ui.painter()
        .rect_filled(badge, 6, if down { ACCENT } else { BG });
    let color = if down { ON_ACCENT } else { FG };
    ui.painter().text(
        badge.center() - vec2(7., 0.),
        Align2::CENTER_CENTER,
        action,
        font(12., true),
        color,
    );
    icon(
        ui,
        badge.right_center() - vec2(13., 0.),
        "\u{E76C}",
        11.,
        color,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shelves_cover_every_item_and_return_to_the_first_group() {
        for width in [436., 466., 820., 1000., 1280., 1920.] {
            for block in [Block::Resume, Block::RecentMovies, Block::RecentShows] {
                let cols = card_dimensions(width, Some(block)).0;
                for count in 1..=64 {
                    let mut start = 0;
                    while start + cols < count {
                        let next = shelf_step(start, cols, count, true);
                        assert!(next > start && next <= start + cols);
                        assert_eq!(shelf_step(next, cols, count, false), start);
                        start = next;
                    }
                    assert_eq!(start, count.saturating_sub(cols));
                    assert_eq!(shelf_step(start, cols, count, true), start);
                }
            }
        }
    }
    use serde_json::json;

    #[test]
    fn season_resume_preserves_order_and_ignores_completed_or_missing_durations() {
        let page = json!([
            {"kind":"episode","offset":300,"duration":300},
            {"kind":"episode","offset":40},
            {"kind":"episode","episode":7,"duration":300,"offset":110},
            {"kind":"episode","episode":8,"duration":300,"offset":70}
        ]);
        assert_eq!(resume_index(rows(&page)), Some(2));
        assert_eq!(resume_index(&rows(&page)[..2]), None);
        assert_eq!(resume_index(&[]), None);
    }

    #[test]
    fn season_shortcut_prefers_partial_playback_then_first_unseen_in_server_order() {
        let mut cache = SeasonCache::default();
        let view = View::new("season", "Saison 1");
        let mut page = Arc::new(json!({"items":[
            {"kind":"episode", "episode":1, "watched":false},
            {"kind":"episode", "episode":3, "watched":false},
            {"kind":"episode", "episode":4, "watched":false, "duration":30000}
        ]}));
        assert_eq!(cache.get(&page, &view).highlighted(), None);
        Arc::make_mut(&mut page)["items"][0]["watched"] = true.into();
        let summary = cache.get(&page, &view);
        assert_eq!(summary.highlighted(), Some(1));
        assert_eq!(summary.status(3), "1 épisode vu sur 3");
        Arc::make_mut(&mut page)["items"][2]["offset"] = 15000.into();
        assert_eq!(cache.get(&page, &view).highlighted(), Some(2));
        let data = Arc::make_mut(&mut page);
        data["items"][2]["offset"] = 0.into();
        for item in data["items"].as_array_mut().unwrap() {
            item["watched"] = true.into();
        }
        let done = cache.get(&page, &view);
        assert_eq!(done.highlighted(), None);
        assert_eq!(done.status(3), "Saison terminée");
    }

    #[test]
    fn season_summary_tracks_replacements_and_in_place_edits() {
        let mut cache = SeasonCache::default();
        let view = View::new("season", "Saison 1");
        let mut page = Arc::new(json!({"items":[
            {"kind":"episode", "offset":500, "duration":1000, "showId":"1"},
            {"kind":"episode", "watched":true}
        ]}));
        let first = cache.get(&page, &view);
        assert_eq!(
            (first.resume, first.watched, first.show),
            (Some(0), 1, Some(0))
        );
        assert!(first.playable);
        assert_eq!(
            cache.labels(0, &page["items"][0], true).clock,
            "0:00 / 0:01"
        );
        assert!(
            cache
                .labels(0, &page["items"][0], false)
                .meta
                .contains("0:00 / 0:01")
        );
        Arc::make_mut(&mut page)["items"][0]["offset"] = 0.into();
        assert_eq!(cache.get(&page, &view).resume, None);
        assert_eq!(cache.labels(0, &page["items"][0], true).clock, "0:01");
        let next = Arc::new(json!({"items":[{"kind":"season"},{"kind":"episode"}]}));
        drop(page);
        assert!(cache.page.upgrade().is_none());
        let refreshed = cache.get(&next, &view);
        assert_eq!((refreshed.watched, refreshed.show), (0, None));
        assert!(!refreshed.playable);
    }

    #[test]
    fn season_layout_keeps_all_actions_and_one_scrollable_list() {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        app.view = View::new("season", "Un titre très long ".repeat(12)).with_id("5");
        let episode = json!({"kind":"episode", "id":"45", "showId":"1", "seasonId":"5",
            "title":"Le lac", "duration":60000, "offset":15000});
        let data = Arc::new(json!({"items":vec![episode; 100]}));
        for width in [436., 626., 800., 1200.] {
            let input = RawInput {
                screen_rect: Some(area(0., 0., width, 640.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    app.grid_ui(ui, &data);
                    let rect = |id| ctx.read_response(ui.make_persistent_id(id)).unwrap().rect;
                    let actions = [
                        "resume-season",
                        "seasons",
                        "download-season",
                        "queue",
                        "shuffle",
                        "play-0",
                    ]
                    .map(rect);
                    for (i, a) in actions.iter().enumerate() {
                        assert!(a.left() >= 0. && a.right() <= width);
                        assert!(actions[..i].iter().all(|b| !b.intersects(*a)));
                    }
                    assert!(ui.min_rect().height() >= 100. * 104.);
                    assert!(
                        ctx.read_response(ui.make_persistent_id("play-99"))
                            .is_none()
                    );
                });
            });
        }
        let mut bottom = 0.;
        for frame in 0..3 {
            if frame == 2 {
                app.open(View::new("detail", "Le lac").with_id("45"), true);
                app.back();
                assert_eq!(app.view.mode, "season");
            }
            let input = RawInput {
                screen_rect: Some(area(0., 0., 1024., 680.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let mut scroll = app.result_scroll();
                    if frame == 1 {
                        scroll = scroll.vertical_scroll_offset(bottom);
                    }
                    let out = scroll.show(ui, |ui| {
                        app.grid_ui(ui, &data);
                        if frame > 0 {
                            let last = ctx.read_response(ui.make_persistent_id("play-99")).unwrap();
                            assert!(ui.clip_rect().contains_rect(last.rect));
                        }
                    });
                    bottom = out.content_size.y - out.inner_rect.height();
                    if frame > 0 {
                        assert!(
                            (out.state.offset.y - bottom).abs() < 1.,
                            "frame {frame}: {} vs {bottom}",
                            out.state.offset.y
                        );
                    }
                });
            });
        }
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    // Measure widget bounds in a standalone egui context. No window, input,
    // images from Plex or real preferences are involved.
    #[test]
    fn home_layout_places_resume_first_and_reflows_the_same_saved_grid() {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        let data = json!({
            "resume":{"items":[{"kind":"episode","seasonId":"5","title":"Le lac","offset":50000,"duration":60000}]},
            "recentMovies":{"items":[{"kind":"movie","title":"La mer"}]},
            "recentShows":{"items":[{"kind":"show","title":"Le port"}]}
        });
        for width in [1040., 900., 626., 551., 436.] {
            let input = RawInput {
                screen_rect: Some(area(0., 0., width, 2000.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    if width == 900. {
                        app.home_grid.place("recentMovies", 3, "left").unwrap();
                        app.home_grid.place("recentShows", 3, "right").unwrap();
                    }
                    app.home_ui(ui, &data);
                    let rect =
                        |parent: Id, key: &str| ctx.read_response(parent.with(key)).unwrap().rect;
                    let banner = rect(ui.id(), "resume-first");
                    let resume = rect(ui.id(), "resume");
                    assert!(banner.bottom() < resume.top());
                    let season = ctx
                        .read_response(ui.make_persistent_id("Voir la saison"))
                        .or_else(|| ctx.read_response(ui.make_persistent_id("resume-season")))
                        .unwrap();
                    assert!(season.rect.right() <= width);
                    let shelf = |block: Block, key| {
                        let parent = if width == 900. {
                            ui.id().with(Id::new(block.title()))
                        } else {
                            ui.id()
                        };
                        rect(parent, key)
                    };
                    let movies = shelf(Block::RecentMovies, "recent-movies");
                    let shows = shelf(Block::RecentShows, "recent-shows");
                    assert!(resume.bottom() < movies.top());
                    if width == 900. {
                        assert_eq!(movies.top(), shows.top());
                        assert!(movies.right() < shows.left());
                    } else {
                        assert!(movies.bottom() < shows.top());
                    }
                });
            });
        }
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
