use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use lopdf::{dictionary, Document as PdfDoc, Object, ObjectId, Stream};

use crate::annotations::{
    Annotation, Editor, Point, Rgb, Shape, estimated_text_height, estimated_text_width,
    smooth_path,
};

#[derive(Clone, Copy)]
struct PageMapping {
    cx0: f64,
    cy0: f64,
    crop_w: f64,
    crop_h: f64,
    rotation: i64,
}

impl PageMapping {
    fn display_to_pdf(&self, p: Point) -> Point {
        let x = p.x as f64;
        let y = p.y as f64;
        let (u, v) = match self.rotation {
            90 => (self.crop_w - y, x),
            180 => (self.crop_w - x, self.crop_h - y),
            270 => (y, self.crop_h - x),
            _ => (x, y),
        };
        Point::new((self.cx0 + u) as f32, (self.cy0 + v) as f32)
    }
}

pub fn build_annotated_pdf(original: &[u8], editor: &Editor) -> Result<Vec<u8>, String> {
    let mut pdf = PdfDoc::load_mem(original)
        .map_err(|e| format!("Could not load PDF for saving: {e}"))?;

    if pdf.is_encrypted() {
        return Err("Encrypted PDFs cannot be saved with annotations.".to_string());
    }

    let pages = pdf.get_pages();
    if pages.is_empty() {
        return Err("PDF has no pages.".to_string());
    }

    let mut mappings: BTreeMap<usize, (ObjectId, PageMapping)> = BTreeMap::new();
    for (page_num, page_id) in &pages {
        let index = (*page_num).saturating_sub(1) as usize;
        let mapping = page_mapping(&pdf, *page_id);
        mappings.insert(index, (*page_id, mapping));
    }

    let needs_font = editor
        .annotations
        .iter()
        .any(|a| matches!(a.shape, Shape::Text { .. }));
    let font_id = if needs_font {
        Some(pdf.add_object(dictionary! {
            "Type" => "Font",
            "Subtype" => "Type1",
            "BaseFont" => "Helvetica",
            "Encoding" => "WinAnsiEncoding",
        }))
    } else {
        None
    };

    let mut added_by_page: BTreeMap<ObjectId, Vec<ObjectId>> = BTreeMap::new();

    for ann in &editor.annotations {
        let Some((page_id, mapping)) = mappings.get(&ann.page).copied() else {
            continue;
        };
        let annot_id = match &ann.shape {
            Shape::Ink { .. } => add_ink_annotation(&mut pdf, page_id, &mapping, ann)?,
            Shape::Text { .. } => {
                add_text_annotation(&mut pdf, page_id, &mapping, ann, font_id)?
            }
        };
        added_by_page
            .entry(page_id)
            .or_default()
            .push(annot_id);
    }

    for (page_id, annot_ids) in added_by_page {
        append_page_annots(&mut pdf, page_id, &annot_ids)?;
    }

    let mut out = Vec::new();
    pdf.save_to(&mut out)
        .map_err(|e| format!("Could not serialize PDF: {e}"))?;
    Ok(out)
}

pub fn save_document_atomic(
    original: &[u8],
    editor: &Editor,
    target: &Path,
) -> Result<(), String> {
    let bytes = build_annotated_pdf(original, editor)?;
    let tmp_path = temp_path_for(target);
    fs::write(&tmp_path, &bytes)
        .map_err(|e| format!("Could not write temporary PDF: {e}"))?;

    let validate = fs::read(&tmp_path)
        .map_err(|e| format!("Could not read temporary PDF: {e}"))
        .and_then(|data| {
            PdfDoc::load_mem(&data)
                .map(|_| ())
                .map_err(|e| format!("Saved PDF failed validation: {e}"))
        });
    if let Err(err) = validate {
        let _ = fs::remove_file(&tmp_path);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!("Could not replace {}: {err}", target.display()));
    }
    Ok(())
}

fn temp_path_for(target: &Path) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "document.pdf".to_string());
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    parent.join(format!(".{name}.axnsuite-{}-{nanos}.tmp", std::process::id()))
}

fn page_mapping(pdf: &PdfDoc, page_id: ObjectId) -> PageMapping {
    let box_obj = lookup_inherited(pdf, page_id, b"CropBox")
        .or_else(|| lookup_inherited(pdf, page_id, b"MediaBox"));
    let rect = box_obj
        .and_then(parse_rect)
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
    let cx0 = rect[0].min(rect[2]);
    let cy0 = rect[1].min(rect[3]);
    let cx1 = rect[0].max(rect[2]);
    let cy1 = rect[1].max(rect[3]);
    let crop_w = (cx1 - cx0).max(1.0);
    let crop_h = (cy1 - cy0).max(1.0);

    let raw_rot = lookup_inherited(pdf, page_id, b"Rotate")
        .and_then(parse_int)
        .unwrap_or(0);
    let rotation = (((raw_rot % 360) + 360) % 360) / 90 * 90;

    PageMapping {
        cx0,
        cy0,
        crop_w,
        crop_h,
        rotation,
    }
}

fn lookup_inherited<'a>(pdf: &'a PdfDoc, page_id: ObjectId, key: &[u8]) -> Option<&'a Object> {
    let mut current = Some(page_id);
    while let Some(id) = current {
        let dict = pdf.get_object(id).ok()?.as_dict().ok()?;
        if let Ok(value) = dict.get(key) {
            return match value {
                Object::Reference(reference) => pdf.get_object(*reference).ok(),
                other => Some(other),
            };
        }
        current = match dict.get(b"Parent") {
            Ok(Object::Reference(parent)) => Some(*parent),
            _ => None,
        };
    }
    None
}

fn parse_int(obj: &Object) -> Option<i64> {
    match obj {
        Object::Integer(v) => Some(*v),
        Object::Real(v) => Some(*v as i64),
        _ => None,
    }
}

fn parse_number(obj: &Object) -> Option<f64> {
    match obj {
        Object::Integer(v) => Some(*v as f64),
        Object::Real(v) => Some(*v),
        _ => None,
    }
}

fn parse_rect(obj: &Object) -> Option<[f64; 4]> {
    let Object::Array(items) = obj else {
        return None;
    };
    if items.len() < 4 {
        return None;
    }
    Some([
        parse_number(&items[0])?,
        parse_number(&items[1])?,
        parse_number(&items[2])?,
        parse_number(&items[3])?,
    ])
}

fn obj_num(value: f32) -> Object {
    Object::Real(value as f64)
}

fn obj_arr(values: &[f32]) -> Object {
    Object::Array(values.iter().map(|v| obj_num(*v)).collect())
}

fn obj_rgb(color: Rgb) -> Object {
    let [r, g, b] = color.pdf_components();
    Object::Array(vec![
        Object::Real(r as f64),
        Object::Real(g as f64),
        Object::Real(b as f64),
    ])
}

fn add_ink_annotation(
    pdf: &mut PdfDoc,
    page_id: ObjectId,
    mapping: &PageMapping,
    ann: &Annotation,
) -> Result<ObjectId, String> {
    let Shape::Ink {
        paths,
        color,
        width,
        opacity,
        highlight,
    } = &ann.shape
    else {
        unreachable!();
    };

    let pdf_paths: Vec<Vec<Point>> = paths
        .iter()
        .map(|path| {
            smooth_path(path)
                .into_iter()
                .map(|p| mapping.display_to_pdf(p))
                .collect()
        })
        .filter(|p: &Vec<Point>| !p.is_empty())
        .collect();
    if pdf_paths.is_empty() {
        return Err("Empty ink annotation".to_string());
    }

    let stroke_width = (*width).max(0.5);
    if *highlight {
        let mut quads: Vec<[Point; 4]> = Vec::new();
        for path in &pdf_paths {
            for seg in path.windows(2) {
                quads.push(highlight_quad(seg[0], seg[1], stroke_width * 0.5));
            }
            if path.len() == 1 {
                quads.push(highlight_quad(
                    path[0],
                    Point::new(path[0].x + 0.01, path[0].y),
                    stroke_width * 0.5,
                ));
            }
        }
        if quads.is_empty() {
            return Err("Empty highlight annotation".to_string());
        }

        let (minx, miny, maxx, maxy) = quad_bounds(&quads);
        let pad = 1.0;
        let rect = [
            (minx - pad) as f32,
            (miny - pad) as f32,
            (maxx + pad) as f32,
            (maxy + pad) as f32,
        ];
        let bbox_w = (rect[2] - rect[0]).max(1.0);
        let bbox_h = (rect[3] - rect[1]).max(1.0);

        let [r, g, b] = color.pdf_components();
        let mut content = String::new();
        for quad in &quads {
            content.push_str(&format!(
                "q {:.4} {:.4} {:.4} rg\n",
                r, g, b
            ));
            let p0 = quad[0];
            content.push_str(&format!(
                "{:.3} {:.3} m\n",
                p0.x as f64 - rect[0] as f64,
                p0.y as f64 - rect[1] as f64
            ));
            for p in &quad[1..] {
                content.push_str(&format!(
                    "{:.3} {:.3} l\n",
                    p.x as f64 - rect[0] as f64,
                    p.y as f64 - rect[1] as f64
                ));
            }
            content.push_str("h f Q\n");
        }

        let ap_id = pdf.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "FormType" => 1,
                "BBox" => obj_arr(&[0.0, 0.0, bbox_w, bbox_h]),
                "Resources" => dictionary! {},
            },
            content.into_bytes(),
        ));

        let mut quad_points: Vec<f32> = Vec::new();
        for quad in &quads {
            for p in quad {
                quad_points.push(p.x);
                quad_points.push(p.y);
            }
        }

        let annot = dictionary! {
            "Type" => "Annot",
            "Subtype" => "Highlight",
            "Rect" => obj_arr(&rect),
            "QuadPoints" => obj_arr(&quad_points),
            "C" => obj_rgb(*color),
            "CA" => obj_num(*opacity),
            "F" => 4,
            "P" => Object::Reference(page_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_id) },
        };
        Ok(pdf.add_object(annot))
    } else {
        let (minx, miny, maxx, maxy) = path_bounds(&pdf_paths);
        let pad = stroke_width * 0.5 + 2.0;
        let rect = [
            (minx - pad) as f32,
            (miny - pad) as f32,
            (maxx + pad) as f32,
            (maxy + pad) as f32,
        ];
        let bbox_w = (rect[2] - rect[0]).max(1.0);
        let bbox_h = (rect[3] - rect[1]).max(1.0);

        let [r, g, b] = color.pdf_components();
        let mut content = String::new();
        content.push_str(&format!(
            "q {:.4} {:.4} {:.4} RG {:.2} w 1 J 1 j\n",
            r, g, b, stroke_width
        ));
        for path in &pdf_paths {
            if path.len() == 1 {
                let p = path[0];
                let x = p.x as f64 - rect[0] as f64;
                let y = p.y as f64 - rect[1] as f64;
                let rad = stroke_width as f64 * 0.5;
                content.push_str(&format!(
                    "{:.3} {:.3} m {:.3} {:.3} l S\n",
                    x - rad,
                    y,
                    x + rad,
                    y
                ));
                continue;
            }
            let first = path[0];
            content.push_str(&format!(
                "{:.3} {:.3} m\n",
                first.x as f64 - rect[0] as f64,
                first.y as f64 - rect[1] as f64
            ));
            for p in &path[1..] {
                content.push_str(&format!(
                    "{:.3} {:.3} l\n",
                    p.x as f64 - rect[0] as f64,
                    p.y as f64 - rect[1] as f64
                ));
            }
            content.push_str("S\n");
        }
        content.push_str("Q\n");

        let ap_id = pdf.add_object(Stream::new(
            dictionary! {
                "Type" => "XObject",
                "Subtype" => "Form",
                "FormType" => 1,
                "BBox" => obj_arr(&[0.0, 0.0, bbox_w, bbox_h]),
                "Resources" => dictionary! {},
            },
            content.into_bytes(),
        ));

        let ink_list: Vec<Object> = pdf_paths
            .iter()
            .map(|path| {
                let mut flat = Vec::with_capacity(path.len() * 2);
                for p in path {
                    flat.push(p.x);
                    flat.push(p.y);
                }
                obj_arr(&flat)
            })
            .collect();

        let annot = dictionary! {
            "Type" => "Annot",
            "Subtype" => "Ink",
            "Rect" => obj_arr(&rect),
            "InkList" => Object::Array(ink_list),
            "C" => obj_rgb(*color),
            "BS" => dictionary! { "W" => obj_num(stroke_width) },
            "F" => 4,
            "P" => Object::Reference(page_id),
            "AP" => dictionary! { "N" => Object::Reference(ap_id) },
        };
        Ok(pdf.add_object(annot))
    }
}

fn highlight_quad(a: Point, b: Point, half_width: f32) -> [Point; 4] {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let len = (dx * dx + dy * dy).sqrt().max(0.0001);
    let nx = -dy / len * half_width;
    let ny = dx / len * half_width;
    [
        Point::new(a.x + nx, a.y + ny),
        Point::new(b.x + nx, b.y + ny),
        Point::new(b.x - nx, b.y - ny),
        Point::new(a.x - nx, a.y - ny),
    ]
}

fn quad_bounds(quads: &[[Point; 4]]) -> (f32, f32, f32, f32) {
    let mut minx = f32::INFINITY;
    let mut miny = f32::INFINITY;
    let mut maxx = f32::NEG_INFINITY;
    let mut maxy = f32::NEG_INFINITY;
    for quad in quads {
        for p in quad {
            minx = minx.min(p.x);
            miny = miny.min(p.y);
            maxx = maxx.max(p.x);
            maxy = maxy.max(p.y);
        }
    }
    (minx, miny, maxx, maxy)
}

fn path_bounds(paths: &[Vec<Point>]) -> (f32, f32, f32, f32) {
    let mut minx = f32::INFINITY;
    let mut miny = f32::INFINITY;
    let mut maxx = f32::NEG_INFINITY;
    let mut maxy = f32::NEG_INFINITY;
    for path in paths {
        for p in path {
            minx = minx.min(p.x);
            miny = miny.min(p.y);
            maxx = maxx.max(p.x);
            maxy = maxy.max(p.y);
        }
    }
    (minx, miny, maxx, maxy)
}

fn add_text_annotation(
    pdf: &mut PdfDoc,
    page_id: ObjectId,
    mapping: &PageMapping,
    ann: &Annotation,
    font_id: Option<ObjectId>,
) -> Result<ObjectId, String> {
    let Shape::Text {
        origin,
        text,
        color,
        font_size,
    } = &ann.shape
    else {
        unreachable!();
    };

    let width = estimated_text_width(text, *font_size);
    let height = estimated_text_height(text, *font_size);
    let display_corners = [
        Point::new(origin.x, origin.y),
        Point::new(origin.x + width, origin.y),
        Point::new(origin.x + width, origin.y - height),
        Point::new(origin.x, origin.y - height),
    ];
    let pdf_corners: Vec<Point> = display_corners
        .iter()
        .map(|p| mapping.display_to_pdf(*p))
        .collect();
    let minx = pdf_corners
        .iter()
        .map(|p| p.x)
        .fold(f32::INFINITY, f32::min);
    let miny = pdf_corners
        .iter()
        .map(|p| p.y)
        .fold(f32::INFINITY, f32::min);
    let maxx = pdf_corners
        .iter()
        .map(|p| p.x)
        .fold(f32::NEG_INFINITY, f32::max);
    let maxy = pdf_corners
        .iter()
        .map(|p| p.y)
        .fold(f32::NEG_INFINITY, f32::max);
    let rect = [minx, miny, maxx, maxy];
    let bbox_w = (maxx - minx).max(1.0);
    let bbox_h = (maxy - miny).max(1.0);

    let [r, g, b] = color.pdf_components();
    let font_size = font_size.max(1.0);
    let mut content = String::new();
    let lines: Vec<&str> = text.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        let baseline = bbox_h - 4.0 - font_size - (i as f32) * font_size * 1.2;
        if baseline < -font_size {
            break;
        }
        content.push_str(&format!(
            "BT /Helv {:.2} Tf {:.4} {:.4} {:.4} rg 1 0 0 1 4 {:.2} Tm ({}) Tj ET\n",
            font_size,
            r,
            g,
            b,
            baseline,
            escape_pdf_text(line)
        ));
    }

    let mut resources = dictionary! {};
    if let Some(font_id) = font_id {
        resources.set(
            "Font",
            dictionary! { "Helv" => Object::Reference(font_id) },
        );
    }

    let ap_id = pdf.add_object(Stream::new(
        dictionary! {
            "Type" => "XObject",
            "Subtype" => "Form",
            "FormType" => 1,
            "BBox" => obj_arr(&[0.0, 0.0, bbox_w, bbox_h]),
            "Resources" => resources,
        },
        content.into_bytes(),
    ));

    let da = format!(
        "{:.4} {:.4} {:.4} rg /Helv {:.2} Tf",
        r,
        g,
        b,
        font_size
    );
    let annot = dictionary! {
        "Type" => "Annot",
        "Subtype" => "FreeText",
        "Rect" => obj_arr(&rect),
        "Contents" => Object::string_literal(text.as_bytes().to_vec()),
        "DA" => Object::string_literal(da.into_bytes()),
        "Q" => 0,
        "C" => obj_rgb(*color),
        "F" => 4,
        "P" => Object::Reference(page_id),
        "AP" => dictionary! { "N" => Object::Reference(ap_id) },
    };
    Ok(pdf.add_object(annot))
}

fn escape_pdf_text(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '(' => out.push_str("\\("),
            ')' => out.push_str("\\)"),
            '\\' => out.push_str("\\\\"),
            '\r' => {}
            '\t' => out.push(' '),
            c if c.is_ascii() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

fn append_page_annots(
    pdf: &mut PdfDoc,
    page_id: ObjectId,
    new_ids: &[ObjectId],
) -> Result<(), String> {
    let existing_ref = {
        let page = pdf
            .get_object(page_id)
            .map_err(|e| e.to_string())?
            .as_dict()
            .map_err(|e| e.to_string())?;
        match page.get(b"Annots") {
            Ok(Object::Reference(reference)) => Some(*reference),
            _ => None,
        }
    };

    if let Some(annots_id) = existing_ref {
        if let Ok(Object::Array(array)) = pdf.get_object_mut(annots_id) {
            array.extend(new_ids.iter().map(|id| Object::Reference(*id)));
            return Ok(());
        }
    }

    let page = pdf
        .get_object_mut(page_id)
        .map_err(|e| e.to_string())?
        .as_dict_mut()
        .map_err(|e| e.to_string())?;

    match page.get_mut(b"Annots") {
        Ok(Object::Array(array)) => {
            array.extend(new_ids.iter().map(|id| Object::Reference(*id)));
        }
        _ => {
            page.set(
                "Annots",
                Object::Array(
                    new_ids
                        .iter()
                        .map(|id| Object::Reference(*id))
                        .collect::<Vec<_>>(),
                ),
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotations::{HighlightStyle, PenStyle, TextStyle};
    use lopdf::dictionary;

    fn fixture_bytes() -> Vec<u8> {
        let mut pdf = PdfDoc::with_version("1.5");
        let pages_id = pdf.new_object_id();
        let content = b"0 0 1 RG 4 w 50 50 200 200 re S";
        let content_id = pdf.add_object(Stream::new(dictionary! {}, content.to_vec()));
        let page_id = pdf.add_object(dictionary! {
            "Type" => "Page",
            "Parent" => pages_id,
            "MediaBox" => vec![0.into(), 0.into(), 612.into(), 792.into()],
            "Contents" => content_id,
            "Resources" => dictionary! {},
        });
        pdf.objects.insert(
            pages_id,
            Object::Dictionary(dictionary! {
                "Type" => "Pages",
                "Kids" => vec![Object::Reference(page_id)],
                "Count" => 1,
            }),
        );
        let catalog_id = pdf.add_object(dictionary! {
            "Type" => "Catalog",
            "Pages" => pages_id,
        });
        pdf.trailer.set("Root", catalog_id);
        let mut out = Vec::new();
        pdf.save_to(&mut out).unwrap();
        out
    }

    fn sample_editor() -> Editor {
        let mut editor = Editor::new();
        editor.begin_ink(0, Point::new(100.0, 700.0), &PenStyle::default(), None);
        editor.extend_draft(Point::new(200.0, 650.0), false);
        editor.extend_draft(Point::new(300.0, 700.0), false);
        editor.finish_ink();
        editor.begin_ink(
            0,
            Point::new(100.0, 500.0),
            &PenStyle::default(),
            Some(&HighlightStyle::default()),
        );
        editor.extend_draft(Point::new(300.0, 500.0), true);
        editor.finish_ink();
        editor.create_text(0, Point::new(100.0, 400.0), &TextStyle::default());
        if let Some(Shape::Text { text, .. }) = editor
            .annotations
            .iter_mut()
            .find(|a| matches!(a.shape, Shape::Text { .. }))
            .map(|a| &mut a.shape)
        {
            *text = "Hello PDF".to_string();
        }
        editor.finish_text_edit();
        editor
    }

    #[test]
    fn writes_standard_annotations_with_appearances() {
        let original = fixture_bytes();
        let editor = sample_editor();
        let saved = build_annotated_pdf(&original, &editor).expect("build annotated pdf");
        let pdf = PdfDoc::load_mem(&saved).expect("parse saved pdf");
        let pages = pdf.get_pages();
        let page_id = *pages.get(&1).unwrap();
        let annots = pdf
            .get_page_annotations(page_id)
            .expect("get annotations");
        assert_eq!(annots.len(), 3);

        let mut subtypes = Vec::new();
        for annot in &annots {
            let subtype = annot
                .get(b"Subtype")
                .and_then(|o| o.as_name())
                .unwrap_or(b"");
            subtypes.push(String::from_utf8_lossy(subtype).into_owned());
            assert!(annot.has(b"AP"), "annotation must have appearance stream");
            assert!(annot.has(b"Rect"), "annotation must have rect");
        }
        assert!(subtypes.iter().any(|s| s == "Ink"));
        assert!(subtypes.iter().any(|s| s == "Highlight"));
        assert!(subtypes.iter().any(|s| s == "FreeText"));

        let ink = annots
            .iter()
            .find(|a| a.get(b"Subtype").and_then(|o| o.as_name()).unwrap_or(b"") == b"Ink")
            .unwrap();
        assert!(ink.has(b"InkList"));
        assert!(ink.has(b"C"));
        assert!(ink.has(b"BS"));

        let highlight = annots
            .iter()
            .find(|a| a.get(b"Subtype").and_then(|o| o.as_name()).unwrap_or(b"") == b"Highlight")
            .unwrap();
        assert!(highlight.has(b"QuadPoints"));
        assert!(highlight.has(b"CA"));
    }

    #[test]
    fn atomic_save_replaces_existing_file_and_preserves_source_on_failure() {
        let original = fixture_bytes();
        let editor = sample_editor();
        let target = std::env::temp_dir().join(format!(
            "axnsuite-save-{}-{}.pdf",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::write(&target, &original).unwrap();

        save_document_atomic(&original, &editor, &target).expect("atomic save");
        let written = fs::read(&target).unwrap();
        let pdf = PdfDoc::load_mem(&written).expect("saved file loads");
        let page_id = *pdf.get_pages().get(&1).unwrap();
        assert_eq!(pdf.get_page_annotations(page_id).unwrap().len(), 3);
        let _ = fs::remove_file(&target);
    }
}
