use eframe::egui::{self, RichText};

use crate::annotations::{
    HIGHLIGHT_COLORS, HighlightStyle, PEN_COLORS, PenStyle, Rgb, TextStyle, Tool,
};
use crate::document::Document;
use crate::ui::viewport::ZoomMode;

const ZOOM_PRESETS: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];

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
    pub undo_clicked: bool,
    pub redo_clicked: bool,
    pub save_clicked: bool,
    pub save_as_clicked: bool,
    pub toggle_dark: bool,
}

pub struct ToolbarState<'a> {
    pub doc: Option<&'a Document>,
    pub page_input: &'a mut String,
    pub zoom: f32,
    pub zoom_mode: ZoomMode,
    pub sidebar_open: bool,
    pub spread: bool,
    pub tool: Tool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub dark_mode: bool,
    pub logo: Option<&'a egui::TextureHandle>,
}

pub fn show(ui: &mut egui::Ui, state: ToolbarState<'_>) -> ToolbarResponse {
    let mut response = ToolbarResponse::default();
    ui.spacing_mut().item_spacing.x = 5.0;

    ui.horizontal(|ui| {
        if let Some(logo) = state.logo {
            ui.image((logo.id(), egui::vec2(20.0, 20.0)))
                .on_hover_text("AxnPDF");
            ui.add_space(2.0);
        }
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
        if ui
            .button(if state.dark_mode { "Light" } else { "Dark" })
            .on_hover_text("Toggle dark mode for the app and PDF pages")
            .clicked()
        {
            response.toggle_dark = true;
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
            if ui
                .add_enabled(state.can_undo, egui::Button::new("Undo"))
                .on_hover_text("Undo (Ctrl+Z)")
                .clicked()
            {
                response.undo_clicked = true;
            }
            if ui
                .add_enabled(state.can_redo, egui::Button::new("Redo"))
                .on_hover_text("Redo (Ctrl+Y)")
                .clicked()
            {
                response.redo_clicked = true;
            }
            if ui
                .button("Save")
                .on_hover_text("Save annotations (Ctrl+S)")
                .clicked()
            {
                response.save_clicked = true;
            }
            if ui
                .button("Save As")
                .on_hover_text("Save a copy (Ctrl+Shift+S)")
                .clicked()
            {
                response.save_as_clicked = true;
            }
        } else {
            ui.label(RichText::new("No document open").weak());
        }
    });

    response
}

#[allow(deprecated)]
pub fn show_tool_popover(
    ctx: &egui::Context,
    tool: Tool,
    pen: &mut PenStyle,
    highlight: &mut HighlightStyle,
    text: &mut TextStyle,
) {
    if !matches!(tool, Tool::Draw | Tool::Highlight | Tool::Text) {
        return;
    }

    egui::Area::new(egui::Id::new("tool-settings-popover"))
        .anchor(egui::Align2::LEFT_TOP, [10.0, 46.0])
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| match tool {
                    Tool::Draw => {
                        ui.label("Pen");
                        color_presets(ui, &PEN_COLORS, &mut pen.color);
                        ui.add(
                            egui::Slider::new(&mut pen.width, 1.0..=12.0)
                                .text("width")
                                .fixed_decimals(1),
                        );
                    }
                    Tool::Highlight => {
                        ui.label("Highlight");
                        color_presets(ui, &HIGHLIGHT_COLORS, &mut highlight.color);
                        ui.add(
                            egui::Slider::new(&mut highlight.width, 6.0..=32.0)
                                .text("width")
                                .fixed_decimals(0),
                        );
                        ui.label(RichText::new("Shift snaps straight").weak());
                    }
                    Tool::Text => {
                        ui.label("Text");
                        color_presets(ui, &PEN_COLORS, &mut text.color);
                        ui.add(
                            egui::Slider::new(&mut text.font_size, 8.0..=48.0)
                                .text("size")
                                .fixed_decimals(0),
                        );
                    }
                    _ => {}
                });
            });
        });
}

fn color_presets(ui: &mut egui::Ui, presets: &[(&str, Rgb)], selected: &mut Rgb) {
    for (name, color) in presets {
        let fill = egui::Color32::from_rgb(color.r, color.g, color.b);
        let border = if *selected == *color {
            egui::Stroke::new(2.0, egui::Color32::from_rgb(0, 120, 215))
        } else {
            egui::Stroke::new(1.0, egui::Color32::from_gray(150))
        };
        let button = egui::Button::new("")
            .fill(fill)
            .stroke(border)
            .min_size(egui::vec2(20.0, 20.0));
        if ui.add(button).on_hover_text(*name).clicked() {
            *selected = *color;
        }
    }
}
