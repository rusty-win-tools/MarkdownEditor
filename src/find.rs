use crate::{Editor, SOURCE_ID, edit};
use pulse_ui::egui::{self, Key, Modifiers, TextEdit, Ui, text::CCursorRange};
use std::ops::Range;

const QUERY_ID: &str = "find-query";
const REPLACE_ID: &str = "replacement";

#[derive(Default)]
pub struct Finder {
    pub visible: bool,
    replace: bool,
    focus: bool,
    case: bool,
    query: String,
    replacement: String,
    hits: Vec<Range<usize>>,
    index: usize,
}

impl Finder {
    pub fn active(&self) -> Option<Range<usize>> {
        if self.visible {
            self.hits.get(self.index).cloned()
        } else {
            None
        }
    }

    pub fn reindex(&mut self, source: &str, from: usize) {
        if !self.visible {
            return;
        }
        self.hits = if self.query.chars().count() > 256 {
            Vec::new()
        } else {
            edit::find(source, &self.query, self.case)
        };
        self.index = self.hits.partition_point(|r| r.start < from);
        if self.index == self.hits.len() {
            self.index = 0;
        }
    }
}

impl Editor {
    pub fn open_find(&mut self, ctx: &egui::Context, replace: bool) {
        if self.page >= 2 {
            self.page = 0;
        }
        let selection = TextEdit::load_state(ctx, SOURCE_ID.into())
            .and_then(|s| s.cursor.char_range())
            .unwrap_or_default();
        let selected = selection.slice_str(&self.doc.text);
        if !selected.is_empty() && !selected.contains('\n') && selected.chars().count() <= 256 {
            self.find.query = selected.to_owned();
        }
        self.find.visible = true;
        self.find.replace = replace;
        self.find.focus = true;
        let at = edit::byte_at(&self.doc.text, selection.as_sorted_char_range().start);
        self.find.reindex(&self.doc.text, at);
        self.reveal_hit(ctx);
    }

    fn reveal_hit(&mut self, ctx: &egui::Context) {
        if let Some(hit) = self.find.active() {
            self.select(ctx, edit::chars_at(&self.doc.text, hit), false);
        }
        ctx.request_repaint();
    }

    pub fn step_find(&mut self, ctx: &egui::Context, back: bool) {
        if !self.find.visible {
            self.open_find(ctx, false);
            return;
        }
        let n = self.find.hits.len();
        if n > 0 {
            self.find.index = (self.find.index + if back { n - 1 } else { 1 }) % n;
            self.reveal_hit(ctx);
        }
    }

    fn replace_hits(&mut self, ctx: &egui::Context, all: bool) {
        if self.find.replacement.chars().count() > 1024 {
            self.shell
                .notice("Use a replacement of at most 1,024 characters.");
            return;
        }
        if self.find.hits.is_empty() {
            return;
        }
        let hits = if all {
            &self.find.hits[..]
        } else {
            &self.find.hits[self.find.index..=self.find.index]
        };
        let count = hits.len();
        match edit::replace(&self.doc.text, hits, &self.find.replacement) {
            Ok(change) => {
                if self.apply(ctx, change) {
                    self.reveal_hit(ctx);
                    if all {
                        self.shell.notice(format!("Replaced {count} matches"));
                    }
                }
            }
            Err(message) => self.shell.notice(message),
        }
    }

    pub fn find_bar(&mut self, ui: &mut Ui, enabled: bool) {
        let ctx = ui.ctx().clone();
        let t = self.shell.t;
        let mut close = false;
        let mut step = None;
        let mut replace = None;
        let mut refresh = false;
        let focus = ctx.memory(|m| m.focused());
        if enabled && (focus == Some(QUERY_ID.into()) || focus == Some(REPLACE_ID.into())) {
            if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Enter)) {
                step = Some(true);
            } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter)) {
                if focus == Some(REPLACE_ID.into()) {
                    replace = Some(false);
                } else {
                    step = Some(false);
                }
            }
        }
        let f = &mut self.find;
        ui.horizontal(|ui| {
            let w = (ui.available_width() - 395.).clamp(110., 460.);
            let mut entry = TextEdit::singleline(&mut f.query)
                .id(QUERY_ID.into())
                .hint_text("Find in source")
                .desired_width(w)
                .char_limit(257)
                .interactive(enabled)
                .show(ui);
            if enabled && std::mem::take(&mut f.focus) {
                entry.response.request_focus();
                entry
                    .state
                    .cursor
                    .set_char_range(Some(CCursorRange::select_all(&entry.galley)));
                entry.state.store(&ctx, entry.response.id);
            }
            refresh = entry.response.changed();
            refresh |= ui
                .toggle_value(&mut f.case, "Aa")
                .on_hover_text("Match case")
                .changed();
            let count = if f.hits.is_empty() {
                "0 / 0".into()
            } else {
                format!("{} / {}", f.index + 1, f.hits.len())
            };
            ui.label(pulse_ui::small(t, count));
            ui.add_enabled_ui(!f.hits.is_empty(), |ui| {
                if pulse_ui::glyph_button(ui, "\u{e70e}", "Previous  (Shift+F3)").clicked() {
                    step = Some(true);
                }
                if pulse_ui::glyph_button(ui, "\u{e70d}", "Next  (F3)").clicked() {
                    step = Some(false);
                }
            });
            ui.toggle_value(&mut f.replace, "Replace");
            close = pulse_ui::glyph_button(ui, "\u{e711}", "Close find  (Esc)").clicked();
        });
        if f.replace {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 395.).clamp(110., 460.);
                ui.add(
                    TextEdit::singleline(&mut f.replacement)
                        .id(REPLACE_ID.into())
                        .hint_text("Replace with")
                        .desired_width(w)
                        .char_limit(1025)
                        .interactive(enabled),
                );
                ui.add_enabled_ui(!f.hits.is_empty(), |ui| {
                    if ui.button("Replace").clicked() {
                        replace = Some(false);
                    }
                    if ui.button("Replace all").clicked() {
                        replace = Some(true);
                    }
                });
            });
        }
        if !enabled {
            return;
        }
        if close || ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            self.find.visible = false;
            ctx.memory_mut(|m| m.request_focus(SOURCE_ID.into()));
        } else if refresh {
            if self.find.query.chars().count() > 256 {
                self.shell
                    .notice("Find text must be at most 256 characters.");
            }
            self.find.reindex(&self.doc.text, 0);
            self.reveal_hit(&ctx);
        } else if let Some(back) = step {
            self.step_find(&ctx, back);
        } else if let Some(all) = replace {
            self.replace_hits(&ctx, all);
        }
    }
}
