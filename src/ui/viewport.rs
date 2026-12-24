use std::collections::HashSet;
use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Rect, TextureHandle, Vec2, vec2};

use crate::annotations::{
    Editor, EditingText, HighlightStyle, PenStyle, Point, Shape, TextStyle, Tool,
    estimated_text_height, estimated_text_width, smooth_path,
};
use crate::document::{Document, PageInfo};
use crate::renderer::{PageCache, PageKey, Renderer};

pub const MIN_ZOOM: f32 = 0.25;
pub const MAX_ZOOM: f32 = 4.0;

const PAGE_MARGIN: f32 = 16.0;
const PAGE_GAP: f32 = 12.0;
const SCROLLBAR_RESERVE: f32 = 16.0;
const CRISP_DEBOUNCE_SECS: f64 = 0.14;
const MAX_TEXTURE_SCALE: f32 = 2.0;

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
    editor: &mut Editor,
    tool: Tool,
    pen_style: &PenStyle,
    highlight_style: &HighlightStyle,
    text_style: &TextStyle,
    dark: bool,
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
    let texture_scale = (zoom * ppi).min(MAX_TEXTURE_SCALE);
    let crisp_due = (now - view.zoom_changed_at) >= CRISP_DEBOUNCE_SECS;

    let mut area = egui::ScrollArea::both().auto_shrink([false, false]);
    if let Some(offset) = view.pending_scroll_offset.take() {
        area = area
            .vertical_scroll_offset(offset.y)
            .horizontal_scroll_offset(offset.x);
    }

    let output = area.show_viewport(ui, |ui, viewport| {
        let (content_rect, _) =
            ui.allocate_exact_size(layout.content_size, egui::Sense::click_and_drag());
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
            let target_key = PageKey::new(doc.id, pr.page, texture_scale, dark);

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

        for pr in &layout.pages {
            if !pr.rect.intersects(viewport) {
                continue;
            }
            let screen_rect =
                Rect::from_min_size(origin + pr.rect.min.to_vec2(), pr.rect.size());
            paint_page_annotations(
                &painter,
                doc,
                pr.page,
                screen_rect,
                zoom,
                view.rotation,
                editor,
                dark,
            );
        }

        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
        let primary_down = ui.input(|i| i.pointer.primary_down());
        let primary_pressed = ui.input(|i| i.pointer.primary_pressed());
        let primary_released = ui.input(|i| i.pointer.primary_released());
        let shift = ui.input(|i| i.modifiers.shift);
        let editing_id = editor.editing_text.as_ref().map(|e| e.id);
        let pointer_in_viewport = pointer_pos.map_or(false, |pos| {
            ui.clip_rect().contains(pos) && ui.ctx().layer_id_at(pos) == Some(ui.layer_id())
        });
        let hit = if pointer_in_viewport {
            pointer_pos.and_then(|pos| {
                hit_page_at(&layout, origin, doc, zoom, view.rotation, pos)
            })
        } else {
            None
        };

        if primary_released && editor.draft.is_some() {
            editor.finish_ink();
        }

        if matches!(tool, Tool::Draw | Tool::Highlight) {
            if let Some(hit) = &hit {
                if primary_pressed && editor.draft.is_none() && editing_id.is_none() {
                    match tool {
                        Tool::Draw => {
                            editor.begin_ink(hit.page, hit.point, pen_style, None);
                        }
                        Tool::Highlight => {
                            editor.begin_ink(
                                hit.page,
                                hit.point,
                                pen_style,
                                Some(highlight_style),
                            );
                        }
                        _ => {}
                    }
                }
                if primary_down {
                    if let Some(draft) = &editor.draft {
                        if draft.annotation.page == hit.page {
                            let snap = tool == Tool::Highlight && shift;
                            editor.extend_draft(hit.point, snap);
                        }
                    }
                }
            }
        }

        if tool == Tool::Erase && primary_down {
            if let Some(hit) = &hit {
                editor.erase_at(hit.page, hit.point, 8.0 / zoom);
            }
        }

        if primary_pressed && editing_id.is_none() {
            if let Some(hit) = &hit {
                match tool {
                    Tool::Select => {
                        if let Some(id) = editor.hit_text(hit.page, hit.point, 4.0 / zoom) {
                            editor.start_move_text(id, hit.point);
                        }
                    }
                    Tool::Text => {
                        if let Some(id) = editor.hit_text(hit.page, hit.point, 4.0 / zoom) {
                            editor.start_move_text(id, hit.point);
                        } else {
                            editor.create_text(hit.page, hit.point, text_style);
                        }
                    }
                    _ => {}
                }
            }
        }

        if primary_down && editor.moving.is_some() {
            if let Some(hit) = &hit {
                editor.update_move_text(hit.point);
            }
        }

        if primary_released && editor.moving.is_some() {
            let moved = editor.moving.as_ref().map(|m| m.moved).unwrap_or(false);
            if !moved && tool == Tool::Text {
                if let Some(id) = editor.moving.as_ref().map(|m| m.id) {
                    let before = editor.text_content(id).unwrap_or("").to_string();
                    editor.moving = None;
                    editor.editing_text = Some(EditingText {
                        id,
                        before_text: before,
                        focus_requested: false,
                    });
                    editor.selected_id = Some(id);
                }
            } else {
                editor.finish_move_text();
            }
        }

        if let Some(mut edit) = editor.editing_text.clone() {
            let mut commit = false;
            if let Some(index) = editor.annotations.iter().position(|a| a.id == edit.id) {
                let page = editor.annotations[index].page;
                if let Some(pr) = layout.pages.iter().find(|p| p.page == page) {
                    let screen_rect =
                        Rect::from_min_size(origin + pr.rect.min.to_vec2(), pr.rect.size());
                    let info = doc.pages[page];
                    if let Shape::Text {
                        origin,
                        text,
                        color,
                        font_size,
                    } = &mut editor.annotations[index].shape
                    {
                        let pos =
                            page_point_to_screen(screen_rect, info, zoom, view.rotation, *origin);
                        let width =
                            (estimated_text_width(text, *font_size) * zoom).max(140.0);
                        let height =
                            (estimated_text_height(text, *font_size) * zoom).max(40.0);
                        let rect = Rect::from_min_size(pos, vec2(width, height));
                        let response = ui.put(
                            rect,
                            egui::TextEdit::multiline(text)
                                .font(egui::FontId::proportional(
                                    (*font_size * zoom).max(8.0),
                                ))
                                .text_color(annotation_display_color(*color, dark))
                                .desired_width(width)
                                .margin(egui::Margin::same(4)),
                        );
                        if !edit.focus_requested {
                            response.request_focus();
                            edit.focus_requested = true;
                        }
                        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
                        if response.lost_focus() || escape {
                            commit = true;
                        }
                    }
                }
            }
            if let Some(e) = editor.editing_text.as_mut() {
                e.focus_requested = edit.focus_requested;
            }
            if commit {
                editor.finish_text_edit();
            }
        }

        let has_missing = layout.pages.iter().any(|pr| {
            pr.rect.intersects(expanded)
                && !cache.contains(&PageKey::new(doc.id, pr.page, texture_scale, dark))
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

fn page_point_to_screen(
    page_screen: Rect,
    info: PageInfo,
    zoom: f32,
    rotation: u8,
    point: Point,
) -> Pos2 {
    let w = info.width * zoom;
    let h = info.height * zoom;
    let u = point.x * zoom;
    let v = (info.height - point.y) * zoom;
    let (x, y) = match rotation % 4 {
        0 => (u, v),
        1 => (h - v, u),
        2 => (w - u, h - v),
        _ => (v, w - u),
    };
    page_screen.min + vec2(x, y)
}

fn screen_to_page_point(
    page_screen: Rect,
    info: PageInfo,
    zoom: f32,
    rotation: u8,
    pos: Pos2,
) -> Point {
    let x = pos.x - page_screen.min.x;
    let y = pos.y - page_screen.min.y;
    let w = info.width * zoom;
    let h = info.height * zoom;
    let (u, v) = match rotation % 4 {
        0 => (x, y),
        1 => (y, h - x),
        2 => (w - x, h - y),
        _ => (w - y, x),
    };
    Point::new(u / zoom, info.height - v / zoom)
}

struct PageHit {
    page: usize,
    point: Point,
}

fn hit_page_at(
    layout: &Layout,
    origin: Pos2,
    doc: &Document,
    zoom: f32,
    rotation: u8,
    pos: Pos2,
) -> Option<PageHit> {
    for pr in &layout.pages {
        let screen_rect = Rect::from_min_size(origin + pr.rect.min.to_vec2(), pr.rect.size());
        if screen_rect.contains(pos) {
            let point = screen_to_page_point(
                screen_rect,
                doc.pages[pr.page],
                zoom,
                rotation,
                pos,
            );
            return Some(PageHit {
                page: pr.page,
                point,
            });
        }
    }
    None
}

fn paint_page_annotations(
    painter: &egui::Painter,
    doc: &Document,
    page: usize,
    screen_rect: Rect,
    zoom: f32,
    rotation: u8,
    editor: &Editor,
    dark: bool,
) {
    let info = doc.pages[page];
    let editing_id = editor.editing_text.as_ref().map(|e| e.id);
    for ann in editor.annotations.iter().filter(|a| a.page == page) {
        if Some(ann.id) == editing_id {
            continue;
        }
        paint_annotation(
            painter,
            &ann.shape,
            info,
            screen_rect,
            zoom,
            rotation,
            Some(ann.id) == editor.selected_id,
            dark,
        );
    }
    if let Some(draft) = &editor.draft {
        if draft.annotation.page == page {
            paint_annotation(
                painter,
                &draft.annotation.shape,
                info,
                screen_rect,
                zoom,
                rotation,
                false,
                dark,
            );
        }
    }
}

fn annotation_display_color(color: crate::annotations::Rgb, dark: bool) -> Color32 {
    if dark {
        Color32::from_rgb(255 - color.r, 255 - color.g, 255 - color.b)
    } else {
        Color32::from_rgb(color.r, color.g, color.b)
    }
}

fn paint_annotation(
    painter: &egui::Painter,
    shape: &Shape,
    info: PageInfo,
    screen_rect: Rect,
    zoom: f32,
    rotation: u8,
    selected: bool,
    dark: bool,
) {
    match shape {
        Shape::Ink {
            paths,
            color,
            width,
            opacity,
            highlight,
        } => {
            let stroke_width = (width * zoom).max(1.0);
            let alpha = (opacity.clamp(0.0, 1.0) * 255.0) as u8;
            let base = if *highlight {
                Color32::from_rgb(color.r, color.g, color.b)
            } else {
                annotation_display_color(*color, dark)
            };
            let col = Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), alpha);
            for path in paths {
                let smoothed = smooth_path(path);
                let pts: Vec<Pos2> = smoothed
                    .iter()
                    .map(|p| page_point_to_screen(screen_rect, info, zoom, rotation, *p))
                    .collect();
                if pts.len() == 1 {
                    painter.circle_filled(pts[0], stroke_width * 0.5, col);
                    continue;
                }
                if *highlight {
                    for seg in pts.windows(2) {
                        paint_highlight_segment(painter, seg[0], seg[1], stroke_width, col);
                    }
                } else {
                    painter.add(egui::Shape::line(
                        pts,
                        egui::Stroke::new(stroke_width, col),
                    ));
                }
            }
        }
        Shape::Text {
            origin,
            text,
            color,
            font_size,
        } => {
            let pos = page_point_to_screen(screen_rect, info, zoom, rotation, *origin);
            let size = (*font_size * zoom).max(6.0);
            let col = annotation_display_color(*color, dark);
            if selected {
                let width = estimated_text_width(text, *font_size) * zoom;
                let height = estimated_text_height(text, *font_size) * zoom;
                let border_rect = Rect::from_min_size(pos, vec2(width, height));
                painter.rect_stroke(
                    border_rect,
                    2.0,
                    egui::Stroke::new(1.0, Color32::from_rgb(0, 120, 215)),
                    egui::StrokeKind::Outside,
                );
            }
            painter.text(
                pos,
                egui::Align2::LEFT_TOP,
                text,
                egui::FontId::proportional(size),
                col,
            );
        }
    }
}

fn paint_highlight_segment(
    painter: &egui::Painter,
    a: Pos2,
    b: Pos2,
    width: f32,
    color: Color32,
) {
    let dir = b - a;
    let len = dir.length();
    if len < 0.001 {
        return;
    }
    let dir = dir / len;
    let normal = vec2(-dir.y, dir.x) * (width * 0.5);
    let poly = vec![
        a + normal,
        b + normal,
        b - normal,
        a - normal,
    ];
    painter.add(egui::Shape::convex_polygon(
        poly,
        color,
        egui::Stroke::NONE,
    ));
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

#[cfg(test)]
mod transform_tests {
    use super::*;
    use crate::annotations::Point;

    #[test]
    fn page_point_roundtrips_under_all_rotations() {
        let info = PageInfo {
            width: 612.0,
            height: 792.0,
        };
        let zoom = 1.25;
        for rotation in 0..4u8 {
            let display = if rotation % 2 == 1 {
                vec2(792.0 * zoom, 612.0 * zoom)
            } else {
                vec2(612.0 * zoom, 792.0 * zoom)
            };
            let rect = Rect::from_min_size(Pos2::new(10.0, 20.0), display);
            for pt in [
                Point::new(0.0, 0.0),
                Point::new(612.0, 792.0),
                Point::new(123.0, 456.0),
            ] {
                let screen = page_point_to_screen(rect, info, zoom, rotation, pt);
                let back = screen_to_page_point(rect, info, zoom, rotation, screen);
                assert!((back.x - pt.x).abs() < 0.01, "rot {rotation} x");
                assert!((back.y - pt.y).abs() < 0.01, "rot {rotation} y");
            }
        }
    }
}
