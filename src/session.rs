//! One reporting thread per online title. Parts use one continuous Plex timeline.
use crate::{
    features, media, offline,
    player::{Playback, PlaybackOptions},
    queue::Entry,
    server::Server,
    stream::Stream,
    transcode,
};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};
use uuid::Uuid;

type Event = (String, u64, u64);
type ResultPlay = Result<bool, String>;

fn report(
    server: Server,
    id: String,
    session: String,
    run: impl FnOnce(&mpsc::Sender<Event>) -> ResultPlay,
) -> Result<(bool, bool), String> {
    let (sender, receiver) = mpsc::channel::<Event>();
    let reporter = thread::spawn(move || {
        let mut ok = true;
        while let Ok(event) = receiver.recv() {
            let (state, pos, duration) = receiver.try_iter().last().unwrap_or(event);
            if duration > 0 {
                ok = server
                    .timeline(&session, &id, &state, pos.min(duration), duration)
                    .is_ok();
            }
        }
        ok
    });
    let outcome = run(&sender);
    drop(sender);
    let synced = reporter.join().unwrap_or(false);
    Ok((outcome?, synced))
}

fn locate(durations: impl Iterator<Item = u64>, offset: u64) -> Result<(usize, u64), String> {
    let mut before = 0u64;
    for (index, duration) in durations.enumerate() {
        if offset == before || (duration > 0 && offset < before.saturating_add(duration)) {
            return Ok((index, before));
        }
        if duration == 0 {
            return Err("Durée d’une partie inconnue. Utilisez « Depuis le début ».".into());
        }
        before = before.saturating_add(duration);
    }
    Ok((0, 0))
}

pub fn play(
    server: Server,
    entry: Entry,
    options: &PlaybackOptions,
    playback: &mut Playback<'_>,
) -> Result<(bool, bool), String> {
    let stop = playback.stop;
    if stop.load(Ordering::Acquire) {
        return Ok((false, true));
    }
    if entry.bitrate > 0 {
        let stream = transcode::open(server.clone(), &entry.id, entry.bitrate, entry.offset)?;
        return report(server, entry.id, stream.session_id().into(), |sender| {
            playback.play(
                stream.url(),
                &entry.title,
                0,
                options,
                None,
                |state, pos, dur| {
                    let duration = if entry.duration > 0 {
                        entry.duration
                    } else if dur > 0 {
                        entry.offset.saturating_add(dur)
                    } else {
                        0
                    };
                    let _ = sender.send((state.into(), entry.offset.saturating_add(pos), duration));
                },
            )
        });
    }
    let plan = media::plan_direct(
        &server,
        &entry.id,
        entry.version,
        options.skip_intro && entry.episode,
    )?;
    if entry.version.is_some_and(|v| v != plan.version) {
        return Err("Version indisponible.".into());
    }
    let total = if plan.duration > 0 {
        plan.duration
    } else {
        entry.duration
    };
    let count = plan.parts.len();
    let single = count == 1;
    let (first, mut before) = if plan.parts.len() == 1 {
        (0, 0)
    } else {
        locate(plan.parts.iter().map(|p| p.duration), entry.offset)?
    };
    report(
        server.clone(),
        entry.id,
        Uuid::new_v4().to_string(),
        |sender| {
            for (index, part) in plan.parts.into_iter().enumerate().skip(first) {
                if stop.load(Ordering::Acquire) {
                    return Ok(false);
                }
                let stream = Stream::open(server.clone(), part.path.clone())?;
                let mut observed = 0;
                let start = if index == first {
                    entry.offset.saturating_sub(before)
                } else {
                    0
                };
                let finished = playback.play(
                    stream.url(),
                    &entry.title,
                    start,
                    options,
                    Some((&server, &part)),
                    |state, pos, duration| {
                        observed = duration;
                        let full = if total > 0 {
                            total
                        } else if before == 0 && single {
                            duration
                        } else {
                            0
                        };
                        let reached_end = state == "stopped"
                            && duration > 0
                            && pos == duration
                            && !stop.load(Ordering::Acquire);
                        // mpv can estimate a part's duration a few packets short.
                        // Keep the boundary on the same timeline as Plex's resume offsets.
                        let (state, time) = if reached_end && index + 1 < count {
                            (
                                "playing",
                                before.saturating_add(if part.duration != 0 {
                                    part.duration
                                } else {
                                    pos
                                }),
                            )
                        } else if reached_end && full != 0 {
                            ("stopped", full)
                        } else {
                            (state, before.saturating_add(pos))
                        };
                        let _ = sender.send((state.into(), time, full));
                    },
                )?;
                if !finished {
                    return Ok(false);
                }
                before = before.saturating_add(if part.duration > 0 {
                    part.duration
                } else {
                    observed
                });
            }
            Ok(true)
        },
    )
}

pub fn file(
    root: &Path,
    entry: &Entry,
    options: &PlaybackOptions,
    playback: &mut Playback<'_>,
) -> Result<bool, String> {
    let relay = offline::LocalStream::open(root, &entry.id)?;
    checkpointed(
        entry.duration,
        |progress| {
            playback.play(
                relay.url(),
                &entry.title,
                entry.offset,
                options,
                None,
                progress,
            )
        },
        |pos| offline::set_offset(root, &entry.id, pos),
    )
}

// Keep disk writes and protected manifest updates off the playback thread.
// At most one checkpoint can wait behind a slow write. The final position
// always wins, even after a backward seek or a decoder error.
fn checkpointed(
    duration: u64,
    run: impl FnOnce(&mut dyn FnMut(&str, u64, u64)) -> ResultPlay,
    mut save: impl FnMut(u64) -> Result<(), String> + Send,
) -> ResultPlay {
    let (outcome, saved, final_pos) = thread::scope(|scope| {
        let (tx, rx) = mpsc::sync_channel(1);
        let writer = scope.spawn(|| {
            let mut saved = None;
            for pos in rx {
                if saved != Some(pos) && save(pos).is_ok() {
                    saved = Some(pos);
                }
            }
            saved
        });
        let mut last = None;
        let mut recovery = None;
        let mut sent = 0u64;
        let outcome = run(&mut |state, pos, _| {
            if duration > 0 && pos >= duration {
                return;
            }
            last = Some(pos);
            if pos > 0 {
                recovery = last;
            }
            if pos > 0
                && pos != sent
                && (state == "paused" || pos.abs_diff(sent) >= 30_000)
                && tx.try_send(pos).is_ok()
            {
                sent = pos;
            }
        });
        drop(tx);
        let saved = writer.join().unwrap_or(None);
        let final_pos = match outcome {
            Ok(true) => Some(0),
            Ok(false) => last,
            // Some decoders report zero while unwinding a broken stream.
            Err(_) => recovery,
        };
        (outcome, saved, final_pos)
    });
    if let Some(pos) = final_pos
        && saved != Some(pos)
    {
        save(pos)?;
    }
    outcome
}
pub fn live(
    s: Server,
    provider: &str,
    channel: &str,
    name: &str,
    options: &PlaybackOptions,
    stop: &AtomicBool,
) -> Result<(), String> {
    let id = features::tune(&s, provider, channel)?;
    if stop.load(Ordering::Acquire) {
        return Ok(());
    }
    let relay = transcode::open_live(s, &id)?;
    let live = PlaybackOptions {
        live: true,
        ..options.clone()
    };
    Playback::new(stop).play(relay.url(), name, 0, &live, None, |_, _, _| {})?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn offline_failure_keeps_progress_without_marking_the_title_finished() {
        let mut saved = vec![];
        let result = checkpointed(
            120_000,
            |report| {
                report("playing", 34_000, 120_000);
                report("playing", 38_000, 120_000);
                report("stopped", 38_500, 120_000);
                Err("Lecture interrompue".into())
            },
            |at| {
                saved.push(at);
                Ok(())
            },
        );
        assert_eq!(result, Err("Lecture interrompue".into()));
        assert_eq!(saved, [34_000, 38_500]);
        let result = checkpointed(120_000, |_| Err("Ouverture".into()), |_| panic!());
        assert_eq!(result, Err("Ouverture".into()));
    }

    #[test]
    fn a_zero_on_decoder_failure_cannot_erase_the_last_known_position() {
        for (result, expected) in [(Err("Interruption".into()), 23_500), (Ok(false), 0)] {
            let mut saved = Vec::new();
            let outcome = checkpointed(
                60_000,
                |report| {
                    report("playing", 23_500, 60_000);
                    report("stopped", 0, 60_000);
                    result.clone()
                },
                |at| {
                    saved.push(at);
                    Ok(())
                },
            );
            assert_eq!(outcome, result);
            assert_eq!(saved, [expected]);
        }
    }

    #[test]
    fn offline_checkpoints_follow_pauses_seeks_and_real_completion() {
        for (finished, expected) in [(true, 0), (false, 4_000)] {
            let mut saved = vec![];
            let result = checkpointed(
                40_000,
                |report| {
                    report("paused", 18_000, 40_000);
                    report("paused", 18_000, 40_000);
                    report("playing", 4_000, 40_000);
                    report("stopped", 40_000, 40_000);
                    Ok(finished)
                },
                |at| {
                    saved.push(at);
                    Ok(())
                },
            );
            assert_eq!(result, Ok(finished));
            assert_eq!(saved, [18_000, expected]);
        }
    }

    #[test]
    fn offline_checkpoint_retries_storage_failure_on_stop() {
        let mut writes = 0;
        let result = checkpointed(
            60_000,
            |report| {
                report("playing", 34_000, 60_000);
                Ok(false)
            },
            |at| {
                assert_eq!(at, 34_000);
                writes += 1;
                if writes == 1 {
                    Err("Support indisponible".into())
                } else {
                    Ok(())
                }
            },
        );
        assert_eq!(result, Ok(false));
        assert_eq!(writes, 2);
    }

    #[test]
    fn multipart_resume() {
        for (ms, expected) in [
            (0, (0, 0)),
            (100, (1, 100)),
            (298, (1, 100)),
            (300, (2, 300)),
            (400, (0, 0)),
        ] {
            assert_eq!(locate([100, 200, 100].into_iter(), ms).unwrap(), expected);
        }
        assert!(locate([0, 200].into_iter(), 150).is_err());
    }
}
