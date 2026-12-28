use super::*;
use home_grid::{Block, Column};

pub(super) struct GridEditor {
    draft: HomeGrid,
    selected: Option<Block>,
    error: Option<String>,
}

impl GridEditor {
    pub(super) fn new(draft: HomeGrid) -> Self {
        Self {
            draft,
            selected: None,
            error: None,
        }
    }

    fn place(&mut self, block: Block, row: usize, column: Column) {
        self.error = self.draft.move_to(block, row, column).err();
        self.selected = None;
    }

    fn cell(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        row: usize,
        column: Column,
        block: Option<Block>,
        paired: bool,
    ) {
        let resize = block.is_some() && !paired;
        let mut body = rect;
        if resize {
            body.max.x -= 100.;
        }
        let response = ui.interact(
            body,
            ui.make_persistent_id("slot"),
            if block.is_some() {
                Sense::click_and_drag()
            } else {
                Sense::click()
            },
        );
        if let Some(b) = block {
            response.dnd_set_drag_payload(b);
            if response.drag_started() {
                self.selected = None;
            }
        }
        let dragging = DragAndDrop::payload::<Block>(ui.ctx()).map(|b| *b);
        let source = dragging.or(self.selected);
        let active = block.is_some() && block == source;
        let inside = ui.rect_contains_pointer(rect);
        let target = inside && source.is_some() && !active;
        if response.hovered() {
            ui.ctx().set_cursor_icon(if source.is_some() {
                CursorIcon::PointingHand
            } else if block.is_some() {
                CursorIcon::Grab
            } else {
                CursorIcon::Default
            });
        }
        if inside && let Some(b) = dragging {
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            if ui.input(|i| i.pointer.primary_released()) {
                DragAndDrop::clear_payload(ui.ctx());
                self.place(b, row, column);
            }
        } else if response.clicked() {
            if let Some(b) = self.selected.take() {
                if Some(b) != block {
                    self.place(b, row, column);
                }
            } else {
                self.selected = block;
            }
        }
        let p = ui.painter();
        let fill = if target {
            Color32::from_rgb(63, 48, 28)
        } else if active || (response.hovered() && block.is_some()) {
            PANEL
        } else {
            BAR
        };
        p.rect_filled(rect, 12, fill);
        let stroke = if target || active || response.has_focus() {
            Stroke::new(2_f32, ACCENT)
        } else {
            Stroke::new(1_f32, if block.is_some() { HOVER } else { PANEL })
        };
        p.rect_stroke(rect, 12, stroke, StrokeKind::Inside);
        let Some(block) = block else {
            p.text(
                rect.center(),
                Align2::CENTER_CENTER,
                if source.is_some() {
                    "Placer ici"
                } else {
                    "Emplacement libre"
                },
                font(15., false),
                if target { ACCENT } else { DIM },
            );
            return;
        };
        let grip = rect.left_center() + vec2(19., 0.);
        for dx in [-3., 3.] {
            for dy in [-7., 0., 7.] {
                p.circle_filled(grip + vec2(dx, dy), 1.6, if active { ACCENT } else { DIM });
            }
        }
        let symbol = match block {
            Block::Banner => PLAY,
            Block::Resume => CLOCK,
            Block::RecentMovies => VIDEO,
            Block::RecentShows => SHOW,
        };
        icon(ui, grip + vec2(36., 0.), symbol, 20., ACCENT);
        let x = grip.x + 59.;
        let y = grip.y;
        let short = rect.height() < 60.;
        let name_width = body.right() - x - 6.;
        clipped(
            ui,
            area(x, y - if short { 13. } else { 25. }, name_width, 27.),
            block.title(),
            if name_width < 225. { 14. } else { 17. },
            true,
            FG,
            1,
        );
        let position = match column {
            Column::Full => "Pleine largeur",
            Column::Left => "Colonne gauche",
            Column::Right => "Colonne droite",
        };
        if !short {
            label(ui, pos2(x, y + 13.), position, 13., false, DIM);
        }
        if name_width < 225. {
            response.on_hover_text(block.title());
        }
        if resize {
            let full = column == Column::Full;
            let action = area(rect.right() - 99., y - 17., 84., 34.);
            if button(
                ui,
                action,
                "width",
                if full { "Réduire" } else { "Élargir" },
                "",
                false,
            ) {
                self.place(block, row, if full { Column::Left } else { Column::Full });
            }
        }
    }

    fn board(&mut self, ui: &mut Ui, bounds: Rect) {
        let gap = 12.;
        let height = (bounds.height() + gap) / 4. - gap;
        for (row, [left, right]) in self.draft.rows().into_iter().enumerate() {
            let r = area(
                bounds.left(),
                bounds.top() + row as f32 * (height + gap),
                bounds.width(),
                height,
            );
            let mut slot = |rect, column, block, paired| {
                ui.push_id(("home-grid", row, column), |ui| {
                    self.cell(ui, rect, row, column, block, paired);
                });
            };
            if left.is_some() && left == right {
                slot(r, Column::Full, left, false);
            } else {
                let w = (r.width() - gap) / 2.;
                let paired = left.is_some() && right.is_some();
                slot(
                    area(r.left(), r.top(), w, height),
                    Column::Left,
                    left,
                    paired,
                );
                slot(
                    area(r.right() - w, r.top(), w, height),
                    Column::Right,
                    right,
                    paired,
                );
            }
        }
        if let Some(block) = DragAndDrop::payload::<Block>(ui.ctx())
            && let Some(pointer) = ui.ctx().pointer_interact_pos()
        {
            let p = ui.painter();
            let name = p.layout_no_wrap(block.title().into(), font(14., true), BG);
            let size = name.size() + vec2(24., 14.);
            let origin = (pointer + vec2(12., 16.)).min(ui.clip_rect().max - size);
            let chip = Rect::from_min_size(origin, size);
            p.rect_filled(chip, 8, ACCENT);
            p.galley(chip.min + vec2(12., 7.), name, BG);
        }
    }
}

impl Luma {
    pub(super) fn edit_grid(&mut self, ui: &mut Ui, r: Rect) {
        let Some(mut editor) = self.grid_editor.take() else {
            return;
        };
        let bounds = Rect::from_center_size(
            r.center(),
            vec2((r.width() - 48.).min(1020.), (r.height() - 40.).min(600.)),
        );
        let x = bounds.left();
        let y = bounds.top();
        let end = bounds.right();
        let compact = bounds.width() < 655.;
        label(
            ui,
            pos2(x, y + 20.),
            "Organiser l’accueil",
            if compact { 21. } else { 26. },
            true,
            FG,
        );
        let reset = if compact {
            tool(ui, area(end - 293., y, 40., 40.), "Réinitialiser", REFRESH)
        } else {
            button(
                ui,
                area(end - 395., y, 142., 40.),
                "reset-grid",
                "Réinitialiser",
                REFRESH,
                false,
            )
        };
        if reset {
            editor = GridEditor::new(HomeGrid::default());
        }
        if button(
            ui,
            area(end - 242., y, 96., 40.),
            "cancel-grid",
            "Annuler",
            "",
            false,
        ) {
            return;
        }
        if button(
            ui,
            area(end - 135., y, 135., 40.),
            "save-grid",
            "Enregistrer",
            CHECK,
            true,
        ) {
            match self.save_home_grid(editor.draft) {
                Ok(()) => {
                    self.extra.notify("Accueil enregistré.");
                    return;
                }
                Err(message) => editor.error = Some(message),
            }
        }
        let hint = if editor.selected.is_some() {
            "Choisissez une case libre ou un autre bloc pour échanger leurs places."
        } else {
            "Glissez un bloc à sa place ou cliquez sur un bloc puis sur sa destination."
        };
        label(
            ui,
            pos2(x, y + 67.),
            hint,
            if compact { 14. } else { 16. },
            false,
            DIM,
        );
        editor.board(ui, area(x, y + 89., bounds.width(), bounds.height() - 137.));
        let note = if let Some(error) = &editor.error {
            (error.as_str(), ERROR)
        } else {
            (
                "Utilisez « Réduire » pour placer deux blocs côte à côte. Les lignes vides seront masquées.",
                DIM,
            )
        };
        clipped(
            ui,
            area(x, bounds.bottom() - 34., bounds.width(), 32.),
            note.0,
            14.,
            false,
            note.1,
            1,
        );
        self.grid_editor = Some(editor);
    }
}
