use super::*;
use crate::{
    features::Edit,
    offline,
    queue::{Queue, title},
};

pub(super) enum Confirm {
    Protect(Arc<offline::Protection>),
    Logout(Option<offline::CopyPlan>),
    Resume(offline::Resume),
    RemoveFile(String),
    DeleteList(String),
    RemoveEntry(String, String),
    Scan(String),
}

#[derive(Default)]
pub(super) struct Extras {
    pub root: Option<PathBuf>,
    pub local: bool,
    pub photo: Option<String>,
    pub editing: bool,
    pub protection: Option<Arc<offline::Protection>>,
    pub watchlist_edit: Option<(String, bool)>,
    pub after: Option<View>,
    pub downloads: DownloadQueue,
    pub reveal_download: bool,
    pub confirm: Option<Confirm>,
    pub(super) notice: Option<(&'static str, Instant)>,
    pub(super) version: Option<usize>,
    pub(super) bitrate: u32,
    text: String,
    rename: bool,
}
impl Extras {
    pub fn reset_page(&mut self) {
        self.confirm = None;
        self.rename = false;
        self.version = None;
        self.bitrate = 0;
        self.photo = None;
        self.text.clear();
    }
    pub fn notify(&mut self, msg: &'static str) {
        self.notice = Some((msg, Instant::now() + Duration::from_secs(3)));
    }
}

fn action(ui: &mut Ui, name: &str) -> bool {
    ui.add(
        Button::new(RichText::new(name).color(FG).size(15.))
            .min_size(vec2(95., 36.))
            .corner_radius(8),
    )
    .clicked()
}
fn page_style(ui: &mut Ui) {
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = PANEL;
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = HOVER;
    ui.style_mut()
        .text_styles
        .insert(TextStyle::Button, font(15., false));
    ui.spacing_mut().interact_size.y = 34.;
    ui.spacing_mut().button_padding.x = 12.;
}

impl Luma {
    pub(super) fn edit(&mut self, change: Edit, after: Option<View>) {
        if self.extra.editing {
            return;
        }
        let Some(s) = self.server.clone() else { return };
        self.error.clear();
        self.extra.editing = true;
        self.extra.after = after;
        self.api.change(self.serial, move || change.send(&s));
    }
    pub(super) fn notifications(&mut self, ui: &mut Ui, r: Rect) {
        if let Some(task) = &self.extra.protection {
            let (label, fraction) = task.progress();
            let dialog = Modal::new(Id::new("protect-copy")).show(ui.ctx(), |ui| {
                ui.set_width(385.);
                ui.heading("Protection du téléchargement");
                ui.label(label);
                ui.add(ProgressBar::new(fraction).show_percentage());
                if action(ui, "Interrompre") {
                    task.cancel();
                }
            });
            if dialog.should_close() {
                task.cancel();
            }
            ui.ctx().request_repaint_after(Duration::from_millis(150));
            return;
        }
        if let Some((msg, until)) = self.extra.notice {
            if until <= Instant::now() {
                self.extra.notice = None;
            } else {
                ui.ctx()
                    .request_repaint_after(until.saturating_duration_since(Instant::now()));
                let width = 370_f32.min(r.width() - 50.);
                let toast = area(r.center().x - width * 0.5, r.bottom() - 70., width, 48.);
                ui.painter().rect_filled(toast, 10, PANEL);
                ui.painter().text(
                    toast.center(),
                    Align2::CENTER_CENTER,
                    msg,
                    font(15., true),
                    ACCENT,
                );
            }
        }
        let Some(ask) = self.extra.confirm.as_ref() else {
            return;
        };
        let details;
        let (heading, explain) = match ask {
            Confirm::Protect(task) => {
                details = task.explanation();
                ("Protéger cette copie ?", details.as_str())
            }
            Confirm::Logout(plan) => {
                details=match plan {
                    Some(p)=>format!("Ce profil et ce serveur sur ce PC uniquement. {} copie(s), {:.1} Mio, dont {} sans chiffrement. {} dossier(s) illisible(s) ou en attente de protection resteront en place. Les versions sur Plex sont conservées.",p.count(),p.bytes as f64/1048576.,p.legacy,p.skipped),
                    None if self.extra.root.is_none()=>"Vous devrez associer votre compte Plex pour vous reconnecter.".to_owned(),
                    None=>"Les copies n’ont pas pu être vérifiées. La déconnexion les conservera sur ce PC.".to_owned(),
                };
                ("Se déconnecter ?", details.as_str())
            }
            Confirm::Resume(pair) => {
                details = format!(
                    "Ce PC  {}    •    Plex  {}\nChoisissez la position à conserver. Envoyer la position locale peut modifier la progression du profil sur tous ses appareils.",
                    clock(pair.local),
                    clock(pair.remote)
                );
                ("Quelle position conserver ?", details.as_str())
            }
            Confirm::Scan(_) => (
                "Analyser cette bibliothèque ?",
                "Plex recherchera les nouveaux fichiers. Cette opération peut solliciter le serveur.",
            ),
            Confirm::DeleteList(_) => (
                "Supprimer cette liste Plex ?",
                "La liste sera supprimée du serveur. Les fichiers de la bibliothèque seront conservés.",
            ),
            Confirm::RemoveEntry(..) => (
                "Retirer ce titre de la liste ?",
                "Seule cette occurrence sera retirée de la liste Plex.",
            ),
            Confirm::RemoveFile(_) => (
                "Supprimer le téléchargement ?",
                "Seule la copie locale de ce média sera supprimée de ce PC.",
            ),
        };
        let mut yes = false;
        let mut alternate = false;
        let mut no = false;
        let dialog = Modal::new(Id::new("ask")).show(ui.ctx(), |ui| {
            Frame::NONE.inner_margin(Margin::same(18)).show(ui, |ui| {
                ui.set_width(396.);
                page_style(ui);
                ui.label(RichText::new(heading).font(font(22., true)));
                ui.label(RichText::new(explain).color(DIM));
                ui.add_space(12.);
                ui.horizontal_wrapped(|ui| {
                    no = action(ui, "Annuler");
                    if let Confirm::Logout(plan) = ask {
                        alternate = action(
                            ui,
                            if self.extra.root.is_none() {
                                "Se déconnecter"
                            } else {
                                "Déconnecter et garder les copies"
                            },
                        );
                        if plan.as_ref().is_some_and(|p| p.count() > 0) {
                            yes = action(ui, "Déconnecter et supprimer ces copies");
                        }
                        return;
                    }
                    if let Confirm::Resume(pair) = ask {
                        alternate = action(ui, "Utiliser Plex sur ce PC");
                        if pair.local > 0 {
                            yes = action(ui, "Envoyer à Plex");
                        }
                        return;
                    }
                    yes = ui
                        .add(
                            Button::new(RichText::new("Confirmer").color(ON_ACCENT).strong())
                                .fill(ACCENT)
                                .corner_radius(8),
                        )
                        .clicked();
                });
            });
        });
        if no || dialog.should_close() {
            self.extra.confirm = None;
        } else if alternate && let Some(command) = self.extra.confirm.take() {
            match command {
                Confirm::Logout(_) => self.leave(Job::Logout),
                Confirm::Resume(pair) => self.apply_position(pair, false),
                _ => {}
            }
        } else if yes && let Some(command) = self.extra.confirm.take() {
            self.confirm_change(command);
        }
    }

    fn apply_position(&mut self, pair: offline::Resume, send: bool) {
        if self.extra.editing || !self.playing.is_empty() {
            return;
        }
        if let (Some(root), Some(server)) = (self.extra.root.clone(), self.server.clone()) {
            self.extra.editing = true;
            self.api
                .change(self.serial, move || pair.apply(&root, &server, send));
        }
    }

    pub(super) fn confirm_change(&mut self, command: Confirm) {
        match command {
            Confirm::Protect(task) => {
                if self.extra.editing
                    || self.extra.downloads.busy()
                    || !self.playing.is_empty()
                    || self.closing.is_some()
                {
                    self.error = "Terminez la lecture, les transferts et les modifications avant de protéger cette copie.".into();
                    return;
                }
                let (Some(root), Some(server)) = (self.extra.root.clone(), self.server.clone())
                else {
                    self.error = "Reconnectez ce profil à Plex pour vérifier ses droits.".into();
                    return;
                };
                self.error.clear();
                self.extra.editing = true;
                self.extra.protection = Some(task.clone());
                self.api
                    .change(self.serial, move || task.apply(&root, &server));
            }
            Confirm::Logout(Some(plan)) => self.leave(Job::EraseAndLogout(plan)),
            Confirm::Logout(None) => self.leave(Job::Logout),
            Confirm::Resume(pair) => self.apply_position(pair, true),
            Confirm::Scan(id) => self.edit(Edit::Scan(id), None),
            Confirm::DeleteList(id) => self.edit(
                Edit::Delete(id),
                Some(View::new("playlists", "Listes de lecture")),
            ),
            Confirm::RemoveEntry(list, id) => self.edit(Edit::Remove(list, id), None),
            Confirm::RemoveFile(id) => {
                if self.extra.editing || !self.playing.is_empty() {
                    self.error = "Terminez la lecture ou la modification en cours.".into();
                    return;
                }
                let Some(root) = self.extra.root.clone() else {
                    return;
                };
                self.extra.editing = true;
                self.extra.after = Some(View::new("offline", "Téléchargements"));
                self.api.change(self.serial, move || {
                    offline::remove(&root, &id).map(|_| "Copie locale supprimée.")
                });
            }
        }
    }

    pub(super) fn transfer_bar(&mut self, ui: &mut Ui, r: Rect) {
        let queue = &self.extra.downloads;
        if queue.len() > 1 || queue.checking {
            ui.painter().rect_filled(r, 0, BAR);
            icon(ui, r.left_center() + vec2(30., 0.), DOWNLOAD, 18., ACCENT);
            let summary = if queue.checking {
                "Vérification des copies locales…".to_owned()
            } else {
                format!(
                    "{} en cours   ·   {} en attente",
                    queue.active.len(),
                    queue.waiting.len()
                )
            };
            clipped(
                ui,
                area(r.left() + 54., r.top(), r.width() - 205., r.height()),
                &summary,
                15.,
                true,
                FG,
                1,
            );
            if button(
                ui,
                area(r.right() - 137., r.top() + 7., 114., 34.),
                "open-queue",
                "Voir la file",
                NEXT,
                false,
            ) {
                self.open(View::new("offline", "Téléchargements"), true);
            }
        } else if let Some(job) = queue.active.first() {
            let transfer = &job.transfer;
            ui.painter().rect_filled(r, 0, BAR);
            icon(ui, r.left_center() + vec2(30., 0.), DOWNLOAD, 18., ACCENT);
            let progress = transfer.short_progress();
            clipped(
                ui,
                area(r.left() + 54., r.top(), r.width() - 306., r.height()),
                &transfer.title,
                15.,
                true,
                FG,
                1,
            );
            clipped(
                ui,
                area(r.right() - 240., r.top(), 105., r.height()),
                &progress,
                14.,
                true,
                ACCENT,
                1,
            );
            if let Some(fraction) = transfer.fraction() {
                progress_track(
                    ui,
                    area(
                        r.left(),
                        r.bottom() - PROGRESS_HEIGHT,
                        r.width(),
                        PROGRESS_HEIGHT,
                    ),
                    fraction,
                    HOVER,
                );
            }
            if button(
                ui,
                area(r.right() - 123., r.top() + 7., 100., 34.),
                "cancel-transfer",
                "Annuler",
                "",
                false,
            ) {
                job.cancel.store(true, Ordering::Release);
            }
        }
    }

    pub(super) fn selected(&self, item: &Value) -> Value {
        let mut v = item.clone();
        let bitrate = if self.view.mode == "detail" {
            self.extra.bitrate
        } else {
            0
        };
        if bitrate == 0
            && let Some(index) = self
                .extra
                .version
                .or_else(|| item["versions"][0]["index"].as_u64().map(|n| n as usize))
        {
            v["version"] = index.into();
        }
        v["bitrate"] = bitrate.into();
        v
    }

    pub(super) fn download_selection(&self, mut item: Value) -> Result<Value, String> {
        // Transcoding is a playback setting. Copies keep the chosen original.
        if self.view.mode == "detail" {
            let versions = rows(&item["versions"]);
            let selected = match self.extra.version {
                Some(index) => versions.iter().find(|v| v["index"] == index),
                None => versions.first(),
            }
            .ok_or("Version introuvable.")?;
            if selected["parts"] != 1 {
                return Err("Sélectionnez une version composée d’un seul fichier.".into());
            }
            item["version"] = selected["index"].clone();
        }
        item["bitrate"] = 0.into();
        Ok(item)
    }

    pub(super) fn launch(&mut self, item: &Value, restart: bool) {
        if self.view.mode == "file" {
            self.start_queue(Queue::single(item, restart));
        } else {
            self.start_queue(Queue::single(&self.selected(item), restart));
        }
    }
    pub(super) fn download_problem(&self) -> &'static str {
        self.server
            .as_ref()
            .and_then(|s| s.download_access().problem())
            .unwrap_or("Connectez un serveur Plex pour télécharger un titre.")
    }

    pub(super) fn download_title(&mut self, item: Value) {
        let result = self.enqueue_title(&item);
        let status = "Titre ajouté à la file de téléchargement.";
        if !self.playing.is_empty()
            && let Some(host) = &self.settings.surface
        {
            host.feedback(result.err().unwrap_or_else(|| status.into()));
        } else if let Err(message) = result {
            self.error = message;
        } else {
            self.extra.notify(status);
        }
    }

    pub(super) fn detail_tools(&mut self, ui: &mut Ui, m: &Value) {
        page_style(ui);
        let id = value(m, "id");
        if self.view.mode == "file" {
            let pending = m["pendingProtection"] == true;
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(format!(
                        "{}   ·   {:.1} Mio",
                        if pending {
                            "Protection inachevée · fichiers en clair"
                        } else if m["protected"] == true {
                            "Chiffré sous Windows"
                        } else {
                            "Ancienne copie en clair"
                        },
                        num(m, "bytes") as f64 / 1048576.
                    ))
                    .color(DIM),
                );
                let (folder, _) = ui.allocate_exact_size(vec2(178., 36.), Sense::hover());
                self.folder_button(ui, folder, m);
                if pending || m["protected"] != true {
                    if self.server.as_ref().is_some_and(Server::can_download) {
                        let label = if pending { "Terminer la protection" } else { "Protéger cette copie" };
                        if action(ui, label) {
                            self.extra.confirm = Some(Confirm::Protect(Arc::new(offline::Protection::new(m.clone()))));
                        }
                    } else {
                        ui.label("Protection disponible avec le profil et le serveur autorisés en ligne.");
                    }
                }
                if !pending && action(ui, "Supprimer la copie locale") {
                    self.extra.confirm = Some(Confirm::RemoveFile(id.into()));
                }
                if self.server.is_some()
                    && !self.extra.editing
                    && self.playing.is_empty()
                    && action(ui, "Comparer la reprise avec Plex")
                    && let (Some(root), Some(server)) =
                        (self.extra.root.clone(), self.server.clone())
                {
                    self.error.clear();
                    self.extra.editing = true;
                    self.api.positions(self.serial, root, server, id.to_owned());
                }
            });
            return;
        }
        let video = matches!(value(m, "kind"), "movie" | "episode");
        let choices = rows(&m["versions"]);
        ui.horizontal_wrapped(|ui| {
            if m["kind"] == "episode" && !matches!(self.membership, Membership::Hidden) {
                let (rect, _) = ui.allocate_exact_size(vec2(260., 36.), Sense::hover());
                self.watchlist_button(ui, rect);
            }
            if video {
                let label = match self.extra.bitrate {
                    2000 => "720p · 2 Mbit/s",
                    4000 => "1080p · 4 Mbit/s",
                    8000 => "1080p · 8 Mbit/s",
                    _ => "Qualité d’origine",
                };
                ComboBox::from_id_salt("quality")
                    .width(176.)
                    .selected_text(label)
                    .show_ui(ui, |ui| {
                        for (rate, text) in [
                            (0, "Qualité d’origine"),
                            (2000, "720p · 2 Mbit/s"),
                            (4000, "1080p · 4 Mbit/s"),
                            (8000, "1080p · 8 Mbit/s"),
                        ] {
                            ui.selectable_value(&mut self.extra.bitrate, rate, text);
                        }
                    });
            }
            if self.extra.bitrate == 0 && !choices.is_empty() {
                let selected = choices
                    .iter()
                    .find(|c| self.extra.version == Some(num(c, "index") as usize))
                    .unwrap_or(&choices[0]);
                if choices.len() > 1 {
                    let short = format!("Version {}", num(selected, "index") + 1);
                    ComboBox::from_id_salt("variant")
                        .width(126.)
                        .selected_text(short)
                        .show_ui(ui, |ui| {
                            for option in choices {
                                ui.selectable_value(
                                    &mut self.extra.version,
                                    Some(num(option, "index") as usize),
                                    value(option, "label"),
                                );
                            }
                        });
                }
                let selected = choices
                    .iter()
                    .find(|c| self.extra.version == Some(num(c, "index") as usize))
                    .unwrap_or(selected);
                let description = value(selected, "label")
                    .split_once('·')
                    .map(|(_, tail)| tail.trim())
                    .unwrap_or("Original");
                ui.label(RichText::new(description).size(14.).color(DIM));
                let subs = num(selected, "subtitles");
                if subs > 0 {
                    ui.label(
                        RichText::new(format!("Sous-titres externes · {subs}"))
                            .color(PALE)
                            .size(14.),
                    );
                }
            } else if self.extra.bitrate != 0 {
                ui.label(
                    RichText::new("Conversion sur le serveur · version automatique")
                        .color(PALE)
                        .size(14.),
                );
            }
        });
        ui.add_enabled_ui(!self.extra.editing, |ui| {
            ui.horizontal_wrapped(|ui| {
                let watched = m["watched"] == true;
                if video
                    && action(
                        ui,
                        if watched {
                            "Marquer non vu"
                        } else {
                            "Marquer comme vu"
                        },
                    )
                {
                    self.edit(Edit::Watch(id.into(), !watched), None);
                }
                let rating = m["userRating"]
                    .as_f64()
                    .filter(|n| *n > 0.)
                    .map(|n| format!("Ma note   {n:.0}/10"))
                    .unwrap_or_else(|| "Noter".to_string());
                ComboBox::from_id_salt("rating")
                    .width(134.)
                    .selected_text(rating)
                    .show_ui(ui, |ui| {
                        for n in (1..=10).rev() {
                            if ui.selectable_label(false, format!("{n} / 10")).clicked() {
                                self.edit(Edit::Rate(id.into(), n), None);
                            }
                        }
                    });
                if action(ui, "Ajouter à une liste") {
                    let mut view = View::new("choose-list", "Ajouter à une liste").with_id(id);
                    view.term = if video { "Vidéo" } else { "Audio" }.into();
                    self.open(view, true);
                }
                if action(ui, "Télécharger") {
                    match self.download_selection(m.clone()) {
                        Ok(original) => self.download_title(original),
                        Err(error) => self.error = error,
                    }
                }
            });
        });
        if self.extra.editing {
            ui.label(RichText::new("Enregistrement sur Plex…").color(ACCENT));
        }
    }

    pub(super) fn list_tools(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.add_space(21.);
            page_style(ui);
            let choosing = self.view.mode == "choose-list";
            if !choosing && !self.extra.rename && action(ui, "Renommer") {
                self.extra.text = self.view.title.clone();
                self.extra.rename = true;
            }
            if choosing || self.extra.rename {
                ui.add(
                    TextEdit::singleline(&mut self.extra.text)
                        .desired_width(220.)
                        .char_limit(100)
                        .hint_text("Nom de la liste")
                        .margin(8),
                );
                if !self.extra.text.trim().is_empty()
                    && action(
                        ui,
                        if choosing {
                            "Créer et ajouter"
                        } else {
                            "Enregistrer"
                        },
                    )
                {
                    if choosing {
                        self.edit(
                            Edit::Create(
                                self.extra.text.clone(),
                                self.view.id.clone(),
                                self.view.term == "Audio",
                            ),
                            Some(View::new("playlists", "Listes de lecture")),
                        );
                    } else {
                        self.edit(
                            Edit::Rename(self.view.id.clone(), self.extra.text.clone()),
                            Some(View::new("playlists", "Listes de lecture")),
                        );
                    }
                }
                if self.extra.rename && action(ui, "Annuler") {
                    self.extra.rename = false;
                }
            } else if action(ui, "Supprimer la liste") {
                self.extra.confirm = Some(Confirm::DeleteList(self.view.id.clone()));
            }
        });
        ui.add_space(10.);
    }
    pub(super) fn extra_rows(&mut self, ui: &mut Ui, items: &[Value]) {
        let mode = self.view.mode;
        let mut count = 0;
        for (i, item) in items.iter().enumerate() {
            if mode == "choose-list" && (item["smart"] == true || item["show"] != self.view.term) {
                continue;
            }
            count += 1;
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 68.), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            let row = r.shrink2(vec2(30., 0.));
            ui.painter().rect_filled(row, 10, BAR);
            let (text, sub) = match mode {
                "channels" => (
                    format!("{}    {}", value(item, "number"), value(item, "title")),
                    if item["hd"] == true {
                        "Haute définition"
                    } else {
                        "TV en direct"
                    }
                    .to_owned(),
                ),
                "tuners" => (title(item), value(item, "source").into()),
                "guide" => (
                    format!("{}    {}", value(item, "time"), title(item)),
                    if item["now"] == true {
                        "En ce moment".into()
                    } else {
                        value(item, "show").into()
                    },
                ),
                "history" | "sessions" => (
                    title(item),
                    format!(
                        "{}{}",
                        value(item, "info"),
                        if item["transcode"] == true {
                            "  ·  Conversion"
                        } else {
                            ""
                        }
                    ),
                ),
                "choose-list" => (title(item), self.view.term.clone()),
                _ => (title(item), clock(num(item, "duration"))),
            };
            let space = match mode {
                "channels" => 256.,
                "playlist" => 218.,
                "tuners" | "choose-list" => 155.,
                _ => 24.,
            };
            clipped(
                ui,
                area(
                    row.left() + 18.,
                    row.top() + 6.,
                    row.width() - space - 18.,
                    29.,
                ),
                &text,
                17.,
                true,
                FG,
                1,
            );
            clipped(
                ui,
                area(
                    row.left() + 18.,
                    row.top() + 34.,
                    row.width() - space - 18.,
                    24.,
                ),
                &sub,
                14.,
                false,
                DIM,
                1,
            );
            let b = area(row.right() - 125., row.top() + 15., 109., 38.);
            ui.push_id(i, |ui| match mode {
                "tuners" => {
                    if button(ui, b, "open", "Chaînes", NEXT, false) {
                        self.open(
                            View::new("channels", title(item)).with_id(value(item, "id")),
                            true,
                        );
                    }
                }
                "channels" => {
                    if !value(item, "key").is_empty()
                        && button(
                            ui,
                            b.translate(vec2(-115., 0.)),
                            "guide",
                            "Guide",
                            "",
                            false,
                        )
                    {
                        let mut v = View::new("guide", text.clone()).with_id(&self.view.id);
                        v.term = value(item, "key").to_owned();
                        self.open(v, true);
                    }
                    if button(ui, b, "tune", "Direct", PLAY, true) {
                        if !self.playing.is_empty() {
                            self.error = "Arrêtez la lecture en cours.".into();
                        } else if let Some(s) = self.server.clone() {
                            self.error.clear();
                            self.playing = text.clone();
                            self.api.live(
                                s,
                                self.view.id.clone(),
                                value(item, "number").into(),
                                text,
                                self.settings.clone(),
                            );
                        }
                    }
                }
                "choose-list" => {
                    if !self.extra.editing && button(ui, b, "add", "Ajouter", "", true) {
                        self.edit(
                            Edit::Add(value(item, "id").into(), self.view.id.clone()),
                            Some(View::new("playlist", title(item)).with_id(value(item, "id"))),
                        );
                    }
                }
                "playlist" => {
                    if !value(item, "playlistItem").is_empty()
                        && button(ui, b, "remove", "Retirer", "", false)
                    {
                        self.extra.confirm = Some(Confirm::RemoveEntry(
                            self.view.id.clone(),
                            value(item, "playlistItem").into(),
                        ));
                    }
                    if button(
                        ui,
                        area(row.right() - 200., b.top(), 66., 38.),
                        "item",
                        "Lire",
                        "",
                        true,
                    ) {
                        self.start_queue(Queue::from_playlist(&self.view, &self.data, i));
                    }
                    if hit(
                        ui,
                        area(row.left(), row.top(), row.width() - 211., row.height()),
                        "detail",
                    )
                    .clicked()
                    {
                        self.open(
                            View::new("detail", title(item)).with_id(value(item, "id")),
                            true,
                        );
                    }
                }
                _ => (),
            });
        }
        if count == 0 {
            ui.horizontal_wrapped(|ui|{
                ui.add_space(22.);
                ui.label(RichText::new(match mode{
                    "choose-list"=>"Aucune liste classique compatible sur cette page. Vous pouvez en créer une.",
                    "sessions"=>"Aucune lecture active sur ce serveur.",
                    "guide"=>"Aucun programme à venir aujourd’hui.",
                    _=>"Aucun élément disponible.",
                }).color(DIM));
            });
        }
    }

    pub(super) fn gallery(&mut self, ui: &mut Ui, r: Rect) {
        let Some(id) = &self.extra.photo else { return };
        let data = self.data.clone();
        let photos: Vec<_> = rows(&data["items"])
            .iter()
            .filter(|m| m["kind"] == "photo")
            .collect();
        let Some(n) = photos.iter().position(|m| m["id"] == *id) else {
            self.extra.photo = None;
            return;
        };
        let m = photos[n];
        ui.painter().rect_filled(r, 0, Color32::BLACK);
        let bounds = r.shrink2(vec2(62., 70.));
        let path = if value(m, "art").is_empty() {
            value(m, "thumb")
        } else {
            value(m, "art")
        };
        if let Some(tex) = self.art.get(self.server.as_ref(), path, true) {
            let ratio = tex.aspect_ratio();
            let width = bounds.width().min(bounds.height() * ratio);
            let rr = Rect::from_center_size(bounds.center(), vec2(width, width / ratio));
            paint_texture(ui, rr, &tex, 0);
        } else {
            ui.painter().text(
                r.center(),
                Align2::CENTER_CENTER,
                "Aperçu indisponible ou en cours de chargement",
                font(15., false),
                DIM,
            );
        }
        clipped(
            ui,
            area(r.left() + 28., r.top() + 8., r.width() - 220., 48.),
            &title(m),
            20.,
            true,
            FG,
            1,
        );
        let caption = format!("{} / {}", n + 1, photos.len());
        ui.painter().text(
            r.center_bottom() - vec2(0., 32.),
            Align2::CENTER_CENTER,
            caption,
            font(15., false),
            DIM,
        );
        if button(
            ui,
            area(r.right() - 144., r.top() + 14., 124., 40.),
            "close-photo",
            "Fermer",
            "",
            false,
        ) {
            self.extra.photo = None;
        }
        if n > 0
            && (tool(
                ui,
                area(r.left() + 8., r.center().y - 21., 42., 42.),
                "Précédente",
                BACK,
            ) || ui.input(|s| s.key_pressed(Key::ArrowLeft)))
        {
            self.extra.photo = Some(value(photos[n - 1], "id").into());
        }
        if n + 1 < photos.len()
            && (tool(
                ui,
                area(r.right() - 50., r.center().y - 21., 42., 42.),
                "Suivante",
                NEXT,
            ) || ui.input(|s| s.key_pressed(Key::ArrowRight)))
        {
            self.extra.photo = Some(value(photos[n + 1], "id").into());
        }
    }
}
