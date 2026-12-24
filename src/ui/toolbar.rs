use eframe::egui::{self, RichText};

use crate::document::Document;

#[derive(Default)]
pub struct ToolbarResponse {
    pub open_clicked: bool,
    pub prev_page: bool,
    pub next_page: bool,
}

pub fn show(ui: &mut egui::Ui, doc: Option<&Document>, status: Option<&str>) -> ToolbarResponse {
    let mut response = ToolbarResponse::default();

    ui.horizontal(|ui| {
        if ui.button("Open").clicked() {
            response.open_clicked = true;
        }

        ui.separator();

        if let Some(doc) = doc {
            let count = doc.page_count();
            let enabled_prev = doc.page_index > 0;
            let enabled_next = doc.page_index + 1 < count;

            if ui
                .add_enabled(enabled_prev, egui::Button::new("‹"))
                .clicked()
            {
                response.prev_page = true;
            }
            ui.label(RichText::new(format!(
                "{} / {}",
                doc.page_index + 1,
                count
            )));
            if ui
                .add_enabled(enabled_next, egui::Button::new("›"))
                .clicked()
            {
                response.next_page = true;
            }

            ui.separator();
            ui.label(
                doc.path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
            );
        } else {
            ui.label(RichText::new("No document open").weak());
        }

        if let Some(status) = status {
            ui.separator();
            ui.label(RichText::new(status).color(egui::Color32::from_rgb(190, 70, 70)));
        }
    });

    response
}
