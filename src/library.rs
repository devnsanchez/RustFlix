//! Plex library queries. Only display fields cross the UI boundary.
use crate::server::Server;
use serde_json::{Value, json};
use std::collections::HashSet;

mod filmography;
pub(crate) use filmography::filmography;

// Some PMS versions return a local tag on a title and only expose the
// corresponding global key on the single-person endpoint.
pub(crate) fn person_key(s: &Server, person: &Value) -> Option<String> {
    let id = checked(text(&person["id"])).ok()?;
    let body = s.get(&format!("/library/people/{id}"), &[], 0, 0).ok()?;
    let [tag] = rows(&container(&body).ok()?["Directory"]) else {
        return None;
    };
    if number(&tag["id"])? != id.parse::<u64>().ok()?
        || !text(&tag["tag"])
            .trim()
            .eq_ignore_ascii_case(text(&person["name"]).trim())
    {
        return None;
    }
    crate::credits::person_key(tag).map(str::to_owned)
}

pub const PAGE_SIZE: u32 = 48;

fn rows(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or_default()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| text(v).parse().ok())
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.len() <= 20 && s.bytes().all(|c| c.is_ascii_digit())
}

pub(crate) fn checked(id: &str) -> Result<&str, String> {
    (digits(id) && id.parse::<u64>().is_ok())
        .then_some(id)
        .ok_or_else(|| "Identifiant Plex incorrect.".into())
}

fn container(body: &Value) -> Result<&Value, String> {
    body.get("MediaContainer")
        .filter(|v| v.is_object())
        .ok_or_else(|| "Réponse inattendue du serveur Plex.".into())
}

fn media_sections(root: &Value) -> Value {
    let entries = rows(&root["Directory"]).iter().filter_map(|v| {
        let kind = text(&v["type"]);
        if !matches!(kind, "movie" | "show" | "artist" | "photo") {
            return None;
        }
        let id = number(&v["key"])?.to_string();
        Some(json!({"id":id, "kind":kind, "title":text(&v["title"])}))
    });
    Value::Array(entries.collect())
}

pub fn sections(s: &Server) -> Result<Value, String> {
    let body = s
        .get("/library/sections", &[], 0, 0)
        .or_else(|_| s.get("/library/sections/all", &[], 0, 0))?;
    Ok(media_sections(container(&body)?))
}

fn path_only(v: &Value) -> &str {
    text(v).split(['?', '#']).next().unwrap_or_default()
}

pub fn valid_image_path(path: &str) -> bool {
    let (rest, composite) = if let Some(rest) = path.strip_prefix("/library/metadata/") {
        (rest, false)
    } else if let Some(rest) = path
        .strip_prefix("/playlists/")
        .or_else(|| path.strip_prefix("/library/collections/"))
    {
        (rest, true)
    } else {
        return false;
    };
    let mut fields = rest.split('/');
    fields.next().is_some_and(digits)
        && matches!(
            (composite, fields.next()),
            (true, Some("composite")) | (false, Some("thumb" | "art"))
        )
        && fields.next().is_none_or(digits)
        && fields.next().is_none()
}

fn image<'a>(v: &'a Value, fields: &[&str]) -> &'a str {
    fields
        .iter()
        .map(|&name| path_only(&v[name]))
        .find(|path| valid_image_path(path))
        .unwrap_or_default()
}

fn title_image<'a>(v: &'a Value, fields: &[&str], poster: bool) -> &'a str {
    let path = image(v, fields);
    if !path.is_empty() {
        return path;
    }
    crate::art::variants(v, poster)
        .filter_map(|url| url.split(['?', '#']).next())
        .find(|path| valid_image_path(path))
        .unwrap_or_default()
}

pub fn valid_part_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/library/parts/") else {
        return false;
    };
    let mut fields = rest.split('/');
    if !fields.next().is_some_and(digits) {
        return false;
    }
    let field = fields.next().unwrap_or_default();
    let name = if digits(field) {
        fields.next().unwrap_or_default()
    } else {
        field
    };
    fields.next().is_none()
        && name.strip_prefix("file.").is_some_and(|ext| {
            (1..=16).contains(&ext.len()) && ext.bytes().all(|c| c.is_ascii_alphanumeric())
        })
}

fn quality(media: &Value) -> String {
    let resolution = &media["videoResolution"];
    match text(resolution).to_ascii_lowercase().as_str() {
        "4k" | "2160p" => "4K".into(),
        "8k" | "4320p" => "8K".into(),
        "sd" => "SD".into(),
        other => match number(resolution)
            .or_else(|| other.strip_suffix('p')?.parse().ok())
            .or_else(|| number(&media["height"]))
        {
            Some(2160) => "4K".into(),
            Some(4320) => "8K".into(),
            Some(h @ 1..=16_384) => format!("{h}p"),
            _ => String::new(),
        },
    }
}

fn record_id(v: &Value) -> Option<u64> {
    // Older search hubs may identify shows only by their child-list key.
    if let Some(key) = v.get("ratingKey") {
        return number(key);
    }
    let key = path_only(&v["key"]);
    let id = if let Some(tail) = key.strip_prefix("/library/metadata/") {
        tail.strip_suffix("/children").unwrap_or(tail)
    } else {
        key.strip_prefix("/playlists/")
            .or_else(|| key.strip_prefix("/library/collections/"))?
            .strip_suffix("/items")?
    };
    checked(id).ok()?.parse().ok()
}

fn relative_number(rating_key: &Value, key: &Value) -> Option<u64> {
    // Some hubs supply a metadata path instead of a numeric parentRatingKey.
    // Only the identifier can leave this function, never the path or its query.
    number(rating_key).or_else(|| {
        let path = path_only(key).strip_prefix("/library/metadata/")?;
        checked(path.strip_suffix("/children").unwrap_or(path))
            .ok()?
            .parse()
            .ok()
    })
}

fn relative_id(rating_key: &Value, key: &Value) -> Option<String> {
    relative_number(rating_key, key).map(|id| id.to_string())
}

fn supported(v: &Value) -> bool {
    match text(&v["type"]) {
        "movie" | "show" | "season" | "episode" | "artist" | "album" | "track" | "collection"
        | "photo" | "photoalbum" => true,
        "playlist" => matches!(text(&v["playlistType"]), "audio" | "video"),
        _ => false,
    }
}

fn audio_quality(media: &Value) -> String {
    ["audioCodec", "container"]
        .iter()
        .map(|&field| text(&media[field]))
        .find(|codec| {
            (1..=16).contains(&codec.len())
                && codec
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-' | b'.' | b'+'))
        })
        .unwrap_or_default()
        .to_ascii_uppercase()
}

// Plex tracks the entire show, never an individual episode or season.
fn watchlist_guid(v: &Value) -> Option<&str> {
    let (expected, field) = match text(&v["type"]) {
        kind @ ("movie" | "show") => (kind, "guid"),
        "episode" => ("show", "grandparentGuid"),
        "season" => ("show", "parentGuid"),
        _ => return None,
    };
    let guid = text(&v[field]);
    (crate::watchlist::kind(guid) == Some(expected)).then_some(guid)
}

fn item(v: &Value) -> Option<Value> {
    if !supported(v) {
        return None;
    }
    let id = record_id(v)?.to_string();
    let kind = text(&v["type"]);
    let (show, season, episode) = match kind {
        "season" => (text(&v["parentTitle"]), number(&v["index"]), None),
        "episode" => (
            text(&v["grandparentTitle"]),
            number(&v["parentIndex"]),
            number(&v["index"]),
        ),
        "album" => (text(&v["parentTitle"]), None, None),
        "track" => {
            let artist = ["originalTitle", "grandparentTitle", "parentTitle"]
                .iter()
                .map(|&key| text(&v[key]))
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            (artist, None, None)
        }
        "playlist" if v["playlistType"] == "audio" => ("Audio", None, None),
        "playlist" => ("Vidéo", None, None),
        _ => ("", None, None),
    };
    let thumb = if kind == "episode" {
        image(v, &["grandparentThumb", "parentThumb", "thumb"])
    } else {
        title_image(
            v,
            &["thumb", "composite", "parentThumb", "grandparentThumb"],
            true,
        )
    };
    let art = if kind == "photo" {
        let path = path_only(&v["Media"][0]["Part"][0]["key"]);
        if valid_part_path(path) { path } else { thumb }
    } else if kind == "episode" {
        image(v, &["art", "grandparentArt", "parentArt", "thumb"])
    } else {
        title_image(v, &["art", "parentArt", "grandparentArt"], false)
    };
    let genres = rows(&v["Genre"])
        .iter()
        .filter_map(|g| g["tag"].as_str())
        .collect::<Vec<_>>()
        .join(" · ");
    let rating = [&v["audienceRating"], &v["rating"]]
        .into_iter()
        .filter_map(|n| n.as_f64().or_else(|| text(n).parse().ok()))
        .find(|n| (0.0..=10.0).contains(n))
        .unwrap_or(0.0);
    let watched = if let Some(count) = number(&v["leafCount"]) {
        count > 0 && number(&v["viewedLeafCount"]) == Some(count)
    } else {
        number(&v["viewCount"]).is_some_and(|n| n > 0)
    };
    let media = &v["Media"][0];
    let quality = if kind == "track" {
        audio_quality(media)
    } else {
        quality(media)
    };
    let kind = if kind == "photo"
        && (text(&v["key"]).ends_with("/children")
            || v["leafCount"].is_number() && v["Media"].is_null())
    {
        "photoalbum"
    } else {
        kind
    };
    let mut entry = json!({
        "userRating":v["userRating"].as_f64(),
        "playlistItem":number(&v["playlistItemID"]).map(|n|n.to_string()),
        "smart":v["smart"]==true || number(&v["smart"])==Some(1),
        "id":id, "kind":kind, "title":text(&v["title"]), "year":number(&v["year"]),
        "summary":text(&v["summary"]), "thumb":thumb, "art":art,
        "duration":number(&v["duration"]).or_else(|| number(&media["duration"])).unwrap_or(0),
        "offset":number(&v["viewOffset"]).unwrap_or(0), "watched":watched,
        "show":show, "season":season, "episode":episode, "genres":genres,
        "quality":quality, "rating":rating,
    });
    if let Some(guid) = watchlist_guid(v) {
        entry["watchlistGuid"] = guid.into();
    }
    if kind == "episode" {
        entry["seasonId"] = relative_id(&v["parentRatingKey"], &v["parentKey"]).into();
        entry["showId"] = relative_id(&v["grandparentRatingKey"], &v["grandparentKey"]).into();
        entry["still"] = image(v, &["thumb"]).into();
    } else if kind == "season" {
        entry["showId"] = relative_id(&v["parentRatingKey"], &v["parentKey"]).into();
    }
    Some(entry)
}

fn records(root: &Value) -> impl Iterator<Item = &Value> {
    [
        "Metadata",
        "Directory",
        "Video",
        "Track",
        "Playlist",
        "Photo",
    ]
    .into_iter()
    .flat_map(|key| rows(&root[key]))
}

fn page_result(items: Vec<Value>, total: u64, next: Option<u64>) -> Value {
    // Move the page into the result without serializing the entire array a second time.
    let mut result = json!({"total":total, "next":next});
    result["items"] = Value::Array(items);
    result
}

fn window<'a>(entries: impl Iterator<Item = &'a Value>, start: u32, limit: usize) -> Value {
    let mut seen = HashSet::new();
    let mut total = 0;
    let mut items = Vec::new();
    // A search response can contain many hubs. Only expand the requested page.
    for v in entries
        .filter(|v| supported(v) && record_id(v).is_some_and(|id| seen.insert(id)))
        .take(limit)
    {
        if total >= u64::from(start)
            && items.len() < PAGE_SIZE as usize
            && let Some(entry) = item(v)
        {
            items.push(entry);
        }
        total += 1;
    }
    let end = u64::from(start) + items.len() as u64;
    page_result(items, total, (end < total).then_some(end))
}

fn hubs(root: &Value, resume: bool, start: u32) -> Value {
    let entries = rows(&root["Hub"]).iter().filter(|hub| {
        !resume
            || text(&hub["hubIdentifier"])
                .to_ascii_lowercase()
                .contains("continue")
            || rows(&root["Hub"]).len() == 1
    });
    let items = records(root)
        .chain(entries.flat_map(records))
        .filter(|v| !resume || matches!(text(&v["type"]), "movie" | "episode"));
    window(items, start, usize::MAX)
}

fn ordered(root: &Value) -> Vec<&Value> {
    let mut entries: Vec<_> = records(root).collect();
    entries.sort_by_key(|v| std::cmp::Reverse(number(&v["addedAt"])));
    entries
}

fn recent_movies(s: &Server, start: u32) -> Result<Value, String> {
    let body = s
        .get(
            "/library/all",
            &[("type", "1"), ("sort", "addedAt:desc")],
            start,
            PAGE_SIZE,
        )
        .or_else(|_| {
            s.get(
                "/hubs/home/recentlyAdded",
                &[("type", "1")],
                start,
                PAGE_SIZE,
            )
        })?;
    let root = container(&body)?;
    let mut page = paged(root, start);
    if let Some(items) = page["items"].as_array_mut() {
        items.retain(|v| v["kind"] == "movie");
    }
    Ok(page)
}

// An episode's release date and its parent show's creation date are unrelated
// to the last import. Read episodes in import order and keep the first one for
// each Plex show ID. A title alone would merge remakes and distinct libraries.
fn show_key(v: &Value) -> Option<u64> {
    match text(&v["type"]) {
        "episode" => relative_number(&v["grandparentRatingKey"], &v["grandparentKey"]),
        // Plex's legacy "Recently Added TV" hub may collapse whole seasons.
        "season" => relative_number(&v["parentRatingKey"], &v["parentKey"]),
        "show" => record_id(v),
        _ => None,
    }
}

fn show_card(v: &Value, id: &str) -> Value {
    let (title, thumb, art, year) = match text(&v["type"]) {
        "episode" => (
            "grandparentTitle",
            "grandparentThumb",
            "grandparentArt",
            "grandparentYear",
        ),
        "season" => ("parentTitle", "parentThumb", "parentArt", "parentYear"),
        _ => ("title", "thumb", "art", "year"),
    };
    let path = |field, kind| {
        let candidate = image(v, &[field]);
        if candidate.is_empty() {
            format!("/library/metadata/{id}/{kind}")
        } else {
            candidate.to_owned()
        }
    };
    let title = text(&v[title]).trim();
    json!({
        "kind":"show", "id":id, "showId":id,
        "title":if title.is_empty() { format!("Série {id}") } else { title.to_owned() },
        "thumb":path(thumb, "thumb"), "art":path(art, "art"), "year":number(&v[year]),
        "addedAt":number(&v["addedAt"])
    })
}

// A batch contains just parent identities and artwork, never one metadata
// request per episode or per show. Keep at most one raw batch and one page of
// cards. Only "Tout voir" may read past the short home preview.
const EPISODE_BATCH: u32 = 256;
const EPISODE_FIELDS: &str = "type,ratingKey,addedAt,grandparentRatingKey,grandparentKey,grandparentTitle,grandparentThumb,grandparentArt,grandparentYear";

fn recent_shows(
    s: &Server,
    start: u32,
    preview: bool,
    current: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let limit = if preview { 8 } else { PAGE_SIZE as usize };
    let max_batches = if preview { 2 } else { 128 };
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    let mut raw = 0;
    let mut previous = None;
    let mut legacy = false;
    for batch in 0..max_batches {
        if !current() {
            return Err("Navigation annulée.".into());
        }
        let hub = || {
            s.get(
                "/hubs/home/recentlyAdded",
                &[("type", "2")],
                raw,
                EPISODE_BATCH,
            )
        };
        let body = if legacy {
            hub()?
        } else {
            s.get(
                "/library/all",
                &[
                    ("type", "4"),
                    ("sort", "addedAt:desc"),
                    ("includeFields", EPISODE_FIELDS),
                    ("excludeElements", "Media"),
                ],
                raw,
                EPISODE_BATCH,
            )
            .or_else(|error| {
                if batch != 0 || !current() {
                    return Err(error);
                }
                legacy = true;
                hub()
            })?
        };
        let root = container(&body)?;
        let offset = number(&root["offset"]);
        let entries = ordered(root);
        let count = entries.len() as u32;
        if count == 0 || offset.is_some_and(|p| p != u64::from(raw)) {
            break;
        }
        let bounds = entries
            .first()
            .and_then(|first| Some((record_id(first)?, record_id(entries.last()?)?)));
        if previous.is_some() && previous == bounds {
            break; // Server ignored the raw offset.
        }
        previous = bounds;
        for v in entries {
            let Some(id) = show_key(v) else { continue };
            if seen.insert(id) && seen.len() > start as usize && items.len() < limit {
                items.push(show_card(v, &id.to_string()));
            }
        }
        // Replay only the ID prefix when paging. A raw offset would let an
        // older season of a previously listed show appear on the next page.
        raw = raw.saturating_add(count);
        let more = number(&root["totalSize"])
            .map_or(offset.is_some() && count == EPISODE_BATCH, |total| {
                u64::from(raw) < total
            });
        if !more || seen.len() > start as usize + limit || (preview && items.len() == limit) {
            break;
        }
    }
    let total = seen.len() as u64;
    let end = u64::from(start) + items.len() as u64;
    Ok(page_result(items, total, (end < total).then_some(end)))
}

fn paged(root: &Value, start: u32) -> Value {
    // Plex counts every raw record, including unsupported media filtered out here.
    let received = records(root).count() as u64;
    let offset = number(&root["offset"]);
    let local = received > u64::from(PAGE_SIZE) && offset.is_none();
    let skip = if local { start as usize } else { 0 };
    let count = received
        .saturating_sub(skip as u64)
        .min(u64::from(PAGE_SIZE));
    let end = u64::from(start) + count;
    let total = number(&root["totalSize"]).or_else(|| local.then_some(received));
    let more = match total {
        Some(size) => end < size,
        None => offset == Some(u64::from(start)) && count == u64::from(PAGE_SIZE),
    };
    let items = records(root)
        .skip(skip)
        .take(count as usize)
        .filter_map(item)
        .collect();
    page_result(
        items,
        total.unwrap_or(end),
        (count > 0 && more).then_some(end),
    )
}

// A season is one scrollable list. Keep the network requests paginated and
// discard raw metadata (including media/part arrays) after each response.
fn season(s: &Server, id: &str, current: &dyn Fn() -> bool) -> Result<Value, String> {
    let path = format!("/library/metadata/{}/children", checked(id)?);
    season_pages(id, |start, size| {
        if !current() {
            return Err("Navigation annulée.".into());
        }
        s.get(&path, &[], start, size)
    })
}

fn season_pages(
    id: &str,
    mut fetch: impl FnMut(u32, u32) -> Result<Value, String>,
) -> Result<Value, String> {
    const INCOMPLETE: &str = "Plex n’a pas renvoyé la saison complète. Réessayez dans un instant.";
    let mut episodes = Vec::new();
    let mut seen = HashSet::new();
    let mut start = 0;
    let mut total = None;
    let mut size = PAGE_SIZE;
    let mut max_size = PAGE_SIZE * 4;
    // Bound a broken server that advertises a different, endless page each time.
    const MAX_PAGES: usize = 256;
    const MAX_ROWS: u32 = PAGE_SIZE * MAX_PAGES as u32;
    for batch in 1..=MAX_PAGES {
        let body = match fetch(start, size) {
            // A large response may exceed the JSON budget. Keep the same offset
            // and use regular pages for the rest. Never retry an access error.
            Err(error) if size > PAGE_SIZE && error == crate::server::INVALID_JSON => {
                max_size = PAGE_SIZE;
                size = PAGE_SIZE;
                fetch(start, size)?
            }
            response => response?,
        };
        let root = container(&body)?;
        let count = records(root).count() as u32;
        // Some servers only report the total on the first page.
        total = number(&root["totalSize"]).or(total);
        if count == 0 {
            if total.is_some_and(|size| u64::from(start) < size) {
                return Err(INCOMPLETE.into());
            }
            break;
        }
        let offset = number(&root["offset"]);
        if offset.is_some_and(|offset| offset != u64::from(start)) {
            return Err(INCOMPLETE.into());
        }
        let before = seen.len();
        for raw in records(root) {
            let Some(key) = record_id(raw) else { continue };
            if text(&raw["type"]) != "episode" || seen.contains(&key) {
                continue;
            }
            let Some(mut episode) = item(raw) else {
                continue;
            };
            if episode["seasonId"]
                .as_str()
                .is_some_and(|parent| parent != id)
            {
                continue;
            }
            seen.insert(key);
            episode["seasonId"] = id.into();
            if episode["showId"].is_null() {
                episode["showId"] =
                    relative_id(&root["grandparentRatingKey"], &root["grandparentKey"]).into();
            }
            if episode["season"].is_null() {
                episode["season"] = number(&root["parentIndex"]).into();
            }
            if text(&episode["show"]).is_empty() {
                episode["show"] = text(&root["grandparentTitle"]).into();
            }
            episodes.push(episode);
        }
        // A legacy server can return the entire season or ignore start.
        // Deduplicate overlaps without losing the raw Plex offset.
        start = start.saturating_add(count);
        let more = total.map_or(count == PAGE_SIZE && offset.is_some(), |size| {
            u64::from(start) < size
        });
        if !more {
            break;
        }
        if batch == MAX_PAGES || start >= MAX_ROWS || (batch > 1 && seen.len() == before) {
            // A partial season must not cause the queue to jump to a later season.
            return Err(INCOMPLETE.into());
        }
        // Increase the batch only for a server that honours pagination.
        // A smaller reply may be a server-side cap. Always follow the raw count.
        if count != size || offset.is_none() {
            max_size = PAGE_SIZE;
        }
        if let Some(total) = total {
            let remaining = total.saturating_sub(u64::from(start));
            size = remaining.clamp(u64::from(PAGE_SIZE), u64::from(max_size)) as u32;
        }
    }
    episodes.sort_by_key(|e| number(&e["episode"]).unwrap_or(u64::MAX));
    let total = episodes.len() as u64;
    Ok(page_result(episodes, total, None))
}

fn section_query(term: &str) -> Result<&'static [(&'static str, &'static str)], String> {
    match term {
        "" => Ok(&[]),
        "recent" => Ok(&[("sort", "addedAt:desc")]),
        "unwatched" => Ok(&[("unwatched", "1")]),
        "rating" => Ok(&[("sort", "rating:desc")]),
        "title" => Ok(&[("sort", "titleSort")]),
        _ => Err("Tri de bibliothèque inconnu.".into()),
    }
}

pub fn page(s: &Server, mode: &str, id: &str, term: &str, start: u32) -> Result<Value, String> {
    page_while(s, mode, id, term, start, &|| true)
}

pub(crate) fn page_while(
    s: &Server,
    mode: &str,
    id: &str,
    term: &str,
    start: u32,
    current: &dyn Fn() -> bool,
) -> Result<Value, String> {
    let path = match mode {
        "recent" | "recent-movies" => return recent_movies(s, start),
        "recent-shows" | "recent-shows-preview" => {
            return recent_shows(s, start, mode == "recent-shows-preview", current);
        }
        "season" => return season(s, id, current),
        "resume" => {
            let body = s
                .get("/hubs/continueWatching", &[("count", "48")], 0, 0)
                .or_else(|_| s.get("/library/onDeck", &[], 0, PAGE_SIZE))?;
            return Ok(hubs(container(&body)?, true, start));
        }
        "search" => {
            let term = term.trim();
            if term.is_empty() {
                return Ok(page_result(Vec::new(), 0, None));
            }
            let body = s.get("/hubs/search", &[("query", term), ("limit", "48")], 0, 0)?;
            return Ok(hubs(container(&body)?, false, start));
        }
        "section" => format!("/library/sections/{}/all", checked(id)?),
        "children" => format!("/library/metadata/{}/children", checked(id)?),
        "playlists" => "/playlists".into(),
        "playlist" => format!("/playlists/{}/items", checked(id)?),
        "collections" => format!("/library/sections/{}/collections", checked(id)?),
        "collection" => format!("/library/collections/{}/items", checked(id)?),
        _ => return Err("Vue de la bibliothèque inconnue.".into()),
    };
    let query = match mode {
        "section" => section_query(term)?,
        "playlists" => &[("type", "15")],
        _ => &[],
    };
    let body = s.get(&path, query, start, PAGE_SIZE)?;
    let root = container(&body)?;
    let mut result = paged(root, start);
    if mode == "children" {
        let parent = text(&root["parentGuid"]);
        if crate::watchlist::kind(parent) == Some("show") {
            result["watchlistGuid"] = parent.into();
        } else if let Some(season) = rows(&result["items"]).iter().find(|row| {
            row["kind"] == "season"
                && row["showId"].as_str().is_none_or(|show| show == id)
                && row["watchlistGuid"].is_string()
        }) {
            result["watchlistGuid"] = season["watchlistGuid"].clone();
        }
    }
    Ok(result)
}

// Discover's GUID and the selected server's numeric ratingKey are distinct.
// Check the reply as well, since older servers can ignore query filters.
pub(crate) fn resolve_watchlist(s: &Server, guid: &str) -> Result<Option<Value>, String> {
    let kind = crate::watchlist::kind(guid).ok_or("Identifiant de Watchlist invalide.")?;
    let media_type = if kind == "movie" { "1" } else { "2" };
    let body = s.get(
        "/library/all",
        &[("type", media_type), ("guid", guid)],
        0,
        PAGE_SIZE,
    )?;
    Ok(records(container(&body)?)
        .filter(|v| v["type"] == kind && v["guid"] == guid)
        .find_map(item))
}

fn metadata<T>(
    s: &Server,
    id: &str,
    extract: impl FnOnce(&Value) -> Result<T, String>,
) -> Result<T, String> {
    let path = format!("/library/metadata/{}", checked(id)?);
    let body = s.get(&path, &[], 0, 0)?;
    let key = id.parse().ok();
    let row = records(container(&body)?).find(|v| record_id(v) == key);
    extract(row.ok_or("Ce média est introuvable sur le serveur.")?)
}

pub fn details(s: &Server, id: &str) -> Result<Value, String> {
    metadata(s, id, |v| {
        let mut detail = item(v).ok_or("Ce type de média n’est pas pris en charge.")?;
        // Do not inspect part/track lists for all 48 items while scrolling.
        detail["versions"] = crate::media::describe(v);
        crate::credits::enrich(&mut detail, v);
        Ok(detail)
    })
}

fn part_key(v: &Value) -> Result<String, String> {
    if !matches!(text(&v["type"]), "movie" | "episode" | "track") {
        return Err("Choisis un film, un épisode ou un morceau à lire.".into());
    }
    let mut multipart = false;
    for media in rows(&v["Media"]) {
        let parts = rows(&media["Part"]);
        if parts.len() > 1 {
            multipart = true;
            continue;
        }
        if let [part] = parts {
            let path = path_only(&part["key"]);
            if valid_part_path(path) {
                return Ok(path.to_owned());
            }
        }
    }
    if multipart {
        Err("La lecture des médias répartis sur plusieurs fichiers n’est pas disponible.".into())
    } else {
        Err("Aucun fichier lisible n’est disponible sur le serveur.".into())
    }
}

pub fn part(s: &Server, id: &str) -> Result<String, String> {
    metadata(s, id, part_key)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{Shutdown, TcpListener};
    use std::time::Duration;

    pub(super) fn mock<const N: usize>(
        replies: [(&'static str, Value); N],
    ) -> (Server, std::thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let s = Server::local(&base, "fictional");
        let upstream = std::thread::spawn(move || {
            for (path, root) in replies {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut reader = BufReader::new(&socket);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                assert!(
                    request.starts_with(&format!("GET {path} HTTP/1.1\r\n")),
                    "{request}"
                );
                let headers = request.to_ascii_lowercase();
                assert!(headers.contains("x-plex-token: fictional\r\n"));
                assert!(headers.contains("accept: application/json\r\n"));
                let route = path.split('?').next().unwrap();
                if route == "/playlists"
                    || ["/children", "/all", "/items", "/collections"]
                        .iter()
                        .any(|suffix| route.ends_with(suffix))
                {
                    let start = number(&root["offset"]).unwrap_or(0);
                    assert!(headers.contains(&format!("x-plex-container-start: {start}\r\n")));
                    let size = if path.starts_with("/library/all?type=4&") {
                        EPISODE_BATCH
                    } else {
                        PAGE_SIZE
                    };
                    assert!(headers.contains(&format!("x-plex-container-size: {size}\r\n")));
                }
                let body = json!({"MediaContainer":root}).to_string();
                let response = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                socket.write_all(response.as_bytes()).unwrap();
                // A close immediately after a small write can reset Windows loopback
                // before reqwest reads the response. Let the client consume it first.
                socket
                    .set_read_timeout(Some(Duration::from_millis(750)))
                    .unwrap();
                let _ = socket.read(&mut [0]);
                let _ = socket.shutdown(Shutdown::Write);
            }
        });
        (s, upstream)
    }

    #[test]
    fn person_lookup_only_accepts_a_verified_server_tag() {
        let path = "/library/people/45";
        let key = "1234567890abcdefabcdefab";
        let tag = json!({"id":45,"tag":"Maya Laurent","tagKey":key});
        let person = json!({"id":"45","name":"Maya Laurent"});
        let (s, worker) = mock([
            (path, json!({"Directory":[tag]})),
            (
                path,
                json!({"Directory":[{"id":46,"tag":"Maya Laurent","tagKey":key}]}),
            ),
            (path, json!({"Directory":[tag,tag]})),
        ]);
        assert_eq!(person_key(&s, &person).as_deref(), Some(key));
        assert_eq!(person_key(&s, &person), None);
        assert_eq!(person_key(&s, &person), None);
        assert_eq!(person_key(&s, &json!({"id":"45?private"})), None);
        worker.join().unwrap();
    }

    #[test]
    fn watchlist_resolves_only_the_matching_server_guid_and_kind() {
        const MOVIE: &str = "plex://movie/5d7768ba1234567890abcdef";
        const SHOW: &str = "plex://show/5d9c08641234567890abcdef";
        const MOVIES: &str =
            "/library/all?type=1&guid=plex%3A%2F%2Fmovie%2F5d7768ba1234567890abcdef";
        const SHOWS: &str = "/library/all?type=2&guid=plex%3A%2F%2Fshow%2F5d9c08641234567890abcdef";
        let unrelated = json!([
            {"type":"movie","ratingKey":"7","title":"Été","guid":"plex://movie/5d7768ba1234567890abcdee"},
            {"type":"show","ratingKey":"8","title":"Été","guid":MOVIE},
            {"type":"movie","ratingKey":"9","title":"Été"}
        ]);
        let mut results = unrelated.clone();
        results.as_array_mut().unwrap().push(json!({
            "type":"movie","ratingKey":17,"title":"Été","guid":MOVIE,
            "Media":[{"Part":[{"file":"private.mkv"}]}]
        }));
        let (s, upstream) = mock([
            (MOVIES, json!({"Metadata":results})),
            (MOVIES, json!({"Metadata":unrelated})),
            (
                SHOWS,
                json!({"Directory":[{"type":"show","ratingKey":"53","guid":SHOW}]}),
            ),
            (SHOWS, Value::Null),
        ]);
        for invalid in [
            "17",
            "plex://episode/5d9c08641234567890abcdef",
            "plex://show/../17",
        ] {
            assert!(resolve_watchlist(&s, invalid).is_err());
        }
        let movie = resolve_watchlist(&s, MOVIE).unwrap().unwrap();
        assert_eq!(movie["id"], "17");
        assert_eq!(movie["watchlistGuid"], MOVIE);
        assert!(!movie.to_string().contains("private"));
        assert!(resolve_watchlist(&s, MOVIE).unwrap().is_none());
        let show = resolve_watchlist(&s, SHOW).unwrap().unwrap();
        assert_eq!(show["id"], "53");
        assert_eq!(show["watchlistGuid"], SHOW);
        assert!(resolve_watchlist(&s, SHOW).is_err());
        upstream.join().unwrap();
    }

    #[test]
    fn watchlist_uses_only_valid_parent_show_guids() {
        const SHOW: &str = "plex://show/5d9c08641234567890abcdef";
        let (s, upstream) = mock([
            (
                "/library/metadata/11/children",
                json!({"parentGuid":SHOW,"Metadata":[
                    {"type":"season","ratingKey":12}
                ]}),
            ),
            (
                "/library/metadata/11/children",
                json!({"Metadata":[
                    {"type":"season","ratingKey":12,"parentRatingKey":11,"parentGuid":SHOW}
                ]}),
            ),
            (
                "/library/metadata/11/children",
                json!({"Metadata":[
                    {"type":"season","ratingKey":12,"parentGuid":format!("{SHOW}?X-Plex-Token=private")}
                ]}),
            ),
            (
                "/library/metadata/13",
                json!({"Metadata":[
                    {"type":"episode","ratingKey":13,"grandparentGuid":SHOW,"guid":"plex://episode/5d7768ba1234567890abcdef"}
                ]}),
            ),
        ]);
        let seasons = || page(&s, "children", "11", "", 0).unwrap();
        assert_eq!(seasons()["watchlistGuid"], SHOW);
        let fallback = seasons();
        assert_eq!(fallback["watchlistGuid"], SHOW);
        assert_eq!(fallback["items"][0]["watchlistGuid"], SHOW);
        let missing = seasons();
        assert!(missing.get("watchlistGuid").is_none());
        assert!(!missing.to_string().contains("private"));
        assert_eq!(details(&s, "13").unwrap()["watchlistGuid"], SHOW);
        for media in [
            json!({"type":"movie","ratingKey":14,"guid":SHOW}),
            json!({"type":"track","ratingKey":15,"guid":SHOW}),
            json!({"type":"season","ratingKey":16,"guid":SHOW}),
            json!({"type":"episode","ratingKey":17,"parentGuid":SHOW}),
        ] {
            assert!(item(&media).unwrap().get("watchlistGuid").is_none());
        }
        upstream.join().unwrap();
    }

    #[test]
    fn browse_series_to_episode_over_loopback() {
        let episode = json!({
            "type":"episode","ratingKey":"13","title":"Été","duration":120000,"viewOffset":40000,
            "Media":[{"Part":[{"key":"/library/parts/99/123/file.mp4","file":"private.mp4"}]}]
        });
        let (s, upstream) = mock([
            (
                "/library/sections",
                json!({"Directory":[{"key":2,"title":"Séries","type":"show"}]}),
            ),
            (
                "/library/sections/2/all",
                json!({"Metadata":[{"ratingKey":11,"type":"show"}]}),
            ),
            (
                "/library/metadata/11/children",
                json!({"Metadata":[{"ratingKey":12,"type":"season"}]}),
            ),
            (
                "/library/metadata/12/children",
                json!({"Metadata":[episode]}),
            ),
            ("/library/metadata/13", json!({"Metadata":[episode]})),
            ("/library/metadata/13", json!({"Metadata":[episode]})),
            (
                "/hubs/continueWatching?count=48",
                json!({"Hub":[{"hubIdentifier":"home.continue","Metadata":[episode]}]}),
            ),
            (
                "/hubs/search?query=%C3%89t%C3%A9+%26+mer&limit=48",
                json!({"Hub":[{"Metadata":[episode]}]}),
            ),
        ]);
        let mut id = sections(&s).unwrap()[0]["id"].as_str().unwrap().to_owned();
        for (mode, kind) in [
            ("section", "show"),
            ("children", "season"),
            ("children", "episode"),
        ] {
            let data = page(&s, mode, &id, "", 0).unwrap();
            assert_eq!(data["items"][0]["kind"], kind);
            id = data["items"][0]["id"].as_str().unwrap().to_owned();
        }
        let mut entry = details(&s, &id).unwrap();
        assert!(entry["versions"].is_array());
        for field in ["versions", "people", "facts", "tagline"] {
            entry.as_object_mut().unwrap().remove(field);
        }
        assert_eq!(entry["title"], "Été");
        assert_eq!(entry["offset"], 40000);
        assert!(!entry.to_string().contains("private"));
        assert_eq!(part(&s, &id).unwrap(), "/library/parts/99/123/file.mp4");
        for (mode, term) in [("resume", ""), ("search", "Été & mer")] {
            let data = page(&s, mode, "", term, 0).unwrap();
            assert_eq!(data["items"][0], entry);
        }
        upstream.join().unwrap();
    }

    fn season_batch(start: u32, count: u32, total: Option<u32>) -> Value {
        let items = (start..start + count)
            .map(|i| json!({"type":"episode","ratingKey":i+1,"index":i+1}))
            .collect();
        let mut body = json!({"MediaContainer":{"offset":start, "totalSize":total}});
        body["MediaContainer"]["Metadata"] = Value::Array(items);
        body
    }

    #[test]
    fn navigating_away_stops_multi_page_requests_after_the_current_batch() {
        let season = season_batch(0, PAGE_SIZE, Some(1_000))["MediaContainer"].take();
        let recent = json!({"offset":0,"totalSize":512,"Metadata":[episode_in_show(401,40,100)]});
        for (mode, path, body) in [
            ("season", "/library/metadata/11/children", season),
            ("recent-shows", RECENT_TV, recent),
        ] {
            let (server, upstream) = mock([(path, body)]);
            let active = std::cell::Cell::new(true);
            let result = page_while(&server, mode, "11", "", 0, &|| active.replace(false));
            assert_eq!(result.unwrap_err(), "Navigation annulée.");
            upstream.join().unwrap();
        }
    }

    #[test]
    fn season_round_trips() {
        for (total, expected) in [(24u32, 1), (96, 2), (240, 2), (1_000, 6)] {
            let mut requests = Vec::new();
            let result = season_pages("11", |start, size| {
                requests.push((start, size));
                Ok(season_batch(start, size.min(total - start), Some(total)))
            })
            .unwrap();
            assert_eq!(requests.len(), expected, "{requests:?}");
            assert_eq!(result["total"], total);
            for (i, episode) in rows(&result["items"]).iter().enumerate() {
                assert_eq!(episode["episode"], i + 1);
            }
        }
    }

    #[test]
    fn season_round_trips_respect_caps_and_retry_only_oversized_json() {
        for oversized in [false, true] {
            let mut requests = Vec::new();
            let result = season_pages("11", |start, size| {
                requests.push((start, size));
                if size > PAGE_SIZE && oversized {
                    return Err(crate::server::INVALID_JSON.into());
                }
                let count = PAGE_SIZE.min(150 - start);
                Ok(season_batch(start, count, (start == 0).then_some(150)))
            })
            .unwrap();
            assert_eq!(result["total"], 150);
            assert_eq!(result["items"][149]["episode"], 150);
            let mut expected = vec![(0, 48), (48, 102), (96, 48), (144, 48)];
            if oversized {
                expected.insert(2, (48, 48));
            }
            assert_eq!(requests, expected);
        }

        let mut requests = 0;
        let result = season_pages("11", |start, size| {
            requests += 1;
            if start == 0 {
                return Ok(season_batch(0, size, Some(240)));
            }
            Err("Accès refusé".into())
        });
        assert_eq!(result.unwrap_err(), "Accès refusé");
        assert_eq!(requests, 2);
    }

    #[test]
    fn season_collects_pages_and_orders_episodes_by_number() {
        let episode = |index: u32| {
            json!({
                "type":"episode","ratingKey":100+index,"index":index.to_string(),
                "thumb":format!("/library/metadata/{}/thumb/12?private",100+index)
            })
        };
        let batch: Vec<_> = (2..=49).rev().map(episode).collect();
        let (s, upstream) = mock([
            (
                "/library/metadata/11/children",
                json!({
                    "Metadata":batch, "totalSize":"53", "offset":0, "parentIndex":1,
                    "grandparentRatingKey":10,"grandparentTitle":"Rivages"
                }),
            ),
            (
                "/library/metadata/11/children",
                json!({
                    "offset":48,"totalSize":53, "Metadata":[episode(1),episode(49),
                        {"type":"episode","ratingKey":"87","parentRatingKey":"12","index":99},
                        {"type":"movie","ratingKey":"88"},episode(50)]
                }),
            ),
        ]);
        let result = page(&s, "season", "11", "", 0).unwrap();
        upstream.join().unwrap();
        assert_eq!(result["total"], 50);
        assert!(result["next"].is_null());
        for (i, episode) in rows(&result["items"]).iter().enumerate() {
            assert_eq!(episode["episode"], i + 1);
            assert_eq!(episode["seasonId"], "11");
        }
        let second = &result["items"][1];
        assert_eq!(second["show"], "Rivages");
        assert_eq!(second["showId"], "10");
        assert_eq!(second["season"], 1);
        assert_eq!(second["still"], "/library/metadata/102/thumb/12");
        assert!(!result.to_string().contains("private"));
    }

    #[test]
    fn season_does_not_pass_off_a_truncated_list_as_complete() {
        let (s, upstream) = mock([
            (
                "/library/metadata/11/children",
                json!({
                    "Metadata":[{"type":"episode","ratingKey":101,"index":1}], "totalSize":3
                }),
            ),
            (
                "/library/metadata/11/children",
                json!({
                    "offset":1, "totalSize":3, "Metadata":[]
                }),
            ),
        ]);
        assert!(page(&s, "season", "11", "", 0).is_err());
        upstream.join().unwrap();
    }

    #[test]
    fn season_accepts_legacy_unpaged_responses() {
        let batch: Vec<_> = (1..=89)
            .map(|n| {
                json!({
                    "type":"episode","ratingKey":n,"index":n
                })
            })
            .collect();
        let (s, upstream) = mock([("/library/metadata/99/children", json!({"Video":batch}))]);
        let result = page(&s, "season", "99", "", 0).unwrap();
        upstream.join().unwrap();
        assert_eq!(result["total"], 89);
        assert_eq!(result["items"][88]["id"], "89");
    }

    #[test]
    fn browse_music_playlists_and_collections_over_loopback() {
        let track = json!({
            "type":"track", "ratingKey":"25", "title":"Soleil", "grandparentTitle":"Nadir",
            "parentTitle":"Voyage", "parentThumb":"/library/metadata/24/thumb/345",
            "Media":[{"audioCodec":"flac","Part":[{"key":"/library/parts/125/456/file.flac?X-Plex-Token=private"}]}]
        });
        let (s, upstream) = mock([
            (
                "/library/sections",
                json!({"Directory":[{"key":3,"title":"Musique","type":"artist"}]}),
            ),
            (
                "/library/sections/3/all?sort=titleSort",
                json!({"Metadata":[{"ratingKey":23,"type":"artist","title":"Nadir"}]}),
            ),
            (
                "/library/metadata/23/children",
                json!({"Metadata":[{"ratingKey":24,"type":"album","title":"Voyage","parentTitle":"Nadir"}]}),
            ),
            ("/library/metadata/24/children", json!({"Track":[track]})),
            ("/library/metadata/25", json!({"Metadata":[track]})),
            ("/library/metadata/25", json!({"Metadata":[track]})),
            (
                "/playlists?type=15",
                json!({"Metadata":[
                    {"key":"/playlists/26/items","type":"playlist","playlistType":"audio","composite":"/playlists/26/composite/123?X-Plex-Token=private"},
                    {"ratingKey":27,"type":"playlist","playlistType":"video"},
                    {"ratingKey":28,"type":"playlist","playlistType":"photo"}
                ]}),
            ),
            ("/playlists/26/items", json!({"Metadata":[track,track]})),
            (
                "/playlists/27/items",
                json!({"Metadata":[{"ratingKey":15,"type":"movie"}]}),
            ),
            (
                "/library/sections/3/collections",
                json!({"Metadata":[{"type":"collection","key":"/library/collections/29/items","composite":"/library/collections/29/composite/456"}]}),
            ),
            ("/library/collections/29/items", json!({"Metadata":[track]})),
        ]);
        assert_eq!(sections(&s).unwrap()[0]["kind"], "artist");
        assert_eq!(
            page(&s, "section", "3", "title", 0).unwrap()["items"][0]["kind"],
            "artist"
        );
        let albums = page(&s, "children", "23", "", 0).unwrap();
        assert_eq!(albums["items"][0]["show"], "Nadir");
        let tracks = page(&s, "children", "24", "", 0).unwrap();
        let mut entry = details(&s, "25").unwrap();
        assert_eq!(entry["versions"][0]["parts"], 1);
        assert!(tracks["items"][0].get("versions").is_none());
        entry.as_object_mut().unwrap().remove("versions");
        assert_eq!(tracks["items"][0], entry);
        assert_eq!(entry["show"], "Nadir");
        assert_eq!(entry["quality"], "FLAC");
        assert_eq!(entry["thumb"], "/library/metadata/24/thumb/345");
        assert_eq!(part(&s, "25").unwrap(), "/library/parts/125/456/file.flac");
        let lists = page(&s, "playlists", "", "", 0).unwrap();
        assert_eq!(rows(&lists["items"]).len(), 2);
        assert_eq!(lists["items"][0]["thumb"], "/playlists/26/composite/123");
        assert_eq!(lists["items"][0]["show"], "Audio");
        assert_eq!(lists["items"][1]["show"], "Vidéo");
        let audio = page(&s, "playlist", "26", "", 0).unwrap();
        assert_eq!(audio["items"], json!([entry, entry]));
        assert_eq!(
            page(&s, "playlist", "27", "", 0).unwrap()["items"][0]["kind"],
            "movie"
        );
        let collections = page(&s, "collections", "3", "", 0).unwrap();
        assert_eq!(collections["items"][0]["id"], "29");
        assert_eq!(
            collections["items"][0]["thumb"],
            "/library/collections/29/composite/456"
        );
        assert_eq!(
            page(&s, "collection", "29", "", 0).unwrap()["items"][0],
            entry
        );
        upstream.join().unwrap();
    }

    #[test]
    fn section_filters_are_a_closed_list() {
        let (s, upstream) = mock([
            (
                "/library/sections/2/all?sort=addedAt%3Adesc",
                json!({"size":0}),
            ),
            ("/library/sections/2/all?unwatched=1", json!({"size":0})),
            (
                "/library/sections/2/all?sort=rating%3Adesc",
                json!({"size":0}),
            ),
        ]);
        assert!(section_query("title&sort=addedAt").is_err());
        for term in ["recent", "unwatched", "rating"] {
            assert_eq!(page(&s, "section", "2", term, 0).unwrap()["total"], 0);
        }
        upstream.join().unwrap();
    }

    #[test]
    fn music_video_and_photo_sections_are_exposed() {
        let root = json!({"Directory":[
            {"key":"1", "type":"movie", "title":"Films", "Location":[{"path":"private"}]},
            {"key":2, "type":"show", "title":"Séries"},
            {"key":"3", "type":"artist", "title":"Albums"},
            {"key":"4", "type":"photo", "title":"Photos"},
            {"key":"../1", "type":"movie", "title":"Forged"}
        ]});
        assert_eq!(
            media_sections(&root),
            json!([
                {"id":"1","title":"Films","kind":"movie"},
                {"id":"2","title":"Séries","kind":"show"},
                {"id":"3","title":"Albums","kind":"artist"},
                {"id":"4","title":"Photos","kind":"photo"}
            ])
        );
    }

    #[test]
    fn server_named_artwork_preserves_local_paths_and_discards_queries() {
        let raw = json!({"title":"En mer","type":"show","ratingKey":4,
        "Image":[
            {"type":"coverPoster","url":"https://bad.example/poster.jpg"},
            {"type":"coverPoster","url":"/library/metadata/4/thumb/123?private"},
            {"type":"background","url":"/library/metadata/4/art/456#private"}
        ]});
        let card = item(&raw).unwrap();
        assert_eq!(card["thumb"], "/library/metadata/4/thumb/123");
        assert_eq!(card["art"], "/library/metadata/4/art/456");
        assert!(!card.to_string().contains("private"));
    }

    #[test]
    fn episode_uses_parent_poster_and_never_exposes_media_files() {
        let v = json!({
            "type":"episode","ratingKey":"88","title":"Été","grandparentTitle":"Rivages",
            "parentKey":"/library/metadata/44/children?private","grandparentRatingKey":4,
            "grandparentThumb":"/library/metadata/4/thumb/123?X-Plex-Token=private",
            "art":"https://example.com/image.jpg",
            "thumb":"/library/metadata/88/thumb/456","parentIndex":0,"index":"2",
            "duration":"12345","viewOffset":1200,"viewCount":"1","audienceRating":"8.1",
            "Genre":[{"tag":"Aventure"},{"tag":"Comédie"}],
            "Media":[{"videoResolution":"4k","Part":[{"file":"private.mkv"}]}]
        });
        let entry = item(&v).unwrap();
        assert_eq!(entry["show"], "Rivages");
        assert_eq!(entry["seasonId"], "44");
        assert_eq!(entry["showId"], "4");
        assert_eq!(entry["still"], "/library/metadata/88/thumb/456");
        assert_eq!(entry["season"], 0);
        assert_eq!(entry["episode"], 2);
        assert_eq!(entry["duration"], 12345);
        assert_eq!(entry["offset"], 1200);
        assert_eq!(entry["watched"], true);
        assert_eq!(entry["rating"], 8.1);
        assert_eq!(entry["quality"], "4K");
        assert_eq!(entry["genres"], "Aventure · Comédie");
        assert_eq!(entry["thumb"], "/library/metadata/4/thumb/123");
        assert_eq!(entry["art"], "/library/metadata/88/thumb/456");
        assert!(!entry.to_string().contains("private"));
    }

    #[test]
    fn validates_ids_and_relative_paths() {
        for id in ["", "+1", "1?x=2", "../1", "１", "18446744073709551616"] {
            assert!(checked(id).is_err());
        }
        assert!(valid_image_path("/library/metadata/10/art"));
        assert!(!valid_image_path("/library/metadata/1/thumb/2/extra"));
        assert!(!valid_image_path("/library/metadata/1/x/thumb/2"));
        assert!(!valid_image_path("/playlists/1/items/2"));
        assert!(!valid_image_path(
            "/library/collections/1/composite/../../etc"
        ));
        assert!(valid_part_path("/library/parts/11/file.mp4"));
        assert!(valid_part_path("/library/parts/11/1234/file.mkv"));
        for path in [
            "https://example.com/library/parts/1/file.avi",
            "/library/parts/../file.mp4",
            "/library/parts/1/%2e%2e/file.mp4",
            "/library/parts/1/file.mp4?token=private",
            "/library/parts/1/2/file.mp4/extra",
        ] {
            assert!(!valid_part_path(path));
        }
    }

    #[test]
    fn part_discards_queries_and_rejects_split_versions() {
        let mut v = json!({"type":"movie","Media":[{"Part":[
            {"key":"/library/parts/11/file.mp4"},
            {"key":"/library/parts/12/file.mp4"}
        ]}]});
        assert!(part_key(&v).is_err());
        v["Media"][0]["Part"] =
            json!([{"key":"/library/parts/3/456/file.mkv?X-Plex-Token=private"}]);
        assert_eq!(part_key(&v).unwrap(), "/library/parts/3/456/file.mkv");
        v["type"] = json!("show");
        assert!(part_key(&v).is_err());
    }

    #[test]
    fn search_preserves_hub_order_and_ignores_duplicates() {
        let root = json!({"Hub":[
            {"Directory":[{"key":"/library/metadata/7/children","type":"show","title":"Série"}]},
            {"Metadata":[{"ratingKey":8,"type":"movie"},{"ratingKey":7,"type":"show"}]},
            {"Metadata":[{"ratingKey":9,"type":"track"},{"ratingKey":10,"type":"artist"},{"ratingKey":11,"type":"album"}]}
        ]});
        let page = hubs(&root, false, 0);
        assert_eq!(page["total"], 5);
        assert_eq!(page["items"][0]["id"], "7");
        assert_eq!(page["items"][1]["id"], "8");
        assert_eq!(page["items"][2]["kind"], "track");
        assert_eq!(page["items"][3]["kind"], "artist");
        assert_eq!(page["items"][4]["kind"], "album");
        assert!(page["next"].is_null());
    }

    #[test]
    fn resume_excludes_unrelated_hubs_and_keeps_next_episode() {
        let root = json!({"Hub":[
            {"hubIdentifier":"home.continue","Metadata":[{"type":"episode","ratingKey":"42"}]},
            {"hubIdentifier":"home.movies","Metadata":[{"type":"movie","ratingKey":"3"}]}
        ]});
        let page = hubs(&root, true, 0);
        assert_eq!(page["total"], 1);
        assert_eq!(page["items"][0]["id"], "42");
    }

    #[test]
    fn paging_keeps_the_server_offset_after_filtering() {
        let root = json!({"totalSize":"52","Metadata":[
            {"type":"unsupported","ratingKey":"16"},{"type":"movie","ratingKey":"17"}
        ]});
        let page = paged(&root, 48);
        assert_eq!(page["total"], 52);
        assert_eq!(page["next"], 50);
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert!(paged(&root, 50)["next"].is_null());
    }

    #[test]
    fn pagination_without_total_only_continues_if_server_echoes_offset() {
        let rows = vec![json!({"type":"movie","ratingKey":1}); PAGE_SIZE as usize];
        let mut root = json!({"Metadata":rows});
        assert!(paged(&root, 0)["next"].is_null());
        root["offset"] = json!(0);
        assert_eq!(paged(&root, 0)["next"], PAGE_SIZE);
        assert!(paged(&root, PAGE_SIZE)["next"].is_null());
    }

    #[test]
    fn oversized_legacy_response_is_bounded_even_when_server_ignores_paging() {
        let records = (1..=51)
            .map(|id| json!({"ratingKey":id,"type":"track"}))
            .collect::<Vec<_>>();
        let root = json!({"Metadata":records});
        let first = paged(&root, 0);
        assert_eq!(rows(&first["items"]).len(), PAGE_SIZE as usize);
        assert_eq!(first["total"], 51);
        assert_eq!(first["next"], 48);
        let last = paged(&root, PAGE_SIZE);
        assert_eq!(last["items"][0]["id"], "49");
        assert!(last["next"].is_null());
        let search = hubs(&root, false, PAGE_SIZE);
        assert_eq!(search, last);
    }

    #[test]
    fn photo_metadata_does_not_expose_queries() {
        let v = json!({"type":"photo","ratingKey":"16","Media":[{"Part":[{"key":"/library/parts/3/file.jpg?private"}]}]});
        let i = item(&v).unwrap();
        assert_eq!(i["art"], "/library/parts/3/file.jpg");
        assert!(!i.to_string().contains("private"));
        let album = json!({"type":"photo","ratingKey":"12","key":"/library/metadata/12/children"});
        assert_eq!(item(&album).unwrap()["kind"], "photoalbum");
    }
    const RECENT_TV: &str = "/library/all?type=4&sort=addedAt%3Adesc&includeFields=type%2CratingKey%2CaddedAt%2CgrandparentRatingKey%2CgrandparentKey%2CgrandparentTitle%2CgrandparentThumb%2CgrandparentArt%2CgrandparentYear&excludeElements=Media";

    fn episode_in_show(id: u32, show: u32, added: u32) -> Value {
        json!({"type":"episode", "ratingKey":id, "addedAt":added,
          "grandparentRatingKey":show, "grandparentTitle":format!("Série {show}"),
          "grandparentThumb":format!("/library/metadata/{show}/thumb/172?private"),
          "title":"Titre d’épisode", "year":2024, "viewOffset":4598, "viewCount":1})
    }

    #[test]
    fn recent_movies_and_updated_shows_do_not_overlap() {
        let movie = json!({"type":"movie","ratingKey":123,"title":"Prairie","addedAt":20});
        let a = episode_in_show(401, 40, 100);
        let b = episode_in_show(402, 40, 600);
        let mut remake = episode_in_show(502, 50, 350);
        remake["grandparentTitle"] = json!("Série 40");
        let old = json!({"type":"episode","ratingKey":99,"addedAt":"450",
                         "grandparentKey":"/library/metadata/4/children?private",
                         "grandparentTitle":"Rivages"});
        let (s, upstream) = mock([
            (
                "/library/all?type=1&sort=addedAt%3Adesc",
                json!({"Metadata":[movie,a]}),
            ),
            (RECENT_TV, json!({"Metadata":[a,old,movie,b,remake]})),
            (
                "/library/metadata/40/children",
                json!({"Metadata":[
                    {"type":"season","ratingKey":52,"parentRatingKey":40}
                ]}),
            ),
        ]);
        let movies = page(&s, "recent-movies", "", "", 0).unwrap();
        assert_eq!(rows(&movies["items"]).len(), 1);
        assert_eq!(movies["items"][0]["title"], "Prairie");
        let shows = page(&s, "recent-shows-preview", "", "", 0).unwrap();
        let cards = rows(&shows["items"]);
        assert_eq!(cards.len(), 3);
        let first = &cards[0];
        assert_eq!(first["kind"], "show");
        assert_eq!(first["title"], "Série 40");
        assert_eq!(first["id"], "40");
        assert_eq!(first["thumb"], "/library/metadata/40/thumb/172");
        assert_eq!(first["addedAt"], 600);
        assert_eq!(cards[1]["thumb"], "/library/metadata/4/thumb");
        assert_eq!(cards[2]["id"], "50");
        for field in ["year", "offset", "episode", "watched"] {
            assert!(first[field].is_null());
        }
        assert!(!shows.to_string().contains("private"));
        let seasons = page(&s, "children", text(&first["id"]), "", 0).unwrap();
        assert_eq!(seasons["items"][0]["showId"], "40");
        upstream.join().unwrap();
    }

    #[test]
    fn grouped_pages_count_series_and_skip_already_displayed_seasons() {
        let first = json!({"offset":0,"totalSize":53,
            "Metadata":[episode_in_show(401,1,405), episode_in_show(402,1,404)]});
        let rest: Vec<_> = (1..=51)
            .map(|n| episode_in_show(n + 500, n, 400 - n))
            .collect();
        let second = json!({"offset":"2","totalSize":"53","Metadata":rest});
        let (s, upstream) = mock([
            (RECENT_TV, first.clone()),
            (RECENT_TV, second.clone()),
            (RECENT_TV, first),
            (RECENT_TV, second),
        ]);
        let first = page(&s, "recent-shows", "", "", 0).unwrap();
        assert_eq!(first["total"], 51);
        assert_eq!(first["next"], 48);
        assert_eq!(first["items"][47]["id"], "48");
        let second = page(&s, "recent-shows", "", "", PAGE_SIZE).unwrap();
        assert_eq!(second["items"][0]["id"], "49");
        assert_eq!(rows(&second["items"]).len(), 3);
        assert!(second["next"].is_null());
        upstream.join().unwrap();
    }

    #[test]
    fn recent_show_preview_is_bounded_even_for_large_imports() {
        let batch = |offset: u32| {
            let entries: Vec<_> = (1..=EPISODE_BATCH)
                .map(|n| episode_in_show(n + offset, 9, 9000 - n - offset))
                .collect();
            json!({"offset":offset,"totalSize":9000,"Metadata":entries})
        };
        let (s, upstream) = mock([(RECENT_TV, batch(0)), (RECENT_TV, batch(EPISODE_BATCH))]);
        let home = page(&s, "recent-shows-preview", "", "", 0).unwrap();
        assert_eq!(rows(&home["items"]).len(), 1);
        assert_eq!(home["items"][0]["id"], "9");
        upstream.join().unwrap();
    }

    #[test]
    fn season_and_episode_in_legacy_hub_point_to_same_show() {
        let season = json!({"type":"season","ratingKey":11,"parentRatingKey":10,
                             "parentTitle":"Le sommet","index":5,"addedAt":888});
        let episode = episode_in_show(101, 10, 555);
        assert_eq!(show_key(&season), show_key(&episode));
        assert_eq!(show_card(&season, "10")["title"], "Le sommet");
        assert_eq!(show_key(&json!({"type":"episode","ratingKey":66})), None);
    }
}
