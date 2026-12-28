//! Keep just the playback entries for the current page or season and a
//! bounded history. A duplicate in a playlist is a distinct occurrence.
//! Automatic continuation applies only to individually selected episodes.
use crate::{
    app::{Source, View},
    library, offline,
};
use serde_json::{Value, json};
use std::{
    collections::{HashSet, VecDeque},
    sync::Arc,
};

const HISTORY_LIMIT: usize = 128;

// Keep only the public fields needed to identify an offline copy. Holding
// entire Plex responses here would also retain artwork, synopses and tracks.
struct Tags {
    kind: Box<str>,
    name: Box<str>,
    show: Box<str>,
    season: Option<u64>,
    episode: Option<u64>,
    year: Option<u64>,
    quality: Box<str>,
}

#[derive(Clone)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub offset: u64,
    pub duration: u64,
    pub episode: bool,
    pub version: Option<usize>,
    pub bitrate: u32,
    tags: Arc<Tags>,
}

pub fn title(item: &Value) -> String {
    format_title(item, false)
}

pub(crate) fn format_title(item: &Value, numbered_episode: bool) -> String {
    let name = item["title"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Sans titre");
    let numbered;
    let name = if numbered_episode
        && item["kind"] == "episode"
        && let Some(n) = item["episode"].as_u64()
    {
        numbered = match item["season"].as_u64() {
            Some(s) => format!("S{s:02} E{n:02} · {name}"),
            None => format!("E{n:02} · {name}"),
        };
        &numbered
    } else {
        name
    };
    let show = item["show"].as_str().unwrap_or_default();
    if !show.is_empty()
        && matches!(
            item["kind"].as_str(),
            Some("episode" | "track" | "season" | "album")
        )
    {
        format!("{show} — {name}")
    } else {
        name.to_owned()
    }
}

fn playable(item: &Value) -> bool {
    matches!(item["kind"].as_str(), Some("movie" | "episode" | "track"))
}

impl Entry {
    pub fn new(item: &Value, restart: bool) -> Self {
        let offset = item["offset"].as_u64().unwrap_or(0);
        let duration = item["duration"].as_u64().unwrap_or(0);
        Self {
            id: item["id"].as_str().unwrap_or_default().into(),
            title: format_title(item, true),
            tags: Arc::new(Tags {
                kind: item["kind"].as_str().unwrap_or_default().into(),
                name: item["title"].as_str().unwrap_or_default().into(),
                show: item["show"].as_str().unwrap_or_default().into(),
                season: item["season"].as_u64(),
                episode: item["episode"].as_u64(),
                year: item["year"].as_u64(),
                quality: item["quality"].as_str().unwrap_or_default().into(),
            }),
            episode: item["kind"] == "episode",
            duration,
            version: item["version"].as_u64().map(|n| n as usize),
            bitrate: if matches!(item["kind"].as_str(), Some("movie" | "episode")) {
                item["bitrate"].as_u64().unwrap_or_default() as u32
            } else {
                0
            },
            offset: if restart || offset >= duration {
                0
            } else {
                offset
            },
        }
    }

    pub fn download_item(&self) -> Value {
        json!({
            "id":self.id, "kind":self.tags.kind, "title":self.tags.name,
            "duration":self.duration, "offset":self.offset, "version":self.version,
            "show":self.tags.show, "season":self.tags.season, "episode":self.tags.episode,
            "year":self.tags.year, "quality":self.tags.quality,
        })
    }

    fn episode(item: &Value, bitrate: u32) -> Self {
        // Version indices are local to a title. Only the chosen bitrate carries over.
        Self {
            bitrate,
            version: None,
            ..Self::new(item, true)
        }
    }
}

fn id<'a>(item: &'a Value, field: &str) -> Option<&'a str> {
    library::checked(item[field].as_str()?).ok()
}

fn next_start(page: &Value, start: u32) -> Option<u32> {
    u32::try_from(page["next"].as_u64()?)
        .ok()
        .filter(|&n| n > start)
}

type Fetch<'a> = dyn FnMut(&View) -> Result<Value, String> + 'a;

#[derive(Default)]
struct Season {
    id: Option<String>,
    show: Option<String>,
    number: Option<u64>,
}

impl Season {
    fn supplement(&mut self, episode: &Value) {
        self.id = self
            .id
            .take()
            .or_else(|| id(episode, "seasonId").map(String::from));
        self.show = self
            .show
            .take()
            .or_else(|| id(episode, "showId").map(String::from));
        self.number = self.number.or_else(|| episode["season"].as_u64());
    }

    fn fetch(&self, fetch: &mut Fetch<'_>) -> Option<Value> {
        fetch(&View::new("season", "").with_id(self.id.as_deref()?)).ok()
    }

    fn episodes(
        &mut self,
        page: &Value,
        selected: Option<(&str, &mut VecDeque<Entry>)>,
        bitrate: u32,
    ) -> Option<VecDeque<Entry>> {
        let items = page["items"].as_array()?;
        let mut start = 0;
        if let Some((key, prior)) = selected {
            // A stale hub item must never cause a restart at episode one.
            let index = items
                .iter()
                .position(|m| m["kind"] == "episode" && m["id"] == key)?;
            self.supplement(&items[index]);
            prior.extend(
                items[index.saturating_sub(HISTORY_LIMIT)..index]
                    .iter()
                    .map(|m| Entry::episode(m, bitrate)),
            );
            start = index + 1;
        }
        // library::season already filters, deduplicates and sorts all pages.
        Some(
            items[start..]
                .iter()
                .map(|m| Entry::episode(m, bitrate))
                .collect(),
        )
    }

    fn later(&self, fetch: &mut Fetch<'_>) -> Option<VecDeque<Season>> {
        let number = self.number.filter(|&n| n > 0)?;
        let mut view = View::new("children", "").with_id(self.show.as_deref()?);
        let mut seen = HashSet::from([self.id.as_ref()?.clone()]);
        let mut seasons = Vec::new();
        // Bound discovery even if a server advertises an endless list of pages.
        for _ in 0..16 {
            let page = fetch(&view).ok()?;
            for item in page["items"].as_array()? {
                if item["kind"] == "season"
                    && let Some(n) = item["season"].as_u64().filter(|&n| n > number)
                    && let Some(key) = id(item, "id")
                    && id(item, "showId").is_none_or(|show| show == view.id)
                    && seen.insert(key.to_owned())
                {
                    seasons.push(Season {
                        id: Some(key.to_owned()),
                        show: self.show.clone(),
                        number: Some(n),
                    });
                }
            }
            let Some(start) = next_start(&page, view.start) else {
                break;
            };
            view.start = start;
        }
        seasons.sort_by_key(|s| s.number);
        seasons.dedup_by_key(|s| s.number);
        Some(seasons.into())
    }
}

enum Autoplay {
    Selected(Season),
    LastInSeason(Season),
    Upcoming(VecDeque<Season>),
}

impl Autoplay {
    // Called just before playing the selected episode and each season finale.
    // Lookup failures end discovery, never playback of the requested title.
    fn fill(
        self,
        entry: &Entry,
        entries: &mut VecDeque<Entry>,
        prior: &mut VecDeque<Entry>,
        fetch: &mut Fetch<'_>,
    ) -> Option<Self> {
        let mut upcoming = match self {
            Self::Selected(mut season) => {
                if season.id.is_none() {
                    let detail = fetch(&View::new("detail", "").with_id(&entry.id)).ok()?;
                    season.supplement(&detail);
                }
                *entries = season.episodes(
                    &season.fetch(fetch)?,
                    Some((&entry.id, prior)),
                    entry.bitrate,
                )?;
                if !entries.is_empty() {
                    return Some(Self::LastInSeason(season));
                }
                season.later(fetch)?
            }
            Self::LastInSeason(season) => season.later(fetch)?,
            Self::Upcoming(seasons) => seasons,
        };
        // A season can still appear in the catalogue after its files are removed.
        for _ in 0..4 {
            let mut season = upcoming.pop_front()?;
            *entries = season.episodes(&season.fetch(fetch)?, None, entry.bitrate)?;
            if !entries.is_empty() {
                return (!upcoming.is_empty()).then_some(Self::Upcoming(upcoming));
            }
        }
        None
    }
}

pub struct Queue {
    entries: VecDeque<Entry>,
    more: Option<View>,
    autoplay: Option<Autoplay>,
    prior: VecDeque<Entry>,
    active: Option<Entry>,
}

impl Queue {
    pub fn single(item: &Value, restart: bool) -> Self {
        Self {
            entries: VecDeque::from([Entry::new(item, restart)]),
            more: None,
            prior: VecDeque::new(),
            active: None,
            autoplay: (item["kind"] == "episode").then(|| {
                let mut season = Season::default();
                season.supplement(item);
                Autoplay::Selected(season)
            }),
        }
    }
    pub fn from_season(view: &View, page: &Value, item: &Value) -> Self {
        let mut queue = Self::single(item, false);
        if let Some(Autoplay::Selected(mut season)) = queue.autoplay.take()
            && let Some(entry) = queue.entries.front()
            && let Some(rest) =
                season.episodes(page, Some((&entry.id, &mut queue.prior)), entry.bitrate)
        {
            season.id = Some(view.id.clone());
            queue.entries.extend(rest);
            queue.autoplay = Some(Autoplay::LastInSeason(season));
        }
        queue
    }
    pub fn offered(view: &View, items: &[Value]) -> bool {
        matches!(view.mode, "children" | "playlist" | "collection" | "season")
            && !items.is_empty()
            && items.iter().all(playable)
    }
    pub fn page(view: &View, page: &Value) -> Self {
        let season = view.mode == "season";
        let entries = page["items"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| playable(m))
            .take(if season {
                usize::MAX
            } else {
                library::PAGE_SIZE as usize
            })
            .enumerate()
            .map(|(i, m)| Entry::new(m, season && i > 0))
            .collect();
        let more = next_start(page, view.start)
            .filter(|_| !season)
            .map(|start| View {
                start,
                ..view.clone()
            });
        Self {
            entries,
            more,
            autoplay: None,
            prior: VecDeque::new(),
            active: None,
        }
    }
    pub fn from_playlist(view: &View, page: &Value, index: usize) -> Self {
        let mut queue = Self::page(view, page);
        let before = page["items"]
            .as_array()
            .into_iter()
            .flatten()
            .take(index)
            .filter(|m| playable(m))
            .count();
        let after = queue.entries.split_off(before.min(queue.entries.len()));
        queue.prior = std::mem::replace(&mut queue.entries, after);
        for entry in &mut queue.prior {
            entry.offset = 0;
        }
        queue
    }
    pub fn shuffled_page(view: &View, page: &Value) -> Self {
        let mut queue = Self::page(view, page);
        // Keep the scope of "Mélanger la page" explicit and bounded, even
        // for servers with very large playlists. Never modify the Plex order.
        queue.more = None;
        queue
            .entries
            .make_contiguous()
            .sort_by_cached_key(|_| uuid::Uuid::new_v4());
        if view.mode == "season" {
            // The first episode's resume point may have moved into the middle.
            for entry in &mut queue.entries {
                entry.offset = 0;
            }
        }
        queue
    }
    pub fn first(&self) -> Option<&Entry> {
        self.entries.front()
    }
    pub fn has_more(&self) -> bool {
        !self.entries.is_empty() || self.more.is_some()
    }

    pub fn previous_title(&self) -> Option<&str> {
        self.prior.back().map(|entry| entry.title.as_str())
    }

    // Reinsert both occurrences so the ordinary next path can play the
    // preceding item and then return to the interrupted title. The cursor
    // for the next page or season stays untouched.
    pub fn previous(&mut self) -> bool {
        if self.active.is_none() || self.prior.is_empty() {
            return false;
        }
        self.entries.push_front(self.active.take().unwrap());
        self.entries.push_front(self.prior.pop_back().unwrap());
        true
    }

    fn take_next(&mut self) -> Option<Entry> {
        let entry = self.entries.pop_front()?;
        // Resume positions are used once. Replaying a title through the
        // transport starts at zero while keeping its own version and quality.
        let mut replay = entry.clone();
        replay.offset = 0;
        if let Some(previous) = self.active.replace(replay) {
            if self.prior.len() >= HISTORY_LIMIT {
                self.prior.pop_front();
            }
            self.prior.push_back(previous);
        }
        Some(entry)
    }
    pub fn next(&mut self, source: &Source) -> Result<Option<Entry>, String> {
        match source {
            Source::Remote(server) => self.advance(|view| match view.mode {
                "detail" => library::details(server, &view.id),
                _ => library::page(server, view.mode, &view.id, &view.term, view.start),
            }),
            Source::Files(root) => {
                let entry = self.take_next();
                if self.autoplay.take().is_some()
                    && let Some(active) = &entry
                    && let Ok((before, after)) = offline::neighbors(root, &active.id, HISTORY_LIMIT)
                {
                    self.prior
                        .extend(before.iter().map(|m| Entry::new(m, true)));
                    self.entries
                        .extend(after.iter().map(|m| Entry::new(m, true)));
                }
                Ok(entry)
            }
        }
    }
    fn advance(
        &mut self,
        mut fetch: impl FnMut(&View) -> Result<Value, String>,
    ) -> Result<Option<Entry>, String> {
        if self.entries.is_empty()
            && let Some(view) = self.more.take()
        {
            let page = Self::page(&view, &fetch(&view)?);
            self.entries = page.entries;
            self.more = page.more;
        }
        let entry = self.take_next();
        if self.entries.is_empty()
            && let Some(active) = &entry
            && let Some(autoplay) = self.autoplay.take()
        {
            self.autoplay = autoplay.fill(active, &mut self.entries, &mut self.prior, &mut fetch);
        }
        Ok(entry)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn episode(n: u64) -> Value {
        json!({"kind":"episode","id":n.to_string(),"show":"Rivages","title":"Le port",
            "seasonId":"101","showId":"100","season":1,"episode":n,
            "offset":700,"duration":10000})
    }

    #[test]
    fn download_metadata_tracks_the_actual_title_and_omits_server_paths() {
        let mut item = episode(5);
        item["version"] = json!(2);
        item["thumb"] = json!("/thumb?X-Plex-Token=secret");
        item["Media"] = json!([{"Part":[{"file":"private.mkv"}]}]);
        let m = Entry::new(&item, false).download_item();
        assert_eq!(m["id"], "5");
        assert_eq!(m["title"], "Le port");
        assert_eq!(m["show"], "Rivages");
        assert_eq!(m["kind"], "episode");
        assert_eq!(m["season"], 1);
        assert_eq!(m["episode"], 5);
        assert_eq!(m["offset"], 700);
        assert_eq!(m["duration"], 10000);
        assert_eq!(m["version"], 2);
        assert!(!m.to_string().contains("secret"));
        assert!(!m.to_string().contains("private"));
    }

    #[test]
    fn previous_from_middle_keeps_the_rest_of_the_season_and_the_selected_version() {
        let mut selected = episode(3);
        selected["bitrate"] = json!(4000);
        selected["version"] = json!(2);
        let page = json!({"items":(1..=4).map(episode).collect::<Vec<_>>()});
        let mut q = Queue::single(&selected, false);
        let initial = q.advance(|_| Ok(page.clone())).unwrap().unwrap();
        assert_eq!((initial.id.as_str(), initial.offset), ("3", 700));
        assert_eq!(q.previous_title(), Some("Rivages — S01 E02 · Le port"));
        for id in ["2", "1"] {
            assert!(q.previous());
            let prev = q.advance(|_| panic!("refetch")).unwrap().unwrap();
            assert_eq!(prev.id, id);
            assert_eq!((prev.offset, prev.version, prev.bitrate), (0, None, 4000));
        }
        assert!(!q.previous());
        for id in ["2", "3", "4"] {
            let item = q
                .advance(|v| {
                    assert_eq!(v.mode, "children");
                    Ok(json!({"items":[]}))
                })
                .unwrap()
                .unwrap();
            assert_eq!(item.id, id);
            assert_eq!(item.offset, 0);
            assert_eq!(item.version, (id == "3").then_some(2));
            assert_eq!(item.bitrate, 4000);
        }
        assert!(!q.has_more());
        let mut q = Queue::from_season(&View::new("season", "S1").with_id("101"), &page, &selected);
        q.advance(|_| panic!("refetch")).unwrap().unwrap();
        assert!(q.previous());
        assert_eq!(q.advance(|_| panic!("refetch")).unwrap().unwrap().id, "2");
    }

    #[test]
    fn previous_survives_an_automatic_season_change() {
        let mut q = Queue::single(&episode(2), false);
        let load = |v: &View| {
            Ok(match (v.mode, v.id.as_str()) {
                ("season", "101") => json!({"items":[episode(1),episode(2)]}),
                ("children", "100") => json!({"items":[{"kind":"season","id":"102","season":2}]}),
                ("season", "102") => {
                    json!({"items":[{"kind":"episode","id":"21"},{"kind":"episode","id":"22"}]})
                }
                _ => panic!("unexpected lookup"),
            })
        };
        for id in ["2", "21"] {
            assert_eq!(q.advance(load).unwrap().unwrap().id, id);
        }
        assert!(q.previous());
        for id in ["2", "21", "22"] {
            assert_eq!(q.advance(|_| panic!("refetch")).unwrap().unwrap().id, id);
        }
        assert!(!q.has_more());
    }

    #[test]
    fn playlist_row_previous_preserves_occurrences_and_page_boundaries() {
        let view = View::new("playlist", "Concert").with_id("100");
        let first = json!({"kind":"track","id":"8","title":"A"});
        let duplicate = json!({"kind":"track","id":"8","title":"B"});
        let page = json!({"items":[first,duplicate],"next":2});
        let mut q = Queue::from_playlist(&view, &page, 1);
        assert_eq!(
            q.advance(|_| panic!("early fetch")).unwrap().unwrap().title,
            "B"
        );
        assert_eq!(q.previous_title(), Some("A"));
        assert!(q.previous());
        for title in ["A", "B"] {
            assert_eq!(
                q.advance(|_| panic!("refetch")).unwrap().unwrap().title,
                title
            );
        }
        let last = q
            .advance(|v| {
                assert_eq!(v.start, 2);
                Ok(json!({"items":[{"kind":"track","id":"9","title":"C"}]}))
            })
            .unwrap()
            .unwrap();
        assert_eq!(last.title, "C");
        assert!(q.previous());
        for title in ["B", "C"] {
            assert_eq!(
                q.advance(|_| panic!("refetch")).unwrap().unwrap().title,
                title
            );
        }
        assert!(!q.has_more());
    }

    #[test]
    fn history_stays_bounded_across_large_seasons() {
        let n = HISTORY_LIMIT as u64 + 10;
        let page = json!({"items":(1..=n).map(episode).collect::<Vec<_>>()});
        let mut queue = Queue::from_season(
            &View::new("season", "S1").with_id("101"),
            &page,
            &episode(n - 1),
        );
        assert_eq!(queue.prior.len(), HISTORY_LIMIT);
        queue.advance(|_| panic!("refetch")).unwrap();
        queue.advance(|_| Ok(json!({"items":[]}))).unwrap();
        assert_eq!(queue.prior.len(), HISTORY_LIMIT);
        assert_eq!(queue.prior.front().unwrap().id, "10");
    }

    #[test]
    fn individual_episode_uses_its_own_settings_then_starts_the_next_at_zero() {
        let mut item = episode(2);
        item["version"] = json!(2);
        item["bitrate"] = json!(4000);
        assert_eq!(title(&item), "Rivages — Le port");
        let mut queue = Queue::single(&item, false);
        let first = queue
            .advance(|view| {
                assert_eq!(view, &View::new("season", "").with_id("101"));
                Ok(json!({"items":[episode(1),episode(2),episode(3)]}))
            })
            .unwrap()
            .unwrap();
        assert_eq!(first.title, "Rivages — S01 E02 · Le port");
        assert_eq!((first.offset, first.version), (700, Some(2)));
        assert!(queue.has_more());
        let next = queue.first().unwrap();
        assert_eq!(next.title, "Rivages — S01 E03 · Le port");
        assert_eq!((next.offset, next.version, next.bitrate), (0, None, 4000));
        let last = queue
            .advance(|view| {
                assert_eq!(view, &View::new("children", "").with_id("100"));
                Ok(json!({"items":[{"kind":"season","id":"101","season":1}]}))
            })
            .unwrap()
            .unwrap();
        assert_eq!(last.id, "3");
        assert!(!queue.has_more());
    }

    #[test]
    fn autoplay_resolves_sparse_hubs_and_only_walks_later_numbered_seasons() {
        let mut queue = Queue::single(&json!({"kind":"episode","id":"2","bitrate":8000}), true);
        let mut requests = Vec::new();
        let mut played = Vec::new();
        while let Some(entry) = queue
            .advance(|view| {
                let request = (view.mode, view.id.as_str(), view.start);
                requests.push(view.clone());
                Ok(match request {
                    ("detail", "2", 0) => episode(2),
                    ("season", "101", 0) => json!({"items":[episode(1),episode(2)]}),
                    ("children", "100", 0) => json!({"items":[
                    {"kind":"season","id":"102","season":0},
                    {"kind":"season","id":"101","season":1},
                    {"kind":"season","id":"105","season":5},
                    {"kind":"season","id":"103","season":2}
                ],"next":4}),
                    ("children", "100", 4) => json!({"items":[
                    {"kind":"season","id":"120","season":3,"showId":"200"},
                    {"kind":"season","id":"104","season":4},
                    {"kind":"season","id":"104","season":4}
                ],"next":4}),
                    ("season", "103", 0) => json!({"items":[]}),
                    ("season", "104", 0) => {
                        json!({"items":[{"kind":"episode","id":"41"},{"kind":"episode","id":"42"}]})
                    }
                    ("season", "105", 0) => json!({"items":[{"kind":"episode","id":"51"}]}),
                    _ => panic!("unexpected request {request:?}"),
                })
            })
            .unwrap()
        {
            assert_eq!(entry.bitrate, 8000);
            played.push((entry.id, queue.has_more()));
        }
        assert_eq!(
            played,
            [
                ("2".into(), true),
                ("41".into(), true),
                ("42".into(), true),
                ("51".into(), false)
            ]
        );
        assert_eq!(requests.len(), 7);
    }

    #[test]
    fn missing_season_or_stale_selection_never_blocks_or_restarts() {
        for reply in [
            Err("indisponible".to_string()),
            Ok(json!({"items":[episode(1)]})),
        ] {
            let mut queue = Queue::single(&episode(2), true);
            let first = queue.advance(|_| reply.clone()).unwrap().unwrap();
            assert_eq!(first.id, "2");
            assert_eq!(first.offset, 0);
            assert!(!queue.has_more());
        }
        let movie = json!({"kind":"movie","id":"15","title":"Le retour"});
        let mut queue = Queue::single(&movie, false);
        assert_eq!(
            queue
                .advance(|_| panic!("movie lookup"))
                .unwrap()
                .unwrap()
                .title,
            "Le retour"
        );
        assert!(!queue.has_more());
    }

    #[test]
    fn entire_season_is_available_without_refetching_or_truncating_at_page_size() {
        let view = View::new("season", "Saison 1").with_id("101");
        let page = json!({"items":(1..=53).map(episode).collect::<Vec<_>>()});
        assert!(Queue::offered(&view, page["items"].as_array().unwrap()));
        let mut selected = Queue::from_season(&view, &page, &episode(49));
        let first = selected
            .advance(|_| panic!("redundant fetch"))
            .unwrap()
            .unwrap();
        assert_eq!((first.id.as_str(), first.offset), ("49", 700));
        assert_eq!(selected.first().unwrap().id, "50");
        assert_eq!(selected.entries.len(), 4);
        let ordered = Queue::page(&view, &page);
        assert_eq!(ordered.first().unwrap().offset, 700);
        assert!(ordered.entries.iter().skip(1).all(|e| e.offset == 0));
        let random = Queue::shuffled_page(&view, &page);
        assert!(random.entries.iter().all(|e| e.offset == 0));
        for mut queue in [ordered, random] {
            let mut played = HashSet::new();
            while let Some(entry) = queue
                .advance(|_| panic!("went beyond the chosen season"))
                .unwrap()
            {
                assert!(played.insert(entry.id));
            }
            assert_eq!(played.len(), 53);
            assert!(!queue.has_more());
        }
    }

    #[test]
    fn shuffle_is_local_and_preserves_every_occurrence() {
        let view = View::new("playlist", "Concert").with_id("31");
        let page = json!({"items":[{"kind":"track","id":"8"},{"kind":"track","id":"8"},{"kind":"track","id":"9"}],"next":3});
        let mut queue = Queue::shuffled_page(&view, &page);
        let mut ids = Vec::new();
        while let Some(entry) = queue
            .advance(|_| panic!("shuffle fetched another page"))
            .unwrap()
        {
            ids.push(entry.id);
        }
        ids.sort();
        assert_eq!(ids, ["8", "8", "9"]);
        assert_eq!(page["items"][2]["id"], "9");
        assert!(!queue.has_more());
    }
    #[test]
    fn playlist_is_lazy_and_preserves_duplicates() {
        let view = View::new("playlist", "Musique").with_id("2");
        let song = json!({"id":"5","kind":"track","show":"Chœur","title":"Essai","duration":10000,"offset":700});
        let mut q = Queue::page(&view, &json!({"items":[song,song],"next":2}));
        assert_eq!(q.first().unwrap().title, "Chœur — Essai");
        for _ in 0..2 {
            let item = q.advance(|_| panic!("early fetch")).unwrap().unwrap();
            assert_eq!(item.offset, 700);
        }
        assert!(q.has_more());
        let next = q
            .advance(|request| {
                assert_eq!(request.id, "2");
                assert_eq!(request.start, 2);
                Ok(json!({"items":[song],"next":2}))
            })
            .unwrap()
            .unwrap();
        assert_eq!(next.id, "5");
        assert!(!q.has_more());
        assert_eq!(Queue::single(&song, true).first().unwrap().offset, 0);
    }
    #[test]
    fn only_playable_lists_are_offered() {
        let folders = View::new("children", "Saisons");
        assert!(!Queue::offered(&folders, &[json!({"kind":"season"})]));
        assert!(Queue::offered(&folders, &[json!({"kind":"episode"})]));
        assert!(!Queue::offered(
            &View::new("section", "Films"),
            &[json!({"kind":"movie"})]
        ));
    }
}
