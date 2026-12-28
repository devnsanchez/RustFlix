use crate::server::Server;
use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

type Key = (String, bool);
type Answer = (u64, Key, Option<ColorImage>);
type Bounds = (u32, u32);
type Task = (u64, Key, Server, Bounds);

// Discover sometimes wraps the original in its public image transcoder.
// Extract just that source, never forward a supplied query or a token.
pub(crate) fn plex_poster(raw: &str) -> Option<String> {
    if raw.len() > 1024 {
        return None;
    }
    let source = if let Some(query) = raw.strip_prefix("https://images.plex.tv/photo?") {
        let mut urls =
            url::form_urlencoded::parse(query.as_bytes()).filter(|(name, _)| name == "url");
        let (_, url) = urls.next()?;
        if urls.next().is_some() {
            return None;
        }
        url
    } else {
        raw.into()
    };
    const PLEX: &str = "https://metadata-static.plex.tv/";
    const TMDB: &str = "https://image.tmdb.org/t/p/";
    let path = source
        .strip_prefix(PLEX)
        .or_else(|| source.strip_prefix(TMDB))?;
    let (stem, extension) = path.rsplit_once('.')?;
    if !matches!(extension, "jpg" | "jpeg" | "png" | "webp")
        || !stem.split('/').all(|segment| {
            !segment.is_empty()
                && segment
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        })
    {
        return None;
    }
    if source.starts_with(TMDB) {
        let (size, name) = stem.split_once('/')?;
        if name.contains('/')
            || !(size == "original" || size.strip_prefix('w')?.parse::<u16>().is_ok())
        {
            return None;
        }
        return Some(format!("{TMDB}w500/{name}.{extension}"));
    }
    Some(source.into_owned())
}

fn bounds(wide: bool, small: bool) -> Bounds {
    match (wide, small) {
        (true, _) => (1280, 720),
        (false, true) => (224, 336),
        (false, false) => (300, 450),
    }
}

fn cache_limit(small: bool) -> usize {
    if small { 16 << 20 } else { 32 << 20 }
}

struct Entry {
    tex: Option<TextureHandle>,
    last: u64,
    cost: usize,
}
pub struct Art {
    cache: HashMap<Key, Entry>,
    pending: HashSet<Key>,
    serial: Arc<AtomicU64>,
    seq: u64,
    used: usize,
    small: bool,
    tx: mpsc::SyncSender<Task>,
    results: mpsc::Receiver<Answer>,
}

pub fn decode(bytes: &[u8], wide: bool) -> Option<ColorImage> {
    decode_bounded(
        bytes,
        if wide {
            (1280, 800)
        } else {
            bounds(false, false)
        },
    )
}

fn decode_bounded(bytes: &[u8], (w, h): Bounds) -> Option<ColorImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(5000);
    limits.max_image_height = Some(5000);
    limits.max_alloc = Some(42 * 1024 * 1024);
    reader.limits(limits);
    let mut data = reader.decode().ok()?;
    if data.width() > w || data.height() > h {
        data = data.thumbnail(w, h)
    }
    let img = data.into_rgba8();
    Some(ColorImage::from_rgba_unmultiplied(
        [img.width() as usize, img.height() as usize],
        img.as_raw(),
    ))
}

impl Art {
    pub fn new(ctx: &egui::Context) -> Self {
        let (tx, rx) = mpsc::sync_channel::<Task>(16);
        let (send, results) = mpsc::sync_channel::<Answer>(3);
        let serial = Arc::new(AtomicU64::new(0));
        let queue = Arc::new(Mutex::new(rx));
        for _ in 0..2 {
            let (jobs, out, generation, wake) =
                (queue.clone(), send.clone(), serial.clone(), ctx.clone());
            thread::spawn(move || {
                loop {
                    let next = match jobs.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok((id, key, server, size)) = next else {
                        return;
                    };
                    if generation.load(Ordering::Acquire) != id {
                        continue;
                    }
                    // The server can return an original-size fallback. Bound that too.
                    let image = server
                        .picture(&key.0, size)
                        .ok()
                        .and_then(|(_, bytes)| decode_bounded(&bytes, size));
                    if out.send((id, key, image)).is_err() {
                        return;
                    }
                    wake.request_repaint();
                }
            });
        }
        Self {
            cache: HashMap::new(),
            pending: HashSet::new(),
            serial,
            seq: 0,
            used: 0,
            small: false,
            tx,
            results,
        }
    }
    pub fn reset(&mut self, clear: bool) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        self.pending.clear();
        if clear {
            self.used = 0;
            self.cache.clear();
        } else {
            // Retry failed artwork only on navigation or explicit refresh.
            self.cache.retain(|_, entry| entry.tex.is_some());
        }
    }
    pub fn tick(&mut self, ctx: &egui::Context, small: bool) {
        if self.small != small {
            self.reset(true);
            self.small = small;
        }
        for (generation, key, decoded) in self.results.try_iter() {
            if self.serial.load(Ordering::Acquire) != generation {
                continue;
            }
            self.pending.remove(&key);
            let cost = decoded.as_ref().map_or(0, |img| img.pixels.len() * 4);
            let tex = decoded.map(|img| ctx.load_texture("Plex", img, TextureOptions::LINEAR));
            self.seq += 1;
            self.cache.insert(
                key,
                Entry {
                    tex,
                    last: self.seq,
                    cost,
                },
            );
            self.used += cost;
        }
        let max = cache_limit(small);
        while self.used > max || self.cache.len() > 90 {
            let Some(k) = self
                .cache
                .iter()
                .min_by_key(|(_, entry)| entry.last)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(old) = self.cache.remove(&k) {
                self.used -= old.cost;
            }
        }
    }
    pub fn get(
        &mut self,
        server: Option<&Server>,
        path: &str,
        wide: bool,
    ) -> Option<TextureHandle> {
        if path.is_empty() {
            return None;
        }
        let key = (path.to_owned(), wide);
        if let Some(entry) = self.cache.get_mut(&key) {
            self.seq += 1;
            entry.last = self.seq;
            return entry.tex.clone();
        }
        if !self.pending.contains(&key)
            && self
                .tx
                .try_send((
                    self.serial.load(Ordering::Acquire),
                    key.clone(),
                    server?.clone(),
                    bounds(wide, self.small),
                ))
                .is_ok()
        {
            self.pending.insert(key);
        }
        None
    }
    pub fn size_mib(&self) -> f32 {
        self.used as f32 / 1048576.
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn discover_posters_are_public_images_only() {
        let poster = "https://metadata-static.plex.tv/a/gracenote/abc123.jpg";
        assert_eq!(plex_poster(poster).as_deref(), Some(poster));
        assert_eq!(
            plex_poster("https://images.plex.tv/photo?size=medium-360&url=https%3A%2F%2Fmetadata-static.plex.tv%2Fa%2Fgracenote%2Fabc123.jpg").as_deref(),
            Some(poster)
        );
        assert_eq!(
            plex_poster("https://image.tmdb.org/t/p/original/abcd.jpg").as_deref(),
            Some("https://image.tmdb.org/t/p/w500/abcd.jpg")
        );
        for bad in [
            "http://metadata-static.plex.tv/a.jpg",
            "https://metadata-static.plex.tv@bad.example/a.jpg",
            "https://metadata-static.plex.tv.bad.example/a.jpg",
            "https://metadata-static.plex.tv:444/a.jpg",
            "https://metadata-static.plex.tv/a/../b.jpg",
            "https://metadata-static.plex.tv/a/%2e%2e/b.jpg",
            "https://metadata-static.plex.tv/a.jpg?X-Plex-Token=private",
            "https://metadata-static.plex.tv/file.svg",
            "https://images.plex.tv/photo?url=https://bad.example/a.jpg",
            "https://images.plex.tv/photo?url=https://metadata-static.plex.tv/a.jpg&url=x",
            "https://image.tmdb.org/t/p/w500/folder/abcd.jpg",
            "https://image.tmdb.org/t/p/../abcd.jpg",
            "/library/metadata/1/thumb",
        ] {
            assert!(plex_poster(bad).is_none());
        }
    }

    #[test]
    fn reject_garbage_and_bound_posters() {
        assert!(decode(&[0x01, 0x02, 0x03], false).is_none());
        let img = decode(include_bytes!("../assets/horizon.jpg"), false).unwrap();
        assert!(img.width() <= 300 && img.height() <= 450);
        let small =
            decode_bounded(include_bytes!("../assets/horizon.jpg"), bounds(false, true)).unwrap();
        assert_eq!(small.width(), 224);
        assert!(small.height() <= 336);
    }

    #[test]
    fn a_full_page_fits_without_eviction_in_both_modes() {
        for small in [true, false] {
            let (w, h) = bounds(false, small);
            let cost = w as usize * h as usize * size_of::<egui::Color32>();
            // All 48 posters can be visible on a large display.
            assert!(48 * cost <= cache_limit(small));
            let (wide_w, wide_h) = bounds(true, small);
            let hero = wide_w as usize * wide_h as usize * size_of::<egui::Color32>();
            assert!(20 * cost + hero <= cache_limit(small));
        }
    }

    #[test]
    fn refresh_retries_failed_images_and_keeps_good_ones() {
        let ctx = egui::Context::default();
        let mut art = Art::new(&ctx);
        for (name, success) in [("good", true), ("failed", false)] {
            let tex = success.then(|| {
                ctx.load_texture(
                    name,
                    ColorImage::new([1, 1], egui::Color32::WHITE),
                    TextureOptions::LINEAR,
                )
            });
            art.cache.insert(
                (name.into(), false),
                Entry {
                    tex,
                    last: 0,
                    cost: if success { 4 } else { 0 },
                },
            );
        }
        art.used = 4;
        art.reset(false);
        assert!(art.cache.contains_key(&("good".into(), false)));
        assert!(!art.cache.contains_key(&("failed".into(), false)));
        assert_eq!(art.used, 4);
        art.tick(&ctx, true);
        assert!(art.cache.is_empty());
        assert_eq!(art.used, 0);
    }
}
