use std::collections::HashSet;
use std::time::Duration;

use eframe::egui::{self, Color32, Pos2, Rect, Sense, vec2};

use crate::document::Document;
use crate::renderer::{PageCache, PageKey, Renderer};

const ROW_HEIGHT: f32 = 190.0;
const THUMB_WIDTH: f32 = 140.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SidebarTab {
    Thumbnails,
    Outline,
}

pub struct SidebarResponse {
    pub page_clicked: Option<usize>,
}

pub fn show(
    ui: &mut egui::Ui,
    doc: &Document,
    tab: &mut SidebarTab,
    thumb_cache: &mut PageCache,
    inflight: &mut HashSet<PageKey>,
    renderer: &Renderer,
    current_page: usize,
    dark: bool,
) -> SidebarResponse {
    let mut response = SidebarResponse {
        page_clicked: None,
    };

    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .selectable_label(*tab == SidebarTab::Thumbnails, "Thumbnails")
            .clicked()
        {
            *tab = SidebarTab::Thumbnails;
        }
        if ui
            .selectable_label(*tab == SidebarTab::Outline, "Outline")
            .clicked()
        {
            *tab = SidebarTab::Outline;
        }
    });
    ui.separator();

    match tab {
        SidebarTab::Thumbnails => {
            let ppi = ui.ctx().pixels_per_point();
            let total_height = doc.page_count() as f32 * ROW_HEIGHT;

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show_viewport(ui, |ui, viewport| {
                    let (content_rect, _) =
                        ui.allocate_exact_size(vec2(ui.available_width(), total_height), Sense::hover());
                    let origin = content_rect.min;
                    let painter = ui.painter_at(ui.clip_rect());

                    let first = ((viewport.min.y / ROW_HEIGHT).floor()).max(0.0) as usize;
                    let last = (((viewport.max.y / ROW_HEIGHT).ceil()) as usize + 1)
                        .min(doc.page_count());

                    let mut waiting = false;
                    for page in first..last {
                        let row_rect = Rect::from_min_size(
                            origin + vec2(0.0, page as f32 * ROW_HEIGHT),
                            vec2(content_rect.width(), ROW_HEIGHT),
                        );
                        let click = ui.interact(
                            row_rect,
                            ui.make_persistent_id(("thumb-row", doc.id, page)),
                            Sense::click(),
                        );
                        if click.clicked() {
                            response.page_clicked = Some(page);
                        }
                        if page == current_page {
                            painter.rect_filled(
                                row_rect.shrink2(vec2(2.0, 3.0)),
                                4.0,
                                Color32::from_rgb(226, 233, 244),
                            );
                        } else if click.hovered() {
                            painter.rect_filled(
                                row_rect.shrink2(vec2(2.0, 3.0)),
                                4.0,
                                Color32::from_rgb(240, 241, 243),
                            );
                        }

                        let info = doc.pages[page];
                        let thumb_h = (THUMB_WIDTH * info.height / info.width)
                            .clamp(40.0, ROW_HEIGHT - 30.0);
                        let thumb_rect = Rect::from_min_size(
                            Pos2::new(
                                row_rect.center().x - THUMB_WIDTH * 0.5,
                                row_rect.min.y + 6.0,
                            ),
                            vec2(THUMB_WIDTH, thumb_h),
                        );

                        let scale = (THUMB_WIDTH * ppi / info.width).clamp(0.05, 1.0);
                        let key = PageKey::thumbnail(doc.id, page, scale, dark);

                        let texture = thumb_cache.get(&key).is_some().then(|| {
                            thumb_cache
                                .get(&key)
                                .map(|t| t.id())
                        }).flatten();

                        if let Some(tex_id) = texture {
                            painter.rect_filled(
                                thumb_rect.expand(1.0),
                                0.0,
                                Color32::from_gray(220),
                            );
                            painter.image(
                                tex_id,
                                thumb_rect,
                                Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
                                Color32::WHITE,
                            );
                        } else {
                            let placeholder = if dark {
                                Color32::from_rgb(36, 36, 40)
                            } else {
                                Color32::from_gray(246)
                            };
                            let text_color = if dark {
                                Color32::from_gray(150)
                            } else {
                                Color32::from_gray(140)
                            };
                            painter.rect_filled(thumb_rect, 0.0, placeholder);
                            painter.text(
                                thumb_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                format!("{}", page + 1),
                                egui::FontId::proportional(13.0),
                                text_color,
                            );
                            if !inflight.contains(&key) {
                                inflight.insert(key);
                                renderer.request(key);
                            }
                            waiting = true;
                        }

                        painter.text(
                            Pos2::new(row_rect.center().x, row_rect.max.y - 12.0),
                            egui::Align2::CENTER_CENTER,
                            format!("{}", page + 1),
                            egui::FontId::proportional(12.0),
                            Color32::from_gray(80),
                        );
                    }

                    if waiting {
                        ui.ctx().request_repaint_after(Duration::from_millis(40));
                    }
                });
        }
        SidebarTab::Outline => {
            ui.add_space(8.0);
            ui.vertical_centered(|ui| {
                ui.label(egui::RichText::new("Outline").strong());
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new("This document has no extractable outline yet.")
                        .weak(),
                );
            });
        }
    }

    response
}
