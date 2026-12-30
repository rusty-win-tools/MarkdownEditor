use crate::markdown::{self, Block, Kind, Page, Span};
use pulldown_cmark::Alignment;
use pulse_ui::{
    Palette, bold,
    egui::{
        self, Align, Color32, FontId, Frame, Label, Layout, Margin, ScrollArea, Stroke, Ui,
        text::{LayoutJob, TextFormat},
    },
    small,
};
use std::{
    thread,
    time::{Duration, Instant},
};

pub struct Reader {
    pub page: Result<Page, String>,
    pending: Option<Instant>,
    worker: Option<thread::JoinHandle<Result<Page, String>>>,
    heights: Vec<f32>,
    width: f32,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            page: Ok(Page::default()),
            pending: None,
            worker: None,
            heights: Vec::new(),
            width: 0.,
        }
    }
}

impl Reader {
    pub fn refresh(&mut self, reset: bool) {
        if reset {
            self.page = Ok(Page::default());
            self.heights.clear();
            self.pending = Some(Instant::now());
        } else if self.pending.is_none() {
            self.pending = Some(Instant::now() + Duration::from_millis(100));
        }
    }

    pub fn updating(&self) -> bool {
        self.pending.is_some() || self.worker.is_some()
    }

    pub fn poll(&mut self, ctx: &egui::Context, source: &str) {
        if self.worker.as_ref().is_some_and(|w| w.is_finished()) {
            let result = self.worker.take().unwrap().join();
            if self.pending.is_none() {
                self.page =
                    result.unwrap_or_else(|_| Err("Could not render this document.".into()));
                self.heights.clear();
            }
        }
        if self.worker.is_none()
            && let Some(due) = self.pending
        {
            if let Some(wait) = due.checked_duration_since(Instant::now()) {
                ctx.request_repaint_after(wait);
                return;
            }
            self.pending = None;
            let text = source.to_owned();
            match thread::Builder::new()
                .name("Preview".into())
                .spawn(move || markdown::render(&text))
            {
                Ok(worker) => self.worker = Some(worker),
                Err(e) => self.page = Err(format!("Cannot start the preview: {e}")),
            }
        }
        if self.worker.is_some() {
            ctx.request_repaint_after(Duration::from_millis(25));
        }
    }

    pub fn show(&mut self, ui: &mut Ui, t: Palette) -> Option<String> {
        let page = match &self.page {
            Ok(page) => page,
            Err(message) => {
                ui.colored_label(t.warning, message);
                return None;
            }
        };
        if page.blocks.is_empty() && !self.updating() {
            ui.add_space(26.);
            ui.label(pulse_ui::section("Live preview"));
            ui.label(small(t, "Start writing, open a file or drop Markdown here. Try # for a heading and - for a list."));
            return None;
        }
        let width = ui.available_width();
        if (self.width - width).abs() > 1. {
            self.width = width;
            self.heights.clear();
        }
        self.heights.resize(page.blocks.len(), 0.);
        let mut reader = Painter { t, clicked: None };
        for (i, (block, height)) in page.blocks.iter().zip(&mut self.heights).enumerate() {
            // Reuse the measured height outside the viewport instead of redoing
            // rich text layout for every paragraph when the cursor blinks.
            let size = egui::vec2(width, *height);
            if *height > 0.
                && !ui.is_rect_visible(egui::Rect::from_min_size(ui.next_widget_position(), size))
            {
                ui.allocate_space(size);
            } else {
                let r = ui.push_id(i, |ui| reader.block(ui, block));
                *height = r.response.rect.height();
            }
        }
        reader.clicked
    }
}

struct Painter {
    t: Palette,
    clicked: Option<String>,
}

impl Painter {
    fn spans(&mut self, ui: &mut Ui, spans: &[Span], size: f32, strong: bool, mono: bool) {
        let t = self.t;
        let mut job = LayoutJob::default();
        let mut urls = Vec::new();
        let mut pos = 0;
        for span in spans {
            let style = &span.style;
            let chars = span.text.chars().count();
            let code = mono || style.code;
            let color = if let Some(address) = &style.link {
                urls.push((pos..pos + chars, address));
                t.accent
            } else if code {
                t.series[0]
            } else {
                t.ink
            };
            pos += chars;
            let font_id = if code {
                FontId::monospace(14.)
            } else if strong || style.bold > 0 {
                bold(size)
            } else {
                FontId::proportional(size)
            };
            job.append(
                &span.text,
                0.,
                TextFormat {
                    font_id,
                    line_height: Some(size * 1.42),
                    color,
                    background: if style.code && !mono {
                        t.surface
                    } else {
                        Color32::TRANSPARENT
                    },
                    italics: style.italic > 0,
                    underline: if style.link.is_some() {
                        Stroke::new(1_f32, t.accent)
                    } else {
                        Stroke::NONE
                    },
                    strikethrough: if style.strike > 0 {
                        Stroke::new(1_f32, color)
                    } else {
                        Stroke::NONE
                    },
                    ..Default::default()
                },
            );
        }
        if job.is_empty() {
            ui.add_space(size);
            return;
        }
        job.wrap.max_width = ui.available_width().max(1.);
        let galley = ui.painter().layout_job(job);
        let r = ui.add(Label::new(galley.clone()).selectable(true));
        if !urls.is_empty()
            && let Some(position) = r.hover_pos()
        {
            let at = galley.cursor_from_pos(position - r.rect.min).index;
            if let Some((_, address)) = urls.iter().find(|(range, _)| range.contains(&at)) {
                if r.clicked() {
                    self.clicked = Some(address.to_string());
                }
                r.on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(format!("Review link\n{address}"));
            }
        }
    }

    fn table(&mut self, ui: &mut Ui, columns: &[Alignment], rows: &[Vec<Vec<Span>>]) {
        let t = self.t;
        if columns.is_empty() {
            return;
        }
        let width = ui.available_width().max(columns.len() as f32 * 104.);
        ScrollArea::horizontal()
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 1.;
                for (i, cells) in rows.iter().enumerate() {
                    let bg = if i == 0 {
                        t.hover
                    } else if i % 2 == 0 {
                        t.surface
                    } else {
                        t.base
                    };
                    Frame::NONE
                        .fill(bg)
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.columns(columns.len(), |cols| {
                                for ((col, alignment), cell) in
                                    cols.iter_mut().zip(columns).zip(cells)
                                {
                                    let align = match alignment {
                                        Alignment::Right => Align::Max,
                                        Alignment::Center => Align::Center,
                                        _ => Align::Min,
                                    };
                                    col.with_layout(Layout::top_down(align), |ui| {
                                        self.spans(ui, cell, 15., i == 0, false)
                                    });
                                }
                            });
                        });
                }
            });
    }

    fn block(&mut self, ui: &mut Ui, b: &Block) {
        let t = self.t;
        let left =
            (b.list_depth.saturating_sub(1).min(6) * 14) as i8 + if b.quoted { 12 } else { 0 };
        let margin = Margin {
            left,
            ..Margin::ZERO
        };
        let r = Frame::NONE.inner_margin(margin).show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().interact_size.y = 20.;
                if !b.marker.is_empty() {
                    ui.label(
                        egui::RichText::new(&b.marker)
                            .font(bold(16.))
                            .color(t.accent),
                    );
                } else if b.list_depth > 0 {
                    ui.add_space(14.);
                }
                ui.vertical(|ui| {
                    ui.set_width(ui.available_width());
                    match &b.kind {
                        Kind::Heading(level, _) => {
                            let size = [28., 24., 21., 19., 17., 16.][level - 1];
                            ui.add_space(4.);
                            self.spans(ui, &b.spans, size, true, false);
                            if *level <= 2 {
                                ui.separator();
                            }
                        }
                        Kind::Code(language) => {
                            Frame::NONE
                                .fill(t.base)
                                .corner_radius(8)
                                .inner_margin(10)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    if !language.is_empty() {
                                        ui.add(Label::new(small(t, language)).truncate());
                                    }
                                    self.spans(ui, &b.spans, 14., false, true);
                                });
                        }
                        Kind::Table { columns, rows } => self.table(ui, columns, rows),
                        Kind::Rule => {
                            ui.separator();
                        }
                        Kind::Prose => self.spans(ui, &b.spans, 16., false, false),
                    }
                });
            });
        });
        if b.quoted {
            let rect = r.response.rect;
            ui.painter().line_segment(
                [rect.left_top(), rect.left_bottom()],
                Stroke::new(3_f32, t.accent),
            );
        }
    }
}
