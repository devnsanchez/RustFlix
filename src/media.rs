//! Resolve Plex versions and their ordered parts. Raw paths stay inside Rust.
use crate::{
    library::valid_part_path,
    server::{self, Server},
};
use reqwest::Method;
use serde_json::{Value, json};
use std::{ffi::CString, io::Read, time::Duration};

pub struct Plan {
    /// Zero-based index in Plex's Media array, including any unavailable entries.
    pub version: usize,
    pub duration: u64,
    pub parts: Vec<Part>,
}

pub struct Part {
    pub path: String,
    pub duration: u64,
    pub subtitles: Vec<Subtitle>,
    pub intro: Option<Intro>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Intro {
    pub start: u64,
    pub end: u64,
}

#[derive(Clone)]
pub struct Subtitle {
    path: String,
    pub language: String,
    pub label: String,
    pub selected: bool,
}

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn numeric(text: &str) -> Option<u64> {
    (text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())).then(|| text.parse().ok())?
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| numeric(v.as_str()?))
}

fn enabled(v: &Value) -> bool {
    v == true || v == "true" || number(v) == Some(1)
}

fn key(v: &Value) -> Option<&str> {
    v["key"].as_str()?.split(['?', '#']).next()
}

fn text_format(codec: &str) -> Option<&'static str> {
    match codec.to_ascii_lowercase().as_str() {
        "srt" | "subrip" => Some("SRT"),
        "webvtt" | "vtt" => Some("VTT"),
        "ssa" => Some("SSA"),
        "ass" => Some("ASS"),
        _ => None,
    }
}

fn subtitle(stream: &Value) -> Option<Subtitle> {
    if number(&stream["streamType"]) != Some(3) {
        return None;
    }
    let path = key(stream)?;
    let name = path.strip_prefix("/library/streams/")?;
    let (id, ext) = name.split_once('.').unwrap_or((name, ""));
    numeric(id)?;
    if name.contains('.') {
        text_format(ext)?;
    }
    let codec = text_format(stream["codec"].as_str().unwrap_or(ext))?;
    let language = ["languageCode", "languageTag", "language"]
        .iter()
        .filter_map(|field| stream[*field].as_str())
        .map(|code| code.split(['-', '_']).next().unwrap_or("").to_lowercase())
        .find_map(|code| match code.as_str() {
            "fr" | "fra" | "fre" | "french" | "français" | "francais" => Some("fra".to_owned()),
            "en" | "eng" | "english" | "anglais" => Some("eng".to_owned()),
            _ if (2..=3).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_alphabetic()) => {
                Some(code)
            }
            _ => None,
        })
        .unwrap_or_else(|| "und".to_owned());
    let name = match language.as_str() {
        "fra" => "Français".to_owned(),
        "eng" => "Anglais".to_owned(),
        "und" => "Sous-titres".to_owned(),
        code => code.to_ascii_uppercase(),
    };
    let forced = if enabled(&stream["forced"]) {
        " forcés"
    } else {
        ""
    };
    Some(Subtitle {
        path: path.into(),
        language,
        label: format!("{name}{forced} · {codec}"),
        selected: enabled(&stream["selected"]),
    })
}

fn part(v: &Value) -> Option<Part> {
    let path = key(v)?;
    if !valid_part_path(path) {
        return None;
    }
    let mut subtitles = Vec::new();
    for sub in rows(&v["Stream"]).iter().filter_map(subtitle) {
        if !subtitles.iter().any(|old: &Subtitle| old.path == sub.path) {
            subtitles.push(sub);
        }
        if subtitles.len() == 64 {
            break;
        }
    }
    Some(Part {
        path: path.into(),
        duration: number(&v["duration"]).unwrap_or(0),
        subtitles,
        intro: None,
    })
}

fn resolve(item: &Value, version: usize, media: &Value) -> Option<Plan> {
    // A bad part invalidates that version. Never silently omit a piece of a film.
    let mut parts: Vec<Part> = rows(&media["Part"])
        .iter()
        .map(part)
        .collect::<Option<_>>()?;
    if parts.is_empty() {
        return None;
    }
    let declared = number(&media["duration"])
        .filter(|n| *n > 0)
        .or_else(|| number(&item["duration"]))
        .unwrap_or(0);
    let known = parts
        .iter()
        .try_fold(0_u64, |sum, p| sum.checked_add(p.duration))?;
    let missing = parts.iter().filter(|p| p.duration == 0).count();
    if missing == 1 && declared > known {
        parts.iter_mut().find(|p| p.duration == 0)?.duration = declared - known;
    }
    let duration = if missing == 0 { known } else { declared };
    Some(Plan {
        version,
        duration,
        parts,
    })
}

fn label(version: usize, m: &Value, count: usize) -> String {
    let mut fields = vec![format!("Version {}", version + 1)];
    let quality = m["videoResolution"]
        .as_str()
        .unwrap_or("")
        .to_ascii_lowercase();
    if let Some(res) = match quality.as_str() {
        "4k" | "2160p" => Some("4K".to_owned()),
        "8k" | "4320p" => Some("8K".to_owned()),
        "sd" => Some("SD".to_owned()),
        _ => number(&m["videoResolution"])
            .or_else(|| numeric(quality.strip_suffix('p')?))
            .or_else(|| number(&m["height"]))
            .filter(|n| (1..=16384).contains(n))
            .map(|h| format!("{h}p")),
    } {
        fields.push(res);
    }
    for name in ["videoCodec", "audioCodec", "container"] {
        if let Some(s) = m[name].as_str().filter(|s| {
            (1..=16).contains(&s.len()) && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        }) {
            let format = s.to_ascii_uppercase();
            if !fields.contains(&format) {
                fields.push(format);
            }
        }
        if name == "audioCodec" {
            // A channel count alone doesn't establish the speaker layout.
            match number(&m["audioChannels"]) {
                Some(1) => fields.push("Mono".into()),
                Some(2) => fields.push("Stéréo".into()),
                Some(n @ 3..=64) => fields.push(format!("{n} canaux")),
                _ => {}
            }
        }
    }
    if let Some(kbps) = number(&m["bitrate"]).filter(|n| *n > 0) {
        fields.push(format!("{kbps} kbit/s"));
    }
    if count > 1 {
        fields.push(format!("{count} parties"));
    }
    fields.join(" · ")
}

pub fn describe(item: &Value) -> Value {
    Value::Array(
        rows(&item["Media"])
            .iter()
            .enumerate()
            .filter_map(|(index, m)| {
                let plan = resolve(item, index, m)?;
                let parts = plan.parts.len();
                let subtitles: usize = plan.parts.iter().map(|p| p.subtitles.len()).sum();
                Some(json!({
                    "index": plan.version, "label": label(index, m, parts),
                    "duration": plan.duration, "parts": parts, "subtitles": subtitles,
                }))
            })
            .collect(),
    )
}

pub fn plan(server: &Server, id: &str, version: Option<usize>) -> Result<Plan, String> {
    plan_direct(server, id, version, false)
}

fn attach_intro(plan: &mut Plan, item: &Value) {
    if item["type"] != "episode" {
        return;
    }
    let markers = rows(&item["Marker"]);
    let Some(intro) = markers
        .iter()
        .filter(|m| m["type"] == "intro")
        .filter_map(|m| {
            Some(Intro {
                start: number(&m["startTimeOffset"])?,
                end: number(&m["endTimeOffset"])?,
            })
        })
        .filter(|m| m.start < m.end && m.end < plan.duration)
        .min_by_key(|m| m.start)
    else {
        return;
    };
    if markers.iter().any(|m| {
        m["type"] == "credits"
            && number(&m["startTimeOffset"]).is_some_and(|s| s < intro.end)
            && number(&m["endTimeOffset"]).is_none_or(|e| e > intro.start)
    }) {
        return;
    }
    // Plex timestamps refer to the full episode. Seek only within a single
    // file whose start is known, without guessing across part boundaries.
    let mut before = 0;
    for part in &mut plan.parts {
        if part.duration == 0 {
            return;
        }
        let end = before + part.duration; // total was checked by resolve()
        if intro.start < end {
            if intro.end < end {
                part.intro = Some(Intro {
                    start: intro.start - before,
                    end: intro.end - before,
                });
            }
            return;
        }
        before = end;
    }
}

pub fn plan_direct(
    server: &Server,
    id: &str,
    version: Option<usize>,
    include_intro: bool,
) -> Result<Plan, String> {
    let wanted = numeric(id).ok_or("Identifiant Plex incorrect.")?;
    let query: &[(&str, &str)] = if include_intro {
        &[("includeMarkers", "1")]
    } else {
        &[]
    };
    let data = server.get(&format!("/library/metadata/{id}"), query, 0, 0)?;
    let root = &data["MediaContainer"];
    let item = ["Metadata", "Video", "Track"]
        .iter()
        .flat_map(|k| rows(&root[*k]))
        .find(|v| number(&v["ratingKey"]) == Some(wanted))
        .ok_or("Ce média est introuvable sur le serveur.")?;
    if !matches!(item["type"].as_str(), Some("movie" | "episode" | "track")) {
        return Err("Choisis un film, un épisode ou un morceau à lire.".into());
    }
    let mut plan = rows(&item["Media"])
        .iter()
        .enumerate()
        .filter(|(index, _)| version.is_none_or(|v| v == *index))
        .find_map(|(index, m)| resolve(item, index, m))
        .ok_or(if version.is_some() {
            "La version choisie n’est plus disponible. Recharge la fiche du média."
        } else {
            "Aucune version complète de ce média n’est disponible."
        })?;
    if include_intro {
        attach_intro(&mut plan, item);
    }
    Ok(plan)
}

const MAX_BYTES: u64 = 4 * 1024 * 1024;
const INVALID: &str = "Le fichier de sous-titres est invalide ou trop volumineux.";

fn caption_text(input: impl Read) -> Result<CString, String> {
    // mpv's in-memory stream has no remote URL, token or temporary filename.
    let mut data = b"memory://".to_vec();
    let start = data.len();
    input
        .take(MAX_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|_| server::OFFLINE)?;
    let payload = &data[start..];
    if payload.len() as u64 > MAX_BYTES || payload.contains(&0) {
        return Err(INVALID.into());
    }
    let text = String::from_utf8_lossy(payload);
    let head = text.trim_start_matches('\u{feff}').trim_start();
    let mut lines = head.lines().map(str::trim).filter(|s| !s.is_empty());
    let first = lines.next().unwrap_or("");
    let time = if numeric(first).is_some() {
        lines.next().unwrap_or("")
    } else {
        first
    };
    let is_subtitle = head.starts_with("WEBVTT")
        || (head.starts_with("[Script Info]") && text.contains("Dialogue:"))
        || time.split_once("-->").is_some_and(|(start, end)| {
            [start, end].iter().all(|s| {
                let stamp = s.split_whitespace().next().unwrap_or("");
                stamp.contains(':')
                    && stamp
                        .bytes()
                        .all(|c| c.is_ascii_digit() || matches!(c, b':' | b',' | b'.'))
            })
        });
    if !is_subtitle {
        return Err(INVALID.into());
    }
    CString::new(data).map_err(|_| INVALID.into())
}

impl Subtitle {
    pub fn load(&self, server: &Server) -> Result<CString, String> {
        let response = server::checked(
            server
                .request(Method::GET, &self.path)?
                .timeout(Duration::from_secs(8))
                .send(),
        )?;
        if response
            .content_length()
            .is_some_and(|size| size > MAX_BYTES)
        {
            return Err(INVALID.into());
        }
        caption_text(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };

    fn example() -> Value {
        json!({"ratingKey":"42","type":"movie","duration":9000,"Media":[
            {"Part":[{"key":"/library/parts/1/file.mkv"},{"key":"https://example.com/part"}]},
            {"videoResolution":"4k","videoCodec":"hevc","container":"mkv","Part":[
                {"key":"/library/parts/2/123/file.mkv?X-Plex-Token=private","duration":"4000",
                 "Stream":[
                    {"streamType":3,"codec":"srt","key":"/library/streams/5.srt?X-Plex-Token=private","languageCode":"fre","selected":"1"},
                    {"streamType":3,"codec":"srt","key":"/library/streams/5.srt"},
                    {"streamType":3,"codec":"pgs","key":"/library/streams/4.pgs"}
                 ]},
                {"key":"/library/parts/3/file.mkv","Stream":[]}
            ]},
            {"videoResolution":"1080","Part":[{"key":"/library/parts/6/file.mp4","duration":8990}]}
        ]})
    }

    #[test]
    fn unavailable_parts_do_not_renumber_versions_or_leak_paths() {
        let item = example();
        let versions = describe(&item);
        assert_eq!(versions.as_array().unwrap().len(), 2);
        assert_eq!(versions[0]["index"], 1);
        assert_eq!(versions[0]["parts"], 2);
        assert_eq!(versions[0]["subtitles"], 1);
        assert_eq!(versions[0]["duration"], 9000);
        assert!(versions[0]["label"].as_str().unwrap().contains("4K"));
        assert_eq!(versions[1]["index"], 2);
        assert_eq!(versions[1]["duration"], 8990);
        let public = versions.to_string();
        assert!(
            !public.contains("private") && !public.contains("library") && !public.contains("https")
        );
    }

    #[test]
    fn version_shows_source_audio_without_guessing_a_speaker_layout() {
        let mut media = json!({"audioCodec":"ac3", "audioChannels":"6", "container":"mkv"});
        assert_eq!(label(0, &media, 1), "Version 1 · AC3 · 6 canaux · MKV");
        media["audioChannels"] = json!(2);
        assert!(label(0, &media, 1).contains("Stéréo"));
        media["audioChannels"] = Value::Null;
        assert_eq!(label(0, &media, 1), "Version 1 · AC3 · MKV");
    }

    #[test]
    fn unknown_part_lengths_are_not_guessed() {
        let item = example();
        let mut m = item["Media"][1].clone();
        let complete = resolve(&item, 1, &m).unwrap();
        assert_eq!(complete.parts[1].duration, 5000);
        m["Part"][0]["duration"] = Value::Null;
        let incomplete = resolve(&item, 1, &m).unwrap();
        assert!(incomplete.parts.iter().all(|p| p.duration == 0));
        assert_eq!(incomplete.duration, 9000);
        m["Part"][0]["duration"] = json!(u64::MAX);
        m["Part"][1]["duration"] = json!(1000);
        assert!(resolve(&item, 1, &m).is_none());
    }

    #[test]
    fn episode_intro_must_be_contained_in_one_part_and_clear_of_credits() {
        let mut item = example();
        let marker = |kind: &str, start: i64, end: i64| json!({"type":kind,"startTimeOffset":start,"endTimeOffset":end});
        item["Marker"] = json!([marker("intro", 4500, 6000), marker("credits", 8000, 9000)]);
        let mut plan = resolve(&item, 1, &item["Media"][1]).unwrap();
        attach_intro(&mut plan, &item);
        assert!(plan.parts.iter().all(|p| p.intro.is_none()));
        item["type"] = json!("episode");
        attach_intro(&mut plan, &item);
        assert_eq!(plan.parts[0].intro, None);
        assert_eq!(
            plan.parts[1].intro,
            Some(Intro {
                start: 500,
                end: 2000
            })
        );
        for markers in [
            json!([marker("intro", 3000, 5000)]),
            json!([marker("intro", 100, 500), marker("credits", 400, 510)]),
            json!([marker("intro", 0, 9000)]),
            json!([marker("intro", 0, 9100)]),
            json!([marker("intro", -1, 500)]),
            json!([marker("intro", 500, 500)]),
            json!([marker("intro", 3000, 500)]),
            json!([marker("credits", 0, 500)]),
            json!([{"type":"intro","endTimeOffset":300}]),
            Value::Null,
        ] {
            item["Marker"] = markers;
            let mut plan = resolve(&item, 1, &item["Media"][1]).unwrap();
            attach_intro(&mut plan, &item);
            assert!(plan.parts.iter().all(|p| p.intro.is_none()));
        }
    }

    #[test]
    fn subtitle_paths_are_limited_to_text_streams() {
        for key in [
            "https://example.com/a.srt",
            "//example.com/a.srt",
            "/library/streams/../5.srt",
            "/library/streams/1%2F2.srt",
            "/library/streams/5.srt/other",
            "/library/streams/4.exe",
            "/library/streams/7\\a.srt",
            "/library/streams/1.srt.exe",
        ] {
            assert!(subtitle(&json!({"streamType":3,"codec":"srt","key":key})).is_none());
        }
        for ext in ["srt", "ass", "ssa", "vtt"] {
            let s=subtitle(&json!({"streamType":"3","key":format!("/library/streams/2.{ext}"),"languageTag":"fr-CA"})).unwrap();
            assert_eq!(s.language, "fra");
        }
        assert!(subtitle(&json!({"streamType":2,"key":"/library/streams/2.srt"})).is_none());
    }

    #[test]
    fn text_payloads_are_bounded_and_in_memory() {
        for valid in [
            "WEBVTT\n\n00:01.000 --> 00:02.000\nTest\n",
            "[Script Info]\n[Events]\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,Exemple",
            "\u{feff}1\r\n00:00:00,000 --> 00:00:01,000\r\nÉté",
        ] {
            assert!(
                caption_text(valid.as_bytes())
                    .unwrap()
                    .to_bytes()
                    .starts_with(b"memory://")
            );
        }
        for invalid in [
            "",
            "WEBVTT\0",
            "<html>Erreur</html>",
            "#EXTM3U\nhttps://example.com",
            "#EXTM3U\n00:00:00,000 --> 00:01:00,000\nhttps://example.com",
        ] {
            assert!(caption_text(invalid.as_bytes()).is_err());
        }
        let huge = b"WEBVTT\n".as_slice().chain(std::io::repeat(b'a'));
        assert!(caption_text(huge).is_err());
    }

    #[test]
    fn metadata_and_requested_subtitles_use_authenticated_plex_only() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let s = Server::local(
            &format!("http://{}", listener.local_addr().unwrap()),
            "synthetic",
        );
        assert!(plan(&s, "../42", None).is_err());
        let fixture = std::thread::spawn(move || {
            let mut replies = Vec::new();
            for path in [
                "/library/metadata/42",
                "/library/streams/5.srt",
                "/library/metadata/42",
                "/library/metadata/42",
                "/library/metadata/42?includeMarkers=1",
                "/library/metadata/42",
            ] {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                assert!(request.starts_with(&format!("GET {path} HTTP/1.1\r\n")));
                assert!(
                    request
                        .to_ascii_lowercase()
                        .contains("x-plex-token: synthetic\r\n")
                );
                assert!(!request.contains("private"));
                let body = if path.ends_with(".srt") {
                    "1\n00:00:00,000 --> 00:00:01,000\nBonjour".to_owned()
                } else {
                    let mut episode = example();
                    episode["type"] = json!("episode");
                    episode["Marker"] =
                        json!([{"type":"intro","startTimeOffset":"0","endTimeOffset":"500"}]);
                    json!({"MediaContainer":{"Metadata":[episode]}}).to_string()
                };
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).unwrap();
                // The caller holds all sockets until the last reply has been
                // consumed. Content-Length delimits each message, including the last.
                replies.push(socket);
            }
            replies
        });
        let first = plan(&s, "42", None).unwrap();
        assert_eq!(first.version, 1);
        assert_eq!(first.parts[0].path, "/library/parts/2/123/file.mkv");
        let sub = &first.parts[0].subtitles[0];
        assert!(sub.selected);
        assert!(sub.load(&s).unwrap().to_bytes().ends_with(b"Bonjour"));
        assert_eq!(
            plan(&s, "42", Some(2)).unwrap().parts[0].path,
            "/library/parts/6/file.mp4"
        );
        assert!(plan(&s, "42", Some(0)).is_err());
        assert_eq!(
            plan_direct(&s, "42", None, true).unwrap().parts[0].intro,
            Some(Intro { start: 0, end: 500 })
        );
        assert_eq!(
            plan_direct(&s, "42", None, false).unwrap().parts[0].intro,
            None
        );
        assert_eq!(fixture.join().unwrap().len(), 6);
    }
}
