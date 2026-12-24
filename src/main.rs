mod document;
mod renderer;
mod ui;

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use eframe::egui;

use document::Document;
use renderer::{PageCache, PageKey, Renderer};

const MIN_SCALE: f32 = 0.1;
const MAX_SCALE: f32 = 4.0;

struct App {
    renderer: Renderer,
    doc: Option<Document>,
    cache: PageCache,
    inflight: HashSet<PageKey>,
    next_doc_id: u64,
    status: Option<String>,
    last_title: String,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        configure_fonts(&cc.egui_ctx);

        let mut app = Self {
            renderer: Renderer::new(),
            doc: None,
            cache: PageCache::new(),
            inflight: HashSet::new(),
            next_doc_id: 1,
            status: None,
            last_title: String::new(),
        };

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
                self.cache.clear();
                self.inflight.clear();
                self.renderer.set_document(doc.id, doc.bytes.clone());
                self.doc = Some(doc);
                self.status = None;
            }
            Err(err) => {
                self.status = Some(err);
            }
        }
    }

    fn open_dialog(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("PDF documents", &["pdf"])
            .pick_file()
        {
            self.open(&path);
        }
    }

    fn go_to_page(&mut self, page: usize) {
        if let Some(doc) = self.doc.as_mut() {
            let page = page.min(doc.page_count().saturating_sub(1));
            doc.page_index = page;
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

        let (page_up, page_down, home, end) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
            )
        });

        if let Some(doc) = &self.doc {
            let current = doc.page_index;
            let last = doc.page_count().saturating_sub(1);
            if page_up && current > 0 {
                self.go_to_page(current - 1);
            } else if page_down && current < last {
                self.go_to_page(current + 1);
            } else if home {
                self.go_to_page(0);
            } else if end {
                self.go_to_page(last);
            }
        }
    }

    fn fit_width_key(&self, ctx: &egui::Context) -> Option<PageKey> {
        let doc = self.doc.as_ref()?;
        let available_points = (ctx.content_rect().width() - 24.0).max(64.0);
        let pixels_per_point = ctx.pixels_per_point();
        let target_scale = (available_points * pixels_per_point) / doc.current_page().width;
        let quantized = ((target_scale.clamp(MIN_SCALE, MAX_SCALE) * 20.0).round()) / 20.0;
        Some(PageKey::new(doc.id, doc.page_index, quantized))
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
            self.open(&path);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.handle_drops(&ctx);
        self.handle_shortcuts(&ctx);

        let current_doc_id = self.doc.as_ref().map(|doc| doc.id);
        for rendered in self.renderer.poll() {
            self.inflight.remove(&rendered.key);
            if Some(rendered.key.doc_id) == current_doc_id {
                self.cache.insert(&ctx, rendered);
            }
        }

        let desired_key = self.fit_width_key(&ctx);
        if let Some(key) = desired_key {
            if !self.cache.contains(&key) && !self.inflight.contains(&key) {
                self.inflight.insert(key);
                self.renderer.request(key);
            }
        }

        let mut open_clicked = false;
        egui::Panel::top("toolbar").show(ui, |ui| {
            ui.add_space(2.0);
            let response = ui::toolbar::show(ui, self.doc.as_ref(), self.status.as_deref());
            open_clicked = response.open_clicked;
            if response.prev_page {
                let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
                if current > 0 {
                    self.go_to_page(current - 1);
                }
            }
            if response.next_page {
                let current = self.doc.as_ref().map(|d| d.page_index).unwrap_or(0);
                self.go_to_page(current + 1);
            }
            ui.add_space(2.0);
        });

        if open_clicked {
            self.open_dialog();
        }

        let texture = desired_key.and_then(|key| self.cache.get(&key));
        egui::CentralPanel::default().show(ui, |ui| {
            ui::viewport::show(ui, self.doc.as_ref(), texture);
        });

        let title = self
            .doc
            .as_ref()
            .map(Document::title)
            .unwrap_or_else(|| "AxnSuite".to_string());
        if title != self.last_title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }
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
            definitions
                .font_data
                .insert(name.to_string(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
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

fn main() -> eframe::Result<()> {
    let native_options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 900.0])
            .with_min_inner_size([640.0, 480.0]),
        ..Default::default()
    };

    eframe::run_native(
        "AxnSuite",
        native_options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}
