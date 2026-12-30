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

const JUSTWATCH: &str = "https://images.justwatch.com/poster/";

fn justwatch_url(id: &str, slug: &str) -> Option<String> {
    if !(1..=16).contains(&id.len())
        || !id.bytes().all(|b| b.is_ascii_digit())
        || !(1..=512).contains(&slug.len())
        || !slug
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return None;
    }
    Some(format!("{JUSTWATCH}{id}/s332/{slug}.jpg"))
}

// Accept the relative template from the catalogue, never a provider-supplied host.
pub(crate) fn justwatch_poster(template: &str) -> Option<String> {
    let (id, slug) = template
        .strip_prefix("/poster/")?
        .strip_suffix(".{format}")?
        .split_once("/{profile}/")?;
    justwatch_url(id, slug)
}

// Revalidate the actual URL at the network boundary, independently of ingestion.
pub(crate) fn public_poster(raw: &str) -> Option<String> {
    if let Some(path) = raw.strip_prefix(JUSTWATCH) {
        let (id, slug) = path.strip_suffix(".jpg")?.split_once("/s332/")?;
        return justwatch_url(id, slug);
    }
    plex_poster(raw)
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

// Keep the two resolutions separate so lookups can borrow the path as &str.
// Both still share one LRU order and one texture budget.
#[derive(Default)]
struct ArtworkCache {
    cache: HashMap<String, Entry>,
    pending: HashSet<String>,
}

pub struct Art {
    sizes: [ArtworkCache; 2],
    serial: Arc<AtomicU64>,
    seq: u64,
    used: usize,
    small: bool,
    queue_full: bool,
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
    let size = [data.width() as usize, data.height() as usize];
    Some(match data {
        // Most JPEGs are already RGB. Write straight into egui's pixels
        // instead of allocating and filling an intermediate RGBA image.
        image::DynamicImage::ImageRgb8(rgb) => ColorImage::from_rgb(size, rgb.as_raw()),
        other => ColorImage::from_rgba_unmultiplied(size, other.into_rgba8().as_raw()),
    })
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
                        // A new page may have found only obsolete requests in
                        // the full queue. Give it a chance to fill this slot.
                        wake.request_repaint();
                        continue;
                    }
                    // The server can return an original-size fallback. Bound that too.
                    let reply = server.picture(&key.0, size);
                    if generation.load(Ordering::Acquire) != id {
                        wake.request_repaint();
                        continue;
                    }
                    let image = reply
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
            sizes: Default::default(),
            serial,
            seq: 0,
            used: 0,
            small: false,
            queue_full: false,
            tx,
            results,
        }
    }
    pub fn reset(&mut self, clear: bool) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        if clear {
            self.used = 0;
        }
        for size in &mut self.sizes {
            size.pending.clear();
            if clear {
                size.cache.clear();
            } else {
                // Retry failed artwork only on navigation or explicit refresh.
                size.cache.retain(|_, entry| entry.tex.is_some());
            }
        }
    }
    pub fn tick(&mut self, ctx: &egui::Context, small: bool) {
        self.queue_full = false;
        if self.small != small {
            self.reset(true);
            self.small = small;
        }
        for (generation, (path, wide), decoded) in self.results.try_iter() {
            if self.serial.load(Ordering::Acquire) != generation {
                continue;
            }
            let size = &mut self.sizes[usize::from(wide)];
            size.pending.remove(&path);
            let cost = decoded.as_ref().map_or(0, |img| img.pixels.len() * 4);
            let tex = decoded.map(|img| ctx.load_texture("Plex", img, TextureOptions::LINEAR));
            self.seq += 1;
            size.cache.insert(
                path,
                Entry {
                    tex,
                    last: self.seq,
                    cost,
                },
            );
            self.used += cost;
        }
        let max = cache_limit(small);
        while self.used > max || self.sizes.iter().map(|s| s.cache.len()).sum::<usize>() > 90 {
            let Some((index, path)) = self
                .sizes
                .iter()
                .enumerate()
                .flat_map(|(i, s)| {
                    s.cache
                        .iter()
                        .map(move |(path, entry)| (i, path, entry.last))
                })
                .min_by_key(|&(_, _, last)| last)
                .map(|(i, path, _)| (i, path.clone()))
            else {
                break;
            };
            if let Some(old) = self.sizes[index].cache.remove(&path) {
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
        let size = &mut self.sizes[usize::from(wide)];
        if let Some(entry) = size.cache.get_mut(path) {
            self.seq += 1;
            entry.last = self.seq;
            return entry.tex.clone();
        }
        // After the first rejection, avoid allocating more paths and server
        // copies until the next frame. Cached textures remain available.
        if !self.queue_full
            && !size.pending.contains(path)
            && let Some(server) = server
        {
            let task = (
                self.serial.load(Ordering::Acquire),
                (path.to_owned(), wide),
                server.clone(),
                bounds(wide, self.small),
            );
            match self.tx.try_send(task) {
                Ok(()) => {
                    size.pending.insert(path.to_owned());
                }
                Err(mpsc::TrySendError::Full(_)) => self.queue_full = true,
                Err(mpsc::TrySendError::Disconnected(_)) => {}
            }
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
    fn full_queue_retries_visible_art_without_losing_cached_textures() {
        let ctx = egui::Context::default();
        let server = Server::local("http://127.0.0.1", "fixture");
        let mut art = Art::new(&ctx);
        let (tx, busy) = mpsc::sync_channel(1);
        art.tx = tx;
        let (send, results) = mpsc::channel();
        art.results = results;
        let img = ColorImage::new([1, 1], egui::Color32::WHITE);
        send.send((0, ("saved".into(), false), Some(img.clone())))
            .unwrap();
        art.tick(&ctx, false);
        art.get(Some(&server), "old", true);
        art.reset(false);
        art.get(Some(&server), "new", false);
        assert!(art.queue_full);
        assert!(art.get(Some(&server), "saved", false).is_some());
        let (generation, key, _, _) = busy.try_recv().unwrap();
        send.send((generation, key, Some(img))).unwrap();
        assert!(art.sizes[0].pending.is_empty());
        art.tick(&ctx, false);
        assert!(art.get(None, "old", true).is_none());
        art.get(Some(&server), "new", false);
        art.get(Some(&server), "new", false);
        assert_eq!(busy.try_recv().unwrap().1.0, "new");
        assert!(busy.try_recv().is_err());
        assert!(!art.queue_full);
        assert_eq!(art.sizes[0].pending.len(), 1);
    }

    // Isolate submission cost from network latency, image decoding and drawing.
    #[test]
    #[ignore = "manual CPU measurement with a busy artwork queue"]
    fn busy_queue_cost() {
        let ctx = egui::Context::default();
        let server = Server::local("http://127.0.0.1", "fixture");
        let mut art = Art::new(&ctx);
        let (tx, _busy) = mpsc::sync_channel(0);
        art.tx = tx;
        for count in [8, 48] {
            let paths: Vec<_> = (0..count)
                .map(|n| format!("/library/metadata/{n}/thumb/1728883800"))
                .collect();
            let mut timings = Vec::new();
            for batch in 0..105 {
                let start = std::time::Instant::now();
                for _ in 0..200 {
                    art.tick(&ctx, false);
                    for path in &paths {
                        std::hint::black_box(art.get(Some(&server), path, false));
                    }
                }
                if batch >= 5 {
                    timings.push(start.elapsed().as_nanos() / 200);
                }
            }
            timings.sort_unstable();
            println!(
                "{count} posters, ns per pass (p50/p95/p99) = {}/{}/{}",
                timings[49], timings[94], timings[98]
            );
        }
    }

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
    fn justwatch_posters_require_a_fixed_host_size_and_path() {
        let template = "/poster/285620700/{profile}/emily-in-paris.{format}";
        let url = "https://images.justwatch.com/poster/285620700/s332/emily-in-paris.jpg";
        assert_eq!(justwatch_poster(template).as_deref(), Some(url));
        assert_eq!(public_poster(url).as_deref(), Some(url));
        assert!(plex_poster(url).is_none());
        assert!(justwatch_poster(url).is_none());
        assert!(public_poster(template).is_none());
        for bad in [
            "/poster//{profile}/film.{format}",
            "/poster/a/{profile}/film.{format}",
            "/poster/1/{profile}/.{format}",
            "/poster/1/{profile}/../film.{format}",
            "/poster/1/{profile}/film.{format}?query",
            "https://example.org/poster/1/{profile}/film.{format}",
        ] {
            assert!(justwatch_poster(bad).is_none());
        }
        for bad in [
            "http://images.justwatch.com/poster/1/s332/film.jpg",
            "https://images.justwatch.com@bad.example/poster/1/s332/film.jpg",
            "https://images.justwatch.com.bad.example/poster/1/s332/film.jpg",
            "https://images.justwatch.com/poster/1/original/film.jpg",
            "https://images.justwatch.com/poster/1/s332/%2e%2e.jpg",
            "https://images.justwatch.com/poster/1/s332/film.jpg?X-Plex-Token=x",
            "https://images.justwatch.com/poster/1/s332/film.jpg#x",
        ] {
            assert!(public_poster(bad).is_none());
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
    fn rgb_thumbnail_and_translucent_png_match_rgba_conversion() {
        let jpeg = include_bytes!("../assets/horizon.jpg");
        let thumb = image::load_from_memory(jpeg).unwrap().thumbnail(300, 450);
        assert!(thumb.as_rgb8().is_some());
        let expected = ColorImage::from_rgba_unmultiplied(
            [thumb.width() as usize, thumb.height() as usize],
            thumb.into_rgba8().as_raw(),
        );
        assert_eq!(decode(jpeg, false).unwrap(), expected);

        let pixels = [255, 0, 0, 0, 30, 80, 120, 128, 0, 10, 250, 255];
        let mut png = Cursor::new(Vec::new());
        image::RgbaImage::from_raw(3, 1, pixels.to_vec())
            .unwrap()
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        assert_eq!(
            decode(png.get_ref(), false).unwrap(),
            ColorImage::from_rgba_unmultiplied([3, 1], &pixels)
        );
    }

    #[test]
    fn banner_and_poster_share_lru_but_not_textures() {
        let ctx = egui::Context::default();
        let mut art = Art::new(&ctx);
        let (send, results) = mpsc::channel();
        art.results = results;
        let image = ColorImage::new([1, 1], egui::Color32::WHITE);
        for wide in [false, true] {
            send.send((0, ("same".into(), wide), Some(image.clone())))
                .unwrap();
        }
        art.tick(&ctx, false);
        let banner = art.get(None, "same", true).unwrap();
        let poster = art.get(None, "same", false).unwrap();
        assert_ne!(poster.id(), banner.id());
        for n in 0..89 {
            send.send((0, (n.to_string(), false), Some(image.clone())))
                .unwrap();
        }
        art.tick(&ctx, false);
        assert_eq!(art.used, 90 * 4);
        assert!(art.get(None, "same", true).is_none());
        assert_eq!(art.get(None, "same", false).unwrap().id(), poster.id());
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
            art.sizes[0].cache.insert(
                name.into(),
                Entry {
                    tex,
                    last: 0,
                    cost: if success { 4 } else { 0 },
                },
            );
        }
        art.used = 4;
        art.reset(false);
        assert!(art.sizes[0].cache.contains_key("good"));
        assert!(!art.sizes[0].cache.contains_key("failed"));
        assert_eq!(art.used, 4);
        art.tick(&ctx, true);
        assert!(art.sizes.iter().all(|s| s.cache.is_empty()));
        assert_eq!(art.used, 0);
    }
}
