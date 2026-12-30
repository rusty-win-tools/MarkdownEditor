use crate::{
    Editor, SOURCE_ID,
    document::{self, Document, Outcome, WritePlan},
    markdown,
};
use pulse_ui::{
    eframe,
    egui::{self, Context, TextEdit, ViewportCommand},
};
use std::{
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

pub enum Intent {
    New,
    Open(PathBuf),
    Close,
}

pub enum Purpose {
    Save(Option<Intent>),
    Export,
}

pub enum Dialog {
    Unsaved(Intent),
    Conflict(WritePlan, Purpose),
    Link(String),
    Error(String),
}

enum Done {
    Open(Document),
    Write(WritePlan, Purpose, Outcome),
}

pub struct Job {
    label: &'static str,
    thread: thread::JoinHandle<Result<Done, String>>,
    opening: bool,
}

fn picker(frame: &eframe::Frame, current: Option<&Path>, html: bool) -> rfd::FileDialog {
    let mut picker = rfd::FileDialog::new().set_parent(frame);
    if let Some(parent) = current.and_then(Path::parent)
        && !parent.as_os_str().is_empty()
    {
        picker = picker.set_directory(parent);
    }
    if html {
        picker.add_filter("HTML document", document::HTML_EXTENSIONS)
    } else {
        picker.add_filter("Markdown or text", document::EXTENSIONS)
    }
}

fn choose_path(frame: &eframe::Frame, doc: &Document, html: bool) -> Option<PathBuf> {
    let mut suggested = PathBuf::from(doc.name());
    if html {
        suggested.set_extension("html");
    }
    let mut path = picker(frame, doc.path.as_deref(), html)
        .set_title(if html {
            "Export HTML"
        } else {
            "Save Markdown as"
        })
        .set_file_name(suggested.to_string_lossy())
        .save_file()?;
    if path.extension().is_none() {
        path.set_extension(if html { "html" } else { "md" });
    }
    Some(path)
}

fn commit(mut plan: WritePlan, purpose: Purpose) -> Result<Done, String> {
    let outcome = plan
        .commit()
        .map_err(|e| format!("Could not write {}.\n\n{e}", plan.path.display()))?;
    Ok(Done::Write(plan, purpose, outcome))
}

impl Editor {
    fn run_job(
        &mut self,
        label: &'static str,
        opening: bool,
        task: impl FnOnce() -> Result<Done, String> + Send + 'static,
    ) {
        match thread::Builder::new().name(label.into()).spawn(task) {
            Ok(thread) => {
                self.job = Some(Job {
                    label,
                    thread,
                    opening,
                })
            }
            Err(e) => {
                self.dialog = Some(Dialog::Error(format!("Couldn't start file operation: {e}")))
            }
        }
    }

    pub fn open_dialog(&mut self, ctx: &Context, frame: &eframe::Frame) {
        if let Some(path) = picker(frame, self.doc.path.as_deref(), false)
            .set_title("Open Markdown or text")
            .pick_file()
        {
            self.request(ctx, Intent::Open(path));
        }
    }

    pub fn request(&mut self, ctx: &Context, intent: Intent) {
        if self.doc.dirty() {
            self.dialog = Some(Dialog::Unsaved(intent));
        } else {
            self.proceed(ctx, intent);
        }
    }

    fn proceed(&mut self, ctx: &Context, intent: Intent) {
        match intent {
            Intent::New => self.install(ctx, Document::default()),
            Intent::Open(path) => {
                self.run_job("Opening document", true, move || {
                    Document::open(path.clone())
                        .map(Done::Open)
                        .map_err(|e| format!("Could not open {}.\n\n{e}", path.display()))
                });
            }
            Intent::Close => {
                self.allow_exit = true;
                ctx.send_viewport_cmd(ViewportCommand::Close);
            }
        }
    }

    fn install(&mut self, ctx: &Context, doc: Document) {
        self.doc = doc;
        self.find = Default::default();
        self.reader.refresh(true);
        self.stats.refresh(&self.doc.text, 0);
        self.page = self.page.min(1);
        self.reset_scroll = true;
        TextEdit::store_state(ctx, SOURCE_ID.into(), Default::default());
        self.select(ctx, 0..0, true);
        ctx.request_repaint();
    }

    pub fn save(&mut self, frame: &eframe::Frame, save_as: bool, then: Option<Intent>) {
        let path = if save_as || self.doc.path.is_none() {
            let Some(path) = choose_path(frame, &self.doc, false) else {
                return;
            };
            path
        } else {
            self.doc.path.clone().unwrap()
        };
        match self.doc.save_to(path) {
            Ok(plan) => self.run_job("Saving document", false, move || {
                commit(plan, Purpose::Save(then))
            }),
            Err(e) => self.dialog = Some(Dialog::Error(e)),
        }
    }

    pub fn export(&mut self, frame: &eframe::Frame) {
        let Some(path) = choose_path(frame, &self.doc, true) else {
            return;
        };
        let source = self.doc.text.clone();
        let title = self.doc.name().to_owned();
        self.run_job("Exporting HTML", false, move || {
            document::validate_path(&path, true)?;
            let data = markdown::export(&source, &title)?.into();
            commit(
                WritePlan {
                    data,
                    path,
                    expected: None,
                },
                Purpose::Export,
            )
        });
    }

    pub fn poll_files(&mut self, ctx: &Context) {
        if !self
            .job
            .as_ref()
            .is_some_and(|job| job.thread.is_finished())
        {
            return;
        }
        let job = self.job.take().unwrap();
        let done = job.thread.join().unwrap_or_else(|_| {
            Err("The file operation was interrupted. Check the destination before retrying.".into())
        });
        match done {
            Ok(Done::Open(doc)) => self.install(ctx, doc),
            Ok(Done::Write(plan, purpose, Outcome::Conflict)) => {
                self.dialog = Some(Dialog::Conflict(plan, purpose));
            }
            Ok(Done::Write(plan, Purpose::Save(then), Outcome::Written)) => {
                self.doc.saved(plan);
                self.shell.notice(format!("Saved {}", self.doc.name()));
                if let Some(next) = then {
                    self.proceed(ctx, next);
                }
            }
            Ok(Done::Write(plan, Purpose::Export, Outcome::Written)) => {
                self.shell
                    .notice(format!("Exported {}", plan.path.display()));
            }
            Err(e) => self.dialog = Some(Dialog::Error(e)),
        }
        ctx.request_repaint();
    }

    pub fn intercept_close(&mut self, ctx: &Context) {
        if self.allow_exit || !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        if let Some(job) = &self.job {
            if job.opening {
                self.job = None;
            } else {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                self.shell
                    .notice("Wait for the write to finish, then close.");
                return;
            }
        }
        if self.doc.dirty() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            if !matches!(self.dialog, Some(Dialog::Conflict(..))) {
                self.dialog = Some(Dialog::Unsaved(Intent::Close));
            }
        }
    }

    pub fn modals(&mut self, ctx: &Context, frame: &eframe::Frame) {
        let t = self.shell.t;
        if let Some(job) = &self.job {
            ctx.request_repaint_after(Duration::from_millis(25));
            let cancel = egui::Modal::new("file-progress".into())
                .frame(pulse_ui::card(t))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(job.label);
                        job.opening && ui.button("Cancel").clicked()
                    })
                    .inner
                })
                .inner;
            if cancel {
                self.job = None;
            }
            return;
        }
        let Some(dialog) = self.dialog.take() else {
            return;
        };
        enum Choice {
            Save,
            Discard,
            Replace,
            Another,
            Cancel,
            Visit,
            Copy,
        }
        let mut choice = None;
        let title = match &dialog {
            Dialog::Unsaved(_) => "Save changes first?",
            Dialog::Conflict(plan, _) if plan.expected.is_none() => {
                "File removed outside the editor"
            }
            Dialog::Conflict(plan, _) if self.doc.path.as_ref() == Some(&plan.path) => {
                "File changed outside the editor"
            }
            Dialog::Conflict(..) => "Replace an existing file?",
            Dialog::Link(_) => "Open a website?",
            Dialog::Error(_) => "Couldn’t finish that action",
        };
        let close = pulse_ui::dialog(ctx, t, title, |ui| {
            match &dialog {
                Dialog::Unsaved(_) => {
                    ui.label(format!(
                        "{} has unsaved changes. Discarding them cannot be undone.",
                        self.doc.name()
                    ));
                    ui.horizontal(|ui| {
                        if pulse_ui::primary(ui, t, "Save").clicked() {
                            choice = Some(Choice::Save);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(Choice::Cancel);
                        }
                        if ui.button("Discard changes").clicked() {
                            choice = Some(Choice::Discard);
                        }
                    });
                }
                Dialog::Conflict(plan, _) => {
                    ui.add(
                        egui::Label::new(plan.path.display().to_string())
                            .wrap()
                            .selectable(true),
                    );
                    let missing = plan.expected.is_none();
                    ui.colored_label(t.warning, if missing {
                        "This file no longer exists. Write a new copy here or choose another location."
                    } else {
                        "Replacing this file will discard the version on disk. Choose another name to keep both, or cancel and use Reload to inspect the disk version."
                    });
                    ui.horizontal(|ui| {
                        if pulse_ui::primary(ui, t, "Choose another…").clicked() {
                            choice = Some(Choice::Another);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(Choice::Cancel);
                        }
                        if ui
                            .button(if missing {
                                "Recreate"
                            } else {
                                "Replace disk file"
                            })
                            .clicked()
                        {
                            choice = Some(Choice::Replace);
                        }
                    });
                }
                Dialog::Link(address) => {
                    ui.label("Opening this address leaves the editor and may send information to the website.");
                    egui::ScrollArea::vertical()
                        .max_height(140.)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(address).wrap().selectable(true));
                        });
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            choice = Some(Choice::Cancel);
                        }
                        if ui.button("Copy address").clicked() {
                            choice = Some(Choice::Copy);
                        }
                        if ui.button("Open in browser").clicked() {
                            choice = Some(Choice::Visit);
                        }
                    });
                }
                Dialog::Error(message) => {
                    egui::ScrollArea::vertical()
                        .max_height(200.)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(message).wrap().selectable(true));
                        });
                    ui.label(pulse_ui::small(
                        t,
                        "The current document is still in the editor.",
                    ));
                    if ui.button("Back to document").clicked() {
                        choice = Some(Choice::Cancel);
                    }
                }
            }
            choice.is_some()
        });
        if !close {
            self.dialog = Some(dialog);
            return;
        }
        match (dialog, choice) {
            (Dialog::Unsaved(next), Some(Choice::Save)) => self.save(frame, false, Some(next)),
            (Dialog::Unsaved(next), Some(Choice::Discard)) => self.proceed(ctx, next),
            (Dialog::Conflict(plan, purpose), Some(Choice::Replace)) => {
                self.run_job("Writing file", false, move || commit(plan, purpose));
            }
            (Dialog::Conflict(_, Purpose::Save(next)), Some(Choice::Another)) => {
                self.save(frame, true, next)
            }
            (Dialog::Conflict(_, Purpose::Export), Some(Choice::Another)) => self.export(frame),
            (Dialog::Link(address), Some(Choice::Copy)) => {
                ctx.copy_text(address);
                self.shell.notice("Link copied");
            }
            (Dialog::Link(address), Some(Choice::Visit)) => {
                ctx.open_url(egui::OpenUrl::new_tab(address))
            }
            _ => {}
        }
        ctx.request_repaint();
    }
}
