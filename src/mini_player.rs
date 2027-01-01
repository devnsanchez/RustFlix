//! The bottom panel reserves space before the catalogue lays out its scroll areas.
use super::*;
use crate::player::{MiniCommand, MiniState, Surface};

impl Luma {
    pub(super) fn player_reduced(&self) -> bool {
        self.settings.surface.as_ref().is_some_and(Surface::reduced)
    }

    pub(super) fn finish_playback(&mut self, end: Update) {
        let origin = self.playback_page.take();
        self.playing.clear();
        self.can_skip = false;
        if let Some(next) = self.replacement.take() {
            if let Err(message) = self.begin_selection(next) {
                self.error = message;
            } else if matches!(end, Update::End(false)) {
                self.error =
                    "Plex n’a pas confirmé votre progression sur le titre précédent.".into();
            }
            return;
        }
        // A refresh resets the query, the selected result and pending page requests.
        // Only refresh the original page when returning from the large player.
        if matches!(end, Update::End(_))
            && origin == Some(self.serial)
            && !self.player_reduced()
            && !self.loading
            && self.search.is_empty()
            && self.screen == Screen::Library
            && self.grid_editor.is_none()
            && self.extra.confirm.is_none()
            && self.extra.photo.is_none()
        {
            self.refresh();
        }
        match end {
            Update::PlaybackFailed(error) => self.error = error,
            Update::End(false) => self.error = "Plex n’a pas confirmé votre progression.".into(),
            _ => {}
        }
    }

    pub(super) fn mini_player(&mut self, ctx: &Context, host: &Surface) {
        let height = if ctx.screen_rect().height() < 660. {
            78.
        } else {
            98.
        };
        TopBottomPanel::bottom("mini-player")
            .exact_height(height)
            .resizable(false)
            .show_separator_line(false)
            .frame(Frame::NONE.fill(PANEL))
            .show(ctx, |ui| {
                let bar = ui.max_rect();
                ui.painter()
                    .hline(bar.x_range(), bar.top(), Stroke::new(1_f32, LINE));
                let state = host.mini_state().filter(|_| self.replacement.is_none());
                let compact = bar.width() < 700.;
                let padding = if compact { 10. } else { 20. };
                let y = bar.center().y;
                let h = (bar.height() - 18.).min(bar.width() * 0.13);
                let video = area(bar.left() + padding, y - h / 2., h * 16. / 9., h);
                ui.painter().rect_filled(video, 0, Color32::BLACK);
                host.layout(state.map(|_| video), ctx.pixels_per_point());
                let close = area(bar.right() - padding - 38., y - 20., 38., 40.);
                if tool(ui, close, "Arrêter la lecture", "\u{E711}") {
                    self.stop_playback();
                }
                let width = if compact { 40. } else { 120. };
                let expand = area(close.left() - width - 8., y - 20., width, 40.);
                let enlarge = if compact {
                    tool(ui, expand, "Agrandir le lecteur", "\u{E740}")
                } else {
                    button(ui, expand, "enlarge", "Agrandir", "\u{E740}", false)
                };
                if enlarge
                    || hit(ui, video, "enlarge-video")
                        .on_hover_text("Agrandir le lecteur")
                        .clicked()
                {
                    host.expand();
                }
                let mut right = expand.left() - 12.;
                if let Some(state) = state {
                    let mut slot = |size| {
                        right -= size + 6.;
                        area(right, y - size / 2., size, size)
                    };
                    let (sound, glyph) = if state.silent {
                        ("Rétablir le son", "\u{E74F}")
                    } else {
                        ("Couper le son", "\u{E995}")
                    };
                    if tool(ui, slot(38.), sound, glyph) {
                        host.command(MiniCommand::Sound);
                    }
                    let neighbors = bar.width() >= 560.;
                    if neighbors && self.can_skip && tool(ui, slot(38.), "Suivant", "\u{E893}") {
                        self.api.interrupt(true);
                    }
                    let (hint, glyph) = if state.paused {
                        ("Reprendre", PLAY)
                    } else {
                        ("Mettre en pause", "\u{E769}")
                    };
                    let play = slot(42.);
                    let response = hit(ui, play, "mini-play").on_hover_text(hint);
                    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, hint));
                    let active = response.hovered() || response.has_focus();
                    ui.painter().circle_filled(
                        play.center(),
                        20.,
                        if active { FOCUS } else { ACCENT },
                    );
                    icon(ui, play.center(), glyph, 18., ON_ACCENT);
                    if response.clicked() {
                        host.command(MiniCommand::Pause);
                    }
                    if neighbors
                        && self.api.has_previous()
                        && tool(ui, slot(38.), "Précédent", "\u{E892}")
                    {
                        self.api.previous();
                    }
                } else {
                    icon(ui, video.center(), VIDEO, 22., DIM);
                }
                let left = video.right() + 16.;
                let width = right - left - 18.;
                if width > 0. {
                    let info = area(left, y - 30., width, 60.);
                    if hit(ui, info.with_max_y(y + 14.), "enlarge-title")
                        .on_hover_text(&self.playing)
                        .clicked()
                    {
                        host.expand();
                    }
                    mini_info(ui, info, &self.playing, state, host);
                }
            });
    }
}

fn mini_info(ui: &mut Ui, info: Rect, title: &str, state: Option<MiniState>, host: &Surface) {
    let (x, y, width) = (info.left(), info.center().y, info.width());
    let timeline = state.filter(|s| !s.live && s.duration > 0);
    let offset = if timeline.is_some() { -5. } else { 0. };
    clipped(
        ui,
        area(x, y - 23. + offset, width, 23.),
        title,
        16.,
        true,
        FG,
        1,
    );
    let status = match state {
        None => "Ouverture du lecteur…".into(),
        Some(s) if s.buffering => "Mise en mémoire tampon…".into(),
        Some(s) if s.live && s.paused => "Direct en pause".into(),
        Some(s) if s.live => "En direct".into(),
        Some(s) if s.duration > 0 => format!("{}  /  {}", clock(s.position), clock(s.duration)),
        Some(s) if s.paused => "En pause".into(),
        Some(_) => "Lecture en cours".into(),
    };
    let color = if state.is_some_and(|s| s.live) {
        ACCENT
    } else {
        DIM
    };
    clipped(
        ui,
        area(x, y + 1. + offset, width, 20.),
        &status,
        13.,
        false,
        color,
        1,
    );
    if let Some(s) = timeline {
        let track = area(x, y + 22., width, PROGRESS_HEIGHT);
        progress_track(ui, track, s.position as f32 / s.duration as f32, LINE);
        if s.seekable {
            let response = hit(ui, track.expand2(vec2(0., 6.)), "mini-seek");
            if let Some(at) = response
                .hover_pos()
                .or_else(|| response.interact_pointer_pos())
            {
                let fraction = ((at.x - x) / width).clamp(0., 1.);
                let target = (f64::from(fraction) * s.duration as f64) as u64;
                if response.clicked() {
                    host.command(MiniCommand::Seek(target));
                }
                response.on_hover_text(clock(target));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn with_player(test: impl FnOnce(&Context, &mut Luma, &Surface)) {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        app.starting = false;
        app.screen = Screen::Library;
        app.playing = "Rivages · Épisode 1".into();
        app.playback_page = Some(app.serial);
        let host = Surface::headless(&ctx);
        host.begin(false);
        host.reduce();
        app.settings.surface = Some(host.clone());
        test(&ctx, &mut app, &host);
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn latest_selection_wins_even_if_the_previous_worker_already_released_its_lock() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
            thread,
        };

        with_player(|ctx, app, host| {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            app.server = Some(Server::local(
                &format!("http://127.0.0.1:{}", address.port()),
                "demo",
            ));
            app.serial += 1;
            app.view = View::new("section", "Films");
            let b = json!({"kind":"movie","title":"B","id":"2"});
            let c = json!({"kind":"movie","title":"C","id":"3"});
            app.data = Arc::new(json!({"items":[b,c]}));
            app.launch(&b, false);
            app.pilot_request("player.play", &json!({"id":"3"}), ctx)
                .unwrap();
            app.api
                .send_test_update(Ok(Update::Playing("Ancienne file".into(), true)));
            app.messages(ctx);
            assert_eq!(app.playing, "C");
            assert!(app.replacement.is_some() && host.reduced() && !app.can_skip);
            assert!(!app.api.playing.load(Ordering::Acquire));
            assert!(app.pilot_request("player.next", &json!({}), ctx).is_err());
            assert!(
                app.pilot_request("player.previous", &json!({}), ctx)
                    .is_err()
            );

            app.api.send_test_update(Ok(Update::End(true)));
            app.messages(ctx);
            assert!(app.replacement.is_none() && !host.reduced());
            assert_eq!(app.playback_page, Some(app.serial));
            assert!(!app.loading && app.error.is_empty());
            // Hold the metadata response until Stop. No stream reaches a decoder.
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(8);
            let mut socket = loop {
                if let Ok((socket, _)) = listener.accept() {
                    break socket;
                }
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut lines = BufReader::new(&socket).lines().map(Result::unwrap);
            assert!(
                lines
                    .next()
                    .unwrap()
                    .starts_with("GET /library/metadata/3 ")
            );
            for line in lines {
                if line.is_empty() {
                    break;
                }
            }
            host.reduce();
            app.stop_playback();
            socket
                .write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            while !app.playing.is_empty() {
                assert!(Instant::now() < deadline);
                thread::sleep(Duration::from_millis(10));
                app.messages(ctx);
            }
            assert!(app.error.is_empty() && !app.api.playing.load(Ordering::Acquire));
        });
    }

    #[test]
    fn invalid_or_unavailable_choices_do_not_interrupt_a_video() {
        with_player(|ctx, app, host| {
            let item = json!({"kind":"movie","title":"B","id":"2"});
            app.data = Arc::new(item.clone());
            let play = json!({"id":"2"});
            assert!(app.pilot_request("player.play", &play, ctx).is_err());
            app.view = View::new("file", "B");
            app.extra.root = Some(app.prefs.with_file_name("offline"));
            app.extra.editing = true;
            app.launch(&item, false);
            assert!(app.replacement.is_none());
            app.extra.editing = false;
            app.launch(&json!({"kind":"movie","id":""}), false);
            assert!(app.play_tv("inconnue").is_err());
            app.info = json!({"profileRestricted":true});
            assert!(app.play_tv(crate::tv_channels::CHANNELS[0].id).is_err());
            assert!(app.replacement.is_none() && host.reduced());
            assert_eq!(app.playing, "Rivages · Épisode 1");
        });
    }

    #[test]
    fn stop_cancels_pending_video_tv_and_tuner_even_after_navigation() {
        with_player(|ctx, app, host| {
            app.view = View::new("file", "B");
            app.extra.root = Some(app.prefs.with_file_name("offline"));
            app.launch(&json!({"kind":"movie","title":"B","id":"2"}), false);
            assert!(app.replacement.is_some());
            assert_eq!(app.playing, "B");
            let channel = &crate::tv_channels::CHANNELS[0];
            app.play_tv(channel.id).unwrap();
            assert_eq!(app.playing, channel.name);
            app.server = Some(Server::local("http://127.0.0.1:0", "demo"));
            app.view = View::new("channels", "TV").with_id("tv.plex.providers.epg.xmltv:12");
            app.play_tuner("46.3", "Direct".into()).unwrap();
            assert_eq!(app.playing, "Direct");
            app.pilot_request("player.stop", &json!({}), ctx).unwrap();
            app.api.send_test_update(Ok(Update::TvEnded));
            app.messages(ctx);
            assert!(app.playing.is_empty() && app.replacement.is_none());
            assert!(!app.api.playing.load(Ordering::Acquire) && host.reduced());
        });
    }

    #[test]
    fn browsing_and_account_errors_leave_the_queue_and_search_intact() {
        with_player(|ctx, app, host| {
            app.open(View::new("section", "Séries"), false);
            app.open(View::new("children", "Les îles"), true);
            app.history_button(ctx, PointerButton::Extra1);
            assert_eq!(app.view.title, "Séries");
            app.history_button(ctx, PointerButton::Extra2);
            assert_eq!(app.view.title, "Les îles");
            app.screen = Screen::Settings;
            app.busy = true;
            app.api
                .send_test_update(Err("Préférence indisponible".into()));
            app.messages(ctx);
            assert!(!app.busy && app.player_reduced());
            assert_eq!(app.playing, "Rivages · Épisode 1");
            app.back();
            app.search = "Le phare".into();
            app.api
                .send_test_update(Ok(Update::Playing("Épisode 2".into(), true)));
            app.messages(ctx);
            assert_eq!(app.playing, "Épisode 2");
            assert!(app.can_skip && app.player_reduced());
            app.leave(Job::Servers);
            assert!(app.screen == Screen::Library);
            assert!(app.play_tv("inconnue").is_err());
            app.api.send_test_update(Ok(Update::End(true)));
            app.messages(ctx);
            host.finish();
            assert_eq!(app.search, "Le phare");
            assert_eq!(app.view.title, "Les îles");
            assert!(!app.can_skip && app.playing.is_empty() && !app.player_reduced());
        });
    }

    #[test]
    fn player_failure_preserves_pending_navigation_and_account_job() {
        with_player(|ctx, app, _| {
            app.busy = true;
            app.loading = true;
            app.api
                .send_test_update(Ok(Update::PlaybackFailed("Flux indisponible".into())));
            app.messages(ctx);
            assert!(app.busy && app.loading && app.playing.is_empty());
            assert_eq!(app.error, "Flux indisponible");
        });
    }

    #[test]
    fn film_and_live_bars_reserve_space_below_the_catalogue() {
        with_player(|ctx, app, host| {
            app.view = View::new("tv", "TV en direct");
            app.load_tv();
            app.can_skip = true;
            for (w, h) in [(640., 540.), (820., 566.), (1280., 810.), (1920., 1080.)] {
                for live in [false, true] {
                    host.preview(MiniState {
                        live,
                        seekable: !live,
                        duration: 2_719_000,
                        position: 941_000,
                        ..Default::default()
                    });
                    let mut bottom = 0.;
                    let out = ctx.run(
                        RawInput {
                            screen_rect: Some(area(0., 0., w, h)),
                            ..Default::default()
                        },
                        |ctx| {
                            app.mini_player(ctx, host);
                            CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                                bottom = ui.max_rect().bottom();
                                app.catalog(ui, ui.max_rect());
                            });
                        },
                    );
                    assert!((h - bottom - if h < 660. { 78. } else { 98. }).abs() < 1.);
                    let labels: Vec<_> = out
                        .shapes
                        .iter()
                        .filter_map(|s| {
                            if let Shape::Text(t) = &s.shape
                                && t.pos.y >= bottom
                            {
                                assert!(t.pos.y + t.galley.size().y <= h);
                                Some(t.galley.text())
                            } else {
                                None
                            }
                        })
                        .collect();
                    assert!(labels.contains(&app.playing.as_str()));
                    assert_eq!(labels.contains(&"En direct"), live);
                    assert_eq!(labels.contains(&"15:41  /  45:19"), !live);
                    assert_eq!(labels.contains(&"Agrandir"), w >= 700.);
                }
            }
        });
    }
}
