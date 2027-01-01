use crate::{
    account::{Access, Account},
    features, library, offline,
    player::{Playback, PlaybackOptions},
    queue::Queue,
    server::{ConnectError, Resource, Server},
    session,
    watchlist::Watchlist,
};
use eframe::egui;
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct View {
    pub mode: &'static str,
    pub title: String,
    pub id: String,
    pub term: String,
    pub start: u32,
    /// Reduced credit or catalog card retained while navigating back.
    pub subject: Option<Arc<Value>>,
}
impl View {
    pub fn new(mode: &'static str, title: impl Into<String>) -> Self {
        Self {
            mode,
            title: title.into(),
            id: String::new(),
            term: String::new(),
            start: 0,
            subject: None,
        }
    }
    pub fn with_id(mut self, id: &str) -> Self {
        self.id = id.to_owned();
        self
    }
}

pub enum Source {
    Remote(Server),
    Files(PathBuf),
}

pub enum Job {
    Offline,
    Restore,
    Begin,
    Poll,
    Confirm,
    Cancel,
    Profiles,
    Switch {
        id: String,
        pin: String,
        remember: bool,
    },
    Servers,
    Connect {
        id: String,
        remember: bool,
    },
    RememberServer {
        id: String,
        enabled: bool,
    },
    Logout,
    InspectCopies(PathBuf, u64),
    EraseAndLogout(offline::CopyPlan),
}
pub enum Update {
    Login,
    Pair(String),
    Pending,
    Paired,
    Profiles(Vec<Value>),
    Servers {
        rows: Vec<Value>,
        error: Option<String>,
        restricted: bool,
    },
    ServerRemembered(bool),
    Online(Server, Value, Option<PathBuf>, Option<Arc<Watchlist>>),
    Membership(u64, Result<Option<(String, bool)>, String>),
    WatchlistMatch(u64, Result<Option<Value>, String>),
    Recommendations(u64, Result<Value, String>),
    RecommendationMatched(u64, Value),
    RecommendationServer(u64, Result<Option<Value>, String>),
    DiscoverInfo(u64, String, Option<Value>),
    SeriesInfo(u64, Result<Value, String>),
    Filmography(u64, bool, Result<Value, String>),
    Local(PathBuf),
    Copies(u64, Result<offline::CopyPlan, String>),
    Positions(u64, Result<offline::Resume, String>),
    Edit(u64, Result<&'static str, String>),
    DownloadIndex(Result<HashSet<String>, String>),
    Progress(String, u64, u64),
    Download(String, Result<(), String>),
    Page(u64, Value),
    Failed(u64, String),
    Playing(String, bool),
    PlaybackFailed(String),
    End(bool),
    TvEnded,
}
pub type ResultMsg = Result<Update, String>;

fn home(fetch: impl Fn(&'static str) -> Result<Value, String> + Sync) -> Result<Value, String> {
    // Keep each successful row even when one of the server endpoints fails.
    let (resume, movies, shows) = thread::scope(|scope| {
        let resume = scope.spawn(|| fetch("resume"));
        let movies = scope.spawn(|| fetch("recent-movies"));
        let shows = fetch("recent-shows-preview");
        (
            resume
                .join()
                .unwrap_or_else(|_| Err("Reprise indisponible.".into())),
            movies
                .join()
                .unwrap_or_else(|_| Err("Films indisponibles.".into())),
            shows,
        )
    });
    let rows = [
        ("resume", resume),
        ("recentMovies", movies),
        ("recentShows", shows),
    ];
    let mut result = json!({});
    let mut offline = Vec::new();
    let mut first_error = None;
    for (name, row) in rows {
        match row {
            Ok(data) => result[name] = data,
            Err(error) if error == crate::server::OFFLINE => offline.push(name),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        }
    }
    if result.as_object().is_none_or(|v| v.is_empty()) {
        return Err(first_error.unwrap_or_else(|| crate::server::OFFLINE.into()));
    }
    if !offline.is_empty() {
        result["offlineRows"] = json!(offline);
    }
    Ok(result)
}

// Only reuse rows lost to a transport error while refreshing the same home.
// A successful empty row or a permission error must remove previous items.
pub fn restore_rows(data: &mut Value, previous: &Value) -> bool {
    let Some(offline) = data.as_object_mut().and_then(|v| v.remove("offlineRows")) else {
        return false;
    };
    for name in offline
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if let Some(row) = previous.get(name) {
            data[name] = row.clone();
        }
    }
    true
}

// A server can change its advertised addresses while the picker is open.
// Refresh only after a transport failure, never switch to a namesake.
fn connect_selected<T>(
    servers: &mut Vec<Resource>,
    id: &str,
    refresh: impl FnOnce() -> Result<Vec<Resource>, String>,
    mut connect: impl FnMut(&Resource, bool) -> Result<T, ConnectError>,
) -> Result<(T, String), String> {
    let find = |list: &[Resource]| {
        list.iter()
            .position(|r| r.client_identifier == id)
            .ok_or("Ce serveur n’est plus disponible pour ce profil. Cliquez sur Actualiser.")
    };
    let selected = &servers[find(servers)?];
    match connect(selected, false) {
        Ok(server) => Ok((server, selected.name.clone())),
        Err(error) if !error.retryable => Err(error.message),
        Err(error) => {
            *servers = refresh().map_err(|reason| {
                format!(
                    "{} Actualisation des serveurs impossible. {reason}",
                    error.message
                )
            })?;
            let selected = &servers[find(servers)?];
            connect(selected, true)
                .map(|server| (server, selected.name.clone()))
                .map_err(|e| e.message)
        }
    }
}

struct Backend {
    account: Account,
    data: PathBuf,
    servers: Vec<Resource>,
}
const SERVER_PREF_ERROR: &str = "Impossible d’enregistrer le choix du serveur sur ce PC.";

// Only Plex identifiers go here. URLs and access tokens always come from
// the current profile's freshly authorized list of resources.
#[derive(Default)]
struct PreferredServers(BTreeMap<u64, String>);

impl PreferredServers {
    fn path(dir: &Path) -> PathBuf {
        dir.join("preferred-servers.json")
    }
    fn load(dir: &Path) -> Self {
        fs::read(Self::path(dir))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .map(Self)
            .unwrap_or_default()
    }
    fn clear(dir: &Path) -> Result<(), String> {
        match fs::remove_file(Self::path(dir)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(_) => Err(SERVER_PREF_ERROR.into()),
        }
    }
    fn save(&self, dir: &Path) -> Result<(), String> {
        if self.0.is_empty() {
            return Self::clear(dir);
        }
        let path = Self::path(dir);
        let pending = path.with_extension("tmp");
        let data = serde_json::to_vec(&self.0).map_err(|_| SERVER_PREF_ERROR)?;
        fs::write(&pending, data)
            .and_then(|_| fs::rename(pending, path))
            .map_err(|_| SERVER_PREF_ERROR.into())
    }
}
fn folder(base: &Path, scope: &str) -> Result<PathBuf, String> {
    let Some((id, machine)) = scope.split_once('_') else {
        return Err("Profil hors ligne invalide.".into());
    };
    if id.parse::<u64>().is_err()
        || machine.is_empty()
        || machine.len() > 100
        || !machine
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-')
    {
        return Err("Serveur hors ligne non reconnu.".into());
    }
    Ok(base.join("Downloads").join(scope))
}
impl Backend {
    fn marker(&self) -> PathBuf {
        self.data.join("offline-profile")
    }
    fn forget(&self) -> Result<(), String> {
        if self.marker().exists() {
            std::fs::remove_file(self.marker())
                .map_err(|_| "Impossible de verrouiller la bibliothèque locale.")?;
        }
        Ok(())
    }
    fn local(&self) -> Result<PathBuf, String> {
        if !self.account.paired_locally() {
            return Err("Associez ce PC avant d’utiliser les téléchargements.".into());
        }
        let scope = offline::load_scope(&self.marker(), &self.account.device)?;
        folder(&self.data, &scope)
    }

    fn preferred_server(&self) -> Option<String> {
        let profile = self.account.profile_id?;
        PreferredServers::load(&self.data).0.get(&profile).cloned()
    }
    fn remember_server(&self, id: &str, enabled: bool) -> Result<(), String> {
        let profile = self
            .account
            .profile_id
            .ok_or("Choisissez un profil Plex.")?;
        if !self.servers.iter().any(|r| r.client_identifier == id) {
            return Err("Serveur indisponible pour ce profil.".into());
        }
        let mut saved = PreferredServers::load(&self.data);
        if enabled {
            saved.0.insert(profile, id.into());
        } else if saved.0.get(&profile).is_some_and(|current| current == id) {
            saved.0.remove(&profile);
        } else {
            return Ok(());
        }
        saved.save(&self.data)
    }
    fn access(&mut self, access: Access) -> ResultMsg {
        match access {
            Access::Login => {
                PreferredServers::clear(&self.data)?;
                Ok(Update::Login)
            }
            Access::Profiles(rows) => {
                if let [one] = rows.as_slice()
                    && one["protected"] == false
                {
                    self.account.switch_profile(
                        one["id"].as_str().ok_or("Profil Plex invalide.")?,
                        "",
                        false,
                    )?;
                    Ok(self.server_choices(self.account.servers(), true))
                } else {
                    Ok(Update::Profiles(rows))
                }
            }
            Access::Servers(servers) => Ok(self.server_choices(Ok(servers), true)),
        }
    }
    // A validated PIN is still valid if the subsequent server lookup fails.
    // Retry from the server picker without asking for the same PIN again.
    fn server_choices(&mut self, result: Result<Vec<Resource>, String>, auto: bool) -> Update {
        self.servers = match result {
            Ok(servers) => servers,
            Err(error) => {
                self.servers.clear();
                return Update::Servers {
                    rows: vec![],
                    error: Some(error),
                    restricted: self.account.profile_restricted,
                };
            }
        };
        let preferred = self.preferred_server();
        if auto {
            // A missing favorite must never silently open another library,
            // even if Plex now advertises just one other server.
            if let Some(id) = preferred.as_ref() {
                return self.connect(id, false);
            }
            if let [only] = self.servers.as_slice() {
                let id = only.client_identifier.clone();
                return self.connect(&id, false);
            }
        }
        self.server_picker(preferred.as_deref(), None)
    }
    fn server_picker(&self, preferred: Option<&str>, error: Option<String>) -> Update {
        let rows = self
            .servers
            .iter()
            .map(|r| {
                let mut row = r.descriptor();
                row["remembered"] = Value::Bool(preferred == Some(&r.client_identifier));
                row
            })
            .collect();
        Update::Servers {
            rows,
            error,
            restricted: self.account.profile_restricted,
        }
    }
    fn connect(&mut self, id: &str, remember: bool) -> Update {
        // A retry can refresh the resources. Always return the up-to-date
        // picker on failure, without starting another automatic connection.
        self.try_connect(id, remember).unwrap_or_else(|error| {
            self.server_picker(self.preferred_server().as_deref(), Some(error))
        })
    }
    fn try_connect(&mut self, id: &str, remember: bool) -> ResultMsg {
        let account = &self.account;
        let (mut server, name) = connect_selected(
            &mut self.servers,
            id,
            || account.servers(),
            |selected, retry| selected.connect(&account.client, &account.device, retry),
        )?;
        let sections = library::sections(&server)?;
        self.forget()?;
        if remember {
            self.remember_server(&server.machine, true)?;
        }
        server.resolve_downloads();
        let local = if let Some(profile) = self.account.profile_id.filter(|_| server.can_download())
        {
            let scope = format!("{}_{}", profile, server.machine);
            folder(&self.data, &scope).ok().filter(|_| {
                self.account.profile_protected
                    || offline::remember_scope(&self.marker(), &self.account.device, &scope).is_ok()
            })
        } else {
            None
        };
        server.restrict_downloads(local.is_some());
        let info = json!({"name":name,"mode":server.mode(),"sections":sections,
            "downloadAccess":server.download_access(),
            "downloadError":server.download_access().problem(),
            "profileProtected":self.account.profile_protected,
            "profileRestricted":self.account.profile_restricted,
            "profileRemembered":self.account.profile_remembered,
            "serverRemembered":remember || self.preferred_server().as_deref() == Some(id)});
        Ok(Update::Online(server, info, local, account.watchlist()))
    }
    fn run(&mut self, job: Job) -> ResultMsg {
        match job {
            Job::Offline => Ok(Update::Local(self.local()?)),
            Job::Restore => {
                self.servers.clear();
                let access = self.account.restore()?;
                self.access(access)
            }
            Job::Begin => Ok(Update::Pair(self.account.begin()?)),
            Job::Poll => {
                if self.account.check()? {
                    Ok(Update::Paired)
                } else {
                    Ok(Update::Pending)
                }
            }
            Job::Confirm | Job::Profiles => {
                self.servers.clear();
                self.forget()?;
                if matches!(job, Job::Confirm) {
                    self.account.confirm_pairing()?;
                    PreferredServers::clear(&self.data)?;
                }
                let access = self.account.profiles()?;
                self.access(access)
            }
            Job::Cancel => {
                self.account.cancel();
                Ok(Update::Login)
            }
            Job::Switch { id, pin, remember } => {
                self.forget()?;
                self.servers.clear();
                self.account.switch_profile(&id, &pin, remember)?;
                Ok(self.server_choices(self.account.servers(), true))
            }
            Job::Servers => Ok(self.server_choices(self.account.servers(), false)),
            Job::Connect { id, remember } => Ok(self.connect(&id, remember)),
            Job::RememberServer { id, enabled } => {
                self.remember_server(&id, enabled)?;
                Ok(Update::ServerRemembered(enabled))
            }
            Job::InspectCopies(root, serial) => {
                Ok(Update::Copies(serial, offline::CopyPlan::inspect(root)))
            }
            Job::Logout | Job::EraseAndLogout(_) => {
                self.servers.clear();
                let offline = self.forget();
                let servers = PreferredServers::clear(&self.data);
                self.account.logout()?;
                servers?;
                offline?;
                if let Job::EraseAndLogout(plan) = job {
                    plan.erase()?;
                }
                Ok(Update::Login)
            }
        }
    }
}

// During fast navigation only keep the latest selection. The single worker
// finishes the previous request, whose serial is checked again by the UI.
struct Latest<T> {
    slot: Arc<Mutex<Option<T>>>,
    wake: mpsc::SyncSender<()>,
}
impl<T: Send + 'static> Latest<T> {
    fn new(mut load: impl FnMut(T) + Send + 'static) -> Result<Self, String> {
        let slot = Arc::new(Mutex::new(None));
        let queued = slot.clone();
        let (wake, work) = mpsc::sync_channel(1);
        thread::Builder::new()
            .name("Catalogue".into())
            .spawn(move || {
                for () in work {
                    let pending = queued.lock().unwrap().take();
                    if let Some(task) = pending {
                        load(task);
                    }
                }
            })
            .map_err(|_| "Impossible de démarrer le catalogue.")?;
        Ok(Self { slot, wake })
    }
    fn push(&self, task: T) {
        *self.slot.lock().unwrap() = Some(task);
        let _ = self.wake.try_send(());
    }
    fn clear(&self) {
        self.slot.lock().unwrap().take();
    }
}

pub struct Service {
    pages: Latest<(Source, View, u64)>,
    page_serial: Arc<AtomicU64>,
    watchlist: Latest<Box<dyn FnOnce() -> Update + Send>>,
    recommendations: Latest<Box<dyn FnOnce() -> Update + Send>>,
    tx: mpsc::Sender<Job>,
    pub rx: mpsc::Receiver<ResultMsg>,
    events: mpsc::Sender<ResultMsg>,
    ctx: egui::Context,
    stop: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    previous_request: Arc<AtomicBool>,
    can_previous: Arc<AtomicBool>,
    pub playing: Arc<AtomicBool>,
}
impl Service {
    pub fn new(path: &Path, ctx: &egui::Context) -> Result<Self, String> {
        let mut backend = Backend {
            account: Account::init(path)?,
            data: path.to_owned(),
            servers: vec![],
        };
        let (tx, work) = mpsc::channel::<Job>();
        let (events, rx) = mpsc::channel::<ResultMsg>();
        let sender = events.clone();
        let wake = ctx.clone();
        thread::Builder::new()
            .name("Compte".into())
            .spawn(move || {
                for job in work {
                    if sender.send(backend.run(job)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            })
            .map_err(|_| "Impossible de démarrer la connexion.")?;
        let sender = events.clone();
        let wake = ctx.clone();
        let page_serial = Arc::new(AtomicU64::new(0));
        let latest = page_serial.clone();
        let pages = Latest::new(move |(source, view, serial): (Source, View, u64)| {
            let current = || latest.load(Ordering::Acquire) == serial;
            if !current() {
                return;
            }
            let reply = match source {
                Source::Files(folder) => match view.mode {
                    "offline" => offline::page(&folder, view.start),
                    "file" => offline::find(&folder, &view.id),
                    _ => Err("Reconnectez le serveur pour afficher cette page.".into()),
                },
                Source::Remote(server) => match view.mode {
                    "tuners" => features::tuners(&server),
                    "channels" => features::channels(&server, &view.id, view.start),
                    "guide" => features::guide(&server, &view.id, &view.term, view.start),
                    "sessions" | "history" => {
                        features::activity(&server, view.mode == "history", view.start)
                    }
                    "choose-list" => library::page(&server, "playlists", "", "", view.start),
                    "detail" => library::details(&server, &view.id),
                    "person" => {
                        let result = view
                            .subject
                            .as_deref()
                            .ok_or_else(|| "Personne introuvable.".to_owned())
                            .and_then(|person| library::filmography(&server, person, &current));
                        if current() {
                            let _ = sender.send(Ok(Update::Filmography(serial, false, result)));
                            wake.request_repaint();
                        }
                        return;
                    }
                    "home" => home(|mode| library::page_while(&server, mode, "", "", 0, &current)),
                    mode => library::page_while(
                        &server, mode, &view.id, &view.term, view.start, &current,
                    ),
                },
            };
            if !current() {
                return;
            }
            let _ = sender.send(Ok(match reply {
                Ok(data) => Update::Page(serial, data),
                Err(e) => Update::Failed(serial, e),
            }));
            wake.request_repaint();
        })?;
        // A slow library or public catalog must not block Watchlist checks.
        let worker = || {
            let sender = events.clone();
            let wake = ctx.clone();
            Latest::new(move |work: Box<dyn FnOnce() -> Update + Send>| {
                let _ = sender.send(Ok(work()));
                wake.request_repaint();
            })
        };
        Ok(Self {
            pages,
            page_serial,
            watchlist: worker()?,
            recommendations: worker()?,
            tx,
            rx,
            events,
            ctx: ctx.clone(),
            stop: Arc::new(AtomicBool::new(false)),
            cancelled: Arc::new(AtomicBool::new(false)),
            previous_request: Arc::new(AtomicBool::new(false)),
            can_previous: Arc::new(AtomicBool::new(false)),
            playing: Arc::new(AtomicBool::new(false)),
        })
    }
    pub fn submit(&self, job: Job) -> bool {
        self.tx.send(job).is_ok()
    }
    pub fn fetch(&self, server: Source, view: View, serial: u64) {
        self.page_serial.store(serial, Ordering::Release);
        self.pages.push((server, view, serial));
    }
    pub fn watchlist(&self, work: impl FnOnce() -> Update + Send + 'static) {
        self.watchlist.push(Box::new(work));
    }
    pub fn recommendations(&self, work: impl FnOnce() -> Update + Send + 'static) {
        self.recommendations.push(Box::new(work));
    }
    pub fn change(
        &self,
        serial: u64,
        work: impl FnOnce() -> Result<&'static str, String> + Send + 'static,
    ) {
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::spawn(move || {
            let _ = sender.send(Ok(Update::Edit(serial, work())));
            wake.request_repaint();
        });
    }
    pub fn positions(&self, serial: u64, root: PathBuf, server: Server, id: String) {
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::spawn(move || {
            let result = offline::Resume::compare(&root, &server, &id);
            let _ = sender.send(Ok(Update::Positions(serial, result)));
            wake.request_repaint();
        });
    }
    pub fn index_downloads(&self, root: PathBuf) -> Result<(), String> {
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::Builder::new()
            .name("Copies locales".into())
            .spawn(move || {
                let _ = sender.send(Ok(Update::DownloadIndex(offline::completed_ids(&root))));
                wake.request_repaint();
            })
            .map(|_| ())
            .map_err(|_| "Impossible de vérifier les téléchargements.".into())
    }

    pub fn download(
        &self,
        root: PathBuf,
        server: Server,
        item: Value,
        cancel: Arc<AtomicBool>,
    ) -> Result<(), String> {
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        let id = item["id"]
            .as_str()
            .ok_or("Titre sans identifiant.")?
            .to_owned();
        thread::Builder::new()
            .name("Copie locale".into())
            .spawn(move || {
                let result = offline::download(&root, &server, &item, &cancel, |bytes, total| {
                    let _ = sender.send(Ok(Update::Progress(id.clone(), bytes, total)));
                    wake.request_repaint();
                });
                let _ = sender.send(Ok(Update::Download(id, result)));
                wake.request_repaint();
            })
            .map(|_| ())
            .map_err(|_| "Impossible de démarrer le téléchargement.".into())
    }
    pub fn live(
        &self,
        s: Server,
        provider: String,
        number: String,
        title: String,
        options: PlaybackOptions,
    ) {
        self.special(move |stop| session::live(s, &provider, &number, &title, &options, stop));
    }
    fn special(&self, run: impl FnOnce(&AtomicBool) -> Result<(), String> + Send + 'static) {
        if self.playing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop.store(false, Ordering::Release);
        let stop = self.stop.clone();
        let busy = self.playing.clone();
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::spawn(move || {
            let result = run(&stop).map(|_| Update::End(true));
            busy.store(false, Ordering::Release);
            let _ = sender.send(Ok(result.unwrap_or_else(Update::PlaybackFailed)));
            wake.request_repaint();
        });
    }
    pub fn discard_pages(&self) {
        // Stop obsolete multi-page loads between HTTP requests. Playback and
        // downloads have their own lifetimes and must continue independently.
        self.page_serial.fetch_add(1, Ordering::AcqRel);
        self.pages.clear();
        self.watchlist.clear();
        self.recommendations.clear();
    }
    #[cfg(test)]
    pub fn send_test_update(&self, result: ResultMsg) {
        self.events.send(result).unwrap();
    }
    pub fn interrupt(&self, skip: bool) {
        if !skip {
            self.cancelled.store(true, Ordering::Release);
        }
        self.previous_request.store(false, Ordering::Release);
        self.stop.store(true, Ordering::Release);
    }
    pub fn has_previous(&self) -> bool {
        self.can_previous.load(Ordering::Acquire)
    }
    pub fn previous(&self) {
        if self.has_previous() {
            self.previous_request.store(true, Ordering::Release);
            self.stop.store(true, Ordering::Release);
        }
    }
    pub fn play(&self, source: Source, mut queue: Queue, options: PlaybackOptions) {
        if self.playing.swap(true, Ordering::AcqRel) {
            return;
        }
        self.stop.store(false, Ordering::Release);
        self.cancelled.store(false, Ordering::Release);
        self.previous_request.store(false, Ordering::Release);
        let previous_request = self.previous_request.clone();
        let can_previous = self.can_previous.clone();
        let cancelled = self.cancelled.clone();
        let stop = self.stop.clone();
        let playing = self.playing.clone();
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::spawn(move || {
            let mut run = || -> ResultMsg {
                let mut synced = true;
                let mut playback = Playback::new(&stop);
                while !cancelled.load(Ordering::Acquire) {
                    let Some(item) = queue.next(&source)? else {
                        break;
                    };
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    let more = queue.has_more();
                    let previous_title = queue.previous_title().map(str::to_owned);
                    can_previous.store(previous_title.is_some(), Ordering::Release);
                    if sender
                        .send(Ok(Update::Playing(item.title.clone(), more)))
                        .is_err()
                    {
                        break;
                    }
                    wake.request_repaint();
                    // A next page enables Skip without fetching it just to show a title.
                    let remote = matches!(&source, Source::Remote(_));
                    let current = PlaybackOptions {
                        distant_server: matches!(&source, Source::Remote(server) if server.is_remote()),
                        previous_request: Some(previous_request.clone()),
                        previous_title,
                        download_item: remote.then(|| item.download_item()),
                        download_available: remote && options.download_available,
                        next_title: queue
                            .first()
                            .map(|entry| entry.title.clone())
                            .or_else(|| more.then(String::new)),
                        ..options.clone()
                    };
                    let result = match &source {
                        Source::Remote(server) => {
                            session::play(server.clone(), item, &current, &mut playback)
                        }
                        Source::Files(root) => session::file(root, &item, &current, &mut playback)
                            .map(|finished| (finished, true)),
                    };
                    can_previous.store(false, Ordering::Release);
                    let interrupted = stop.swap(false, Ordering::AcqRel);
                    if let Ok((_, ok)) = result {
                        synced &= ok;
                    }
                    if cancelled.load(Ordering::Acquire) {
                        break;
                    }
                    if interrupted {
                        if previous_request.swap(false, Ordering::AcqRel) {
                            queue.previous();
                        }
                        continue;
                    }
                    let (ended, _) = result?;
                    if !ended {
                        break;
                    }
                }
                Ok(Update::End(synced))
            };
            let outcome = run();
            can_previous.store(false, Ordering::Release);
            playing.store(false, Ordering::Release);
            let _ = sender.send(Ok(outcome.unwrap_or_else(Update::PlaybackFailed)));
            wake.request_repaint();
        });
    }
}

#[path = "tv_playback.rs"]
mod tv_playback;
pub(crate) use tv_playback::channel_index;

#[cfg(test)]
#[path = "../qa/server_choice.rs"]
mod server_choice;

#[cfg(test)]
mod tests {
    use super::*;

    fn resource(id: &str, name: &str) -> Resource {
        Resource::from_response(&json!([{
            "provides":"server", "clientIdentifier":id, "name":name, "accessToken":"fixture"
        }]))
        .unwrap()
        .pop()
        .unwrap()
    }

    fn connection_failure(message: &str, retryable: bool) -> ConnectError {
        ConnectError {
            message: message.into(),
            retryable,
        }
    }

    #[test]
    fn connect_refreshes_only_the_same_server_and_retries_once() {
        let mut servers = vec![resource("a", "Studio")];
        let mut attempts = Vec::new();
        let result = connect_selected(
            &mut servers,
            "a",
            || Ok(vec![resource("b", "Studio"), resource("a", "NAS")]),
            |r, retry| {
                assert_eq!(r.client_identifier, "a");
                attempts.push((r.name.clone(), retry));
                Err::<(), _>(connection_failure(
                    if retry { "Dernier" } else { "Premier" },
                    true,
                ))
            },
        );
        assert_eq!(result.unwrap_err(), "Dernier");
        assert_eq!(
            attempts,
            [("Studio".to_owned(), false), ("NAS".to_owned(), true)]
        );
        assert_eq!(servers.len(), 2);
    }

    #[test]
    fn connect_uses_fresh_name_and_preserves_cache_if_refresh_fails() {
        let mut servers = vec![resource("a", "Studio")];
        let failed = connect_selected(
            &mut servers,
            "a",
            || Err("Plex indisponible".into()),
            |_, _| Err::<(), _>(connection_failure("Hors ligne", true)),
        )
        .unwrap_err();
        assert!(failed.contains("Hors ligne") && failed.contains("Plex indisponible"));
        let connected = connect_selected(
            &mut servers,
            "a",
            || Ok(vec![resource("a", "NAS")]),
            |_, retry| {
                if retry {
                    Ok(())
                } else {
                    Err(connection_failure("Hors ligne", true))
                }
            },
        )
        .unwrap();
        assert_eq!(connected.1, "NAS");
    }

    #[test]
    fn connect_never_retries_an_explicit_refusal_or_a_missing_server() {
        let mut servers = vec![resource("a", "Studio")];
        let refused = connect_selected(
            &mut servers,
            "a",
            || panic!("unexpected refresh"),
            |_, _| Err::<(), _>(connection_failure("Accès refusé", false)),
        );
        assert_eq!(refused.unwrap_err(), "Accès refusé");
        let removed = connect_selected(
            &mut servers,
            "a",
            || Ok(vec![resource("b", "Studio")]),
            |_, retry| {
                assert!(!retry);
                Err::<(), _>(connection_failure("Hors ligne", true))
            },
        );
        assert!(removed.unwrap_err().contains("Actualiser"));
        assert_eq!(servers[0].client_identifier, "b");
    }

    #[test]
    fn home_keeps_only_rows_lost_to_network_failure() {
        let previous = json!({"resume":{"items":[1]},"recentMovies":{"items":[2]},"recentShows":{"items":[3]}});
        let mut data = home(|mode| match mode {
            "resume" => Err("Accès refusé".into()),
            "recent-movies" => Ok(json!({"items":[]})),
            _ => Err(crate::server::OFFLINE.into()),
        })
        .unwrap();
        assert!(restore_rows(&mut data, &previous));
        assert!(data["resume"].is_null());
        assert_eq!(data["recentMovies"]["items"], json!([]));
        assert_eq!(data["recentShows"]["items"], json!([3]));
    }

    #[test]
    fn home_keeps_independent_rows_when_one_endpoint_is_unavailable() {
        let rows = home(|mode| match mode {
            "resume" => Err("Reprise indisponible.".into()),
            "recent-movies" => Ok(json!({"items":[{"kind":"movie"}]})),
            "recent-shows-preview" => Ok(json!({"items":[{"kind":"show"}]})),
            _ => panic!("unexpected mode {mode}"),
        })
        .unwrap();
        assert!(rows["resume"].is_null());
        assert_eq!(rows["recentMovies"]["items"][0]["kind"], "movie");
        assert_eq!(rows["recentShows"]["items"][0]["kind"], "show");
        assert_eq!(
            home(|_| Err("indisponible".into())).unwrap_err(),
            "indisponible"
        );
    }

    #[test]
    fn previous_and_next_interrupt_only_the_active_title_stop_ends_the_queue() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            time::Duration,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server::local(
            &format!("http://{}", listener.local_addr().unwrap()),
            "demo",
        );
        let (incoming, connections) = mpsc::channel();
        let accept = thread::spawn(move || {
            for socket in listener.incoming().take(3) {
                if incoming.send(socket).is_err() {
                    break;
                }
            }
        });
        let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target/qa")
            .join(uuid::Uuid::new_v4().simple().to_string());
        std::fs::create_dir_all(&folder).unwrap();
        let service = Service::new(&folder, &egui::Context::default()).unwrap();
        let page = json!({"items":[
            {"id":"1","title":"A","kind":"track"},
            {"id":"2","title":"B","kind":"track"},
            {"id":"3","title":"C","kind":"track"}
        ]});
        let queue = Queue::from_playlist(&View::new("playlist", "Liste"), &page, 1);
        service.play(Source::Remote(server), queue, PlaybackOptions::default());
        let timeout = Duration::from_secs(5);
        for (i, (id, name)) in [("2", "B"), ("1", "A"), ("2", "B")].into_iter().enumerate() {
            let Ok(Update::Playing(title, more)) = service.rx.recv_timeout(timeout).unwrap() else {
                panic!("no title")
            };
            assert_eq!(title, name);
            assert!(more);
            assert_eq!(service.has_previous(), i != 1);
            // Hold the metadata response until the transport command arrives.
            // The player never receives a stream and cannot create any window.
            let mut socket = connections.recv_timeout(timeout).unwrap().unwrap();
            socket.set_read_timeout(Some(timeout)).unwrap();
            let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
            assert!(
                lines
                    .next()
                    .unwrap()
                    .starts_with(&format!("GET /library/metadata/{id} "))
            );
            for line in lines {
                if line.is_empty() {
                    break;
                }
            }
            match i {
                0 => service.previous(),
                1 => service.interrupt(true),
                _ => service.interrupt(false),
            }
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
        }
        assert!(matches!(
            service.rx.recv_timeout(timeout).unwrap(),
            Ok(Update::End(true))
        ));
        assert!(!service.has_previous());
        assert!(!service.playing.load(Ordering::Acquire));
        accept.join().unwrap();
        std::fs::remove_file(folder.join("device-id")).unwrap();
        std::fs::remove_dir(folder).unwrap();
    }

    #[test]
    fn unique_offline_profile() {
        let base = Path::new("root");
        assert_ne!(
            folder(base, "143_nas").unwrap(),
            folder(base, "144_nas").unwrap()
        );
        for v in ["4_..", "../", "42_z/x", "1_a:b", "bad_33", "4_"] {
            assert!(folder(base, v).is_err());
        }
    }
    #[test]
    fn fast_navigation_keeps_only_the_last_request() {
        let (tx, rx) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let queue = Latest::new(move |page: u32| {
            tx.send(page).unwrap();
            if page < 200 {
                wait.recv().unwrap();
            }
        })
        .unwrap();
        let timeout = std::time::Duration::from_secs(3);
        queue.push(1);
        assert_eq!(rx.recv_timeout(timeout).unwrap(), 1);
        for id in 2..100 {
            queue.push(id);
        }
        release.send(()).unwrap();
        assert_eq!(rx.recv_timeout(timeout).unwrap(), 99);
        queue.push(199);
        queue.clear();
        queue.push(200);
        release.send(()).unwrap();
        assert_eq!(rx.recv_timeout(timeout).unwrap(), 200);
    }
}
