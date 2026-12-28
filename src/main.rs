#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod account;
mod app;
mod art;
mod features;
mod instance;
mod library;
mod media;
mod offline;
#[cfg(test)]
#[path = "../qa/playback.rs"]
mod playback;
mod player;
mod queue;
#[cfg(test)]
#[path = "../qa/requests.rs"]
mod requests;
mod rustpilot;
mod server;
mod session;
mod stream;
mod style;
mod transcode;
mod update;
mod watchlist;
mod window;

use eframe::egui;
use std::path::PathBuf;

const WINDOW_ICON: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rustflix.ico"));

fn data_path() -> Result<PathBuf, String> {
    let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or("Profil Windows introuvable.")?)
        .join("Luma-Plex");
    std::fs::create_dir_all(&dir)
        .map_err(|_| "Impossible de créer le dossier de l’application.")?;
    Ok(dir)
}
fn check_for_update() {
    use std::process::Stdio;
    if std::env::args_os()
        .skip(1)
        .any(|s| s == "--mesure" || s == "--hors-ligne")
    {
        return;
    }
    if let Some(mut assistant) = update::command() {
        let _ = assistant
            .env("RUSTPILOT_UPDATE_STARTUP", "1")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
    }
}

fn run() -> Result<(), String> {
    let session = if std::env::args_os().nth(1).is_some_and(|s| s == "--mesure") {
        None
    } else {
        let Some(instance) = instance::Instance::enter()? else {
            return Ok(());
        };
        Some(instance)
    };
    let dir = data_path()?;
    check_for_update();
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1280., 810.])
        .with_min_inner_size([820., 566.]);
    if let Ok(img) = image::load_from_memory(WINDOW_ICON) {
        let data = img.into_rgba8();
        viewport = viewport.with_icon(egui::IconData {
            width: data.width(),
            height: data.height(),
            rgba: data.into_raw(),
        });
    }
    let options = eframe::NativeOptions {
        viewport,
        centered: true,
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };
    eframe::run_native(
        concat!(
            "RustFlix ",
            env!("CARGO_PKG_VERSION"),
            "  ·  Client natif pour Plex"
        ),
        options,
        Box::new(move |cc| Ok(Box::new(window::Luma::new(cc, dir, session)?))),
    )
    .map_err(|_| "Impossible d’ouvrir RustFlix. Vérifiez le pilote graphique Windows.".to_owned())
}
fn main() {
    if let Err(msg) = run() {
        let text: Vec<_> = msg.encode_utf16().chain([0]).collect();
        let title: Vec<_> = "RustFlix".encode_utf16().chain([0]).collect();
        // SAFETY: null owner, both UTF-16 buffers are terminated and live for the call.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                title.as_ptr(),
                16,
            );
        }
    }
}

#[test]
fn windows_icon_has_transparent_and_visible_pixels() {
    let icon = image::load_from_memory(WINDOW_ICON).unwrap().into_rgba8();
    assert_eq!(icon.dimensions(), (256, 256));
    assert!(icon.pixels().any(|pixel| pixel[3] == 0));
    assert!(icon.pixels().any(|pixel| pixel[3] == 255));
}
