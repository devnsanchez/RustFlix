//! Local copies of personal media. The caller supplies one private directory
//! per authenticated profile and server. Reading a local copy needs no network.
use crate::{
    library,
    server::{self, Server},
};
use reqwest::{Method, StatusCode, header};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};
use uuid::Uuid;
use zeroize::{Zeroize, Zeroizing};

#[path = "offline_protection.rs"]
mod protection;
#[path = "offline_transfer.rs"]
mod transfer;
#[path = "offline_upgrade.rs"]
mod upgrade;
pub use upgrade::Protection;

#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct MediaKey([u8; 32]);
impl Drop for MediaKey {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

#[path = "offline_stream.rs"]
mod offline_stream;
pub use offline_stream::LocalStream;

pub const CANCELLED: &str = "Téléchargement annulé.";
const BUSY: &str = "Ce titre est déjà en cours de téléchargement.";
const INVALID: &str = "Copie locale absente ou incomplète.";
const STORAGE: &str =
    "Impossible d’écrire le téléchargement. Vérifiez le dossier et l’espace disponible.";
const DENIED: &str = "Le téléchargement n’est pas autorisé pour ce profil ou ce serveur.";
const PREFIX: &str = "luma-media-";
const SCHEMA: &str = "luma/offline/1";
const INDEX: &str = "media.json";
const DATA: &str = "content.bin";
const TEMP: &str = "content.part";
const PAGE: usize = library::PAGE_SIZE as usize;
const MAX_INDEX: u64 = 16 * 1024;
static EDIT: Mutex<()> = Mutex::new(());
static ACTIVE: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

// Store selected scalar fields only. No account data, server URLs, media paths,
// request headers or raw Plex metadata may reach a manifest.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Record {
    schema: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<MediaKey>,
    added: u64,
    id: String,
    kind: String,
    title: String,
    show: String,
    quality: String,
    year: Option<u64>,
    season: Option<u64>,
    episode: Option<u64>,
    duration: u64,
    offset: u64,
    bytes: u64,
}

fn number(id: &str) -> Result<u64, String> {
    id.parse::<u64>()
        .ok()
        .filter(|n| *n > 0 && n.to_string() == id)
        .ok_or("Identifiant de téléchargement invalide.".into())
}
fn accepted(kind: &str) -> bool {
    matches!(kind, "movie" | "episode" | "track")
}
fn text(v: &Value, limit: usize) -> String {
    let s: String = v
        .as_str()
        .unwrap_or("")
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(limit)
        .collect();
    if s.contains("://") || s.to_ascii_lowercase().contains("x-plex-token") {
        String::new()
    } else {
        s
    }
}
impl Record {
    fn matches_media(&self, remote: &Value) -> bool {
        remote["id"] == self.id
            && remote["kind"] == self.kind
            && remote["title"] == self.title
            && remote["show"].as_str().unwrap_or_default() == self.show
            && remote["year"].as_u64() == self.year
            && remote["duration"] == self.duration
            && remote["season"].as_u64() == self.season
            && remote["episode"].as_u64() == self.episode
    }
    fn new(item: &Value) -> Result<Self, String> {
        let id = item["id"].as_str().ok_or("Identifiant manquant.")?;
        number(id)?;
        let kind = item["kind"]
            .as_str()
            .filter(|s| accepted(s))
            .ok_or("Choisissez un film, un épisode ou un morceau.")?;
        let title = text(&item["title"], 512);
        let duration = item["duration"].as_u64().unwrap_or(0);
        let offset = item["offset"]
            .as_u64()
            .filter(|pos| *pos < duration)
            .unwrap_or(0);
        Ok(Self {
            schema: SCHEMA.into(),
            key: None,
            added: 0,
            id: id.into(),
            kind: kind.into(),
            title: if title.is_empty() {
                format!("Média {id}")
            } else {
                title
            },
            show: text(&item["show"], 512),
            quality: text(&item["quality"], 32),
            year: item["year"].as_u64(),
            season: item["season"].as_u64(),
            episode: item["episode"].as_u64(),
            duration,
            offset,
            bytes: 0,
        })
    }
    fn value(self) -> Value {
        json!({"id":self.id,"kind":self.kind,"title":self.title,"show":self.show,
            "quality":self.quality,"year":self.year,"season":self.season,"episode":self.episode,
            "duration":self.duration,"offset":self.offset,"bytes":self.bytes,"protected":self.key.is_some()})
    }
    fn disk_size(&self) -> Option<u64> {
        if self.key.is_some() {
            protection::encoded_len(self.bytes)
        } else {
            Some(self.bytes)
        }
    }
    fn write(&self, dir: &Path) -> Result<(), String> {
        self.write_scoped(dir.parent().ok_or(INVALID)?, dir, &self.id)
    }
    fn write_scoped(&self, root: &Path, dir: &Path, binding: &str) -> Result<(), String> {
        let mut bytes = Zeroizing::new(serde_json::to_vec(self).map_err(|_| STORAGE)?);
        if self.key.is_some() {
            bytes = protection::manifest(true, root, binding, &bytes)?;
        }
        if bytes.len() as u64 > MAX_INDEX {
            return Err(STORAGE.into());
        }
        let tmp = dir.join(format!("{}.part", Uuid::new_v4()));
        let mut file = File::create_new(&tmp).map_err(|_| STORAGE)?;
        let result = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        if result
            .and_then(|_| fs::rename(&tmp, dir.join(INDEX)))
            .is_err()
        {
            let _ = fs::remove_file(tmp);
            return Err(STORAGE.into());
        }
        Ok(())
    }
}

fn metadata(path: &Path) -> Result<fs::Metadata, String> {
    let meta = fs::symlink_metadata(path).map_err(|_| INVALID)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Reject all reparse points, including directory junctions.
        if meta.file_attributes() & 0x400 != 0 {
            return Err(INVALID.into());
        }
    }
    if meta.is_symlink() {
        return Err(INVALID.into());
    }
    Ok(meta)
}

const RECONNECT: &str = "Reconnectez une fois ce profil et son serveur en ligne pour autoriser les téléchargements hors connexion.";

/// Never trust a profile identifier read directly from the filesystem.
/// A pre-0.5.8 authorization is reissued only after successful online login.
pub fn remember_scope(path: &Path, device: &str, scope: &str) -> Result<(), String> {
    let data = protection::manifest(true, Path::new("association"), device, scope.as_bytes())?;
    let mut file = File::create_new(path).map_err(|_| STORAGE)?;
    file.write_all(&data)
        .and_then(|_| file.sync_all())
        .map_err(|_| STORAGE.into())
}
pub fn load_scope(path: &Path, device: &str) -> Result<String, String> {
    let meta = metadata(path).map_err(|_| RECONNECT)?;
    if !meta.is_file() || meta.len() > MAX_INDEX {
        return Err(RECONNECT.into());
    }
    let mut data = Vec::new();
    File::open(path)
        .and_then(|f| f.take(MAX_INDEX + 1).read_to_end(&mut data))
        .map_err(|_| RECONNECT)?;
    let packet = data.strip_prefix(protection::MAGIC).ok_or(RECONNECT)?;
    let value = protection::manifest(false, Path::new("association"), device, packet)
        .map_err(|_| RECONNECT)?;
    std::str::from_utf8(&value)
        .map(str::to_owned)
        .map_err(|_| RECONNECT.into())
}

fn dir_for(root: &Path, id: &str) -> Result<PathBuf, String> {
    let id = number(id)?;
    if !metadata(root)?.is_dir() || !metadata(root.parent().ok_or(INVALID)?)?.is_dir() {
        return Err(INVALID.into());
    }
    Ok(root.join(format!("{PREFIX}{id}")))
}
fn stored(root: &Path, id: &str) -> Result<(Record, PathBuf), String> {
    let dir = dir_for(root, id)?;
    if !metadata(&dir)?.is_dir() {
        return Err(INVALID.into());
    }
    let protected = dir.join(upgrade::PROTECTED);
    if upgrade::exists(&protected)? {
        let rec = manifest_at(root, id, &protected)?;
        if rec.key.is_none() {
            return Err(INVALID.into());
        }
        validate_data(&rec, &protected)?;
        return Ok((rec, protected));
    }
    let rec = manifest_at(root, id, &dir)?;
    validate_data(&rec, &dir)?;
    Ok((rec, dir))
}
fn manifest_at(root: &Path, id: &str, dir: &Path) -> Result<Record, String> {
    if !metadata(dir)?.is_dir() {
        return Err(INVALID.into());
    }
    let path = dir.join(INDEX);
    let meta = metadata(&path)?;
    if !meta.is_file() || meta.len() > MAX_INDEX {
        return Err(INVALID.into());
    }
    let mut buffer = Vec::with_capacity(meta.len() as usize);
    File::open(path)
        .map_err(|_| INVALID)?
        .take(MAX_INDEX + 1)
        .read_to_end(&mut buffer)
        .map_err(|_| INVALID)?;
    let protected = buffer.starts_with(protection::MAGIC);
    let bytes = if let Some(packet) = buffer.strip_prefix(protection::MAGIC) {
        protection::manifest(false, root, &upgrade::binding(dir, id), packet)?
    } else {
        Zeroizing::new(buffer)
    };
    let rec: Record = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    if rec.key.is_some() != protected {
        return Err(INVALID.into());
    }
    if rec.schema != SCHEMA || rec.id != id || !accepted(&rec.kind) || rec.bytes == 0 {
        return Err(INVALID.into());
    }
    Ok(rec)
}
fn validate_data(rec: &Record, dir: &Path) -> Result<(), String> {
    let data = metadata(&dir.join(DATA))?;
    if !data.is_file() || Some(data.len()) != rec.disk_size() {
        return Err(INVALID.into());
    }
    Ok(())
}
fn open_file(root: &Path, id: &str) -> Result<protection::Reader, String> {
    let (rec, dir) = stored(root, id)?;
    reader_at(&rec, &dir)
}
fn reader_at(rec: &Record, dir: &Path) -> Result<protection::Reader, String> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ only while playing; do not follow a replaced link.
        options.share_mode(1).custom_flags(0x0020_0000);
    }
    let file = options.open(dir.join(DATA)).map_err(|_| INVALID)?;
    let meta = file.metadata().map_err(|_| INVALID)?;
    if !meta.is_file() || Some(meta.len()) != rec.disk_size() {
        return Err(INVALID.into());
    }
    protection::Reader::new(file, rec.bytes, rec.key.as_ref().map(|k| &k.0))
}

/// Resolve the actual, verified copy, including a migrated protected subfolder.
/// This path stays local to the interactive file manager action.
pub fn download_path(root: &Path, id: &str) -> Result<PathBuf, String> {
    let (_, dir) = stored(root, id)?;
    Ok(dir.join(DATA))
}

pub fn find(root: &Path, id: &str) -> Result<Value, String> {
    let (rec, dir) = stored(root, id)?;
    let added = rec.added;
    let mut value = rec.value();
    value["added"] = added.into();
    value["pendingProtection"] = upgrade::pending(&dir)?.into();
    Ok(value)
}
fn visit(root: &Path, mut add: impl FnMut(u64, Record)) -> Result<(), String> {
    if root.try_exists().map_err(|_| INVALID)? {
        if !metadata(root)?.is_dir() {
            return Err(INVALID.into());
        }
        for entry in fs::read_dir(root).map_err(|_| INVALID)? {
            let name = entry.map_err(|_| INVALID)?.file_name();
            if let Some(id) = name.to_str().and_then(|n| n.strip_prefix(PREFIX))
                && let Ok(n) = number(id)
                && let Ok((rec, _)) = stored(root, id)
            {
                add(n, rec);
            }
        }
    }
    Ok(())
}

/// All valid copies in this profile, including those beyond the first page.
pub fn completed_ids(root: &Path) -> Result<HashSet<String>, String> {
    let mut ids = HashSet::new();
    visit(root, |_, rec| {
        ids.insert(rec.id);
    })?;
    Ok(ids)
}

// Downloads store the series title and episode numbers, without Plex
// parent IDs. Stop at any gap or ambiguity within this profile and season.
pub fn neighbors(
    root: &Path,
    id: &str,
    history_limit: usize,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let (active, _) = stored(root, id)?;
    let (Some(season), Some(current)) = (active.season, active.episode) else {
        return Ok(Default::default());
    };
    if active.kind != "episode" || active.show.is_empty() {
        return Ok(Default::default());
    }
    let mut matches = std::collections::BTreeMap::new();
    visit(root, |_, rec| {
        if rec.kind == "episode"
            && rec.show == active.show
            && rec.season == Some(season)
            && let Some(n) = rec.episode
            && n >= current.saturating_sub(history_limit as u64)
        {
            matches
                .entry(n)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(rec));
        }
    })?;
    // Both directions use the same validated profile scan. An ambiguous
    // current episode makes it impossible to pick either adjacent series.
    if matches
        .remove(&current)
        .flatten()
        .is_none_or(|m| m.id != id)
    {
        return Ok(Default::default());
    }
    let mut before = Vec::new();
    for n in (0..current).rev().take(history_limit) {
        let Some(Some(record)) = matches.remove(&n) else {
            break;
        };
        before.push(record.value());
    }
    before.reverse();
    let mut after = Vec::new();
    let mut index = current;
    while let Some(n) = index.checked_add(1)
        && let Some(Some(record)) = matches.remove(&n)
    {
        after.push(record.value());
        index = n;
    }
    Ok((before, after))
}

pub fn page(root: &Path, start: u32) -> Result<Value, String> {
    let mut entries = Vec::new();
    visit(root, |n, rec| entries.push((rec.added, n)))?;
    // Sort only two integers per copy; retain metadata for one page at a time.
    entries.sort_unstable_by(|a, b| b.cmp(a));
    let total = entries.len();
    let start = start as usize;
    let items: Vec<_> = entries
        .iter()
        .skip(start)
        .take(PAGE)
        .filter_map(|(_, n)| find(root, &n.to_string()).ok())
        .collect();
    let end = start.saturating_add(PAGE);
    Ok(json!({"items":items,"total":total,"next":(end<total).then_some(end)}))
}
pub fn set_offset(root: &Path, id: &str, offset: u64) -> Result<(), String> {
    let _guard = EDIT.lock().map_err(|_| STORAGE)?;
    let (mut rec, dir) = stored(root, id)?;
    rec.offset = if rec.duration != 0 && offset >= rec.duration {
        0
    } else {
        offset
    };
    rec.write_scoped(root, &dir, &upgrade::binding(&dir, id))
}
pub fn remove(root: &Path, id: &str) -> Result<(), String> {
    let _guard = EDIT.lock().map_err(|_| STORAGE)?;
    remove_one(root, id)
}
fn remove_one(root: &Path, id: &str) -> Result<(), String> {
    let _lease = Lease::acquire(root, id)?;
    let (_, dir) = stored(root, id)?;
    let base = dir_for(root, id)?;
    if upgrade::pending(&dir)? {
        return Err(upgrade::PENDING.into());
    }
    if base != dir {
        upgrade::only(&base, &[upgrade::PROTECTED])?;
    }
    // Refuse ambiguous directories. Never remove recursively or take any path
    // from a title, manifest or server value.
    for entry in fs::read_dir(&dir).map_err(|_| INVALID)? {
        let name = entry.map_err(|_| INVALID)?.file_name();
        if name != DATA && name != INDEX {
            return Err("Ce dossier contient d’autres fichiers. Suppression refusée.".into());
        }
    }
    fs::remove_file(dir.join(DATA))
        .map_err(|_| "Impossible de supprimer la copie. Arrêtez la lecture puis réessayez.")?;
    fs::remove_file(dir.join(INDEX))
        .and_then(|_| fs::remove_dir(&dir))
        .and_then(|_| {
            if dir == base {
                Ok(())
            } else {
                fs::remove_dir(base)
            }
        })
        .map_err(|_| "Le média a été supprimé mais le dossier est resté sur le disque.".into())
}

/// Snapshot the exact set shown before sign out. Never enumerate a second
/// time to decide what to delete and never remove a parent directory.
pub struct CopyPlan {
    root: PathBuf,
    items: Vec<(String, u64, u64, bool)>,
    pub bytes: u64,
    pub legacy: usize,
    pub skipped: usize,
}
impl CopyPlan {
    pub fn count(&self) -> usize {
        self.items.len()
    }
    pub fn inspect(root: PathBuf) -> Result<Self, String> {
        let mut plan = Self {
            root,
            items: vec![],
            bytes: 0,
            legacy: 0,
            skipped: 0,
        };
        if !plan.root.try_exists().map_err(|_| INVALID)? {
            return Ok(plan);
        }
        if !metadata(&plan.root)?.is_dir() {
            return Err(INVALID.into());
        }
        for entry in fs::read_dir(&plan.root).map_err(|_| INVALID)? {
            let name = entry.map_err(|_| INVALID)?.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_prefix(PREFIX)) else {
                continue;
            };
            let Ok((rec, dir)) = stored(&plan.root, id) else {
                plan.skipped += 1;
                continue;
            };
            if upgrade::pending(&dir).unwrap_or(true) {
                plan.skipped += 1;
                continue;
            }
            plan.bytes = plan.bytes.saturating_add(rec.bytes);
            plan.legacy += usize::from(rec.key.is_none());
            plan.items
                .push((rec.id, rec.added, rec.bytes, rec.key.is_some()));
        }
        Ok(plan)
    }
    pub fn erase(self) -> Result<(), String> {
        let _guard = EDIT.lock().map_err(|_| STORAGE)?;
        let mut failed = 0;
        for (id, added, bytes, protected) in self.items {
            if !stored(&self.root, &id).is_ok_and(|(r, _)| {
                r.added == added && r.bytes == bytes && r.key.is_some() == protected
            }) || remove_one(&self.root, &id).is_err()
            {
                failed += 1;
            }
        }
        if failed == 0 {
            Ok(())
        } else {
            Err(format!(
                "Déconnexion terminée. Suppression incomplète pour {failed} copie(s). Vérifiez vos téléchargements."
            ))
        }
    }
}

#[derive(PartialEq, Debug)]
pub struct Resume {
    id: String,
    added: u64,
    duration: u64,
    pub local: u64,
    pub remote: u64,
    watched: bool,
}
impl Resume {
    pub fn compare(root: &Path, server: &Server, id: &str) -> Result<Self, String> {
        let (record, _) = stored(root, id)?;
        let remote = library::details(server, id)?;
        Self::positions(record, &remote)
    }
    fn positions(rec: Record, remote: &Value) -> Result<Self, String> {
        if rec.duration == 0 || !rec.matches_media(remote) || rec.offset >= rec.duration {
            return Err("La version sur le serveur diffère de la copie locale.".into());
        }
        let pos = remote["offset"]
            .as_u64()
            .filter(|v| *v < rec.duration)
            .ok_or("Position Plex invalide.")?;
        Ok(Self {
            id: rec.id,
            added: rec.added,
            duration: rec.duration,
            local: rec.offset,
            remote: pos,
            watched: remote["watched"] == true,
        })
    }
    pub fn apply(self, root: &Path, server: &Server, send: bool) -> Result<&'static str, String> {
        if self != Self::compare(root, server, &self.id)? {
            return Err("Les positions ont changé. Comparez-les à nouveau.".into());
        }
        if send {
            if self.local == 0 {
                return Err("Aucune position locale à envoyer.".into());
            }
            server.timeline(
                &Uuid::new_v4().to_string(),
                &self.id,
                "stopped",
                self.local,
                self.duration,
            )?;
            if Self::compare(root, server, &self.id)?.remote != self.local {
                return Err(
                    "Plex n’a pas confirmé cette position. La copie locale est conservée.".into(),
                );
            }
            Ok("Position confirmée par Plex.")
        } else {
            set_offset(root, &self.id, self.remote)?;
            Ok("Position Plex enregistrée sur ce PC.")
        }
    }
}

struct Staging(PathBuf);
impl Drop for Staging {
    fn drop(&mut self) {
        if metadata(&self.0).is_ok_and(|m| m.is_dir()) {
            for name in [TEMP, DATA, INDEX] {
                let _ = fs::remove_file(self.0.join(name));
            }
            let _ = fs::remove_dir(&self.0);
        }
    }
}

struct Lease(PathBuf);
impl Lease {
    fn acquire(root: &Path, id: &str) -> Result<Self, String> {
        number(id)?;
        // The profile directory and numeric id have already passed dir_for.
        // Normalize the existing directory only, never the untrusted target.
        let key = fs::canonicalize(root).map_err(|_| STORAGE)?.join(id);
        if !ACTIVE.lock().map_err(|_| STORAGE)?.insert(key.clone()) {
            return Err(BUSY.into());
        }
        Ok(Self(key))
    }
}
impl Drop for Lease {
    fn drop(&mut self) {
        ACTIVE
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&self.0);
    }
}

const PENDING_BLOCKS: usize = 2;
// At most one block in the reader, two queued and one in the writer.
const BLOCKS: usize = PENDING_BLOCKS + 2;
const BLOCK_SIZE: usize = 64 * 1024;
type Block = Box<[u8]>;

enum Event {
    Size(u64),
    Split(u64, mpsc::SyncSender<Block>),
    Bytes(Block, usize),
    Tail(Block, usize),
    Done,
}
type Packet = Result<Event, String>;

fn valid_media(headers: &header::HeaderMap) -> bool {
    headers
        .get_all(header::CONTENT_ENCODING)
        .iter()
        .all(|v| v == "identity")
        && headers.get_all(header::CONTENT_TYPE).iter().all(|v| {
            let mime = v
                .to_str()
                .unwrap_or("")
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            mime.starts_with("video/")
                || mime.starts_with("audio/")
                || matches!(
                    mime.as_str(),
                    "application/octet-stream" | "application/ogg" | "application/x-matroska"
                )
        })
}

fn media_request(server: &Server, path: &str) -> Result<reqwest::blocking::RequestBuilder, String> {
    Ok(server
        .request(Method::GET, path)?
        .query(&[("download", "1")])
        .header(header::ACCEPT_ENCODING, "identity"))
}

fn source(
    server: &Server,
    id: &str,
    version: Option<usize>,
    tx: &mpsc::SyncSender<Packet>,
    returned: mpsc::Receiver<Block>,
) -> Result<(), String> {
    let path = if let Some(index) = version {
        let plan = crate::media::plan(server, id, Some(index))?;
        let [part] = plan.parts.as_slice() else {
            return Err("Le téléchargement de plusieurs parties n’est pas disponible.".into());
        };
        part.path.clone()
    } else {
        library::part(server, id)?
    };
    if !library::valid_part_path(&path) {
        return Err("Chemin de téléchargement invalide.".into());
    }
    // Sending this marker detects cancellation during the metadata request.
    tx.send(Ok(Event::Size(0))).map_err(|_| CANCELLED)?;
    let reply = server::checked(media_request(server, &path)?.send())?;
    if reply.status() != StatusCode::OK
        || reply.headers().contains_key(header::CONTENT_RANGE)
        || !valid_media(reply.headers())
    {
        return Err("Plex n’a pas renvoyé un fichier multimédia complet.".into());
    }
    // A close-delimited body cannot distinguish a complete file from a lost
    // connection. Accept only an explicit length or HTTP chunk framing.
    let total = match reply.content_length() {
        Some(len) => len,
        None if reply
            .headers()
            .get(header::TRANSFER_ENCODING)
            .is_some_and(|v| v.as_bytes().eq_ignore_ascii_case(b"chunked")) =>
        {
            0
        }
        None => return Err("Plex n’a pas précisé la taille du fichier.".into()),
    };
    tx.send(Ok(Event::Size(total))).map_err(|_| CANCELLED)?;
    if let Some(range) = transfer::parallel_range(reply.headers()) {
        return transfer::split(server, &path, reply, range, tx, returned);
    }
    send_body(reply, tx, returned, Event::Bytes)
}

fn send_body(
    mut reply: impl Read,
    tx: &mpsc::SyncSender<Packet>,
    returned: mpsc::Receiver<Block>,
    bytes: fn(Block, usize) -> Event,
) -> Result<(), String> {
    // Allocate on demand, then reuse the same storage for the rest of the file.
    // Closing the return channel also wakes a reader waiting for a free block.
    let fresh = (0..BLOCKS).map(|_| vec![0; BLOCK_SIZE].into_boxed_slice());
    for mut buffer in fresh.chain(returned) {
        let n = reply
            .read(&mut buffer)
            .map_err(|_| "Connexion interrompue pendant le téléchargement.")?;
        if n == 0 {
            return Ok(());
        }
        tx.send(Ok(bytes(buffer, n))).map_err(|_| CANCELLED)?;
    }
    Err(CANCELLED.into())
}

pub fn download(
    root: &Path,
    server: &Server,
    item: &Value,
    cancel: &AtomicBool,
    mut progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    if !server.can_download() {
        return Err(DENIED.into());
    }
    let check = || {
        if cancel.load(Ordering::Acquire) {
            Err(CANCELLED.to_owned())
        } else {
            Ok(())
        }
    };
    check()?;
    let mut rec = Record::new(item)?;
    let version = match item.get("version") {
        None | Some(Value::Null) => None,
        Some(v) => Some(
            v.as_u64()
                .and_then(|v| usize::try_from(v).ok())
                .ok_or("Version invalide.")?,
        ),
    };
    fs::create_dir_all(root).map_err(|_| STORAGE)?;
    let dest = dir_for(root, &rec.id)?;
    // Only the writer owns the lease. Its private receiver and staging files
    // are dropped before the lease, so a retry can start right after cancel.
    let _lease = Lease::acquire(root, &rec.id)?;
    if dest.try_exists().map_err(|_| STORAGE)? {
        return Err("Une copie locale existe déjà.".into());
    }
    let temporary = root.join(format!("{}.part", Uuid::new_v4()));
    fs::create_dir(&temporary).map_err(|_| STORAGE)?;
    let stage = Staging(temporary);
    let file = File::create_new(stage.0.join(TEMP)).map_err(|_| STORAGE)?;
    let mut file = protection::Writer::new(file, &mut rec.key.insert(MediaKey([0; 32])).0)?;

    // A stalled reader has no file handles. Its next send fails as soon as
    // the network responds, even if a retry has reset the shared cancel flag.
    let (tx, rx) = mpsc::sync_channel::<Packet>(PENDING_BLOCKS);
    let (recycle, returned) = mpsc::sync_channel(BLOCKS);
    let (server, id) = (server.clone(), rec.id.clone());
    thread::Builder::new()
        .name("Téléchargement Plex".into())
        .spawn(move || {
            let result = source(&server, &id, version, &tx, returned);
            let _ = tx.send(result.map(|_| Event::Done));
        })
        .map_err(|_| "Impossible de démarrer le téléchargement.")?;
    let mut total = 0;
    let mut second = None;
    let mut readers = 1;
    let mut last = Instant::now();
    loop {
        check()?;
        let event = match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(data) => data?,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Err("Le téléchargement a été interrompu.".into());
            }
        };
        let tail = matches!(event, Event::Tail(..));
        match event {
            Event::Size(n) => {
                total = n;
                progress(0, total);
            }
            Event::Split(offset, channel) => {
                file.split_at(offset)?;
                second = Some(channel);
                readers = 2;
            }
            Event::Bytes(buffer, n) | Event::Tail(buffer, n) => {
                let pool = if tail {
                    second.as_ref().ok_or(INVALID)?
                } else {
                    &recycle
                };
                file.push_part(tail, &buffer[..n])?;
                rec.bytes += n as u64;
                // All blocks fit, even if the reader is stalled or already at EOF.
                let _ = pool.send(buffer);
                if last.elapsed() >= Duration::from_millis(200) {
                    progress(rec.bytes, total);
                    last = Instant::now();
                }
            }
            Event::Done => {
                readers -= 1;
                if readers == 0 {
                    break;
                }
            }
        }
    }
    if rec.bytes == 0 || (total != 0 && total != rec.bytes) {
        return Err("Le fichier reçu est incomplet.".into());
    }
    file.finish()?;
    check()?;
    fs::rename(stage.0.join(TEMP), stage.0.join(DATA)).map_err(|_| STORAGE)?;
    rec.added = SystemTime::UNIX_EPOCH
        .elapsed()
        .map_err(|_| STORAGE)?
        .as_millis() as u64;
    rec.write(&stage.0)?;
    check()?;
    fs::rename(&stage.0, dest).map_err(|_| STORAGE)?;
    progress(rec.bytes, rec.bytes);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use reqwest::blocking::Client;
    use std::{
        io::{BufRead, BufReader},
        net::TcpListener,
    };

    const WAIT: Duration = Duration::from_secs(5);
    static NETWORK_TEST: Mutex<()> = Mutex::new(());

    mod transfer;

    #[test]
    fn download_reuses_a_bounded_set_of_blocks() {
        let body: Vec<_> = (0..BLOCKS * 3 * BLOCK_SIZE + 37)
            .map(|i| (i % 251) as u8)
            .collect();
        let (tx, rx) = mpsc::sync_channel(PENDING_BLOCKS);
        let (recycle, returned) = mpsc::sync_channel(BLOCKS);
        thread::scope(|scope| {
            let input = body.as_slice();
            let reader = scope.spawn(move || send_body(input, &tx, returned, Event::Bytes));
            let mut addresses = HashSet::new();
            let mut pos = 0;
            for packet in rx {
                let Event::Bytes(block, n) = packet.unwrap() else {
                    panic!("Expected media bytes");
                };
                addresses.insert(block.as_ptr());
                assert_eq!(&block[..n], &body[pos..pos + n]);
                pos += n;
                let _ = recycle.send(block);
            }
            reader.join().unwrap().unwrap();
            assert_eq!(pos, body.len());
            assert_eq!(addresses.len(), BLOCKS);
        });
    }

    #[test]
    fn cancellation_wakes_reader_with_no_free_blocks() {
        let (tx, rx) = mpsc::sync_channel(PENDING_BLOCKS);
        let (recycle, returned) = mpsc::sync_channel(BLOCKS);
        let (done, result) = mpsc::channel();
        let reader = thread::spawn(move || {
            let _ = done.send(send_body(std::io::repeat(1), &tx, returned, Event::Bytes));
        });
        for _ in 0..BLOCKS {
            assert!(matches!(rx.recv_timeout(WAIT), Ok(Ok(Event::Bytes(..)))));
        }
        drop(recycle);
        assert_eq!(result.recv_timeout(WAIT).unwrap().unwrap_err(), CANCELLED);
        reader.join().unwrap();
    }

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> Self {
            let path = std::env::temp_dir().join(format!("luma-offline-test-{}", Uuid::new_v4()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }
    impl Drop for Folder {
        fn drop(&mut self) {
            // This private UUID directory contains only synthetic fixtures.
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    fn item() -> Value {
        json!({"id":"42","kind":"episode","title":"À l’ouest","duration":12000,"season":1,"episode":3,"show":"La traversée",
        "summary":"secret","file":"C:/private","token":"fictional","thumb":"/library/metadata/42/thumb"})
    }
    enum Resume {
        Complete,
        AfterCancel,
    }

    fn mock(
        body: &'static [u8],
        version: u8,
        stall: Option<mpsc::Receiver<Resume>>,
    ) -> (Server, thread::JoinHandle<()>) {
        mock_for("42", body, version, stall)
    }

    fn mock_for(
        id: &'static str,
        body: &'static [u8],
        version: u8,
        stall: Option<mpsc::Receiver<Resume>>,
    ) -> (Server, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let server = Server::local(
            &format!("http://{}", listener.local_addr().unwrap()),
            "fictional",
        );
        let worker = thread::spawn(move || {
            let metadata =
                json!({"MediaContainer":{"Metadata":[{"type":"episode","ratingKey":id,"Media":[
                {"Part":[{"key":"/library/parts/7/10/file.mp4"}]},
                {"Part":[{"key":"/library/parts/8/10/file.mp4"}]}]}]}})
                .to_string();
            for index in 0..2 {
                let (mut socket, _) = listener.accept().unwrap();
                socket.set_read_timeout(Some(WAIT)).unwrap();
                let mut reader = BufReader::new(&socket);
                let mut request = String::new();
                while !request.ends_with("\r\n\r\n") {
                    assert!(reader.read_line(&mut request).unwrap() > 0);
                }
                assert!(
                    request
                        .to_lowercase()
                        .contains("x-plex-token: fictional\r\n")
                );
                if index == 0 {
                    assert!(request.starts_with(&format!("GET /library/metadata/{id} HTTP/1.1")));
                    write!(socket,"HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/json\r\n\r\n{}",metadata.len(),metadata).unwrap();
                } else {
                    assert!(request.starts_with(&format!(
                        "GET /library/parts/{}/10/file.mp4?download=1 HTTP/1.1",
                        7 + version
                    )));
                    socket.write_all(body).unwrap();
                    if let Some(rx) = &stall {
                        if let Resume::Complete = rx.recv_timeout(WAIT).unwrap() {
                            socket.write_all(b"last").unwrap();
                            crate::stream::finish(&socket);
                            return;
                        }
                        // A cancelled reader must disconnect even when these
                        // last four bytes do not finish the advertised body.
                        let _ = socket.write_all(b"late");
                        match socket.read(&mut [0]) {
                            Ok(0) => {}
                            Err(e)
                                if matches!(
                                    e.kind(),
                                    std::io::ErrorKind::ConnectionReset
                                        | std::io::ErrorKind::ConnectionAborted
                                ) => {}
                            other => panic!("reader still connected: {other:?}"),
                        }
                        return;
                    }
                }
                crate::stream::finish(&socket);
            }
        });
        (server, worker)
    }
    fn save(dir: &Path, id: u64) {
        let mut v = item();
        v["id"] = Value::from(id.to_string());
        let mut rec = Record::new(&v).unwrap();
        rec.added = id;
        rec.bytes = 6;
        let sub = dir_for(dir, &rec.id).unwrap();
        fs::create_dir(&sub).unwrap();
        fs::write(sub.join(DATA), b"abcdef").unwrap();
        rec.write(&sub).unwrap();
    }
    #[test]
    fn reveal_only_resolves_complete_files_in_the_active_scope() {
        let root = Folder::new();
        save(&root.0, 7);
        let path = dir_for(&root.0, "7").unwrap().join(DATA);
        assert_eq!(download_path(&root.0, "7").unwrap(), path);
        for id in ["../7", "7/../../8", "8", "7,"] {
            assert!(download_path(&root.0, id).is_err());
        }
        fs::write(&path, b"incomplete").unwrap();
        assert!(download_path(&root.0, "7").is_err());
    }
    #[test]
    fn offline_authorization_requires_the_same_device_and_a_sealed_marker() {
        let root = Folder::new();
        let path = root.0.join("offline-profile");
        remember_scope(&path, "device-a", "18_server").unwrap();
        assert_eq!(load_scope(&path, "device-a").unwrap(), "18_server");
        assert!(load_scope(&path, "device-b").is_err());
        assert!(remember_scope(&path, "device-a", "19_server").is_err());
        fs::write(&path, "19_server").unwrap();
        assert!(load_scope(&path, "device-a").is_err());
    }

    #[test]
    fn protected_copy_binds_profile_and_rejects_modified_blocks() {
        let a = Folder::new();
        let b = Folder::new();
        let root = &a.0;
        let mut rec = Record::new(&item()).unwrap();
        let data = vec![95u8; 2 * BLOCK_SIZE + 9];
        rec.bytes = data.len() as u64;
        let sub = dir_for(root, &rec.id).unwrap();
        fs::create_dir(&sub).unwrap();
        let file = File::create_new(sub.join(DATA)).unwrap();
        let mut writer =
            protection::Writer::new(file, &mut rec.key.insert(MediaKey([0; 32])).0).unwrap();
        for bytes in data.chunks(777) {
            writer.push(bytes).unwrap();
        }
        writer.finish().unwrap();
        rec.write(&sub).unwrap();
        let mut reader = open_file(root, "42").unwrap();
        let mut range = [0u8; 15];
        reader
            .read_at((BLOCK_SIZE * 2 - 6) as u64, &mut range)
            .unwrap();
        assert_eq!(range, [95; 15]);
        reader.read_at(2, &mut range).unwrap();
        assert_eq!(range, [95; 15]);
        assert!(reader.read_at(data.len() as u64, &mut range).is_err());
        drop(reader);
        assert_eq!(find(root, "42").unwrap()["protected"], true);
        let other = dir_for(&b.0, "42").unwrap();
        fs::create_dir(&other).unwrap();
        for f in [INDEX, DATA] {
            fs::copy(sub.join(f), other.join(f)).unwrap();
        }
        assert!(open_file(&b.0, "42").is_err());
        let mut content = fs::read(sub.join(DATA)).unwrap();
        content[0] ^= 1;
        fs::write(sub.join(DATA), content).unwrap();
        assert!(
            open_file(root, "42")
                .unwrap()
                .read_at(0, &mut range)
                .is_err()
        );
    }

    #[test]
    fn logout_snapshot_preserves_other_profiles_and_later_arrivals() {
        let a = Folder::new();
        let b = Folder::new();
        save(&a.0, 1);
        save(&a.0, 2);
        save(&b.0, 1);
        fs::create_dir(dir_for(&a.0, "8").unwrap()).unwrap();
        let plan = CopyPlan::inspect(a.0.clone()).unwrap();
        assert_eq!(
            (plan.count(), plan.bytes, plan.legacy, plan.skipped),
            (2, 12, 2, 1)
        );
        save(&a.0, 3);
        let (mut rec, dir) = stored(&a.0, "2").unwrap();
        rec.added = 111;
        rec.write(&dir).unwrap();
        assert!(plan.erase().is_err());
        assert!(find(&a.0, "1").is_err());
        for id in ["2", "3"] {
            assert!(find(&a.0, id).is_ok());
        }
        assert!(find(&b.0, "1").is_ok());
        assert!(dir_for(&a.0, "8").unwrap().is_dir());
    }

    #[test]
    fn resume_compares_the_same_media_and_refuses_changed_identity() {
        let mut remote = item();
        let mut rec = Record::new(&remote).unwrap();
        rec.offset = 2100;
        remote["offset"] = json!(3700);
        let pair = super::Resume::positions(rec, &remote).unwrap();
        assert_eq!((pair.local, pair.remote), (2100, 3700));
        remote["episode"] = json!(13);
        assert!(super::Resume::positions(Record::new(&item()).unwrap(), &remote).is_err());
    }

    #[test]
    fn page_keeps_completed_copies_until_the_new_download_is_published() {
        let _lock = NETWORK_TEST.lock().unwrap();
        let folder = Folder::new();
        let root = &folder.0;
        save(root, 81);
        save(root, 82);
        let previous = page(root, 0).unwrap();
        assert_eq!(previous["total"], 2);

        let (resume, wait) = mpsc::channel();
        let (server, worker) = mock(
            b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nabc",
            0,
            Some(wait),
        );
        let mut saw_partial = false;
        download(
            root,
            &server,
            &item(),
            &AtomicBool::new(false),
            |done, total| {
                if done == 0 || done < total {
                    assert_eq!(page(root, 0).unwrap(), previous);
                    assert!(find(root, "42").is_err());
                }
                if done == 0 && total == 7 {
                    // Cross the writer's 200 ms progress interval before it
                    // handles the first bytes. The mock withholds the remainder.
                    thread::sleep(Duration::from_millis(210));
                } else if done > 0 && done < total && !saw_partial {
                    assert!(done <= 3);
                    saw_partial = true;
                    resume.send(Resume::Complete).unwrap();
                }
            },
        )
        .unwrap();
        worker.join().unwrap();
        assert!(saw_partial);
        let completed = page(root, 0).unwrap();
        assert_eq!(completed["total"], 3);
        let rows = completed["items"].as_array().unwrap();
        assert_eq!(rows.len(), 3);
        for (row, (id, bytes)) in rows.iter().zip([("42", 7), ("82", 6), ("81", 6)]) {
            assert_eq!(row["id"], id);
            assert_eq!(row["bytes"], bytes);
        }
    }

    #[test]
    fn download_one_selected_version_then_play_from_disk() {
        let _lock = NETWORK_TEST.lock().unwrap();
        let folder = Folder::new();
        let root = &folder.0;
        let (server,worker)=mock(b"HTTP/1.1 200 OK\r\nContent-Type: video/mp4\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef",1,None);
        let mut v = item();
        v["version"] = json!(1);
        let mut progress = vec![];
        download(root, &server, &v, &AtomicBool::new(false), |n, t| {
            progress.push((n, t))
        })
        .unwrap();
        worker.join().unwrap();
        assert_eq!(progress.last(), Some(&(6, 6)));
        assert!(progress.contains(&(0, 6)));
        assert!(download(root, &server, &v, &AtomicBool::new(false), |_, _| {}).is_err());
        let dir = dir_for(root, "42").unwrap();
        let raw = fs::read(dir.join(INDEX)).unwrap();
        assert!(raw.starts_with(protection::MAGIC));
        assert_ne!(fs::read(dir.join(DATA)).unwrap(), b"abcdef");
        let manifest = String::from_utf8_lossy(&raw);
        for secret in [
            "secret",
            "private",
            "fictional",
            "/library/",
            "token",
            "http://",
        ] {
            assert!(!manifest.contains(secret));
        }
        assert_eq!(page(root, 0).unwrap()["items"][0]["title"], "À l’ouest");
        assert_eq!(find(root, "42").unwrap()["bytes"], 6);
        set_offset(root, "42", 6700).unwrap();
        assert_eq!(find(root, "42").unwrap()["offset"], 6700);
        set_offset(root, "42", 12000).unwrap();
        assert_eq!(find(root, "42").unwrap()["offset"], 0);

        // The fake Plex server is already gone.
        let local = LocalStream::open(root, "42").unwrap();
        let client = Client::builder().no_proxy().timeout(WAIT).build().unwrap();
        assert!(local.url().starts_with("http://127.0.0.1:"));
        assert!(!local.url().contains("fictional"));
        let head = client.head(local.url()).send().unwrap();
        assert_eq!(head.status(), 200);
        assert_eq!(head.headers()["content-length"], "6");
        assert!(head.bytes().unwrap().is_empty());
        assert_eq!(
            client.get(local.url()).send().unwrap().text().unwrap(),
            "abcdef"
        );
        for (range, content, answer) in [
            ("bytes=2-4", "bytes 2-4/6", "cde"),
            ("bytes=-2", "bytes 4-5/6", "ef"),
            ("bytes=1-", "bytes 1-5/6", "bcdef"),
        ] {
            let response = client
                .get(local.url())
                .header("Range", range)
                .send()
                .unwrap();
            assert_eq!(response.status(), 206);
            assert_eq!(response.headers()["content-range"], content);
            assert_eq!(response.text().unwrap(), answer);
        }
        let unsatisfied = client
            .get(local.url())
            .header("Range", "bytes=6-")
            .send()
            .unwrap();
        assert_eq!(unsatisfied.status(), 416);
        assert_eq!(unsatisfied.headers()["content-range"], "bytes */6");
        assert_eq!(
            client
                .get(format!("{}/outside", local.url()))
                .send()
                .unwrap()
                .status(),
            404
        );
        assert_eq!(
            client
                .get(local.url())
                .header("host", "example.com")
                .send()
                .unwrap()
                .status(),
            400
        );
        assert_eq!(client.post(local.url()).send().unwrap().status(), 405);
        #[cfg(windows)]
        assert!(remove(root, "42").is_err());
        drop(local);
        remove(root, "42").unwrap();
        assert_eq!(page(root, 0).unwrap()["total"], 0);
        assert!(fs::read_dir(root).unwrap().next().is_none());
    }
    #[test]
    fn no_partial_publish_or_permission_fallback() {
        let _lock = NETWORK_TEST.lock().unwrap();
        let folder = Folder::new();
        let root = &folder.0;
        let mut denied = Server::local("http://127.0.0.1:1", "fictional");
        denied.restrict_downloads(false);
        let cancel = AtomicBool::new(false);
        assert_eq!(
            download(root, &denied, &item(), &cancel, |_, _| {}).unwrap_err(),
            DENIED
        );
        for body in [
            &b"HTTP/1.1 403 Forbidden\r\nContent-Length: 6\r\nConnection: close\r\n\r\nsecret"[..],
            b"HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nConnection: close\r\n\r\nabcdef",
            b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nshort",
            b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\nConnection: close\r\nContent-Type: text/html\r\n\r\nsecret",
        ]{
            let (server,worker)=mock(body,0,None);
            let fail=download(root,&server,&item(),&cancel,|_,_|{}).unwrap_err();
            assert!(!fail.contains("secret"));
            worker.join().unwrap();
            assert!(fs::read_dir(root).unwrap().next().is_none());
        }
    }
    #[test]
    fn parallel_episodes_reject_duplicates_and_cancel_independently() {
        let _lock = NETWORK_TEST.lock().unwrap();
        let folder = Folder::new();
        let root = &folder.0;
        let other_profile = Folder::new();
        let first = item();
        let mut next = item();
        next["id"] = json!("43");
        next["episode"] = json!(4);
        let (wake, wait) = mpsc::channel();
        let (resume, paused) = mpsc::channel();
        let (first_server, first_worker) = mock(
            b"HTTP/1.1 200 OK\r\nContent-Length: 9000000\r\nConnection: close\r\n\r\nabc",
            0,
            Some(wait),
        );
        let (next_server, next_worker) = mock_for(
            "43",
            b"HTTP/1.1 200 OK\r\nContent-Length: 7\r\nConnection: close\r\n\r\nxyz",
            0,
            Some(paused),
        );
        let cancel = AtomicBool::new(false);
        let keep = AtomicBool::new(false);
        let (started, ready) = mpsc::channel();
        let run = |server: &Server, episode: &Value, flag: &AtomicBool| {
            download(root, server, episode, flag, |done, total| {
                if done == 0 && total > 0 {
                    started.send(total).unwrap();
                }
            })
        };
        thread::scope(|scope| {
            let a = scope.spawn(|| run(&first_server, &first, &cancel));
            let b = scope.spawn(|| run(&next_server, &next, &keep));
            // Both bodies are in flight before either server can finish.
            let mut sizes = [
                ready.recv_timeout(WAIT).unwrap(),
                ready.recv_timeout(WAIT).unwrap(),
            ];
            sizes.sort_unstable();
            assert_eq!(sizes, [7, 9000000]);
            assert!(completed_ids(root).unwrap().is_empty());
            assert!(Lease::acquire(&other_profile.0, "42").is_ok());
            let offline = Server::local("http://127.0.0.1:1", "fictional");
            let duplicate =
                |episode: &Value| download(root, &offline, episode, &keep, |_, _| {}).unwrap_err();
            assert_eq!(duplicate(&first), BUSY);
            assert_eq!(duplicate(&next), BUSY);
            cancel.store(true, Ordering::Release);
            assert_eq!(a.join().unwrap().unwrap_err(), CANCELLED);
            assert!(Lease::acquire(root, "42").is_ok());
            assert_eq!(duplicate(&next), BUSY);
            resume.send(Resume::Complete).unwrap();
            b.join().unwrap().unwrap();
        });
        wake.send(Resume::AfterCancel).unwrap();
        first_worker.join().unwrap();
        next_worker.join().unwrap();
        assert_eq!(
            completed_ids(root).unwrap(),
            HashSet::from(["43".to_owned()])
        );
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
        let (rec, dir) = stored(root, "43").unwrap();
        assert_eq!(rec.episode, Some(4));
        assert_ne!(fs::read(dir.join(DATA)).unwrap(), b"xyzlast");
        let mut plain = [0; 7];
        open_file(root, "43")
            .unwrap()
            .read_at(0, &mut plain)
            .unwrap();
        assert_eq!(&plain, b"xyzlast");
    }

    #[test]
    fn cancellation_allows_immediate_retry_while_server_is_silent() {
        let _lock = NETWORK_TEST.lock().unwrap();
        let folder = Folder::new();
        let root = &folder.0;
        let (wake, wait) = mpsc::channel();
        let (server, worker) = mock(
            b"HTTP/1.1 200 OK\r\nContent-Length: 9000000\r\nConnection: close\r\n\r\nabc",
            0,
            Some(wait),
        );
        let cancel = AtomicBool::new(false);
        let result = download(root, &server, &item(), &cancel, |_, total| {
            if total > 0 {
                assert_eq!(
                    download(root, &server, &item(), &cancel, |_, _| {}).unwrap_err(),
                    BUSY
                );
                assert_eq!(page(root, 0).unwrap()["total"], 0);
                cancel.store(true, Ordering::Release);
            }
        });
        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(fs::read_dir(root).unwrap().next().is_none());
        assert!(Lease::acquire(root, "42").is_ok());
        cancel.store(false, Ordering::Release);
        let (retry, second) = mock(
            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nConnection: close\r\n\r\nnew",
            0,
            None,
        );
        download(root, &retry, &item(), &cancel, |_, _| {}).unwrap();
        second.join().unwrap();
        wake.send(Resume::AfterCancel).unwrap();
        worker.join().unwrap();
        let (_, dir) = stored(root, "42").unwrap();
        assert_ne!(fs::read(dir.join(DATA)).unwrap(), b"new");
        let mut plain = [0; 3];
        open_file(root, "42")
            .unwrap()
            .read_at(0, &mut plain)
            .unwrap();
        assert_eq!(&plain, b"new");
        assert_eq!(fs::read_dir(root).unwrap().count(), 1);
    }
    #[test]
    fn fixed_names_and_manifest_protect_unrelated_files() {
        let folder = Folder::new();
        let root = &folder.0;
        save(root, 42);
        for invalid in [
            "",
            "../42",
            "42/..",
            "42\\..",
            "42:stream",
            "./42",
            "042",
            "+42",
            "0",
            "2.1",
            "٤٢",
            "18446744073709551616",
        ] {
            assert!(remove(root, invalid).is_err());
            assert!(find(root, invalid).is_err());
            assert!(LocalStream::open(root, invalid).is_err());
        }
        let dir = dir_for(root, "42").unwrap();
        fs::write(dir.join("notes.txt"), "keep").unwrap();
        assert!(remove(root, "42").is_err());
        assert_eq!(fs::read_to_string(dir.join("notes.txt")).unwrap(), "keep");
        fs::write(dir.join(DATA), b"abc").unwrap();
        assert!(find(root, "42").is_err());
        assert!(remove(root, "42").is_err());
        assert_eq!(page(root, 0).unwrap()["total"], 0);
        assert!(completed_ids(root).unwrap().is_empty());
        assert_eq!(fs::read(dir.join(DATA)).unwrap(), b"abc");
    }
    #[test]
    fn downloaded_episodes_must_be_contiguous_and_unambiguous() {
        use crate::{app::Source, queue::Queue};
        let folder = Folder::new();
        let root = &folder.0;
        let add = |id, season, episode, show: &str| {
            save(root, id);
            let (mut rec, dir) = stored(root, &id.to_string()).unwrap();
            rec.season = Some(season);
            rec.episode = Some(episode);
            rec.show = show.into();
            rec.write(&dir).unwrap();
        };
        add(1, 1, 3, "Rivages");
        add(2, 1, 4, "Rivages");
        add(3, 1, 6, "Rivages");
        add(4, 2, 5, "Rivages");
        add(5, 1, 5, "Autre série");
        let (before, items) = neighbors(root, "1", 10).unwrap();
        assert!(before.is_empty());
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], "2");
        add(6, 1, 5, "Rivages");
        assert_eq!(neighbors(root, "1", 10).unwrap().1.len(), 3);
        set_offset(root, "1", 5000).unwrap();
        set_offset(root, "2", 9000).unwrap();
        let files = Source::Files(root.clone());
        let mut queue = Queue::single(&find(root, "1").unwrap(), false);
        for id in ["1", "2", "6", "3"] {
            let entry = queue.next(&files).unwrap().unwrap();
            assert_eq!(entry.id, id);
            assert_eq!(entry.offset, if id == "1" { 5000 } else { 0 });
            assert_eq!(queue.has_more(), id != "3");
        }
        let mut from_middle = Queue::single(&find(root, "6").unwrap(), false);
        assert_eq!(from_middle.next(&files).unwrap().unwrap().id, "6");
        for id in ["2", "1"] {
            assert!(from_middle.previous());
            let entry = from_middle.next(&files).unwrap().unwrap();
            assert_eq!(entry.id, id);
            assert_eq!(entry.offset, 0);
        }
        assert!(!from_middle.previous());
        for id in ["2", "6", "3"] {
            assert_eq!(from_middle.next(&files).unwrap().unwrap().id, id);
        }
        assert_eq!(neighbors(root, "3", 1).unwrap().0.len(), 1);
        add(7, 1, 4, "Rivages");
        assert!(neighbors(root, "1", 10).unwrap().1.is_empty());
        assert!(neighbors(root, "6", 10).unwrap().0.is_empty());
        assert_eq!(neighbors(root, "2", 10).unwrap(), Default::default());
    }

    #[test]
    fn page_boundary_uses_newest_first_and_no_duplicates() {
        let folder = Folder::new();
        let root = &folder.0;
        assert!(completed_ids(&root.join("missing")).unwrap().is_empty());
        for id in 1..=49 {
            save(root, id);
        }
        assert_eq!(
            completed_ids(root).unwrap(),
            (1..=49).map(|id| id.to_string()).collect()
        );
        let a = page(root, 0).unwrap();
        assert_eq!(a["items"].as_array().unwrap().len(), 48);
        assert_eq!(a["total"], 49);
        assert_eq!(a["items"][0]["id"], "49");
        assert_eq!(a["items"][47]["id"], "2");
        assert_eq!(a["next"], 48);
        let b = page(root, 48).unwrap();
        assert!(b["next"].is_null());
        assert_eq!(b["items"][0]["id"], "1");
    }
}
