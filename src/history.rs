//! Browser navigation across catalogue sections. Only the current section's
//! trail appears in the breadcrumbs. History never retains loaded pages.
use super::*;

const LIMIT: usize = 24;

pub(super) enum Destination {
    Page { view: View, section: bool },
    Settings,
}

impl Luma {
    pub(super) fn clear_history(&mut self) {
        self.history.clear();
        self.section_starts.clear();
        self.future.clear();
    }

    pub(super) fn reset_catalog(&mut self, view: View) {
        self.clear_history();
        self.display(view);
    }

    pub(super) fn trail(&self) -> &[View] {
        &self.history[self.section_starts.last().copied().unwrap_or(0)..]
    }

    fn push_history(&mut self, view: View) {
        if self.history.len() >= LIMIT {
            self.history.remove(0);
            self.section_starts.retain_mut(|start| {
                *start -= 1;
                *start > 0
            });
        }
        self.history.push(view);
    }

    fn push_forward(&mut self, next: Destination) {
        if self.future.len() >= LIMIT {
            self.future.remove(0);
        }
        self.future.push(next);
    }

    // A Discover result is displayed over the search without reloading it.
    // Retain its own card when crossing pages, never the entire result set.
    fn inline_title(&self) -> Option<View> {
        if self.view.mode != "discover" {
            return None;
        }
        let id = self.discover_detail.as_ref()?;
        let item = rows(&self.data["items"]).iter().find(|m| m["id"] == *id)?;
        let mut view = View::new("plex-title", value(item, "title")).with_id(id);
        view.subject = Some(Arc::new(item.clone()));
        Some(view)
    }

    fn display(&mut self, view: View) {
        self.view = view;
        self.screen = Screen::Library;
        self.reload(false);
    }

    fn visit(&mut self, view: View, section: bool) {
        self.push_history(self.view.clone());
        if let Some(title) = self.inline_title() {
            self.push_history(title);
        }
        if section {
            self.section_starts.push(self.history.len());
        }
        self.display(view);
    }

    pub(super) fn open(&mut self, view: View, keep: bool) {
        if self.view == view && self.discover_detail.is_none() {
            self.display(view);
            return;
        }
        self.future.clear();
        self.visit(view, !keep);
    }

    pub(super) fn back(&mut self) {
        self.back_by(1);
    }

    pub(super) fn back_by(&mut self, mut steps: usize) {
        if self.grid_editor.take().is_some()
            || self.extra.photo.take().is_some()
            || self.extra.confirm.take().is_some()
        {
            return;
        }
        if self.screen == Screen::Settings {
            self.push_forward(Destination::Settings);
            self.screen = Screen::Library;
            self.error.clear();
            return;
        }
        if self.screen == Screen::Protected {
            self.pin.clear();
            self.remember_profile = false;
            self.screen = Screen::Profiles;
            self.error.clear();
            return;
        }
        if self.screen != Screen::Library {
            return;
        }
        if self.tv_from_picker() {
            if !self.playing.is_empty() {
                self.error = "Arrêtez la lecture pour revenir aux serveurs.".into();
                return;
            }
            self.clear_history();
            self.data = Arc::new(Value::Null);
            self.view = View::new("home", "Accueil");
            self.screen = Screen::Servers;
            self.error.clear();
            return;
        }
        if self.view.mode != "plex-title" && self.discover_detail.is_some() {
            if let Some(view) = self.inline_title() {
                self.push_forward(Destination::Page {
                    view,
                    section: false,
                });
            }
            self.discover_detail = None;
            if steps <= 1 {
                return;
            }
            steps -= 1;
        }
        // A breadcrumb jump records all intermediate pages, but loads only
        // its final destination. The serial check rejects any stale replies.
        for _ in 0..steps {
            let section = self.section_starts.last() == Some(&self.history.len());
            if section {
                self.section_starts.pop();
            }
            let target = if let Some(view) = self.history.pop() {
                view
            } else if self.extra.local && self.view.mode != "offline" {
                View::new("offline", "Téléchargements")
            } else if !self.extra.local && self.view.mode != "home" {
                View::new("home", "Accueil")
            } else {
                return;
            };
            let view = std::mem::replace(&mut self.view, target);
            self.push_forward(Destination::Page { view, section });
        }
        self.reload(false);
    }

    fn forward(&mut self) {
        if self.screen != Screen::Library
            || self.grid_editor.is_some()
            || self.extra.photo.is_some()
            || self.extra.confirm.is_some()
        {
            return;
        }
        match self.future.pop() {
            Some(Destination::Page { view, section }) => {
                if !section
                    && self.view.mode == "discover"
                    && self.discover_detail.is_none()
                    && view.mode == "plex-title"
                    && !self.loading
                    && let Some(item) = rows(&self.data["items"])
                        .iter()
                        .find(|m| m["id"] == view.id)
                        .cloned()
                {
                    self.restore_discover_item(&item);
                } else {
                    self.visit(view, section);
                }
            }
            Some(Destination::Settings) => self.screen = Screen::Settings,
            None => {}
        }
    }

    pub(super) fn mouse_navigation(&mut self, ctx: &Context) {
        let button = ctx.input(|i| {
            [PointerButton::Extra1, PointerButton::Extra2]
                .into_iter()
                .find(|&button| i.pointer.button_pressed(button))
        });
        if let Some(button) = button {
            self.history_button(ctx, button);
        }
    }

    pub(super) fn history_button(&mut self, ctx: &Context, button: PointerButton) {
        if self.busy
            || self.starting
            || self.closing.is_some()
            || (!self.playing.is_empty() && !self.player_reduced())
            || ctx.output(|o| o.num_completed_passes > 0)
        {
            return;
        }
        if ctx.memory(|m| m.any_popup_open()) {
            ctx.memory_mut(|m| m.close_popup());
        } else if button == PointerButton::Extra1 {
            self.back();
        } else if button == PointerButton::Extra2 {
            self.forward();
        }
    }
}
