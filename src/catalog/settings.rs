//! Settings stay on top of the current catalogue page, including its selection and history.
use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum Section {
    #[default]
    Playback,
    Audio,
    Memory,
    Windows,
    Account,
    Shortcuts,
    Updates,
}

impl Section {
    const ALL: [Self; 7] = [
        Self::Playback,
        Self::Audio,
        Self::Memory,
        Self::Windows,
        Self::Account,
        Self::Shortcuts,
        Self::Updates,
    ];

    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Playback => (PLAY, "Lecture"),
            Self::Audio => (MUSIC, "Audio et sous-titres"),
            Self::Memory => ("\u{E950}", "Mémoire"),
            Self::Windows => (SHOW, "Windows"),
            Self::Account => (PERSON, "Compte et serveur"),
            Self::Shortcuts => ("\u{E765}", "Raccourcis"),
            Self::Updates => (REFRESH, "Mises à jour"),
        }
    }
}

fn hint(ui: &mut Ui, message: impl Into<String>) {
    ui.label(RichText::new(message).color(DIM).size(14.));
}

// Keep the description and switch in the same keyboard and pointer target.
fn toggle(ui: &mut Ui, enabled: &mut bool, name: &str, description: &str) -> bool {
    let width = ui.available_width();
    let text_width = (width - 100.).max(40.);
    let heading = ui
        .painter()
        .layout(name.into(), font(16., true), FG, text_width);
    let detail = ui
        .painter()
        .layout(description.into(), font(14., false), DIM, text_width);
    let height = heading.size().y + detail.size().y + 31.;
    let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let mut res = hit(ui, row, name);
    if res.clicked() {
        *enabled = !*enabled;
        res.mark_changed();
    }
    res.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, ui.is_enabled(), *enabled, name));
    if res.gained_focus() {
        res.scroll_to_me(None);
    }
    let over = res.has_focus() || res.hovered();
    let p = ui.painter();
    p.rect_filled(row, 10, if over { HOVER } else { PANEL });
    let at = row.min + vec2(17., 13.);
    p.galley(at + vec2(0., heading.size().y + 5.), detail, DIM);
    p.galley(at, heading, FG);
    let track = Rect::from_center_size(row.right_center() - vec2(39., 0.), vec2(42., 24.));
    let (fill, stroke, knob, offset) = if *enabled {
        (ACCENT, Stroke::NONE, ON_ACCENT, 9.)
    } else {
        (BG, Stroke::new(1.5_f32, BORDER), PALE, -9.)
    };
    p.rect(track, 12, fill, stroke, StrokeKind::Inside);
    p.circle_filled(track.center() + vec2(offset, 0.), 8., knob);
    res.changed()
}

impl Luma {
    pub(super) fn settings_ui(&mut self, ui: &mut Ui, r: Rect) {
        let id = ui.make_persistent_id("settings-section");
        let mut section = ui.data(|d| d.get_temp::<Section>(id)).unwrap_or_default();
        let pad = if r.width() < 980. { 18. } else { 32. };
        let body = r.shrink2(vec2(pad, 12.));
        let width = body.width().min(1040.);
        let left = body.center().x - width / 2.;
        let header = area(left, body.top(), width, 42.);
        label(ui, header.left_center(), "Réglages", 30., true, FG);
        let back = header
            .with_min_x(header.right() - 115.)
            .shrink2(vec2(0., 2.));
        if button(ui, back, "settings-back", "Retour", BACK, false) {
            self.back();
            return;
        }

        let top = header.bottom() + 16.;
        let nav_width = if width < 870. { 204. } else { 235. };
        let rail = area(left, top, nav_width, body.bottom() - top);
        let mut menu = ui.new_child(UiBuilder::new().id_salt("settings-menu").max_rect(rail));
        menu.spacing_mut().item_spacing.y = 4.;
        ScrollArea::vertical()
            .id_salt("sections")
            .show(&mut menu, |ui| {
                for item in Section::ALL {
                    let (symbol, text) = item.label();
                    if nav_row(ui, text, symbol, text, section == item) {
                        section = item;
                        ui.data_mut(|d| d.insert_temp(id, item));
                    }
                }
            });

        let x = rail.right() + pad;
        let pane = area(x, top, header.right() - x, rail.height());
        let mut page = ui.new_child(
            UiBuilder::new()
                .id_salt(("settings", section))
                .max_rect(pane),
        );
        page.spacing_mut().interact_size.y = 30.;
        page.style_mut()
            .text_styles
            .insert(TextStyle::Button, font(15., false));
        ScrollArea::vertical().auto_shrink([false, false]).show(&mut page, |ui| {
            Frame::NONE.inner_margin(Margin::symmetric(5, 4)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new(section.label().1).font(font(23., true)).color(FG));
                match section {
                    Section::Playback | Section::Audio | Section::Memory => self.player_settings(ui, section),
                    Section::Windows => {
                        hint(ui, "Ces choix s’appliquent à votre session Windows, quel que soit le profil Plex.");
                        ui.add_space(6.);
                        self.windows.preferences(ui);
                    }
                    Section::Account => self.account_settings(ui),
                    Section::Shortcuts => self.shortcuts(ui),
                    Section::Updates => updates(ui),
                }
            });
        });
    }

    fn player_settings(&mut self, ui: &mut Ui, section: Section) {
        let options = &mut self.settings;
        let mut changed = false;
        if section != Section::Memory {
            hint(ui, "Ces choix s’appliquent à la prochaine lecture.");
        }
        match section {
            Section::Playback => {
                let mut hardware = !options.software_decoding;
                changed |= toggle(
                    ui,
                    &mut hardware,
                    "Décodage matériel si disponible",
                    "Utilisez la carte graphique pour soulager le processeur.",
                );
                options.software_decoding = !hardware;
                changed |= toggle(
                    ui,
                    &mut options.fullscreen,
                    "Ouvrir en plein écran",
                    "La touche F permet de revenir en fenêtre pendant la lecture.",
                );
                changed |= toggle(
                    ui,
                    &mut options.skip_intro,
                    "Passer les introductions",
                    "En lecture directe, ignorez les génériques signalés par Plex.",
                );
            }
            Section::Audio => {
                let mut stereo = !options.native_audio;
                changed |= toggle(
                    ui,
                    &mut stereo,
                    "Stéréo avec dialogues renforcés",
                    "Renforcez les voix des pistes 5.1 et 7.1 au casque ou sur deux enceintes. Désactivez cette option pour un système multicanal.",
                );
                options.native_audio = !stereo;
                changed |= toggle(
                    ui,
                    &mut options.original_audio,
                    "Privilégier la version originale",
                    "Sélectionnez la piste d’origine quand elle est identifiée. Désactivez cette option pour privilégier le français.",
                );
                changed |= toggle(
                    ui,
                    &mut options.no_subtitles,
                    "Désactiver les sous-titres au démarrage",
                    "Changez de piste avec la touche J ou le menu Sous-titres.",
                );
            }
            Section::Memory => {
                changed |= toggle(
                    ui,
                    &mut options.small_cache,
                    "Réduire les mémoires tampons",
                    "Limitez la mémoire utilisée par les vidéos et les affiches. En cas de coupures, laissez ce réglage désactivé.",
                );
                let ahead = crate::player::ReadAhead::distant(options.small_cache);
                let limit = if options.small_cache { 16. } else { 32. };
                let used = self.art.size_mib();
                ui.add_space(6.);
                ui.label(RichText::new("Lecture à distance").font(font(16., true)));
                hint(
                    ui,
                    format!(
                        "Jusqu’à {} s d’avance dans la limite de {} Mio à la prochaine lecture. Si les coupures persistent, réduisez le débit sur la fiche du titre.",
                        ahead.seconds, ahead.mib
                    ),
                );
                ui.add_space(6.);
                ui.label(RichText::new("Cache des affiches").font(font(16., true)));
                let (track, _) = ui.allocate_exact_size(
                    vec2(ui.available_width(), PROGRESS_HEIGHT),
                    Sense::hover(),
                );
                progress_track(ui, track, used / limit, HOVER);
                hint(
                    ui,
                    format!("{used:.1} Mio utilisés sur {limit} Mio").replace('.', ","),
                );
            }
            _ => return,
        }
        if changed {
            const SAVE_ERROR: &str =
                "Impossible d’enregistrer ces réglages. Ils restent actifs jusqu’à la fermeture.";
            let result = serde_json::to_vec_pretty(options)
                .map_err(std::io::Error::other)
                .and_then(|bytes| std::fs::write(&self.prefs, bytes));
            if result.is_err() {
                self.error = SAVE_ERROR.into();
            } else if self.error == SAVE_ERROR {
                self.error.clear();
            }
        }
    }

    fn account_settings(&mut self, ui: &mut Ui) {
        if self.server.is_some() && !self.extra.local {
            let server = value(&self.info, "name");
            let mode = value(&self.info, "mode");
            if !server.is_empty() {
                hint(ui, format!("{server}   ·   {mode}"));
            }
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
            hint(
                ui,
                "Connexion automatique activée. Pour redemander le PIN, choisissez « Changer de profil ».",
            );
        }
        let blocked = if !self.playing.is_empty() {
            Some("Arrêtez la lecture pour changer de session.")
        } else if self.extra.editing || self.extra.downloads.busy() {
            Some("Terminez les opérations et les téléchargements avant de changer de session.")
        } else if self.busy {
            Some("Opération en cours…")
        } else {
            None
        };
        ui.add_enabled_ui(blocked.is_none(), |ui| {
            ui.horizontal_wrapped(|ui| {
                for (text, job) in [
                    ("Changer de profil", Job::Profiles),
                    ("Changer de serveur", Job::Servers),
                    ("Déconnexion", Job::Logout),
                ] {
                    if self.extra.local && !matches!(job, Job::Logout) {
                        continue;
                    }
                    if ui
                        .add(Button::new(text).min_size(vec2(141., 36.)).corner_radius(8))
                        .clicked()
                    {
                        if matches!(job, Job::Logout) {
                            if let Some(root) = self.extra.root.clone() {
                                self.submit(Job::InspectCopies(root, self.serial));
                            } else {
                                self.extra.confirm = Some(extras::Confirm::Logout(None));
                            }
                        } else {
                            self.leave(job);
                        }
                    }
                }
            });
        });
        if let Some(reason) = blocked {
            hint(ui, reason);
        }
        ui.add_space(8.);
        ui.label(RichText::new("Téléchargements").font(font(16., true)));
        let download_note = if self.extra.local {
            "Hors connexion, seules les copies et positions de lecture locales sont utilisées."
        } else if self.info["profileProtected"] == true && self.extra.root.is_some() {
            "Ce profil exige une vérification en ligne. Les nouveaux médias sont protégés par votre compte Windows. Les anciens restent en clair."
        } else if self.extra.root.is_some() {
            "Les nouvelles copies sont protégées par votre compte Windows. Les anciennes restent en clair. La déconnexion permet de choisir les copies à conserver."
        } else {
            self.download_problem()
        };
        hint(ui, download_note);
    }

    fn shortcuts(&mut self, ui: &mut Ui) {
        if !self.extra.local {
            ui.horizontal_wrapped(|ui| {
                for (mode, name, visible) in [
                    ("resume", "Reprendre", true),
                    ("playlists", "Listes de lecture", true),
                    ("tv", "TV en direct", true),
                    (
                        "sessions",
                        "Activité",
                        self.server.as_ref().is_some_and(|s| s.owned),
                    ),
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
            ui.add_space(6.);
        }
        let key = |ui: &mut Ui, binding: &str, text: &str| {
            ui.horizontal(|ui| {
                ui.add_sized(
                    vec2(144., 26.),
                    Label::new(RichText::new(binding).font(font(14., true)).color(ACCENT)),
                );
                ui.label(text);
            });
        };
        ui.label(RichText::new("Navigation").font(font(16., true)));
        if !self.extra.local {
            key(ui, "Ctrl + F ou Ctrl + K", "Rechercher un titre");
        }
        key(ui, "Échap", "Quitter le plein écran ou revenir en arrière");
        key(ui, "Boutons latéraux", "Page précédente ou suivante");
        key(ui, "F11", "Activer ou quitter le plein écran");
        ui.add_space(6.);
        ui.label(RichText::new("Dans le grand lecteur").font(font(16., true)));
        for (binding, text) in [
            (
                "Échap",
                "Fermer le menu, quitter le plein écran ou réduire le lecteur",
            ),
            ("Espace", "Lire ou mettre en pause"),
            ("←  /  →", "Reculer de 10 s ou avancer de 30 s"),
            ("Boutons latéraux", "Reculer de 10 s ou avancer de 30 s"),
            (
                "Ctrl + ←  /  Ctrl + →",
                "Titre précédent ou suivant dans la file",
            ),
            ("↑  /  ↓", "Régler le volume ou parcourir un menu"),
            ("Entrée", "Valider le choix dans un menu"),
            ("M", "Couper ou rétablir le son"),
            ("J  /  Maj + J", "Sous-titres suivants ou précédents"),
            ("F ou F11", "Activer ou quitter le plein écran"),
            ("Q", "Arrêter la lecture"),
        ] {
            key(ui, binding, text);
        }
    }
}

fn updates(ui: &mut Ui) {
    let version = concat!(
        "RustFlix ",
        env!("CARGO_PKG_VERSION"),
        "   ·   Client natif Windows"
    );
    ui.label(RichText::new(version).font(font(16., true)));
    hint(
        ui,
        "RustApps vérifie la version disponible et vous propose la mise à jour si nécessaire.",
    );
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

#[cfg(test)]
mod tests {
    use super::*;

    fn with_settings(test: impl FnOnce(&Context, &mut Luma)) {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        app.screen = Screen::Settings;
        app.server = Some(Server::local("http://127.0.0.1", "fixture"));
        app.info = serde_json::json!({"name":"Salon", "mode":"Réseau local"});
        test(&ctx, &mut app);
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn render(
        ctx: &Context,
        app: &mut Luma,
        section: Section,
        width: f32,
        height: f32,
    ) -> Vec<String> {
        let screen = area(0., 0., width, height);
        let input = RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        ctx.run(input, |ctx| {
            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                let id = ui.make_persistent_id("settings-section");
                ui.data_mut(|d| d.insert_temp(id, section));
                app.settings_ui(ui, screen.with_min_y(app.bar_height(width)));
            });
        })
        .shapes
        .into_iter()
        .filter_map(|s| {
            let Shape::Text(t) = s.shape else { return None };
            let rect = Rect::from_min_size(t.pos, t.galley.size());
            let label = t.galley.text();
            assert!(
                rect.left() >= s.clip_rect.left() - 1. && rect.right() <= s.clip_rect.right() + 1.,
                "Label clipped at width {width}: {label:?} {rect:?} {:?}",
                s.clip_rect
            );
            s.clip_rect
                .contains(rect.center())
                .then(|| label.to_owned())
        })
        .collect()
    }

    #[test]
    fn every_section_stays_accessible_at_the_minimum_and_standard_sizes() {
        with_settings(|ctx, app| {
            let settings = serde_json::to_value(&app.settings).unwrap();
            for (width, height) in [(820., 566.), (900., 610.), (1280., 810.), (1920., 1080.)] {
                for (section, expected) in [
                    (Section::Playback, "Passer les introductions"),
                    (Section::Audio, "Stéréo avec dialogues renforcés"),
                    (Section::Memory, "Cache des affiches"),
                    (Section::Windows, "Démarrer avec Windows"),
                    (Section::Account, "Ouvrir ce serveur au démarrage"),
                    (Section::Shortcuts, "Activité"),
                    (Section::Updates, "Mettre à jour"),
                ] {
                    let labels = render(ctx, app, section, width, height);
                    for text in Section::ALL
                        .map(|s| s.label().1)
                        .into_iter()
                        .chain(["Retour", expected])
                    {
                        assert!(
                            labels.iter().any(|label| label == text),
                            "{width} {text}: {labels:?}"
                        );
                    }
                }
            }
            assert_eq!(settings, serde_json::to_value(&app.settings).unwrap());
            assert!(!app.prefs.exists());
        });
    }

    #[test]
    fn settings_explain_session_locks_and_hide_unavailable_actions_offline() {
        with_settings(|ctx, app| {
            app.extra.editing = true;
            let account = render(ctx, app, Section::Account, 1280., 810.);
            assert!(
                account
                    .iter()
                    .any(|t| t.starts_with("Terminez les opérations"))
            );
            app.extra.editing = false;
            app.extra.local = true;
            app.server = None;
            let account = render(ctx, app, Section::Account, 1280., 810.);
            assert!(account.iter().any(|t| t == "Déconnexion"));
            assert!(!account.iter().any(|t| t.starts_with("Changer de")));
            let shortcuts = render(ctx, app, Section::Shortcuts, 1280., 810.);
            assert!(!shortcuts.iter().any(|t| matches!(
                t.as_str(),
                "Activité" | "TV en direct" | "Rechercher un titre"
            )));
            assert!(shortcuts.iter().any(|t| t == "Arrêter la lecture"));
        });
    }
}
