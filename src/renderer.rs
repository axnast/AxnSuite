use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

use eframe::egui::{self, TextureHandle, TextureOptions};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::vello_cpu::peniko::ImageAlphaType;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

const TEXTURE_BUDGET_BYTES: usize = 64 * 1024 * 1024;
const MAX_RENDER_SCALE: f32 = 4.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageKey {
    pub doc_id: u64,
    pub page: usize,
    pub scale_centi: u32,
    pub thumbnail: bool,
    pub dark: bool,
}

impl PageKey {
    pub fn new(doc_id: u64, page: usize, scale: f32, dark: bool) -> Self {
        Self {
            doc_id,
            page,
            scale_centi: (scale * 100.0).round().max(1.0) as u32,
            thumbnail: false,
            dark,
        }
    }

    pub fn thumbnail(doc_id: u64, page: usize, scale: f32, dark: bool) -> Self {
        Self {
            doc_id,
            page,
            scale_centi: (scale * 100.0).round().max(1.0) as u32,
            thumbnail: true,
            dark,
        }
    }

    pub fn scale(&self) -> f32 {
        self.scale_centi as f32 / 100.0
    }
}

pub struct RenderedPage {
    pub key: PageKey,
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

enum RenderJob {
    Render(PageKey),
    Shutdown,
}

struct DocWorker {
    doc_id: u64,
    tx: Sender<RenderJob>,
    handle: Option<JoinHandle<()>>,
}

pub struct Renderer {
    result_rx: Receiver<RenderedPage>,
    result_tx: Sender<RenderedPage>,
    worker: Option<DocWorker>,
}

impl Renderer {
    pub fn new() -> Self {
        let (result_tx, result_rx) = mpsc::channel();
        Self {
            result_rx,
            result_tx,
            worker: None,
        }
    }

    pub fn set_document(&mut self, doc_id: u64, bytes: Arc<Vec<u8>>) {
        self.stop_worker();
        let (job_tx, job_rx) = mpsc::channel();

        let result_tx = self.result_tx.clone();
        let handle = thread::Builder::new()
            .name(format!("pdf-renderer-{doc_id}"))
            .spawn(move || document_worker_loop(doc_id, bytes, job_rx, result_tx))
            .expect("failed to spawn render worker");

        self.worker = Some(DocWorker {
            doc_id,
            tx: job_tx,
            handle: Some(handle),
        });
    }

    pub fn request(&self, key: PageKey) {
        if let Some(worker) = &self.worker {
            if worker.doc_id == key.doc_id {
                let _ = worker.tx.send(RenderJob::Render(key));
            }
        }
    }

    pub fn poll(&self) -> Vec<RenderedPage> {
        let mut out = Vec::new();
        while let Ok(page) = self.result_rx.try_recv() {
            out.push(page);
        }
        out
    }

    fn stop_worker(&mut self) {
        if let Some(mut worker) = self.worker.take() {
            let _ = worker.tx.send(RenderJob::Shutdown);
            if let Some(handle) = worker.handle.take() {
                let _ = handle.join();
            }
        }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        self.stop_worker();
    }
}

fn document_worker_loop(
    doc_id: u64,
    bytes: Arc<Vec<u8>>,
    job_rx: Receiver<RenderJob>,
    result_tx: Sender<RenderedPage>,
) {
    let Ok(pdf) = Pdf::new(bytes) else {
        return;
    };
    let cache = RenderCache::new();
    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();

    while let Ok(job) = job_rx.recv() {
        match job {
            RenderJob::Shutdown => break,
            RenderJob::Render(key) => {
                if key.doc_id != doc_id {
                    continue;
                }
                let Some(page) = pdf.pages().get(key.page) else {
                    continue;
                };

                let scale = key.scale().clamp(0.05, MAX_RENDER_SCALE);
                let pixmap_settings = PixmapSettings {
                    x_scale: scale,
                    y_scale: scale,
                    bg_color: WHITE,
                };
                let pixmap = render(
                    page,
                    &cache,
                    &interpreter_settings,
                    &render_settings,
                    &pixmap_settings,
                );
                let width = pixmap.width() as u32;
                let height = pixmap.height() as u32;
                let mut pixels = pixmap.take_rgba8(ImageAlphaType::AlphaPremultiplied);
                if key.dark {
                    apply_dark_transform(&mut pixels);
                }

                if result_tx
                    .send(RenderedPage {
                        key,
                        width,
                        height,
                        pixels,
                    })
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

fn apply_dark_transform(pixels: &mut [u8]) {
    for pixel in pixels.chunks_exact_mut(4) {
        for channel in &mut pixel[..3] {
            let inverted = 255 - *channel;
            *channel = ((inverted as f32) * 0.92 + 8.0).round().clamp(0.0, 255.0) as u8;
        }
    }
}

struct CacheEntry {
    texture: TextureHandle,
    bytes: usize,
    last_used: u64,
}

pub struct PageCache {
    entries: HashMap<PageKey, CacheEntry>,
    total_bytes: usize,
    budget_bytes: usize,
    tick: u64,
}

impl PageCache {
    pub fn new() -> Self {
        Self::with_budget(TEXTURE_BUDGET_BYTES)
    }

    pub fn with_budget(budget_bytes: usize) -> Self {
        Self {
            entries: HashMap::new(),
            total_bytes: 0,
            budget_bytes,
            tick: 0,
        }
    }

    pub fn get(&mut self, key: &PageKey) -> Option<&TextureHandle> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(key)?;
        entry.last_used = tick;
        Some(&entry.texture)
    }

    pub fn get_any_page(&mut self, doc_id: u64, page: usize) -> Option<&TextureHandle> {
        self.tick += 1;
        let cutoff = self.tick;
        let found = self
            .entries
            .iter()
            .filter(|(key, _)| key.doc_id == doc_id && key.page == page && !key.thumbnail)
            .max_by_key(|(_, entry)| entry.last_used)
            .map(|(key, _)| *key)?;
        let entry = self.entries.get_mut(&found)?;
        entry.last_used = cutoff;
        Some(&entry.texture)
    }

    pub fn contains(&self, key: &PageKey) -> bool {
        self.entries.contains_key(key)
    }

    pub fn insert(&mut self, ctx: &egui::Context, rendered: RenderedPage) {
        let rgba = egui::ColorImage::from_rgba_premultiplied(
            [rendered.width as usize, rendered.height as usize],
            &rendered.pixels,
        );
        let texture = ctx.load_texture(
            format!(
                "page-{}-{}-{}",
                rendered.key.doc_id, rendered.key.page, rendered.key.scale_centi
            ),
            rgba,
            TextureOptions::LINEAR,
        );
        let bytes = rendered.pixels.len();
        self.tick += 1;
        let tick = self.tick;

        if let Some(old) = self.entries.insert(
            rendered.key,
            CacheEntry {
                texture,
                bytes,
                last_used: tick,
            },
        ) {
            self.total_bytes = self.total_bytes.saturating_sub(old.bytes);
        }
        self.total_bytes += bytes;
        self.evict_to_budget();
    }

    fn evict_to_budget(&mut self) {
        while self.total_bytes > self.budget_bytes && self.entries.len() > 1 {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.last_used)
                .map(|(key, _)| *key)
            else {
                break;
            };
            if let Some(evicted) = self.entries.remove(&oldest) {
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            }
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.total_bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use lopdf::{Document as PdfDocument, Object, Stream, dictionary};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    fn fixture_pdf(path: &PathBuf) {
        let mut doc = PdfDocument::with_version("1.5");
        let pages_id = doc.new_object_id();
        let content = b"1 0 0 RG 8 w 100 100 300 200 re S 0 0 1 rg 150 150 100 100 re f";
        let content_id = doc.add_object(Stream::new(dictionary! {}, content.to_vec()));
        let resources = dictionary! {
            "ProcSet" => vec![Object::Name(b"PDF".to_vec())],
        };

        let mut page_ids = Vec::new();
        for _ in 0..2 {
            let page_id = doc.add_object(dictionary! {
                "Type" => "Page",
                "Parent" => pages_id,
                "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
                "Contents" => content_id,
                "Resources" => resources.clone(),
            });
            page_ids.push(page_id);
        }

        doc.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => page_ids.into_iter().map(Object::Reference).collect::<Vec<_>>(),
                "Count" => 2,
            }),
        );
        let catalog_id = doc.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        doc.trailer.set("Root", catalog_id);
        doc.save(path).expect("save fixture pdf");
    }

    fn temp_pdf(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "axnsuite-{name}-{}.pdf",
            std::process::id()
        ));
        fixture_pdf(&path);
        path
    }

    #[test]
    fn opens_document_metadata() {
        let path = temp_pdf("metadata");
        let doc = Document::open(&path, 1).expect("open document");
        assert_eq!(doc.page_count(), 2);
        assert!((doc.pages[0].width - 612.0).abs() < 0.01);
        assert!((doc.pages[0].height - 792.0).abs() < 0.01);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn worker_renders_page() {
        let path = temp_pdf("render");
        let doc = Document::open(&path, 7).expect("open document");
        let mut renderer = Renderer::new();
        renderer.set_document(doc.id, doc.bytes.clone());

        let key = PageKey::new(doc.id, 1, 0.5, false);
        renderer.request(key);

        let deadline = Instant::now() + Duration::from_secs(30);
        let mut rendered = None;
        while Instant::now() < deadline {
            if let Some(page) = renderer.poll().into_iter().next() {
                rendered = Some(page);
                break;
            }
            thread::sleep(Duration::from_millis(25));
        }

        let rendered = rendered.expect("page rendered before timeout");
        assert_eq!(rendered.key, key);
        assert!(rendered.width > 0 && rendered.height > 0);
        assert_eq!(
            rendered.pixels.len(),
            rendered.width as usize * rendered.height as usize * 4
        );
        let has_ink = rendered
            .pixels
            .chunks_exact(4)
            .any(|px| px[0] < 250 || px[1] < 250 || px[2] < 250);
        assert!(has_ink, "rendered page should contain drawn shapes");
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn dark_transform_inverts_rgb_and_preserves_alpha() {
        let mut pixels = vec![255, 255, 255, 255, 0, 0, 0, 200];
        apply_dark_transform(&mut pixels);
        assert_eq!(pixels[0], 8);
        assert_eq!(pixels[1], 8);
        assert_eq!(pixels[2], 8);
        assert_eq!(pixels[3], 255);
        assert_eq!(pixels[4], 243);
        assert_eq!(pixels[7], 200);
    }
}
