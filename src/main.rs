#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod document;
mod edit;
mod find;
mod markdown;
mod preview;
mod work;

use document::Document;
use edit::Format;
use pulse_ui::{
    Shell, bold, eframe,
    egui::{
        self, Align, Button, Context, FontId, Frame, Key, Label, Layout, Margin, Modifiers,
        RichText, ScrollArea, TextEdit, Ui, ViewportCommand,
        text::{CCursor, CCursorRange, LayoutJob, TextFormat},
        vec2,
    },
    glyph_button, small,
};
use std::{ops::Range, path::PathBuf};
use work::{Dialog, Intent};

const SOURCE_ID: &str = "markdown-source";
const MODES: &[(&str, &str)] = &[
    ("\u{e8a1}", "Split view"),
    ("\u{e70f}", "Source"),
    ("\u{e890}", "Preview"),
    ("\u{e8fd}", "Outline"),
];

fn main() {
    pulse_ui::run("MarkdownEditor", |cc, shell| {
        Editor::new(&cc.egui_ctx, shell)
    });
}

enum Action {
    New,
    Open,
    Reload,
    Save(bool),
    Export,
    Find(bool),
    Step(bool),
    Tool(Format),
    Mode(usize),
    Jump(usize),
}

#[derive(Default)]
struct Stats {
    words: usize,
    lines: usize,
    cursor: usize,
    line: usize,
    column: usize,
}

impl Stats {
    fn refresh(&mut self, text: &str, at: usize) {
        self.words = text.split_whitespace().count();
        self.lines = text.matches('\n').count() + 1;
        self.position(text, at);
    }

    fn position(&mut self, text: &str, at: usize) {
        self.cursor = at;
        let before = &text[..edit::byte_at(text, at)];
        self.line = before.matches('\n').count() + 1;
        self.column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    }
}

struct Editor {
    shell: Shell,
    page: usize,
    doc: Document,
    title: String,
    stats: Stats,
    reader: preview::Reader,
    find: find::Finder,
    reveal: Option<usize>,
    reset_scroll: bool,
    job: Option<work::Job>,
    dialog: Option<Dialog>,
    allow_exit: bool,
}

impl Editor {
    fn new(ctx: &Context, shell: Shell) -> Self {
        let mut app = Self {
            shell,
            page: 0,
            doc: Document::default(),
            title: String::new(),
            stats: Stats::default(),
            reader: preview::Reader::default(),
            find: find::Finder::default(),
            reveal: None,
            reset_scroll: false,
            job: None,
            dialog: None,
            allow_exit: false,
        };
        let mut paths = std::env::args_os().skip(1).map(PathBuf::from);
        if let Some(path) = paths.next() {
            if paths.next().is_none() {
                app.request(ctx, Intent::Open(path));
            } else {
                app.dialog = Some(Dialog::Error(
                    "Open one Markdown document at a time.".into(),
                ));
            }
        } else {
            app.request(ctx, Intent::New);
        }
        app
    }

    fn shortcut(&self, ctx: &Context) -> Option<Action> {
        let key = |mods: Modifiers, k| {
            ctx.input_mut(|i| i.modifiers.matches_exact(mods) && i.consume_key(mods, k))
        };
        let ctrl = Modifiers::CTRL;
        let shift = Modifiers::SHIFT;
        for (mods, k, action) in [
            (ctrl | shift, Key::S, Action::Save(true)),
            (ctrl | shift, Key::B, Action::Tool(Format::Bold)),
            (ctrl, Key::N, Action::New),
            (ctrl, Key::O, Action::Open),
            (ctrl, Key::S, Action::Save(false)),
            (ctrl, Key::E, Action::Export),
            (ctrl, Key::F, Action::Find(false)),
            (ctrl, Key::H, Action::Find(true)),
            (shift, Key::F3, Action::Step(true)),
            (Modifiers::NONE, Key::F3, Action::Step(false)),
            (Modifiers::NONE, Key::F6, Action::Mode((self.page + 1) % 3)),
            (
                ctrl,
                Key::P,
                Action::Mode(if self.page == 2 { 0 } else { 2 }),
            ),
            (ctrl, Key::I, Action::Tool(Format::Italic)),
            (ctrl, Key::K, Action::Tool(Format::Link)),
            (ctrl, Key::Num1, Action::Tool(Format::Heading(1))),
            (ctrl, Key::Num2, Action::Tool(Format::Heading(2))),
            (ctrl, Key::Num3, Action::Tool(Format::Heading(3))),
        ] {
            if key(mods, k) {
                return Some(action);
            }
        }
        None
    }

    fn act(&mut self, ctx: &Context, frame: &eframe::Frame, action: Action) {
        match action {
            Action::New => self.request(ctx, Intent::New),
            Action::Open => self.open_dialog(ctx, frame),
            Action::Reload => {
                if let Some(path) = &self.doc.path {
                    self.request(ctx, Intent::Open(path.clone()));
                }
            }
            Action::Save(save_as) => self.save(frame, save_as, None),
            Action::Export => self.export(frame),
            Action::Find(replace) => self.open_find(ctx, replace),
            Action::Step(back) => self.step_find(ctx, back),
            Action::Mode(mode) => self.set_mode(ctx, mode),
            Action::Jump(byte) => {
                self.set_mode(ctx, 0);
                let at = self.doc.text[..byte].chars().count();
                self.select(ctx, at..at, true);
            }
            Action::Tool(op) => {
                if self.page > 1 {
                    self.set_mode(ctx, 0);
                }
                let selection = TextEdit::load_state(ctx, SOURCE_ID.into())
                    .and_then(|state| state.cursor.char_range())
                    .unwrap_or_default();
                self.apply(
                    ctx,
                    edit::format(&self.doc.text, selection.as_sorted_char_range(), op),
                );
            }
        }
        ctx.request_repaint();
    }

    fn set_mode(&mut self, ctx: &Context, mode: usize) {
        self.page = mode;
        if mode >= 2 {
            self.find.visible = false;
            ctx.memory_mut(|m| m.surrender_focus(SOURCE_ID.into()));
        } else {
            self.reveal = Some(self.stats.cursor);
            ctx.memory_mut(|m| m.request_focus(SOURCE_ID.into()));
        }
        ctx.request_repaint();
    }

    fn select(&mut self, ctx: &Context, range: Range<usize>, focus: bool) {
        let mut state = TextEdit::load_state(ctx, SOURCE_ID.into()).unwrap_or_default();
        let cursor = CCursorRange::two(CCursor::new(range.start), CCursor::new(range.end));
        state.cursor.set_char_range(Some(cursor));
        state.store(ctx, SOURCE_ID.into());
        self.stats.position(&self.doc.text, range.end);
        self.reveal = Some(range.end);
        if focus {
            ctx.memory_mut(|m| m.request_focus(SOURCE_ID.into()));
        }
        ctx.request_repaint();
    }

    fn changed(&mut self, cursor: usize) {
        self.stats.refresh(&self.doc.text, cursor);
        self.reader.refresh(false);
        if self.find.visible {
            self.find
                .reindex(&self.doc.text, edit::byte_at(&self.doc.text, cursor));
        }
    }

    fn apply(&mut self, ctx: &Context, change: edit::Edit) -> bool {
        if let Err(e) = self.doc.check_edit(&change.text) {
            self.shell.notice(e);
            return false;
        }
        let mut state = TextEdit::load_state(ctx, SOURCE_ID.into()).unwrap_or_default();
        let cursor = state.cursor.char_range().unwrap_or_default();
        let mut undo = state.undoer();
        undo.add_undo(&(cursor, std::mem::replace(&mut self.doc.text, change.text)));
        state.set_undoer(undo);
        state.store(ctx, SOURCE_ID.into());
        self.changed(change.selection.end);
        self.select(ctx, change.selection, true);
        true
    }

    fn file_bar(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = self.shell.t;
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), pulse_ui::CONTROL),
            Layout::right_to_left(Align::Center),
            |ui| {
                if glyph_button(ui, "\u{e721}", "Find in source  (Ctrl+F)").clicked() {
                    *action = Some(Action::Find(false));
                }
                if ui
                    .button("Export HTML")
                    .on_hover_text("Export the current buffer  (Ctrl+E)")
                    .clicked()
                {
                    *action = Some(Action::Export);
                }
                if ui
                    .button("Save as…")
                    .on_hover_text("Ctrl+Shift+S")
                    .clicked()
                {
                    *action = Some(Action::Save(true));
                }
                if pulse_ui::primary(ui, t, "Save")
                    .on_hover_text("Ctrl+S")
                    .clicked()
                {
                    *action = Some(Action::Save(false));
                }
                if ui.button("Open").on_hover_text("Ctrl+O").clicked() {
                    *action = Some(Action::Open);
                }
                if ui.button("New").on_hover_text("Ctrl+N").clicked() {
                    *action = Some(Action::New);
                }
                if self.doc.path.is_some()
                    && glyph_button(ui, "\u{e72c}", "Reload from disk").clicked()
                {
                    *action = Some(Action::Reload);
                }
                let name = if self.doc.dirty() {
                    format!("●  {}", self.doc.name())
                } else {
                    self.doc.name().into()
                };
                let detail = self
                    .doc
                    .path
                    .as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "Not saved yet".into());
                let (rect, r) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 36.), egui::Sense::hover());
                pulse_ui::text(
                    ui,
                    rect,
                    &name,
                    bold(19.),
                    if self.doc.dirty() { t.accent } else { t.ink },
                    Align::Min,
                );
                r.on_hover_text(detail);
            },
        );
    }

    fn tools(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = self.shell.t;
        Frame::NONE
            .fill(t.panel)
            .corner_radius(10)
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.spacing_mut().button_padding = vec2(8., 4.);
                    ui.spacing_mut().interact_size = vec2(32., 30.);
                    ui.spacing_mut().item_spacing.x = 5.;
                    ui.menu_button("Heading ▾", |ui| {
                        for n in 0..=6 {
                            let name = if n == 0 {
                                "Paragraph".into()
                            } else {
                                format!("Heading {n}")
                            };
                            if ui.button(name).clicked() {
                                *action = Some(Action::Tool(Format::Heading(n)));
                                ui.close();
                            }
                        }
                    });
                    ui.separator();
                    for (label, help, op) in [
                        (
                            RichText::new("B").font(bold(16.)),
                            "Bold  (Ctrl+Shift+B)",
                            Format::Bold,
                        ),
                        (
                            RichText::new("I").italics().size(16.),
                            "Italic  (Ctrl+I)",
                            Format::Italic,
                        ),
                        (
                            RichText::new("S").strikethrough(),
                            "Strikethrough",
                            Format::Strike,
                        ),
                        (RichText::new("<>").monospace(), "Inline code", Format::Code),
                        (
                            RichText::new("\u{e71b}").font(pulse_ui::symbol(15.)),
                            "Link  (Ctrl+K)",
                            Format::Link,
                        ),
                        (RichText::new("“”"), "Quote", Format::Quote),
                        (
                            RichText::new("\u{e8fd}").font(pulse_ui::symbol(15.)),
                            "Bullets",
                            Format::Bullets,
                        ),
                        (RichText::new("1."), "Numbered list", Format::Numbers),
                        (RichText::new("☑"), "Task list", Format::Tasks),
                    ] {
                        if ui
                            .add_sized([33., 30.], Button::new(label))
                            .on_hover_text(help)
                            .clicked()
                        {
                            *action = Some(Action::Tool(op));
                        }
                    }
                    ui.separator();
                    ui.menu_button("Insert ▾", |ui| {
                        for (label, op) in [
                            ("Code block", Format::Fence),
                            ("Table", Format::Table),
                            ("Horizontal rule", Format::Rule),
                        ] {
                            if ui.button(label).clicked() {
                                *action = Some(Action::Tool(op));
                                ui.close();
                            }
                        }
                    });
                });
            });
    }

    fn source(&mut self, ui: &mut Ui, enabled: bool) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            ui.label(RichText::new("MARKDOWN").font(bold(13.)).color(t.accent));
            if self.doc.dirty() {
                ui.label(small(t, "Unsaved"));
            }
        });
        ui.separator();
        let height = ui.available_height();
        let mut scroll = ScrollArea::vertical()
            .id_salt("source-scroll")
            .auto_shrink([false; 2]);
        if self.reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            let previous = self.doc.text.clone();
            let hit = self.find.active();
            let mut layout = |ui: &Ui, text: &dyn egui::TextBuffer, width: f32| {
                let s = text.as_str();
                let mut job = LayoutJob::default();
                let plain = TextFormat {
                    font_id: FontId::monospace(15.),
                    line_height: Some(22.),
                    color: t.ink,
                    ..Default::default()
                };
                job.wrap.max_width = width;
                if let Some(hit) = &hit
                    && let Some(found) = s.get(hit.clone())
                {
                    job.append(&s[..hit.start], 0., plain.clone());
                    let selected = TextFormat {
                        color: t.contrast,
                        background: t.warning,
                        ..plain.clone()
                    };
                    job.append(found, 0., selected);
                    job.append(&s[hit.end..], 0., plain);
                } else {
                    job.append(s, 0., plain);
                }
                ui.painter().layout_job(job)
            };
            let out = TextEdit::multiline(&mut self.doc.text)
                .code_editor()
                .id(SOURCE_ID.into())
                .cursor_at_end(false)
                .frame(false)
                .desired_width(f32::INFINITY)
                .desired_rows(1)
                .min_size(vec2(0., height.max(22.)))
                .interactive(enabled)
                .char_limit(document::MAX_BYTES + 1)
                .hint_text("# Start writing…")
                .layouter(&mut layout)
                .show(ui);
            let cursor = out
                .state
                .cursor
                .char_range()
                .unwrap_or_default()
                .primary
                .index;
            if out.response.changed() {
                if let Err(e) = self.doc.check_edit(&self.doc.text) {
                    self.doc.text = previous;
                    self.shell.notice(e);
                    let pos = self.stats.cursor;
                    self.select(ui.ctx(), pos..pos, true);
                } else {
                    self.changed(cursor);
                    ui.ctx().request_repaint();
                }
            } else if self.stats.cursor != cursor {
                self.stats.position(&self.doc.text, cursor);
            }
            if let Some(at) = self.reveal.take() {
                let caret = out
                    .galley
                    .pos_from_cursor(CCursor::new(at))
                    .translate(out.galley_pos.to_vec2());
                ui.scroll_to_rect(caret, Some(Align::Center));
            }
        });
    }

    fn preview(&mut self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = self.shell.t;
        ui.horizontal(|ui| {
            ui.label(RichText::new("PREVIEW").font(bold(13.)).color(t.series[0]));
            if self.reader.updating() {
                ui.label(small(t, "Updating…"));
            }
            if self.page == 2 {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Edit source").clicked() {
                        *action = Some(Action::Mode(1));
                    }
                    if ui.button("Split view").clicked() {
                        *action = Some(Action::Mode(0));
                    }
                });
            }
        });
        ui.separator();
        let mut scroll = ScrollArea::vertical()
            .id_salt("preview-scroll")
            .auto_shrink([false; 2]);
        if self.reset_scroll {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            ui.set_width((ui.available_width() - 6.).max(1.));
            if let Some(address) = self.reader.show(ui, t) {
                self.dialog = Some(Dialog::Link(address));
            }
        });
    }

    fn outline(&self, ui: &mut Ui, action: &mut Option<Action>) {
        let t = self.shell.t;
        ui.label(pulse_ui::section("Document outline"));
        if self.reader.updating() {
            ui.spinner();
            return;
        }
        let page = match &self.reader.page {
            Ok(page) => page,
            Err(e) => {
                ui.colored_label(t.warning, e);
                return;
            }
        };
        if page.headings.is_empty() {
            ui.label(small(t, "Headings from # through ###### appear here. Use Heading in the source toolbar to add one."));
            if ui.button("Write a heading").clicked() {
                *action = Some(Action::Tool(Format::Heading(1)));
            }
            return;
        }
        ui.label(small(
            t,
            format!(
                "{} headings  ·  Select a heading to jump to the source",
                page.headings.len()
            ),
        ));
        ScrollArea::vertical().show_rows(ui, pulse_ui::ROW, page.headings.len(), |ui, rows| {
            for index in rows {
                let h = &page.headings[index];
                let level = format!("H{}", h.level);
                let name = format!("{}{}", "    ".repeat(h.level - 1), h.name);
                let line = format!("Line {}", h.line);
                let cells = [
                    (level.as_str(), 0.09, Align::Min),
                    (name.as_str(), 0.74, Align::Min),
                    (line.as_str(), 0.17, Align::Max),
                ];
                if pulse_ui::row(ui, t, &cells, false, false).clicked() {
                    *action = Some(Action::Jump(h.byte));
                }
            }
        });
    }

    fn workspace(&mut self, ctx: &Context, enabled: bool, action: &mut Option<Action>) {
        let t = self.shell.t;
        let inset = if ctx.content_rect().width() < 980. {
            12
        } else {
            18
        };
        let canvas = Frame::NONE.fill(t.base).inner_margin(Margin::same(inset));
        egui::CentralPanel::default().frame(canvas).show(ctx, |ui| {
            if !enabled {
                ui.disable();
            }
            ui.spacing_mut().item_spacing = vec2(8., 8.);
            self.file_bar(ui, action);
            if self.page <= 1 {
                self.tools(ui, action);
                if self.find.visible {
                    self.find_bar(ui, enabled);
                }
            }
            let pane = pulse_ui::card(t).inner_margin(Margin::symmetric(14, 10));
            match self.page {
                0 => ui.columns(2, |cols| {
                    pane.show(&mut cols[0], |ui| {
                        ui.take_available_space();
                        self.source(ui, enabled);
                    });
                    pane.show(&mut cols[1], |ui| {
                        ui.take_available_space();
                        self.preview(ui, action);
                    });
                }),
                page => {
                    pane.show(ui, |ui| {
                        ui.take_available_space();
                        match page {
                            1 => self.source(ui, enabled),
                            2 => self.preview(ui, action),
                            _ => self.outline(ui, action),
                        }
                    });
                }
            }
            self.reset_scroll = false;
        });
    }

    fn status(&mut self, ctx: &Context) {
        let t = self.shell.t;
        let name = format!(
            "{}{} — Rusty Markdown Editor",
            if self.doc.dirty() { "* " } else { "" },
            self.doc.name()
        );
        if self.title != name {
            ctx.send_viewport_cmd(ViewportCommand::Title(name.clone()));
            self.title = name;
        }
        egui::TopBottomPanel::bottom("status")
            .show_separator_line(false)
            .frame(
                Frame::NONE
                    .fill(t.base)
                    .inner_margin(Margin::symmetric(16, 3)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = 20.;
                ui.horizontal(|ui| {
                    let s = &self.stats;
                    ui.label(small(
                        t,
                        format!("{} words   ·   {} lines", s.words, s.lines),
                    ));
                    if self.page <= 1 {
                        ui.label(small(t, format!("  Ln {}, Col {}", s.line, s.column)));
                    }
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add(Label::new(small(t, self.doc.encoding())).truncate());
                    });
                });
            });
    }
}

impl eframe::App for Editor {
    fn update(&mut self, ctx: &Context, frame: &mut eframe::Frame) {
        self.poll_files(ctx);
        self.intercept_close(ctx);
        self.reader.poll(ctx, &self.doc.text);
        let enabled = self.dialog.is_none() && self.job.is_none() && !self.allow_exit;
        let mut action = if enabled { self.shortcut(ctx) } else { None };
        let old_page = self.page;
        self.shell.nav(
            ctx,
            &mut self.page,
            MODES,
            "F6   Cycle views\nCtrl+P   Preview\nCtrl+F   Find\nCtrl+H   Replace",
        );
        if old_page != self.page {
            self.set_mode(ctx, self.page);
        }
        ctx.input_mut(|i| {
            for e in &mut i.events {
                if let egui::Event::Paste(s) = e
                    && s.contains('\r')
                {
                    *s = document::normalize(s);
                }
            }
        });
        self.status(ctx);
        self.workspace(ctx, enabled, &mut action);
        if enabled && self.dialog.is_none() {
            let mut dropped = pulse_ui::dropped(ctx);
            match dropped.len() {
                0 => {
                    if let Some(action) = action {
                        self.act(ctx, frame, action);
                    }
                }
                1 => self.request(ctx, Intent::Open(dropped.remove(0))),
                _ => {
                    self.dialog = Some(Dialog::Error(
                        "Drop one Markdown or text file at a time.".into(),
                    ))
                }
            }
        }
        self.modals(ctx, frame);
        self.shell.finish(ctx);
    }
}
