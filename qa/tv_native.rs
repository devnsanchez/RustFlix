//! Opt-in end-to-end check of the actual TV relay and bundled libmpv.
//! No account, external player, window, input bindings or audio device.
use super::*;
use crate::{
    tv_channels::{CHANNELS, Channel},
    tv_stream,
};

fn headless(options: &PlaybackOptions) -> Player {
    assert!(options.surface.is_none() && !options.fullscreen && options.software_decoding);
    let player = Player::new().unwrap();
    player.configure(options).unwrap();
    // Override the interactive defaults before mpv_initialize. Fail closed if
    // this engine does not support any of the isolation options.
    for (name, value) in [
        (c"vo", c"null"),
        (c"ao", c"null"),
        (c"audio-display", c"no"),
        (c"force-window", c"no"),
        (c"input-vo-keyboard", c"no"),
        (c"input-cursor", c"no"),
        (c"input-default-bindings", c"no"),
        (c"input-media-keys", c"no"),
        (c"input-terminal", c"no"),
        (c"stop-screensaver", c"no"),
    ] {
        player.option(name, value).unwrap();
    }
    player.initialize().unwrap();
    player
}

fn verify_decode(player: &Player) -> Result<String, &'static str> {
    let opening = Instant::now();
    let mut started = false;
    let mut first = None;
    while opening.elapsed() < Duration::from_secs(35) {
        match player.signal(0.1) {
            Signal::Ready => started = true,
            Signal::Shutdown | Signal::End(_) => return Err("end before decode"),
            _ => {}
        }
        if !started {
            continue;
        }
        let (Some(audio), Some(video)) = (player.number(c"audio-pts"), player.number(c"time-pos"))
        else {
            continue;
        };
        let (a0, v0) = *first.get_or_insert((audio, video));
        if audio - a0 < 1.0 || video - v0 < 1.0 {
            continue;
        }
        for driver in [c"current-vo", c"current-ao"] {
            assert_eq!(player.property(driver, |s| Some(s == b"null")), Some(true));
        }
        let width = player.number(c"video-out-params/w").unwrap_or_default();
        let height = player.number(c"video-out-params/h").unwrap_or_default();
        let fps = player.number(c"estimated-vf-fps").unwrap_or_default();
        let hz = player
            .number(c"audio-out-params/samplerate")
            .unwrap_or_default();
        if width > 0. && height > 0. && fps > 0. && hz > 0. {
            return Ok(format!("{width}x{height} {fps:.1} fps {hz} Hz"));
        }
    }
    Err(if !started {
        "no playback restart"
    } else if first.is_none() {
        "audio or video timestamp unavailable"
    } else {
        "audio and video did not progress"
    })
}

fn probe(
    player: &Player,
    options: &PlaybackOptions,
    channel: &Channel,
    first: bool,
) -> Result<String, &'static str> {
    let stop = AtomicBool::new(false);
    let relay = tv_stream::open(channel, &stop).map_err(|_| "relay unavailable")?;
    let url = relay_url(relay.url()).map_err(|_| "invalid local relay")?;
    if first {
        player.load(&url, channel.name, 0)
    } else {
        player.next(&url, channel.name, 0, options)
    }
    .map_err(|_| "player rejected stream")?;
    let decoded = verify_decode(player)?;
    if !player.stop_file() {
        return Err("missing END_FILE");
    }
    Ok(decoded)
}

fn check_lineup(channels: &[Channel]) {
    let options = PlaybackOptions {
        live: true,
        software_decoding: true,
        ..Default::default()
    };
    let mut player = headless(&options);
    let mut first = true;
    let mut failures = Vec::new();
    let mut changes = 0;
    eprintln!(
        "TV CHECK RustFlix {} | {} channels | vo=null ao=null hwdec=no",
        env!("CARGO_PKG_VERSION"),
        channels.len()
    );
    for channel in channels {
        match probe(&player, &options, channel, first) {
            Ok(format) => {
                eprintln!("TV OK {} {format}", channel.id);
                changes += usize::from(!first);
                first = false;
            }
            Err(reason) => {
                eprintln!("TV FAIL {} {reason}", channel.id);
                failures.push(channel.id);
                // A failed stream must not invalidate checks on later channels.
                drop(player);
                player = headless(&options);
                first = true;
            }
        }
    }
    eprintln!(
        "TV TOTAL {} decoded, {changes} channel changes, {} failed",
        channels.len() - failures.len(),
        failures.len()
    );
    assert!(failures.is_empty(), "failed channels {failures:?}");
    assert_eq!(changes, channels.len().saturating_sub(1));
}

#[test]
#[ignore = "Network and bundled libmpv required. Software decode to null outputs only."]
fn two_live_channels_decode_on_one_headless_player() {
    check_lineup(&CHANNELS[..2]);
}

#[test]
#[ignore = "Network and bundled libmpv required. Tests every channel, null outputs only."]
fn entire_lineup_decodes_on_one_headless_player() {
    check_lineup(CHANNELS);
}

#[test]
#[ignore = "Requires RUSTFLIX_TNT_TEST_M3U and bundled libmpv. Null outputs only."]
fn all_25_tnt_channels_decode_on_one_headless_player() {
    let path = std::env::var_os("RUSTFLIX_TNT_TEST_M3U")
        .filter(|value| !value.is_empty())
        .expect("RUSTFLIX_TNT_TEST_M3U is required");
    let channels = crate::tnt::lineup(std::path::Path::new(&path));
    let tnt = channels.get(..25).expect("25 TNT channels are required");
    // Validate before making any request. A partial import must not silently
    // substitute unrelated Internet channels to make the count reach 25.
    for (i, channel) in tnt.iter().enumerate() {
        let number = i + 1;
        assert!(
            channel.group == "TNT" && channel.id == format!("tnt-{number:02}"),
            "missing or misplaced TNT channel {number}"
        );
    }
    check_lineup(tnt);
}
