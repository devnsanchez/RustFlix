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
    Some(json!({
        "id":guid, "kind":media, "title":title, "inWatchlist":listed,
        "year":number(&raw["year"]), "summary":raw["summary"].as_str().unwrap_or_default(),
        "duration":number(&raw["duration"]), "genres":genres,
        "thumb":raw["thumb"].as_str().and_then(art::plex_poster),
        "art":raw["art"].as_str().and_then(art::plex_poster),
    }))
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
        let raw = &row["Metadata"];
        let listed = raw["inWatchlist"]
            .as_bool()
            .or_else(|| number(&raw["watchlistedAt"]).map(|stamp| stamp > 0));
        if let Some(item) = card(raw, listed)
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

    // Search often returns just a year and artwork. Fetch the synopsis only
    // when the profile opens a result and keep raw account data off the UI.
    pub fn information(&self, guid: &str) -> Option<Value> {
        let (_, key) = parse(guid)?;
        let req = self
            .request(Method::GET, METADATA, &format!("/library/metadata/{key}"))
            .ok()?
            .query(&[("includeUserState", "1")])
            .timeout(Duration::from_secs(5));
        let root = server::read_json(req).ok()?;
        let raw = &root["MediaContainer"]["Metadata"][0];
        let listed = raw["inWatchlist"]
            .as_bool()
            .or_else(|| number(&raw["watchlistedAt"]).map(|stamp| stamp > 0));
        let info = card(raw, listed)?;
        (info["id"] == guid).then_some(info)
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
