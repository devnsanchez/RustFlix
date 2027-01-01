//! A manual selection replaces the whole queue. Next and Previous stay in it.
use super::*;
use crate::{queue::Queue, tv_channels::Channel};

enum Target {
    Queue(Source, Box<Queue>),
    Tv(Arc<[Channel]>, usize),
    Tuner(Server, String, String),
}

pub(super) struct Selection {
    target: Target,
    title: String,
    page: u64,
}

impl Luma {
    pub(super) fn start_queue(&mut self, queue: Queue) {
        if let Err(message) = self.try_start_queue(queue) {
            self.error = message;
        }
    }

    pub(super) fn try_start_queue(&mut self, queue: Queue) -> Result<(), String> {
        if self.extra.protection.is_some() || (self.extra.editing && self.view.mode == "file") {
            return Err("Attendez la fin de la modification de la copie locale.".into());
        }
        let first = queue.first().ok_or("Aucun titre à lire.")?;
        crate::library::checked(&first.id)?;
        let source = if self.view.mode == "file" {
            Source::Files(
                self.extra
                    .root
                    .clone()
                    .ok_or("Copie locale indisponible.")?,
            )
        } else {
            Source::Remote(self.server.clone().ok_or("Serveur déconnecté.")?)
        };
        self.select_playback(first.title.clone(), Target::Queue(source, Box::new(queue)))
    }

    pub(super) fn play_tv(&mut self, id: &str) -> Result<(), String> {
        if self.tv_restricted() {
            return Err(tv_view::RESTRICTED.into());
        }
        let index = crate::app::channel_index(&self.tv_channels, id).ok_or("Chaîne inconnue.")?;
        self.select_playback(
            self.tv_channels[index].name.to_owned(),
            Target::Tv(self.tv_channels.clone(), index),
        )
    }

    pub(super) fn play_tuner(&mut self, number: &str, title: String) -> Result<(), String> {
        let server = self.server.clone().ok_or("Serveur déconnecté.")?;
        if !crate::features::code(number) || !crate::features::provider(&self.view.id) {
            return Err("Chaîne inconnue.".into());
        }
        self.select_playback(
            title,
            Target::Tuner(server, self.view.id.clone(), number.into()),
        )
    }

    fn select_playback(&mut self, title: String, target: Target) -> Result<(), String> {
        if self.closing.is_some() {
            return Err("Fermeture en cours.".into());
        }
        let next = Selection {
            target,
            title,
            page: self.serial,
        };
        self.error.clear();
        if self.playing.is_empty() {
            return self.begin_selection(next);
        }
        // The worker releases its lock before sending its final event. Wait for
        // that event even if the lock is free, so it cannot close the new title.
        self.playing = next.title.clone();
        self.can_skip = false;
        self.replacement = Some(next);
        self.api.interrupt(false);
        Ok(())
    }

    pub(super) fn begin_selection(&mut self, next: Selection) -> Result<(), String> {
        let mut options = self.settings.clone();
        self.can_skip = false;
        match next.target {
            Target::Queue(source, queue) => {
                options.download_available = self.extra.root.is_some()
                    && self.server.as_ref().is_some_and(Server::can_download);
                self.api.play(source, *queue, options);
            }
            Target::Tv(channels, index) => {
                let can_change = channels.len() > 1;
                self.api.tv(channels, index, options)?;
                self.can_skip = can_change;
            }
            Target::Tuner(server, provider, number) => {
                self.api
                    .live(server, provider, number, next.title.clone(), options);
            }
        }
        self.playing = next.title;
        self.playback_page = Some(next.page);
        if let Some(host) = &self.settings.surface {
            host.begin(self.settings.fullscreen);
            host.expand();
        }
        Ok(())
    }

    pub(super) fn stop_playback(&mut self) {
        self.replacement = None;
        self.can_skip = false;
        self.api.interrupt(false);
    }
}
