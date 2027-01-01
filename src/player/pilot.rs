//! Explicit transport commands. Callers never supply mpv property or command names.
use super::*;
use serde_json::{Value, json};

type Reply = Result<Value, String>;

fn bounded(args: &Value, min: f64, max: f64) -> Result<CString, String> {
    let n = args["value"]
        .as_f64()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("Valeur attendue entre {min} et {max}."))?;
    CString::new(n.to_string()).map_err(|_| "Valeur invalide.".into())
}

impl Transport<'_> {
    pub(in crate::player) fn remote(
        &mut self,
        p: &Player,
        mut captions: Option<&mut Captions<'_>>,
        action: &str,
        a: &Value,
    ) -> Reply {
        let seekable = !self.options.live && p.flag(c"seekable");
        let run = |cmd: &[&CStr]| {
            p.run(cmd)
                .then(|| json!({"accepted":true}))
                .ok_or_else(|| "Commande refusée par le lecteur.".to_owned())
        };
        let set = |key: &CStr, v: &CStr| run(&[c"set", key, v]);
        let flag = || {
            a["enabled"]
                .as_bool()
                .map(|b| if b { c"yes" } else { c"no" })
                .ok_or("Booléen requis.")
        };
        let index = || {
            a["index"]
                .as_u64()
                .and_then(|n| usize::try_from(n).ok())
                .ok_or("Indice invalide.")
        };
        match action {
            "player.state" => {
                let sub = if let Some(menu) = captions.as_mut() {
                    menu.observe(p);
                    menu.cursor
                } else {
                    let sid = p.sid();
                    self.info
                        .subs
                        .iter()
                        .position(|t| t.id == sid)
                        .map_or(0, |i| i + 1)
                };
                Ok(json!({
                    "title":self.title, "next_title":self.options.next_title, "live":self.options.live,
                    "embedded":self.options.surface.as_ref().is_some_and(|s|p.number(c"wid")==Some(f64::from(s.window()))),
                    "reduced":self.options.surface.as_ref().is_some_and(|s|s.reduced()),
                    "pointer_ready":self.options.surface.as_ref().is_some_and(|s|s.listening() && !s.reduced()) && self.size.0 > 0.,
                    "pointer_events":self.pointer_events, "pointer_actions":self.pointer_actions,
                    "control_count":self.hits.len(),
                    "previous_title":self.options.previous_title,"download_available":self.options.download_available,
                    "paused":p.flag(c"pause"), "buffering":p.flag(c"paused-for-cache"), "seekable":seekable,
                    "buffered_ms":p.milliseconds(c"demuxer-cache-duration"),
                    "position_ms":p.milliseconds(c"time-pos"), "duration_ms":p.milliseconds(c"duration"),
                    "speed":p.number(c"speed"), "volume":p.number(c"volume"), "muted":p.flag(c"mute"),
                    "fullscreen":self.is_fullscreen(p), "audio_id":p.number(c"aid").map(|v|v as i64),
                    "subtitle_index":sub, "subtitle_loading":captions.is_some_and(|c|c.loading.is_some()),
                    "audio_delay":p.number(c"audio-delay"),"sub_delay":p.number(c"sub-delay"),
                    "sub_scale":p.number(c"sub-scale"), "quality": self.info.quality, "codec": self.info.codec
                }))
            }
            "player.tracks" => {
                let audio: Vec<_> = self
                    .info
                    .audio
                    .iter()
                    .map(|t| json!({"id":t.id,"label":t.label,"detail":t.detail}))
                    .collect();
                let subtitles:Vec<_> = self.info.subs.iter().enumerate().map(|(i,t)|
                    json!({"index":i+1,"label":t.label,"detail":t.detail,"external":false})).chain(
                    self.external.iter().enumerate().map(|(i,label)|json!({"index":i+1+self.info.subs.len(),"label":label,"external":true}))).collect();
                let chapters: Vec<_> = self
                    .info
                    .chapters
                    .iter()
                    .enumerate()
                    .map(|(index, c)| json!({"index":index,"title":c.title,"ms":c.start}))
                    .collect();
                Ok(json!({"audio":audio,"subtitles":subtitles,"chapters":chapters}))
            }
            "player.pause" => set(c"pause", c"yes"),
            "player.resume" => set(c"pause", c"no"),
            "player.mute" => set(c"mute", flag()?),
            "player.fullscreen" => {
                if let Some(host) = &self.options.surface {
                    let enabled = a["enabled"].as_bool().ok_or("Booléen requis.")?;
                    if enabled && host.reduced() {
                        host.expand();
                    }
                    host.set_fullscreen(enabled);
                    Ok(json!({"accepted":true}))
                } else {
                    set(c"fullscreen", flag()?)
                }
            }
            "player.download" => {
                let host = self
                    .options
                    .surface
                    .as_ref()
                    .ok_or("Lecteur intégré indisponible.")?;
                let item = self
                    .options
                    .download_item
                    .as_ref()
                    .filter(|_| self.options.download_available)
                    .ok_or("Téléchargement indisponible.")?;
                host.download(item);
                Ok(json!({"accepted":true}))
            }
            "player.volume" => set(c"volume", &bounded(a, 0., 100.)?),
            "player.speed" if self.options.live => Err("Vitesse fixe pendant le direct.".into()),
            "player.speed" => set(c"speed", &bounded(a, 0.5, 2.)?),
            "player.audio_delay" => set(c"audio-delay", &bounded(a, -10., 10.)?),
            "player.sub_delay" => set(c"sub-delay", &bounded(a, -60., 60.)?),
            "player.sub_scale" => set(c"sub-scale", &bounded(a, 0.5, 2.)?),
            "player.audio" => {
                let id = a["id"]
                    .as_i64()
                    .filter(|id| self.info.audio.iter().any(|t| *id == t.id))
                    .ok_or("Piste audio inexistante.")?;
                set(c"aid", &CString::new(id.to_string()).unwrap())
            }
            "player.subtitles" => {
                let i = index()?;
                if i >= self.count(Menu::Captions) {
                    return Err("Piste de sous-titres inexistante.".into());
                }
                if let Some(menu) = captions {
                    if i > menu.embedded.len() + menu.tracks.len() {
                        return Err("Piste indisponible.".into());
                    }
                    set(c"sub-visibility", c"yes")?;
                    menu.cursor = i;
                    menu.select(p);
                    Ok(json!({"accepted":true,"loading":menu.loading.is_some()}))
                } else if i == 0 {
                    set(c"sid", c"no")
                } else {
                    set(c"sub-visibility", c"yes")?;
                    set(
                        c"sid",
                        &CString::new(self.info.subs[i - 1].id.to_string()).unwrap(),
                    )
                }
            }
            "player.seek" | "player.chapter" | "player.jump" => {
                let duration = p
                    .milliseconds(c"duration")
                    .filter(|d| *d > 0 && seekable)
                    .ok_or("Déplacement indisponible pour ce flux.")?;
                let ms = match action {
                    "player.chapter" => {
                        self.info
                            .chapters
                            .get(index()?)
                            .ok_or("Chapitre inconnu.")?
                            .start
                    }
                    "player.jump" => p
                        .milliseconds(c"time-pos")
                        .ok_or("Position indisponible.")?
                        .saturating_add_signed(a["ms"].as_i64().ok_or("Décalage invalide.")?)
                        .min(duration - 1),
                    _ => a["ms"].as_u64().ok_or("Position invalide.")?,
                };
                if ms >= duration {
                    return Err("Position hors du média.".into());
                }
                let target = CString::new(format!("{}.{:03}", ms / 1000, ms % 1000)).unwrap();
                run(&[c"seek", &target, c"absolute+exact"])
            }
            _ => Err("Commande de lecture inconnue.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "Requires bundled libmpv and FFmpeg. Null audio and video outputs only."]
    fn remote_controls_on_a_silent_null_player() {
        use crate::player::Signal;
        use std::{fs, process::Command, time::Duration};
        let file = format!("target/rustpilot-{}.wav", uuid::Uuid::new_v4());
        let status = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "anullsrc=r=16000:cl=mono",
                "-t",
                "12",
                "-c:a",
                "pcm_s16le",
                &file,
            ])
            .output()
            .unwrap();
        assert!(status.status.success());
        let p = Player::new().unwrap();
        p.option(c"vo", c"null").unwrap();
        p.option(c"ao", c"null").unwrap();
        let options = PlaybackOptions {
            native_audio: true,
            ..Default::default()
        };
        p.start(&CString::new(file.as_str()).unwrap(), "Essai", 0, &options)
            .unwrap();
        let end = Instant::now() + Duration::from_secs(8);
        while !matches!(p.signal(0.1), Signal::Ready) {
            assert!(Instant::now() < end);
        }
        let mut transport = Transport::start(&p, "Essai", &options, None);
        let mut send = |command: &str, args: Value| transport.remote(&p, None, command, &args);
        let tracks = send("player.tracks", json!({})).unwrap();
        assert_eq!(tracks["audio"][0]["id"], 1);
        assert!(send("player.audio", json!({"id":8})).is_err());
        assert!(send("player.subtitles", json!({"index":8})).is_err());
        assert!(send("player.seek", json!({"ms":90000})).is_err());
        for (command, args) in [
            ("player.audio", json!({"id":1})),
            ("player.pause", json!({})),
            ("player.volume", json!({"value":22})),
            ("player.mute", json!({"enabled":true})),
            ("player.speed", json!({"value":1.5})),
            ("player.subtitles", json!({"index":0})),
            ("player.audio_delay", json!({"value":0.1})),
            ("player.sub_delay", json!({"value":0.5})),
            ("player.sub_scale", json!({"value":1.25})),
            ("player.seek", json!({"ms":2000})),
        ] {
            send(command, args).unwrap_or_else(|e| panic!("{command}: {e}"));
        }
        // Audio and speed changes may have queued earlier restart events.
        // Wait for the requested position, not the first restart notification.
        let state = loop {
            p.signal(0.05);
            let state = send("player.state", json!({})).unwrap();
            if state["position_ms"]
                .as_u64()
                .is_some_and(|ms| ms.abs_diff(2000) < 200)
            {
                break state;
            }
            assert!(Instant::now() < end, "{state}");
        };
        assert_eq!(state["paused"], true);
        assert_eq!(state["muted"], true);
        assert_eq!(state["volume"].as_f64(), Some(22.));
        assert_eq!(state["speed"].as_f64(), Some(1.5));
        assert_eq!(state["sub_scale"].as_f64(), Some(1.25));
        assert!(state["position_ms"].as_u64().unwrap().abs_diff(2000) < 200);
        send("player.jump", json!({"ms":-1000})).unwrap();
        send("player.resume", json!({})).unwrap();
        assert_eq!(send("player.state", json!({})).unwrap()["paused"], false);
        drop(p);
        fs::remove_file(file).unwrap();
    }

    #[test]
    fn only_bounded_numbers_can_be_set() {
        for v in [
            json!(-1),
            json!(101),
            json!("5"),
            json!(null),
            json!({"command":"quit"}),
        ] {
            assert!(bounded(&json!({"value":v}), 0., 100.).is_err());
        }
        assert_eq!(
            bounded(&json!({"value":42.5}), 0., 100.)
                .unwrap()
                .as_bytes(),
            b"42.5"
        );
    }
}
