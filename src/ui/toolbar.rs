use eframe::egui::{self, RichText};

use crate::document::Document;
use crate::ui::viewport::ZoomMode;

const ZOOM_PRESETS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Draw,
    Highlight,
    Text,
    Erase,
}

pub enum ZoomAction {
    In,
    Out,
    Set(f32),
    FitWidth,
    FitPage,
    Reset,
}

#[derive(Default)]
pub struct ToolbarResponse {
    pub open_clicked: bool,
    pub toggle_sidebar: bool,
    pub page_commit: Option<usize>,
    pub prev_page: bool,
    pub next_page: bool,
    pub zoom_action: Option<ZoomAction>,
    pub rotate_clicked: bool,
    pub toggle_spread: bool,
    pub tool_changed: Option<Tool>,
}

pub struct ToolbarState<'a> {
    pub doc: Option<&'a Document>,
    pub page_input: &'a mut String,
    pub zoom: f32,
    pub zoom_mode: ZoomMode,
    pub sidebar_open: bool,
    pub spread: bool,
    pub tool: Tool,
}

pub fn show(ui: &mut egui::Ui, state: ToolbarState<'_>) -> ToolbarResponse {
    let mut response = ToolbarResponse::default();
    ui.spacing_mut().item_spacing.x = 5.0;

    ui.horizontal(|ui| {
        if ui.button("Open").on_hover_text("Open PDF (Ctrl+O)").clicked() {
            response.open_clicked = true;
        }
        if ui
            .selectable_label(state.sidebar_open, "Sidebar")
            .on_hover_text("Toggle thumbnails sidebar")
            .clicked()
        {
            response.toggle_sidebar = true;
        }

        ui.separator();

        if let Some(doc) = state.doc {
            let count = doc.page_count();
            if ui
                .add_enabled(doc.page_index > 0, egui::Button::new("‹"))
                .on_hover_text("Previous page (PageUp)")
                .clicked()
            {
                response.prev_page = true;
            }

            let edit = ui.add(
                egui::TextEdit::singleline(state.page_input)
                    .desired_width(30.0)
                    .align(egui::Align2::CENTER_CENTER),
            );
            if edit.lost_focus()
                && ui.input(|i| i.key_pressed(egui::Key::Enter))
                || (edit.lost_focus() && state.page_input != &(doc.page_index + 1).to_string())
            {
                if let Ok(page) = state.page_input.trim().parse::<usize>() {
                    response.page_commit = Some(page);
                }
            }
            ui.label(format!("/ {count}"));

            if ui
                .add_enabled(
                    doc.page_index + 1 < count,
                    egui::Button::new("›"),
                )
                .on_hover_text("Next page (PageDown)")
                .clicked()
            {
                response.next_page = true;
            }

            ui.separator();

            if ui.button("−").on_hover_text("Zoom out (Ctrl+-)").clicked() {
                response.zoom_action = Some(ZoomAction::Out);
            }

            egui::ComboBox::from_id_salt("zoom-preset")
                .selected_text(format!("{:.0}%", state.zoom * 100.0))
                .width(64.0)
                .show_ui(ui, |ui| {
                    for preset in ZOOM_PRESETS {
                        let label = format!("{:.0}%", preset * 100.0);
                        let selected = (state.zoom - preset).abs() < 0.005
                            && state.zoom_mode == ZoomMode::Custom;
                        if ui.selectable_label(selected, label).clicked() {
                            response.zoom_action = Some(ZoomAction::Set(preset));
                        }
                    }
                    ui.separator();
                    if ui
                        .selectable_label(state.zoom_mode == ZoomMode::FitWidth, "Fit to width")
                        .clicked()
                    {
                        response.zoom_action = Some(ZoomAction::FitWidth);
                    }
                    if ui
                        .selectable_label(state.zoom_mode == ZoomMode::FitPage, "Fit to page")
                        .clicked()
                    {
                        response.zoom_action = Some(ZoomAction::FitPage);
                    }
                    if ui.selectable_label(false, "100% (Ctrl+0)").clicked() {
                        response.zoom_action = Some(ZoomAction::Reset);
                    }
                });

            if ui.button("+").on_hover_text("Zoom in (Ctrl++)").clicked() {
                response.zoom_action = Some(ZoomAction::In);
            }
            if ui
                .selectable_label(state.zoom_mode == ZoomMode::FitWidth, "Fit Width")
                .clicked()
            {
                response.zoom_action = Some(ZoomAction::FitWidth);
            }
            if ui
                .selectable_label(state.zoom_mode == ZoomMode::FitPage, "Fit Page")
                .clicked()
            {
                response.zoom_action = Some(ZoomAction::FitPage);
            }

            ui.separator();

            if ui
                .button("Rotate")
                .on_hover_text("Rotate clockwise (R)")
                .clicked()
            {
                response.rotate_clicked = true;
            }
            let spread_label = if state.spread { "2 Pages" } else { "1 Page" };
            if ui
                .selectable_label(state.spread, spread_label)
                .on_hover_text("Toggle single-page / two-page spread")
                .clicked()
            {
                response.toggle_spread = true;
            }

            ui.separator();

            for (tool, label, hint) in [
                (Tool::Select, "Select", "Select / Pan (Esc)"),
                (Tool::Draw, "Draw", "Freehand pen"),
                (Tool::Highlight, "Highlight", "Highlighter"),
                (Tool::Text, "Text", "Add text"),
                (Tool::Erase, "Erase", "Object eraser"),
            ] {
                if ui
                    .selectable_label(state.tool == tool, label)
                    .on_hover_text(hint)
                    .clicked()
                {
                    response.tool_changed = Some(tool);
                }
            }

            ui.separator();
            ui.add_enabled(false, egui::Button::new("Undo"))
                .on_disabled_hover_text("Available with annotations");
            ui.add_enabled(false, egui::Button::new("Redo"))
                .on_disabled_hover_text("Available with annotations");
            ui.add_enabled(false, egui::Button::new("Save"))
                .on_disabled_hover_text("Available in Phase 4");
            ui.add_enabled(false, egui::Button::new("Save As"))
                .on_disabled_hover_text("Available in Phase 4");
        } else {
            ui.label(RichText::new("No document open").weak());
        }
    });

    response
}
