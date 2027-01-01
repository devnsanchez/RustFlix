//! libmpv owns a child of the eframe HWND. Only requests cross the thread
//! boundary. The UI never waits on the worker during window creation or teardown.
use super::{Input, PlaybackOptions, Player, Signal, Transport};
use eframe::egui::{Context, Event, Key, PointerButton, Pos2, ViewportCommand};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use serde_json::Value;
use std::{
    collections::VecDeque,
    ffi::CString,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

#[derive(Debug)]
struct Host {
    window: u32,
    ctx: Context,
    fullscreen: AtomicBool,
    original: Mutex<Option<bool>>,
    download: Mutex<Option<Value>>,
    feedback: Mutex<Option<String>>,
    input: Mutex<Option<InputQueue>>,
}

// Keep the coordinates of the event itself. A fast drag can deliver a press,
// motion and release in the same frame, at three different points.
#[derive(Debug, Default)]
struct InputQueue(VecDeque<(Signal, Option<Pos2>)>);

fn side_button(button: PointerButton, pressed: bool) -> Option<Input> {
    match (button, pressed) {
        (PointerButton::Extra1, true) => Some(Input::Seek(-10)),
        (PointerButton::Extra2, true) => Some(Input::Seek(30)),
        _ => None,
    }
}

impl InputQueue {
    fn pointer(&mut self, event: Input, pos: Option<Pos2>, pixels_per_point: f32) {
        self.push(Signal::Input(event), pos.map(|p| p * pixels_per_point));
    }

    fn push(&mut self, signal: Signal, pixels: Option<Pos2>) {
        if matches!(signal, Signal::Input(Input::Move))
            && let Some((Signal::Input(Input::Move), last)) = self.0.back_mut()
        {
            *last = pixels;
            return;
        }
        if self.0.len() >= 32 {
            // Never strand a drag on a busy player.
            if !matches!(
                signal,
                Signal::Input(Input::Up | Input::Leave | Input::Stop)
            ) {
                return;
            }
            self.0.pop_front();
        }
        self.0.push_back((signal, pixels));
    }
}

#[derive(Clone, Debug)]
pub(crate) struct Surface(Arc<Host>);

// Bound to one media part. Discard its unprocessed events before autoplay.
pub(super) struct InputSession(Arc<Host>);

impl Drop for InputSession {
    fn drop(&mut self) {
        self.0.input.lock().unwrap().take();
        self.0.ctx.request_repaint();
    }
}

impl Surface {
    pub fn from_frame(frame: &eframe::Frame, ctx: &Context) -> Option<Self> {
        let RawWindowHandle::Win32(win) = frame.window_handle().ok()?.as_raw() else {
            return None;
        };
        // --wid on Windows expects the unsigned 32-bit representation of HWND.
        let window = win.hwnd.get() as u32;
        if window == 0 {
            return None;
        }
        Some(Self(Arc::new(Host {
            window,
            ctx: ctx.clone(),
            fullscreen: AtomicBool::new(false),
            original: Mutex::new(None),
            download: Mutex::new(None),
            feedback: Mutex::new(None),
            input: Mutex::new(None),
        })))
    }
    pub fn window(&self) -> u32 {
        self.0.window
    }

    pub fn begin(&self, fullscreen: bool) {
        let mut old = self.0.original.lock().unwrap();
        if old.is_some() {
            return;
        }
        let current = self
            .0
            .ctx
            .input(|i| i.viewport().fullscreen.unwrap_or(false));
        *old = Some(current);
        self.0.fullscreen.store(current, Ordering::Release);
        if fullscreen && !current {
            self.set_fullscreen(true);
        }
    }

    pub fn finish(&self) {
        if let Some(old) = self.0.original.lock().unwrap().take() {
            if old != self.fullscreen() {
                self.set_fullscreen(old);
            }
            self.0.feedback.lock().unwrap().take();
            self.0.download.lock().unwrap().take();
            self.0.ctx.request_repaint();
        }
    }

    pub fn fullscreen(&self) -> bool {
        self.0.fullscreen.load(Ordering::Acquire)
    }
    pub fn set_fullscreen(&self, value: bool) {
        self.0.fullscreen.store(value, Ordering::Release);
        self.0
            .ctx
            .send_viewport_cmd(ViewportCommand::Fullscreen(value));
        self.0.ctx.request_repaint();
    }

    pub(super) fn download(&self, item: &Value) {
        *self.0.download.lock().unwrap() = Some(item.clone());
        self.0.ctx.request_repaint();
    }
    pub fn take_download(&self) -> Option<Value> {
        self.0.download.lock().unwrap().take()
    }
    pub fn feedback(&self, text: impl Into<String>) {
        *self.0.feedback.lock().unwrap() = Some(text.into());
    }
    pub(super) fn listen(&self) -> InputSession {
        *self.0.input.lock().unwrap() = Some(InputQueue::default());
        self.0.ctx.request_repaint();
        InputSession(self.0.clone())
    }

    pub(super) fn listening(&self) -> bool {
        self.0.input.lock().unwrap().is_some()
    }

    // On Windows mpv disables its child window under --wid. The host owns
    // both mouse and keyboard. During loading only egui's Cancel is active.
    pub fn forward(&self, ctx: &Context) -> bool {
        ctx.input(|i| {
            let mut input = self.0.input.lock().unwrap();
            let Some(queue) = input.as_mut() else {
                return false;
            };
            for e in &i.events {
                let pointer = match e {
                    Event::PointerMoved(pos) => Some((Input::Move, Some(*pos))),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        ..
                    } => Some((if *pressed { Input::Down } else { Input::Up }, Some(*pos))),
                    Event::PointerButton {
                        button, pressed, ..
                    } => side_button(*button, *pressed).map(|event| (event, None)),
                    Event::PointerGone | Event::WindowFocused(false) => Some((Input::Leave, None)),
                    Event::MouseWheel { delta, .. } if delta.y != 0. => {
                        Some((Input::Wheel(delta.y.signum() as i32), i.pointer.hover_pos()))
                    }
                    _ => None,
                };
                if let Some((event, pos)) = pointer {
                    queue.pointer(event, pos, i.pixels_per_point());
                    continue;
                }
                let Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    repeat,
                    ..
                } = e
                else {
                    continue;
                };
                if *repeat
                    && (modifiers.ctrl
                        || !matches!(
                            key,
                            Key::ArrowLeft | Key::ArrowRight | Key::ArrowDown | Key::ArrowUp
                        ))
                {
                    continue;
                }
                let event = match *key {
                    Key::Space => Input::Play,
                    Key::Escape => Input::Escape,
                    Key::Q => Input::Stop,
                    Key::Enter => Input::Enter,
                    Key::F | Key::F11 => Input::Full,
                    Key::M => Input::Mute,
                    Key::J => {
                        queue.push(Signal::CycleSubtitle(!modifiers.shift), None);
                        continue;
                    }
                    Key::ArrowUp => Input::Key(1),
                    Key::ArrowDown => Input::Key(-1),
                    Key::ArrowLeft if modifiers.ctrl => Input::Previous,
                    Key::ArrowRight if modifiers.ctrl => Input::Next,
                    Key::ArrowLeft => Input::Seek(-10),
                    Key::ArrowRight => Input::Seek(30),
                    _ => continue,
                };
                queue.push(Signal::Input(event), None);
            }
            true
        })
    }
    pub(super) fn dispatch(&self, player: &Player, ui: &mut Transport<'_>) -> Option<Signal> {
        let text = self.0.feedback.lock().unwrap().take();
        if let Some(text) = text
            && let Ok(msg) = CString::new(text)
        {
            player.run(&[c"show-text", &msg, c"2500"]);
        }
        let (signal, pixels) = self.0.input.lock().unwrap().as_mut()?.0.pop_front()?;
        if let Some(pos) = pixels {
            ui.point_at(pos);
        }
        Some(signal)
    }
}

impl PlaybackOptions {
    pub fn embedded(&self) -> bool {
        self.surface.is_some()
    }
    pub fn embedded_fullscreen(&self) -> bool {
        self.surface.as_ref().is_some_and(Surface::fullscreen)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::pos2;

    #[test]
    fn side_buttons_seek_once_per_press() {
        for (button, jump) in [(PointerButton::Extra1, -10), (PointerButton::Extra2, 30)] {
            assert_eq!(side_button(button, true), Some(Input::Seek(jump)));
            assert_eq!(side_button(button, false), None);
        }
        assert_eq!(side_button(PointerButton::Secondary, true), None);
    }

    #[test]
    fn motion_is_scaled_and_coalesced_only_between_other_events() {
        let mut queue = InputQueue::default();
        for x in 0..=200 {
            queue.pointer(Input::Move, Some(pos2(x as f32, 24.)), 1.5);
        }
        queue.pointer(Input::Leave, None, 1.5);
        queue.pointer(Input::Move, Some(pos2(40., 8.)), 1.25);
        assert_eq!(queue.0.len(), 3);
        assert_eq!(queue.0[0].1, Some(pos2(300., 36.)));
        assert!(matches!(queue.0[1], (Signal::Input(Input::Leave), None)));
        assert_eq!(queue.0[2].1, Some(pos2(50., 10.)));
    }

    #[test]
    fn a_full_queue_still_cancels_the_drag_on_focus_loss() {
        let mut queue = InputQueue::default();
        for _ in 0..100 {
            queue.pointer(Input::Wheel(1), None, 1.);
        }
        queue.pointer(Input::Leave, None, 1.);
        assert_eq!(queue.0.len(), 32);
        assert!(matches!(
            queue.0.back(),
            Some((Signal::Input(Input::Leave), None))
        ));
    }
}
