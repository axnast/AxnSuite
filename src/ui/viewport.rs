use std::collections::HashSet;
use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2, vec2};

use crate::document::Document;
use crate::renderer::{PageCache, PageKey, Renderer};

pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 4.0;

const PAGE_MARGIN: f32 = 16.0;
const PAGE_GAP: f32 = 12.0;
const SCROLLBAR_RESERVE: f32 = 16.0;
const CRISP_DEBOUNCE_SECS: f64 = 0.14;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ZoomMode {
    Custom,
    FitWidth,
    FitPage,
}

#[derive(Clone)]
pub struct PageRect {
    pub page: usize,
    pub rect: Rect,
}

pub struct Layout {
    pub pages: Vec<PageRect>,
    pub content_size: Vec2,
    pub max_page_height: f32,
}

pub struct ViewState {
    pub zoom: f32,
    pub zoom_mode: ZoomMode,
    pub rotation: u8,
    pub spread: bool,
    pub last_viewport_size: Vec2,
    pub last_viewport_rect: Rect,
    pub last_scroll_offset: Vec2,
    pub pending_scroll_offset: Option<Vec2>,
    pub pending_scroll_page: Option<usize>,
    zoom_changed_at: f64,
    zoom_mark_dirty: bool,
}

impl ViewState {
    pub fn new() -> Self {
        Self {
            zoom: 1.0,
            zoom_mode: ZoomMode::FitWidth,
            rotation: 0,
            spread: false,
            last_viewport_size: Vec2::ZERO,
            last_viewport_rect: Rect::NOTHING,
            last_scroll_offset: Vec2::ZERO,
            pending_scroll_offset: None,
            pending_scroll_page: None,
            zoom_changed_at: -1.0e9,
            zoom_mark_dirty: false,
        }
    }

    pub fn reset_for_document(&mut self) {
        *self = Self::new();
        self.pending_scroll_page = Some(0);
        self.pending_scroll_offset = Some(Vec2::ZERO);
    }

    pub fn go_to_page(&mut self, page: usize) {
        self.pending_scroll_page = Some(page);
    }

    pub fn set_fit_mode(&mut self, mode: ZoomMode, page: usize) {
        self.zoom_mode = mode;
        self.pending_scroll_page = Some(page);
        self.zoom_mark_dirty = true;
    }

    pub fn set_zoom_at(&mut self, doc: &Document, new_zoom: f32, anchor_screen: Option<Pos2>) {
        let old_layout = compute_layout(doc, self.zoom, self.rotation, self.spread);
        let anchor = anchor_screen.or_else(|| {
            (self.last_viewport_rect.width() > 0.0).then(|| self.last_viewport_rect.center())
        });
        let anchor_info = anchor.and_then(|pos| {
            if self.last_viewport_rect.width() <= 0.0 {
                return None;
            }
            let content_pt = self.last_scroll_offset + (pos - self.last_viewport_rect.min);
            let (page, fx, fy) = find_closest_anchor(&old_layout, content_pt);
            Some((pos, page, fx, fy))
        });

        self.zoom = new_zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        self.zoom_mode = ZoomMode::Custom;
        self.zoom_mark_dirty = true;

        if let Some((pos, page, fx, fy)) = anchor_info {
            let new_layout = compute_layout(doc, self.zoom, self.rotation, self.spread);
            if let Some(pr) = new_layout.pages.get(page) {
                let new_pt =
                    pr.rect.min + vec2(pr.rect.width() * fx, pr.rect.height() * fy);
                let rel = pos - self.last_viewport_rect.min;
                let offset = new_pt - rel;
                self.pending_scroll_offset =
                    Some(vec2(offset.x.max(0.0), offset.y.max(0.0)));
            }
        } else {
            self.pending_scroll_page = Some(doc.page_index);
        }
    }

    pub fn resolve_zoom(&self, doc: &Document, available: Vec2) -> f32 {
        match self.zoom_mode {
            ZoomMode::Custom => self.zoom.clamp(MIN_ZOOM, MAX_ZOOM),
            ZoomMode::FitWidth => fit_zoom(doc, self.rotation, self.spread, available, false),
            ZoomMode::FitPage => fit_zoom(doc, self.rotation, self.spread, available, true),
        }
    }
}

fn rotated_dims(doc: &Document, page: usize, rotation: u8) -> Vec2 {
    let info = doc.pages[page];
    let (w, h) = (info.width, info.height);
    if rotation % 2 == 1 {
        vec2(h, w)
    } else {
        vec2(w, h)
    }
}

fn current_row_extent(doc: &Document, rotation: u8, spread: bool, page: usize) -> (Vec2, Vec2) {
    let pages: Vec<usize> = if spread {
        let start = (page / 2) * 2;
        (start..(start + 2).min(doc.page_count())).collect()
    } else {
        vec![page.min(doc.page_count() - 1)]
    };

    let mut width = 0.0f32;
    let mut height = 0.0f32;
    let mut count = 0usize;
    for p in pages {
        let d = rotated_dims(doc, p, rotation);
        width += d.x;
        height = height.max(d.y);
        count += 1;
    }
    if count > 1 {
        width += PAGE_GAP * (count - 1) as f32;
    }
    (vec2(width, height), Vec2::ZERO)
}

fn fit_zoom(
    doc: &Document,
    rotation: u8,
    spread: bool,
    available: Vec2,
    fit_page: bool,
) -> f32 {
    let (row_size, _) = current_row_extent(doc, rotation, spread, doc.page_index);
    let usable = vec2(
        (available.x - PAGE_MARGIN * 2.0 - SCROLLBAR_RESERVE).max(64.0),
        (available.y - PAGE_MARGIN * 2.0 - SCROLLBAR_RESERVE).max(64.0),
    );
    let z_width = usable.x / row_size.x.max(1.0);
    let z = if fit_page {
        z_width.min(usable.y / row_size.y.max(1.0))
    } else {
        z_width
    };
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

pub fn compute_layout(doc: &Document, zoom: f32, rotation: u8, spread: bool) -> Layout {
    let per_row = if spread { 2 } else { 1 };
    let mut rows: Vec<(Vec<(usize, Vec2)>, f32, f32)> = Vec::new();

    for chunk in (0..doc.page_count()).collect::<Vec<_>>().chunks(per_row) {
        let mut row_pages = Vec::new();
        let mut row_width = 0.0f32;
        let mut row_height = 0.0f32;
        for (i, &page) in chunk.iter().enumerate() {
            let d = rotated_dims(doc, page, rotation) * zoom;
            if i > 0 {
                row_width += PAGE_GAP;
            }
            row_width += d.x;
            row_height = row_height.max(d.y);
            row_pages.push((page, d));
        }
        rows.push((row_pages, row_width, row_height));
    }

    let max_row_width = rows
        .iter()
        .map(|(_, width, _)| *width)
        .fold(0.0f32, f32::max);
    let content_width = max_row_width + PAGE_MARGIN * 2.0;

    let mut pages = Vec::with_capacity(doc.page_count());
    let mut y = PAGE_MARGIN;
    let mut max_page_height = 0.0f32;

    for (row_pages, row_width, row_height) in rows {
        let mut x = (content_width - row_width) * 0.5;
        for (page, size) in row_pages {
            pages.push(PageRect {
                page,
                rect: Rect::from_min_size(Pos2::new(x, y), size),
            });
            x += size.x + PAGE_GAP;
            max_page_height = max_page_height.max(size.y);
        }
        y += row_height + PAGE_GAP;
    }

    let content_height = if pages.is_empty() {
        PAGE_MARGIN * 2.0
    } else {
        y - PAGE_GAP + PAGE_MARGIN
    };

    Layout {
        pages,
        content_size: vec2(content_width, content_height),
        max_page_height,
    }
}

fn find_closest_anchor(layout: &Layout, point: Vec2) -> (usize, f32, f32) {
    let mut best: Option<(usize, f32, f32, f32)> = None;
    for pr in &layout.pages {
        let clamped = vec2(
            point.x.clamp(pr.rect.min.x, pr.rect.max.x),
            point.y.clamp(pr.rect.min.y, pr.rect.max.y),
        );
        let dist = (point - clamped).length_sq();
        let fx = if pr.rect.width() > 0.0 {
            ((clamped.x - pr.rect.min.x) / pr.rect.width()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fy = if pr.rect.height() > 0.0 {
            ((clamped.y - pr.rect.min.y) / pr.rect.height()).clamp(0.0, 1.0)
        } else {
            0.0
        };
        if best.is_none_or(|(_, _, _, d)| dist < d) {
            best = Some((pr.page, fx, fy, dist));
        }
    }
    best.map(|(p, fx, fy, _)| (p, fx, fy)).unwrap_or((0, 0.0, 0.0))
}

pub struct ViewOutput {
    pub current_page: usize,
}

pub fn show(
    ui: &mut egui::Ui,
    doc: &Document,
    view: &mut ViewState,
    renderer: &Renderer,
    cache: &mut PageCache,
    inflight: &mut HashSet<PageKey>,
) -> ViewOutput {
    let ctx = ui.ctx().clone();
    let now = ctx.input(|i| i.time);
    let available = ui.available_size();

    let resolved = view.resolve_zoom(doc, available);
    if view.zoom_mark_dirty || (resolved - view.zoom).abs() > 0.0005 {
        view.zoom = resolved;
        view.zoom_changed_at = now;
        view.zoom_mark_dirty = false;
    }

    let zoom_delta = ctx.input(|i| i.zoom_delta());
    let pointer = ctx.input(|i| i.pointer.hover_pos());
    if (zoom_delta - 1.0).abs() > 0.0001 {
        if let Some(pos) = pointer {
            if ui.max_rect().contains(pos) {
                let target = (view.zoom * zoom_delta).clamp(MIN_ZOOM, MAX_ZOOM);
                view.set_zoom_at(doc, target, Some(pos));
                view.zoom_changed_at = now;
            }
        }
    }

    let zoom = view.zoom;
    let layout = compute_layout(doc, zoom, view.rotation, view.spread);

    if let Some(page) = view.pending_scroll_page.take() {
        if let Some(pr) = layout.pages.get(page) {
            let y = (pr.rect.min.y - 10.0).max(0.0);
            view.pending_scroll_offset = Some(vec2(0.0, y));
        }
    }

    let ppi = ctx.pixels_per_point();
    let crisp_due = (now - view.zoom_changed_at) >= CRISP_DEBOUNCE_SECS;

    let mut area = egui::ScrollArea::both().auto_shrink([false, false]);
    if let Some(offset) = view.pending_scroll_offset.take() {
        area = area
            .vertical_scroll_offset(offset.y)
            .horizontal_scroll_offset(offset.x);
    }

    let output = area.show_viewport(ui, |ui, viewport| {
        let (content_rect, _) =
            ui.allocate_exact_size(layout.content_size, egui::Sense::hover());
        let origin = content_rect.min;
        let buffer = layout.max_page_height.max(200.0);
        let expanded = Rect::from_min_max(
            viewport.min - vec2(0.0, buffer),
            viewport.max + vec2(0.0, buffer),
        );
        let clip = content_rect.intersect(ui.clip_rect());
        let painter = ui.painter_at(clip);

        for pr in &layout.pages {
            if !pr.rect.intersects(expanded) {
                continue;
            }
            let screen_rect = Rect::from_min_size(
                origin + pr.rect.min.to_vec2(),
                pr.rect.size(),
            );
            let target_key = PageKey::new(doc.id, pr.page, zoom * ppi);

            if let Some(texture) = cache.get(&target_key) {
                paint_page(&painter, texture, screen_rect, view.rotation);
                continue;
            }

            let has_fallback = {
                let fallback = cache.get_any_page(doc.id, pr.page);
                if let Some(texture) = fallback {
                    paint_page(&painter, texture, screen_rect, view.rotation);
                    true
                } else {
                    false
                }
            };

            if (crisp_due || !has_fallback) && !inflight.contains(&target_key) {
                inflight.insert(target_key);
                renderer.request(target_key);
            }

            if !has_fallback {
                painter.rect_filled(screen_rect, 0.0, Color32::from_gray(246));
                painter.text(
                    screen_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Rendering…",
                    egui::FontId::proportional(14.0),
                    Color32::from_gray(120),
                );
            }
        }

        let has_missing = layout.pages.iter().any(|pr| {
            pr.rect.intersects(expanded)
                && !cache.contains(&PageKey::new(doc.id, pr.page, zoom * ppi))
        });
        if has_missing {
            ui.ctx().request_repaint_after(Duration::from_millis(40));
        }
    });

    view.last_viewport_rect = output.inner_rect;
    view.last_viewport_size = output.inner_rect.size();
    view.last_scroll_offset = output.state.clamped_offset();

    let visible_rect = Rect::from_min_size(
        Pos2::new(view.last_scroll_offset.x, view.last_scroll_offset.y),
        view.last_viewport_size,
    );
    let current_page = layout
        .pages
        .iter()
        .filter_map(|pr| {
            let overlap = pr.rect.intersect(visible_rect);
            if overlap.width() > 0.0 && overlap.height() > 0.0 {
                Some((pr.page, overlap.width() * overlap.height()))
            } else {
                None
            }
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(page, _)| page)
        .unwrap_or(doc.page_index);

    ViewOutput { current_page }
}

fn paint_page(painter: &egui::Painter, texture: &TextureHandle, rect: Rect, rotation: u8) {
    let uv = [
        Pos2::new(0.0, 0.0),
        Pos2::new(1.0, 0.0),
        Pos2::new(1.0, 1.0),
        Pos2::new(0.0, 1.0),
    ];
    let positions = match rotation % 4 {
        0 => [
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
        ],
        1 => [
            rect.right_top(),
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
        ],
        2 => [
            rect.right_bottom(),
            rect.left_bottom(),
            rect.left_top(),
            rect.right_top(),
        ],
        _ => [
            rect.left_bottom(),
            rect.left_top(),
            rect.right_top(),
            rect.right_bottom(),
        ],
    };

    let mut mesh = egui::Mesh::with_texture(texture.id());
    for i in 0..4 {
        mesh.vertices.push(egui::epaint::Vertex {
            pos: positions[i],
            uv: uv[i],
            color: Color32::WHITE,
        });
    }
    mesh.indices = vec![0, 1, 2, 0, 2, 3];
    painter.add(egui::Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::PageInfo;
    use std::path::PathBuf;
    use std::sync::Arc;

    fn doc_with_pages(pages: Vec<PageInfo>) -> Document {
        Document {
            id: 1,
            path: PathBuf::from("test.pdf"),
            bytes: Arc::new(Vec::new()),
            pages,
            page_index: 0,
        }
    }

    fn letter_pages(count: usize) -> Document {
        doc_with_pages(
            (0..count)
                .map(|_| PageInfo {
                    width: 612.0,
                    height: 792.0,
                })
                .collect(),
        )
    }

    #[test]
    fn single_page_layout_centers_page() {
        let doc = letter_pages(1);
        let layout = compute_layout(&doc, 1.0, 0, false);
        assert_eq!(layout.pages.len(), 1);
        let rect = layout.pages[0].rect;
        assert_eq!(rect.size(), vec2(612.0, 792.0));
        assert_eq!(layout.content_size, vec2(612.0 + PAGE_MARGIN * 2.0, 792.0 + PAGE_MARGIN * 2.0));
    }

    #[test]
    fn spread_layout_places_pages_side_by_side() {
        let doc = letter_pages(3);
        let layout = compute_layout(&doc, 1.0, 0, true);
        assert_eq!(layout.pages.len(), 3);
        let p0 = layout.pages[0].rect;
        let p1 = layout.pages[1].rect;
        let p2 = layout.pages[2].rect;
        assert!(p0.max.x < p1.min.x, "first page should be left of second");
        assert_eq!(p0.min.y, p1.min.y);
        assert!(p2.min.y > p0.max.y, "third page starts a new row");
        assert!(p0.width() > 0.0 && p0.height() > 0.0);
    }

    #[test]
    fn rotation_swaps_display_dimensions() {
        let doc = doc_with_pages(vec![PageInfo {
            width: 612.0,
            height: 792.0,
        }]);
        let layout = compute_layout(&doc, 1.0, 1, false);
        assert_eq!(layout.pages[0].rect.size(), vec2(792.0, 612.0));
    }

    #[test]
    fn fit_zoom_matches_available_width() {
        let doc = letter_pages(1);
        let available = vec2(
            612.0 + PAGE_MARGIN * 2.0 + SCROLLBAR_RESERVE,
            400.0,
        );
        let z = fit_zoom(&doc, 0, false, available, false);
        assert!((z - 1.0).abs() < 0.001);
        let zp = fit_zoom(&doc, 0, false, available, true);
        assert!(zp < z, "fit page should zoom out when height is limited");
    }
}
