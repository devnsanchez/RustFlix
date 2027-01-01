//! Native input and rendering check against a known, silent local video.
use super::*;
use crate::player::Signal;
use std::time::Duration;

fn transport(options: &PlaybackOptions) -> Transport<'_> {
    use crate::player::media_info::{Chapter, Track};
    let track = || Track {
        id: 1,
        label: "Français".into(),
        detail: "".into(),
    };
    let info = MediaInfo {
        audio: vec![track()],
        subs: vec![track()],
        chapters: vec![Chapter {
            start: 0,
            title: "L’ouverture".into(),
        }],
        quality: "1080p".into(),
        codec: "H.264".into(),
        audio_only: false,
        artwork: false,
    };
    let mut ui = Transport::for_media("La vallée des lumières", options, info, Vec::new());
    ui.duration = 12_000;
    ui.seekable = true;
    ui.speed = 1.25;
    ui
}

#[test]
fn embedded_back_and_stop_remain_distinct_with_and_without_live_tv() {
    let host = crate::player::Surface::headless(&eframe::egui::Context::default());
    for live in [false, true] {
        let options = PlaybackOptions {
            surface: Some(host.clone()),
            live,
            ..Default::default()
        };
        let mut ui = transport(&options);
        for (width, height) in [(640., 360.), (820., 566.), (1920., 1080.)] {
            let mut canvas = Canvas::new(width, height, 1.);
            ui.draw(&mut canvas, 0);
            let left = ui.hits.iter().find(|h| h.action == Action::Reduce).unwrap();
            let right = ui.hits.iter().find(|h| h.action == Action::Stop).unwrap();
            assert!(left.rect.right() < right.rect.left());
            assert!(right.rect.right() <= canvas.w);
        }
    }
}

#[test]
#[ignore = "Requires bundled libmpv and FFmpeg. Both outputs are null."]
fn mini_player_continues_the_same_video_with_null_outputs() {
    use crate::player::{MiniCommand, Surface};
    let file = format!("target/mini-{}.mkv", uuid::Uuid::new_v4());
    let output = std::process::Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=25",
            "-f",
            "lavfi",
            "-i",
            "anullsrc=r=16000:cl=mono",
            "-t",
            "20",
            "-c:v",
            "mpeg4",
            "-c:a",
            "pcm_s16le",
            &file,
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let p = Player::new().unwrap();
    let mut options = PlaybackOptions {
        native_audio: true,
        ..Default::default()
    };
    p.option(c"vo", c"null").unwrap();
    p.option(c"ao", c"null").unwrap();
    p.start(
        &CString::new(file.as_str()).unwrap(),
        "Rivages",
        0,
        &options,
    )
    .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    while !matches!(p.signal(0.05), Signal::Ready) {
        assert!(Instant::now() < deadline);
    }
    let ctx = eframe::egui::Context::default();
    let host = Surface::headless(&ctx);
    options.surface = Some(host.clone());
    host.begin(false);
    let _part = host.listen();
    let mut ui = Transport::start(&p, "Rivages", &options, None);
    pump(&p, &mut ui, 300);
    let before = p.milliseconds(c"time-pos").unwrap();
    ui.pending_click = Some((Instant::now(), Pos2::ZERO));
    assert!(matches!(
        ui.activate(&p, None, Action::Reduce),
        Outcome::Reduce
    ));
    host.reduce();
    pump(&p, &mut ui, 1300);
    let after = p.milliseconds(c"time-pos").unwrap();
    assert!(after > before + 700 && host.mini_state().unwrap().position >= 1000);
    assert!(ui.hits.is_empty() && ui.pending_click.is_none());
    let command = |ui: &mut Transport<'_>, command| {
        host.command(command);
        let Some(Signal::Input(key)) = host.dispatch(&p, ui) else {
            panic!("commande absente")
        };
        assert!(matches!(ui.input(&p, None, key), Outcome::Continue));
        pump(&p, ui, 250);
    };
    command(&mut ui, MiniCommand::Pause);
    command(&mut ui, MiniCommand::Sound);
    command(&mut ui, MiniCommand::Seek(6000));
    let state = host.mini_state().unwrap();
    assert!(state.paused && state.silent && state.seekable);
    assert!(p.milliseconds(c"time-pos").unwrap().abs_diff(6000) < 200);
    command(&mut ui, MiniCommand::Pause);
    host.expand();
    pump(&p, &mut ui, 480);
    assert!(p.milliseconds(c"time-pos").unwrap() > 6300);
    assert!(p.flag(c"mute") && !p.flag(c"pause"));
    assert!(matches!(ui.input(&p, None, Input::Escape), Outcome::Reduce));
    assert!(matches!(ui.input(&p, None, Input::Stop), Outcome::Stop));
    drop(p);
    std::fs::remove_file(file).unwrap();
}

#[test]
fn queue_controls_remain_separate_at_all_sizes() {
    let options = PlaybackOptions {
        previous_title: Some("La veille".into()),
        next_title: Some("La traversée".into()),
        download_available: true,
        ..Default::default()
    };
    let mut ui = transport(&options);
    for (w, h) in [
        (400., 200.),
        (630., 325.),
        (720., 405.),
        (820., 566.),
        (999., 720.),
        (1000., 720.),
        (1280., 720.),
        (3840., 2160.),
    ] {
        let mut canvas = Canvas::new(w, h, 1.);
        ui.draw(&mut canvas, 0);
        for action in [
            Action::Previous,
            Action::Next,
            Action::Stop,
            Action::Menu(Menu::Options),
        ] {
            let hit = ui.hits.iter().find(|h| h.action == action).unwrap();
            let bounds = Rect::from_min_size(Pos2::ZERO, vec2(canvas.w, canvas.h));
            assert!(
                bounds.contains_rect(hit.rect),
                "{action:?} clipped at {w} × {h}"
            );
            for other in ui.hits.iter().filter(|h| h.action != action) {
                assert!(
                    !other.rect.intersects(hit.rect),
                    "{action:?} overlaps {:?} at {w} × {h}",
                    other.action
                );
            }
        }
        assert!(!ui.hits.iter().any(|h| h.action == Action::Download));
        ui.toggle_menu(Menu::Options);
        let mut actions = Vec::new();
        loop {
            let mut canvas = Canvas::new(w, h, 1.);
            ui.draw(&mut canvas, 0);
            for hit in &ui.hits {
                if matches!(hit.action, Action::Download | Action::Menu(_)) {
                    actions.push(hit.action);
                }
            }
            if ui.scroll + ui.rows >= ui.count(Menu::Options) {
                break;
            }
            assert!(ui.hits.iter().any(|h| h.action == Action::Page(1)));
            ui.scroll += ui.rows;
        }
        assert!(ui.options_menu().all(|action| actions.contains(&action)));
        ui.toggle_menu(Menu::Options);
    }
}

#[test]
fn embedded_controls_match_physical_pixels_after_resize() {
    let options = PlaybackOptions {
        previous_title: Some("A".into()),
        next_title: Some("B".into()),
        download_available: true,
        ..Default::default()
    };
    let mut ui = transport(&options);
    for (width, height) in [(820., 566.), (1920., 1080.), (3840., 2160.), (960., 540.)] {
        let mut canvas = Canvas::new(width, height, 1.);
        ui.scale = canvas.scale;
        ui.draw(&mut canvas, 0);
        for hit in ui.hits.clone() {
            ui.point_at(hit.rect.center() * canvas.scale);
            assert_eq!(ui.target(), hit.action, "{width} × {height}");
        }
        ui.point_at(pos2(width / 2., height / 2. + 35.));
        assert_eq!(ui.target(), Action::Picture);
    }
}

#[test]
fn fullscreen_gesture_requires_two_nearby_picture_positions_in_time() {
    let options = PlaybackOptions::default();
    let mut ui = transport(&options);
    ui.point_at(pos2(600., 300.));
    assert!(!ui.picture_double_click());
    ui.pending_click = Some((Instant::now(), pos2(602., 302.)));
    assert!(ui.picture_double_click());
    ui.point_at(pos2(900., 500.));
    assert!(!ui.picture_double_click());
    ui.pending_click = Some((Instant::now() - Duration::from_secs(1), ui.pointer));
    assert!(!ui.picture_double_click());
}

#[test]
fn unavailable_neighbours_cannot_be_triggered_by_clicks() {
    let options = PlaybackOptions::default();
    let mut ui = transport(&options);
    let mut canvas = Canvas::new(1150., 610., 1.);
    ui.draw(&mut canvas, 0);
    assert!(
        !ui.hits
            .iter()
            .any(|h| matches!(h.action, Action::Download | Action::Next | Action::Previous))
    );
    assert!(ui.hits.iter().any(|h| h.action == Action::Stop));
    ui.toggle_menu(Menu::Options);
    ui.draw(&mut canvas, 0);
    assert!(
        !ui.hits
            .iter()
            .any(|h| matches!(h.action, Action::Download | Action::Next | Action::Previous))
    );
}

#[test]
fn slider_clamps_outside_the_window() {
    let hit = Hit {
        rect: Rect::from_min_size(pos2(32., 220.), vec2(512., 28.)),
        action: Action::Scrub,
    };
    assert_eq!(hit.fraction(-100.), 0.);
    assert_eq!(hit.fraction(288.), 0.5);
    assert_eq!(hit.fraction(650.), 1.);
}

fn pump(p: &Player, ui: &mut Transport<'_>, ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        if let Signal::Input(i) = p.signal(0.018) {
            assert!(matches!(ui.input(p, None, i), Outcome::Continue), "{i:?}");
        }
        let at = p.milliseconds(c"time-pos").unwrap_or(ui.position);
        ui.update(
            p,
            None,
            at,
            p.milliseconds(c"duration").unwrap(),
            p.flag(c"pause"),
        );
    }
}

fn mouse(p: &Player, ui: &mut Transport<'_>, action: Action, fraction: f32, click: bool) {
    let r = ui
        .hits
        .iter()
        .find(|h| h.action == action)
        .unwrap_or_else(|| panic!("missing {action:?}"))
        .rect;
    let x = CString::new(format!(
        "{:.0}",
        (r.left() + fraction * r.width()) * ui.scale
    ))
    .unwrap();
    let y = CString::new(format!("{:.0}", r.center().y * ui.scale)).unwrap();
    assert!(p.run(&[c"mouse", &x, &y]));
    pump(p, ui, 75);
    assert_eq!(
        ui.target(),
        action,
        "pointer {:?}, expected {r:?}",
        ui.pointer
    );
    if click {
        assert!(p.run(&[c"mouse", &x, &y, c"0"]));
        pump(p, ui, 175);
    }
}

fn snapshot(p: &Player, name: &str) {
    let file = CString::new(format!("target/qa/lecteur/{name}.png")).unwrap();
    assert!(p.run(&[c"screenshot-to-file", &file, c"window"]));
}

#[test]
#[ignore = "Run qa/Video-Temoin.ps1 first. Checks manual Next on a silent video."]
fn native_next_preserves_fullscreen_and_resets_resume() {
    use crate::player::play_inner;
    use std::sync::atomic::{AtomicBool, Ordering};
    let player = Player::new().unwrap();
    player.option(c"ao", c"null").unwrap();
    let options = PlaybackOptions::default();
    let url = c"target/qa/lecteur/horizon.mkv";
    let skip = AtomicBool::new(false);
    player.start(url, "Premier", 65_000, &options).unwrap();
    let mut began = false;
    let ended = play_inner(
        &player,
        "Premier",
        65_000,
        &options,
        None,
        &skip,
        |state, pos, _| {
            if state == "playing" {
                assert!(pos >= 60_000);
                began = true;
                player.set_number(c"volume", 42.);
                assert!(player.run(&[c"set", c"fullscreen", c"yes"]));
                assert!(player.run(&[c"set", c"pause", c"yes"]));
                skip.store(true, Ordering::Release);
            }
        },
    )
    .unwrap();
    assert!(began && !ended);
    skip.store(false, Ordering::Release);
    player.next(url, "Deuxième", 0, &options).unwrap();
    let mut resumed = false;
    let ended = play_inner(
        &player,
        "Deuxième",
        0,
        &options,
        None,
        &skip,
        |state, pos, _| {
            if state == "playing" {
                assert!(pos < 3_000, "inherited seek position {pos}");
                assert!(player.flag(c"fullscreen"));
                assert_eq!(player.number(c"volume"), Some(42.));
                resumed = true;
                assert!(player.run(&[c"quit"]));
            }
        },
    )
    .unwrap();
    assert!(resumed && !ended && !skip.load(Ordering::Acquire));
}

#[test]
#[ignore = "Run qa/Video-Temoin.ps1 first. Opens a silent native video window."]
fn native_player_controls() {
    let p = Player::new().unwrap();
    p.option(c"ao", c"null").unwrap();
    p.option(c"pause", c"yes").unwrap();
    p.option(c"geometry", c"1280x720").unwrap();
    let options = PlaybackOptions {
        previous_title: Some("La veille".into()),
        next_title: Some("La vallée des lumières".into()),
        download_available: true,
        ..Default::default()
    };
    let title = "La dernière séance";
    p.start(c"target/qa/lecteur/horizon.mkv", title, 2_262_000, &options)
        .unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(8));
        match p.signal(0.1) {
            Signal::Ready => break,
            Signal::End(_) => panic!("missing test video"),
            _ => {}
        }
    }
    let mut ui = Transport::start(&p, title, &options, None);
    pump(&p, &mut ui, 400);
    snapshot(&p, "lecture");
    eprintln!(
        "dimensions {:?}, time {}, seekable {}, aid {}, sub {}",
        ui.size, ui.duration, ui.seekable, ui.aid, ui.sub
    );
    assert!(ui.seekable);
    assert_eq!(ui.info.chapters.len(), 5);
    mouse(&p, &mut ui, Action::Scrub, 0.64, false);
    snapshot(&p, "survol");
    mouse(&p, &mut ui, Action::Scrub, 0.25, true);
    pump(&p, &mut ui, 340);
    assert!(
        ui.position.abs_diff(1_350_000) < 6000,
        "seek {}",
        ui.position
    );
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Chapters), 0.5, true);
    assert_eq!(ui.menu, Some(Menu::Chapters));
    snapshot(&p, "chapitres");
    mouse(&p, &mut ui, Action::Pick(2), 0.5, true);
    pump(&p, &mut ui, 360);
    assert!(ui.position.abs_diff(1_854_000) < 1500);
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Audio), 0.5, true);
    snapshot(&p, "audio");
    mouse(
        &p,
        &mut ui,
        Action::Adjust(Setting::AudioDelay, 1),
        0.5,
        true,
    );
    assert!((p.number(c"audio-delay").unwrap() - 0.05).abs() < 0.001);
    mouse(
        &p,
        &mut ui,
        Action::Adjust(Setting::AudioDelay, 0),
        0.5,
        true,
    );
    mouse(&p, &mut ui, Action::Pick(1), 0.5, true);
    pump(&p, &mut ui, 280);
    assert_eq!(ui.aid, 2);
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Captions), 0.5, true);
    mouse(&p, &mut ui, Action::Adjust(Setting::SubSize, 1), 0.5, true);
    mouse(
        &p,
        &mut ui,
        Action::Adjust(Setting::SubDelay, -1),
        0.5,
        true,
    );
    assert!((p.number(c"sub-delay").unwrap() + 0.1).abs() < 0.001);
    assert!((p.number(c"sub-scale").unwrap() - 1.1).abs() < 0.001);
    snapshot(&p, "sous-titres");
    mouse(&p, &mut ui, Action::Pick(0), 0.5, true);
    assert_eq!(p.sid(), 0);
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Captions), 0.5, true);
    mouse(&p, &mut ui, Action::Pick(1), 0.5, true);
    assert_eq!(p.sid(), 1);
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Speed), 0.5, true);
    snapshot(&p, "vitesse");
    mouse(&p, &mut ui, Action::Pick(3), 0.5, true);
    pump(&p, &mut ui, 250);
    assert_eq!(ui.speed, 1.25);
    mouse(&p, &mut ui, Action::Volume, 0.56, true);
    pump(&p, &mut ui, 240);
    assert!((ui.volume - 56.).abs() < 2.);
    mouse(&p, &mut ui, Action::Play, 0.5, true);
    assert!(!p.flag(c"pause"));
    // A stationary cursor on Play must not pin the controls to the picture.
    pump(&p, &mut ui, 3300);
    assert_eq!(ui.opacity, 0.);
    snapshot(&p, "cinema");
    assert!(p.run(&[c"keypress", c"SPACE"]));
    pump(&p, &mut ui, 260);
    assert!(ui.paused);
    assert!(p.run(&[c"set", c"geometry", c"720x405"]));
    pump(&p, &mut ui, 520);
    snapshot(&p, "compact");
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Menu(Menu::Captions), 0.5, true);
    snapshot(&p, "compact-menu");
    assert!(p.run(&[c"keypress", c"ESC"]));
    pump(&p, &mut ui, 140);
    assert_eq!(ui.menu, None);
    mouse(&p, &mut ui, Action::Scrub, 0.3, false);
    assert!(p.run(&[c"keydown", c"MBTN_LEFT"]));
    pump(&p, &mut ui, 120);
    assert_eq!(ui.pressed.map(|h| h.action), Some(Action::Scrub));
    mouse(&p, &mut ui, Action::Scrub, 0.63, false);
    assert!(p.run(&[c"keyup", c"MBTN_LEFT"]));
    pump(&p, &mut ui, 480);
    assert!(
        ui.position.abs_diff(3_402_000) < 7500,
        "drag ended at {}",
        ui.position
    );
    assert!(p.run(&[c"keypress", c"LEFT"]));
    let before = ui.position;
    pump(&p, &mut ui, 420);
    assert!(ui.position.abs_diff(before - 10_000) < 1000);
    mouse(&p, &mut ui, Action::Time, 0.5, true);
    assert!(ui.remaining);
    mouse(&p, &mut ui, Action::Previous, 0.5, false);
    assert!(matches!(
        ui.input(&p, None, Input::Click),
        Outcome::Previous
    ));
    mouse(&p, &mut ui, Action::Menu(Menu::Options), 0.5, true);
    mouse(&p, &mut ui, Action::Download, 0.5, false);
    assert!(matches!(
        ui.input(&p, None, Input::Click),
        Outcome::Download
    ));
    mouse(&p, &mut ui, Action::Stop, 0.5, false);
    assert!(matches!(ui.input(&p, None, Input::Click), Outcome::Stop));
    mouse(&p, &mut ui, Action::Next, 0.5, false);
    assert!(matches!(ui.input(&p, None, Input::Click), Outcome::Next));
}

#[test]
#[ignore = "Run qa/Video-Temoin.ps1 first. Opens a silent native audio window."]
fn native_player_music() {
    let p = Player::new().unwrap();
    p.option(c"ao", c"null").unwrap();
    p.option(c"pause", c"yes").unwrap();
    let options = PlaybackOptions::default();
    let title = "Les premières lueurs";
    p.start(c"target/qa/lecteur/silence.flac", title, 24000, &options)
        .unwrap();
    let start = Instant::now();
    loop {
        assert!(start.elapsed() < Duration::from_secs(8));
        match p.signal(0.1) {
            Signal::Ready => break,
            Signal::End(_) => panic!("missing audio fixture"),
            _ => {}
        }
    }
    let mut ui = Transport::start(&p, title, &options, None);
    pump(&p, &mut ui, 620);
    assert!(ui.info.audio_only && !ui.info.artwork);
    // mpv cannot take a video screenshot when the only track is audio.
    assert!(ui.size.0 > 0. && ui.size.1 > 0., "no output surface");
    assert!(ui.last_overlay.contains(title));
    eprintln!(
        "audio surface: {:?}, window: {:?}",
        ui.size,
        p.number(c"window-id")
    );
    mouse(&p, &mut ui, Action::Play, 0.5, true);
    pump(&p, &mut ui, 3500);
    assert_eq!(ui.opacity, 1.);
    assert!(ui.position > 24000);
    assert!(ui.hits.iter().any(|h| h.action == Action::Play));
    assert!(!ui.hits.iter().any(|h| h.action == Action::Next));
    assert!(matches!(
        ui.input(&p, None, Input::Previous),
        Outcome::Continue
    ));
    assert!(matches!(ui.input(&p, None, Input::Next), Outcome::Continue));
    assert!(matches!(ui.input(&p, None, Input::Stop), Outcome::Stop));
}
