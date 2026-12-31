//! Titles available to the active profile on this server. A Plex person key
//! identifies the same person across jobs, whereas a numeric tag is local.
use super::*;
use crate::{credits, server};
use reqwest::{Method, StatusCode, header::ACCEPT};
use std::collections::HashMap;

const UNKNOWN: &str = "Le serveur Plex ne permet pas d’identifier cette personne.";
const CANCELLED: &str = "Navigation annulée.";
const MAX_PAGES: u32 = 8;
const BATCH: u32 = 96;
const LIMIT: u32 = MAX_PAGES * BATCH;

fn filter(job: &str) -> Option<&'static str> {
    match job {
        "Role" => Some("actor"),
        "Director" => Some("director"),
        "Writer" => Some("writer"),
        "Producer" => Some("producer"),
        "Creator" => Some("creator"),
        _ => None,
    }
}

fn local_id(v: &Value) -> Option<u64> {
    number(&v["id"]).filter(|id| *id != 0)
}

fn identity(person: &Value) -> Option<String> {
    credits::person_key(person)
        .map(str::to_ascii_lowercase)
        .or_else(|| local_id(person).map(|id| id.to_string()))
}

// Older detail records can contain just a tag. Accept a unique exact match
// in the correct people hub, never titles matched by a text search.
fn resolve(s: &Server, person: &Value) -> Result<Value, String> {
    let name = text(&person["name"]).trim();
    let job = text(&person["job"]);
    let kind = filter(job).ok_or(UNKNOWN)?;
    let body = s.get("/hubs/search", &[("query", name), ("limit", "48")], 0, 0)?;
    let mut found = None;
    for hub in rows(&container(&body)?["Hub"])
        .iter()
        .filter(|h| h["type"] == kind)
    {
        if number(&hub["size"]).is_some_and(|size| size > records(hub).count() as u64) {
            return Err(UNKNOWN.into());
        }
        for tag in records(hub).filter(|v| text(&v["tag"]).trim().eq_ignore_ascii_case(name)) {
            let key = identity(tag).ok_or(UNKNOWN)?;
            if found
                .as_ref()
                .is_some_and(|other| identity(other).as_ref() != Some(&key))
            {
                return Err("Plex indique plusieurs personnes portant ce nom.".into());
            }
            found = Some(json!({"name":name, "job":job, "id":local_id(tag),
                "tagKey":credits::person_key(tag)}));
        }
    }
    found.ok_or_else(|| UNKNOWN.into())
}

fn credit(person: &Value, raw: &Value, filtered: bool) -> Option<String> {
    let name = text(&person["name"]).trim();
    let key = credits::person_key(person);
    let mut labels = Vec::new();
    let mut conflict = false;
    let mut verified = false;
    for &job in credits::JOBS {
        for tag in rows(&raw[job]).iter().take(512) {
            let named = name.eq_ignore_ascii_case(text(&tag["tag"]).trim());
            let exact = match (key, credits::person_key(tag)) {
                (Some(a), Some(b)) => Some(a.eq_ignore_ascii_case(b)),
                _ if person["job"] == job => {
                    local_id(person).zip(local_id(tag)).map(|(a, b)| a == b)
                }
                _ => None,
            };
            if !exact.unwrap_or(named) {
                conflict |= named;
                continue;
            }
            verified |= exact == Some(true) || person["job"] == job;
            let role = credits::character(tag);
            let label = if job == "Role" && !role.is_empty() {
                role
            } else {
                credits::job_label(job)
            };
            if labels.len() < 16 && !labels.contains(&label) {
                labels.push(label);
            }
        }
    }
    // The dedicated people endpoint is authoritative even when PMS sends
    // abbreviated credits. A general listing can silently ignore its filter.
    if (filtered || conflict) && !verified {
        return None;
    }
    Some(labels.join(" · "))
}

#[derive(Default)]
struct Titles {
    items: Vec<Value>,
    index: HashMap<String, usize>,
}

impl Titles {
    fn add(&mut self, person: &Value, raw: &Value, filtered: bool) {
        let Some(label) = credit(person, raw, filtered) else {
            return;
        };
        let mut card = match text(&raw["type"]) {
            "movie" | "show" if !text(&raw["title"]).trim().is_empty() => {
                let Some(card) = item(raw) else { return };
                card
            }
            "episode" | "season" => {
                let Some(id) = show_key(raw) else { return };
                let mut card = show_card(raw, &id.to_string());
                if let Some(guid) = watchlist_guid(raw) {
                    card["watchlistGuid"] = guid.into();
                }
                card
            }
            _ => return,
        };
        // An episode or a season may omit the show's GUID. Index both
        // identities and prefer the full show record if it arrives later.
        let id = text(&card["id"]).to_owned();
        let guid = card["watchlistGuid"].as_str().map(str::to_ascii_lowercase);
        let index = self
            .index
            .get(&id)
            .or_else(|| guid.as_ref().and_then(|g| self.index.get(g)))
            .copied()
            .unwrap_or(self.items.len());
        self.index.insert(id, index);
        if let Some(key) = guid {
            self.index.insert(key, index);
        }
        if let Some(existing) = self.items.get_mut(index) {
            if existing["showId"].is_string() && raw["type"] == "show" {
                card["credit"] = existing["credit"].take();
                if card["watchlistGuid"].is_null() {
                    card["watchlistGuid"] = existing["watchlistGuid"].take();
                }
                *existing = card;
            }
            if existing["watchlistGuid"].is_null()
                && let Some(key) = watchlist_guid(raw)
            {
                existing["watchlistGuid"] = key.into();
            }
            let current = text(&existing["credit"]);
            if !label.is_empty() && !current.split(" · ").any(|s| s == label) {
                existing["credit"] = if current.is_empty() {
                    label
                } else {
                    format!("{current} · {label}")
                }
                .into();
            }
            return;
        }
        card["credit"] = label.into();
        self.items.push(card);
    }

    fn finish(mut self, partial: bool) -> Value {
        self.items
            .sort_by_key(|card| std::cmp::Reverse(number(&card["year"])));
        let mut result = json!({"partial":partial});
        result["items"] = Value::Array(self.items);
        result
    }
}

// Pre-people API servers can filter by one job only. Bound this fallback
// to one page per type and never interpret an ignored filter as a full career.
fn legacy(s: &Server, person: &Value, current: &dyn Fn() -> bool) -> Result<Value, String> {
    let field = filter(text(&person["job"])).ok_or(UNKNOWN)?;
    let id = local_id(person).ok_or(UNKNOWN)?.to_string();
    let mut titles = Titles::default();
    for kind in ["1", "2"] {
        if !current() {
            return Err(CANCELLED.into());
        }
        let body = match s.get(
            "/library/all",
            &[("type", kind), (field, &id)],
            0,
            PAGE_SIZE,
        ) {
            Ok(body) => body,
            Err(_) if !titles.items.is_empty() => break,
            Err(e) => return Err(e),
        };
        for row in records(container(&body)?).take(PAGE_SIZE as usize) {
            titles.add(person, row, true);
        }
    }
    Ok(titles.finish(true))
}

pub(crate) fn filmography(
    s: &Server,
    person: &Value,
    current: &dyn Fn() -> bool,
) -> Result<Value, String> {
    if !current() {
        return Err(CANCELLED.into());
    }
    if !(1..=512).contains(&text(&person["name"]).trim().len()) {
        return Err(UNKNOWN.into());
    }
    let resolved;
    let person = if identity(person).is_some() {
        person
    } else {
        resolved = resolve(s, person)?;
        &resolved
    };
    let path = format!("/library/people/{}/media", identity(person).ok_or(UNKNOWN)?);
    let mut titles = Titles::default();
    let mut start = 0u32;
    let mut total = None;
    for _ in 0..MAX_PAGES {
        if !current() {
            return Err(CANCELLED.into());
        }
        let reply = s
            .request(Method::GET, &path)?
            .query(&[("excludeElements", "Media")])
            .header(ACCEPT, "application/json")
            .header("X-Plex-Container-Start", start)
            .header("X-Plex-Container-Size", BATCH)
            .timeout(std::time::Duration::from_secs(8))
            .send();
        if start == 0
            && reply
                .as_ref()
                .is_ok_and(|r| r.status() == StatusCode::NOT_FOUND)
        {
            return legacy(s, person, current);
        }
        let body = match server::checked(reply).and_then(server::parse_json) {
            Ok(body) => body,
            Err(_) if !titles.items.is_empty() => break,
            Err(e) => return Err(e),
        };
        let root = match container(&body) {
            Ok(root) => root,
            Err(_) if !titles.items.is_empty() => break,
            Err(e) => return Err(e),
        };
        let offset = number(&root["offset"]);
        if offset.is_some_and(|n| n != u64::from(start)) {
            break;
        }
        total = number(&root["totalSize"]).or(total);
        let before = titles.items.len();
        let count = records(root).count() as u32;
        for row in records(root).take((LIMIT - start) as usize) {
            titles.add(person, row, false);
        }
        start += count;
        if start > LIMIT
            || (offset.is_none() && count > 0 && start > count && before == titles.items.len())
        {
            break;
        }
        if count == 0 && number(&root["size"]).is_some_and(|n| n > 0) {
            break;
        }
        if total.map_or(offset.is_none() || count < BATCH, |n| u64::from(start) >= n) {
            return Ok(titles.finish(false));
        }
        if count == 0 || start == LIMIT {
            break;
        }
    }
    Ok(titles.finish(true))
}

#[cfg(test)]
mod tests {
    use super::super::tests::mock;
    use super::*;
    const KEY: &str = "abcdef1234567890abcdef12";
    const PATH: &str = "/library/people/abcdef1234567890abcdef12/media?excludeElements=Media";

    fn actor() -> Value {
        json!({"name":"Alex", "job":"Role", "id":"45", "guid":format!("plex://person/{KEY}")})
    }

    #[test]
    fn people_endpoint_handles_mixed_types_and_multiple_jobs_without_exposing_raw_metadata() {
        let (s, thread) = mock([
            (
                PATH,
                json!({"offset":0,"totalSize":"5","viewGroup":"movie","Metadata":[
                    {"type":"movie","title":"Film","year":2024,"ratingKey":1,
                     "Role":[{"tagKey":KEY,"tag":"Alex","role":"Camille"}],
                     "Director":[{"tag":"Alex","tagKey":KEY}],"Media":[{"Part":[{"file":"hidden"}]}]},
                    {"type":"show","title":"Série","year":2026,"ratingKey":2,"Creator":[{"tag":"Alex"}]},
                    {"type":"movie","title":"Homonyme","ratingKey":3,
                     "Role":[{"tagKey":"1234567890abcdef12345678","tag":"Alex","id":45}]}
                ]}),
            ),
            (
                PATH,
                json!({"offset":3,"Metadata":[
                    {"type":"show","title":"Série","ratingKey":2},
                    {"type":"movie","title":"Autre","ratingKey":"4"}
                ]}),
            ),
        ]);
        let page = filmography(&s, &actor(), &|| true).unwrap();
        thread.join().unwrap();
        let items = rows(&page["items"]);
        assert_eq!(items.len(), 3);
        assert_eq!(items[0]["kind"], "show");
        assert_eq!(items[0]["credit"], "Création");
        assert_eq!(items[1]["credit"], "Camille · Réalisation");
        assert_eq!(items[2]["id"], "4");
        assert_eq!(items[2]["credit"], "");
        assert!(!page.to_string().contains("hidden"));
        assert_eq!(page["partial"], false);
    }

    #[test]
    fn old_servers_must_confirm_the_filter_and_the_job() {
        let person = json!({"name":"Alex", "job":"Director", "id":"45"});
        let (s, thread) = mock([
            (
                "/library/all?type=1&director=45",
                json!({"Metadata":[
                    {"type":"movie","title":"Sans crédits","ratingKey":1},
                    {"type":"movie","title":"Autre personne","ratingKey":2,"Director":[{"id":99,"tag":"Alex"}]},
                    {"type":"movie","title":"Film","ratingKey":3,"Director":[{"id":45,"tag":"Alex"}]}
                ]}),
            ),
            (
                "/library/all?type=2&director=45",
                json!({"Directory":[
                    {"type":"show","title":"Série","ratingKey":4,"Director":[{"tag":"Alex"}]},
                    {"type":"show","title":"Homonyme","ratingKey":5,"Role":[{"tag":"Alex"}]}
                ]}),
            ),
        ]);
        let page = legacy(&s, &person, &|| true).unwrap();
        thread.join().unwrap();
        assert_eq!(page["partial"], true);
        let ids = rows(&page["items"])
            .iter()
            .map(|m| text(&m["id"]))
            .collect::<Vec<_>>();
        assert_eq!(ids, ["3", "4"]);
    }

    #[test]
    fn tags_without_an_id_require_a_unique_matching_person() {
        let path = "/hubs/search?query=Alex&limit=48";
        let person = json!({"name":"Alex","job":"Role"});
        let (s, thread) = mock([
            (
                path,
                json!({"Hub":[
                    {"type":"actor","Directory":[{"id":"45","tag":"Alex"},{"id":73,"tag":"Alex"}]}
                ]}),
            ),
            (
                path,
                json!({"Hub":[
                    {"type":"movie","Metadata":[{"id":73,"title":"Alex"}]},
                    {"type":"actor","Directory":[{"id":"45","tag":"Alex","key":"untrusted"}]}
                ]}),
            ),
            (
                "/library/people/45/media?excludeElements=Media",
                json!({"Metadata":[
                    {"type":"episode","grandparentRatingKey":7,"grandparentTitle":"Première série"},
                    {"type":"episode","grandparentRatingKey":7,"grandparentTitle":"Première série"}
                ]}),
            ),
        ]);
        assert!(filmography(&s, &person, &|| true).is_err());
        let page = filmography(&s, &person, &|| true).unwrap();
        thread.join().unwrap();
        assert_eq!(rows(&page["items"]).len(), 1);
        assert_eq!(page["items"][0]["kind"], "show");
        assert_eq!(page["items"][0]["id"], "7");
    }

    #[test]
    fn ignored_offset_stops_paging_and_preserves_a_partial_result() {
        let first = json!({"offset":0,"totalSize":500,"Metadata":[
            {"type":"movie","title":"Un seul","ratingKey":1}
        ]});
        let (s, thread) = mock([(PATH, first.clone()), (PATH, first)]);
        let page = filmography(&s, &actor(), &|| true).unwrap();
        thread.join().unwrap();
        assert_eq!(rows(&page["items"]).len(), 1);
        assert_eq!(page["partial"], true);
    }

    #[test]
    fn navigation_away_stops_before_requesting_the_next_batch() {
        let (s, thread) = mock([(
            PATH,
            json!({"offset":0,"totalSize":500,"Metadata":[
                {"type":"movie","title":"Un seul","ratingKey":1}
            ]}),
        )]);
        let calls = std::cell::Cell::new(0);
        let result = filmography(&s, &actor(), &|| {
            calls.set(calls.get() + 1);
            calls.get() <= 2
        });
        thread.join().unwrap();
        assert_eq!(result.unwrap_err(), CANCELLED);
    }
}
