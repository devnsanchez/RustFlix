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

type Key = (String, Size);
type Answer = (u64, Key, Option<ColorImage>);
type Bounds = (u32, u32);
type Task = (u64, Key, Server, bool);

const TMDB: &str = "https://image.tmdb.org/t/p/";

// Plex can supply named images instead of the legacy thumb and art fields.
// Callers validate each candidate against their own server or CDN policy.
pub(crate) fn variants(item: &serde_json::Value, poster: bool) -> impl Iterator<Item = &str> {
    item["Image"]
        .as_array()
        .into_iter()
        .flatten()
        .take(32)
        .filter(move |image| {
            matches!(
                (poster, image["type"].as_str()),
                (true, Some("coverPoster" | "poster"))
                    | (false, Some("background" | "art" | "backdrop"))
            )
        })
        .filter_map(|image| image["url"].as_str())
}

// Discover sometimes wraps the original in its public image transcoder.
// Extract just that source, never forward a supplied query or a token.
pub(crate) fn plex_poster(raw: &str) -> Option<String> {
    plex_image(raw, 500)
}

fn plex_image(raw: &str, width: u32) -> Option<String> {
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
        // Keep a small canonical URL on list items. Select a CDN rendition
        // from the actual display target only after validating the source.
        let rendition = match width {
            ..=500 => "w500",
            501..=780 => "w780",
            781..=1280 => "w1280",
            _ => "original",
        };
        return Some(format!("{TMDB}{rendition}/{name}.{extension}"));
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
pub(crate) fn public_poster(raw: &str, width: u32) -> Option<String> {
    if let Some(path) = raw.strip_prefix(JUSTWATCH) {
        let (id, slug) = path.strip_suffix(".jpg")?.split_once("/s332/")?;
        return justwatch_url(id, slug);
    }
    plex_image(raw, width)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Size {
    Grid,
    Wide,
    Poster,
    FullHd,
    Qhd,
    UltraHd,
}

impl Size {
    // Discrete tiers avoid issuing a request for each pixel while resizing.
    fn backdrop(width: f32, small: bool, max_side: usize) -> Self {
        if width > 2560. && !small && max_side >= 3840 {
            Self::UltraHd
        } else if width > 1920. && max_side >= 2560 {
            Self::Qhd
        } else if width > 1280. && max_side >= 1920 {
            Self::FullHd
        } else {
            Self::Wide
        }
    }

    fn bounds(self, small: bool) -> Bounds {
        match self {
            Self::Grid if small => (224, 336),
            Self::Grid => (300, 450),
            Self::Poster if small => (448, 672),
            Self::Poster => (640, 960),
            Self::Wide => (1280, 720),
            Self::FullHd => (1920, 1080),
            Self::Qhd => (2560, 1440),
            Self::UltraHd => (3840, 2160),
        }
    }

    // The full 16:9 image is decoded on a worker. Only the central band
    // needed by the wide banner competes with the grid in the texture LRU.
    fn texture_height(self, small: bool) -> u32 {
        self.bounds(small).1.min(if small { 800 } else { 1080 })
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

// Each resolution can borrow the path as &str. All share one LRU budget.
#[derive(Default)]
struct ArtworkCache {
    cache: HashMap<String, Entry>,
    pending: HashSet<String>,
}

pub struct Art {
    sizes: [ArtworkCache; Size::UltraHd as usize + 1],
    max_side: usize,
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
            Size::Grid.bounds(false)
        },
    )
}

fn decode_bounded(bytes: &[u8], (w, h): Bounds) -> Option<ColorImage> {
    decode_rows(bytes, (w, h), h)
}

fn decode_rows(bytes: &[u8], (w, h): Bounds, max_rows: u32) -> Option<ColorImage> {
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
    let rows = data.height().min(max_rows);
    let size = [data.width() as usize, rows as usize];
    let first = ((data.height() - rows) / 2 * data.width()) as usize;
    let end = first + size[0] * size[1];
    Some(match data {
        // Most JPEGs are already RGB. Write straight into egui's pixels
        // instead of allocating and filling an intermediate RGBA image.
        image::DynamicImage::ImageRgb8(rgb) => {
            ColorImage::from_rgb(size, &rgb.as_raw()[first * 3..end * 3])
        }
        other => ColorImage::from_rgba_unmultiplied(
            size,
            &other.into_rgba8().as_raw()[first * 4..end * 4],
        ),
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
                    let Ok((id, key, server, small)) = next else {
                        return;
                    };
                    if generation.load(Ordering::Acquire) != id {
                        // A new page may have found only obsolete requests in
                        // the full queue. Give it a chance to fill this slot.
                        wake.request_repaint();
                        continue;
                    }
                    let size = key.1.bounds(small);
                    let fetch = |bounds| {
                        let (_, bytes) = server.picture(&key.0, bounds).ok()?;
                        if generation.load(Ordering::Acquire) != id {
                            return None;
                        }
                        decode_rows(&bytes, size, key.1.texture_height(small))
                    };
                    let mut image = fetch(size);
                    // Some originals exceed the byte or decoder limits.
                    if image.is_none()
                        && size.0 > 1280
                        && key.0.starts_with(TMDB)
                        && generation.load(Ordering::Acquire) == id
                    {
                        image = fetch((1280, 720));
                    }
                    if generation.load(Ordering::Acquire) != id {
                        wake.request_repaint();
                        continue;
                    }
                    if out.send((id, key, image)).is_err() {
                        return;
                    }
                    wake.request_repaint();
                }
            });
        }
        Self {
            sizes: Default::default(),
            max_side: ctx.input(|i| i.max_texture_side),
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
        self.max_side = ctx.input(|i| i.max_texture_side);
        if self.small != small {
            self.reset(true);
            self.small = small;
        }
        for (generation, (path, kind), decoded) in self.results.try_iter() {
            if self.serial.load(Ordering::Acquire) != generation {
                continue;
            }
            let size = &mut self.sizes[kind as usize];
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
        self.request(server, path, if wide { Size::Wide } else { Size::Grid })
    }

    pub fn poster(&mut self, server: Option<&Server>, path: &str) -> Option<TextureHandle> {
        self.request(server, path, Size::Poster)
            .or_else(|| self.request(None, path, Size::Grid))
    }

    pub fn backdrop(
        &mut self,
        server: Option<&Server>,
        path: &str,
        width: f32,
    ) -> Option<TextureHandle> {
        let kind = Size::backdrop(width, self.small, self.max_side);
        self.request(server, path, kind)
    }

    fn request(
        &mut self,
        server: Option<&Server>,
        path: &str,
        kind: Size,
    ) -> Option<TextureHandle> {
        if path.is_empty() {
            return None;
        }
        let size = &mut self.sizes[kind as usize];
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
                (path.to_owned(), kind),
                server.clone(),
                self.small,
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
        send.send((0, ("saved".into(), Size::Grid), Some(img.clone())))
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
        assert_eq!(public_poster(url, 640).as_deref(), Some(url));
        assert!(plex_poster(url).is_none());
        assert!(justwatch_poster(url).is_none());
        assert!(public_poster(template, 640).is_none());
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
            assert!(public_poster(bad, 3840).is_none());
        }
    }

    #[test]
    fn reject_garbage_and_bound_posters() {
        assert!(decode(&[0x01, 0x02, 0x03], false).is_none());
        let img = decode(include_bytes!("../assets/horizon.jpg"), false).unwrap();
        assert!(img.width() <= 300 && img.height() <= 450);
        let small = decode_bounded(
            include_bytes!("../assets/horizon.jpg"),
            Size::Grid.bounds(true),
        )
        .unwrap();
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
    fn detail_promotes_cached_thumbnails_and_respects_renderer_limits() {
        let ctx = egui::Context::default();
        let server = Server::local("http://127.0.0.1", "fixture");
        let mut art = Art::new(&ctx);
        let (tx, tasks) = mpsc::sync_channel(4);
        art.tx = tx;
        let (send, results) = mpsc::channel();
        art.results = results;
        let image = ColorImage::new([2, 3], egui::Color32::WHITE);
        send.send((0, ("poster".into(), Size::Grid), Some(image)))
            .unwrap();
        art.tick(&ctx, false);
        assert!(art.poster(None, "uncached").is_none());
        assert!(art.sizes[Size::Poster as usize].cache.is_empty());
        assert!(art.sizes[Size::Poster as usize].pending.is_empty());
        assert!(tasks.try_recv().is_err());
        assert!(art.poster(Some(&server), "uncached").is_none());
        assert_eq!(tasks.try_recv().unwrap().1.1, Size::Poster);
        assert!(tasks.try_recv().is_err());
        let preview = art.poster(Some(&server), "poster").unwrap();
        let (generation, key, _, _) = tasks.try_recv().unwrap();
        assert_eq!(key.1, Size::Poster);
        let image = ColorImage::new([8, 12], egui::Color32::WHITE);
        send.send((generation, key, Some(image))).unwrap();
        art.tick(&ctx, false);
        let poster = art.poster(Some(&server), "poster").unwrap();
        assert_ne!(preview.id(), poster.id());
        assert_eq!(poster.size(), [8, 12]);
        assert_eq!(art.get(None, "poster", false).unwrap().id(), preview.id());

        art.max_side = 4096;
        art.backdrop(Some(&server), "backdrop", 3823.);
        art.backdrop(Some(&server), "backdrop", 3840.);
        assert_eq!(tasks.try_recv().unwrap().1.1, Size::UltraHd);
        assert!(tasks.try_recv().is_err());
        assert_eq!(Size::backdrop(3840., false, 2048), Size::FullHd);
        assert_eq!(Size::backdrop(3840., true, 4096), Size::Qhd);
        assert_eq!(Size::backdrop(1260., false, 4096), Size::Wide);
    }

    #[test]
    fn uhd_jpeg_keeps_full_horizontal_detail_and_only_the_central_band() {
        let mut jpeg = Cursor::new(Vec::new());
        let source = image::RgbImage::from_fn(3840, 2160, |x, y| {
            let level = if (540..1620).contains(&y) && x % 2 == 0 {
                255
            } else {
                0
            };
            image::Rgb([level; 3])
        });
        source
            .write_to(&mut jpeg, image::ImageFormat::Jpeg)
            .unwrap();
        let kind = Size::UltraHd;
        let image = decode_rows(
            jpeg.get_ref(),
            kind.bounds(false),
            kind.texture_height(false),
        )
        .unwrap();
        assert_eq!(image.size, [3840, 1080]);
        for y in [0, 540, 1079] {
            assert!(image[(0, y)].r() > 200);
            assert!(image[(1, y)].r() < 55);
        }
    }

    #[test]
    fn banner_and_poster_share_lru_but_not_textures() {
        let ctx = egui::Context::default();
        let mut art = Art::new(&ctx);
        let (send, results) = mpsc::channel();
        art.results = results;
        let image = ColorImage::new([1, 1], egui::Color32::WHITE);
        for kind in [Size::Grid, Size::Wide] {
            send.send((0, ("same".into(), kind), Some(image.clone())))
                .unwrap();
        }
        art.tick(&ctx, false);
        let banner = art.get(None, "same", true).unwrap();
        let poster = art.get(None, "same", false).unwrap();
        assert_ne!(poster.id(), banner.id());
        for n in 0..89 {
            send.send((0, (n.to_string(), Size::Grid), Some(image.clone())))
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
            let (w, h) = Size::Grid.bounds(small);
            let cost = w as usize * h as usize * size_of::<egui::Color32>();
            // All 48 posters can be visible on a large display.
            assert!(48 * cost <= cache_limit(small));
            let wide = Size::backdrop(3840., small, 4096);
            let bytes = |kind: Size| {
                kind.bounds(small).0 as usize
                    * kind.texture_height(small) as usize
                    * size_of::<egui::Color32>()
            };
            assert!(24 * cost + bytes(wide) + bytes(Size::Poster) <= cache_limit(small));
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
