//! Native audio and video output. Only the loopback relay URL reaches mpv.
use crate::{
    media::{Intro, Part, Subtitle},
    server::Server,
};
use libloading::os::windows::{
    LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32, Library,
};
use std::ffi::{CStr, CString, c_char, c_int, c_ulong, c_void};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{OnceLock, mpsc};
use std::time::{Duration, Instant};
use url::Url;
mod ass;
#[cfg(test)]
#[path = "../qa/audio.rs"]
mod audio_tests;
mod controls;
mod media_info;
mod surface;
#[cfg(test)]
#[path = "../qa/tv_native.rs"]
mod tv_native;
pub(crate) use surface::{MiniCommand, MiniState, Surface};
#[path = "player/remote.rs"]
mod remote;
use controls::{Input, Outcome, Transport};
pub(crate) use remote::Remote;

const DLL: &str = r"moteur\libmpv-2.dll";
const INCOMPATIBLE: &str =
    "Moteur de lecture incompatible. Restaure le dossier moteur de RustFlix.";
const MISSING: &str =
    "Moteur de lecture introuvable. Restaure le dossier moteur dans le répertoire de RustFlix.";
type Handle = *mut c_void;

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PlaybackOptions {
    #[serde(skip)]
    pub(crate) surface: Option<Surface>,
    #[serde(skip)]
    pub previous_title: Option<String>,
    #[serde(skip)]
    pub previous_request: Option<std::sync::Arc<AtomicBool>>,
    #[serde(skip)]
    pub download_item: Option<serde_json::Value>,
    #[serde(skip)]
    pub download_available: bool,
    #[serde(skip)]
    pub(crate) remote: Remote,
    #[serde(skip)]
    pub next_title: Option<String>,
    #[serde(skip)]
    pub live: bool,
    // Chosen from the Plex route for this queue. All URLs seen by mpv are loopback.
    #[serde(skip)]
    pub(crate) distant_server: bool,
    pub software_decoding: bool,
    pub fullscreen: bool,
    pub original_audio: bool,
    pub native_audio: bool,
    pub no_subtitles: bool,
    pub small_cache: bool,
    pub skip_intro: bool,
}

pub(crate) struct ReadAhead {
    pub seconds: u8,
    pub mib: u16,
}

impl ReadAhead {
    pub fn distant(small: bool) -> Self {
        if small {
            Self {
                seconds: 12,
                mib: 24,
            }
        } else {
            // Pull only as much as the time target needs. Even at 80 Mbit/s
            // allow room for one 30 s read timeout before the cache runs dry.
            Self {
                seconds: 90,
                mib: 320,
            }
        }
    }
}

impl PlaybackOptions {
    fn distant_vod(&self) -> bool {
        self.distant_server && !self.live
    }

    fn read_ahead(&self) -> ReadAhead {
        if self.distant_vod() {
            ReadAhead::distant(self.small_cache)
        } else if self.small_cache {
            ReadAhead {
                seconds: 6,
                mib: 24,
            }
        } else {
            ReadAhead {
                seconds: 10,
                mib: 64,
            }
        }
    }
}

fn original_track(tracks: &[u8]) -> Option<u64> {
    let list: serde_json::Value = serde_json::from_slice(tracks).ok()?;
    list.as_array()?.iter().find_map(|track| {
        if track["type"] == "audio" && track["original"] == true && track["commentary"] != true {
            track["id"].as_u64().filter(|id| *id != 0)
        } else {
            None
        }
    })
}

// Public libmpv/client.h ABI v2. Read only the first field of mpv_event_end_file.
#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    reply_userdata: u64,
    data: *const c_void,
}

#[repr(C)]
struct ClientMessage {
    count: c_int,
    args: *const *const c_char,
}

#[derive(Debug)]
enum Signal {
    FileLoaded,
    Ready,
    End(c_int),
    Shutdown,
    CycleSubtitle(bool),
    Input(Input),
    Other,
}

struct Player {
    ctx: Handle,
    init: unsafe extern "C" fn(Handle) -> c_int,
    set: unsafe extern "C" fn(Handle, *const c_char, *const c_char) -> c_int,
    command: unsafe extern "C" fn(Handle, *const *const c_char) -> c_int,
    get: unsafe extern "C" fn(Handle, *const c_char, c_int, *mut c_void) -> c_int,
    free: unsafe extern "C" fn(*mut c_void),
    wait: unsafe extern "C" fn(Handle, f64) -> *const Event,
    destroy: unsafe extern "C" fn(Handle),
}

impl Drop for Player {
    fn drop(&mut self) {
        // SAFETY: sole owner of this non-null mpv_create handle.
        unsafe { (self.destroy)(self.ctx) }
    }
}

fn load_engine() -> Result<Library, &'static str> {
    let exe = std::env::current_exe().map_err(|_| MISSING)?;
    let path = exe.parent().ok_or(MISSING)?.join(DLL);
    #[cfg(any(test, debug_assertions))]
    let path = if path.is_file() {
        path
    } else {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("dist")
            .join(DLL)
    };
    // SAFETY: load the bundled, trusted libmpv via its absolute path only.
    // Never use PATH or the working directory to find it or its dependencies.
    unsafe {
        Library::load_with_flags(
            path,
            LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .map_err(|_| MISSING)
}

impl Player {
    fn new() -> Result<Self, String> {
        // The Windows graphics driver may retain callbacks across sessions.
        // Keep the DLL resident, but release each player when playback ends.
        static ENGINE: OnceLock<Result<Library, &'static str>> = OnceLock::new();
        let dll = ENGINE.get_or_init(load_engine).as_ref().map_err(|e| *e)?;
        // SAFETY: exact client.h signatures, checked major version. Resolve
        // everything before allocation and retain the module for process life.
        unsafe {
            let version = dll
                .get::<unsafe extern "C" fn() -> c_ulong>("mpv_client_api_version")
                .map_err(|_| INCOMPATIBLE)?;
            if version() >> 16 != 2 {
                return Err(INCOMPATIBLE.into());
            }
            let create = dll
                .get::<unsafe extern "C" fn() -> Handle>("mpv_create")
                .map_err(|_| INCOMPATIBLE)?;
            let init = *dll.get("mpv_initialize").map_err(|_| INCOMPATIBLE)?;
            let set = *dll.get("mpv_set_option_string").map_err(|_| INCOMPATIBLE)?;
            let command = *dll.get("mpv_command").map_err(|_| INCOMPATIBLE)?;
            let get = *dll.get("mpv_get_property").map_err(|_| INCOMPATIBLE)?;
            let free = *dll.get("mpv_free").map_err(|_| INCOMPATIBLE)?;
            let wait = *dll.get("mpv_wait_event").map_err(|_| INCOMPATIBLE)?;
            let destroy = *dll.get("mpv_terminate_destroy").map_err(|_| INCOMPATIBLE)?;
            let ctx = create();
            if ctx.is_null() {
                return Err("Impossible de créer le lecteur multimédia.".into());
            }
            Ok(Self {
                ctx,
                init,
                set,
                command,
                get,
                free,
                wait,
                destroy,
            })
        }
    }

    fn option(&self, name: &CStr, value: &CStr) -> Result<(), String> {
        // SAFETY: valid handle and terminated strings borrowed for this call.
        if unsafe { (self.set)(self.ctx, name.as_ptr(), value.as_ptr()) } < 0 {
            return Err(format!(
                "Option de lecture indisponible ({})",
                name.to_string_lossy()
            ));
        }
        Ok(())
    }

    fn dialogue_stereo(&self) -> Result<(), String> {
        // Keep the centre channel separate until the mixer, even on AC-3.
        // The filter renegotiates its input when the selected track changes.
        self.option(c"ad-lavc-downmix", c"no")?;
        self.option(c"audio-channels", c"stereo")?;
        // Relative to the usual 0.707, centre +6 dB and surrounds -3 dB.
        // Mix in float with headroom, then limit only peaks above full scale.
        // Compensate lookahead so the filter doesn't shift dialogue vs video.
        self.option(
            c"af",
            c"lavfi=[aresample=ochl=stereo:center_mix_level=1.414:surround_mix_level=0.5:osf=fltp:rematrix_maxval=4,alimiter=limit=1:level=false:latency=true]",
        )
    }

    fn start(
        &self,
        url: &CStr,
        title: &str,
        start_ms: u64,
        options: &PlaybackOptions,
    ) -> Result<(), String> {
        self.configure(options)?;
        self.initialize()?;
        self.load(url, title, start_ms)
    }

    fn configure(&self, options: &PlaybackOptions) -> Result<(), String> {
        // These budgets cover compressed packets, not GPU textures or decoded frames.
        let limits = options.read_ahead();
        let ahead = CString::new(format!("{}MiB", limits.mib)).unwrap();
        let seconds = CString::new(limits.seconds.to_string()).unwrap();
        let back = if options.small_cache {
            c"4MiB"
        } else {
            c"8MiB"
        };
        if options.distant_vod() {
            // Build up spare time in the background. Only wait for a refill
            // after an underrun, never on every start or seek.
            self.option(c"cache", c"yes")?;
            self.option(c"cache-pause", c"yes")?;
            self.option(c"cache-pause-initial", c"no")?;
            self.option(c"cache-pause-wait", c"2")?;
        }
        // Live TV can wait for a long HLS segment and retry a CDN request.
        // Let the relay expire before abandoning its local socket.
        let timeout = if options.live {
            c"55"
        } else if options.distant_vod() {
            // A 30 s upstream read can be followed by a validated range
            // request or one more read on the same connection.
            c"65"
        } else {
            c"15"
        };
        for (name, value) in [
            (c"config", c"no"),
            (c"terminal", c"no"),
            (c"load-scripts", c"no"),
            (c"ytdl", c"no"),
            (c"access-references", c"no"),
            (c"drag-and-drop", c"no"),
            (c"autoload-files", c"no"),
            (c"save-watch-history", c"no"),
            (c"save-position-on-quit", c"no"),
            (c"resume-playback", c"no"),
            (c"network-timeout", timeout),
            (c"curl-max-redirects", c"0"),
            (c"curl-buffer-size", c"1MiB"),
            (c"cache-on-disk", c"no"),
            (c"demuxer-donate-buffer", c"no"),
            (c"demuxer-max-bytes", &ahead),
            (c"demuxer-max-back-bytes", back),
            (c"demuxer-readahead-secs", &seconds),
            (c"cache-secs", &seconds),
            (c"input-default-bindings", c"yes"),
            (c"input-vo-keyboard", c"yes"),
            (c"input-cursor", c"yes"),
            (c"osc", c"no"),
            (c"cursor-autohide", c"2900"),
            (c"osd-font", c"Segoe UI Semibold"),
            (c"osd-font-size", c"25"),
            (c"osd-bar", c"no"),
            // Stay alive between files, including while Plex opens the next relay.
            (c"idle", c"yes"),
            (c"force-window", c"yes"),
            (
                c"hwdec",
                if options.software_decoding {
                    c"no"
                } else {
                    c"auto-safe"
                },
            ),
            (
                c"fullscreen",
                if options.fullscreen && !options.embedded() {
                    c"yes"
                } else {
                    c"no"
                },
            ),
            (c"autofit", c"85%x85%"),
            (c"autofit-smaller", c"50%x50%"),
            (c"title", c"${media-title} — RustFlix"),
        ] {
            self.option(name, value)?;
        }
        if let Some(host) = &options.surface {
            if host.window() == 0 {
                return Err("Surface de lecture indisponible.".into());
            }
            let id = CString::new(host.window().to_string()).unwrap();
            self.option(c"wid", &id)?;
        } else if !cfg!(test) {
            return Err("La fenêtre de lecture de RustFlix est indisponible.".into());
        }
        if let Some((volume, muted)) = options.surface.as_ref().and_then(Surface::sound) {
            let level = CString::new(volume.to_string()).map_err(|_| "Volume incorrect.")?;
            self.option(c"volume", &level)?;
            self.option(c"mute", if muted { c"yes" } else { c"no" })?;
        }
        if !options.native_audio {
            self.dialogue_stereo()?;
        }
        if options.original_audio {
            // Wait for the track list so the user won't hear the dub first.
            self.option(c"pause", c"yes")?;
        } else {
            self.option(c"alang", c"fr,fra,fre")?;
        }
        if options.no_subtitles {
            self.option(c"sid", c"no")?;
            self.option(c"secondary-sid", c"no")?;
        } else {
            self.option(c"slang", c"fr,fra,fre")?;
        }
        Ok(())
    }

    fn initialize(&self) -> Result<(), String> {
        // SAFETY: exclusive session on the playback thread, initialized once.
        if unsafe { (self.init)(self.ctx) } < 0 {
            return Err("Le moteur de lecture n’a pas pu démarrer.".into());
        }
        Ok(())
    }

    fn load(&self, url: &CStr, title: &str, start_ms: u64) -> Result<(), String> {
        let title = CString::new(title).map_err(|_| "Titre du média invalide.")?;
        // Reset the resume offset even when the previous item started partway through.
        // "none" also works for non-seekable live and converted streams.
        let start = CString::new(format!("{}.{:03}", start_ms / 1000, start_ms % 1000)).unwrap();
        let start = if start_ms == 0 { c"none" } else { &start };
        if !self.run(&[c"set", c"force-media-title", &title])
            || !self.run(&[c"set", c"start", start])
            || !self.run(&[c"loadfile", url])
        {
            return Err("Impossible de lancer la lecture.".into());
        }
        Ok(())
    }

    fn next(
        &self,
        url: &CStr,
        title: &str,
        start_ms: u64,
        options: &PlaybackOptions,
    ) -> Result<(), String> {
        // Track numbers belong to a file. Keep the actual window, fullscreen,
        // volume, mute and playback speed, but reselect tracks for each file.
        for (name, value) in [
            (
                c"pause",
                if options.original_audio {
                    c"yes"
                } else {
                    c"no"
                },
            ),
            (c"aid", c"auto"),
            (c"sid", if options.no_subtitles { c"no" } else { c"auto" }),
        ] {
            if !self.run(&[c"set", name, value]) {
                return Err("Impossible de préparer le titre suivant.".into());
            }
        }
        self.load(url, title, start_ms)
    }

    fn stop_file(&self) -> bool {
        // Skip can happen while paused or still opening the file. Consume its
        // END_FILE here so it cannot be mistaken for the end of the next title.
        self.run(&[c"stop"]);
        let closing = Instant::now();
        while closing.elapsed() < Duration::from_secs(2) {
            if matches!(self.signal(0.05), Signal::End(_) | Signal::Shutdown) {
                return true;
            }
        }
        false
    }

    fn tracks<T>(&self, extract: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        self.property(c"track-list", extract)
    }

    fn json(&self, name: &CStr) -> serde_json::Value {
        self.property(name, |data| serde_json::from_slice(data).ok())
            .unwrap_or_default()
    }

    fn property<T>(&self, name: &CStr, extract: impl FnOnce(&[u8]) -> Option<T>) -> Option<T> {
        let mut data: *mut c_char = ptr::null_mut();
        // SAFETY: MPV_FORMAT_STRING (1) writes an allocated C string to a
        // char** on success. Extract owned data, then release exactly once.
        unsafe {
            if (self.get)(self.ctx, name.as_ptr(), 1, ptr::from_mut(&mut data).cast()) >= 0
                && !data.is_null()
            {
                let id = extract(CStr::from_ptr(data).to_bytes());
                (self.free)(data.cast());
                id
            } else {
                None
            }
        }
    }

    fn choose_audio(&self) -> Result<(), String> {
        let id = self.tracks(original_track);
        // If the file has no original-language marker, leave its default selected.
        if let Some(id) = id {
            let value = CString::new(id.to_string()).map_err(|_| "Numéro de piste invalide.")?;
            if !self.run(&[c"set", c"aid", &value]) {
                return Err("Impossible de sélectionner la piste audio d’origine.".into());
            }
        }
        if !self.run(&[c"set", c"pause", c"no"]) {
            return Err("Impossible de démarrer la lecture audio.".into());
        }
        Ok(())
    }

    fn set_number(&self, property: &CStr, value: f64) {
        let v = CString::new(value.to_string()).unwrap();
        self.run(&[c"set", property, &v]);
    }

    fn run(&self, command: &[&CStr]) -> bool {
        let mut args: Vec<_> = command.iter().map(|arg| arg.as_ptr()).collect();
        args.push(ptr::null());
        // SAFETY: null-terminated argument array, with live C strings. mpv
        // copies arguments before returning from this synchronous command.
        unsafe { (self.command)(self.ctx, args.as_ptr()) >= 0 }
    }

    fn signal(&self, timeout: f64) -> Signal {
        // SAFETY: mpv_wait_event always returns an event, valid up to the
        // next call. Each payload is read only for its documented event id.
        // A nonempty mpv_event_client_message guarantees a non-null argv[0].
        unsafe {
            let event = &*(self.wait)(self.ctx, timeout);
            match event.id {
                1 => Signal::Shutdown,
                7 if !event.data.is_null() => Signal::End(*event.data.cast::<c_int>()),
                8 => Signal::FileLoaded,
                16 if !event.data.is_null() => {
                    let message = &*event.data.cast::<ClientMessage>();
                    if message.count == 1 {
                        match CStr::from_ptr(*message.args).to_bytes() {
                            b"luma-sub-next" => Signal::CycleSubtitle(true),
                            b"luma-sub-prev" => Signal::CycleSubtitle(false),
                            name => Input::from_message(name).map_or(Signal::Other, Signal::Input),
                        }
                    } else if message.count >= 3
                        && CStr::from_ptr(*message.args) == c"key-binding"
                        && CStr::from_ptr(*message.args.add(1)) == c"luma-click"
                    {
                        // script-binding gives separate presses and releases during a drag.
                        match CStr::from_ptr(*message.args.add(2)).to_bytes().first() {
                            Some(b'd') => Signal::Input(Input::Down),
                            Some(b'u') => Signal::Input(Input::Up),
                            Some(b'p') => Signal::Input(Input::Click),
                            _ => Signal::Other,
                        }
                    } else {
                        Signal::Other
                    }
                }
                21 => Signal::Ready, // MPV_EVENT_PLAYBACK_RESTART
                _ => Signal::Other,
            }
        }
    }

    fn milliseconds(&self, name: &CStr) -> Option<u64> {
        self.number(name)
            .filter(|s| *s >= 0.)
            .map(|seconds| (seconds * 1000.).round() as u64)
    }

    fn number(&self, name: &CStr) -> Option<f64> {
        let mut seconds = 0.0_f64;
        // SAFETY: MPV_FORMAT_DOUBLE (5) writes one C double to this slot.
        let status = unsafe {
            (self.get)(
                self.ctx,
                name.as_ptr(),
                5,
                ptr::from_mut(&mut seconds).cast(),
            )
        };
        (status >= 0 && seconds.is_finite()).then_some(seconds)
    }

    fn flag(&self, name: &CStr) -> bool {
        let mut value: c_int = 0;
        // SAFETY: MPV_FORMAT_FLAG (3) writes one C int to this slot.
        let status =
            unsafe { (self.get)(self.ctx, name.as_ptr(), 3, ptr::from_mut(&mut value).cast()) };
        status >= 0 && value != 0
    }

    fn sid(&self) -> i64 {
        let mut id = 0_i64;
        // SAFETY: MPV_FORMAT_INT64 (4) writes a single int64_t.
        let status =
            unsafe { (self.get)(self.ctx, c"sid".as_ptr(), 4, ptr::from_mut(&mut id).cast()) };
        if status >= 0 { id.max(0) } else { 0 }
    }
}

// Keep embedded tracks in mpv. Hold at most one external track in the player
// and run at most one bounded fetch, even if J is pressed many times quickly.
struct Captions<'a> {
    server: &'a Server,
    tracks: &'a [Subtitle],
    embedded: Vec<i64>,
    cursor: usize, // 0 = off, then embedded tracks, then external tracks
    observed: i64,
    attached: Option<(usize, i64)>,
    loading: Option<(usize, mpsc::Receiver<Result<CString, String>>)>,
}

impl<'a> Captions<'a> {
    fn start(player: &Player, server: &'a Server, tracks: &'a [Subtitle], disabled: bool) -> Self {
        let (embedded, has_french) = player
            .tracks(|data| {
                let list: serde_json::Value = serde_json::from_slice(data).ok()?;
                let mut ids = Vec::new();
                let mut french = false;
                for sub in list.as_array()?.iter().filter(|v| v["type"] == "sub") {
                    if let Some(id) = sub["id"].as_i64() {
                        ids.push(id);
                        french |= sub["selected"] == true
                            && matches!(sub["lang"].as_str(), Some("fr" | "fre" | "fra"));
                    }
                }
                Some((ids, french))
            })
            .unwrap_or_default();
        let mut menu = Self {
            server,
            tracks,
            embedded,
            cursor: 0,
            observed: 0,
            attached: None,
            loading: None,
        };
        menu.observe(player);
        player.run(&[
            c"define-section",
            c"luma-subs",
            c"j script-message luma-sub-next\nJ script-message luma-sub-prev",
            c"force",
        ]);
        player.run(&[c"enable-section", c"luma-subs"]);
        if !disabled
            && let Some((index, _)) = tracks
                .iter()
                .enumerate()
                .filter(|(_, s)| s.language == "fra" && (!has_french || s.selected))
                .min_by_key(|(_, s)| !s.selected)
        {
            menu.cursor = menu.embedded.len() + 1 + index;
            menu.select(player);
        }
        menu
    }

    fn observe(&mut self, player: &Player) {
        let id = player.sid();
        if id != self.observed {
            self.observed = id;
            self.cursor = self
                .embedded
                .iter()
                .position(|v| *v == id)
                .map(|pos| pos + 1)
                .or_else(|| {
                    self.attached
                        .filter(|(_, sid)| *sid == id)
                        .map(|(index, _)| index)
                })
                .unwrap_or(0);
        }
    }

    fn step(&mut self, player: &Player, forward: bool) {
        self.observe(player);
        let count = self.embedded.len() + self.tracks.len() + 1;
        self.cursor = (self.cursor + if forward { 1 } else { count - 1 }) % count;
        let label = if self.cursor == 0 {
            "Sous-titres désactivés".into()
        } else if let Some(id) = self.embedded.get(self.cursor - 1) {
            format!("Sous-titres intégrés · piste {id}")
        } else {
            self.tracks[self.cursor - 1 - self.embedded.len()]
                .label
                .clone()
        };
        if let Ok(message) = CString::new(label) {
            player.run(&[c"show-text", &message, c"1300"]);
        }
        self.select(player);
    }

    fn select(&mut self, player: &Player) {
        let sid = if self.cursor == 0 {
            Some("no".to_owned())
        } else if let Some(id) = self.embedded.get(self.cursor - 1) {
            Some(id.to_string())
        } else {
            self.attached
                .filter(|(index, _)| *index == self.cursor)
                .map(|(_, sid)| sid.to_string())
        };
        if let Some(id) = sid {
            if let Ok(value) = CString::new(id) {
                player.run(&[c"set", c"sid", &value]);
                self.observed = player.sid();
            }
        } else if self.loading.is_none() {
            let sub = self.tracks[self.cursor - 1 - self.embedded.len()].clone();
            let server = self.server.clone();
            let (tx, rx) = mpsc::channel();
            self.loading = Some((self.cursor, rx));
            let _ = std::thread::Builder::new()
                .name("sous-titres".into())
                .spawn(move || {
                    let _ = tx.send(sub.load(&server));
                });
        }
    }

    fn poll(&mut self, player: &Player) {
        let Some((index, rx)) = &self.loading else {
            return;
        };
        let data = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => None,
            Ok(result) => result.ok(),
        };
        let index = *index;
        self.loading = None;
        // Respect changes made from mpv's on-screen controls during a fetch.
        self.observe(player);
        if index != self.cursor {
            self.select(player);
            return;
        }
        let sub = &self.tracks[index - 1 - self.embedded.len()];
        if let (Some(data), Ok(title), Ok(lang)) = (
            data,
            CString::new(sub.label.as_str()),
            CString::new(sub.language.as_str()),
        ) {
            if let Some((_, id)) = self.attached.take()
                && let Ok(value) = CString::new(id.to_string())
            {
                player.run(&[c"sub-remove", &value]);
            }
            if player.run(&[c"sub-add", &data, c"select", &title, &lang]) {
                self.observed = player.sid();
                if self.observed > 0 {
                    self.attached = Some((index, self.observed));
                    return;
                }
            }
        }
        // The menu must reflect the actual track if a Plex fetch failed.
        self.observed = -1;
        self.observe(player);
        player.run(&[
            c"show-text",
            c"Sous-titres indisponibles. J pour changer de piste.",
        ]);
    }
}

fn relay_url(value: &str) -> Result<CString, String> {
    let invalid = "Adresse du flux local invalide.";
    let url = Url::parse(value).map_err(|_| invalid)?;
    if url.scheme() != "http"
        || url.host_str() != Some("127.0.0.1")
        || url.port().is_none_or(|port| port == 0)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
        || url.path() == "/"
    {
        return Err(invalid.into());
    }
    CString::new(url.as_str()).map_err(|_| invalid.into())
}

fn reached_end(reason: c_int, started: bool, position: u64, duration: u64) -> Result<bool, String> {
    match reason {
        2 | 3 => Ok(false), // MPV_END_FILE_REASON_STOP or QUIT
        // mpv can also signal EOF on a truncated download.
        0 if started && duration > position.saturating_add(3000) => {
            Err("Le flux s’est arrêté avant la fin. Vérifie la connexion au serveur.".into())
        }
        0 if started => Ok(true),
        _ => Err("Lecture impossible. Vérifie le fichier et l’accès au serveur Plex.".into()),
    }
}

/// One native player for the lifetime of a queue, owned by its worker thread.
pub struct Playback<'a> {
    player: Option<Player>,
    pub stop: &'a AtomicBool,
}

impl<'a> Playback<'a> {
    pub fn new(stop: &'a AtomicBool) -> Self {
        Self { player: None, stop }
    }

    pub fn play(
        &mut self,
        url: &str,
        title: &str,
        start_ms: u64,
        options: &PlaybackOptions,
        source: Option<(&Server, &Part)>,
        progress: impl FnMut(&str, u64, u64),
    ) -> Result<bool, String> {
        let url = relay_url(url)?;
        if self.stop.load(Ordering::Acquire) {
            return Ok(false);
        }
        let player = match &self.player {
            Some(player) => {
                player.next(&url, title, start_ms, options)?;
                player
            }
            None => {
                let player = Player::new()?;
                player.start(&url, title, start_ms, options)?;
                self.player.insert(player)
            }
        };
        let result = play_inner(
            player, title, start_ms, options, source, self.stop, progress,
        );
        if options.live && result.is_err() {
            // A late END_FILE from an unresponsive station must not affect
            // the next channel when the user has already requested a switch.
            self.player = None;
        }
        result
    }
}

fn intro_target(
    marker: &mut Option<Intro>,
    position: u64,
    duration: u64,
    paused: bool,
) -> Option<u64> {
    let intro = (*marker)?;
    if position >= intro.end || (duration > 0 && intro.end >= duration) {
        *marker = None;
    } else if position >= intro.start && duration > 0 && !paused {
        // Consume once, even if a seek fails or the user later rewinds.
        *marker = None;
        return Some(intro.end);
    }
    None
}

#[derive(Default)]
struct StallGuard {
    refilling: bool,
}

impl StallGuard {
    fn expired(
        &mut self,
        idle: Duration,
        remote_vod: bool,
        buffering: impl FnOnce() -> bool,
    ) -> bool {
        if idle <= Duration::from_secs(45) {
            self.refilling = false;
            return false;
        }
        // Two 30 s reads can outlast the usual hang check. Keep the grace
        // period until motion returns: mpv may clear paused-for-cache just
        // before the first frame. Never extend the deadline on each poll.
        self.refilling = remote_vod && (self.refilling || buffering());
        !self.refilling || idle > Duration::from_secs(70)
    }
}

fn play_inner(
    player: &Player,
    title: &str,
    start_ms: u64,
    options: &PlaybackOptions,
    source: Option<(&Server, &Part)>,
    stop: &AtomicBool,
    mut progress: impl FnMut(&str, u64, u64),
) -> Result<bool, String> {
    let mut intro = source
        .and_then(|(_, part)| part.intro)
        .filter(|m| options.skip_intro && start_ms < m.end);
    let opened = Instant::now();
    let mut sent = opened;
    let mut last_motion = opened;
    let mut stall = StallGuard::default();
    let mut state = "";
    let mut position = start_ms;
    let mut duration = 0;
    let mut started = false;
    let mut ended = false;
    let mut captions = None;
    let mut transport: Option<Transport> = None;
    let mut remote = None;
    let mut input_session = None;
    let result = loop {
        if stop.load(Ordering::Acquire) {
            break Ok(false);
        }
        let signal = match (&options.surface, transport.as_mut()) {
            // Host input arrives outside the mpv event queue. Bound the first
            // response time even when the controls have faded out.
            (Some(host), Some(ui)) => host
                .dispatch(player, ui)
                .unwrap_or_else(|| player.signal(ui.timeout().min(0.05))),
            _ => player.signal(transport.as_ref().map_or(0.2, Transport::timeout)),
        };
        ended = matches!(signal, Signal::End(_) | Signal::Shutdown);
        // A stop requested while waiting must take precedence over a simultaneous EOF.
        if stop.load(Ordering::Acquire) {
            break Ok(false);
        }
        match signal {
            Signal::Shutdown => break Ok(false),
            Signal::End(reason) => {
                let end = reached_end(reason, started, position, duration);
                if options.live && end.is_err() {
                    break Err("Le direct est indisponible. Réessayez dans un instant.".into());
                }
                if matches!(end, Ok(true)) && duration > 0 {
                    position = duration;
                }
                break end;
            }
            Signal::FileLoaded => {
                if options.original_audio {
                    player.choose_audio()?;
                }
                if let Some((server, part)) = source
                    && !part.subtitles.is_empty()
                {
                    captions = Some(Captions::start(
                        player,
                        server,
                        &part.subtitles,
                        options.no_subtitles,
                    ));
                }
            }
            Signal::CycleSubtitle(forward) => {
                if let Some(menu) = &mut captions {
                    menu.step(player, forward);
                } else {
                    player.run(&[c"cycle", c"sid", if forward { c"up" } else { c"down" }]);
                }
            }
            Signal::Ready => {
                if !started {
                    transport = Some(Transport::start(player, title, options, captions.as_ref()));
                    input_session = options.surface.as_ref().map(Surface::listen);
                    remote = Some(options.remote.attach());
                    started = true;
                }
                last_motion = Instant::now();
            }
            Signal::Input(key) => {
                if let Some(ui) = &mut transport {
                    match ui.input(player, captions.as_mut(), key) {
                        Outcome::Continue => {}
                        Outcome::Reduce => {
                            if let Some(host) = &options.surface {
                                host.reduce();
                            }
                        }
                        Outcome::Stop => break Ok(false),
                        Outcome::Previous => {
                            if let Some(request) = &options.previous_request {
                                request.store(true, Ordering::Release);
                                stop.store(true, Ordering::Release);
                                break Ok(false);
                            }
                        }
                        Outcome::Download => {
                            if let (Some(surface), Some(item)) =
                                (&options.surface, &options.download_item)
                            {
                                surface.download(item);
                            }
                        }
                        Outcome::Fullscreen => {
                            if let Some(host) = &options.surface {
                                host.set_fullscreen(!host.fullscreen());
                            }
                        }
                        Outcome::Next => {
                            // The queue consumes the same interruption as the library's Next button.
                            stop.store(true, Ordering::Release);
                            break Ok(false);
                        }
                    }
                }
            }
            Signal::Other => {}
        }
        if !started {
            if opened.elapsed() > Duration::from_secs(40) {
                if options.live {
                    break Err(
                        "Le direct met trop longtemps à démarrer. Vérifiez votre connexion.".into(),
                    );
                }
                break Err(
                    "La lecture met trop longtemps à démarrer. Vérifie la connexion au serveur."
                        .into(),
                );
            }
            continue;
        }
        // A fast local server may answer before mpv has applied its startup
        // track selection. Attach only after the first playback restart.
        if let Some(menu) = &mut captions {
            menu.poll(player);
        }
        if let Some(ms) = player.milliseconds(c"time-pos")
            && position != ms
        {
            position = ms;
            last_motion = Instant::now();
        }
        if duration == 0 {
            duration = player.milliseconds(c"duration").unwrap_or(0);
        }
        let paused = player.flag(c"pause");
        if let Some(ui) = &mut transport {
            if let Some(channel) = &remote {
                channel.poll(|action, args| ui.remote(player, captions.as_mut(), action, args));
            }
            ui.update(player, captions.as_mut(), position, duration, paused);
        }
        if let Some(target) = intro_target(&mut intro, position, duration, paused)
            && let Ok(seconds) = CString::new(format!("{}.{:03}", target / 1000, target % 1000))
            && player.run(&[c"seek", &seconds, c"absolute+exact"])
        {
            player.run(&[c"show-text", c"Intro passée", c"1200"]);
        }
        let current = if paused {
            last_motion = Instant::now();
            "paused"
        } else if stall.expired(last_motion.elapsed(), options.distant_vod(), || {
            player.flag(c"paused-for-cache")
        }) {
            if options.live {
                break Err("Le direct ne répond plus. Vérifiez votre connexion.".into());
            }
            break Err("Le flux ne répond plus. Vérifie la connexion au serveur.".into());
        } else {
            "playing"
        };
        if state != current || sent.elapsed() >= Duration::from_secs(5) {
            state = current;
            sent = Instant::now();
            progress(state, position, duration);
        }
    };
    drop(input_session);
    drop(remote);
    if started {
        if let Some(host) = &options.surface {
            host.remember_sound(player);
        }
        progress("stopped", position, duration);
    }
    if let Some(mut ui) = transport {
        ui.clear(player);
    }
    if captions.is_some() {
        player.run(&[c"disable-section", c"luma-subs"]);
    }
    if !ended && !player.stop_file() && options.live {
        return Err("La chaîne précédente n’a pas répondu à temps.".into());
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_ahead_is_bounded_and_only_extends_remote_on_demand_playback() {
        for (small, local, distant) in [(false, (10, 64), (90, 320)), (true, (6, 24), (12, 24))] {
            let mut opts = PlaybackOptions {
                small_cache: small,
                ..Default::default()
            };
            let limits = |opts: &PlaybackOptions| {
                let ahead = opts.read_ahead();
                (ahead.seconds, ahead.mib)
            };
            assert_eq!(limits(&opts), local);
            opts.distant_server = true;
            assert_eq!(limits(&opts), distant);
            opts.live = true;
            assert_eq!(limits(&opts), local);
            let restored: PlaybackOptions =
                serde_json::from_value(serde_json::to_value(opts).unwrap()).unwrap();
            assert!(!restored.live && !restored.distant_server);
            assert_eq!(limits(&restored), local);
        }
    }

    #[test]
    fn only_a_remote_refill_can_outlast_the_normal_stall_limit() {
        let mut stall = StallGuard::default();
        let seconds = Duration::from_secs;
        assert!(stall.expired(seconds(46), false, || true));
        assert!(!stall.expired(seconds(45), true, || panic!("no polling during playback")));
        assert!(stall.expired(seconds(46), true, || false));
        assert!(!stall.expired(seconds(46), true, || true));
        assert!(!stall.expired(seconds(65), true, || false));
        assert!(!stall.expired(Duration::ZERO, true, || false));
        assert!(stall.expired(seconds(46), true, || false));
        assert!(!stall.expired(seconds(46), true, || true));
        assert!(stall.expired(seconds(71), true, || true));
    }

    #[test]
    fn only_a_local_relay_can_feed_the_native_player() {
        assert!(relay_url("http://127.0.0.1:49152/video/123").is_ok());
        for other in [
            "file:///C:/test.mp4",
            "http://127.0.0.1:1234@outside.example.com/media",
            "http://user:pass@127.0.0.1:1234/video",
            "http://127.0.0.1:1234/video?X-Plex-Token=private",
            "http://127.0.0.1:4567/",
            "https://example.com/media",
        ] {
            assert!(relay_url(other).is_err());
        }
    }

    #[test]
    fn cancelled_before_loading_does_not_report_playback() {
        let mut events = 0;
        let result = Playback::new(&AtomicBool::new(true)).play(
            "http://127.0.0.1:49152/test",
            "Test",
            0,
            &PlaybackOptions::default(),
            None,
            |_, _, _| events += 1,
        );
        assert_eq!(result, Ok(false));
        assert_eq!(events, 0);
    }

    #[test]
    fn only_a_normal_end_advances_the_queue() {
        assert_eq!(reached_end(0, true, 6950, 7000), Ok(true));
        assert_eq!(reached_end(0, true, 6950, 0), Ok(true));
        assert_eq!(reached_end(2, true, 6999, 7000), Ok(false));
        assert_eq!(reached_end(3, false, 0, 0), Ok(false));
        assert!(reached_end(0, true, 1000, 7000).is_err());
        assert!(reached_end(0, false, 0, 0).is_err());
        assert!(reached_end(4, true, 7000, 7000).is_err());
    }

    #[test]
    fn older_settings_keep_the_defaults_for_new_options() {
        let opts: PlaybackOptions = serde_json::from_str(r#"{"fullscreen":true}"#).unwrap();
        assert!(opts.fullscreen);
        assert!(!opts.software_decoding && !opts.small_cache);
        assert!(!opts.original_audio && !opts.no_subtitles);
        assert!(!opts.native_audio);
        assert!(!opts.skip_intro);
    }

    #[test]
    fn skip_intro_is_once_only_and_respects_pause_and_rewind() {
        let marker = Some(Intro {
            start: 1000,
            end: 3200,
        });
        let mut current = marker;
        assert_eq!(intro_target(&mut current, 999, 5000, false), None);
        assert_eq!(intro_target(&mut current, 1000, 5000, true), None);
        assert_eq!(intro_target(&mut current, 1042, 5000, false), Some(3200));
        assert_eq!(intro_target(&mut current, 1000, 5000, false), None);
        for (pos, duration) in [(3200, 5000), (3500, 5000), (1200, 3000)] {
            let mut current = marker;
            assert_eq!(intro_target(&mut current, pos, duration, false), None);
            assert_eq!(intro_target(&mut current, 1300, 5000, false), None);
        }
    }

    #[test]
    fn soundtrack_selection_uses_the_original_marker_only_for_audio() {
        assert_eq!(
            original_track(
                br#"[
                {"type":"video","id":9,"original":true},
                {"type":"audio","id":1,"default":true},
                {"type":"audio","id":2,"original":true,"commentary":true},
                {"type":"audio","id":3,"original":true}
            ]"#
            ),
            Some(3)
        );
        assert_eq!(original_track(br#"[{"type":"audio","id":1}]"#), None);
    }
}
