//! Reduce a single Plex title to displayable credits and facts.
use crate::{
    art, library,
    style::{rows, value},
};
use chrono::{Datelike, NaiveDate};
use serde_json::{Value, json};
use std::collections::HashSet;

pub(crate) const JOBS: &[&str] = &[
    "Role",
    "Director",
    "Creator",
    "Writer",
    "Producer",
    "Composer",
    "Cinematographer",
    "Editor",
];

pub(crate) fn job_label(job: &str) -> &'static str {
    match job {
        "Role" => "Interprétation",
        "Director" => "Réalisation",
        "Creator" => "Création",
        "Writer" => "Scénario",
        "Producer" => "Production",
        "Composer" => "Musique",
        "Cinematographer" => "Photographie",
        "Editor" => "Montage",
        _ => "Équipe",
    }
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    let s = value(item, key).trim();
    if s.len() > 1024 || s.chars().any(char::is_control) {
        ""
    } else {
        s
    }
}

fn positive(n: &Value) -> Option<u64> {
    n.as_u64()
        .or_else(|| {
            n.as_str()
                .filter(|s| s.bytes().all(|c| c.is_ascii_digit()))?
                .parse()
                .ok()
        })
        .filter(|&n| n > 0)
}

pub(crate) fn character(raw: &Value) -> &str {
    text(raw, "role")
}

// A PMS tag id is local to one server. Only a person's Plex key is portable.
pub(crate) fn person_key(raw: &Value) -> Option<&str> {
    if matches!(value(raw, "type"), "movie" | "show" | "season" | "episode") {
        return None;
    }
    [
        raw["tagKey"].as_str(),
        value(raw, "guid").strip_prefix("plex://person/"),
        raw["metadataId"].as_str(),
        raw["ratingKey"].as_str(),
        value(raw, "key").strip_prefix("/library/people/"),
    ]
    .into_iter()
    .flatten()
    .find(|key| key.len() == 24 && key.bytes().all(|c| c.is_ascii_hexdigit()))
}

fn portrait(raw: &str, local: bool) -> String {
    let path = raw.split(['?', '#']).next().unwrap_or_default();
    if local && library::valid_image_path(path) {
        return path.to_owned();
    }
    // Older agents still report HTTP for TMDB. Validate the upgraded URL
    // through the same HTTPS allowlist as every other public image.
    if let Some(path) = raw.strip_prefix("http://image.tmdb.org/") {
        return art::plex_poster(&format!("https://image.tmdb.org/{path}")).unwrap_or_default();
    }
    art::plex_poster(raw).unwrap_or_default()
}

fn people(raw: &Value, local: bool) -> Value {
    let mut result = Vec::new();
    for &job in JOBS {
        let mut seen = HashSet::new();
        for credit in rows(&raw[job]).iter().take(512) {
            let Some(name) = ["tag", "name", "title"]
                .into_iter()
                .map(|field| text(credit, field))
                .find(|s| !s.is_empty())
            else {
                continue;
            };
            let role = if job == "Role" { character(credit) } else { "" };
            let key = person_key(credit).unwrap_or_default().to_ascii_lowercase();
            let id = if local { positive(&credit["id"]) } else { None };
            if !seen.insert((name, role, key.clone(), id)) {
                continue;
            }
            let guid = if key.is_empty() {
                String::new()
            } else {
                format!("plex://person/{key}")
            };
            let slug = value(credit, "slug");
            let slug = if slug.len() <= 128
                && slug.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            {
                slug
            } else {
                ""
            };
            result.push(json!({
                "job":job, "name":name, "role":role, "id":id.map(|n| n.to_string()).unwrap_or_default(),
                "tagKey":key, "guid":guid, "slug":slug, "thumb":portrait(value(credit, "thumb"), local),
            }));
        }
    }
    Value::Array(result)
}

pub(crate) fn date(iso: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "janvier",
        "février",
        "mars",
        "avril",
        "mai",
        "juin",
        "juillet",
        "août",
        "septembre",
        "octobre",
        "novembre",
        "décembre",
    ];
    let day = NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok()?;
    if iso.len() != 10 || day.year() < 1 {
        return None;
    }
    let suffix = if day.day() == 1 { "er" } else { "" };
    Some(format!(
        "{}{suffix} {} {}",
        day.day(),
        MONTHS[day.month0() as usize],
        day.year()
    ))
}

fn tags(raw: &Value, key: &str) -> String {
    let mut seen = HashSet::new();
    rows(&raw[key])
        .iter()
        .map(|row| text(row, "tag"))
        .filter(|tag| !tag.is_empty() && seen.insert(*tag))
        .take(32)
        .collect::<Vec<_>>()
        .join(" · ")
}

fn running_time(ms: u64) -> String {
    let minutes = ms / 60_000;
    match minutes {
        0 => format!("{} s", ms.div_ceil(1000)),
        1..60 => format!("{minutes} min"),
        _ if minutes.is_multiple_of(60) => format!("{} h", minutes / 60),
        _ => format!("{} h {:02} min", minutes / 60, minutes % 60),
    }
}

fn facts(raw: &Value, kind: &str) -> Value {
    let mut lines = Vec::new();
    let mut add = |label: &str, content: &str| {
        if !content.is_empty() {
            lines.push(json!([label, content]));
        }
    };
    let original = text(raw, "originalTitle");
    if original != text(raw, "title") {
        add("Titre original", original);
    }
    if let Some(first) = date(value(raw, "originallyAvailableAt")) {
        let label = match kind {
            "show" => "Première diffusion",
            "episode" => "Diffusion",
            _ => "Sortie",
        };
        add(label, &first);
    }
    if kind == "show" {
        for (key, label) in [("childCount", "Saisons"), ("leafCount", "Épisodes")] {
            if let Some(count) = positive(&raw[key]) {
                add(label, &count.to_string());
            }
        }
    }
    if let Some(ms) = positive(&raw["duration"]).or_else(|| positive(&raw["Media"][0]["duration"]))
    {
        add(
            if kind == "show" {
                "Durée par épisode"
            } else {
                "Durée"
            },
            &running_time(ms),
        );
    }
    add("Genres", &tags(raw, "Genre"));
    add("Pays", &tags(raw, "Country"));
    let studio = text(raw, "studio");
    let networks = tags(raw, "Network");
    if studio != networks {
        add("Studio", studio);
    }
    add("Chaîne", &networks);
    add("Classification", text(raw, "contentRating"));
    add("Édition", text(raw, "editionTitle"));
    for (field, icon, fallback) in [
        ("audienceRating", "audienceRatingImage", "Public"),
        ("rating", "ratingImage", "Critiques"),
    ] {
        if let Some(score) = raw[field]
            .as_f64()
            .or_else(|| value(raw, field).parse().ok())
            && score > 0.
            && score <= 10.
        {
            let label = match value(raw, icon).split_once("://").map(|(name, _)| name) {
                Some("imdb") => "IMDb",
                Some("themoviedb" | "tmdb") => "TMDB",
                _ => fallback,
            };
            add(label, &format!("{score:.1} / 10").replace('.', ","));
        }
    }
    Value::Array(lines)
}

pub(crate) fn enrich(detail: &mut Value, raw: &Value) {
    let kind = value(raw, "type");
    if !matches!(kind, "movie" | "show" | "episode") {
        return;
    }
    let local = positive(&detail["id"]).is_some();
    detail["people"] = people(raw, local);
    detail["facts"] = facts(raw, kind);
    detail["tagline"] = text(raw, "tagline").into();
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "0123456789abcdef01234567";

    #[test]
    fn cast_keeps_distinct_roles_homonyms_and_jobs_in_billing_order() {
        let mut detail = json!({"id":"37", "kind":"movie", "title":"Le port"});
        let person = json!({"tag":"  A. Rivière  ", "role":"Léa", "id":12, "tagKey":KEY,
            "thumb":"https://metadata-static.plex.tv/f/people/face.jpg"});
        let raw = json!({
            "type":"movie", "Role":[person, person,
                {"tag":"A. Rivière","id":"12","role":"Anna","tagKey":KEY},
                {"tag":"A. Rivière","id":13,"role":"Léa"}, {"tag":" "}],
            "Director":[{"tag":"A. Rivière", "role":"Director", "tagKey":KEY}],
            "Writer":[{"tag":"E. Moreau"}],
            "Producer":[{"tag":"L. Duval"}]
        });
        enrich(&mut detail, &raw);
        let people = rows(&detail["people"]);
        assert_eq!(people.len(), 6);
        assert_eq!(people[0]["name"], "A. Rivière");
        assert_eq!(people[0]["id"], "12");
        assert_eq!(people[0]["guid"], format!("plex://person/{KEY}"));
        assert_eq!(people[0]["thumb"], person["thumb"]);
        assert_eq!(people[1]["role"], "Anna");
        assert_eq!(people[2]["id"], "13");
        assert_eq!(people[3]["role"], "");
        assert_eq!(job_label(value(&people[3], "job")), "Réalisation");
        assert_eq!(job_label(value(&people[4], "job")), "Scénario");
        assert_eq!(job_label(value(&people[5], "job")), "Production");
    }

    #[test]
    fn public_credits_cannot_supply_a_server_id_or_image_path() {
        let mut detail = json!({"id":format!("plex://show/{KEY}")});
        let raw = json!({
            "type":"show",
            "Creator":[{"name":"Sam", "id":3, "thumb":"/library/metadata/4/thumb",
                "guid":format!("plex://person/{KEY}")}],
            "Role":[{"tag":"Lee","ratingKey":KEY,"thumb":"http://image.tmdb.org/t/p/original/face.jpg"}]
        });
        enrich(&mut detail, &raw);
        let cast = &detail["people"];
        assert_eq!(cast[0]["thumb"], "https://image.tmdb.org/t/p/w500/face.jpg");
        assert_eq!(cast[1]["job"], "Creator");
        assert_eq!(cast[1]["id"], "");
        assert_eq!(cast[1]["thumb"], "");
        assert_eq!(cast[1]["tagKey"], KEY);
    }

    #[test]
    fn private_fields_untrusted_links_and_bad_identifiers_are_removed() {
        let mut detail = json!({"id":"7"});
        let raw = json!({"type":"episode",
            "Role":[
                {"tag":"Lou","id":"3?private","tagKey":format!("{KEY}/private"),
                    "thumb":"https://private.example.org/face.jpg","slug":"../private",
                    "key":"/library/people/1?private", "other":"private"},
                {"tag":"Joe","thumb":"/library/metadata/42/thumb/1?private"}],
            "Media":[{"Part":[{"file":"private"}]}]});
        enrich(&mut detail, &raw);
        assert!(!detail.to_string().contains("private"));
        assert_eq!(detail["people"][1]["thumb"], "/library/metadata/42/thumb/1");
        assert_eq!(
            person_key(&json!({"key":format!("/library/people/{KEY}")})),
            Some(KEY)
        );
        assert!(person_key(&json!({"type":"movie","ratingKey":KEY})).is_none());
    }

    #[test]
    fn show_facts_use_french_labels_counts_and_validated_dates() {
        let mut detail = json!({"id":"91"});
        let raw = json!({"type":"show", "tagline":"  Encore un jour.  ",
            "originalTitle":"Another Day", "originallyAvailableAt":"2024-02-29",
            "childCount":"2","leafCount":14,"duration":2_700_000,
            "Genre":[{"tag":"Drame"},{"tag":"Drame"},{"tag":"Comédie"}],
            "Country":[{"tag":"France"}], "studio":"Studio 1", "Network":[{"tag":"Chaîne 2"}],
            "contentRating":"12","audienceRating":8.4,"rating":"7.2","ratingImage":"imdb://image.rating"});
        enrich(&mut detail, &raw);
        assert_eq!(detail["tagline"], "Encore un jour.");
        assert_eq!(
            detail["facts"],
            json!([
                ["Titre original", "Another Day"],
                ["Première diffusion", "29 février 2024"],
                ["Saisons", "2"],
                ["Épisodes", "14"],
                ["Durée par épisode", "45 min"],
                ["Genres", "Drame · Comédie"],
                ["Pays", "France"],
                ["Studio", "Studio 1"],
                ["Chaîne", "Chaîne 2"],
                ["Classification", "12"],
                ["Public", "8,4 / 10"],
                ["IMDb", "7,2 / 10"]
            ])
        );
    }

    #[test]
    fn absent_and_invalid_facts_are_omitted_and_music_is_untouched() {
        let mut detail = json!({"id":"1"});
        enrich(&mut detail, &json!({"type":"track","Role":[{"tag":"Dan"}]}));
        assert_eq!(detail, json!({"id":"1"}));
        enrich(
            &mut detail,
            &json!({"type":"movie", "title":"Ici", "originalTitle":"Ici",
            "rating":-1, "audienceRating":12, "duration":0, "originallyAvailableAt":"2023-02-29"}),
        );
        assert_eq!(detail["facts"], json!([]));
        assert_eq!(detail["people"], json!([]));
        assert_eq!(date("2021-08-01").as_deref(), Some("1er août 2021"));
        assert_eq!(running_time(3_900_000), "1 h 05 min");
    }
}
