mod annotations;
mod document;
mod pdf_save;
mod renderer;
mod ui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(target_os = "android")]
use std::sync::OnceLock;

#[cfg(target_os = "android")]
static ANDROID_START_DIR: OnceLock<PathBuf> = OnceLock::new();

use eframe::egui;

use annotations::{
    Editor, HighlightStyle, PenStyle, TextStyle, Tool,
};
use document::Document;
use renderer::{PageCache, PageKey, Renderer};
use ui::sidebar::SidebarTab;
use ui::toolbar::{ToolbarState, ZoomAction};
use ui::viewport::{MAX_ZOOM, MIN_ZOOM, ViewState, ZoomMode};

const THUMB_CACHE_BYTES: usize = 5 * 1024 * 1024;

struct App {
    renderer: Renderer,
    doc: Option<Document>,
    page_cache: PageCache,
    thumb_cache: PageCache,
    inflight: HashSet<PageKey>,
    next_doc_id: u64,
    status: Option<String>,
    last_title: String,
    sidebar_open: bool,
    sidebar_tab: SidebarTab,
    tool: Tool,
    view: ViewState,
    page_input: String,
    editor: Editor,
    pen_style: PenStyle,
    highlight_style: HighlightStyle,
    text_style: TextStyle,
    pending_confirm: Option<PendingAction>,
    force_close: bool,
    dark_mode: bool,
    save_error: Option<String>,
    save_as_dialog: Option<SaveAsState>,
    logo: Option<egui::TextureHandle>,
    #[cfg(target_os = "android")]
    file_browser: Option<FileBrowser>,
}

#[cfg(target_os = "android")]
#[derive(Clone)]
struct FileBrowser {
    dir: PathBuf,
    entries: Vec<(PathBuf, bool)>,
    error: Option<String>,
}

#[cfg(target_os = "android")]
impl FileBrowser {
    fn new(dir: PathBuf) -> Self {
        let mut browser = Self {
            dir,
            entries: Vec::new(),
            error: None,
        };
        browser.refresh();
        browser
    }

    fn refresh(&mut self) {
        self.entries.clear();
        self.error = None;
        match std::fs::read_dir(&self.dir) {
            Ok(read_dir) => {
                let mut dirs = Vec::new();
                let mut files = Vec::new();
                for entry in read_dir.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().into_owned();
                    if name.starts_with('.') {
                        continue;
                    }
                    let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    if is_dir {
                        dirs.push((path, true));
                    } else if path
                        .extension()
                        .map(|e| e.to_string_lossy().eq_ignore_ascii_case("pdf"))
                        .unwrap_or(false)
                    {
                        files.push((path, false));
                    }
                }
                dirs.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
                files.sort_by(|a, b| a.0.file_name().cmp(&b.0.file_name()));
                dirs.extend(files);
                self.entries = dirs;
            }
            Err(err) => {
                self.error = Some(format!("Cannot read this folder: {err}"));
            }
        }
    }
}

#[derive(Clone)]
struct SaveAsState {
    directory: PathBuf,
    file_name: String,
    focus_requested: bool,
}

#[derive(Clone)]
enum PendingAction {
    Close,
    Open(PathBuf),
}

enum ConfirmChoice {
    Save,
    Discard,
    Cancel,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(
            egui::SystemTheme::Light,
        ));
        configure_fonts(&cc.egui_ctx);
        let logo = load_logo_texture(&cc.egui_ctx);

        #[allow(unused_mut)]
        let mut app = Self {
            renderer: Renderer::new(),
            doc: None,
            page_cache: PageCache::new(),
            thumb_cache: PageCache::with_budget(THUMB_CACHE_BYTES),
            inflight: HashSet::new(),
            next_doc_id: 1,
            status: None,
            last_title: String::new(),
            sidebar_open: false,
            sidebar_tab: SidebarTab::Thumbnails,
            tool: Tool::Select,
            view: ViewState::new(),
            page_input: "1".to_string(),
            editor: Editor::new(),
            pen_style: PenStyle::default(),
            highlight_style: HighlightStyle::default(),
            text_style: TextStyle::default(),
            pending_confirm: None,
            force_close: false,
            dark_mode: false,
            save_error: None,
            save_as_dialog: None,
            logo,
            #[cfg(target_os = "android")]
            file_browser: None,
        };

        #[cfg(not(target_os = "android"))]
        if let Some(arg) = std::env::args().nth(1) {
            app.open(Path::new(&arg));
        }

        app
    }

    fn open(&mut self, path: &Path) {
        let id = self.next_doc_id;
        self.next_doc_id += 1;

        match Document::open(path, id) {
            Ok(doc) => {
                self.page_cache.clear();
                self.thumb_cache.clear();
                self.inflight.clear();
                self.renderer.set_document(doc.id, doc.bytes.clone());
                self.view.reset_for_document();
                self.editor.reset();
                self.page_input = "1".to_string();
                self.doc = Some(doc);
                self.status = None;
            }
            Err(err) => {
                self.status = Some(err);
            }
        }
    }

    fn open_dialog(&mut self) {
        #[cfg(not(target_os = "android"))]
        {
            if let Some(path) = rfd::FileDialog::new()
                .add_filter("PDF documents", &["pdf"])
                .pick_file()
            {
                self.request_open(path);
            }
        }
        #[cfg(target_os = "android")]
        {
            let start = ANDROID_START_DIR
                .get()
                .cloned()
                .filter(|p| p.is_dir())
                .or_else(|| {
                    let downloads = PathBuf::from("/storage/emulated/0/Download");
                    downloads.is_dir().then_some(downloads)
                })
                .or_else(|| {
                    let documents = PathBuf::from("/storage/emulated/0/Documents");
                    documents.is_dir().then_some(documents)
                })
                .or_else(|| std::env::current_dir().ok())
                .unwrap_or_else(|| PathBuf::from("/"));
            self.file_browser = Some(FileBrowser::new(start));
        }
    }

    fn request_open(&mut self, path: PathBuf) {
        if self.editor.dirty {
            self.pending_confirm = Some(PendingAction::Open(path));
        } else {
            self.open(&path);
        }
    }

    fn save_to(&mut self, ctx: &egui::Context, path: &Path) -> bool {
        let Some(doc) = self.doc.as_ref() else {
            return false;
        };
        match pdf_save::save_document_atomic(&doc.bytes, &self.editor, path) {
            Ok(()) => {
                if let Some(doc) = self.doc.as_mut() {
                    doc.path = path.to_path_buf();
                }
                self.editor.dirty = false;
                self.status = None;
                self.save_error = None;
                if let Some(doc) = self.doc.as_ref() {
                    let title = doc.title();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
                    self.last_title = title;
                }
                ctx.request_repaint();
                true
            }
            Err(err) => {
                self.save_error = Some(err.clone());
                self.status = Some(err);
                false
            }
        }
    }

    fn save_current(&mut self, ctx: &egui::Context) -> bool {
        let Some(doc) = self.doc.as_ref() else {
            return false;
        };
        let path = doc.path.clone();
        self.save_to(ctx, &path)
    }

    fn open_save_as_dialog(&mut self) {
        let Some(doc) = self.doc.as_ref() else {
            return;
        };
        let directory = doc
            .path
            .parent()
            .map(|p| p.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let file_name = doc
            .path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "annotated.pdf".to_string());
        self.save_as_dialog = Some(SaveAsState {
            directory,
            file_name,
            focus_requested: false,
        });
    }

    fn go_to_page(&mut self, page: usize) {
        if let Some(doc) = self.doc.as_mut() {
            let page = page.min(doc.page_count().saturating_sub(1));
            doc.page_index = page;
            self.page_input = (page + 1).to_string();
        }
        self.view.go_to_page(self.doc.as_ref().map(|d| d.page_index).unwrap_or(0));
    }

    fn apply_zoom_action(&mut self, action: ZoomAction) {
        let Some(doc) = self.doc.as_ref() else {
            return;
        };
        let anchor = if self.view.last_viewport_rect.width() > 0.0 {
            Some(self.view.last_viewport_rect.center())
        } else {
            None
        };

        match action {
            ZoomAction::In => {
                let next = (self.view.zoom * 1.1).clamp(MIN_ZOOM, MAX_ZOOM);
                self.view.set_zoom_at(doc, next, anchor);
            }
            ZoomAction::Out => {
                let next = (self.view.zoom / 1.1).clamp(MIN_ZOOM, MAX_ZOOM);
                self.view.set_zoom_at(doc, next, anchor);
            }
            ZoomAction::Set(value) => self.view.set_zoom_at(doc, value, anchor),
            ZoomAction::Reset => self.view.set_zoom_at(doc, 1.0, anchor),
            ZoomAction::FitWidth => self.view.set_fit_mode(ZoomMode::FitWidth, doc.page_index),
            ZoomAction::FitPage => self.view.set_fit_mode(ZoomMode::FitPage, doc.page_index),
        }
    }

    fn rotate_clockwise(&mut self) {
        self.view.rotation = (self.view.rotation + 1) % 4;
        if let Some(doc) = self.doc.as_ref() {
            self.view.go_to_page(doc.page_index);
        }
    }

    fn toggle_spread(&mut self) {
        self.view.spread = !self.view.spread;
        if let Some(doc) = self.doc.as_ref() {
            self.view.go_to_page(doc.page_index);
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        let ctrl_o = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::O,
            ))
        });
        if ctrl_o {
            self.open_dialog();
        }

        let ctrl_plus = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Plus,
            )) || i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Equals,
            ))
        });
        if ctrl_plus {
            self.apply_zoom_action(ZoomAction::In);
        }

        let ctrl_minus = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Minus,
            ))
        });
        if ctrl_minus {
            self.apply_zoom_action(ZoomAction::Out);
        }

        let ctrl_zero = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers::COMMAND,
                egui::Key::Num0,
            ))
        });
        if ctrl_zero {
            self.apply_zoom_action(ZoomAction::Reset);
        }

        let ctrl_shift_s = ctx.input_mut(|i| {
            i.consume_shortcut(&egui::KeyboardShortcut::new(
                egui::Modifiers {
                    command: true,
                    shift: true,
                    ..Default::default()
                },
                egui::Key::S,
            ))
        });
        if ctrl_shift_s {
            if self.editor.editing_text.is_some() {
                self.editor.finish_text_edit();
            }
            self.open_save_as_dialog();
        } else {
            let ctrl_s = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::S,
                ))
            });
            if ctrl_s {
                if self.editor.editing_text.is_some() {
                    self.editor.finish_text_edit();
                }
                self.save_current(&ctx);
            }
        }

        let typing = ctx.egui_wants_keyboard_input();
        if !typing {
            let ctrl_z = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Z,
                ))
            });
            if ctrl_z {
                self.editor.undo();
            }
            let ctrl_y = ctx.input_mut(|i| {
                i.consume_shortcut(&egui::KeyboardShortcut::new(
                    egui::Modifiers::COMMAND,
                    egui::Key::Y,
                ))
            });
            if ctrl_y {
                self.editor.redo();
            }
        }

        if self.doc.is_none() {
            return;
        }

        let (page_up, page_down, home, end, left, right, up, down, rotate, esc) =
            ctx.input(|i| {
                (
                    i.key_pressed(egui::Key::PageUp),
                    i.key_pressed(egui::Key::PageDown),
                    i.key_pressed(egui::Key::Home),
                    i.key_pressed(egui::Key::End),
                    i.key_pressed(egui::Key::ArrowLeft),
                    i.key_pressed(egui::Key::ArrowRight),
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::R),
                    i.key_pressed(egui::Key::Escape),
                )
            });

        if !typing {
            if page_up || left || up {
                let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
                if current > 0 {
                    self.go_to_page(current - 1);
                }
            }
            if page_down || right || down {
                let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
                let last = self
                    .doc
                    .as_ref()
                    .map(|d| d.page_count().saturating_sub(1))
                    .unwrap_or(0);
                if current < last {
                    self.go_to_page(current + 1);
                }
            }
            if home {
                self.go_to_page(0);
            }
            if end {
                if let Some(doc) = self.doc.as_ref() {
                    let last = doc.page_count().saturating_sub(1);
                    self.go_to_page(last);
                }
            }
            if rotate {
                self.rotate_clockwise();
            }
            if esc {
                self.tool = Tool::Select;
            }
        }
    }

    fn handle_drops(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect()
        });
        if let Some(path) = dropped.into_iter().next() {
            self.request_open(path);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let close_requested = ctx.input(|i| i.viewport().close_requested());
        if close_requested && self.editor.dirty && !self.force_close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.pending_confirm = Some(PendingAction::Close);
        }
        self.handle_drops(&ctx);
        self.handle_shortcuts(&ctx);

        let current_doc_id = self.doc.as_ref().map(|doc| doc.id);
        for rendered in self.renderer.poll() {
            self.inflight.remove(&rendered.key);
            if Some(rendered.key.doc_id) == current_doc_id && rendered.key.dark == self.dark_mode {
                if rendered.key.thumbnail {
                    self.thumb_cache.insert(&ctx, rendered);
                } else {
                    self.page_cache.insert(&ctx, rendered);
                }
            }
        }

        if !self.inflight.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }

        let toolbar = egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(3.0);
            let response = ui::toolbar::show(
                ui,
                ToolbarState {
                    doc: self.doc.as_ref(),
                    page_input: &mut self.page_input,
                    zoom: self.view.zoom,
                    zoom_mode: self.view.zoom_mode,
                    sidebar_open: self.sidebar_open,
                    spread: self.view.spread,
                    tool: self.tool,
                    can_undo: self.editor.can_undo(),
                    can_redo: self.editor.can_redo(),
                    dark_mode: self.dark_mode,
                    logo: self.logo.as_ref(),
                },
            );
            ui.add_space(3.0);
            response
        });

        let toolbar = toolbar.inner;
        if toolbar.open_clicked {
            self.open_dialog();
        }
        if toolbar.toggle_sidebar {
            self.sidebar_open = !self.sidebar_open;
        }
        if toolbar.prev_page {
            let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
            if current > 0 {
                self.go_to_page(current - 1);
            }
        }
        if toolbar.next_page {
            let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
            self.go_to_page(current + 1);
        }
        if let Some(page) = toolbar.page_commit {
            self.go_to_page(page.saturating_sub(1));
        }
        if let Some(action) = toolbar.zoom_action {
            self.apply_zoom_action(action);
        }
        if toolbar.rotate_clicked {
            self.rotate_clockwise();
        }
        if toolbar.toggle_spread {
            self.toggle_spread();
        }
        if let Some(tool) = toolbar.tool_changed {
            if self.editor.draft.is_some() && !matches!(tool, Tool::Draw | Tool::Highlight) {
                self.editor.finish_ink();
            }
            self.tool = tool;
        }
        if toolbar.undo_clicked {
            self.editor.undo();
        }
        if toolbar.redo_clicked {
            self.editor.redo();
        }
        if toolbar.save_clicked {
            if self.editor.editing_text.is_some() {
                self.editor.finish_text_edit();
            }
            self.save_current(&ctx);
        }
        if toolbar.save_as_clicked {
            if self.editor.editing_text.is_some() {
                self.editor.finish_text_edit();
            }
            self.open_save_as_dialog();
        }
        if toolbar.toggle_dark {
            self.dark_mode = !self.dark_mode;
            ctx.set_visuals(if self.dark_mode {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(if self.dark_mode {
                egui::SystemTheme::Dark
            } else {
                egui::SystemTheme::Light
            }));
            self.page_cache.clear();
            self.thumb_cache.clear();
            self.inflight.clear();
            ctx.request_repaint();
        }

        ui::toolbar::show_tool_popover(
            &ctx,
            self.tool,
            &mut self.pen_style,
            &mut self.highlight_style,
            &mut self.text_style,
        );

        if self.sidebar_open {
            if let Some(doc) = self.doc.as_ref() {
                let sidebar_resp = egui::Panel::left("sidebar")
                    .default_size(220.0)
                    .resizable(false)
                    .show(ui, |ui| {
                        ui::sidebar::show(
                            ui,
                            doc,
                            &mut self.sidebar_tab,
                            &mut self.thumb_cache,
                            &mut self.inflight,
                            &self.renderer,
                            doc.page_index,
                            self.dark_mode,
                        )
                    })
                    .inner;
                if let Some(page) = sidebar_resp.page_clicked {
                    self.go_to_page(page);
                }
            }
        }

        let mut current_page_update = None;
        let canvas_fill = if self.dark_mode {
            egui::Color32::from_rgb(18, 18, 20)
        } else {
            egui::Color32::from_rgb(242, 243, 245)
        };
        let central =
            egui::CentralPanel::default().frame(egui::Frame::new().fill(canvas_fill));
        central.show(ui, |ui| {
            if let Some(doc) = self.doc.as_ref() {
                let output = ui::viewport::show(
                    ui,
                    doc,
                    &mut self.view,
                    &self.renderer,
                    &mut self.page_cache,
                    &mut self.inflight,
                    &mut self.editor,
                    self.tool,
                    &self.pen_style,
                    &self.highlight_style,
                    &self.text_style,
                    self.dark_mode,
                );
                current_page_update = Some(output.current_page);
            } else {
                ui.centered_and_justified(|ui| {
                    ui.label(
                        "Open a PDF with Ctrl+O, drag one here, or pass a path on the command line.",
                    );
                });
            }
        });

        if let Some(page) = current_page_update {
            if let Some(doc) = self.doc.as_mut() {
                if doc.page_index != page {
                    doc.page_index = page;
                    self.page_input = (page + 1).to_string();
                }
            }
        }

        let title = match self.doc.as_ref() {
            Some(doc) => {
                if self.editor.dirty {
                    format!("* {}", doc.title())
                } else {
                    doc.title()
                }
            }
            None => "AxnPDF".to_string(),
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }

        if let Some(action) = self.pending_confirm.clone() {
            let mut choice: Option<ConfirmChoice> = None;
            egui::Window::new("Unsaved changes")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.add_space(4.0);
                    ui.label("This document has unsaved annotations.");
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        if ui.button("Save").clicked() {
                            choice = Some(ConfirmChoice::Save);
                        }
                        if ui.button("Discard").clicked() {
                            choice = Some(ConfirmChoice::Discard);
                        }
                        if ui.button("Cancel").clicked() {
                            choice = Some(ConfirmChoice::Cancel);
                        }
                    });
                });

            match choice {
                Some(ConfirmChoice::Cancel) => {
                    self.pending_confirm = None;
                }
                Some(ConfirmChoice::Discard) => {
                    self.pending_confirm = None;
                    match action {
                        PendingAction::Close => {
                            self.force_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                        PendingAction::Open(path) => self.open(&path),
                    }
                }
                Some(ConfirmChoice::Save) => {
                    let saved = self.save_current(&ctx);
                    self.pending_confirm = None;
                    if saved {
                        match action {
                            PendingAction::Close => {
                                self.force_close = true;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                            PendingAction::Open(path) => self.open(&path),
                        }
                    }
                }
                None => {}
            }
        }

        #[cfg(target_os = "android")]
        if let Some(mut browser) = self.file_browser.clone() {
            let mut open_dir: Option<PathBuf> = None;
            let mut open_file: Option<PathBuf> = None;
            let mut cancelled = false;
            egui::Window::new("Open PDF")
                .collapsible(false)
                .resizable(true)
                .default_size([460.0, 520.0])
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Up").clicked() {
                            if let Some(parent) = browser.dir.parent() {
                                open_dir = Some(parent.to_path_buf());
                            }
                        }
                        if ui.button("Downloads").clicked() {
                            open_dir = Some(PathBuf::from("/storage/emulated/0/Download"));
                        }
                        if ui.button("Documents").clicked() {
                            open_dir = Some(PathBuf::from("/storage/emulated/0/Documents"));
                        }
                        if let Some(app_dir) = ANDROID_START_DIR.get() {
                            if ui.button("App files").clicked() {
                                open_dir = Some(app_dir.clone());
                            }
                        }
                    });
                    ui.label(
                        egui::RichText::new(browser.dir.display().to_string()).weak(),
                    );
                    ui.separator();
                    egui::ScrollArea::vertical()
                        .max_height(380.0)
                        .show(ui, |ui| {
                            if let Some(err) = &browser.error {
                                ui.label(err);
                            }
                            for (path, is_dir) in &browser.entries {
                                let name = path
                                    .file_name()
                                    .map(|n| n.to_string_lossy().into_owned())
                                    .unwrap_or_default();
                                let label = if *is_dir {
                                    format!("📁  {name}")
                                } else {
                                    format!("📄  {name}")
                                };
                                if ui.selectable_label(false, label).clicked() {
                                    if *is_dir {
                                        open_dir = Some(path.clone());
                                    } else {
                                        open_file = Some(path.clone());
                                    }
                                }
                            }
                            if browser.entries.is_empty() && browser.error.is_none() {
                                ui.label("No PDFs or folders here.");
                            }
                        });
                    ui.separator();
                    if ui.button("Cancel").clicked() {
                        cancelled = true;
                    }
                });

            if cancelled {
                self.file_browser = None;
            } else if let Some(file) = open_file {
                self.file_browser = None;
                self.request_open(file);
            } else if let Some(dir) = open_dir {
                if dir.is_dir() {
                    self.file_browser = Some(FileBrowser::new(dir));
                } else {
                    browser.error = Some(format!("{} is not accessible.", dir.display()));
                    self.file_browser = Some(browser);
                }
            } else {
                self.file_browser = Some(browser);
            }
        }

        if let Some(mut state) = self.save_as_dialog.clone() {
            let mut do_save = false;
            let mut cancel = false;
            egui::Window::new("Save As")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.add_space(4.0);
                    #[cfg(not(target_os = "android"))]
                    ui.horizontal(|ui| {
                        ui.label("Folder:");
                        ui.label(
                            egui::RichText::new(state.directory.display().to_string())
                                .weak(),
                        );
                        if ui.button("Choose Folder…").clicked() {
                            if let Some(dir) = rfd::FileDialog::new()
                                .set_directory(&state.directory)
                                .pick_folder()
                            {
                                state.directory = dir;
                            }
                        }
                    });
                    #[cfg(target_os = "android")]
                    {
                        ui.label("Folder:");
                        let mut dir_text = state.directory.display().to_string();
                        if ui
                            .add(
                                egui::TextEdit::singleline(&mut dir_text)
                                    .desired_width(420.0),
                            )
                            .changed()
                        {
                            state.directory = PathBuf::from(dir_text);
                        }
                    }
                    ui.add_space(4.0);
                    let mut enter_pressed = false;
                    ui.horizontal(|ui| {
                        ui.label("File name:");
                        let response = ui.add(
                            egui::TextEdit::singleline(&mut state.file_name)
                                .desired_width(340.0),
                        );
                        if !state.focus_requested {
                            response.request_focus();
                            state.focus_requested = true;
                        }
                        if response.lost_focus()
                            && ui.input(|i| i.key_pressed(egui::Key::Enter))
                        {
                            enter_pressed = true;
                        }
                    });
                    ui.add_space(8.0);
                    ui.horizontal(|ui| {
                        let can_save = !state.file_name.trim().is_empty();
                        if ui
                            .add_enabled(can_save, egui::Button::new("Save"))
                            .clicked()
                            || (enter_pressed && can_save)
                        {
                            do_save = true;
                        }
                        if ui.button("Cancel").clicked() {
                            cancel = true;
                        }
                    });
                });

            if do_save {
                let raw = state.file_name.trim().to_string();
                let mut path = PathBuf::from(&raw);
                if !path.is_absolute() {
                    path = state.directory.join(path);
                }
                if path.extension().is_none() {
                    path.set_extension("pdf");
                }
                self.save_as_dialog = None;
                self.save_to(&ctx, &path);
            } else if cancel {
                self.save_as_dialog = None;
            } else {
                self.save_as_dialog = Some(state);
            }
        }

        if let Some(error) = self.save_error.clone() {
            let mut dismiss = false;
            egui::Window::new("Save failed")
                .collapsible(false)
                .resizable(false)
                .anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0])
                .show(&ctx, |ui| {
                    ui.label(&error);
                    ui.add_space(8.0);
                    if ui.button("OK").clicked() {
                        dismiss = true;
                    }
                });
            if dismiss {
                self.save_error = None;
            }
        }
    }
}

const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

fn load_icon_data() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(ICON_PNG).ok()
}

fn load_logo_texture(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let icon = load_icon_data()?;
    let image = egui::ColorImage::from_rgba_unmultiplied(
        [icon.width as usize, icon.height as usize],
        &icon.rgba,
    );
    Some(ctx.load_texture("axnpdf-logo", image, egui::TextureOptions::LINEAR))
}

fn configure_fonts(ctx: &egui::Context) {
    let mut definitions = egui::FontDefinitions::default();

    let candidates = [
        ("segoe-ui", "C:\\Windows\\Fonts\\segoeui.ttf"),
        ("segoe-ui-semibold", "C:\\Windows\\Fonts\\seguisb.ttf"),
        ("segoe-ui-symbol", "C:\\Windows\\Fonts\\seguisym.ttf"),
    ];

    let mut loaded = Vec::new();
    for (name, path) in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            definitions.font_data.insert(
                name.to_string(),
                std::sync::Arc::new(egui::FontData::from_owned(bytes)),
            );
            loaded.push(name.to_string());
        }
    }

    if !loaded.is_empty() {
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            definitions.families.insert(family, loaded.clone());
        }
        ctx.set_fonts(definitions);
    }
}

#[cfg(not(target_os = "android"))]
pub fn run_desktop() -> eframe::Result<()> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([1200.0, 900.0])
        .with_min_inner_size([640.0, 480.0]);
    if let Some(icon) = load_icon_data() {
        viewport = viewport.with_icon(icon);
    }
    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "AxnPDF",
        native_options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
#[allow(improper_ctypes_definitions)]
pub extern "C" fn android_main(app: winit::platform::android::activity::AndroidApp) {
    if let Some(dir) = app.external_data_path() {
        let _ = ANDROID_START_DIR.set(dir);
    }
    let options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    let _ = eframe::run_native(
        "AxnPDF",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    );
}
