use eframe::egui::{self, TextureHandle};

use crate::document::Document;

pub fn show(ui: &mut egui::Ui, doc: Option<&Document>, texture: Option<&TextureHandle>) {
    if doc.is_none() {
        ui.centered_and_justified(|ui| {
            ui.label("Open a PDF with Ctrl+O, drag one here, or pass a path on the command line.");
        });
        return;
    }

    let Some(texture) = texture else {
        ui.centered_and_justified(|ui| {
            ui.spinner();
        });
        return;
    };

    egui::ScrollArea::both()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                let size = texture.resolution_vec2() / ui.ctx().pixels_per_point();
                ui.image((texture.id(), size));
            });
            ui.add_space(8.0);
        });
}
