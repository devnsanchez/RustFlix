use crate::style::{DIM, ERROR};
use eframe::egui::{Checkbox, Context, RichText, Ui, ViewportCommand};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[path = "startup.rs"]
mod startup;
#[path = "tray.rs"]
mod tray;

const TRAY_ERROR: &str = "Icône Windows indisponible. RustFlix reste visible. Une nouvelle fermeture quittera l’application.";

pub(super) struct Options {
    path: PathBuf,
    close_to_tray: bool,
    startup: Result<bool, &'static str>,
    tray: Option<tray::Tray>,
    pub(super) listener: Option<crate::instance::Listener>,
    quitting: bool,
    error: Option<&'static str>,
}

impl Options {
    pub(super) fn load(dir: &Path) -> Self {
        let path = dir.join("windows.json");
        let close_to_tray = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|settings| settings["close_to_tray"] == true);
        Self {
            path,
            close_to_tray,
            startup: Ok(false),
            tray: None,
            listener: None,
            quitting: false,
            error: None,
        }
    }

    pub(super) fn read_startup(&mut self) {
        self.startup = startup::registration(None);
    }

    fn set_close_to_tray(&mut self, enabled: bool) {
        let settings = serde_json::json!({"close_to_tray": enabled});
        if fs::write(&self.path, settings.to_string()).is_ok() {
            self.close_to_tray = enabled;
            self.error = None;
        } else {
            self.error = Some("Impossible d’enregistrer le réglage de fermeture.");
        }
    }

    pub(super) fn preferences(&mut self, ui: &mut Ui) {
        let mut close = self.close_to_tray;
        if ui
            .checkbox(&mut close, "Fermer dans la zone de notification")
            .changed()
        {
            self.set_close_to_tray(close);
        }
        if self.close_to_tray {
            ui.label(RichText::new(
                "La croix laisse la lecture et les téléchargements en cours. Un clic droit sur l’icône permet de quitter RustFlix."
            ).color(DIM));
        }
        if let Some(message) = self.error {
            ui.colored_label(ERROR, message);
        }
        let mut start = self.startup.unwrap_or(false);
        if ui
            .add_enabled(
                self.startup.is_ok(),
                Checkbox::new(&mut start, "Démarrer avec Windows"),
            )
            .changed()
        {
            self.startup = startup::registration(Some(start));
        }
        if let Err(message) = self.startup {
            ui.colored_label(ERROR, message);
            if ui.button("Vérifier à nouveau").clicked() {
                self.read_startup();
            }
        }
    }

    pub(super) fn quit(&mut self, ctx: &Context) {
        self.quitting = true;
        ctx.send_viewport_cmd(ViewportCommand::Close);
    }

    fn should_hide(&self, benchmark: bool) -> bool {
        self.close_to_tray && !self.quitting && !benchmark
    }

    // Return true only for a real exit. Hiding must not interrupt libmpv,
    // cancel downloads or discard a final request from the player.
    pub(super) fn process(
        &mut self,
        ctx: &Context,
        frame: &eframe::Frame,
        benchmark: bool,
        error: &mut String,
    ) -> bool {
        let requested = self.listener.as_ref().is_some_and(|l| l.take_request());
        if let Some(event) = self.tray.as_ref().and_then(tray::Tray::poll) {
            if event == tray::Event::Quit {
                self.quit(ctx);
            } else {
                self.tray = None;
                ctx.send_viewport_cmd(ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
                if event == tray::Event::Open {
                    ctx.send_viewport_cmd(ViewportCommand::Focus);
                } else {
                    self.tray_failed(error);
                }
            }
        } else if requested && !self.quitting {
            self.tray = None;
            ctx.send_viewport_cmd(ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
        }
        if !ctx.input(|i| i.viewport().close_requested()) {
            return false;
        }
        if !self.should_hide(benchmark) {
            return true;
        }
        ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        if self.tray.is_none() {
            self.tray = tray::Tray::attach(frame);
            if self.tray.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            } else {
                self.tray_failed(error);
            }
        }
        false
    }

    fn tray_failed(&mut self, error: &mut String) {
        // Preserve the saved choice for the next launch.
        self.close_to_tray = false;
        self.error = Some(TRAY_ERROR);
        *error = TRAY_ERROR.into();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closure_is_local_persistent_and_independent_of_sign_in_and_quit() {
        let dir = std::env::temp_dir().join(format!("luma-options-{}", uuid::Uuid::new_v4()));
        fs::create_dir(&dir).unwrap();
        let mut options = Options::load(&dir);
        assert!(!options.should_hide(false));
        options.set_close_to_tray(true);
        assert_eq!(options.startup, Ok(false));
        assert!(!dir.join("lecture.json").exists());
        let mut restored = Options::load(&dir);
        assert!(restored.should_hide(false));
        assert!(!restored.should_hide(true));
        restored.quit(&Context::default());
        assert!(!restored.should_hide(false));
        restored.set_close_to_tray(false);
        assert!(!Options::load(&dir).should_hide(false));
        fs::remove_file(restored.path).unwrap();
        fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn no_lost_window_when_shell_or_storage_fails() {
        let mut options =
            Options::load(&std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
        options.set_close_to_tray(true);
        assert!(options.error.is_some());
        assert!(!options.should_hide(false));
        options.close_to_tray = true;
        let mut error = String::new();
        options.tray_failed(&mut error);
        assert!(!options.should_hide(false));
        assert_eq!(error, TRAY_ERROR);
    }
}
