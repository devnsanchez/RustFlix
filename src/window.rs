use crate::{
    app::{Job, Service, Source, Update, View},
    art::{self, Art},
    player::PlaybackOptions,
    server::Server,
    style::*,
    watchlist::Watchlist,
};
use eframe::egui::*;
use serde_json::Value;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};

#[path = "breadcrumbs.rs"]
mod breadcrumbs;
#[path = "catalog.rs"]
mod catalog;
#[path = "detail_art.rs"]
mod detail_art;
#[path = "download_queue.rs"]
mod download_queue;
#[path = "downloads.rs"]
mod downloads;
#[path = "extras.rs"]
mod extras;
#[path = "grid_editor.rs"]
mod grid_editor;
#[path = "history.rs"]
mod history;
#[path = "home_grid.rs"]
mod home_grid;
#[path = "mini_player.rs"]
mod mini_player;
#[path = "navigation.rs"]
mod navigation;
#[path = "people_ui.rs"]
mod people_ui;
#[path = "pilot.rs"]
mod pilot;
#[path = "playback_selection.rs"]
mod playback_selection;
#[path = "recommendations_ui.rs"]
mod recommendations_ui;
#[path = "tv_view.rs"]
mod tv_view;
#[path = "watchlist_ui.rs"]
mod watchlist_ui;
#[path = "windows_options.rs"]
mod windows_options;
use download_queue::{DownloadJob, DownloadQueue};
use downloads::Transfer;
use extras::Extras;
use grid_editor::GridEditor;
use home_grid::HomeGrid;
use watchlist_ui::Membership;

#[cfg(test)]
#[path = "../qa/screens.rs"]
mod screens;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Login,
    Pair,
    Profiles,
    Protected,
    Servers,
    Library,
    Settings,
}

pub struct Luma {
    intro: crate::intro::Intro,
    pilot: Option<crate::rustpilot::Server>,
    custom_frame: bool,
    api: Service,
    extra: Extras,
    screen: Screen,
    busy: bool,
    cancelling: bool,
    starting: bool,
    error: String,
    code: String,
    poll: Option<Instant>,
    choices: Vec<Value>,
    profile: String,
    pin: String,
    remember_profile: bool,
    remember_server: bool,
    server: Option<Server>,
    watchlist: Option<Arc<Watchlist>>,
    membership: Membership,
    info: Value,
    view: View,
    history: Vec<View>,
    section_starts: Vec<usize>,
    future: Vec<history::Destination>,
    data: Arc<Value>,
    season_cache: catalog::SeasonCache,
    loading: bool,
    serial: u64,
    search: String,
    search_server: bool,
    discover_detail: Option<String>,
    recommendations: Option<(Instant, Value)>,
    recommendations_pending: bool,
    recommendations_retry: Option<Instant>,
    art: Art,
    landscape: Option<TextureHandle>,
    qr: Option<TextureHandle>,
    settings: PlaybackOptions,
    home_grid: HomeGrid,
    shelf_starts: [usize; 3],
    grid_editor: Option<GridEditor>,
    scroll_home_to_top: bool,
    prefs: PathBuf,
    tv_channels: Arc<[crate::tv_channels::Channel]>,
    tnt_file: Option<PathBuf>,
    windows: windows_options::Options,
    playing: String,
    playback_page: Option<u64>,
    replacement: Option<playback_selection::Selection>,
    can_skip: bool,
    closing: Option<Instant>,
    benchmark: Option<Instant>,
}
impl Luma {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        dir: PathBuf,
        session: Option<crate::instance::Instance>,
    ) -> Result<Self, String> {
        let ctx = &cc.egui_ctx;
        let mut state = Self::initial(ctx, dir)?;
        state.tnt_file = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .map(|root| root.join("Videos").join("RustFlix").join("TNT.m3u"));
        state.custom_frame = install_frame(cc);
        state.windows.read_startup();
        if let Some(session) = session {
            let repaint = ctx.clone();
            state.windows.listener = Some(session.listen(move || repaint.request_repaint())?);
        }
        let repaint = ctx.clone();
        state.pilot = Some(crate::rustpilot::start("luma", move || {
            repaint.request_repaint()
        }));
        match std::env::args_os()
            .nth(1)
            .and_then(|v| v.into_string().ok())
            .as_deref()
        {
            Some("--mesure") => {
                state.starting = false;
                state.benchmark = Some(Instant::now() + Duration::from_secs(40));
            }
            Some("--hors-ligne") => state.submit(Job::Offline),
            _ => state.submit(Job::Restore),
        }
        Ok(state)
    }

    fn initial(ctx: &Context, dir: PathBuf) -> Result<Self, String> {
        install(ctx);
        let prefs = dir.join("lecture.json");
        let settings = std::fs::read(&prefs)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let api = Service::new(&dir, ctx)?;
        Ok(Self {
            intro: crate::intro::Intro::default(),
            pilot: None,
            custom_frame: false,
            api,
            extra: Extras::default(),
            screen: Screen::Login,
            busy: false,
            cancelling: false,
            starting: true,
            error: String::new(),
            code: String::new(),
            poll: None,
            choices: vec![],
            profile: String::new(),
            pin: String::new(),
            remember_profile: false,
            remember_server: false,
            server: None,
            watchlist: None,
            membership: Membership::Hidden,
            info: Value::Null,
            view: View::new("home", "Accueil"),
            history: vec![],
            section_starts: vec![],
            future: vec![],
            data: Arc::new(Value::Null),
            season_cache: catalog::SeasonCache::default(),
            loading: false,
            serial: 0,
            search: String::new(),
            search_server: false,
            discover_detail: None,
            recommendations: None,
            recommendations_pending: false,
            recommendations_retry: None,
            art: Art::new(ctx),
            landscape: None,
            qr: None,
            settings,
            home_grid: HomeGrid::load(&dir),
            grid_editor: None,
            shelf_starts: [0; 3],
            scroll_home_to_top: false,
            windows: windows_options::Options::load(&dir),
            prefs,
            tv_channels: crate::tv_channels::CHANNELS.into(),
            tnt_file: None,
            playing: String::new(),
            playback_page: None,
            replacement: None,
            can_skip: false,
            closing: None,
            benchmark: None,
        })
    }
    fn submit(&mut self, job: Job) {
        if self.busy {
            return;
        }
        self.error.clear();
        self.busy = self.api.submit(job);
        if !self.busy {
            self.error = "Service indisponible. Relancez RustFlix.".into();
        }
    }
    fn choose_profile(&mut self, id: String, protected: bool) {
        self.pin.clear();
        self.remember_profile = false;
        if protected {
            self.profile = id;
            self.screen = Screen::Protected;
            self.error.clear();
        } else {
            self.submit(Job::Switch {
                id,
                pin: String::new(),
                remember: false,
            });
        }
    }
    fn set_server_preference(&mut self, enabled: bool) {
        if let Some(server) = &self.server {
            self.submit(Job::RememberServer {
                id: server.machine.clone(),
                enabled,
            });
        }
    }
    fn cancel_pairing(&mut self) {
        self.poll = None;
        self.busy = self.api.submit(Job::Cancel);
        self.cancelling = self.busy;
        self.screen = Screen::Login;
        self.code.clear();
        self.qr = None;
    }
    fn leave(&mut self, job: Job) {
        if self.busy {
            return;
        }
        if self.extra.editing || self.extra.downloads.busy() {
            self.error =
                "Terminez l’opération ou annulez le téléchargement avant de changer de session."
                    .into();
            return;
        }
        if !self.playing.is_empty() {
            self.error = "Arrêtez la lecture pour quitter cette session.".into();
            return;
        }
        self.serial += 1;
        self.api.discard_pages();
        self.server = None;
        self.watchlist = None;
        self.membership = Membership::Hidden;
        self.extra = Extras::default();
        self.data = Arc::new(Value::Null);
        self.view = View::new("home", "Accueil");
        self.info = Value::Null;
        self.choices.clear();
        self.clear_history();
        self.shelf_starts = [0; 3];
        self.search.clear();
        self.search_server = false;
        self.discover_detail = None;
        self.recommendations = None;
        self.recommendations_pending = false;
        self.recommendations_retry = None;
        self.art.reset(true);
        self.profile.clear();
        self.pin.clear();
        self.remember_profile = false;
        self.remember_server = false;
        self.loading = false;
        self.screen = if matches!(job, Job::Servers) {
            Screen::Servers
        } else if matches!(job, Job::Profiles) {
            Screen::Profiles
        } else {
            Screen::Login
        };
        self.submit(job);
    }
    fn refresh(&mut self) {
        self.reload(true);
    }
    fn tv_restricted(&self) -> bool {
        self.extra.local || self.info["profileRestricted"] == true
    }

    fn tv_from_picker(&self) -> bool {
        self.view.mode == "tv" && self.server.is_none() && !self.extra.local
    }

    fn load_tv(&mut self) {
        self.serial += 1;
        self.api.discard_pages();
        self.loading = false;
        self.error.clear();
        self.search.clear();
        self.art.reset(false);
        let restricted = self.tv_restricted();
        self.tv_channels = match self.tnt_file.as_deref() {
            Some(path) if !restricted => crate::tnt::lineup(path).into(),
            _ => crate::tv_channels::CHANNELS.into(),
        };
        let items: Vec<_> = self.tv_channels
            .iter()
            .enumerate()
            .filter(|_| !restricted)
            .map(|(i, c)| {
                serde_json::json!({
                    "id": c.id, "title": c.name, "group": c.group,
                    "number": crate::tnt::number(&self.tv_channels, i).to_string(), "kind": "channel"
                })
            })
            .collect();
        self.data = Arc::new(serde_json::json!({"total":items.len(),"items":items}));
    }

    fn reload(&mut self, force: bool) {
        self.recommendations_pending = false;
        self.discover_detail = None;
        self.extra.reset_page();
        self.membership = Membership::Hidden;
        if self.view.mode == "tv" {
            self.load_tv();
            return;
        }
        let s = if matches!(self.view.mode, "offline" | "file") {
            let Some(path) = self.extra.root.clone() else {
                return;
            };
            Source::Files(path)
        } else {
            let Some(server) = self.server.clone() else {
                return;
            };
            Source::Remote(server)
        };
        self.serial += 1;
        self.api.discard_pages();
        self.screen = Screen::Library;
        self.loading = true;
        self.error.clear();
        self.art.reset(false);
        self.search = if matches!(self.view.mode, "search" | "discover") {
            self.search_server = self.view.mode == "search";
            self.view.term.clone()
        } else {
            String::new()
        };
        if self.view.mode != "home"
            || self.data.get("recentMovies").is_none()
                && self.data.get("recentShows").is_none()
                && self.data.get("resume").is_none()
        {
            self.data = Arc::new(Value::Null);
        }
        if self.view.mode == "person" {
            self.load_filmography(s);
        } else if self.view.mode == "plex-title" {
            self.load_plex_title();
        } else if matches!(self.view.mode, "recommendations" | "recommendation") {
            self.load_recommendations(force);
        } else if matches!(self.view.mode, "watchlist" | "discover") {
            self.load_watchlist();
        } else {
            self.api.fetch(s, self.view.clone(), self.serial);
        }
    }
    fn messages(&mut self, ctx: &Context) {
        while let Ok(reply) = self.api.rx.try_recv() {
            // The account worker acknowledges Cancel in order, after any in-flight poll.
            if self.cancelling && !matches!(&reply, Ok(Update::Login)) {
                continue;
            }
            match reply {
                Ok(Update::Copies(serial, plan)) => {
                    self.busy = false;
                    if self.serial == serial {
                        self.extra.confirm = Some(extras::Confirm::Logout(plan.ok()));
                    }
                    continue;
                }
                Ok(Update::Positions(serial, result)) => {
                    self.extra.editing = false;
                    if self.serial == serial {
                        match result {
                            Ok(pair) if pair.local == pair.remote => {
                                self.extra.notify("Les positions sont identiques.")
                            }
                            Ok(pair) => self.extra.confirm = Some(extras::Confirm::Resume(pair)),
                            Err(e) => self.error = e,
                        }
                    }
                    continue;
                }
                Ok(Update::DownloadIndex(result)) => {
                    let queue = &mut self.extra.downloads;
                    let requested = queue.waiting.len();
                    match result {
                        Ok(ids) => {
                            queue.indexed(ids);
                            if requested > 0 && queue.waiting.is_empty() {
                                self.extra.notify("Déjà disponible sur ce PC.");
                            }
                            self.schedule_downloads();
                        }
                        Err(error) => {
                            queue.checking = false;
                            queue.waiting.clear();
                            if requested > 0 {
                                self.error = error;
                            }
                        }
                    }
                    continue;
                }
                Ok(Update::Progress(id, done, total)) => {
                    if let Some(job) = self
                        .extra
                        .downloads
                        .active
                        .iter_mut()
                        .find(|job| job.transfer.id == id)
                    {
                        job.transfer.bytes = done;
                        job.transfer.total = total;
                    }
                    continue;
                }
                Ok(Update::Download(id, done)) => {
                    let Some(finished) = self.extra.downloads.finish(&id, done.is_ok()) else {
                        continue;
                    };
                    if !self.playing.is_empty()
                        && let Some(host) = &self.settings.surface
                    {
                        host.feedback(match &done {
                            Ok(()) => "Téléchargement terminé.",
                            Err(msg) => msg.as_str(),
                        });
                    }
                    match done {
                        Ok(()) => {
                            if self.view.mode == "offline" {
                                // The newest complete copy is on the first page.
                                // Do not close settings if they cover that page.
                                let screen = self.screen;
                                self.view.start = 0;
                                self.extra.reveal_download = true;
                                self.refresh();
                                self.screen = screen;
                            }
                            self.extra.notify("Téléchargement terminé.");
                        }
                        Err(e) if e == crate::offline::CANCELLED => {
                            self.extra.notify("Téléchargement annulé.")
                        }
                        Err(e) => self.error = format!("{} · {e}", finished.title),
                    }
                    self.schedule_downloads();
                    continue;
                }
                Ok(Update::Recommendations(serial, result)) => {
                    if self.serial == serial && self.view.mode == "recommendations" {
                        self.finish_recommendations(result);
                    }
                    continue;
                }
                Ok(Update::RecommendationMatched(serial, item)) => {
                    if self.serial == serial && self.view.mode == "recommendation" {
                        self.check_recommendation(&item);
                    }
                    continue;
                }
                Ok(Update::RecommendationServer(serial, result)) => {
                    if self.serial == serial && self.view.mode == "recommendation" {
                        let data = Arc::make_mut(&mut self.data);
                        data["availability"] = match result {
                            Ok(Some(local)) => {
                                data["serverId"] = local["id"].clone();
                                "available"
                            }
                            Ok(None) => "missing",
                            Err(_) => "unknown",
                        }
                        .into();
                    }
                    continue;
                }
                Ok(Update::Membership(serial, result)) => {
                    if self.serial == serial {
                        self.membership = match result {
                            Ok(Some((guid, listed))) => Membership::Known { guid, listed },
                            Ok(None) => Membership::Unmatched,
                            Err(reason) => Membership::Failed(reason),
                        };
                    }
                    continue;
                }
                Ok(Update::DiscoverInfo(serial, guid, info)) => {
                    if self.serial == serial && self.data["creditRequest"] == guid {
                        self.merge_discover_info(info);
                    }
                    continue;
                }
                Ok(Update::SeriesInfo(serial, result)) => {
                    if self.serial == serial && self.view.mode == "children" {
                        self.finish_series(result);
                    }
                    continue;
                }
                Ok(Update::Filmography(serial, global, result)) => {
                    if self.serial == serial && self.view.mode == "person" {
                        self.finish_filmography(global, result);
                    }
                    continue;
                }
                Ok(Update::WatchlistMatch(serial, result)) => {
                    if self.serial == serial {
                        self.loading = false;
                        match result {
                            Ok(Some(item)) => self.open(catalog::next_view(&item), true),
                            Ok(None) => self.error = "Titre introuvable sur le serveur actif. Il reste accessible dans le catalogue Plex.".into(),
                            Err(e) => self.error = e,
                        }
                    }
                    continue;
                }
                Ok(Update::Edit(serial, result)) => {
                    self.extra.editing = false;
                    let protecting = self.extra.protection.take().is_some();
                    let watchlist_edit = self.extra.watchlist_edit.take();
                    match result {
                        Ok(msg) => {
                            if let Some((guid, listed)) = watchlist_edit {
                                self.watchlist_changed(serial, guid, listed);
                            } else if self.serial == serial {
                                if let Some(next) = self.extra.after.take() {
                                    self.reset_catalog(next);
                                } else {
                                    self.refresh();
                                }
                            }
                            self.extra.notify(msg);
                        }
                        Err(e) => {
                            if protecting && self.serial == serial {
                                self.refresh();
                            }
                            self.error = e;
                        }
                    }
                    self.extra.after = None;
                    continue;
                }
                Ok(Update::Page(id, mut data)) => {
                    if id == self.serial {
                        self.loading = false;
                        if self.view.mode == "home"
                            && crate::app::restore_rows(&mut data, &self.data)
                        {
                            self.error = "Connexion instable. Certaines rubriques n’ont pas pu être actualisées.".into();
                        }
                        self.data = Arc::new(data);
                        if !self.load_series() {
                            self.check_membership();
                        }
                    }
                    continue;
                }
                Ok(Update::Failed(id, msg)) => {
                    if id == self.serial {
                        if msg == crate::server::OFFLINE
                            && self.view.mode == "home"
                            && !self.data.is_null()
                        {
                            self.error = "Serveur injoignable. Dernier accueil chargé affiché. Cliquez sur Actualiser pour réessayer.".into();
                        } else {
                            self.data = Arc::new(Value::Null);
                            self.error = msg;
                        }
                        self.loading = false;
                    }
                    continue;
                }
                Ok(Update::Playing(title, more)) => {
                    if self.replacement.is_none() {
                        self.playing = title;
                        self.can_skip = more;
                    }
                    continue;
                }
                Ok(end @ (Update::TvEnded | Update::End(_) | Update::PlaybackFailed(_))) => {
                    self.finish_playback(end);
                    continue;
                }
                _ => {}
            }
            self.busy = false;
            self.starting = false;
            self.poll = None;
            match reply {
                Ok(Update::Login) => {
                    self.cancelling = false;
                    self.screen = Screen::Login;
                    self.qr = None;
                    self.code.clear();
                }
                Ok(Update::Pair(code)) => {
                    self.qr = qr_texture(ctx, &code);
                    self.screen = Screen::Pair;
                    self.code = code;
                    self.poll = Some(Instant::now() + Duration::from_secs(2));
                }
                Ok(Update::Paired) => {
                    self.code.clear();
                    self.qr = None;
                    self.starting = true;
                    self.screen = Screen::Login;
                    self.submit(Job::Confirm);
                }
                Ok(Update::Pending) => self.poll = Some(Instant::now() + Duration::from_secs(2)),
                Ok(Update::Profiles(v)) => {
                    self.choices = v;
                    self.screen = Screen::Profiles;
                }
                Ok(Update::Servers {
                    rows,
                    error,
                    restricted,
                }) => {
                    self.screen = Screen::Servers;
                    self.info = serde_json::json!({"profileRestricted":restricted});
                    self.choices = rows;
                    self.error = error.unwrap_or_default();
                    self.profile.clear();
                    self.pin.clear();
                    self.remember_profile = false;
                    self.remember_server = false;
                }
                Ok(Update::ServerRemembered(enabled)) => {
                    self.info["serverRemembered"] = Value::Bool(enabled);
                }
                Ok(Update::Local(path)) => {
                    self.extra.root = Some(path);
                    self.extra.local = true;
                    self.info = serde_json::json!({"name":"Sur ce PC","mode":"Hors connexion"});
                    self.choices.clear();
                    self.landscape = None;
                    self.reset_catalog(View::new("offline", "Téléchargements"));
                }
                Ok(Update::Online(server, info, root, watchlist)) => {
                    self.profile.clear();
                    self.pin.clear();
                    self.remember_profile = false;
                    self.remember_server = false;
                    self.data = Arc::new(Value::Null);
                    self.extra.root = root;
                    self.server = Some(server);
                    self.watchlist = watchlist;
                    self.info = info;
                    self.qr = None;
                    self.landscape = None;
                    self.code.clear();
                    self.choices.clear();
                    self.reset_catalog(View::new("home", "Accueil"));
                }
                Err(e) => {
                    self.error = e;
                    self.pin.clear();
                    if self.screen == Screen::Pair {
                        self.screen = Screen::Login;
                        self.code.clear();
                        self.qr = None;
                    }
                }
                _ => {}
            }
        }
        if let Some(when) = self.poll {
            if when <= Instant::now() {
                self.poll = None;
                self.submit(Job::Poll);
            } else {
                ctx.request_repaint_after(when.saturating_duration_since(Instant::now()));
            }
        }
    }

    fn backdrop(&mut self, ui: &Ui, r: Rect) {
        if self.landscape.is_none() {
            self.landscape =
                art::decode(include_bytes!("../assets/nocturne.jpg"), true).map(|img| {
                    ui.ctx()
                        .load_texture("Nocturne", img, TextureOptions::LINEAR)
                });
        }
        if let Some(tex) = &self.landscape {
            paint_texture(ui, r, tex, 0);
        }
        fade(ui, r);
    }

    fn landing(&mut self, ui: &mut Ui, r: Rect) {
        self.backdrop(ui, r);
        let x = r.left() + (r.width() * 0.07).clamp(48., 140.);
        let y = r.center().y;
        let size = (r.width() * 0.048).clamp(40., 74.).min(r.height() * 0.085);
        let width = (r.width() * 0.44).min(574.);
        let header = r.top() + (r.height() * 0.083).clamp(38., 80.);
        logo(ui, pos2(x, header), 29.);
        if self.benchmark.is_none() {
            let mut options = ui.new_child(
                UiBuilder::new()
                    .max_rect(area(
                        r.right() - x + r.left() - 180.,
                        header - 6.,
                        180.,
                        40.,
                    ))
                    .layout(Layout::right_to_left(Align::Center)),
            );
            options.menu_button("Réglages Windows", |ui| {
                ui.set_width(310.);
                self.windows.preferences(ui);
            });
        }
        let bottom = r.bottom() - 36.;
        let error = !self.error.is_empty();
        match self.screen {
            Screen::Login => {
                let t = y - size * 1.35 - 56.;
                label(ui, pos2(x, t), "Votre cinéma,", size, true, FG);
                label(ui, pos2(x, t + size * 1.14), "à la maison.", size, true, FG);
                let sub = t + size * 2.00;
                clipped(
                    ui,
                    area(x, sub, width, 75.),
                    "Retrouvez votre bibliothèque et ajoutez des films et des séries à votre Watchlist Plex.",
                    if width < 395. { 16. } else { 18. },
                    false,
                    DIM,
                    3,
                );
                let b = area(x, sub + 84., 244., 50.);
                if self.busy {
                    label(ui, b.left_center(), "Connexion en cours…", 16., true, PALE);
                } else if button(ui, b, "start", "Associer mon compte", PERSON, true) {
                    self.submit(Job::Begin);
                }
                if error
                    && !self.busy
                    && button(
                        ui,
                        area(x, sub + 144., 155., 36.),
                        "retry",
                        "Réessayer",
                        REFRESH,
                        false,
                    )
                {
                    self.submit(Job::Restore);
                }
                if !error {
                    icon(ui, pos2(x + 8., bottom), SERVER, 16., DIM);
                    label(
                        ui,
                        pos2(x + 28., bottom),
                        "Connexion directe à votre serveur",
                        14.,
                        false,
                        DIM,
                    );
                }
            }
            Screen::Pair => {
                label(
                    ui,
                    pos2(x, y - 142.),
                    "Associer ce PC",
                    size * 0.68,
                    true,
                    FG,
                );
                clipped(
                    ui,
                    area(x, y - 95., width, 66.),
                    "Scannez ce QR code ou ouvrez plex.tv/link sur votre téléphone et saisissez le code.",
                    17.,
                    false,
                    DIM,
                    3,
                );
                let edge = (r.height() * 0.20).clamp(110., 154.);
                if let Some(qr) = &self.qr {
                    let rr = area(x, y - 7., edge, edge);
                    ui.painter().rect_filled(rr.expand(4.), 6, Color32::WHITE);
                    paint_texture(ui, rr, qr, 0);
                }
                label(
                    ui,
                    pos2(x + edge + 25., y + edge * 0.28),
                    "CODE PLEX",
                    13.,
                    true,
                    DIM,
                );
                label(
                    ui,
                    pos2(x + edge + 24., y + edge * 0.59),
                    &self.code,
                    44.,
                    true,
                    ACCENT,
                );
                let cancel = area(x, bottom - 26., 122., 40.);
                if button(ui, cancel, "cancel", "Annuler", BACK, false) {
                    self.cancel_pairing();
                }
                label(
                    ui,
                    pos2(cancel.right() + 18., cancel.center().y),
                    "En attente de validation…",
                    14.,
                    false,
                    DIM,
                );
            }
            Screen::Protected => {
                label(ui, pos2(x, y - 125.), "Code du profil", 34., true, FG);
                let pin = ui.put(
                    area(x, y - 84., 210., 48.),
                    TextEdit::singleline(&mut self.pin)
                        .interactive(!self.busy)
                        .char_limit(4)
                        .password(true)
                        .hint_text("Code PIN")
                        .font(font(20., false))
                        .margin(10),
                );
                self.pin.retain(|c| c.is_ascii_digit());
                if self.busy {
                    label(ui, pos2(x, y + 32.), "Connexion en cours…", 16., true, PALE);
                    return;
                }
                remember_choice(
                    ui,
                    area(x, y - 18., width, 28.),
                    "remember-profile",
                    &mut self.remember_profile,
                );
                clipped(
                    ui,
                    area(x, y + 12., width, 58.),
                    "Toute personne utilisant cette session Windows pourra ouvrir ce profil sans PIN.",
                    14.,
                    false,
                    DIM,
                    3,
                );
                if button(
                    ui,
                    area(x, y + 78., 155., 45.),
                    "unlock",
                    "Valider",
                    CHECK,
                    true,
                ) || pin.lost_focus() && ui.input(|s| s.key_pressed(Key::Enter))
                {
                    let pin = std::mem::take(&mut self.pin);
                    self.submit(Job::Switch {
                        id: self.profile.clone(),
                        pin,
                        remember: self.remember_profile,
                    });
                }
                if !self.busy
                    && button(
                        ui,
                        area(x + 171., y + 78., 130., 45.),
                        "back",
                        "Retour",
                        BACK,
                        false,
                    )
                {
                    self.back();
                }
            }
            Screen::Profiles | Screen::Servers => {
                let profiles = self.screen == Screen::Profiles;
                let top = header + 68.;
                label(
                    ui,
                    pos2(x, top),
                    if profiles {
                        "Qui regarde ?"
                    } else {
                        "Mes serveurs"
                    },
                    36.,
                    true,
                    FG,
                );
                let footer = bottom - if error { 94. } else { 35. };
                if !profiles
                    && !self.busy
                    && !self.tv_restricted()
                    && button(
                        ui,
                        area(r.right() - 194., top - 20., 168., 40.),
                        "picker-tv",
                        "TV en direct",
                        SHOW,
                        false,
                    )
                {
                    self.reset_catalog(View::new("tv", "TV en direct"));
                    return;
                }
                let mut list_y = top + 45.;
                if !profiles && !self.busy && !self.choices.is_empty() {
                    remember_choice(
                        ui,
                        area(x, list_y, width, 28.),
                        "remember-server",
                        &mut self.remember_server,
                    )
                    .on_hover_text("Ouvrir directement l’accueil du serveur choisi au démarrage.");
                    list_y += 38.;
                }
                let container = area(x, list_y, width, footer - list_y - 11.);
                let mut selected = None;
                let mut inner =
                    ui.new_child(UiBuilder::new().id_salt("choices").max_rect(container));
                inner.set_clip_rect(container);
                if self.busy {
                    label(
                        &inner,
                        container.left_top() + vec2(0., 20.),
                        "Connexion en cours…",
                        17.,
                        true,
                        PALE,
                    );
                } else if self.choices.is_empty() {
                    clipped(
                        &inner,
                        container,
                        if profiles {
                            "Aucun profil disponible."
                        } else {
                            "Aucun serveur accessible. Vérifiez le compte et l’état de votre serveur Plex."
                        },
                        16.,
                        false,
                        DIM,
                        3,
                    );
                } else {
                    ScrollArea::vertical()
                        .auto_shrink([false, true])
                        .show(&mut inner, |ui| {
                            for (i, s) in self.choices.iter().enumerate() {
                                let (cell, resp) = ui.allocate_exact_size(
                                    vec2(ui.available_width() - 8., 72.),
                                    Sense::click(),
                                );
                                let resp = resp.on_hover_cursor(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    cell,
                                    10,
                                    if resp.hovered() { HOVER } else { PANEL },
                                );
                                icon(
                                    ui,
                                    cell.left_center() + vec2(28., 0.),
                                    if profiles { PERSON } else { SERVER },
                                    22.,
                                    ACCENT,
                                );
                                clipped(
                                    ui,
                                    cell.shrink2(vec2(56., 0.)).translate(vec2(0., -10.)),
                                    value(s, if profiles { "title" } else { "name" }),
                                    17.,
                                    true,
                                    FG,
                                    1,
                                );
                                let sub = if profiles {
                                    if s["protected"] == true {
                                        "Code PIN requis"
                                    } else {
                                        "Profil Plex"
                                    }
                                } else if s["presence"] == false {
                                    "Hors ligne selon Plex"
                                } else if s["remembered"] == true {
                                    "Serveur mémorisé"
                                } else if s["owned"] == true {
                                    "Mon serveur"
                                } else {
                                    "Serveur partagé"
                                };
                                label(
                                    ui,
                                    cell.left_center() + vec2(56., 13.),
                                    sub,
                                    13.,
                                    false,
                                    DIM,
                                );
                                icon(ui, cell.right_center() - vec2(23., 0.), NEXT, 16., DIM);
                                if resp.clicked() {
                                    selected = Some(i);
                                }
                            }
                        });
                }
                if let Some(i) = selected {
                    let s = &self.choices[i];
                    let id = value(s, "id").to_owned();
                    if profiles {
                        self.choose_profile(id, s["protected"] == true);
                    } else {
                        self.submit(Job::Connect {
                            id,
                            remember: self.remember_server,
                        });
                    }
                }
                if !self.busy {
                    if button(
                        ui,
                        area(x, footer, 148., 40.),
                        "retry",
                        "Actualiser",
                        REFRESH,
                        false,
                    ) {
                        self.submit(if profiles {
                            Job::Profiles
                        } else {
                            Job::Servers
                        });
                    }
                    if !profiles
                        && tool(
                            ui,
                            area(x + 162., footer, 40., 40.),
                            "Changer de profil",
                            PERSON,
                        )
                    {
                        self.leave(Job::Profiles);
                    }
                    if button(
                        ui,
                        area(x + if profiles { 160. } else { 210. }, footer, 146., 40.),
                        "exit",
                        "Déconnexion",
                        "",
                        false,
                    ) {
                        self.leave(Job::Logout);
                    }
                }
            }
            _ => {}
        }
        if !self.busy
            && matches!(self.screen, Screen::Login | Screen::Servers)
            && self.prefs.with_file_name("offline-profile").is_file()
            && button(
                ui,
                area(r.right() - 238., bottom - 20., 216., 40.),
                "local",
                "Mes téléchargements",
                DOWNLOAD,
                false,
            )
        {
            self.submit(Job::Offline);
        }
        if error {
            clipped(
                ui,
                area(x, bottom - 40., width + 28., 74.),
                &self.error,
                15.,
                false,
                ERROR,
                3,
            );
        }
    }
}

fn remember_choice(ui: &mut Ui, rect: Rect, id: &str, checked: &mut bool) -> Response {
    let mut choice = ui.new_child(UiBuilder::new().id_salt(id).max_rect(rect));
    choice.spacing_mut().icon_width = 19.;
    choice.checkbox(
        checked,
        RichText::new("Mémoriser mon choix").size(16.).strong(),
    )
}

fn qr_texture(ctx: &Context, code: &str) -> Option<TextureHandle> {
    let qr = qrcode::QrCode::new(format!("https://plex.tv/link/?pin={code}")).ok()?;
    let size = qr.width() + 8;
    let mut image = ColorImage::new([size, size], Color32::WHITE);
    for y in 0..qr.width() {
        for x in 0..qr.width() {
            if qr[(x, y)] == qrcode::Color::Dark {
                image[(x + 4, y + 4)] = Color32::BLACK;
            }
        }
    }
    Some(ctx.load_texture("Association", image, TextureOptions::NEAREST))
}
impl eframe::App for Luma {
    fn clear_color(&self, _: &Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        if self.settings.surface.is_none() {
            self.settings.surface = crate::player::Surface::from_frame(frame, ctx);
        }
        self.messages(ctx);
        let close = self
            .windows
            .process(ctx, frame, self.benchmark.is_some(), &mut self.error);
        // A final download request may arrive together with the end of
        // playback. Consume it before finish() clears the player surface or
        // a pilot request can change the active account.
        if self.closing.is_none()
            && !close
            && let Some(item) = self
                .settings
                .surface
                .as_ref()
                .and_then(|host| host.take_download())
        {
            self.download_title(item);
        }
        if self.playing.is_empty()
            && let Some(host) = &self.settings.surface
        {
            host.finish();
        }
        if let Some(server) = self.pilot.take() {
            server.poll(|action, args| self.pilot_request(action, args, ctx));
            self.pilot = Some(server);
        }
        self.art.tick(ctx, self.settings.small_cache);
        if close
            && (self.api.playing.load(Ordering::Acquire)
                || self.extra.downloads.busy()
                || self.extra.protection.is_some())
        {
            if let Some(task) = &self.extra.protection {
                task.cancel();
            }
            self.stop_playback();
            let _ = self.cancel_downloads(None);
            self.closing.get_or_insert_with(Instant::now);
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
        if let Some(close) = self.closing {
            if (!self.api.playing.load(Ordering::Acquire)
                && !self.extra.downloads.busy()
                && self.extra.protection.is_none())
                || close.elapsed() > Duration::from_secs(6)
            {
                self.closing = None;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }
        if let Some(host) = self.settings.surface.clone()
            && !self.playing.is_empty()
        {
            if host.reduced() {
                self.mini_player(ctx, &host);
            } else {
                self.intro.finish();
                self.playback_page.get_or_insert(self.serial);
                host.begin(self.settings.fullscreen);
                let ready = host.forward(ctx);
                host.layout(ready.then(|| ctx.screen_rect()), ctx.pixels_per_point());
                CentralPanel::default()
                    .frame(Frame::NONE.fill(Color32::BLACK))
                    .show(ctx, |ui| {
                        // The opening screen is behind the native video. Its
                        // cancel button must not receive the player's clicks.
                        if ready {
                            return;
                        }
                        let center = ui.max_rect().center();
                        ui.painter().text(
                            center - vec2(0., 24.),
                            Align2::CENTER_CENTER,
                            "Ouverture du lecteur…",
                            font(20., true),
                            ACCENT,
                        );
                        if ui.input(|i| i.key_pressed(Key::Escape))
                            || button(
                                ui,
                                Rect::from_center_size(center + vec2(-83., 35.), vec2(146., 42.)),
                                "reduce-open",
                                "Réduire",
                                BACK,
                                false,
                            )
                        {
                            host.reduce();
                        }
                        if ui.input(|i| i.key_pressed(Key::Q))
                            || button(
                                ui,
                                Rect::from_center_size(center + vec2(83., 35.), vec2(146., 42.)),
                                "cancel-open",
                                "Arrêter",
                                STOP,
                                false,
                            )
                        {
                            self.stop_playback();
                        }
                    });
                return;
            }
        }
        if self.benchmark.is_none() && self.closing.is_none() && self.intro.show(ctx) {
            return;
        }
        let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
        let surface = self.settings.surface.clone();
        let toggle_screen = || {
            if let Some(host) = surface.as_ref().filter(|h| h.reduced()) {
                host.catalog_fullscreen(!fullscreen);
            } else {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(!fullscreen));
            }
        };
        if ctx.input(|i| i.key_pressed(Key::F11)) {
            toggle_screen();
        }
        self.mouse_navigation(ctx);
        if !ctx.memory(|m| m.any_popup_open()) && ctx.input(|i| i.key_pressed(Key::Escape)) {
            if fullscreen {
                toggle_screen();
            } else if self.screen == Screen::Pair {
                self.cancel_pairing();
            } else if !self.busy {
                self.back();
            }
        }
        CentralPanel::default()
            .frame(Frame::NONE.fill(BG))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                if let Some(end) = self.benchmark {
                    if Instant::now() >= end {
                        ctx.send_viewport_cmd(ViewportCommand::Close);
                        return;
                    }
                    ctx.request_repaint_after(end.saturating_duration_since(Instant::now()));
                    ui.disable();
                    self.landing(ui, rect);
                    label(
                        ui,
                        pos2(rect.left() + rect.width() * 0.07, rect.top() + 122.),
                        "Mesure locale · 40 secondes",
                        14.,
                        true,
                        ACCENT,
                    );
                } else if self.starting {
                    logo(ui, rect.center() - vec2(105., 0.), 30.);
                    label(
                        ui,
                        rect.center() + vec2(-90., 55.),
                        "Ouverture de la session…",
                        16.,
                        false,
                        DIM,
                    );
                } else if matches!(self.screen, Screen::Library | Screen::Settings) {
                    self.catalog(ui, rect);
                } else {
                    self.landing(ui, rect);
                }
            });
    }
}
