//! Native commands operate on RustFlix's existing session, library and playback queue.
//! Only the UI's reduced Plex descriptors are returned, never Account or Server.
use super::*;
use crate::{
    features::{self, Edit},
    library,
    queue::{Queue, title},
};
use extras::Confirm;
use serde_json::json;
use std::sync::OnceLock;

type Reply = Result<Value, String>;

fn validate(action: &str, a: &Value) -> Result<(), String> {
    static SPEC: OnceLock<Vec<Value>> = OnceLock::new();
    let actions = SPEC.get_or_init(|| {
        serde_json::from_str(include_str!("../rustpilot.json")).expect("catalogue RustFlix")
    });
    let spec = actions
        .iter()
        .find(|s| s["name"] == action)
        .ok_or("Commande RustFlix inconnue.")?;
    let fields = spec["args"].as_object().ok_or("Schéma absent.")?;
    let args = a.as_object().ok_or("Objet attendu.")?;
    if args
        .keys()
        .any(|k| !fields.keys().any(|f| f.trim_end_matches('?') == k))
    {
        return Err("Argument inconnu.".into());
    }
    for (field, kind) in fields {
        let key = field.trim_end_matches('?');
        let Some(v) = args.get(key) else {
            if field.ends_with('?') {
                continue;
            }
            return Err(format!("Argument requis : {key}."));
        };
        let ok = match kind.as_str() {
            Some("string") => v.as_str().is_some_and(|s| {
                !s.trim().is_empty() && s.len() <= 512 && !s.chars().any(char::is_control)
            }),
            Some("boolean") => v.is_boolean(),
            Some("integer") => v.is_i64(),
            Some("number") => v.is_number(),
            _ => false,
        };
        if !ok {
            return Err(format!("Argument invalide : {key}."));
        }
    }
    if fields.contains_key("confirm") && a["confirm"] != true {
        return Err("Confirmation explicite requise (confirm=true).".into());
    }
    Ok(())
}

fn integer(a: &Value, key: &str, default: u32) -> Result<u32, String> {
    match a.get(key) {
        None => Ok(default),
        Some(v) => v
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("{key} hors limites.")),
    }
}

fn valid_page_start(mode: &str, start: u32) -> bool {
    // Discover requests one extra result to check whether there is another page.
    start <= u32::MAX - library::PAGE_SIZE - u32::from(mode == "discover")
}

fn view_for(action: &str, a: &Value) -> Result<View, String> {
    let id = value(a, "id");
    let term = value(a, "term").trim();
    let mode = if action == "catalog.search" {
        match value(a, "scope") {
            "" | "server" => "search",
            "plex" => "discover",
            _ => return Err("Indiquez server ou plex pour scope.".into()),
        }
    } else {
        value(a, "mode")
    };
    let (mode, label) = match mode {
        "search" if action == "catalog.search" => ("search", "Recherche"),
        "discover" if action == "catalog.search" => ("discover", "Recherche Plex"),
        "home" => ("home", "Accueil"),
        "recent" | "recent-movies" => ("recent-movies", "Films récemment ajoutés"),
        "recent-shows" => ("recent-shows", "Séries récemment ajoutées"),
        "resume" => ("resume", "Reprendre"),
        "watchlist" => ("watchlist", "Watchlist Plex"),
        "recommendations" => ("recommendations", "Recommandations"),
        "playlists" => ("playlists", "Listes de lecture"),
        "tv" => ("tv", "TV en direct"),
        "tuners" => ("tuners", "Tuners Plex"),
        "sessions" => ("sessions", "Activité"),
        "history" => ("history", "Historique"),
        "offline" => ("offline", "Téléchargements"),
        "section" => ("section", "Bibliothèque"),
        "collections" => ("collections", "Collections"),
        "collection" => ("collection", "Collection"),
        "playlist" => ("playlist", "Liste de lecture"),
        "children" => ("children", "Contenu"),
        "season" => ("season", "Saison"),
        "detail" => ("detail", "Fiche"),
        "file" => ("file", "Copie locale"),
        "channels" => ("channels", "Chaînes"),
        "guide" => ("guide", "Guide TV"),
        _ => return Err("Vue inconnue.".into()),
    };
    match mode {
        "channels" | "guide" if !features::provider(id) => return Err("Tuner non reconnu.".into()),
        "channels" | "guide" => (),
        "section" | "collections" | "collection" | "playlist" | "children" | "season"
        | "detail" | "file" => {
            library::checked(id)?;
        }
        _ if !id.is_empty() => return Err("Cette vue ne prend pas d’identifiant.".into()),
        _ => (),
    }
    match mode {
        "section" if !matches!(term, "" | "recent" | "unwatched" | "rating" | "title") => {
            return Err("Tri de bibliothèque inconnu.".into());
        }
        "guide" if !features::code(term) => return Err("Clé de chaîne invalide.".into()),
        "recommendations"
            if !matches!(term, "" | "popular" | "rankings")
                && crate::recommendations::platform(term).is_none() =>
        {
            return Err("Sélection ou plateforme inconnue.".into());
        }
        "guide" | "search" | "discover" | "section" | "recommendations" => (),
        _ if !term.is_empty() => return Err("Filtre non disponible pour cette vue.".into()),
        _ => (),
    }
    let start = integer(a, "start", 0)?;
    if !valid_page_start(mode, start)
        || (start != 0
            && matches!(
                mode,
                "season" | "home" | "tv" | "tuners" | "detail" | "file" | "recommendations"
            ))
    {
        return Err("Décalage non valide pour cette vue.".into());
    }
    let mut view = View::new(mode, label).with_id(id);
    view.start = start;
    view.term = term.to_owned();
    Ok(view)
}

// A Discover card can have a cached full cast. Only expose the people of
// the open title, and only through the temporary ids returned by read_page.
fn descriptor(row: &Value) -> Value {
    let Some(fields) = row.as_object() else {
        return Value::Null;
    };
    Value::Object(
        fields
            .iter()
            .filter(|(key, _)| {
                !matches!(
                    key.as_str(),
                    "art" | "thumb" | "still" | "source" | "people"
                )
            })
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    )
}

fn page(data: &Value, a: &Value) -> Reply {
    let count = integer(a, "limit", 48)? as usize;
    let offset = integer(a, "offset", 0)? as usize;
    if !(1..=100).contains(&count) {
        return Err("limit doit être compris entre 1 et 100.".into());
    }
    let list = rows(&data["items"]);
    let end = (offset + count).min(list.len());
    let mut items = Vec::new();
    for row in list.get(offset..end).unwrap_or_default() {
        let mut item = descriptor(row);
        if let Some(summary) = item["summary"].as_str().filter(|s| s.len() > 1200) {
            item["summary"] = summary.chars().take(1200).collect::<String>().into();
        }
        items.push(item);
    }
    Ok(
        json!({"items":items,"offset":offset,"more_offset":(end<list.len()).then_some(end),
        "total":data["total"],"next":data["next"]}),
    )
}

impl Luma {
    fn transfers(&self) -> Vec<Value> {
        self.extra
            .downloads
            .active
            .iter()
            .map(|job| {
                let mut item = job.transfer.status();
                item["cancelling"] = job.cancel.load(Ordering::Acquire).into();
                item
            })
            .collect()
    }

    fn download_list(&self, args: &Value) -> Reply {
        let queue = &self.extra.downloads;
        let offset = integer(args, "offset", 0)? as usize;
        let limit = integer(args, "limit", 48)? as usize;
        if !(1..=100).contains(&limit) {
            return Err("limit doit être compris entre 1 et 100.".into());
        }
        let waiting: Vec<_> = queue
            .waiting
            .iter()
            .skip(offset)
            .take(limit)
            .map(|job| json!({"title":job.transfer.title, "id":job.transfer.id}))
            .collect();
        let end = offset + waiting.len();
        Ok(
            json!({"transfers":self.transfers(), "checking":queue.checking,
            "parallel":download_queue::PARALLEL,"queued":queue.waiting.len(),
            "waiting":waiting,"offset":offset,"next":(end < queue.waiting.len()).then_some(end)}),
        )
    }

    fn status(&self) -> Value {
        let screen = match self.screen {
            Screen::Login => "login",
            Screen::Pair => "pair",
            Screen::Profiles => "profiles",
            Screen::Protected => "protected",
            Screen::Servers => "servers",
            Screen::Library => "library",
            Screen::Settings => "settings",
        };
        let transfers = self.transfers();
        let choices = if matches!(self.screen, Screen::Profiles | Screen::Servers) && !self.busy {
            self.choices.as_slice()
        } else {
            &[]
        };
        let picker = self.screen == Screen::Servers || self.tv_from_picker();
        let navigation = if picker && !self.tv_restricted() {
            vec![json!({"mode":"tv","id":"","title":"TV en direct"})]
        } else if matches!(self.screen, Screen::Library | Screen::Settings) {
            catalog::navigation(&self.info, self.extra.local)
                .map(|(mode, id, title, _)| json!({"mode":mode,"id":id,"title":title}))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let watchlist = match &self.membership {
            Membership::Known { listed, .. } => json!({"id":self.view.id, "listed":listed}),
            Membership::Checking => json!({"id":self.view.id, "checking":true}),
            Membership::Failed(e) => json!({"id":self.view.id, "error":e}),
            Membership::Unmatched => json!({"id":self.view.id, "unmatched":true}),
            Membership::Hidden => Value::Null,
        };
        json!({
            "version":env!("CARGO_PKG_VERSION"),"screen":screen,"busy":self.busy || self.starting,"choices":choices,
            "theme":{"background":BG.to_array(),"sidebar":BAR.to_array(),"custom_frame":self.custom_frame},
            "navigation":navigation,
            "watchlist":watchlist,
            "homeGrid":self.home_grid,"gridEditing":self.grid_editor.is_some(),
            "server":if picker { &Value::Null } else { &self.info },"local":self.extra.local,"downloads":self.extra.root.is_some(),
            "transfer":transfers.first(),"transfers":transfers,"queued":self.extra.downloads.waiting.len(),
            "checkingDownloads":self.extra.downloads.checking,"editing":self.extra.editing,"loading":self.loading,
            "view":{"mode":self.view.mode,"id":if self.view.mode == "person" { "" } else { &self.view.id },"term":self.view.term,"start":self.view.start,
                "photo":self.extra.photo,"serial":self.serial,"version":self.extra.version,"bitrate":self.extra.bitrate},
            "playing":self.playing,"can_skip":self.can_skip,"can_previous":self.api.has_previous(),
            "notice":self.extra.notice.filter(|(_,t)|Instant::now()<*t).map(|(s,_)|s),
            "error":self.error
        })
    }

    fn credit_title(&self) -> Option<&Value> {
        match self.view.mode {
            "detail" => Some(&self.data),
            "children" => self.data.get("series"),
            "discover" | "plex-title" => {
                let id = self.discover_detail.as_deref()?;
                rows(&self.data["items"])
                    .iter()
                    .find(|item| item["id"] == id)
            }
            _ => None,
        }
    }

    fn recommendation_guid(&self) -> Option<&str> {
        if self.view.mode != "recommendation"
            || self.loading
            || self.extra.local
            || self.server.is_none()
            || self.info["profileRestricted"] == true
            || self.data["id"] != self.view.id
        {
            return None;
        }
        let guid = value(&self.data, "plexId");
        (crate::watchlist::kind(guid)? == value(&self.data, "kind")).then_some(guid)
    }

    fn read_page(&self, a: &Value) -> Reply {
        if self.loading {
            return Err("Chargement en cours. Consultez state.".into());
        }
        if self.data.is_null() {
            return Err("Catalogue indisponible. Consultez state.".into());
        }
        if self.view.mode == "home" {
            return match value(a, "group") {
                "" => Ok(json!({"resume":page(&self.data["resume"],a)?,
                        "recentMovies":page(&self.data["recentMovies"],a)?,
                        "recentShows":page(&self.data["recentShows"],a)?})),
                "recent" => page(&self.data["recentMovies"], a),
                group @ ("resume" | "recentMovies" | "recentShows") => page(&self.data[group], a),
                _ => Err("Groupe inconnu.".into()),
            };
        }
        if a.get("group").is_some() {
            return Err("group est réservé à l’accueil.".into());
        }
        let mut result = if matches!(self.view.mode, "file" | "detail" | "recommendation") {
            descriptor(&self.data)
        } else {
            page(&self.data, a)?
        };
        if let Some(guid) = self.recommendation_guid() {
            result["detailId"] = format!("info:{guid}").into();
        }
        if matches!(self.view.mode, "discover" | "watchlist")
            && let Some(items) = result["items"].as_array_mut()
        {
            for item in items {
                let id = value(item, "id");
                if crate::watchlist::kind(id).is_some() {
                    item["detailId"] = format!("info:{id}").into();
                }
            }
        }
        if self.view.mode == "children" {
            result["seriesPending"] = (self.data["seriesPending"] == true).into();
        }
        if let Some(title) = self.credit_title() {
            if matches!(self.view.mode, "discover" | "plex-title") {
                result["creditRequest"] = (self.data["creditRequest"] == title["id"]).into();
            }
            if self.view.mode != "detail" {
                for key in ["id", "kind", "title", "summary", "tagline", "facts"] {
                    result[key] = title[key].clone();
                }
            }
            result["people"] = Value::Array(
                rows(&title["people"])
                    .iter()
                    .enumerate()
                    .map(|(index, person)| {
                        json!({
                            "id":format!("credit:{index}"), "name":person["name"],
                            "job":person["job"], "role":person["role"],
                        })
                    })
                    .collect(),
            );
        }
        if self.view.mode == "person" {
            result["name"] = self.view.title.clone().into();
            for key in ["serverPending", "plexPending"] {
                result[key] = self.data[key].clone();
            }
            for key in ["bio", "born", "died", "birthplace"] {
                result[key] = self.data["global"][key].clone();
            }
            result["partial"] = ["local", "global"]
                .iter()
                .any(|&source| {
                    self.data[source]["partial"] == true || self.data[source]["failed"] == true
                })
                .into();
        }
        if self.view.mode == "offline" {
            // Pagination and selection always refer to completed files only.
            let transfers = self.transfers();
            result["transfer"] = transfers.first().cloned().unwrap_or(Value::Null);
            result["transfers"] = Value::Array(transfers);
            result["queued"] = self.extra.downloads.waiting.len().into();
        }
        Ok(result)
    }

    fn item(&self, id: &str) -> Reply {
        if self.loading || self.data.is_null() {
            return Err("Page non disponible.".into());
        }
        std::iter::once(self.data.as_ref())
            .chain(rows(&self.data["items"]))
            .chain(rows(&self.data["resume"]["items"]))
            .chain(rows(&self.data["recentMovies"]["items"]))
            .chain(rows(&self.data["recentShows"]["items"]))
            .find(|row| row["id"] == id)
            .cloned()
            .ok_or_else(|| "Identifiant absent de la page actuelle.".into())
    }

    fn pilot_session(&mut self, action: &str, a: &Value) -> Result<(), String> {
        if self.extra.editing || self.extra.downloads.busy() || !self.playing.is_empty() {
            return Err("Terminez l’opération ou la lecture en cours.".into());
        }
        let id = value(a, "id");
        let choices = || {
            self.choices
                .iter()
                .find(|s| s["id"] == id)
                .ok_or("Choix indisponible.")
        };
        match action {
            "session.restore" if self.screen == Screen::Login => self.submit(Job::Restore),
            "session.restore" if self.extra.local => self.leave(Job::Restore),
            "session.pair" if self.screen == Screen::Login => self.submit(Job::Begin),
            "session.offline" if matches!(self.screen, Screen::Login | Screen::Servers) => {
                self.submit(Job::Offline)
            }
            "session.logout" if !matches!(self.screen, Screen::Login | Screen::Pair) => {
                self.leave(Job::Logout)
            }
            "profiles.list"
                if !self.extra.local && !matches!(self.screen, Screen::Login | Screen::Pair) =>
            {
                self.leave(Job::Profiles)
            }
            "profiles.select" if self.screen == Screen::Profiles => {
                let protected = choices()?["protected"] == true;
                self.choose_profile(id.into(), protected);
                if protected {
                    return Ok(());
                }
            }
            "servers.list"
                if !self.extra.local
                    && matches!(
                        self.screen,
                        Screen::Library | Screen::Settings | Screen::Servers
                    ) =>
            {
                self.leave(Job::Servers)
            }
            "servers.select" if self.screen == Screen::Servers => {
                choices()?;
                self.submit(Job::Connect {
                    id: id.into(),
                    remember: a["remember"] == true,
                });
            }
            "servers.remember"
                if !self.extra.local
                    && self.server.is_some()
                    && matches!(self.screen, Screen::Library | Screen::Settings) =>
            {
                self.set_server_preference(a["enabled"] == true);
            }
            _ => return Err("Sélection non disponible sur cet écran. Consultez state.".into()),
        }
        if !self.busy {
            return Err("Service de compte indisponible.".into());
        }
        Ok(())
    }

    fn pilot_edit(&mut self, action: &str, a: &Value) -> Result<(), String> {
        if self.extra.editing {
            return Err("Modification déjà en cours.".into());
        }
        let server = self.server.as_ref().ok_or("Serveur déconnecté.")?;
        let key = |k: &str| library::checked(value(a, k)).map(str::to_owned);
        let name = || {
            let n = value(a, "name").trim();
            if n.is_empty() || n.chars().count() > 100 {
                return Err("Nom de liste invalide.");
            }
            Ok(n.to_owned())
        };
        let change = match action {
            "catalog.scan" => {
                let id = key("id")?;
                if !server.owned || !rows(&self.info["sections"]).iter().any(|s| s["id"] == id) {
                    return Err("Bibliothèque inconnue ou non administrée.".into());
                }
                Edit::Scan(id)
            }
            "media.watch" => Edit::Watch(key("id")?, a["watched"] == true),
            "media.rate" => {
                let rating = integer(a, "rating", 0)?;
                if !(1..=10).contains(&rating) {
                    return Err("Note attendue de 1 à 10.".into());
                }
                Edit::Rate(key("id")?, rating as u8)
            }
            "playlist.create" => Edit::Create(name()?, key("id")?, a["audio"] == true),
            "playlist.rename" => Edit::Rename(key("list")?, name()?),
            "playlist.add" => Edit::Add(key("list")?, key("id")?),
            "playlist.remove" => Edit::Remove(key("list")?, key("entry")?),
            "playlist.delete" => Edit::Delete(key("list")?),
            _ => return Err("Modification inconnue.".into()),
        };
        let after = matches!(
            change,
            Edit::Delete(_) | Edit::Rename(..) | Edit::Create(..)
        )
        .then(|| View::new("playlists", "Listes de lecture"));
        self.edit(change, after);
        Ok(())
    }

    fn pilot_quality(&mut self, a: &Value) -> Result<(), String> {
        if self.view.mode != "detail" || self.loading || self.data.is_null() {
            return Err("Ouvrez une fiche média.".into());
        }
        if a.get("version").is_some() == a.get("bitrate").is_some() {
            return Err("Indiquez version ou bitrate.".into());
        }
        if a.get("version").is_some() {
            let index = integer(a, "version", 0)?;
            if !rows(&self.data["versions"])
                .iter()
                .any(|v| v["index"] == index)
            {
                return Err("Version introuvable.".into());
            }
            self.extra.version = Some(index as usize);
            self.extra.bitrate = 0;
        } else {
            let rate = integer(a, "bitrate", 0)?;
            if !matches!(rate, 0 | 2000 | 4000 | 8000)
                || !matches!(value(&self.data, "kind"), "movie" | "episode")
            {
                return Err("Débit indisponible pour ce média.".into());
            }
            self.extra.bitrate = rate;
        }
        Ok(())
    }

    fn pilot_download(&mut self, action: &str, id: &str) -> Result<(), String> {
        if self.extra.editing {
            return Err("Opération en cours.".into());
        }
        if self.extra.root.is_none() {
            return Err(self.download_problem().into());
        }
        let item = self.item(id)?;
        match action {
            "downloads.start" if matches!(self.view.mode, "detail" | "season") => {
                if !self.server.as_ref().is_some_and(Server::can_download) {
                    return Err("Téléchargement refusé pour ce serveur.".into());
                }
                let target = self.download_selection(item)?;
                self.enqueue_title(&target)?;
            }
            "downloads.remove" if self.view.mode == "file" && self.playing.is_empty() => {
                self.error.clear();
                self.confirm_change(Confirm::RemoveFile(id.into()));
            }
            _ => {
                return Err(
                    "Vérifiez la fiche, le choix de version et la lecture en cours.".into(),
                );
            }
        }
        Ok(())
    }

    fn pilot_play(&mut self, action: &str, a: &Value) -> Result<(), String> {
        if !self.playing.is_empty() || self.loading || self.data.is_null() || self.extra.editing {
            return Err("Lecture, opération ou chargement en cours, ou page indisponible.".into());
        }
        if matches!(
            self.view.mode,
            "watchlist"
                | "discover"
                | "recommendations"
                | "recommendation"
                | "person"
                | "plex-title"
        ) {
            return Err("Ouvrez d’abord le titre sur le serveur avec catalog.select.".into());
        }
        let id = value(a, "id");
        if self.view.mode == "tv" {
            let station = match action {
                "player.live" => rows(&self.data["items"])
                    .iter()
                    .find(|item| item["number"] == value(a, "number"))
                    .map(|item| value(item, "id"))
                    .ok_or("Chaîne inconnue.")?,
                "player.play" => id,
                _ => return Err("Lecture indisponible sur cette page.".into()),
            };
            let id = self
                .tv_channels
                .iter()
                .find(|c| c.id == station)
                .map(|c| c.id)
                .ok_or("Chaîne inconnue.")?;
            return self.play_tv(id);
        }
        match action {
            "player.play" => {
                let item = self.item(id)?;
                let restart = a["restart"] == true;
                if a.get("entry").is_some() && (self.view.mode != "playlist" || restart) {
                    return Err("entry nécessite une liste de lecture sans restart.".into());
                }
                if !matches!(value(&item, "kind"), "movie" | "episode" | "track")
                    || self.view.mode == "offline"
                {
                    return Err("Choisissez un film, épisode ou morceau. Pour une copie locale, ouvrez la fiche file.".into());
                }
                if self.view.mode == "season" && !restart {
                    self.start_queue(Queue::from_season(&self.view, &self.data, &item));
                } else if self.view.mode == "playlist" && !restart {
                    let index = rows(&self.data["items"])
                        .iter()
                        .position(|row| {
                            row["id"] == id
                                && a.get("entry")
                                    .is_none_or(|entry| row["playlistItem"] == *entry)
                        })
                        .ok_or("Titre introuvable.")?;
                    self.start_queue(Queue::from_playlist(&self.view, &self.data, index));
                } else {
                    self.launch(&item, restart);
                }
            }
            "player.queue" => {
                if !Queue::offered(&self.view, rows(&self.data["items"])) {
                    return Err("Lecture en file indisponible sur cette page.".into());
                }
                let make = if a["shuffle"] == true {
                    Queue::shuffled_page
                } else {
                    Queue::page
                };
                self.start_queue(make(&self.view, &self.data));
            }
            "player.live" if self.view.mode == "channels" => {
                let number = value(a, "number");
                let channel = rows(&self.data["items"])
                    .iter()
                    .find(|c| c["number"] == number)
                    .ok_or("Chaîne inconnue.")?;
                let server = self.server.clone().ok_or("Serveur déconnecté.")?;
                self.error.clear();
                self.playing = title(channel);
                self.api.live(
                    server,
                    self.view.id.clone(),
                    number.into(),
                    self.playing.clone(),
                    self.settings.clone(),
                );
            }
            _ => return Err("Lecture indisponible sur cette page.".into()),
        }
        if self.playing.is_empty() {
            return Err("Lecture non démarrée.".into());
        }
        Ok(())
    }

    fn pilot_navigate(&mut self, action: &str, a: &Value) -> Result<(), String> {
        if self.screen == Screen::Servers
            && action == "catalog.open"
            && a["mode"] == "tv"
            && !self.tv_restricted()
        {
            self.reset_catalog(view_for(action, a)?);
            return Ok(());
        }
        if !matches!(self.screen, Screen::Library | Screen::Settings) {
            return Err("Ouvrez d’abord une session.".into());
        }
        match action {
            "catalog.open" | "catalog.search" => {
                let view = view_for(action, a)?;
                if view.mode == "recommendations" && self.info["profileRestricted"] == true {
                    return Err("Recommandations indisponibles pour ce profil.".into());
                }
                if matches!(view.mode, "offline" | "file") {
                    if self.extra.root.is_none() {
                        return Err(self.download_problem().into());
                    }
                } else if self.server.is_none() && (view.mode != "tv" || self.tv_restricted()) {
                    return Err("Serveur déconnecté.".into());
                }
                self.open(view, true);
            }
            "catalog.select" => {
                let id = value(a, "id");
                if let Some(index) = id.strip_prefix("credit:") {
                    if self.loading || self.data["seriesPending"] == true {
                        return Err("Chargement de la fiche en cours.".into());
                    }
                    let person = self
                        .credit_title()
                        .filter(|title| {
                            self.data["creditRequest"].is_null()
                                || self.data["creditRequest"] != title["id"]
                        })
                        .and_then(|title| {
                            let i = index
                                .parse::<usize>()
                                .ok()
                                .filter(|i| i.to_string() == index)?;
                            rows(&title["people"]).get(i)
                        })
                        .filter(|person| !value(person, "name").is_empty())
                        .ok_or("Crédit absent de la fiche affichée.")?
                        .clone();
                    self.open_person(&person);
                    return Ok(());
                }
                if let Some(guid) = id.strip_prefix("info:") {
                    if self.recommendation_guid() == Some(guid) {
                        let mut item = self.data.as_ref().clone();
                        item["id"] = guid.into();
                        if let Membership::Known {
                            guid: known,
                            listed,
                        } = &self.membership
                            && known == guid
                        {
                            item["inWatchlist"] = (*listed).into();
                        }
                        self.open_plex_title(&item);
                        return Ok(());
                    }
                    if !matches!(self.view.mode, "discover" | "watchlist")
                        || crate::watchlist::kind(guid).is_none()
                    {
                        return Err("Fiche Plex indisponible sur cette page.".into());
                    }
                    self.open_plex_title(&self.item(guid)?);
                    return Ok(());
                }
                let item = self.item(id)?;
                if self.view.mode == "recommendations" {
                    self.open_recommendation(&item);
                } else if self.view.mode == "recommendation" {
                    self.open_recommendation_copy(&item)?;
                } else if self.view.mode == "person" && crate::watchlist::kind(id).is_some() {
                    self.open_plex_title(&item);
                } else if matches!(self.view.mode, "watchlist" | "discover" | "plex-title") {
                    self.select_watchlist(id)?;
                } else if self.view.mode == "tv" {
                    self.play_tv(id)?;
                } else if self.view.mode == "tuners" {
                    self.open(View::new("channels", title(&item)).with_id(id), true);
                } else if self.view.mode == "offline" {
                    self.open(View::new("file", title(&item)).with_id(id), true);
                } else if matches!(self.view.mode, "file" | "detail") {
                    return Err("Cette fiche est déjà ouverte.".into());
                } else if item["kind"] == "photo" {
                    if !rows(&self.data["items"]).iter().any(|r| r["id"] == id) {
                        return Err("Ouvrez la liste de photos.".into());
                    }
                    self.screen = Screen::Library;
                    self.extra.photo = Some(id.into());
                } else {
                    self.open(catalog::next_view(&item), true);
                }
            }
            "catalog.refresh" => self.refresh(),
            "catalog.next" => {
                let next = self.data["next"]
                    .as_u64()
                    .and_then(|n| u32::try_from(n).ok())
                    .ok_or("Pas de page suivante.")?;
                if self.loading
                    || next <= self.view.start
                    || !valid_page_start(self.view.mode, next)
                {
                    return Err("Pas de page suivante.".into());
                }
                self.open(
                    View {
                        start: next,
                        ..self.view.clone()
                    },
                    true,
                );
            }
            _ => return Err("Vue indisponible.".into()),
        }
        Ok(())
    }

    fn pilot_settings(&mut self, a: &Value) -> Reply {
        let mut settings =
            serde_json::to_value(&self.settings).map_err(|_| "Réglages illisibles.")?;
        let changes = a.as_object().ok_or("Réglages requis.")?;
        if changes.is_empty() {
            return Err("Indiquez au moins un réglage.".into());
        }
        for (key, v) in changes {
            if !settings[key].is_boolean() || !v.is_boolean() {
                return Err("Réglage inconnu.".into());
            }
            settings[key] = v.clone();
        }
        let mut next: PlaybackOptions =
            serde_json::from_value(settings.clone()).map_err(|_| "Réglages invalides.")?;
        next.remote = self.settings.remote.clone();
        next.surface = self.settings.surface.clone();
        let data = serde_json::to_vec_pretty(&next).map_err(|_| "Réglages invalides.")?;
        std::fs::write(&self.prefs, data).map_err(|_| "Enregistrement impossible.")?;
        self.settings = next;
        Ok(settings)
    }

    pub(super) fn pilot_request(&mut self, action: &str, a: &Value, ctx: &Context) -> Reply {
        validate(action, a)?;
        if action == "state" {
            return Ok(self.status());
        }
        if action == "downloads.list" {
            return self.download_list(a);
        }
        if action == "settings.get" {
            return Ok(json!(self.settings));
        }
        if action == "grid.get" {
            return Ok(json!(self.home_grid));
        }
        if self.closing.is_some() || self.benchmark.is_some() {
            return Err("Fermeture ou mesure en cours.".into());
        }
        if action == "session.cancel" && self.screen == Screen::Pair {
            self.cancel_pairing();
            return Ok(json!({"accepted":true}));
        }
        if self.busy || self.starting {
            return Err("Connexion en cours.".into());
        }
        if self.extra.confirm.is_some() && action != "catalog.back" {
            return Err("Confirmation en attente. Utilisez catalog.back pour annuler.".into());
        }
        if self.grid_editor.is_some()
            && !matches!(
                action,
                "catalog.back"
                    | "catalog.page"
                    | "downloads.cancel"
                    | "settings.set"
                    | "app.fullscreen"
                    | "player.state"
                    | "player.tracks"
            )
        {
            return Err(
                "Grille en cours de modification. Enregistrez-la dans RustFlix ou annulez avec catalog.back."
                    .into(),
            );
        }
        match action {
            "grid.set" | "grid.reset" => {
                let mut grid = self.home_grid;
                if action == "grid.reset" {
                    grid = HomeGrid::default();
                } else {
                    grid.place(value(a, "block"), integer(a, "row", 0)?, value(a, "column"))?;
                }
                self.save_home_grid(grid)?;
                return Ok(json!(self.home_grid));
            }
            "settings.set" => return self.pilot_settings(a),
            "catalog.page" => return self.read_page(a),
            "catalog.back" => self.back(),
            "media.quality" => self.pilot_quality(a)?,
            "watchlist.set" => self.set_watchlist(value(a, "id"), a["listed"] == true)?,
            "catalog.scan" | "media.rate" | "media.watch" => self.pilot_edit(action, a)?,
            "downloads.cancel" => {
                let count = self.extra.downloads.len();
                if count == 0 {
                    return Err("Aucun téléchargement en cours.".into());
                }
                let target = match (a["id"].as_str(), a["all"] == true) {
                    (Some(_), true) => return Err("Choisissez id ou all, pas les deux.".into()),
                    (Some(id), false) => Some(id.to_owned()),
                    (None, true) => None,
                    (None, false) if count == 1 => self
                        .extra
                        .downloads
                        .jobs()
                        .next()
                        .map(|job| job.transfer.id.clone()),
                    (None, false) => {
                        return Err("Précisez le titre avec id ou utilisez all=true.".into());
                    }
                };
                self.cancel_downloads(target.as_deref())?;
            }
            "downloads.season" => self.enqueue_season(value(a, "id"))?,
            "downloads.start" | "downloads.remove" => {
                self.pilot_download(action, value(a, "id"))?
            }
            "player.play" | "player.queue" | "player.live" => self.pilot_play(action, a)?,
            "player.previous" => {
                if !self.api.has_previous() || !self.api.playing.load(Ordering::Acquire) {
                    return Err("Aucun titre précédent.".into());
                }
                self.can_skip = false;
                self.api.previous();
                self.playing = "Passage au précédent…".into();
            }
            "player.download" if self.extra.editing => {
                return Err("Terminez d’abord l’opération en cours.".into());
            }
            "player.stop" | "player.next" => {
                let skip = action == "player.next";
                if !self.api.playing.load(Ordering::Acquire) || (skip && !self.can_skip) {
                    return Err("Lecture ou titre suivant indisponible.".into());
                }
                self.can_skip = false;
                self.api.interrupt(skip);
                self.playing = if skip {
                    "Passage au suivant…"
                } else {
                    "Arrêt de la lecture…"
                }
                .into();
            }
            "app.fullscreen" => {
                ctx.send_viewport_cmd(ViewportCommand::Fullscreen(a["enabled"] == true))
            }
            "app.quit" => {
                if self.extra.downloads.busy()
                    || self.extra.editing
                    || !self.playing.is_empty()
                    || self.loading
                {
                    return Err("Lecture ou opération en cours.".into());
                }
                self.windows.quit(ctx);
            }
            _ if action.starts_with("player.") => return self.settings.remote.request(action, a),
            _ if action.starts_with("playlist.") => self.pilot_edit(action, a)?,
            _ if action.starts_with("catalog.") => self.pilot_navigate(action, a)?,
            _ => self.pilot_session(action, a)?,
        }
        Ok(
            json!({"accepted":true,"serial":self.serial,"loading":self.loading,"editing":self.extra.editing,"busy":self.busy}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    #[test]
    fn tv_from_server_picker_needs_no_dvr_and_keeps_server_choices() {
        isolated(|app, ctx| {
            app.screen = Screen::Servers;
            app.choices = vec![json!({"name":"A"}), json!({"name":"B"})];
            assert!(app.server.is_none());
            app.pilot_request("catalog.open", &json!({"mode":"tv"}), ctx)
                .unwrap();
            assert!(app.tv_from_picker() && !app.loading && app.error.is_empty());
            let state = app.status();
            assert!(state["server"].is_null());
            assert_eq!(rows(&state["navigation"]).len(), 1);
            assert_eq!(state["navigation"][0]["mode"], "tv");
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["total"], crate::tv_channels::CHANNELS.len());
            assert_eq!(page["items"][0]["id"], crate::tv_channels::CHANNELS[0].id);
            assert_eq!(page["items"][0]["number"], "1");
            assert!(!page.to_string().contains("https://"));
            assert!(
                app.pilot_request("catalog.open", &json!({"mode":"tuners"}), ctx)
                    .is_err()
            );
            assert!(
                app.pilot_request("player.live", &json!({"number":"0"}), ctx)
                    .is_err()
            );
            app.pilot_request("catalog.refresh", &json!({}), ctx)
                .unwrap();
            assert_eq!(
                app.pilot_request("catalog.page", &json!({}), ctx).unwrap(),
                page
            );
            app.pilot_request("catalog.back", &json!({}), ctx).unwrap();
            assert!(app.screen == Screen::Servers && app.data.is_null());
            assert_eq!(app.choices.len(), 2);
        });
    }

    #[test]
    fn tnt_refresh_reads_only_local_numbers_and_never_exposes_the_list() {
        isolated(|app, ctx| {
            app.screen = Screen::Servers;
            let path = app.prefs.with_file_name("TNT.m3u");
            let source = &crate::tv_channels::CHANNELS[0].url;
            fs::write(
                &path,
                format!("#EXTM3U\n#EXTINF:-1 tvg-chno=\"7\",hidden\n{source}\n"),
            )
            .unwrap();
            app.tnt_file = Some(path.clone());
            app.pilot_request("catalog.open", &json!({"mode":"tv"}), ctx)
                .unwrap();
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["items"][0]["id"], "tnt-07");
            assert_eq!(page["items"][0]["number"], "7");
            assert_eq!(page["items"][1]["number"], "26");
            assert!(!page.to_string().contains("hidden"));
            assert!(!page.to_string().contains("https://"));
            assert!(
                app.pilot_request("player.live", &json!({"number":"1"}), ctx)
                    .is_err()
            );
            fs::remove_file(path).unwrap();
            app.pilot_request("catalog.refresh", &json!({}), ctx)
                .unwrap();
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["items"][0]["number"], "1");
            assert_eq!(page["total"], crate::tv_channels::CHANNELS.len());
        });
    }

    #[test]
    fn restricted_profile_cannot_start_free_tv_or_enter_it_from_the_picker() {
        isolated(|app, ctx| {
            app.screen = Screen::Servers;
            app.info = json!({"profileRestricted":true});
            assert!(
                app.pilot_request("catalog.open", &json!({"mode":"tv"}), ctx)
                    .is_err()
            );
            app.reset_catalog(View::new("tv", "TV en direct"));
            assert!(rows(&app.data["items"]).is_empty());
            assert!(
                app.pilot_request("player.live", &json!({"number":"1"}), ctx)
                    .is_err()
            );
            assert!(app.playing.is_empty());
        });
    }

    // No eframe application, playback, Windows credentials, or real library.
    fn isolated(run: impl FnOnce(&mut Luma, &Context)) {
        let path = std::env::temp_dir().join(format!("luma-pilot-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&path).unwrap();
        let ctx = Context::default();
        let mut app = Luma::initial(&ctx, path.clone()).unwrap();
        app.starting = false;
        run(&mut app, &ctx);
        drop(app);
        fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn manifest_rejects_unknown_fields_unsafe_ids_and_missing_confirmations() {
        for (command, args) in [
            ("player.command", json!({})),
            ("player.play", json!({"id":"1","url":"file:///bad"})),
            ("session.logout", json!({})),
            ("playlist.delete", json!({"list":"3","confirm":false})),
            ("catalog.scan", json!({"id":"3","confirm":1})),
            ("profiles.select", json!({"id":"3","pin":"1234"})),
            ("profiles.select", json!({"id":"3","remember":true})),
            ("servers.select", json!({"id":"3","remember":"yes"})),
            ("servers.remember", json!({})),
            ("servers.remember", json!({"id":"3","enabled":true})),
            ("settings.set", json!({"next_title":"bad"})),
            ("player.seek", json!({"ms":-0.1})),
        ] {
            assert!(validate(command, &args).is_err());
        }
        for a in [
            json!({"mode":"season","id":"../../1"}),
            json!({"mode":"file","id":"C:/bad"}),
            json!({"mode":"section","id":"3","term":"bad"}),
            json!({"mode":"home","start":1}),
            json!({"mode":"guide","id":"tv.plex.providers.epg.cloud:23","term":"../bad"}),
        ] {
            assert!(view_for("catalog.open", &a).is_err());
        }
        assert!(validate("servers.select", &json!({"id":"3","remember":true})).is_ok());
        assert!(validate("servers.select", &json!({"id":"3"})).is_ok());
        assert!(validate("servers.remember", &json!({"enabled":false})).is_ok());
        assert!(validate("playlist.delete", &json!({"list":"2","confirm":true})).is_ok());
        assert_eq!(
            view_for("catalog.open", &json!({"mode":"season","id":"4"}))
                .unwrap()
                .id,
            "4"
        );
    }

    #[test]
    fn search_scope_is_explicit_and_preserves_server_search_by_default() {
        let query = |args: Value| {
            validate("catalog.search", &args)?;
            view_for("catalog.search", &args)
        };
        let default = query(json!({"term":"Orion"})).unwrap();
        assert_eq!(default.mode, "search");
        assert_eq!(
            default,
            query(json!({"term":"Orion","scope":"server"})).unwrap()
        );
        let plex = query(json!({"term":" Orion ","scope":"plex","start":48})).unwrap();
        assert_eq!(plex.mode, "discover");
        assert_eq!(plex.term, "Orion");
        assert_eq!(plex.start, 48);
        for args in [
            json!({"term":"Orion","scope":"all"}),
            json!({"term":"Orion","scope":false}),
            json!({"term":"Orion","scope":"plex","start":-1}),
            json!({"term":"Orion","scope":"plex","start":u32::MAX - library::PAGE_SIZE}),
        ] {
            assert!(query(args).is_err());
        }
        assert!(view_for("catalog.open", &json!({"mode":"discover"})).is_err());
    }

    #[test]
    fn discover_guids_cannot_be_used_as_server_ids_or_played_directly() {
        let guid = "plex://movie/5d7768ba1234567890abcdef";
        assert!(view_for("catalog.open", &json!({"mode":"detail","id":guid})).is_err());
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.server = Some(Server::local("http://127.0.0.1:0", "fixture"));
            app.view = View::new("discover", "Recherche Plex");
            app.data = Arc::new(json!({"items":[{"kind":"movie","title":"Orion","id":guid}],
                "total":1,"next":null}));
            for (action, args) in [
                ("player.play", json!({"id":guid})),
                ("player.queue", json!({})),
            ] {
                let error = app.pilot_request(action, &args, ctx).unwrap_err();
                assert!(error.contains("catalog.select"));
            }
            for (action, args) in [
                ("catalog.next", json!({})),
                ("catalog.select", json!({"id":"1"})),
                ("media.watch", json!({"id":guid,"watched":true})),
                ("media.rate", json!({"id":guid,"rating":8})),
                ("playlist.add", json!({"id":guid,"list":"12"})),
                ("downloads.start", json!({"id":guid})),
            ] {
                assert!(app.pilot_request(action, &args, ctx).is_err(), "{action}");
            }
            assert!(app.playing.is_empty() && !app.extra.editing && !app.loading);
        });
    }

    #[test]
    fn credit_ids_are_limited_to_the_active_film_or_series() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.server = Some(Server::local("http://127.0.0.1:0", "fixture"));
            let person = json!({"name":"Éloïse","job":"Composer","role":"",
                "thumb":"private","id":"private","tagKey":"private"});
            let title = json!({"kind":"movie", "id":"7", "people":[person],
                "facts":[["Pays","France"]],"thumb":"private"});
            app.view = View::new("detail", "Film").with_id("7");
            app.data = Arc::new(title.clone());
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert!(!page.to_string().contains("private"));
            assert_eq!(
                page["people"],
                json!([{"id":"credit:0","name":"Éloïse","job":"Composer","role":""}])
            );
            for id in [
                "private",
                "credit:",
                "credit:1",
                "credit:-1",
                "credit:00",
                "credit:+0",
            ] {
                assert!(
                    app.pilot_request("catalog.select", &json!({"id":id}), ctx)
                        .is_err()
                );
            }
            let select = json!({"id":"credit:0"});
            app.loading = true;
            assert!(app.pilot_request("catalog.select", &select, ctx).is_err());
            app.loading = false;
            app.view = View::new("children", "Série").with_id("8");
            app.data = Arc::new(json!({"seriesPending":true,"items":[{"kind":"season","id":"9"}]}));
            assert_eq!(app.read_page(&json!({})).unwrap()["seriesPending"], true);
            assert!(app.pilot_request("catalog.select", &select, ctx).is_err());
            let series = json!({"kind":"show","id":"8","title":"Série","people":[person],
                "facts":[["Saisons","1"]]});
            app.finish_series(Ok(series.clone()));
            let page = app.read_page(&json!({})).unwrap();
            assert_eq!(page["seriesPending"], false);
            assert_eq!(page["facts"], series["facts"]);
            assert_eq!(page["items"][0]["id"], "9");
            assert!(!page.to_string().contains("private"));
            app.pilot_request("catalog.select", &select, ctx).unwrap();
            assert_eq!(app.view.mode, "person");
            assert_eq!(app.view.title, "Éloïse");
            assert!(!app.status().to_string().contains("private"));
            assert!(app.pilot_request("catalog.select", &select, ctx).is_err());
        });
    }

    #[test]
    fn filmography_pages_expose_the_profile_and_route_plex_titles_without_playing() {
        let guid = "plex://show/5d7768ba1234567890abcdef";
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.server = Some(Server::local("http://127.0.0.1:0", "fixture"));
            app.view = View::new("person", "Lou").with_id("private");
            let item = json!({"id":guid,"kind":"show","title":"Le port","credit":"Sacha",
                "thumb":"private","people":[{"name":"Lou","job":"Role","role":"Sacha","tagKey":"private"}]});
            app.data = Arc::new(
                json!({"items":[{"kind":"movie","id":"7","credit":"Réalisation"},item],
                "total":2, "serverPending":false,"plexPending":false,
                "global":{"thumb":"private","bio":"Biographie","born":"1er mars 1985","birthplace":"Nice"}}),
            );
            let page = app.read_page(&json!({"offset":1, "limit":1})).unwrap();
            assert_eq!(page["items"][0]["credit"], "Sacha");
            assert_eq!(page["total"], 2);
            assert_eq!(page["bio"], "Biographie");
            assert_eq!(page["birthplace"], "Nice");
            assert_eq!(page["plexPending"], false);
            assert!(!page.to_string().contains("private"));
            assert!(
                app.pilot_request("player.play", &json!({"id":"7"}), ctx)
                    .is_err()
            );
            let select = json!({"id":guid});
            app.pilot_request("catalog.select", &select, ctx).unwrap();
            assert_eq!(app.view.mode, "plex-title");
            assert!(app.pilot_request("player.play", &select, ctx).is_err());
            let page = app.read_page(&json!({})).unwrap();
            assert_eq!(page["people"][0]["id"], "credit:0");
            assert_eq!(page["creditRequest"], false);
            assert!(!page.to_string().contains("private"));
            Arc::make_mut(&mut app.data)["creditRequest"] = guid.into();
            assert_eq!(app.read_page(&json!({})).unwrap()["creditRequest"], true);
            assert!(
                app.pilot_request("catalog.select", &json!({"id":"credit:0"}), ctx)
                    .is_err()
            );
            assert!(app.playing.is_empty());
        });
    }

    #[test]
    fn plex_detail_shortcuts_only_accept_titles_on_the_current_page() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.server = Some(Server::local("http://127.0.0.1:0", "fixture"));
            let guid = "plex://movie/5d7768ba1234567890abcdef";
            for mode in ["watchlist", "discover"] {
                app.view = View::new(mode, "Liste");
                app.discover_detail = None;
                app.data = Arc::new(
                    json!({"items":[{"kind":"movie","id":guid,"title":"Le lac","people":[]}]}),
                );
                let page = app.read_page(&json!({})).unwrap();
                let shortcut = &page["items"][0]["detailId"];
                assert_eq!(shortcut, &format!("info:{guid}"));
                let absent = json!({"id":"info:plex://movie/5d7768ba1234567890abcdee"});
                assert!(app.pilot_request("catalog.select", &absent, ctx).is_err());
                app.pilot_request("catalog.select", &json!({"id":shortcut}), ctx)
                    .unwrap();
                assert_eq!(app.view.mode, "plex-title");
                assert_eq!(app.discover_detail.as_deref(), Some(guid));
            }
        });
    }

    #[test]
    fn recommendation_detail_only_opens_the_matched_title_for_allowed_profiles() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.server = Some(Server::local("http://127.0.0.1:0", "fixture"));
            let guid = "plex://movie/5d7768ba1234567890abcdef";
            let select = json!({"id":format!("info:{guid}")});
            app.view = View::new("recommendation", "Le lac").with_id("jw:tm12");
            app.data = Arc::new(json!({"kind":"movie", "id":"jw:tm12", "title":"Le lac"}));
            assert!(app.pilot_request("catalog.select", &select, ctx).is_err());
            Arc::make_mut(&mut app.data)["plexId"] = guid.into();
            app.info = json!({"profileRestricted":true});
            assert!(app.read_page(&json!({})).unwrap()["detailId"].is_null());
            assert!(app.pilot_request("catalog.select", &select, ctx).is_err());
            app.info["profileRestricted"] = false.into();
            app.membership = Membership::Known {
                guid: guid.into(),
                listed: true,
            };
            assert_eq!(app.read_page(&json!({})).unwrap()["detailId"], select["id"]);
            let other = json!({"id":"info:plex://movie/5d7768ba1234567890abcdee"});
            assert!(app.pilot_request("catalog.select", &other, ctx).is_err());
            app.pilot_request("catalog.select", &select, ctx).unwrap();
            assert_eq!(app.view.mode, "plex-title");
            assert_eq!(app.data["items"][0]["id"], guid);
            assert_eq!(app.data["items"][0]["inWatchlist"], true);
        });
    }

    #[test]
    fn grid_commands_save_validate_and_restore_the_home_layout() {
        isolated(|app, ctx| {
            let original = app.pilot_request("grid.get", &json!({}), ctx).unwrap();
            assert_eq!(
                original,
                json!([
                    ["banner", "banner"],
                    ["resume", "resume"],
                    ["recentMovies", "recentMovies"],
                    ["recentShows", "recentShows"]
                ])
            );
            let changed = app
                .pilot_request(
                    "grid.set",
                    &json!({"block":"resume","row":1,"column":"full"}),
                    ctx,
                )
                .unwrap();
            assert_eq!(changed[0], json!(["resume", "resume"]));
            assert_eq!(changed[1], json!(["banner", "banner"]));
            let changed = app
                .pilot_request(
                    "grid.set",
                    &json!({"block":"recentMovies","row":3,"column":"left"}),
                    ctx,
                )
                .unwrap();
            assert_eq!(changed[2], json!(["recentMovies", null]));
            for args in [
                json!({"block":"unknown","row":2,"column":"left"}),
                json!({"block":"resume","row":0,"column":"full"}),
                json!({"block":"banner","row":5,"column":"right"}),
                json!({"block":"banner","row":-1,"column":"full"}),
                json!({"block":"banner","row":"3","column":"left"}),
                json!({"block":"recentShows","row":3,"column":"middle"}),
                json!({"block":"resume","row":2}),
                json!({"block":"resume","row":2,"column":"full","extra":true}),
            ] {
                assert!(app.pilot_request("grid.set", &args, ctx).is_err());
            }
            assert_eq!(app.status()["homeGrid"], changed);
            assert_eq!(app.status()["gridEditing"], false);
            let dir = app.prefs.parent().unwrap().to_owned();
            let restored = Luma::initial(&Context::default(), dir).unwrap();
            assert_eq!(restored.status()["homeGrid"], changed);
            assert!(!app.prefs.exists());
            let reset = app.pilot_request("grid.reset", &json!({}), ctx).unwrap();
            assert_eq!(reset, original);
            assert_eq!(app.status()["homeGrid"], original);
        });
    }

    #[test]
    fn grid_draft_blocks_replacement_and_navigation_until_cancelled() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.grid_editor = Some(GridEditor::new(app.home_grid));
            let saved = app.pilot_request("grid.get", &json!({}), ctx).unwrap();
            assert_eq!(app.status()["gridEditing"], true);
            for (action, args) in [
                (
                    "grid.set",
                    json!({"block":"resume","row":1,"column":"full"}),
                ),
                ("grid.reset", json!({})),
                ("catalog.refresh", json!({})),
                ("profiles.list", json!({})),
                ("app.quit", json!({})),
            ] {
                assert!(app.pilot_request(action, &args, ctx).is_err());
                assert!(app.grid_editor.is_some());
            }
            app.pilot_request("catalog.back", &json!({}), ctx).unwrap();
            assert!(app.grid_editor.is_none());
            assert_eq!(app.status()["homeGrid"], saved);
        });
    }

    #[test]
    fn native_home_uses_the_current_servers_sections_and_opens_shows() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.info = json!({"name":"Salon","sections":[{"id":"5","kind":"movie","title":"Films"},{"id":"8","title":"Séries","kind":"show"}]});
            app.data = Arc::new(
                json!({"resume":{"items":[]},"recentMovies":{"items":[{"kind":"movie","title":"Mer","id":"23"}]},"recentShows":{"items":[{"kind":"show","title":"Rivages","id":"44"}]}}),
            );
            let state = app.pilot_request("state", &json!({}), ctx).unwrap();
            let names = rows(&state["navigation"])
                .iter()
                .map(|m| value(m, "title"))
                .collect::<Vec<_>>();
            assert_eq!(
                names,
                [
                    "Accueil",
                    "Recommandations",
                    "Watchlist",
                    "Films",
                    "Séries",
                    "Historique"
                ]
            );
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["recentMovies"]["items"][0]["kind"], "movie");
            let show = app
                .pilot_request("catalog.page", &json!({"group":"recentShows"}), ctx)
                .unwrap();
            assert_eq!(show["items"][0]["id"], "44");
            app.pilot_request("catalog.select", &json!({"id":"44"}), ctx)
                .unwrap();
            assert_eq!((app.view.mode, app.view.id.as_str()), ("children", "44"));
            app.info = json!({"sections":[{"id":"9","kind":"artist","title":"Concerts"}]});
            let state = app.pilot_request("state", &json!({}), ctx).unwrap();
            assert_eq!(state["navigation"][3]["title"], "Concerts");
            assert_eq!(rows(&state["navigation"]).len(), 5);
            assert!(
                app.pilot_request("player.previous", &json!({}), ctx)
                    .is_err()
            );
            assert!(
                app.pilot_request("player.download", &json!({}), ctx)
                    .is_err()
            );
        });
    }

    #[test]
    fn long_seasons_are_pageable_without_another_server_request() {
        let items: Vec<_> = (0..108)
            .map(|id| json!({"id":id.to_string(),"episode":id,"art":"/ignored"}))
            .collect();
        let data = json!({"items":items,"total":108,"next":null});
        let first = page(&data, &json!({})).unwrap();
        assert_eq!(first["more_offset"], 48);
        assert!(first["items"][0].get("art").is_none());
        let last = page(&data, &json!({"offset":96})).unwrap();
        assert_eq!(last["items"][11]["id"], "107");
        assert_eq!(last["more_offset"], Value::Null);
        assert!(page(&data, &json!({"limit":101})).is_err());
        assert!(page(&data, &json!({"offset":-1})).is_err());
    }

    #[test]
    fn protected_profile_and_session_secrets_stay_local() {
        isolated(|app, ctx| {
            app.screen = Screen::Profiles;
            app.choices = vec![json!({"id":"4","title":"Enfants","protected":true})];
            app.code = "secretcode".into();
            app.remember_profile = true;
            assert!(
                app.pilot_request("profiles.select", &json!({"id":"9"}), ctx)
                    .is_err()
            );
            app.pilot_request("profiles.select", &json!({"id":"4"}), ctx)
                .unwrap();
            assert!(!app.remember_profile);
            app.pin = "1234".into();
            app.remember_profile = true;
            let state = app.pilot_request("state", &json!({}), ctx).unwrap();
            assert_eq!(state["screen"], "protected");
            assert!(!state.to_string().contains("secretcode"));
            assert!(!state.to_string().contains("1234"));
            assert!(!app.busy);
            app.pilot_request("catalog.back", &json!({}), ctx).unwrap();
            assert!(app.screen == Screen::Profiles);
            assert!(app.pin.is_empty());
            assert!(!app.remember_profile);
            assert!(app.pilot_request("player.pause", &json!({}), ctx).is_err());
        });
    }

    #[test]
    fn preferences_preserve_omitted_values_and_local_state() {
        isolated(|app, ctx| {
            app.settings.skip_intro = true;
            let response = app
                .pilot_request(
                    "settings.set",
                    &json!({"small_cache":true,"fullscreen":true}),
                    ctx,
                )
                .unwrap();
            assert_eq!(response["skip_intro"], true);
            assert!(response.get("remote").is_none());
            assert!(app.settings.fullscreen);
            let saved: Value = serde_json::from_slice(&fs::read(&app.prefs).unwrap()).unwrap();
            assert_eq!(saved, response);
            assert!(
                app.pilot_request("settings.set", &json!({"skip_intro":"yes"}), ctx)
                    .is_err()
            );
            assert!(app.settings.skip_intro);
        });
    }

    #[test]
    fn search_dispatches_to_the_native_worker_with_no_token_in_the_reply() {
        isolated(|app, ctx| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let base = format!("http://{}", listener.local_addr().unwrap());
            app.server = Some(Server::local(&base, "private-token"));
            app.screen = Screen::Library;
            let server = std::thread::spawn(move || {
                let (mut client, _) = listener.accept().unwrap();
                client
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut request = BufReader::new(&client).lines();
                let line = request.next().unwrap().unwrap();
                assert!(line.starts_with("GET /hubs/search?query=Orion"));
                for header in request {
                    if header.unwrap().is_empty() {
                        break;
                    }
                }
                let body=json!({"MediaContainer":{"Hub":[{"Metadata":[{"ratingKey":"4","title":"Orion","type":"movie"}]}]}}).to_string();
                write!(client,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{}",body.len(),body).unwrap();
                crate::stream::finish(&client);
            });
            assert_eq!(
                app.pilot_request("catalog.search", &json!({"term":"Orion"}), ctx)
                    .unwrap()["loading"],
                true
            );
            let end = Instant::now() + Duration::from_secs(5);
            while app.loading && Instant::now() < end {
                app.messages(ctx);
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!app.loading);
            server.join().unwrap();
            assert!(app.error.is_empty(), "{}", app.error);
            let result = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(result["items"][0]["id"], "4");
            assert!(!result.to_string().contains("private-token"));
            assert!(!app.status().to_string().contains("private-token"));
        });
    }

    #[test]
    fn season_downloads_run_three_at_once_and_refill_after_cancellation() {
        use std::{io::ErrorKind, net::TcpStream, thread};

        // Hold the original responses open until the caller chooses which
        // episode finishes. Metadata requests can arrive in any order.
        fn next_file(listener: &TcpListener, app: &mut Luma, ctx: &Context) -> (String, TcpStream) {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                app.messages(ctx);
                assert!(Instant::now() < deadline, "Missing request: {}", app.error);
                let mut peer = match listener.accept() {
                    Ok((socket, _)) => socket,
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                        continue;
                    }
                    Err(e) => panic!("{e}"),
                };
                peer.set_nonblocking(false).unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                let mut lines = BufReader::new(&peer).lines();
                let request = lines.next().unwrap().unwrap();
                assert!(lines.any(|l| l.unwrap().is_empty()));
                let path = request.split_whitespace().nth(1).unwrap();
                if let Some(id) = path.strip_prefix("/library/metadata/") {
                    let body = json!({"MediaContainer":{"Metadata":[{"type":"episode",
                        "ratingKey":id, "Media":[{"Part":[{"key":format!("/library/parts/{id}/10/file.mp4")}]}]}]}}).to_string();
                    write!(
                        peer,
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}",
                        body.len()
                    )
                    .unwrap();
                    crate::stream::finish(&peer);
                } else {
                    let id = path
                        .strip_prefix("/library/parts/")
                        .unwrap()
                        .strip_suffix("/10/file.mp4?download=1")
                        .unwrap();
                    write!(
                        peer,
                        "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 6\r\n\r\nabc"
                    )
                    .unwrap();
                    return (id.to_owned(), peer);
                }
            }
        }

        isolated(|app, ctx| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            app.server = Some(Server::local(
                &format!("http://{}", listener.local_addr().unwrap()),
                "fixture",
            ));
            app.extra.root = Some(app.prefs.with_file_name("Downloads"));
            app.screen = Screen::Library;
            app.view = View::new("season", "Saison 1").with_id("7");
            let items = (1..=6)
                .map(|id| {
                    json!({"kind":"episode","id":id.to_string(),
                "seasonId":"7","show":"Rivages","title":"Retour","season":1,"episode":id})
                })
                .collect::<Vec<_>>();
            app.data = Arc::new(json!({"items":items, "total":6,"next":null}));
            let season = json!({"id":"7"});
            assert!(
                app.pilot_request("downloads.season", &json!({"id":"8"}), ctx)
                    .is_err()
            );
            app.pilot_request("downloads.start", &json!({"id":"2"}), ctx)
                .unwrap();
            app.pilot_request("downloads.season", &season, ctx).unwrap();
            assert!(app.pilot_request("downloads.season", &season, ctx).is_err());
            let mut active: std::collections::BTreeMap<_, _> =
                (0..3).map(|_| next_file(&listener, app, ctx)).collect();
            assert_eq!(active.keys().cloned().collect::<Vec<_>>(), ["1", "2", "3"]);
            let state = app
                .pilot_request("downloads.list", &json!({"limit":1}), ctx)
                .unwrap();
            assert_eq!(state["transfers"].as_array().unwrap().len(), 3);
            assert_eq!(state["queued"], 3);
            assert_eq!(state["waiting"][0]["id"], "4");
            assert_eq!(state["next"], 1);
            assert!(
                app.pilot_request("downloads.cancel", &json!({}), ctx)
                    .is_err()
            );
            assert!(
                app.pilot_request("downloads.cancel", &json!({"id":"2","all":true}), ctx)
                    .is_err()
            );
            app.pilot_request("downloads.cancel", &json!({"id":"5"}), ctx)
                .unwrap();
            app.pilot_request("downloads.cancel", &json!({"id":"2"}), ctx)
                .unwrap();
            let (id, mut fourth) = next_file(&listener, app, ctx);
            assert_eq!(id, "4");
            drop(active.remove("2").unwrap());
            app.pilot_request("catalog.open", &json!({"mode":"offline"}), ctx)
                .unwrap();
            fourth.write_all(b"def").unwrap();
            crate::stream::finish(&fourth);
            let (id, mut sixth) = next_file(&listener, app, ctx);
            assert_eq!(id, "6");
            for file in active.values_mut().chain([&mut sixth]) {
                file.write_all(b"def").unwrap();
                crate::stream::finish(file);
            }
            let deadline = Instant::now() + Duration::from_secs(10);
            while app.extra.downloads.busy() || app.loading {
                assert!(Instant::now() < deadline);
                app.messages(ctx);
                thread::sleep(Duration::from_millis(5));
            }
            let files = app.read_page(&json!({})).unwrap();
            assert_eq!(files["total"], 4);
            assert_eq!(files["queued"], 0);
            assert_eq!(files["transfers"], json!([]));
            let mut ids = rows(&files["items"])
                .iter()
                .map(|m| value(m, "id"))
                .collect::<Vec<_>>();
            ids.sort_unstable();
            assert_eq!(ids, ["1", "3", "4", "6"]);
        });
    }

    #[test]
    fn downloads_page_keeps_live_progress_separate_from_local_files() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.view = View::new("offline", "Téléchargements");
            app.data = Arc::new(
                json!({"items":[{"kind":"movie", "id":"7","title":"Le port","bytes":42}],
                "total":1,"next":null}),
            );
            let mut job = DownloadJob::new(json!({"kind":"episode", "id":"8","title":"Retour",
                    "show":"Rivages","season":2,"episode":5,"source":"private"}));
            job.transfer.bytes = 15;
            job.transfer.total = 60;
            app.extra.downloads.active.push(job);
            let page = app.pilot_request("catalog.page", &json!({}), ctx).unwrap();
            assert_eq!(page["transfer"], app.status()["transfer"]);
            assert_eq!(page["transfer"]["percent"], 25);
            assert_eq!(page["transfer"]["title"], "Rivages — S02 E05 · Retour");
            assert!(!page.to_string().contains("private"));
            assert_eq!(page["total"], 1);
            assert_eq!(page["items"][0]["bytes"], 42);
            assert!(app.item("8").is_err());
            assert!(app.item("7").is_ok());
            let next = app.read_page(&json!({"offset":1})).unwrap();
            assert_eq!(next["items"], json!([]));
            assert_eq!(next["transfer"], page["transfer"]);
            app.extra.downloads.active.clear();
            let idle = app.read_page(&json!({})).unwrap();
            assert_eq!(idle["items"], page["items"]);
            assert!(idle["transfer"].is_null());
        });
    }

    #[test]
    fn download_preserves_the_selected_original_during_transcoding() {
        isolated(|app, _| {
            app.view = View::new("detail", "Film").with_id("33");
            let item = json!({"id":"33","kind":"movie","versions":[
                {"index":0,"parts":1}, {"index":2,"parts":1}, {"index":3,"parts":2}
            ]});
            app.data = Arc::new(item.clone());
            assert_eq!(app.download_selection(item.clone()).unwrap()["version"], 0);
            app.pilot_quality(&json!({"version":2})).unwrap();
            app.pilot_quality(&json!({"bitrate":4000})).unwrap();
            let copy = app.download_selection(item.clone()).unwrap();
            assert_eq!(copy["version"], 2);
            assert_eq!(copy["bitrate"], 0);
            assert_eq!(app.selected(&item)["bitrate"], 4000);
            app.pilot_quality(&json!({"version":3})).unwrap();
            assert!(app.download_selection(item).is_err());
        });
    }

    #[test]
    fn media_versions_and_session_gates() {
        isolated(|app, ctx| {
            app.screen = Screen::Library;
            app.view = View::new("detail", "Film").with_id("33");
            app.data =
                Arc::new(json!({"id":"33","kind":"movie","versions":[{"index":1,"parts":1}]}));
            for a in [
                json!({"version":0}),
                json!({"bitrate":12}),
                json!({"version":1,"bitrate":0}),
            ] {
                assert!(app.pilot_request("media.quality", &a, ctx).is_err());
            }
            app.pilot_request("media.quality", &json!({"version":1}), ctx)
                .unwrap();
            assert_eq!(app.selected(&app.data)["version"], 1);
            app.pilot_request("media.quality", &json!({"bitrate":4000}), ctx)
                .unwrap();
            assert_eq!(app.selected(&app.data)["bitrate"], 4000);
            app.extra
                .downloads
                .active
                .push(DownloadJob::new(json!({"id":"10","title":"Fichier"})));
            for action in ["profiles.list", "servers.list", "app.quit"] {
                assert!(app.pilot_request(action, &json!({}), ctx).is_err());
            }
            app.pilot_request("downloads.cancel", &json!({}), ctx)
                .unwrap();
            assert!(app.extra.downloads.active[0].cancel.load(Ordering::Acquire));
        });
    }
}
