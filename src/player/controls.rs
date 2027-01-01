//! Transport for the native mpv window. No extra window, video copies or UI thread.
use super::{Captions, PlaybackOptions, Player, ass::*, media_info::MediaInfo};
use crate::style::clock;
use eframe::egui::{Pos2, Rect, pos2, vec2};
use std::ffi::{CStr, CString};
use std::time::Instant;

#[path = "pilot.rs"]
mod pilot;
#[cfg(test)]
#[path = "../../qa/lecteur.rs"]
mod tests;
mod view;

const BINDINGS: &CStr = c"MOUSE_MOVE script-message luma-move
MOUSE_LEAVE script-message luma-leave
MBTN_LEFT script-binding luma-click
MBTN_LEFT_DBL script-message luma-double
MBTN_BACK script-message luma-back
MBTN_FORWARD script-message luma-forward
WHEEL_UP script-message luma-up
WHEEL_DOWN script-message luma-down
ESC script-message luma-escape
LEFT repeatable script-message luma-back
RIGHT repeatable script-message luma-forward
Ctrl+LEFT script-message luma-previous
Ctrl+RIGHT script-message luma-next
q script-message luma-stop
SPACE script-message luma-play
m script-message luma-mute
f script-message luma-full
F11 script-message luma-full
UP repeatable script-message luma-key-up
DOWN repeatable script-message luma-key-down
ENTER script-message luma-enter";

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Input {
    Move,
    Leave,
    Down,
    Up,
    Click,
    Double,
    Escape,
    Wheel(i32),
    Key(i32),
    Enter,
    Seek(i32),
    SeekTo(u64),
    Previous,
    Next,
    Stop,
    Play,
    Mute,
    Full,
}

impl Input {
    pub fn from_message(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"luma-move" => Self::Move,
            b"luma-leave" => Self::Leave,
            b"luma-double" => Self::Double,
            b"luma-escape" => Self::Escape,
            b"luma-up" => Self::Wheel(1),
            b"luma-down" => Self::Wheel(-1),
            b"luma-key-up" => Self::Key(1),
            b"luma-key-down" => Self::Key(-1),
            b"luma-enter" => Self::Enter,
            b"luma-back" => Self::Seek(-10),
            b"luma-forward" => Self::Seek(30),
            b"luma-previous" => Self::Previous,
            b"luma-next" => Self::Next,
            b"luma-stop" => Self::Stop,
            b"luma-play" => Self::Play,
            b"luma-mute" => Self::Mute,
            b"luma-full" => Self::Full,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Menu {
    Options,
    Audio,
    Captions,
    Chapters,
    Speed,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Setting {
    AudioDelay,
    SubDelay,
    SubSize,
}
impl Setting {
    fn property(self) -> &'static CStr {
        match self {
            Self::AudioDelay => c"audio-delay",
            Self::SubDelay => c"sub-delay",
            Self::SubSize => c"sub-scale",
        }
    }

    fn adjust(self, p: &Player, step: i8) {
        let (default, delta, min, max) = match self {
            Self::SubSize => (1., 0.1, 0.5, 2.0),
            Self::AudioDelay => (0., 0.05, -10., 10.),
            Self::SubDelay => (0., 0.1, -60., 60.),
        };
        let current = p.number(self.property()).unwrap_or(default);
        let value = if step == 0 {
            default
        } else {
            (current + f64::from(step) * delta).clamp(min, max)
        };
        p.set_number(self.property(), (value * 100.).round() / 100.);
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Reduce,
    Stop,
    Previous,
    Next,
    Download,
    Play,
    Mute,
    Full,
    Jump(i32),
    Scrub,
    Volume,
    Time,
    Menu(Menu),
    Pick(usize),
    Adjust(Setting, i8),
    Page(i32),
    DismissMenu,
    Panel,
    Picture,
}

#[derive(Clone, Copy)]
struct Hit {
    action: Action,
    rect: Rect,
}

impl Hit {
    fn fraction(self, x: f32) -> f32 {
        ((x - self.rect.left()) / self.rect.width()).clamp(0., 1.)
    }
}

const SPEEDS: [f64; 7] = [0.5, 0.75, 1., 1.25, 1.5, 1.75, 2.];
fn speed_label(speed: f64) -> String {
    format!("{}×", speed.to_string().replace('.', ","))
}

pub(super) struct Transport<'a> {
    title: &'a str,
    options: &'a PlaybackOptions,
    info: MediaInfo,
    hits: Vec<Hit>,
    pointer: Pos2,
    pressed: Option<Hit>,
    menu: Option<Menu>,
    scroll: usize,
    focus: Option<usize>,
    rows: usize,
    pending_click: Option<(Instant, Pos2)>,
    pointer_events: u64,
    pointer_actions: u64,
    touched: Instant,
    last_draw: Option<Instant>,
    size: (f32, f32),
    scale: f32,
    opacity: f32,
    paused: bool,
    duration: u64,
    position: u64,
    remaining: bool,
    seekable: bool,
    speed: f64,
    muted: bool,
    volume: f32,
    full: bool,
    reduced: bool,
    aid: i64,
    sub: usize,
    external: Vec<String>,
    sub_pos: Option<f64>,
    buffering: bool,
    buffer_percent: Option<u8>,
    offsets: [f64; 3],
    last_overlay: String,
    feedback: Option<(Instant, String)>,
}

pub(super) enum Outcome {
    Continue,
    Reduce,
    Stop,
    Previous,
    Next,
    Download,
    Fullscreen,
}

impl<'a> Transport<'a> {
    pub fn start(
        p: &Player,
        title: &'a str,
        options: &'a PlaybackOptions,
        captions: Option<&Captions<'_>>,
    ) -> Self {
        p.run(&[c"define-section", c"luma", BINDINGS, c"force"]);
        p.run(&[c"enable-section", c"luma", c"allow-hide-cursor"]);
        let info = MediaInfo::read(p);
        if info.audio_only && !info.artwork {
            p.run(&[c"set", c"background-color", c"#111419"]);
            if !options.embedded() && !options.fullscreen {
                p.run(&[c"set", c"geometry", c"800x450"]);
            }
        }
        let external = captions
            .map(|c| c.tracks.iter().map(|t| shorten(&t.label, 36)).collect())
            .unwrap_or_default();
        Self::for_media(title, options, info, external)
    }

    fn for_media(
        title: &'a str,
        options: &'a PlaybackOptions,
        info: MediaInfo,
        external: Vec<String>,
    ) -> Self {
        Self {
            title,
            options,
            info,
            external,
            hits: Vec::with_capacity(24),
            pointer: pos2(-1., -1.),
            pressed: None,
            menu: None,
            scroll: 0,
            focus: None,
            rows: 0,
            pending_click: None,
            pointer_events: 0,
            pointer_actions: 0,
            touched: Instant::now(),
            last_draw: None,
            size: (0., 0.),
            scale: 1.,
            opacity: 0.,
            paused: false,
            duration: 0,
            position: 0,
            remaining: false,
            seekable: false,
            speed: 1.,
            volume: 100.,
            muted: false,
            full: false,
            reduced: false,
            aid: 0,
            sub: 0,
            sub_pos: None,
            buffering: false,
            buffer_percent: None,
            offsets: [0., 0., 1.],
            last_overlay: String::new(),
            feedback: None,
        }
    }

    pub fn clear(&mut self, p: &Player) {
        for id in [c"31", c"32"] {
            p.run(&[c"osd-overlay", id, c"none", c""]);
        }
        if let Some(pos) = self.sub_pos.take() {
            p.set_number(c"sub-pos", pos);
        }
        self.hits.clear();
        self.last_overlay.clear();
        self.opacity = 0.;
    }

    fn hit(&self) -> Option<Hit> {
        self.hits
            .iter()
            .rev()
            .find(|h| h.rect.contains(self.pointer))
            .copied()
    }

    fn target(&self) -> Action {
        self.hit().map_or(Action::Picture, |h| h.action)
    }

    fn options_menu(&self) -> impl Iterator<Item = Action> {
        [
            (!self.info.audio.is_empty()).then_some(Action::Menu(Menu::Audio)),
            (!self.info.subs.is_empty() || !self.external.is_empty())
                .then_some(Action::Menu(Menu::Captions)),
            (self.seekable && !self.info.chapters.is_empty())
                .then_some(Action::Menu(Menu::Chapters)),
            (!self.options.live).then_some(Action::Menu(Menu::Speed)),
            (!self.options.live && self.options.download_available).then_some(Action::Download),
        ]
        .into_iter()
        .flatten()
    }

    fn row_action(&self, menu: Menu, index: usize) -> Action {
        if menu == Menu::Options {
            self.options_menu().nth(index).unwrap_or(Action::Panel)
        } else {
            Action::Pick(index)
        }
    }

    fn toggle_menu(&mut self, menu: Menu) {
        self.menu = (self.menu != Some(menu)).then_some(menu);
        self.focus = None;
        self.scroll = 0;
        // The first layout centres the selection using the actual panel height.
        self.rows = 0;
    }

    fn selected(&self, menu: Menu) -> Option<usize> {
        match menu {
            Menu::Options => None,
            Menu::Speed => SPEEDS.iter().position(|v| (v - self.speed).abs() < 0.001),
            Menu::Chapters => self
                .info
                .chapters
                .partition_point(|c| c.start <= self.position)
                .checked_sub(1),
            Menu::Captions => (self.sub < self.count(menu)).then_some(self.sub),
            Menu::Audio => self.info.audio.iter().position(|a| a.id == self.aid),
        }
    }

    fn count(&self, menu: Menu) -> usize {
        match menu {
            Menu::Options => self.options_menu().count(),
            Menu::Audio => self.info.audio.len(),
            Menu::Captions => 1 + self.info.subs.len() + self.external.len(),
            Menu::Chapters => self.info.chapters.len(),
            Menu::Speed => SPEEDS.len(),
        }
    }

    fn pick(&mut self, p: &Player, captions: Option<&mut Captions<'_>>, i: usize) {
        let Some(menu) = self.menu.take() else {
            return;
        };
        if i >= self.count(menu) {
            return;
        }
        match menu {
            Menu::Options => {}
            Menu::Audio => p.set_number(c"aid", self.info.audio[i].id as f64),
            Menu::Speed => p.set_number(c"speed", SPEEDS[i]),
            Menu::Chapters => self.seek(p, self.info.chapters[i].start),
            Menu::Captions => {
                p.run(&[c"set", c"sub-visibility", c"yes"]);
                if let Some(c) = captions {
                    if i <= c.embedded.len() + c.tracks.len() {
                        c.cursor = i;
                        c.select(p);
                    }
                } else if i == 0 {
                    p.run(&[c"set", c"sid", c"no"]);
                } else {
                    p.set_number(c"sid", self.info.subs[i - 1].id as f64);
                }
            }
        }
    }

    fn seek(&self, p: &Player, at: u64) {
        if self.seekable {
            let at = at.min(self.duration.saturating_sub(1));
            let value = CString::new(format!("{}.{:03}", at / 1000, at % 1000)).unwrap();
            p.run(&[c"seek", &value, c"absolute+exact"]);
        }
    }

    fn change_volume(&self, p: &Player, volume: f32) {
        let value = volume.round().clamp(0., 100.);
        p.set_number(c"volume", f64::from(value));
        if value > 0. && self.muted {
            p.run(&[c"set", c"mute", c"no"]);
        }
    }

    fn activate(
        &mut self,
        p: &Player,
        captions: Option<&mut Captions<'_>>,
        action: Action,
    ) -> Outcome {
        self.focus = None;
        if !matches!(
            action,
            Action::Menu(_)
                | Action::Pick(_)
                | Action::Panel
                | Action::Adjust(..)
                | Action::Page(_)
        ) {
            let closing = self.menu.take().is_some();
            if closing && action == Action::Picture {
                return Outcome::Continue;
            }
        }
        match action {
            Action::Reduce => return Outcome::Reduce,
            Action::Stop => return Outcome::Stop,
            Action::Previous if self.options.previous_title.is_some() => return Outcome::Previous,
            Action::Next if self.options.next_title.is_some() => return Outcome::Next,
            Action::Download if self.options.download_available => return Outcome::Download,
            Action::Play => {
                p.run(&[c"cycle", c"pause"]);
            }
            Action::Mute if self.volume <= 0. => self.change_volume(p, 25.),
            Action::Mute => {
                p.run(&[c"cycle", c"mute"]);
            }
            Action::Full if self.options.embedded() => return Outcome::Fullscreen,
            Action::Full => {
                p.run(&[c"cycle", c"fullscreen"]);
            }
            Action::Jump(by) if self.seekable => {
                self.seek(p, self.position.saturating_add_signed(i64::from(by) * 1000));
                self.feedback = Some((Instant::now(), format!("{by:+} s")));
            }
            Action::Adjust(setting, step) => setting.adjust(p, step),
            Action::Page(direction) => {
                if let Some(menu) = self.menu {
                    self.scroll = self
                        .scroll
                        .saturating_add_signed(direction as isize * self.rows as isize)
                        .min(self.count(menu).saturating_sub(self.rows));
                }
            }
            Action::Time => self.remaining = !self.remaining,
            Action::Menu(m) => self.toggle_menu(m),
            Action::Pick(i) => self.pick(p, captions, i),
            Action::Picture => {
                // Only two nearby clicks on the picture toggle fullscreen.
                // Repeated clicks on buttons and sliders stay independent.
                if self.options.embedded() && self.picture_double_click() {
                    self.pending_click = None;
                    return Outcome::Fullscreen;
                }
                self.pending_click = Some((Instant::now(), self.pointer));
            }
            _ => {}
        }
        Outcome::Continue
    }

    fn picture_double_click(&self) -> bool {
        self.pending_click.is_some_and(|(time, pos)| {
            time.elapsed().as_millis() < 300 && pos.distance(self.pointer) <= 8.
        })
    }

    pub(super) fn point_at(&mut self, pixels: Pos2) {
        self.pointer = pixels / self.scale;
        self.pointer_events += 1;
    }

    fn mouse(&mut self, p: &Player) {
        let mouse = p.json(c"mouse-pos");
        self.point_at(pos2(
            mouse["x"].as_f64().unwrap_or(-1.) as f32,
            mouse["y"].as_f64().unwrap_or(-1.) as f32,
        ));
    }

    pub fn input(
        &mut self,
        p: &Player,
        captions: Option<&mut Captions<'_>>,
        input: Input,
    ) -> Outcome {
        use Input::*;
        self.touched = Instant::now();
        // Coalesce mouse motion on high-polling-rate mice, never delay clicks.
        if input != Move || self.opacity == 0. {
            self.last_draw = None;
        }
        if matches!(input, Move | Down | Up | Click | Double | Wheel(_)) {
            if !self.options.embedded() {
                self.mouse(p);
            }
            self.focus = None;
        }
        let action = match input {
            Move => {
                if let Some(hit) = self.pressed
                    && hit.action == Action::Volume
                {
                    self.change_volume(p, hit.fraction(self.pointer.x) * 100.);
                }
                return Outcome::Continue;
            }
            Leave => {
                self.pointer = pos2(-1., -1.);
                self.pressed = None;
                return Outcome::Continue;
            }
            Double => {
                self.pending_click = None;
                self.pressed = None;
                if self.target() != Action::Picture || self.menu.is_some() {
                    return Outcome::Continue;
                }
                Action::Full
            }
            Down => {
                self.pressed = Some(self.hit().unwrap_or(Hit {
                    action: Action::Picture,
                    rect: Rect::EVERYTHING,
                }));
                return Outcome::Continue;
            }
            Click | Up => {
                let hit = if input == Up {
                    self.pressed.take()
                } else {
                    self.hit().or(Some(Hit {
                        action: Action::Picture,
                        rect: Rect::EVERYTHING,
                    }))
                };
                let Some(hit) = hit else {
                    return Outcome::Continue;
                };
                if !matches!(hit.action, Action::Volume | Action::Scrub)
                    && hit.action != self.target()
                {
                    return Outcome::Continue;
                }
                if hit.action != Action::Panel {
                    self.pointer_actions += 1;
                }
                match hit.action {
                    Action::Volume => self.change_volume(p, hit.fraction(self.pointer.x) * 100.),
                    Action::Scrub => self.seek(
                        p,
                        (f64::from(hit.fraction(self.pointer.x)) * self.duration as f64) as u64,
                    ),
                    other => return self.activate(p, captions, other),
                }
                return Outcome::Continue;
            }
            Escape => {
                if self.menu.take().is_some() {
                    self.focus = None;
                    return Outcome::Continue;
                }
                if self.is_fullscreen(p) {
                    return self.activate(p, captions, Action::Full);
                }
                return if self.options.embedded() {
                    Outcome::Reduce
                } else {
                    Outcome::Stop
                };
            }
            Wheel(step) | Key(step) => {
                if let Some(menu) = self.menu {
                    let count = self.count(menu);
                    if matches!(input, Key(_)) {
                        let i = self
                            .focus
                            .or_else(|| self.selected(menu))
                            .map_or(0, |i| i.saturating_add_signed(-(step as isize)))
                            .min(count.saturating_sub(1));
                        self.focus = Some(i);
                    } else {
                        self.scroll = self
                            .scroll
                            .saturating_add_signed(-(step as isize))
                            .min(count.saturating_sub(self.rows));
                    }
                } else {
                    self.change_volume(p, self.volume + step as f32 * 5.);
                }
                return Outcome::Continue;
            }
            Enter => self.menu.map_or(Action::Play, |m| {
                self.focus
                    .or_else(|| self.selected(m))
                    .map_or(Action::Panel, |i| self.row_action(m, i))
            }),
            Seek(by) => Action::Jump(by),
            SeekTo(ms) => {
                self.seek(p, ms);
                return Outcome::Continue;
            }
            Previous => Action::Previous,
            Next => Action::Next,
            Stop => Action::Stop,
            Play => Action::Play,
            Mute => Action::Mute,
            Full => Action::Full,
        };
        self.activate(p, captions, action)
    }

    fn is_fullscreen(&self, p: &Player) -> bool {
        if self.options.embedded() {
            self.options.embedded_fullscreen()
        } else {
            p.flag(c"fullscreen")
        }
    }

    pub fn timeout(&self) -> f64 {
        if self.opacity > 0. && self.opacity < 1. {
            0.025
        } else if self.touched.elapsed().as_millis() < 75 {
            1. / 60.
        } else if self.pending_click.is_some() {
            0.045
        } else {
            0.2
        }
    }

    fn visible(&self) -> bool {
        self.paused
            || self.info.audio_only
            || self.buffering
            || self.menu.is_some()
            || self.pressed.is_some()
    }

    pub fn update(
        &mut self,
        p: &Player,
        captions: Option<&mut Captions<'_>>,
        position: u64,
        duration: u64,
        paused: bool,
    ) {
        let mini = self.options.surface.as_ref().filter(|s| s.reduced());
        if self.reduced != mini.is_some() {
            self.reduced = mini.is_some();
            self.pressed = None;
            self.pending_click = None;
            self.menu = None;
            self.focus = None;
            self.pointer = pos2(-1., -1.);
            self.feedback = None;
            self.touched = Instant::now();
            self.last_draw = None;
            if self.reduced {
                self.clear(p);
            }
        }
        if self
            .pending_click
            .is_some_and(|(t, _)| t.elapsed().as_millis() >= 300)
        {
            self.pending_click = None;
            p.run(&[c"cycle", c"pause"]);
        }
        let changed = self.paused != paused;
        if !changed
            && self
                .last_draw
                .is_some_and(|t| t.elapsed().as_secs_f64() < self.timeout() * 0.9)
        {
            return;
        }
        self.last_draw = Some(Instant::now());
        self.position = position;
        self.duration = duration;
        self.paused = paused;
        let buffering = p.flag(c"paused-for-cache");
        if changed || buffering != self.buffering {
            self.touched = Instant::now();
        }
        self.buffering = buffering;
        self.buffer_percent = if buffering {
            p.number(c"cache-buffering-state")
                .filter(|value| (0.0..=100.0).contains(value))
                .map(|value| value as u8)
        } else {
            None
        };
        if let Some(host) = mini {
            self.muted = p.flag(c"mute");
            self.volume = p.number(c"volume").unwrap_or(0.) as f32;
            self.seekable = duration > 0 && !self.options.live && p.flag(c"seekable");
            host.publish(super::MiniState {
                paused,
                silent: self.muted || self.volume <= 0.,
                buffering,
                live: self.options.live,
                seekable: self.seekable,
                position: if self.options.live {
                    0
                } else {
                    position / 1000 * 1000
                },
                duration,
            });
            return;
        }
        let fade = if self.visible() {
            1.
        } else {
            ((2.85 - self.touched.elapsed().as_secs_f32()) / 0.22).clamp(0., 1.)
        };
        if fade == 0. {
            if self.opacity != 0. {
                self.clear(p);
            }
            return;
        }
        let size = (
            p.number(c"osd-width").unwrap_or(0.) as f32,
            p.number(c"osd-height").unwrap_or(0.) as f32,
        );
        if size.0 < 2. || size.1 < 2. {
            return;
        }
        let mut canvas = Canvas::new(size.0, size.1, fade);
        let resize = self.size != size;
        if resize || self.opacity != fade {
            if resize {
                self.last_overlay.clear();
            }
            self.size = size;
            self.opacity = fade;
            self.scale = canvas.scale;
            let mut bg = Canvas::new(size.0, size.1, fade);
            bg.shade();
            bg.send(p, c"31");
            if !self.info.audio_only && (resize || self.sub_pos.is_none()) {
                if self.sub_pos.is_none() {
                    self.sub_pos = p.number(c"sub-pos");
                }
                if let Some(orig) = self.sub_pos {
                    p.set_number(
                        c"sub-pos",
                        orig.min((100. - 14800. / f64::from(canvas.h)).round().max(55.)),
                    );
                }
            }
        }
        self.muted = p.flag(c"mute");
        self.full = self.is_fullscreen(p);
        self.volume = p.number(c"volume").unwrap_or(0.) as f32;
        self.speed = p.number(c"speed").unwrap_or(1.);
        self.aid = p.number(c"aid").unwrap_or(0.) as i64;
        self.seekable = duration > 0 && !self.options.live && p.flag(c"seekable");
        self.sub = if let Some(c) = captions {
            c.observe(p);
            c.cursor
        } else {
            let id = p.sid();
            self.info
                .subs
                .iter()
                .position(|t| t.id == id)
                .map_or(0, |i| i + 1)
        };
        match self.menu {
            Some(Menu::Audio) => self.offsets[0] = p.number(c"audio-delay").unwrap_or(0.),
            Some(Menu::Captions) => {
                self.offsets[1] = p.number(c"sub-delay").unwrap_or(0.);
                self.offsets[2] = p.number(c"sub-scale").unwrap_or(1.);
            }
            _ => {}
        }
        self.draw(
            &mut canvas,
            p.milliseconds(c"demuxer-cache-duration").unwrap_or(0),
        );
        // Don't wake the renderer when paused or the displayed frame is unchanged.
        if canvas.events != self.last_overlay && canvas.send(p, c"32") {
            self.last_overlay = canvas.events;
        }
    }
}
