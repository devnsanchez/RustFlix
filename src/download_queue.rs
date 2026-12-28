//! The UI owns queue order and starts workers only when a slot is free.
//! Download events are keyed by Plex id within one fixed profile and server.
use super::*;
use crate::{library, queue::Entry};
use std::{
    collections::{HashSet, VecDeque},
    sync::atomic::AtomicBool,
};

pub(super) const PARALLEL: usize = 3;

pub(super) struct DownloadJob {
    pub transfer: Transfer,
    pub cancel: Arc<AtomicBool>,
    item: Value,
}

impl DownloadJob {
    pub fn new(item: Value) -> Self {
        Self {
            transfer: Transfer::new(&item),
            cancel: Arc::new(AtomicBool::new(false)),
            item,
        }
    }
}

#[derive(Default)]
pub(super) struct DownloadQueue {
    pub active: Vec<DownloadJob>,
    pub waiting: VecDeque<DownloadJob>,
    pub checking: bool,
    completed: HashSet<String>,
}

impl DownloadQueue {
    pub fn len(&self) -> usize {
        self.active.len() + self.waiting.len()
    }

    pub fn busy(&self) -> bool {
        self.checking || self.len() > 0
    }

    pub fn jobs(&self) -> impl Iterator<Item = &DownloadJob> {
        self.active.iter().chain(&self.waiting)
    }

    // Keep only the small set of fields needed by the offline writer. No
    // posters, Plex credentials, URLs or player state in queued entries.
    fn append<'a>(&mut self, items: impl Iterator<Item = &'a Value>) -> usize {
        let mut seen: HashSet<_> = self.jobs().map(|j| j.transfer.id.clone()).collect();
        let before = self.waiting.len();
        for item in items {
            let id = value(item, "id");
            if !matches!(value(item, "kind"), "episode" | "movie" | "track")
                || library::checked(id).is_err()
                || self.completed.contains(id)
                || !seen.insert(id.to_owned())
            {
                continue;
            }
            self.waiting
                .push_back(DownloadJob::new(Entry::new(item, false).download_item()));
        }
        self.waiting.len() - before
    }

    pub fn indexed(&mut self, completed: HashSet<String>) {
        self.checking = false;
        self.completed = completed;
        self.waiting
            .retain(|job| !self.completed.contains(&job.transfer.id));
    }

    fn fill(
        &mut self,
        mut start: impl FnMut(&DownloadJob) -> Result<(), String>,
    ) -> Result<(), String> {
        if self.checking {
            return Ok(());
        }
        while self.active.len() < PARALLEL {
            let Some(job) = self.waiting.pop_front() else {
                break;
            };
            if let Err(message) = start(&job) {
                // Thread creation failed. Avoid retrying it for an entire season.
                self.waiting.clear();
                return Err(message);
            }
            self.active.push(job);
        }
        Ok(())
    }

    pub fn finish(&mut self, id: &str, success: bool) -> Option<Transfer> {
        let index = self.active.iter().position(|j| j.transfer.id == id)?;
        let job = self.active.remove(index);
        if success {
            self.completed.insert(job.transfer.id.clone());
        }
        Some(job.transfer)
    }

    // An active job owns its slot until the writer has cleaned up and sent
    // Download. This also prevents a retry receiving the previous job's events.
    fn cancel(&mut self, id: Option<&str>) -> Result<(), String> {
        if let Some(id) = id {
            if let Some(pos) = self.waiting.iter().position(|j| j.transfer.id == id) {
                self.waiting.remove(pos);
            } else if let Some(job) = self.active.iter().find(|j| j.transfer.id == id) {
                job.cancel.store(true, Ordering::Release);
            } else {
                return Err("Titre absent de la file de téléchargement.".into());
            }
        } else {
            self.waiting.clear();
            for job in &self.active {
                job.cancel.store(true, Ordering::Release);
            }
        }
        Ok(())
    }
}

impl Luma {
    pub(super) fn schedule_downloads(&mut self) {
        if self.closing.is_some() {
            return;
        }
        let (Some(root), Some(server)) = (&self.extra.root, &self.server) else {
            return;
        };
        if let Err(message) = self.extra.downloads.fill(|job| {
            self.api.download(
                root.clone(),
                server.clone(),
                job.item.clone(),
                job.cancel.clone(),
            )
        }) {
            self.error = message;
        }
    }

    fn enqueue<'a>(&mut self, items: impl Iterator<Item = &'a Value>) -> Result<(), String> {
        if self.closing.is_some() || self.extra.editing {
            return Err("Terminez d’abord l’opération en cours.".into());
        }
        let Some(root) = self
            .extra
            .root
            .as_ref()
            .filter(|_| self.server.as_ref().is_some_and(Server::can_download))
        else {
            return Err(self.download_problem().into());
        };
        let queue = &mut self.extra.downloads;
        let first = !queue.busy();
        if first {
            queue.completed.clear();
        }
        if queue.append(items) == 0 {
            return Err("Déjà téléchargé ou dans la file.".into());
        }
        self.error.clear();
        if first {
            // Read all manifests once, off the UI thread, not once per title.
            if let Err(e) = self.api.index_downloads(root.clone()) {
                queue.waiting.clear();
                return Err(e);
            }
            queue.checking = true;
        }
        self.schedule_downloads();
        Ok(())
    }

    pub(super) fn enqueue_title(&mut self, item: &Value) -> Result<(), String> {
        self.enqueue(std::iter::once(item))
    }

    pub(super) fn enqueue_season(&mut self, season: &str) -> Result<(), String> {
        if self.view.mode != "season"
            || self.view.id != season
            || self.loading
            || self.view.start != 0
            || !self.data["next"].is_null()
        {
            return Err("Ouvrez la saison complète avant de la télécharger.".into());
        }
        // library::season has fetched and sorted every Plex page, including
        // episodes outside the visible portion of the virtualized list.
        let data = self.data.clone();
        let items = rows(&data["items"]);
        if items.is_empty()
            || items
                .iter()
                .any(|m| m["kind"] != "episode" || m["seasonId"] != season)
        {
            return Err("Cette saison ne contient pas une liste valide d’épisodes.".into());
        }
        self.enqueue(items.iter())?;
        self.extra.notify("Saison ajoutée à la file.");
        Ok(())
    }

    pub(super) fn cancel_downloads(&mut self, id: Option<&str>) -> Result<(), String> {
        let pending = self.extra.downloads.waiting.len();
        self.extra.downloads.cancel(id)?;
        if self.extra.downloads.waiting.len() < pending {
            self.extra.notify(if id.is_some() {
                "Titre retiré de la file."
            } else {
                "File de téléchargement vidée."
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn long_season_filters_all_duplicates_and_fills_slots_in_order() {
        let episodes: Vec<_> = (1..=62)
            .map(|id| {
                json!({"id":id.to_string(),"episode":id,
            "kind":"episode", "seasonId":"17", "show":"Rivages", "title":"Le port",
            "source":"private", "summary":"unneeded"})
            })
            .collect();
        let mut q = DownloadQueue {
            checking: true,
            ..Default::default()
        };
        assert_eq!(q.append(episodes.iter().chain(episodes.iter())), 62);
        assert_eq!(q.append(episodes.iter()), 0);
        q.fill(|_| panic!("no worker before the index is ready"))
            .unwrap();
        q.indexed(HashSet::from(["2".into(), "60".into()]));
        assert_eq!(q.len(), 60);
        let mut order = vec![];
        let mut start = |job: &DownloadJob| {
            assert!(job.item.get("source").is_none() && job.item.get("summary").is_none());
            order.push(job.transfer.id.clone());
            Ok(())
        };
        q.fill(&mut start).unwrap();
        assert_eq!(q.active.len(), 3);
        assert_eq!(q.waiting.len(), 57);
        assert_eq!(q.waiting.front().unwrap().transfer.id, "5");
        q.cancel(Some("6")).unwrap();
        q.cancel(Some("3")).unwrap();
        assert!(!q.active[0].cancel.load(Ordering::Acquire));
        assert!(q.active[1].cancel.load(Ordering::Acquire));
        assert_eq!(q.finish("3", false).unwrap().id, "3");
        q.fill(&mut start).unwrap();
        assert_eq!(q.active[2].transfer.id, "5");
        q.finish("1", true).unwrap();
        assert_eq!(q.append(episodes[..2].iter()), 0);
        while q.busy() {
            q.fill(&mut start).unwrap();
            assert!(q.active.len() <= PARALLEL);
            let id = q.active.last().unwrap().transfer.id.clone();
            q.finish(&id, true).unwrap();
        }
        assert_eq!(
            order,
            (1..=62)
                .filter(|n| ![2, 6, 60].contains(n))
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
        );
    }
}
