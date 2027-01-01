//! Client TV shares the native player and transport with Plex, but has no server,
//! playback queue, resume position or timeline reporter.
use super::{Service, Update};
use crate::{
    player::{Playback, PlaybackOptions},
    tv_channels::Channel,
    tv_stream,
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

struct TvControls {
    stop: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    previous: Arc<AtomicBool>,
}

fn channel_index(channels: &[Channel], id: &str) -> Option<usize> {
    let mut matches = channels.iter().enumerate().filter(|(_, c)| c.id == id);
    let (index, _) = matches.next()?;
    (!id.is_empty() && matches.next().is_none()).then_some(index)
}

impl Service {
    pub fn tv(
        &self,
        channels: Arc<[Channel]>,
        id: &str,
        options: PlaybackOptions,
    ) -> Result<(), String> {
        let start = channel_index(&channels, id).ok_or("Chaîne inconnue.")?;
        if self.playing.swap(true, Ordering::AcqRel) {
            return Err("Une lecture est déjà en cours.".into());
        }
        let controls = TvControls {
            stop: self.stop.clone(),
            cancelled: self.cancelled.clone(),
            previous: self.previous_request.clone(),
        };
        controls.stop.store(false, Ordering::Release);
        controls.cancelled.store(false, Ordering::Release);
        controls.previous.store(false, Ordering::Release);
        let can_change = channels.len() > 1;
        self.can_previous.store(can_change, Ordering::Release);
        let can_previous = self.can_previous.clone();
        let playing = self.playing.clone();
        let sender = self.events.clone();
        let wake = self.ctx.clone();
        thread::Builder::new()
            .name("TV en direct".into())
            .spawn(move || {
                let result = {
                    // Retain volume, mute and fullscreen between channels. Each
                    // relay lives only for the duration of a single tune.
                    let mut playback = Playback::new(&controls.stop);
                    // Keep the same channel order for the whole session, even
                    // if the client reloads its catalogue in the meantime.
                    controls.run(&channels, start, options, |channel, live| {
                        if sender
                            .send(Ok(Update::Playing(channel.name.into(), can_change)))
                            .is_err()
                        {
                            return Ok(false);
                        }
                        wake.request_repaint();
                        let relay = tv_stream::open(channel, &controls.stop)?;
                        playback.play(relay.url(), channel.name, 0, live, None, |_, _, _| {})
                    })
                };
                can_previous.store(false, Ordering::Release);
                playing.store(false, Ordering::Release);
                let _ = sender.send(Ok(
                    result.map_or_else(Update::PlaybackFailed, |()| Update::TvEnded)
                ));
                wake.request_repaint();
            })
            .map(|_| ())
            .map_err(|_| {
                self.can_previous.store(false, Ordering::Release);
                self.playing.store(false, Ordering::Release);
                "Impossible de démarrer la TV en direct.".into()
            })
    }
}

impl TvControls {
    fn run(
        &self,
        channels: &[Channel],
        mut index: usize,
        options: PlaybackOptions,
        mut watch: impl FnMut(&Channel, &PlaybackOptions) -> Result<bool, String>,
    ) -> Result<(), String> {
        let mut live = PlaybackOptions {
            live: true,
            previous_request: Some(self.previous.clone()),
            download_available: false,
            download_item: None,
            distant_server: false,
            skip_intro: false,
            ..options
        };
        while !self.cancelled.load(Ordering::Acquire) {
            let channel = channels.get(index).ok_or("Chaîne inconnue.")?;
            let prev = if index == 0 {
                channels.len() - 1
            } else {
                index - 1
            };
            let next = (index + 1) % channels.len();
            live.previous_title = (prev != index).then(|| channels[prev].name.into());
            live.next_title = (next != index).then(|| channels[next].name.into());
            let result = watch(channel, &live);
            // An interrupt while opening a channel wins over any network error
            // from that channel. EOF alone must never tune a different station.
            let interrupted = self.stop.swap(false, Ordering::AcqRel);
            if self.cancelled.load(Ordering::Acquire) {
                break;
            }
            if interrupted && channels.len() > 1 {
                index = if self.previous.swap(false, Ordering::AcqRel) {
                    prev
                } else {
                    next
                };
                continue;
            }
            return match result {
                Ok(false) => Ok(()),
                Ok(true) => Err(format!("Le direct de {} s’est terminé.", channel.name)),
                Err(error) => Err(format!("{} — {error}", channel.name)),
            };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tv_channels::CHANNELS;

    fn controls() -> TvControls {
        TvControls {
            stop: Arc::default(),
            cancelled: Arc::default(),
            previous: Arc::default(),
        }
    }

    #[test]
    fn zapping_uses_the_clients_loaded_lineup_and_wraps_back_to_local_tv() {
        let local = Channel {
            id: "tnt-01",
            name: "TF1",
            group: "TNT",
            url: String::new().into(),
        };
        let channels: Arc<[Channel]> = [local, CHANNELS[1].clone(), CHANNELS[0].clone()].into();
        let start = channel_index(&channels, channels[2].id).unwrap();
        let controls = controls();
        let mut sequence = Vec::new();
        controls
            .run(
                &channels,
                start,
                PlaybackOptions::default(),
                |station, live| {
                    sequence.push(station.id);
                    match sequence.len() {
                        1 => assert_eq!(live.next_title.as_deref(), Some("TF1")),
                        2 => {
                            assert_eq!(live.previous_title.as_deref(), Some(channels[2].name));
                            assert_eq!(live.next_title.as_deref(), Some(channels[1].name));
                        }
                        3 => return Ok(false),
                        _ => panic!("unexpected fourth tune"),
                    }
                    controls.stop.store(true, Ordering::Release);
                    Ok(false)
                },
            )
            .unwrap();
        assert_eq!(sequence, [channels[2].id, "tnt-01", channels[1].id]);
    }

    #[test]
    fn an_unknown_or_ambiguous_channel_cannot_start_a_session() {
        let repeated = [CHANNELS[0].clone(), CHANNELS[0].clone()];
        assert_eq!(channel_index(&[], "tnt-01"), None);
        assert_eq!(channel_index(CHANNELS, ""), None);
        assert_eq!(channel_index(CHANNELS, "not-in-the-lineup"), None);
        assert_eq!(channel_index(&repeated, repeated[0].id), None);
    }

    #[test]
    fn channel_changes_wrap_both_ways_even_during_an_open_failure() {
        let controls = controls();
        let channels = &CHANNELS[..3];
        let mut sequence = Vec::new();
        let settings = PlaybackOptions {
            distant_server: true,
            download_available: true,
            download_item: Some(serde_json::json!({"id":"unused"})),
            ..Default::default()
        };
        controls
            .run(channels, 0, settings, |station, live| {
                assert!(live.live && !live.distant_server && !live.download_available);
                assert!(live.download_item.is_none());
                sequence.push(station.id);
                match sequence.len() {
                    1 => {
                        assert_eq!(live.previous_title.as_deref(), Some(channels[2].name));
                        live.previous_request
                            .as_ref()
                            .unwrap()
                            .store(true, Ordering::Release);
                        controls.stop.store(true, Ordering::Release);
                        Err("Interruption pendant l’ouverture.".into())
                    }
                    2 => {
                        assert_eq!(live.next_title.as_deref(), Some(channels[0].name));
                        controls.stop.store(true, Ordering::Release);
                        Ok(false)
                    }
                    3 => Ok(false),
                    _ => panic!("unexpected fourth tune"),
                }
            })
            .unwrap();
        assert_eq!(sequence, [channels[0].id, channels[2].id, channels[0].id]);
    }

    #[test]
    fn stop_during_tune_wins_over_pending_skip_and_connection_error() {
        let controls = controls();
        let mut called = 0;
        controls
            .run(CHANNELS, 0, PlaybackOptions::default(), |_, _| {
                called += 1;
                controls.cancelled.store(true, Ordering::Release);
                controls.stop.store(true, Ordering::Release);
                Err("Erreur réseau.".into())
            })
            .unwrap();
        assert_eq!(called, 1);
    }

    #[test]
    fn a_broken_channel_never_falls_through_to_another_or_mentions_plex() {
        for outcome in [Ok(true), Err("Direct indisponible.".into())] {
            let mut called = 0;
            let message = controls()
                .run(CHANNELS, 0, PlaybackOptions::default(), |_, _| {
                    called += 1;
                    outcome.clone()
                })
                .unwrap_err();
            assert_eq!(called, 1);
            assert!(message.contains(CHANNELS[0].name));
            assert!(!message.contains("Plex"));
        }
    }

    #[test]
    fn a_single_channel_has_no_zapping_controls() {
        controls()
            .run(&CHANNELS[..1], 0, PlaybackOptions::default(), |_, live| {
                assert!(live.previous_title.is_none());
                assert!(live.next_title.is_none());
                Ok(false)
            })
            .unwrap();
    }
}
