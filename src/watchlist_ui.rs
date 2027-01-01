use super::*;
use crate::{library, watchlist};

#[cfg(test)]
#[path = "../qa/watchlist.rs"]
mod tests;

pub(super) const BOOKMARK: &str = "\u{E8A4}";

pub(super) enum Membership {
    Hidden,
    Unmatched,
    Checking,
    Known { guid: String, listed: bool },
    Failed(String),
}

impl Luma {
    pub(super) fn show_discover_item(&mut self, item: &Value) {
        if self.view.mode == "discover" && self.discover_detail.is_none() {
            self.future.clear();
        }
        self.restore_discover_item(item);
    }

    pub(super) fn restore_discover_item(&mut self, item: &Value) {
        let guid = value(item, "id").to_owned();
        self.art.reset(false);
        self.discover_detail = Some(guid.clone());
        if !item["people"].is_array()
            && let Some(list) = self.watchlist.clone()
        {
            let serial = self.serial;
            Arc::make_mut(&mut self.data)["creditRequest"] = guid.clone().into();
            self.api.recommendations(move || {
                let info = list.information(&guid);
                Update::DiscoverInfo(serial, guid, info)
            });
        }
    }

    pub(super) fn merge_discover_info(&mut self, info: Option<Value>) {
        let data = Arc::make_mut(&mut self.data);
        let requested = data["creditRequest"].take();
        let Some(mut info) = info else {
            data["creditFailure"] = requested;
            return;
        };
        data["creditFailure"] = Value::Null;
        if let Some(item) = data
            .get_mut("items")
            .and_then(Value::as_array_mut)
            .and_then(|items| items.iter_mut().find(|m| m["id"] == info["id"]))
        {
            // An edit may have completed while this request was in flight.
            for key in [
                "summary",
                "year",
                "genres",
                "thumb",
                "art",
                "duration",
                "inWatchlist",
                "facts",
                "people",
                "tagline",
            ] {
                let better_art = matches!(key, "thumb" | "art") && !value(&info, key).is_empty();
                if better_art || ((item[key].is_null() || item[key] == "") && !info[key].is_null())
                {
                    item[key] = info[key].take();
                }
            }
        }
    }

    pub(super) fn plex_toggle(&mut self, ui: &mut Ui, r: Rect, item: &Value, full: bool) {
        let id = value(item, "id");
        let listed = self.view.mode == "watchlist" || item["inWatchlist"] == true;
        let pending = self
            .extra
            .watchlist_edit
            .as_ref()
            .is_some_and(|(key, _)| key == id);
        let (caption, symbol) = match (pending, listed, full) {
            (true, ..) => ("En cours…", ""),
            (_, true, true) => ("Retirer de la Watchlist", CHECK),
            (_, true, false) => ("Retirer", "\u{E738}"),
            (_, false, true) => ("Ajouter à la Watchlist", "\u{E710}"),
            (_, false, false) => ("Watchlist", "\u{E710}"),
        };
        let mut child = ui.new_child(UiBuilder::new().id_salt(("plex-toggle", id)).max_rect(r));
        if self.extra.editing || self.loading {
            child.disable();
        }
        let clicked = button(
            &mut child,
            r,
            "toggle",
            caption,
            symbol,
            !listed && !pending,
        );
        if let Some(response) = ui.ctx().read_response(child.make_persistent_id("toggle")) {
            response.on_hover_text(if listed {
                "Retirer de la Watchlist Plex"
            } else {
                "Ajouter à la Watchlist Plex"
            });
        }
        if clicked && let Err(e) = self.set_watchlist(id, !listed) {
            self.error = e;
        }
    }

    // Keep Discover metadata independent of local rating keys and playback.
    // Returning to results reuses the loaded page and its scroll position.
    pub(super) fn plex_detail(&mut self, ui: &mut Ui, m: &Value) {
        let w = ui.available_width();
        let h = (w * 0.39).clamp(350., 490.);
        let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
        let text = self.detail_art(ui, r, m, 0.).text;
        let x = text.left();
        let y = r.top() + (h * 0.09).min(40.);
        if button(
            ui,
            area(x, y, 162., 36.),
            "results",
            if self.view.mode == "plex-title" {
                "Retour"
            } else {
                "Résultats"
            },
            BACK,
            false,
        ) {
            self.back();
            return;
        }
        let kind = if m["kind"] == "movie" {
            "FILM"
        } else {
            "SÉRIE"
        };
        label(
            ui,
            pos2(x, y + 76.),
            &format!("PLEX   /   {kind}"),
            13.,
            true,
            ACCENT,
        );
        let tw = text.width();
        let size = (w * 0.045).clamp(30., 54.).min((h - 265.) / 2.7);
        let mut job =
            epaint::text::LayoutJob::simple(value(m, "title").to_owned(), font(size, true), FG, tw);
        job.wrap.max_rows = 2;
        let title = ui.painter().layout_job(job);
        let top = pos2(x, y + 89.);
        let summary_y = top.y + title.size().y + 14.;
        ui.painter().galley(top, title, FG);
        let buttons = r.bottom() - 86.;
        let summary = value(m, "summary");
        // Use the space below short titles when the whole synopsis fits.
        // Never truncate the full text or repeat it below the artwork.
        let inline_summary =
            !summary.is_empty() && summary_y + 24. <= buttons - 52. && summary.len() <= 1200 && {
                let body =
                    ui.painter()
                        .layout(summary.to_owned(), font(17., false), PALE, tw.min(600.));
                let fits = summary_y + body.size().y <= buttons - 52.;
                if fits {
                    ui.painter().galley(pos2(x, summary_y), body, PALE);
                }
                fits
            };
        let mut meta = Vec::new();
        if num(m, "year") > 0 {
            meta.push(num(m, "year").to_string());
        }
        if num(m, "duration") > 0 {
            meta.push(clock(num(m, "duration")));
        }
        if !value(m, "genres").is_empty() {
            meta.push(value(m, "genres").into());
        }
        clipped(
            ui,
            area(x, buttons - 44., tw, 32.),
            &meta.join("   ·   "),
            15.,
            true,
            FG,
            1,
        );
        let compact = tw < 474.;
        let first = if compact { 146. } else { 240. };
        self.plex_toggle(ui, area(x, buttons, first, 46.), m, !compact);
        if button(
            ui,
            area(x + first + 12., buttons, (tw - first - 12.).min(222.), 46.),
            "on-server",
            if tw < 370. {
                "Mon serveur"
            } else {
                "Voir sur mon serveur"
            },
            SERVER,
            false,
        ) {
            if self.view.mode != "plex-title" {
                self.discover_detail = None;
            }
            if let Err(e) = self.select_watchlist(value(m, "id")) {
                self.error = e;
            }
        }
        Frame::NONE.inner_margin(Margin::same(30)).show(ui, |ui| {
            ui.set_max_width((w - 65.).min(820.));
            if !inline_summary && !summary.is_empty() {
                ui.label(RichText::new(summary).font(font(17., false)).color(PALE));
            }
            ui.label(
                RichText::new("La lecture nécessite une copie disponible sur le serveur actif.")
                    .color(DIM),
            );
        });
        if self.data["creditRequest"] == m["id"] {
            ui.indent("credits-pending", |ui| {
                ui.label("Chargement de la distribution…")
            });
        } else if self.data["creditFailure"] == m["id"] {
            ui.indent("credits-retry", |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Distribution et détails indisponibles.");
                    if ui.link("Réessayer").clicked() {
                        self.show_discover_item(m);
                    }
                });
            });
        } else {
            self.credits_ui(ui, m);
        }
    }

    pub(super) fn load_watchlist(&mut self) {
        let Some(list) = self.watchlist.clone() else {
            self.loading = false;
            self.error =
                "Reconnectez votre profil pour accéder au catalogue et à la Watchlist Plex.".into();
            return;
        };
        let (serial, start) = (self.serial, self.view.start);
        let query = (self.view.mode == "discover").then(|| self.view.term.clone());
        self.api.watchlist(move || {
            match query.map_or_else(|| list.page(start), |q| list.search(&q, start)) {
                Ok(data) => Update::Page(serial, data),
                Err(error) => Update::Failed(serial, error),
            }
        });
    }

    // The local page is already usable. Query the profile independently so
    // a slow or unsupported Discover request never prevents local playback.
    pub(super) fn check_membership(&mut self) {
        let Some(list) = self.watchlist.clone() else {
            return;
        };
        if self.view.mode == "recommendation" {
            let item = self.data.clone();
            let serial = self.serial;
            self.membership = Membership::Checking;
            self.api.watchlist(move || {
                match list.match_recommendation(
                    value(&item, "kind"),
                    value(&item, "imdb"),
                    value(&item, "tmdb"),
                ) {
                    Ok(Some(plex)) => Update::RecommendationMatched(serial, plex),
                    Ok(None) => Update::Membership(serial, Ok(None)),
                    Err(e) => Update::Membership(serial, Err(e)),
                }
            });
            return;
        }
        let guid = self.data["watchlistGuid"].as_str().map(str::to_owned);
        let parent = match self.view.mode {
            "detail" if self.data["kind"] == "movie" || self.data["kind"] == "show" => None,
            "detail" if self.data["kind"] == "episode" => self.data["showId"].as_str(),
            "children"
                if guid.is_some()
                    || rows(&self.data["items"])
                        .iter()
                        .any(|m| m["kind"] == "season") =>
            {
                Some(self.view.id.as_str())
            }
            _ => return,
        };
        let fallback = parent
            .zip(self.server.as_ref())
            .map(|(id, s)| (id.to_owned(), s.clone()));
        let serial = self.serial;
        self.membership = Membership::Checking;
        self.api.watchlist(move || {
            let check = || -> Result<_, String> {
                let guid = match (guid, fallback) {
                    (Some(guid), _) => guid,
                    (None, Some((id, server))) => {
                        let show = library::details(&server, &id)?;
                        if show["kind"] != "show" {
                            return Ok(None);
                        }
                        let Some(guid) = show["watchlistGuid"].as_str() else {
                            return Ok(None);
                        };
                        guid.to_owned()
                    }
                    _ => return Ok(None),
                };
                let listed = list.contains(&guid)?;
                Ok(Some((guid, listed)))
            };
            Update::Membership(serial, check())
        });
    }

    pub(super) fn select_watchlist(&mut self, guid: &str) -> Result<(), String> {
        if self.loading
            || !matches!(self.view.mode, "watchlist" | "discover" | "plex-title")
            || watchlist::kind(guid).is_none()
            || !rows(&self.data["items"]).iter().any(|m| m["id"] == guid)
        {
            return Err("Titre absent de la page affichée.".into());
        }
        let server = self.server.clone().ok_or("Serveur déconnecté.")?;
        let guid = guid.to_owned();
        self.serial += 1;
        self.loading = true;
        self.error.clear();
        let serial = self.serial;
        self.api.watchlist(move || {
            Update::WatchlistMatch(serial, library::resolve_watchlist(&server, &guid))
        });
        Ok(())
    }

    // Both RustPilot and native buttons must target a visible title. The
    // caller never supplies a provider key for an arbitrary account write.
    pub(super) fn set_watchlist(&mut self, id: &str, add: bool) -> Result<(), String> {
        if self.loading || self.extra.editing || self.screen != Screen::Library {
            return Err("Attendez la fin du chargement ou de la modification.".into());
        }
        let list = self.watchlist.clone().ok_or("Profil Plex déconnecté.")?;
        let mut check = false;
        let guid = match (&self.membership, self.view.mode) {
            (_, "discover" | "plex-title") if watchlist::kind(id).is_some() => {
                let item = rows(&self.data["items"])
                    .iter()
                    .find(|item| item["id"] == id)
                    .ok_or("Titre absent des résultats Plex.")?;
                let listed = item["inWatchlist"].as_bool();
                if listed == Some(add) {
                    return Ok(());
                }
                check = listed.is_none();
                id.to_owned()
            }
            (_, "watchlist")
                if !add
                    && rows(&self.data["items"])
                        .iter()
                        .any(|item| item["id"] == id) =>
            {
                id.to_owned()
            }
            (Membership::Known { guid, listed }, "detail" | "children" | "recommendation")
                if self.view.id == id =>
            {
                if *listed == add {
                    return Ok(());
                }
                guid.clone()
            }
            _ => {
                return Err(
                    "Ouvrez le film ou la série et attendez la vérification de la Watchlist."
                        .into(),
                );
            }
        };
        self.error.clear();
        self.extra.editing = true;
        self.extra.watchlist_edit = Some((guid.clone(), add));
        self.api.change(self.serial, move || {
            // Discover often omits account state. Check just this title,
            // without a separate profile request for every visible poster.
            if check && list.contains(&guid)? == add {
                return Ok(if add {
                    "Déjà dans votre Watchlist Plex."
                } else {
                    "Titre absent de votre Watchlist Plex."
                });
            }
            list.set(&guid, add)
        });
        Ok(())
    }

    pub(super) fn watchlist_changed(&mut self, serial: u64, guid: String, listed: bool) {
        for view in self
            .history
            .iter_mut()
            .chain(self.future.iter_mut().filter_map(|step| match step {
                history::Destination::Page { view, .. } => Some(view),
                history::Destination::Settings => None,
            }))
            .chain(std::iter::once(&mut self.view))
        {
            if view.mode == "plex-title"
                && view.id == guid
                && let Some(seed) = view.subject.as_mut()
            {
                Arc::make_mut(seed)["inWatchlist"] = listed.into();
            }
        }
        if matches!(self.view.mode, "discover" | "plex-title") {
            if let Some(item) = Arc::make_mut(&mut self.data)
                .get_mut("items")
                .and_then(Value::as_array_mut)
                .and_then(|items| items.iter_mut().find(|item| item["id"] == guid))
            {
                item["inWatchlist"] = listed.into();
            }
        } else if self.view.mode == "watchlist" {
            if !listed
                && self.serial == serial
                && self.view.start > 0
                && rows(&self.data["items"]).len() == 1
                && self.data["next"].is_null()
            {
                self.view.start = self.view.start.saturating_sub(library::PAGE_SIZE);
            }
            let screen = self.screen;
            self.refresh();
            self.screen = screen;
        } else if self.serial == serial
            || matches!(&self.membership, Membership::Known {guid: current, ..} if *current == guid)
        {
            // Preserve the selected local version and playback quality.
            self.membership = Membership::Known { guid, listed };
        } else if matches!(self.membership, Membership::Checking) {
            self.check_membership();
        }
    }

    pub(super) fn watchlist_button(&mut self, ui: &mut Ui, rect: Rect) {
        let episode = self.data["kind"] == "episode";
        let compact = rect.width() < 207.;
        let (caption, symbol, hint) = match &self.membership {
            Membership::Hidden => return,
            Membership::Unmatched => {
                clipped(ui, rect, "Sans identifiant Plex", 13., false, DIM, 1);
                return;
            }
            Membership::Checking => {
                clipped(ui, rect, "Watchlist…", 14., false, DIM, 1);
                return;
            }
            Membership::Failed(reason) => (
                if compact {
                    "Watchlist"
                } else {
                    "Réessayer la Watchlist"
                },
                REFRESH,
                reason.as_str(),
            ),
            Membership::Known { listed, .. } => {
                let name = match (*listed, episode) {
                    (true, true) => "Retirer la série de la Watchlist",
                    (true, false) => "Retirer de la Watchlist",
                    (false, true) => "Ajouter la série à la Watchlist",
                    (false, false) => "Ajouter à la Watchlist",
                };
                let symbol = match (compact, listed) {
                    (true, true) => "\u{E738}",
                    (true, false) => "\u{E710}",
                    (false, true) => CHECK,
                    (false, false) => BOOKMARK,
                };
                (if compact { "Watchlist" } else { name }, symbol, name)
            }
        };
        let mut child = ui.new_child(UiBuilder::new().id_salt("watchlist-action").max_rect(rect));
        if self.extra.editing {
            child.disable();
        }
        let clicked = button(&mut child, rect, "watchlist-toggle", caption, symbol, false);
        if let Some(res) = child
            .ctx()
            .read_response(child.make_persistent_id("watchlist-toggle"))
        {
            res.on_hover_text(hint);
        }
        if clicked {
            match self.membership {
                Membership::Failed(_) => self.check_membership(),
                Membership::Known { listed, .. } => {
                    if let Err(e) = self.set_watchlist(&self.view.id.clone(), !listed) {
                        self.error = e;
                    }
                }
                _ => {}
            }
        }
    }
}
