//! Metadata for the player menus. Read on media changes, never on a frame timer.
use super::Player;
use serde_json::Value;

pub(super) struct MediaInfo {
    pub audio: Vec<Track>,
    pub subs: Vec<Track>,
    pub chapters: Vec<Chapter>,
    pub quality: String,
    pub codec: String,
    pub audio_only: bool,
    pub artwork: bool,
}

pub(super) struct Track {
    pub id: i64,
    pub label: String,
    pub detail: String,
}

pub(super) struct Chapter {
    pub start: u64,
    pub title: String,
}

fn short(value: &Value, limit: usize) -> String {
    let mut chars = value.as_str().unwrap_or_default().trim().chars();
    let mut text: String = chars
        .by_ref()
        .take(limit)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        text.push('…');
    }
    text
}

fn language(track: &Value, id: i64) -> String {
    let tag = short(&track["lang"], 16).to_ascii_lowercase();
    match tag.split(['-', '_']).next().unwrap_or_default() {
        "fr" | "fra" | "fre" => "Français",
        "en" | "eng" => "Anglais",
        "es" | "spa" => "Espagnol",
        "de" | "deu" | "ger" => "Allemand",
        "it" | "ita" => "Italien",
        "pt" | "por" => "Portugais",
        "ja" | "jpn" => "Japonais",
        "ko" | "kor" => "Coréen",
        "zh" | "zho" | "chi" => "Chinois",
        "ru" | "rus" => "Russe",
        "ar" | "ara" => "Arabe",
        "nl" | "nld" | "dut" => "Néerlandais",
        "pl" | "pol" => "Polonais",
        "" | "und" | "zxx" => {
            let title = short(&track["title"], 24);
            return if title.is_empty() {
                format!("Piste {id}")
            } else {
                title
            };
        }
        _ => return tag.to_ascii_uppercase(),
    }
    .into()
}

fn codec(track: &Value) -> String {
    match short(&track["codec"], 20).to_ascii_lowercase().as_str() {
        "h264" | "avc" => "H.264",
        "h265" | "hevc" => "HEVC",
        "ac3" => "AC-3",
        "eac3" => "E-AC-3",
        "truehd" => "TrueHD",
        "subrip" => "SRT",
        "hdmv_pgs_subtitle" => "PGS",
        "dvd_subtitle" => "VobSub",
        other => return other.to_ascii_uppercase(),
    }
    .into()
}

fn channels(track: &Value) -> String {
    let layout = track["demux-channels"].as_str().unwrap_or_default();
    match layout.split('(').next().unwrap_or_default() {
        "mono" => "Mono".into(),
        "stereo" => "Stéréo".into(),
        name @ ("2.1" | "3.0" | "4.0" | "5.0" | "5.1" | "6.1" | "7.1") => name.into(),
        _ => match track["demux-channel-count"].as_u64() {
            Some(1) => "Mono".into(),
            Some(2) => "Stéréo".into(),
            Some(n @ 3..=64) => format!("{n} canaux"),
            _ => String::new(),
        },
    }
}

fn track(row: &Value) -> Option<Track> {
    let id = row["id"].as_i64().filter(|&v| v > 0)?;
    let mut label = language(row, id);
    if row["forced"] == true {
        label.push_str(" · Forcés");
    } else if row["commentary"] == true {
        label.push_str(" · Commentaire");
    } else if row["visual-impaired"] == true {
        label.push_str(" · Audiodescription");
    } else if row["hearing-impaired"] == true {
        label.push_str(" · Malentendants");
    } else if row["original"] == true {
        label.push_str(" · VO");
    }
    let detail = [codec(row), channels(row)]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    Some(Track { id, label, detail })
}

fn chapters(list: &[Value], duration: u64) -> Vec<Chapter> {
    let mut chapters: Vec<_> = list
        .iter()
        .filter_map(|row| {
            let ms = row["time"].as_f64()? * 1000.;
            if !(0.0..u64::MAX as f64).contains(&ms) {
                return None;
            }
            let start = ms.round() as u64;
            if duration > 0 && start >= duration {
                return None;
            }
            Some(Chapter {
                start,
                title: short(&row["title"], 64),
            })
        })
        .take(512)
        .collect();
    chapters.sort_by_key(|c| c.start);
    chapters.dedup_by_key(|c| c.start);
    for (index, chapter) in chapters.iter_mut().enumerate() {
        if chapter.title.is_empty() {
            chapter.title = format!("Chapitre {}", index + 1);
        }
    }
    chapters
}

impl MediaInfo {
    pub(super) fn read(p: &Player) -> Self {
        let tracks = p.json(c"track-list");
        let chapters = p.json(c"chapter-list");
        Self::parse(
            tracks.as_array().map(Vec::as_slice).unwrap_or_default(),
            chapters.as_array().map(Vec::as_slice).unwrap_or_default(),
            p.number(c"height").unwrap_or_default() as u64,
            p.milliseconds(c"duration").unwrap_or_default(),
        )
    }

    fn parse(rows: &[Value], chapter_list: &[Value], height: u64, duration: u64) -> Self {
        let active = |kind: &str| {
            rows.iter()
                .rev()
                .filter(|r| r["type"] == kind)
                .max_by_key(|r| (r["selected"] == true, r["albumart"] != true))
                .unwrap_or(&Value::Null)
        };
        let video = active("video");
        let artwork = video["albumart"] == true;
        let audio_only = artwork || (video.is_null() && height == 0);
        let height = if audio_only {
            0
        } else if height > 0 {
            height
        } else {
            video["demux-h"].as_u64().unwrap_or_default()
        };
        let quality = match height {
            2160 => "4K".into(),
            4320 => "8K".into(),
            1..=16_384 => format!("{height}p"),
            _ => String::new(),
        };
        Self {
            audio: rows
                .iter()
                .filter(|r| r["type"] == "audio")
                .filter_map(track)
                .collect(),
            // External subtitle entries are supplied separately by Captions.
            subs: rows
                .iter()
                .filter(|r| r["type"] == "sub" && r["external"] != true)
                .filter_map(track)
                .collect(),
            chapters: chapters(chapter_list, duration),
            quality,
            codec: codec(if audio_only { active("audio") } else { video }),
            audio_only,
            artwork,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn video_and_embedded_tracks() {
        let info = MediaInfo::parse(
            &[
                json!({"type":"video", "albumart":true}),
                json!({"type":"video", "selected":true, "codec":"h264", "demux-h":720}),
                json!({"type":"audio", "lang":"fr-CA", "id":4, "codec":"eac3", "demux-channels":"5.1(side)"}),
                json!({"type":"sub", "lang":"fra", "id":8, "forced":true, "codec":"hdmv_pgs_subtitle"}),
                json!({"type":"sub", "lang":"eng", "id":10, "external":true}),
            ],
            &[],
            1080,
            0,
        );
        assert!(!info.audio_only && !info.artwork);
        assert_eq!(info.quality, "1080p");
        assert_eq!(info.codec, "H.264");
        assert_eq!(info.audio[0].label, "Français");
        assert_eq!(info.audio[0].detail, "E-AC-3 · 5.1");
        assert_eq!(info.subs.len(), 1);
        assert_eq!(info.subs[0].id, 8);
        assert_eq!(info.subs[0].label, "Français · Forcés");
        assert_eq!(info.subs[0].detail, "PGS");
    }

    #[test]
    fn cover_is_not_a_movie() {
        let info = MediaInfo::parse(
            &[
                json!({"type":"video", "albumart":true, "codec":"mjpeg"}),
                json!({"type":"audio", "id":1, "codec":"mp3"}),
                json!({"type":"audio", "id":2, "codec":"flac", "selected":true, "demux-channel-count":2}),
            ],
            &[],
            500,
            0,
        );
        assert!(info.audio_only && info.artwork);
        assert!(info.quality.is_empty());
        assert_eq!(info.codec, "FLAC");
        assert_eq!(info.audio[1].detail, "FLAC · Stéréo");
    }

    #[test]
    fn chapter_positions_are_sorted_and_bounded() {
        let info = MediaInfo::parse(
            &[],
            &[
                json!({"time":1.2346, "title":"Départ"}),
                json!({"time":0.0}),
                json!({"time":0.0}),
                json!({"time":-1}),
                json!({"time":2}),
                json!({}),
            ],
            0,
            2_000,
        );
        assert_eq!(info.chapters.len(), 2);
        assert_eq!(info.chapters[0].title, "Chapitre 1");
        assert_eq!(info.chapters[1].start, 1235);
        assert_eq!(info.chapters[1].title, "Départ");
    }
}
