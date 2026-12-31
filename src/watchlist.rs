//! Universal Watchlist belongs to Plex Home, not the current media server.
//! Only reduced records and public poster URLs reach the UI.
use crate::{art, library::PAGE_SIZE, server};
use reqwest::{
    Method,
    blocking::{Client, RequestBuilder},
    header::ACCEPT,
};
use serde_json::{Value, json};
use std::{collections::HashSet, time::Duration};

mod people;

const DISCOVER: &str = "https://discover.provider.plex.tv";
const METADATA: &str = "https://metadata.provider.plex.tv";
const INVALID: &str = "Identifiant de Watchlist invalide.";
const UNREADABLE: &str = "Réponse de la Watchlist Plex illisible. Réessayez dans un instant.";
const INVALID_SEARCH: &str = "Réponse de Plex Discover illisible. Réessayez dans un instant.";

pub struct Watchlist {
    client: Client,
    device: String,
    token: String,
    #[cfg(test)]
    pub(crate) test_base: Option<String>,
}

// Only the canonical Plex Movie / TV Series GUID is a Discover identity.
// Neither a numeric PMS ratingKey nor an external agent ID is interchangeable.
fn parse(guid: &str) -> Option<(&'static str, &str)> {
    let (kind, key) = if let Some(key) = guid.strip_prefix("plex://movie/") {
        ("movie", key)
    } else {
        ("show", guid.strip_prefix("plex://show/")?)
    };
    (key.len() == 24 && key.bytes().all(|c| c.is_ascii_hexdigit())).then_some((kind, key))
}

pub(crate) fn kind(guid: &str) -> Option<&'static str> {
    parse(guid).map(|(kind, _)| kind)
}

fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

fn card(raw: &Value, listed: Option<bool>) -> Option<Value> {
    let media = raw["type"].as_str()?;
    let guid = if let Some(guid) = raw["guid"].as_str().filter(|s| !s.is_empty()) {
        guid.to_owned()
    } else {
        // Only a record from Discover may use its ratingKey directly.
        let key = raw["ratingKey"].as_str()?;
        format!("plex://{media}/{key}")
    };
    if kind(&guid)? != media {
        return None;
    }
    let title = raw["title"].as_str()?.trim();
    if title.is_empty() {
        return None;
    }
    let genres = raw["Genre"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| item["tag"].as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    let artwork = |field: &str, poster| {
        raw[field]
            .as_str()
            .into_iter()
            .chain(art::variants(raw, poster))
            .find_map(art::plex_poster)
    };
    Some(json!({
        "id":guid, "kind":media, "title":title, "inWatchlist":listed,
        "year":number(&raw["year"]), "summary":raw["summary"].as_str().unwrap_or_default(),
        "duration":number(&raw["duration"]), "genres":genres,
        "thumb":artwork("thumb", true),
        "art":artwork("art", false),
    }))
}

fn discover_card(raw: &Value) -> Option<Value> {
    let listed = raw["inWatchlist"]
        .as_bool()
        .or_else(|| number(&raw["watchlistedAt"]).map(|stamp| stamp > 0));
    card(raw, listed)
}

fn page(body: &Value, start: u32) -> Result<Value, String> {
    let root = body
        .get("MediaContainer")
        .filter(|c| c.is_object())
        .ok_or(UNREADABLE)?;
    let offset = number(&root["offset"]);
    let mut entries = ["Metadata", "Video", "Directory"]
        .into_iter()
        .flat_map(|key| root[key].as_array().into_iter().flatten());
    let len = entries.clone().count();
    if (len == 0 && number(&root["size"]) != Some(0) && !root["Metadata"].is_array())
        || offset.is_some_and(|o| o != u64::from(start))
    {
        return Err(UNREADABLE.into());
    }
    // Some providers ignore container headers and send the complete list.
    let local = offset.is_none() && len > PAGE_SIZE as usize;
    let skip = if local { start as usize } else { 0 };
    let count = len.saturating_sub(skip).min(PAGE_SIZE as usize);
    let end = u64::from(start) + count as u64;
    let total = number(&root["totalSize"]).or_else(|| local.then_some(len as u64));
    let more = total.map_or(count == PAGE_SIZE as usize, |size| end < size);
    let next = (count > 0 && more && end <= u64::from(u32::MAX - PAGE_SIZE)).then_some(end);
    let items = entries
        .by_ref()
        .skip(skip)
        .take(count)
        .filter_map(|raw| card(raw, Some(true)))
        .collect::<Vec<_>>();
    let mut result =
        json!({"total":total.unwrap_or(end),"next":next,"skipped":count - items.len()});
    result["items"] = Value::Array(items);
    Ok(result)
}

fn search_page(body: &Value, start: u32) -> Result<Value, String> {
    let root = &body["MediaContainer"];
    let groups = match root.get("SearchResults") {
        Some(Value::Array(groups)) => groups.as_slice(),
        None if number(&root["size"]) == Some(0) => &[],
        _ => return Err(INVALID_SEARCH.into()),
    };
    // The top-level size counts providers, not titles. Discover omits
    // SearchResult entirely for an empty external group.
    let entries = match groups.iter().find(|group| group["id"] == "external") {
        None => &[][..],
        Some(group) => match group.get("SearchResult") {
            Some(Value::Array(rows)) => rows.as_slice(),
            None if number(&group["size"]) == Some(0) => &[],
            _ => return Err(INVALID_SEARCH.into()),
        },
    };

    // Discover accepts a limit, not a server offset. Deduplicate across the
    // whole prefix before slicing so a repeated GUID cannot reappear later.
    let start = start as usize;
    let end = start.saturating_add(PAGE_SIZE as usize);
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for (index, row) in entries.iter().enumerate() {
        if let Some(item) = discover_card(&row["Metadata"])
            && let Some(guid) = item["id"].as_str()
            && seen.insert(guid.to_ascii_lowercase())
            && (start..end).contains(&index)
        {
            items.push(item);
        }
    }
    let next = (entries.len() > end).then_some(end);
    let mut result = json!({"total":seen.len(), "next":next});
    result["items"] = Value::Array(items);
    Ok(result)
}

fn membership(body: &Value, key: &str) -> Result<bool, String> {
    let root = &body["MediaContainer"];
    let state = [&root["UserState"], &root["Metadata"]]
        .into_iter()
        .find_map(|data| {
            if data.is_array() {
                data.get(0)
            } else {
                data.as_object().map(|_| data)
            }
        })
        .filter(|s| s.is_object() && s.get("ratingKey").is_none_or(|k| k == key))
        .ok_or(UNREADABLE)?;
    match &state["watchlistedAt"] {
        Value::Null => Ok(false),
        value => number(value)
            .map(|n| n > 0)
            .ok_or_else(|| UNREADABLE.into()),
    }
}

impl Watchlist {
    pub fn new(client: Client, device: String, token: String) -> Self {
        Self {
            client,
            device,
            token,
            #[cfg(test)]
            test_base: None,
        }
    }

    fn request(
        &self,
        method: Method,
        base: &'static str,
        path: &str,
    ) -> Result<RequestBuilder, String> {
        #[cfg(test)]
        let base = self.test_base.as_deref().unwrap_or(base);
        let request = self
            .client
            .request(method, format!("{base}{path}"))
            .header(ACCEPT, "application/json")
            .header("Accept-Language", "fr-FR,fr;q=0.9")
            .header("X-Plex-Language", "fr")
            .timeout(Duration::from_secs(12));
        server::with_token(server::headers(request, &self.device), &self.token)
    }

    pub fn page(&self, start: u32) -> Result<Value, String> {
        let req = self
            .request(Method::GET, DISCOVER, "/library/sections/watchlist/all")?
            .query(&[
                ("includeCollections", "1"),
                ("includeExternalMedia", "1"),
                ("sort", "watchlistedAt:desc"),
            ])
            .header("X-Plex-Container-Start", start)
            .header("X-Plex-Container-Size", PAGE_SIZE);
        page(&server::parse_json(server::checked(req.send())?)?, start)
    }

    pub fn search(&self, term: &str, start: u32) -> Result<Value, String> {
        let term = term.trim();
        if term.is_empty() {
            return Ok(json!({"items":[], "total":0, "next":null}));
        }
        let limit = start
            .checked_add(PAGE_SIZE + 1)
            .ok_or("Page de recherche invalide.")?
            .to_string();
        let req = self
            .request(Method::GET, DISCOVER, "/library/search")?
            .query(&[
                ("query", term),
                ("limit", &limit),
                ("searchTypes", "movies,tv"),
                ("searchProviders", "discover"),
                ("includeMetadata", "1"),
            ]);
        search_page(&server::parse_json(server::checked(req.send())?)?, start)
    }

    // A recommendation can identify a Plex title only through a matching
    // external GUID returned by Discover. A title or a year alone is ambiguous.
    pub(crate) fn match_recommendation(
        &self,
        kind: &str,
        imdb: &str,
        tmdb: &str,
    ) -> Result<Option<Value>, String> {
        let media_type = match kind {
            "movie" => "1",
            "show" => "2",
            _ => return Ok(None),
        };
        let imdb = imdb
            .strip_prefix("tt")
            .filter(|id| (7..=10).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()))
            .map(|_| format!("imdb://{imdb}"));
        let tmdb = ((1..=10).contains(&tmdb.len())
            && !tmdb.starts_with('0')
            && tmdb.bytes().all(|b| b.is_ascii_digit()))
        .then(|| format!("tmdb://{tmdb}"));
        for guid in imdb.iter().chain(&tmdb) {
            let reply = self
                .request(Method::GET, DISCOVER, "/library/metadata/matches")?
                .query(&[
                    ("type", media_type),
                    ("guid", guid.as_str()),
                    ("includeGuids", "1"),
                ])
                .timeout(Duration::from_secs(2))
                .send();
            if reply
                .as_ref()
                .is_ok_and(|r| r.status() == reqwest::StatusCode::NOT_FOUND)
            {
                continue;
            }
            let body = server::parse_json(server::checked(reply)?)?;
            let root = &body["MediaContainer"];
            let rows = match root.get("Metadata") {
                Some(Value::Array(rows)) => rows,
                None if number(&root["size"]) == Some(0) => continue,
                _ => return Err(INVALID_SEARCH.into()),
            };
            let mut found: Option<Value> = None;
            for raw in rows {
                if raw["type"] != kind {
                    continue;
                }
                let Some(ids) = raw["Guid"].as_array() else {
                    continue;
                };
                if !ids.iter().any(|id| id["id"] == *guid) {
                    continue;
                }
                // A contradictory second id or two different Plex entries
                // for this id require manual selection in the search results.
                if ids.iter().filter_map(|id| id["id"].as_str()).any(|id| {
                    (id.starts_with("imdb://") && imdb.as_ref().is_some_and(|s| s != id))
                        || (id.starts_with("tmdb://") && tmdb.as_ref().is_some_and(|s| s != id))
                }) {
                    return Ok(None);
                }
                let Some(item) = discover_card(raw) else {
                    continue;
                };
                if found
                    .as_ref()
                    .is_some_and(|other| other["id"] != item["id"])
                {
                    return Ok(None);
                }
                found = Some(item);
            }
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    // Load the full credits only when the profile opens a title.
    pub fn information(&self, guid: &str) -> Option<Value> {
        let (_, key) = parse(guid)?;
        let req = self
            .request(Method::GET, METADATA, &format!("/library/metadata/{key}"))
            .ok()?
            .query(&[("includeUserState", "1")])
            .timeout(Duration::from_secs(5));
        let root = server::read_json(req).ok()?;
        let raw = &root["MediaContainer"]["Metadata"][0];
        let mut info = discover_card(raw)?;
        if info["id"] != guid {
            return None;
        }
        crate::credits::enrich(&mut info, raw);
        Some(info)
    }

    pub fn contains(&self, guid: &str) -> Result<bool, String> {
        let (_, key) = parse(guid).ok_or(INVALID)?;
        let req = self
            .request(
                Method::GET,
                METADATA,
                &format!("/library/metadata/{key}/userState"),
            )?
            .timeout(Duration::from_secs(5));
        membership(&server::parse_json(server::checked(req.send())?)?, key)
    }

    pub fn set(&self, guid: &str, add: bool) -> Result<&'static str, String> {
        let (_, key) = parse(guid).ok_or(INVALID)?;
        let (path, message) = if add {
            (
                "/actions/addToWatchlist",
                "Titre ajouté à la Watchlist Plex.",
            )
        } else {
            (
                "/actions/removeFromWatchlist",
                "Titre retiré de la Watchlist Plex.",
            )
        };
        let req = self
            .request(Method::PUT, DISCOVER, path)?
            .query(&[("ratingKey", key)])
            .body("");
        server::checked(req.send())?;
        Ok(message)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };
    const KEY: &str = "5d7768ba1234567890abcdef";

    fn recommendation_fixture(
        replies: Vec<(&'static str, u16, Value)>,
    ) -> (Watchlist, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut list = Watchlist::new(server::client().unwrap(), "device".into(), "fixture".into());
        list.test_base = Some(format!("http://{}", listener.local_addr().unwrap()));
        let worker = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            for (query, status, response) in replies {
                let end = std::time::Instant::now() + Duration::from_secs(8);
                let mut socket = loop {
                    match listener.accept() {
                        Ok((socket, _)) => break socket,
                        Err(e)
                            if e.kind() == std::io::ErrorKind::WouldBlock
                                && std::time::Instant::now() < end =>
                        {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(e) => panic!("missing request: {query}, {e}"),
                    }
                };
                socket.set_nonblocking(false).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut headers = String::new();
                while !headers.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut headers).unwrap() > 0);
                }
                assert!(headers.starts_with(&format!(
                    "GET /library/metadata/matches?{query}&includeGuids=1 HTTP/1.1\r\n"
                )));
                assert!(
                    headers
                        .to_ascii_lowercase()
                        .contains("x-plex-token: fixture\r\n")
                );
                let body = response.to_string();
                write!(socket, "HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                crate::stream::finish(&socket);
            }
        });
        (list, worker)
    }

    #[test]
    fn recommendations_prefer_imdb_and_fall_back_to_tmdb_for_series() {
        let movie = json!({"title":"En mer","type":"movie","ratingKey":KEY,
            "Guid":[{"id":"imdb://tt1000001"}],"watchlistedAt":"12","key":"secret"});
        let show = json!({"title":"En mer","type":"show","guid":format!("plex://show/{KEY}"),
            "Guid":[{"id":"tmdb://321"}]});
        let series = json!({"MediaContainer":{"Metadata":[movie,show]}});
        let tmdb = "type=2&guid=tmdb%3A%2F%2F321";
        let (list, worker) = recommendation_fixture(vec![
            (
                "type=1&guid=imdb%3A%2F%2Ftt1000001",
                200,
                json!({"MediaContainer":{"Metadata":[movie]}}),
            ),
            ("type=2&guid=imdb%3A%2F%2Ftt1000002", 404, Value::Null),
            (tmdb, 200, series.clone()),
            (tmdb, 200, series),
        ]);
        let film = list
            .match_recommendation("movie", "tt1000001", "123")
            .unwrap()
            .unwrap();
        assert_eq!(film["id"], format!("plex://movie/{KEY}"));
        assert_eq!(film["inWatchlist"], true);
        assert!(!film.to_string().contains("secret"));
        for id in ["tt1000002", ""] {
            let item = list
                .match_recommendation("show", id, "321")
                .unwrap()
                .unwrap();
            assert_eq!(item["id"], format!("plex://show/{KEY}"));
            assert!(item["inWatchlist"].is_null());
        }
        worker.join().unwrap();
    }

    #[test]
    fn recommendations_reject_unverified_conflicting_and_ambiguous_matches() {
        let movie = json!({"title":"En mer","type":"movie","ratingKey":KEY,
            "Guid":[{"id":"imdb://tt1000001"}]});
        let mut other = movie.clone();
        other["ratingKey"] = "111111111111111111111111".into();
        let mut conflict = movie.clone();
        conflict["Guid"] = json!([{"id":"imdb://tt1000001"},{"id":"tmdb://444"}]);
        let query = "type=1&guid=imdb%3A%2F%2Ftt1000001";
        let (list, worker) = recommendation_fixture(vec![
            (
                query,
                200,
                json!({"MediaContainer":{"Metadata":[
                    {"title":"En mer","type":"movie","ratingKey":KEY},
                    {"title":"En mer","type":"show","ratingKey":KEY,"Guid":[{"id":"imdb://tt1000001"}]},
                    {"title":"En mer","type":"movie","ratingKey":KEY,"Guid":[{"id":"imdb://tt1000002"}]}
                ]}}),
            ),
            (
                query,
                200,
                json!({"MediaContainer":{"Metadata":[movie,other]}}),
            ),
            (
                query,
                200,
                json!({"MediaContainer":{"Metadata":[conflict]}}),
            ),
            (query, 403, Value::Null),
        ]);
        assert!(
            list.match_recommendation("episode", "tt1000001", "321")
                .unwrap()
                .is_none()
        );
        assert!(
            list.match_recommendation("movie", "tt1000001?x", "../321")
                .unwrap()
                .is_none()
        );
        for id in ["", "", "321"] {
            assert!(
                list.match_recommendation("movie", "tt1000001", id)
                    .unwrap()
                    .is_none()
            );
        }
        assert!(
            list.match_recommendation("movie", "tt1000001", "321")
                .is_err()
        );
        worker.join().unwrap();
    }

    #[test]
    fn discover_uses_separate_validated_poster_and_background_variants() {
        let raw = json!({"title":"En mer","type":"movie","ratingKey":KEY,
        "thumb":"https://bad.example/private.jpg",
        "Image":[
            {"type":"clearLogo","url":"https://metadata-static.plex.tv/logo.png"},
            {"type":"coverPoster","url":"/library/metadata/4/thumb"},
            {"type":"coverPoster","url":"https://metadata-static.plex.tv/cover.jpg"},
            {"type":"background","url":"https://image.tmdb.org/t/p/original/background.jpg"}
        ]});
        let card = discover_card(&raw).unwrap();
        assert_eq!(card["thumb"], "https://metadata-static.plex.tv/cover.jpg");
        assert_eq!(
            art::public_poster(card["art"].as_str().unwrap(), 3840).as_deref(),
            Some("https://image.tmdb.org/t/p/original/background.jpg")
        );
        assert!(!card.to_string().contains("private"));
    }

    #[test]
    fn discover_search_uses_profile_and_keeps_distinct_external_titles() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut list = Watchlist::new(server::client().unwrap(), "device".into(), "fixture".into());
        list.test_base = Some(format!("http://{}", listener.local_addr().unwrap()));
        assert_eq!(list.search("  ", 0).unwrap()["total"], 0);
        assert!(list.search("A", u32::MAX).is_err());
        let worker = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&socket);
            let mut headers = String::new();
            while !headers.ends_with("\r\n\r\n") {
                assert!(reader.read_line(&mut headers).unwrap() > 0);
            }
            assert_eq!(
                headers.lines().next().unwrap(),
                concat!(
                    "GET /library/search?query=%C3%89t%C3%A9+%26+mer&limit=49",
                    "&searchTypes=movies%2Ctv&searchProviders=discover&includeMetadata=1 HTTP/1.1"
                )
            );
            let headers = headers.to_ascii_lowercase();
            assert!(headers.contains("x-plex-token: fixture\r\n"));
            assert!(headers.contains("x-plex-language: fr\r\n"));
            let movie = json!({"Metadata":{
                "guid":format!("plex://movie/{KEY}"), "type":"movie", "title":"En mer",
                "year":"2024", "thumb":"https://image.tmdb.org/t/p/original/poster.jpg",
                "art":"http://127.0.0.1/secret.jpg", "key":"/library/metadata/secret"
            }});
            let body = json!({"MediaContainer":{"size":2,"SearchResults":[
                {"id":"local","SearchResult":[{"Metadata":{
                    "type":"movie","title":"Local","ratingKey":"111111111111111111111111"
                }}]},
                {"id":"external","SearchResult":[movie,movie,
                    {"Metadata":{"title":"En mer","type":"show","ratingKey":KEY,"watchlistedAt":"123"}},
                    {"Metadata":{"title":"Test","type":"episode","ratingKey":KEY}},
                    {"Metadata":{"title":"Test","type":"movie","ratingKey":"42"}}
                ]}
            ]}}).to_string();
            write!(socket, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            crate::stream::finish(&socket);
        });
        let page = list.search(" Été & mer ", 0).unwrap();
        worker.join().unwrap();
        assert_eq!(page["total"], 2);
        assert!(page["next"].is_null());
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["id"], format!("plex://movie/{KEY}"));
        assert_eq!(items[0]["year"], 2024);
        assert!(items[0]["inWatchlist"].is_null());
        assert_eq!(
            items[0]["thumb"],
            "https://image.tmdb.org/t/p/w500/poster.jpg"
        );
        assert!(!page.to_string().contains("secret"));
        assert_eq!(items[1]["id"], format!("plex://show/{KEY}"));
        assert_eq!(items[1]["inWatchlist"], true);
    }

    #[test]
    fn discover_pagination_skips_duplicates_across_pages_and_distinguishes_bad_replies() {
        let mut rows = (0..PAGE_SIZE)
            .map(|n| {
                json!({"Metadata":{
                    "type":"movie","title":"En mer","ratingKey":format!("{n:024x}")
                }})
            })
            .collect::<Vec<_>>();
        rows.push(rows[0].clone());
        rows.push(json!({"Metadata":{
            "type":"show","title":"En mer","ratingKey":KEY,"watchlistedAt":0
        }}));
        let body = json!({"MediaContainer":{"size":1,"SearchResults":[
            {"id":"external","SearchResult":rows}
        ]}});
        let first = search_page(&body, 0).unwrap();
        assert_eq!(first["items"].as_array().unwrap().len(), PAGE_SIZE as usize);
        assert_eq!(first["next"], PAGE_SIZE);
        let last = search_page(&body, PAGE_SIZE).unwrap();
        assert_eq!(last["total"], PAGE_SIZE + 1);
        assert!(last["next"].is_null());
        assert_eq!(last["items"].as_array().unwrap().len(), 1);
        assert_eq!(last["items"][0]["inWatchlist"], false);
        let empty =
            json!({"MediaContainer":{"size":1,"SearchResults":[{"id":"external","size":0}]}});
        assert_eq!(search_page(&empty, 0).unwrap()["total"], 0);
        assert!(search_page(&json!({"MediaContainer":{}}), 0).is_err());
        assert!(
            search_page(
                &json!({"MediaContainer":{"SearchResults":[
                    {"id":"external","size":2}
                ]}}),
                0
            )
            .is_err()
        );
    }

    #[test]
    fn watchlist_paging_counts_raw_entries_and_keeps_external_titles() {
        let show = json!({"title":"En mer","type":"show","ratingKey":KEY,"year":"2023"});
        let film = json!({"title":"Le port","type":"movie","guid":format!("plex://movie/{KEY}")});
        let result = page(
            &json!({"MediaContainer":{"offset":"48","totalSize":"61","Metadata":[
                show, {"type":"episode","title":"Escale","ratingKey":KEY}, film
            ]}}),
            48,
        )
        .unwrap();
        assert_eq!(result["next"], 51);
        assert_eq!(result["total"], 61);
        assert_eq!(result["skipped"], 1);
        assert_eq!(result["items"][0]["id"], format!("plex://show/{KEY}"));
        assert_eq!(result["items"][0]["year"], 2023);
        assert_eq!(result["items"][1]["kind"], "movie");
        let full = json!({"MediaContainer":{"Metadata":vec![show;53]}});
        assert_eq!(page(&full, 0).unwrap()["next"], 48);
        let last = page(&full, 48).unwrap();
        assert_eq!(last["items"].as_array().unwrap().len(), 5);
        assert!(last["next"].is_null());
        assert!(page(&json!({"MediaContainer":{"offset":0,"size":0}}), 48).is_err());
        assert!(page(&json!({"MediaContainer":{}}), 0).is_err());
    }

    #[test]
    fn watchlist_rejects_foreign_ids_and_ambiguous_status() {
        for bad in [
            "12",
            "plex://show/12",
            "plex://movie/../12",
            "plex://episode/5d7768ba1234567890abcdef",
            "plex://movie/5d7768ba1234567890abcdef?X-Plex-Token=value",
        ] {
            assert!(kind(bad).is_none());
            assert!(
                card(
                    &json!({"type":"movie","guid":bad,"title":"Test","ratingKey":KEY}),
                    Some(true)
                )
                .is_none()
            );
        }
        assert!(membership(&json!({"MediaContainer":{"UserState":[]}}), KEY).is_err());
        assert!(
            membership(
                &json!({"MediaContainer":{"UserState":[{"ratingKey":"wrong","watchlistedAt":45}]}}),
                KEY
            )
            .is_err()
        );
        assert!(
            !membership(
                &json!({"MediaContainer":{"UserState":[{"watchlistedAt":"0"}]}}),
                KEY
            )
            .unwrap()
        );
    }
}
