//! A short path through the existing Back history, including inline Plex results.
use super::*;

impl Luma {
    fn return_to(&mut self, index: usize) {
        let inline = self.discover_detail.is_some() && self.view.mode != "plex-title";
        let count = self.trail().len() + usize::from(inline);
        if index < count {
            self.back_by(count - index);
        }
    }

    /// Reserve the right end for a shortcut when the page is scrolled down.
    pub(super) fn breadcrumbs(&mut self, ui: &mut Ui, content: &mut Rect) -> Option<Rect> {
        if self.screen != Screen::Library || self.extra.confirm.is_some() {
            return None;
        }
        let inline = self
            .discover_detail
            .as_ref()
            .filter(|_| self.view.mode != "plex-title");
        let count = self.trail().len() + usize::from(inline.is_some());
        if count == 0 {
            return None;
        }
        let current = inline
            .and_then(|id| rows(&self.data["items"]).iter().find(|m| m["id"] == *id))
            .map(|m| value(m, "title"))
            .unwrap_or(&self.view.title);
        let bar = content.with_max_y(content.top() + 42.);
        content.min.y = bar.bottom();
        ui.painter()
            .hline(bar.x_range(), bar.bottom() - 1., Stroke::new(1_f32, LINE));
        let wide = bar.width() >= 760.;
        let top = wide.then(|| area(bar.right() - 166., bar.top() + 2., 138., 34.));
        let end = top.map_or(bar.right() - 20., |r| r.left() - 12.);
        let mut x = bar.left() + if wide { 20. } else { 10. };
        let y = bar.top() + 2.;
        let mut target = None;
        let first = count.saturating_sub(if wide { 3 } else { 1 });
        if first > 0 {
            let response = button_response(ui, area(x, y, 44., 34.), "earlier", "…", "", false)
                .on_hover_text("Pages précédentes");
            let popup = response.id.with("earlier-pages");
            if response.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            popup_below_widget(
                ui,
                popup,
                &response,
                PopupCloseBehavior::CloseOnClick,
                |ui| {
                    ui.set_width(282.);
                    ScrollArea::vertical().max_height(280.).show(ui, |ui| {
                        for (i, view) in self.trail()[..first].iter().enumerate().rev() {
                            if catalog::nav_row(ui, &i.to_string(), BACK, &view.title, false) {
                                target = Some(i);
                            }
                        }
                    });
                },
            );
            x += 50.;
        }
        for i in first..count {
            let view = self.trail().get(i).unwrap_or(&self.view);
            let name = &view.title;
            let text = ui
                .painter()
                .layout_no_wrap(name.clone(), font(14., false), PALE);
            let share = (end - x) / (count - i + 1) as f32;
            let width = (text.size().x + 20.).clamp(54., 235.).min(share - 18.);
            let rect = area(x, y, width, 34.);
            let link = hit(ui, rect, ("crumb", i));
            link.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
            let active = link.hovered() || link.has_focus();
            if active {
                ui.painter().rect_filled(rect, 6, HOVER);
            }
            clipped(
                ui,
                rect.shrink2(vec2(9., 0.)),
                name,
                14.,
                false,
                if active { FOCUS } else { ACCENT },
                1,
            );
            if link.on_hover_text(name).clicked() {
                target = Some(i);
            }
            icon(ui, rect.right_center() + vec2(9., 0.), "\u{E76C}", 11., DIM);
            x = rect.right() + 18.;
        }
        let name = area(x + 9., y, end - x - 9., 34.);
        clipped(ui, name, current, 14., true, FG, 1);
        ui.interact(name, ui.make_persistent_id("current-page"), Sense::hover())
            .on_hover_text(current);
        if let Some(i) = target {
            self.return_to(i);
        }
        top
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn trail_keeps_the_search_page_and_inline_result_separate() {
        let ctx = Context::default();
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&dir).unwrap();
        let mut app = Luma::initial(&ctx, dir.clone()).unwrap();
        app.screen = Screen::Library;
        app.history.push(View::new("home", "Accueil"));
        let mut section = View::new("section", "Séries").with_id("2");
        section.start = 48;
        section.term = "unwatched".into();
        app.history.push(section);
        app.history
            .push(View::new("children", "Un très long titre ".repeat(20)));
        app.history.push(View::new("season", "Saison 1"));
        app.view = View::new("discover", "« Îles »");
        app.discover_detail = Some("film".into());
        app.data = Arc::new(json!({"items":[{"id":"film","title":"Îles"}]}));
        for width in [436., 759., 760., 820., 1440.] {
            let input = RawInput {
                screen_rect: Some(area(0., 0., width, 640.)),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                CentralPanel::default().frame(Frame::NONE).show(ctx, |ui| {
                    let mut content = ui.max_rect();
                    let top = app.breadcrumbs(ui, &mut content);
                    let mut prev = ctx
                        .read_response(ui.make_persistent_id("earlier"))
                        .unwrap()
                        .rect;
                    let n = app.history.len();
                    for i in if width < 760. { n..=n } else { n - 2..=n } {
                        let r = ctx
                            .read_response(ui.make_persistent_id(("crumb", i)))
                            .unwrap()
                            .rect;
                        assert!(r.is_positive() && r.left() > prev.right());
                        assert!(r.bottom() < content.top());
                        prev = r;
                    }
                    let current = ctx
                        .read_response(ui.make_persistent_id("current-page"))
                        .unwrap()
                        .rect;
                    assert!(current.left() > prev.right() && current.width() > 80.);
                    assert!(current.right() <= top.map_or(width, |r| r.left()));
                });
            });
        }
        let results = app.data.clone();
        app.return_to(4);
        assert!(app.discover_detail.is_none() && Arc::ptr_eq(&results, &app.data));
        assert_eq!(app.view.mode, "discover");
        app.return_to(1);
        assert_eq!(app.view.mode, "section");
        assert_eq!(app.view.start, 48);
        assert_eq!(app.view.term, "unwatched");
        assert_eq!(app.history.len(), 1);
        app.back();
        assert_eq!(app.view.mode, "home");
        app.starting = false;
        for mode in ["section", "children", "season", "discover"] {
            app.history_button(&ctx, PointerButton::Extra2);
            assert_eq!(app.view.mode, mode);
        }
        app.history_button(&ctx, PointerButton::Extra2);
        assert_eq!(app.discover_detail.as_deref(), Some("film"));
        drop(app);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
