//! Public French catalog. No Plex client, profile, library or viewing history is
//! passed into this module. Only the user's chosen title is later matched by Plex.
use crate::{
    art, server,
    style::{rows, value},
};
use chrono::{Datelike, Local, NaiveDate};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    fmt::Write,
    io::{BufReader, Read},
    time::Duration,
};

const ENDPOINT: &str = "https://apis.justwatch.com/graphql";
const UNAVAILABLE: &str = "Recommandations JustWatch indisponibles. Réessayez dans un instant.";
const COUNT: usize = 16;

// Stable UI & RustPilot keys, French display names and JustWatch package codes.
pub const PLATFORMS: [(&str, &str, &str); 8] = [
    ("netflix", "Netflix", "nfx"),
    ("disney", "Disney+", "dnp"),
    ("prime", "Prime Video", "prv"),
    ("hbo", "HBO Max", "mxx"),
    ("apple", "Apple TV", "atp"),
    ("canal", "Canal+", "cpd"),
    ("paramount", "Paramount+", "pmp"),
    ("crunchyroll", "Crunchyroll", "cru"),
];
const SHELVES: [(&str, &str); 4] = [
    ("newMovies", "movie"),
    ("newShows", "show"),
    ("popularMovies", "movie"),
    ("popularShows", "show"),
];

pub fn platform(key: &str) -> Option<&'static str> {
    PLATFORMS.iter().find(|p| p.0 == key).map(|p| p.1)
}

// Keep the service requested by an older RustPilot client at the top.
pub fn rankings(first: &str) -> impl Iterator<Item = (&'static str, &'static str)> {
    PLATFORMS
        .into_iter()
        .filter(move |p| p.0 == first)
        .chain(PLATFORMS.into_iter().filter(move |p| p.0 != first))
        .map(|(key, name, _)| (key, name))
}

// Request all sections at once. There is no date sort on popularTitles.
// Sample recent releases across the year boundary, then sort by actual date.
fn query(year: i32) -> String {
    let mut q = String::from("query RustFlixRecommendations {\n");
    for (key, kind) in SHELVES {
        let kind = if kind == "movie" { "MOVIE" } else { "SHOW" };
        let mut filter = format!("objectTypes:[{kind}]");
        let first = if key.starts_with("new") {
            write!(filter, ",releaseYear:{{min:{},max:{year}}}", year - 1).unwrap();
            100
        } else {
            COUNT
        };
        writeln!(q,"{key}:popularTitles(country:FR,first:{first},sortBy:TRENDING,filter:{{{filter}}}){{...Titles}}").unwrap();
    }
    for (key, _, package) in PLATFORMS {
        writeln!(q,r#"{key}:popularTitles(country:FR,first:10,sortBy:TRENDING,filter:{{packages:["{package}"]}}){{...Titles}}"#).unwrap();
    }
    q.push_str(
        r#"}
    fragment Titles on PopularTitlesConnection {
        edges { node { __typename id
            ... on Movie { content(country:FR,language:fr) { ...Info } }
            ... on Show { content(country:FR,language:fr) { ...Info } }
        } }
    }
    fragment Info on MovieOrShowOrSeasonContent {
        title originalReleaseYear originalReleaseDate isReleasedV2(country:FR)
        posterUrl shortDescription externalIds { imdbId tmdbId }
    }"#,
    );
    q
}

fn card(raw: &Value, group: &str, today: NaiveDate) -> Option<Value> {
    let (kind, prefix) = match value(raw, "__typename") {
        "Movie" => ("movie", "tm"),
        "Show" => ("show", "ts"),
        _ => return None,
    };
    let id = value(raw, "id");
    let digits = id.strip_prefix(prefix)?;
    if digits.is_empty() || digits.len() > 16 || !digits.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let content = &raw["content"];
    let title = value(content, "title").trim();
    if title.is_empty() || title.len() > 512 || content["isReleasedV2"] != true {
        return None;
    }
    let date = NaiveDate::parse_from_str(value(content, "originalReleaseDate"), "%Y-%m-%d").ok();
    if date.is_some_and(|date| date > today)
        || (group.starts_with("new") && date.is_none_or(|date| date.year() < today.year() - 1))
    {
        return None;
    }
    let ids = &content["externalIds"];
    Some(json!({
        "id":format!("jw:{id}"),"kind":kind,"title":title,"group":group,
        "year":content["originalReleaseYear"].as_u64(),
        "date":date.map(|d| d.to_string()),
        "summary":value(content,"shortDescription").chars().take(1800).collect::<String>(),
        "thumb":art::justwatch_poster(value(content,"posterUrl")),
        "imdb":value(ids,"imdbId"), "tmdb":value(ids,"tmdbId")
    }))
}

fn parse(body: &Value, today: NaiveDate) -> Result<Value, String> {
    let mut catalog = json!({});
    let mut any = false;
    for (key, expected_kind) in SHELVES
        .into_iter()
        .chain(PLATFORMS.map(|(key, ..)| (key, "")))
    {
        let ranked = expected_kind.is_empty();
        let mut seen = HashSet::new();
        let mut items = Vec::new();
        for (index, edge) in rows(&body["data"][key]["edges"])
            .iter()
            .take(if ranked { 10 } else { 100 })
            .enumerate()
        {
            if let Some(mut item) = card(&edge["node"], key, today)
                && (ranked || item["kind"] == expected_kind)
                && seen.insert(value(&item, "id").to_owned())
            {
                if ranked {
                    // A title can have a different rank on two services.
                    item["id"] = format!("{}:{key}", value(&item, "id")).into();
                    // A missing entry should never change the rank of the others.
                    item["rank"] = (index + 1).into();
                }
                items.push(item);
            }
        }
        if key.starts_with("new") {
            items.sort_by(|a, b| value(b, "date").cmp(value(a, "date")));
        }
        items.truncate(COUNT);
        any |= !items.is_empty();
        catalog[key] = Value::Array(items);
    }
    if !any {
        return Err(UNAVAILABLE.into());
    }
    Ok(catalog)
}

pub fn fetch() -> Result<Value, String> {
    let now = Local::now();
    let response = server::client()?
        .post(ENDPOINT)
        .timeout(Duration::from_secs(12))
        .json(&json!({"query":query(now.year())}))
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|_| UNAVAILABLE)?;
    let body: Value = serde_json::from_reader(BufReader::new(response.take(2 * 1024 * 1024)))
        .map_err(|_| UNAVAILABLE)?;
    let mut catalog = parse(&body, now.date_naive())?;
    catalog["updated"] = now.format("%d/%m à %H:%M").to_string().into();
    Ok(catalog)
}

// Retain the last full ranking instead of mixing ranks from different updates.
pub fn retain_rankings(next: &mut Value, previous: &Value) {
    for (key, ..) in PLATFORMS {
        if rows(&next[key]).len() < 10 && rows(&previous[key]).len() == 10 {
            next[key] = previous[key].clone();
            next["stale"][key] = previous["stale"][key]
                .as_str()
                .unwrap_or_else(|| value(previous, "updated"))
                .into();
        }
    }
}

pub fn page(catalog: &Value, section: &str) -> Value {
    let mut items = Vec::new();
    let mut add = |key: &str| items.extend_from_slice(rows(&catalog[key]));
    match section {
        "" => ["newMovies", "newShows"].into_iter().for_each(add),
        "popular" => ["popularMovies", "popularShows"].into_iter().for_each(add),
        _ => rankings(section).for_each(|(key, _)| add(key)),
    }
    let mut page =
        json!({"total":items.len(),"updated":catalog["updated"],"stale":catalog["stale"]});
    page["items"] = Value::Array(items);
    page
}

#[cfg(test)]
mod tests {
    use super::*;
    fn movie(id: usize, date: &str, released: bool) -> Value {
        json!({"node":{"id":format!("tm{id}"),"__typename":"Movie",
            "content":{"title":format!("Film {id}"),"originalReleaseDate":date,
            "isReleasedV2":released,"externalIds":{"imdbId":"tt1234567","tmdbId":"72"}}}})
    }

    #[test]
    fn only_dated_released_films_in_reverse_chronological_order() {
        let now = NaiveDate::from_ymd_opt(2027, 1, 6).unwrap();
        let data = json!({"data":{"newMovies":{"edges":[
            movie(1,"2026-12-27",true),movie(2,"2027-01-03",true),
            movie(3,"2027-01-05",false),movie(4,"2027-02-01",true),movie(2,"2027-01-03",true),
            movie(5,"unknown",true),movie(6,"2010-01-01",true)
        ]},"newShows":{"edges":[movie(7,"2027-01-01",true)]}}});
        let catalog = parse(&data, now).unwrap();
        let p = page(&catalog, "");
        assert_eq!(p["total"], 2);
        assert_eq!(p["items"][0]["id"], "jw:tm2");
        assert_eq!(p["items"][1]["id"], "jw:tm1");
        assert_eq!(p["items"][0]["tmdb"], "72");
        assert!(query(2027).contains("releaseYear:{min:2026,max:2027}"));
        assert!(parse(&json!({"errors":[{}]}), now).is_err());
    }

    #[test]
    fn rankings_are_isolated_and_keep_the_source_order_in_partial_results() {
        let mut entries: Vec<_> = (1..=12).map(|n| movie(n, "2026-12-01", true)).collect();
        entries[1] = Value::Null;
        let body = json!({"data":{"netflix":{"edges":entries},"disney":{"edges":[entries[2]]},
            "popularMovies":{"edges":[entries[4],entries[2]]}}});
        let catalog = parse(&body, NaiveDate::from_ymd_opt(2026, 12, 5).unwrap()).unwrap();
        let p = page(&catalog, "netflix");
        assert_eq!(p["total"], 10);
        assert_eq!(p["items"][1]["rank"], 3);
        assert_eq!(p["items"][8]["rank"], 10);
        assert_eq!(page(&catalog, "disney")["items"][0]["rank"], 1);
        assert_eq!(page(&catalog, "popular")["items"][0]["id"], "jw:tm5");
        assert!(rows(&catalog["hbo"]).is_empty());
        assert_ne!(p["items"][1]["id"], p["items"][9]["id"]);
        assert_eq!(p["items"][9]["group"], "disney");
    }

    #[test]
    #[ignore = "Contacts the public JustWatch catalog anonymously"]
    fn public_french_catalog() {
        let catalog = fetch().unwrap();
        for (key, _) in SHELVES {
            let items = rows(&catalog[key]);
            println!(
                "{key} : {} titres, première date {:?}",
                items.len(),
                items[0]["date"]
            );
            assert!(items.len() >= 10);
            assert!(items.iter().any(|m| m["thumb"].is_string()));
        }
        for (key, name, _) in PLATFORMS {
            let items = rows(&catalog[key]);
            println!("{name} : {} titres", items.len());
            assert_eq!(items.len(), 10);
            assert!(items.iter().enumerate().all(|(i, m)| m["rank"] == i + 1));
        }
    }
}
