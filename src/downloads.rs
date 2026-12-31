//! The live queue scrolls independently from the paged list of verified copies.
use super::*;
use crate::queue::format_title;
use serde_json::json;

pub(super) struct Transfer {
    pub id: String,
    pub title: String,
    pub bytes: u64,
    pub total: u64,
}

impl Transfer {
    pub fn new(item: &Value) -> Self {
        Self {
            id: value(item, "id").into(),
            title: format_title(item, true),
            bytes: 0,
            total: 0,
        }
    }

    fn percent(&self) -> Option<u64> {
        (self.total > 0)
            .then(|| (100 * u128::from(self.bytes.min(self.total)) / u128::from(self.total)) as u64)
    }

    pub fn fraction(&self) -> Option<f32> {
        (self.total > 0).then(|| (self.bytes as f32 / self.total as f32).min(1.))
    }

    pub fn short_progress(&self) -> String {
        match self.percent() {
            Some(p) => format!("{p} %"),
            None if self.bytes == 0 => "Préparation…".into(),
            None => size(self.bytes),
        }
    }

    fn progress_text(&self) -> String {
        match self.percent() {
            Some(p) => format!("{p} %   ·   {} sur {}", size(self.bytes), size(self.total)),
            None if self.bytes > 0 => format!("{} reçus   ·   Taille inconnue", size(self.bytes)),
            None => "Préparation du téléchargement…".into(),
        }
    }

    pub fn status(&self) -> Value {
        json!({"id":self.id,"title":self.title,"bytes":self.bytes,
               "total":self.total,"percent":self.percent()})
    }
}

fn size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} o");
    }
    let mut n = bytes as f64;
    let mut unit = "o";
    for next in ["Kio", "Mio", "Gio", "Tio", "Pio", "Eio"] {
        if n < 1024. {
            break;
        }
        n /= 1024.;
        unit = next;
    }
    let decimals = if n < 10. { 2 } else { 1 };
    format!("{n:.decimals$} {unit}").replace('.', ",")
}

fn transfer_row(ui: &mut Ui, panel: Rect, job: &DownloadJob, waiting: bool) -> bool {
    let t = &job.transfer;
    let cancel = area(panel.right() - 112., panel.center().y - 16., 98., 32.);
    let x = panel.left() + 48.;
    let width = cancel.left() - x - 16.;
    ui.painter().rect_filled(panel, 8, BAR);
    let symbol = panel.left_center() + vec2(24., 0.);
    let name = if waiting {
        icon(ui, symbol, CLOCK, 17., DIM);
        ui.painter().text(
            pos2(cancel.left() - 16., panel.center().y),
            Align2::RIGHT_CENTER,
            "En attente",
            font(14., false),
            DIM,
        );
        area(x, panel.top(), width - 90., panel.height())
    } else {
        icon(ui, symbol, DOWNLOAD, 18., ACCENT);
        let pad = (panel.height() - 43. - PROGRESS_HEIGHT) * 0.5;
        let line = |y, h| area(x, panel.top() + pad + y, width, h);
        clipped(ui, line(21., 19.), &t.progress_text(), 14., false, PALE, 1);
        if let Some(fraction) = t.fraction() {
            progress_track(ui, line(43., PROGRESS_HEIGHT), fraction, HOVER);
        }
        line(0., 21.)
    };
    clipped(ui, name, &t.title, 16., true, FG, 1);
    ui.interact(
        name,
        ui.make_persistent_id(("job-title", &t.id)),
        Sense::hover(),
    )
    .on_hover_text(&t.title);
    if job.cancel.load(Ordering::Acquire) {
        clipped(ui, cancel, "Annulation…", 14., false, DIM, 1);
        return false;
    }
    let (key, text) = if waiting {
        ("remove-waiting", "Retirer")
    } else {
        ("cancel-transfer", "Annuler")
    };
    button(ui, cancel, &format!("{key}-{}", t.id), text, "", false)
}

// No command line or file association. A single absolute item ID with zero
// children asks Explorer to select that item in its containing folder.
#[cfg(windows)]
fn show_in_folder(path: &std::path::Path) -> bool {
    use std::{os::windows::ffi::OsStrExt, ptr};
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize},
        UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems},
    };
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the UTF-16 path lives through parsing, the PIDL through selection.
    // Balance both S_OK and S_FALSE on this thread, and free the PIDL exactly once.
    unsafe {
        if CoInitializeEx(ptr::null(), COINIT_APARTMENTTHREADED as u32) < 0 {
            return false;
        }
        let item = ILCreateFromPathW(wide.as_ptr());
        let shown = !item.is_null() && SHOpenFolderAndSelectItems(item, 0, ptr::null(), 0) >= 0;
        if !item.is_null() {
            ILFree(item);
        }
        CoUninitialize();
        shown
    }
}

impl Luma {
    pub(super) fn folder_button(&mut self, ui: &mut Ui, rect: Rect, item: &Value) {
        let id = value(item, "id");
        let caption = "Ouvrir le dossier";
        let tooltip = if item["protected"] == true {
            "Ouvrir le dossier et sélectionner la copie chiffrée, lisible dans RustFlix"
        } else {
            "Ouvrir le dossier et sélectionner la copie locale"
        };
        let clicked = if rect.width() < 150. {
            tool_with_id(ui, rect, tooltip, "\u{E838}", ("reveal", id))
        } else {
            button_response(
                ui,
                rect,
                &format!("reveal-{id}"),
                caption,
                "\u{E838}",
                false,
            )
            .on_hover_text(tooltip)
            .clicked()
        };
        if !clicked {
            return;
        }
        let Some(root) = self.extra.root.as_ref() else {
            self.error = "Aucun dossier de téléchargement pour ce profil.".into();
            return;
        };
        match crate::offline::download_path(root, id) {
            Err(message) => self.error = message,
            Ok(path) => {
                #[cfg(windows)]
                if show_in_folder(&path) {
                    self.error.clear();
                    return;
                }
                self.error = "Impossible d’ouvrir ce dossier dans l’Explorateur Windows.".into();
            }
        }
    }

    pub(super) fn downloads_header(&mut self, ui: &mut Ui, mut content: Rect) -> Rect {
        let r = content.shrink2(vec2(30., 0.));
        let at = |dy| r.left_top() + vec2(0., dy);
        let queue = &self.extra.downloads;
        let active = queue.active.len();
        let waiting = queue.waiting.len();
        let compact = r.height() < 520.;
        let top = if compact { 81. } else { 100. };
        label(ui, at(25.), "Téléchargements", 24., true, FG);
        let cancel_all = queue.len() > 1
            && button(
                ui,
                area(r.right() - 135., r.top() + 8., 135., 34.),
                "cancel-all-downloads",
                "Tout annuler",
                "",
                false,
            );
        let heading = at(top - 22.);
        let status = if queue.checking && waiting > 0 {
            "Vérification des copies locales…".to_owned()
        } else {
            format!("En cours  ·  {active}")
        };
        label(ui, heading, &status, 16., true, FG);
        if waiting > 0 {
            ui.painter().text(
                pos2(r.right(), heading.y),
                Align2::RIGHT_CENTER,
                format!("{waiting} en attente"),
                font(15., true),
                PALE,
            );
        }
        let mut cancel_id = None;
        let bottom = if active + waiting == 0 {
            label(
                ui,
                at(top + 14.),
                "Aucun téléchargement en cours.",
                16.,
                false,
                DIM,
            );
            at(top + 32.).y
        } else {
            let (running_step, waiting_step) = if compact { (59., 46.) } else { (78., 56.) };
            let running_height = active as f32 * running_step;
            let list_height = running_height + waiting as f32 * waiting_step - 5.;
            // Reserve the completed heading and at least one full file row.
            let available = (r.height() - top - 132.).max(0.);
            let height = list_height.min(available).min(r.height() * 0.52).floor();
            let viewport = Rect::from_min_size(at(top), vec2(r.width() + 16., height));
            let mut pane =
                ui.new_child(UiBuilder::new().id_salt("transfer-list").max_rect(viewport));
            pane.set_clip_rect(viewport.intersect(ui.clip_rect()));
            ScrollArea::vertical()
                .id_salt("transfers")
                .min_scrolled_height(0.)
                .auto_shrink([false, false])
                .show_viewport(&mut pane, |ui, visible| {
                    let (list, _) =
                        ui.allocate_exact_size(vec2(r.width(), list_height), Sense::hover());
                    let row = |y, step| area(list.left(), list.top() + y, list.width(), step - 5.);
                    for (i, job) in queue.active.iter().enumerate() {
                        let rect = row(i as f32 * running_step, running_step);
                        if ui.is_rect_visible(rect) && transfer_row(ui, rect, job, false) {
                            cancel_id = Some(job.transfer.id.clone());
                        }
                    }
                    // A long season only needs widgets for visible waiting episodes.
                    let index = |y: f32| ((y - running_height) / waiting_step).floor() as usize;
                    let start = index(visible.top());
                    let end = (index(visible.bottom()) + 1).min(waiting);
                    for (i, job) in queue.waiting.iter().enumerate().take(end).skip(start) {
                        let rect = row(running_height + i as f32 * waiting_step, waiting_step);
                        if transfer_row(ui, rect, job, true) {
                            cancel_id = Some(job.transfer.id.clone());
                        }
                    }
                });
            viewport.bottom()
        };
        if (cancel_all || cancel_id.is_some())
            && let Err(error) = self.cancel_downloads(cancel_id.as_deref())
        {
            self.error = error;
        }
        let y = bottom + 25.;
        label(ui, pos2(r.left(), y), "Terminés", 21., true, FG);
        if let Some(total) = self.data["total"].as_u64() {
            ui.painter().text(
                pos2(r.right(), y),
                Align2::RIGHT_CENTER,
                if total == 1 {
                    "1 fichier".into()
                } else {
                    format!("{total} fichiers")
                },
                font(14., false),
                DIM,
            );
        }
        content.min.y = y + 26.;
        content
    }

    pub(super) fn completed_downloads(&mut self, ui: &mut Ui, data: &Value) {
        let items = rows(&data["items"]);
        if items.is_empty() {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.), Sense::hover());
            let msg = if self.view.start > 0 {
                "Aucun fichier sur cette page."
            } else {
                "Aucun téléchargement terminé pour ce profil."
            };
            label(ui, r.left_center() + vec2(30., 0.), msg, 16., false, DIM);
            return;
        }
        for item in items {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 76.), Sense::hover());
            if !ui.is_rect_visible(r) {
                continue;
            }
            let r = r.shrink2(vec2(30., 0.));
            let id = value(item, "id");
            let width = if r.width() >= 710. { 178. } else { 42. };
            let folder = area(r.right() - width - 12., r.center().y - 20., width, 40.);
            let body = r.with_max_x(folder.left() - 8.);
            let response = hit(ui, body, ("download-file", id));
            let over = response.hovered() || response.has_focus();
            ui.painter()
                .rect_filled(r, 9, if over { PANEL } else { BAR });
            self.folder_button(ui, folder, item);
            let r = body;
            let check = r.left_center() + vec2(31., 0.);
            ui.painter().circle_filled(check, 13., ACCENT);
            icon(ui, check, CHECK, 14., ON_ACCENT);
            let name = format_title(item, true);
            let line = |dy| area(r.left() + 60., r.top() + dy, r.width() - 218., 24.);
            clipped(
                ui,
                line(12.),
                &name,
                17.,
                true,
                if over { ACCENT } else { FG },
                1,
            );
            let mut meta = vec![match value(item, "kind") {
                "movie" => "Film".to_owned(),
                "episode" => "Épisode".to_owned(),
                _ => "Musique".to_owned(),
            }];
            let duration = num(item, "duration");
            if duration > 0 {
                meta.push(clock(duration));
            }
            if !value(item, "quality").is_empty() {
                meta.push(value(item, "quality").into());
            }
            let offset = num(item, "offset");
            if offset > 0 && offset < duration {
                meta.push(format!("Reprendre à {}", clock(offset)));
            }
            clipped(ui, line(40.), &meta.join("   ·   "), 14., false, DIM, 1);
            ui.painter().text(
                r.right_center() - vec2(52., 0.),
                Align2::RIGHT_CENTER,
                size(num(item, "bytes")),
                font(15., true),
                FG,
            );
            icon(ui, r.right_center() - vec2(24., 0.), NEXT, 15., DIM);
            if response.on_hover_text(&name).clicked() {
                self.open(View::new("file", name).with_id(id), true);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_distinguishes_preparation_unknown_size_and_near_completion() {
        let mut t = Transfer::new(&json!({"id":"5","title":"Un film"}));
        assert!(t.status()["percent"].is_null());
        assert!(t.progress_text().contains("Préparation"));
        t.bytes = 1024 * 1024 * 5;
        assert_eq!(t.fraction(), None);
        assert_eq!(t.progress_text(), "5,00 Mio reçus   ·   Taille inconnue");
        t.total = 1024 * 1024 * 1024;
        assert_eq!(t.progress_text(), "0 %   ·   5,00 Mio sur 1,00 Gio");
        t.bytes = t.total - 1;
        assert_eq!(t.short_progress(), "99 %");
        t.total = u64::MAX;
        t.bytes = u64::MAX;
        assert_eq!(t.short_progress(), "100 %");
    }

    // Measure the layout in memory with no window, events or real profile.
    #[test]
    fn live_transfer_and_completed_file_fit_together_at_minimum_size() {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        let data = json!({"total":1, "items":[{"kind":"episode","id":"7","title":"Le port",
            "bytes":12000000,"show":"Rivages","season":2,"episode":5}]});
        app.data = Arc::new(data.clone());
        for (width, height) in [(626., 431.), (1030., 760.)] {
            for (active, waiting) in [(0, 0), (1, 0), (3, 0), (3, 150)] {
                let queue = &mut app.extra.downloads;
                queue.active.clear();
                queue.waiting.clear();
                for id in 1..=active {
                    let mut job = DownloadJob::new(json!({
                        "id":id.to_string(), "title":"Un titre très long ".repeat(20)
                    }));
                    job.transfer.bytes = 150_000_000;
                    job.transfer.total = 9_000_000_000;
                    queue.active.push(job);
                }
                for id in 10..10 + waiting {
                    queue.waiting.push_back(DownloadJob::new(json!({
                        "id":id.to_string(), "kind":"episode", "show":"Rivages",
                        "season":2, "episode":id, "title":"Le retour"
                    })));
                }
                let input = RawInput {
                    screen_rect: Some(area(0., 0., width, height)),
                    ..Default::default()
                };
                let _ = ctx.run(input, |ctx| {
                    CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                        let r = ui.max_rect();
                        let remaining = app.downloads_header(ui, r);
                        let queue = ui
                            .id()
                            .with(Id::new("transfer-list"))
                            .with(Id::from("child"));
                        let mut bottom = r.top();
                        let mut check_control = |id| {
                            let rect = ctx.read_response(id).unwrap().rect;
                            assert!(r.contains_rect(rect) && rect.bottom() < remaining.top());
                            assert!(rect.top() >= bottom);
                            bottom = rect.bottom();
                        };
                        if active + waiting > 1 {
                            check_control(ui.make_persistent_id("cancel-all-downloads"));
                        }
                        for id in 1..=active {
                            check_control(queue.with(format!("cancel-transfer-{id}")));
                        }
                        if waiting > 0 {
                            check_control(queue.with("remove-waiting-10"));
                        }
                        let mut list = ui.new_child(UiBuilder::new().max_rect(remaining));
                        app.completed_downloads(&mut list, &data);
                        let file = ctx
                            .read_response(list.make_persistent_id(("download-file", "7")))
                            .unwrap();
                        assert!(remaining.contains_rect(file.rect), "{active} active / {waiting} waiting; available {remaining:?}, file {:?}", file.rect);
                    });
                });
            }
        }
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
