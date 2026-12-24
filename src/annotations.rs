#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance_to(self, other: Point) -> f32 {
        let dx = self.x - other.x;
        let dy = self.y - other.y;
        (dx * dx + dy * dy).sqrt()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Select,
    Draw,
    Highlight,
    Text,
    Erase,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    #[allow(dead_code)]
    pub fn pdf_components(self) -> [f32; 3] {
        [
            self.r as f32 / 255.0,
            self.g as f32 / 255.0,
            self.b as f32 / 255.0,
        ]
    }
}

pub const PEN_COLORS: [(&str, Rgb); 6] = [
    ("Black", Rgb::new(0, 0, 0)),
    ("Red", Rgb::new(220, 38, 38)),
    ("Blue", Rgb::new(37, 99, 235)),
    ("Green", Rgb::new(22, 163, 74)),
    ("Orange", Rgb::new(234, 88, 12)),
    ("White", Rgb::new(255, 255, 255)),
];

pub const HIGHLIGHT_COLORS: [(&str, Rgb); 5] = [
    ("Yellow", Rgb::new(255, 221, 51)),
    ("Green", Rgb::new(134, 239, 172)),
    ("Cyan", Rgb::new(103, 232, 249)),
    ("Pink", Rgb::new(249, 168, 212)),
    ("Orange", Rgb::new(253, 186, 116)),
];

#[derive(Clone, Copy, Debug)]
pub struct PenStyle {
    pub color: Rgb,
    pub width: f32,
}

impl Default for PenStyle {
    fn default() -> Self {
        Self {
            color: Rgb::new(0, 0, 0),
            width: 2.5,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct HighlightStyle {
    pub color: Rgb,
    pub width: f32,
}

impl Default for HighlightStyle {
    fn default() -> Self {
        Self {
            color: Rgb::new(255, 221, 51),
            width: 16.0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct TextStyle {
    pub color: Rgb,
    pub font_size: f32,
}

impl Default for TextStyle {
    fn default() -> Self {
        Self {
            color: Rgb::new(0, 0, 0),
            font_size: 14.0,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Shape {
    Ink {
        paths: Vec<Vec<Point>>,
        color: Rgb,
        width: f32,
        opacity: f32,
        highlight: bool,
    },
    Text {
        origin: Point,
        text: String,
        color: Rgb,
        font_size: f32,
    },
}

#[derive(Clone, Debug)]
pub struct Annotation {
    pub id: u64,
    pub page: usize,
    pub shape: Shape,
}

impl Annotation {
    pub fn bounds(&self) -> Option<(Point, f32, f32)> {
        match &self.shape {
            Shape::Text {
                origin,
                text,
                font_size,
                ..
            } => {
                let width = estimated_text_width(text, *font_size);
                let height = estimated_text_height(text, *font_size);
                Some((*origin, width, height))
            }
            Shape::Ink { .. } => None,
        }
    }
}

pub fn estimated_text_width(text: &str, font_size: f32) -> f32 {
    let longest = text
        .split('\n')
        .map(|line| line.chars().count())
        .max()
        .unwrap_or(0) as f32;
    (longest * font_size * 0.55 + 8.0).max(40.0)
}

pub fn estimated_text_height(text: &str, font_size: f32) -> f32 {
    let lines = text.split('\n').count().max(1) as f32;
    lines * font_size * 1.35 + 6.0
}

#[derive(Clone, Debug)]
pub struct Draft {
    pub annotation: Annotation,
}

#[derive(Clone, Copy, Debug)]
pub struct MovingText {
    pub id: u64,
    pub before: Point,
    pub grab_offset: Point,
    pub moved: bool,
}

#[derive(Clone, Debug)]
pub struct EditingText {
    pub id: u64,
    pub before_text: String,
    pub focus_requested: bool,
}

#[derive(Clone, Debug)]
enum Command {
    Add(Annotation),
    Remove(Annotation),
    Move {
        id: u64,
        before: Point,
        after: Point,
    },
    EditText {
        id: u64,
        before: String,
        after: String,
    },
}

pub struct Editor {
    pub annotations: Vec<Annotation>,
    undo_stack: Vec<Command>,
    redo_stack: Vec<Command>,
    next_id: u64,
    pub draft: Option<Draft>,
    pub moving: Option<MovingText>,
    pub editing_text: Option<EditingText>,
    pub selected_id: Option<u64>,
    pub dirty: bool,
}

impl Editor {
    pub fn new() -> Self {
        Self {
            annotations: Vec::new(),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            next_id: 1,
            draft: None,
            moving: None,
            editing_text: None,
            selected_id: None,
            dirty: false,
        }
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) {
        if let Some(cmd) = self.undo_stack.pop() {
            self.apply_inverse(&cmd);
            self.redo_stack.push(cmd);
            self.dirty = true;
        }
    }

    pub fn redo(&mut self) {
        if let Some(cmd) = self.redo_stack.pop() {
            self.apply_forward(&cmd);
            self.undo_stack.push(cmd);
            self.dirty = true;
        }
    }

    fn apply_inverse(&mut self, cmd: &Command) {
        match cmd {
            Command::Add(ann) => self.remove_by_id(ann.id),
            Command::Remove(ann) => {
                if !self.annotations.iter().any(|a| a.id == ann.id) {
                    self.annotations.push(ann.clone());
                }
            }
            Command::Move { id, before, .. } => self.set_text_origin(*id, *before),
            Command::EditText { id, before, .. } => self.set_text_content(*id, before.clone()),
        }
    }

    fn apply_forward(&mut self, cmd: &Command) {
        match cmd {
            Command::Add(ann) => {
                if !self.annotations.iter().any(|a| a.id == ann.id) {
                    self.annotations.push(ann.clone());
                }
            }
            Command::Remove(ann) => self.remove_by_id(ann.id),
            Command::Move { id, after, .. } => self.set_text_origin(*id, *after),
            Command::EditText { id, after, .. } => self.set_text_content(*id, after.clone()),
        }
    }

    fn remove_by_id(&mut self, id: u64) {
        self.annotations.retain(|a| a.id != id);
    }

    fn set_text_origin(&mut self, id: u64, origin: Point) {
        if let Some(ann) = self.annotations.iter_mut().find(|a| a.id == id) {
            if let Shape::Text { origin: target, .. } = &mut ann.shape {
                *target = origin;
            }
        }
    }

    fn set_text_content(&mut self, id: u64, text: String) {
        if let Some(ann) = self.annotations.iter_mut().find(|a| a.id == id) {
            if let Shape::Text { text: target, .. } = &mut ann.shape {
                *target = text;
            }
        }
    }

    pub fn begin_ink(&mut self, page: usize, start: Point, pen: &PenStyle, highlight: Option<&HighlightStyle>) {
        let id = self.next_id;
        self.next_id += 1;
        let shape = match highlight {
            Some(style) => Shape::Ink {
                paths: vec![vec![start]],
                color: style.color,
                width: style.width,
                opacity: 0.35,
                highlight: true,
            },
            None => Shape::Ink {
                paths: vec![vec![start]],
                color: pen.color,
                width: pen.width,
                opacity: 1.0,
                highlight: false,
            },
        };
        self.draft = Some(Draft {
            annotation: Annotation { id, page, shape },
        });
    }

    pub fn extend_draft(&mut self, point: Point, snap_horizontal: bool) {
        let Some(draft) = self.draft.as_mut() else {
            return;
        };
        let Shape::Ink {
            paths,
            highlight,
            ..
        } = &mut draft.annotation.shape
        else {
            return;
        };
        let Some(path) = paths.first_mut() else {
            return;
        };
        if *highlight && snap_horizontal {
            let start = path.first().copied().unwrap_or(point);
            let end = Point::new(point.x, start.y);
            *path = vec![start, end];
            return;
        }
        if let Some(last) = path.last().copied() {
            if last.distance_to(point) < 0.8 {
                return;
            }
        }
        path.push(point);
    }

    pub fn finish_ink(&mut self) -> bool {
        let Some(draft) = self.draft.take() else {
            return false;
        };
        let annotation = draft.annotation;
        let non_empty = match &annotation.shape {
            Shape::Ink { paths, .. } => paths.iter().any(|p| !p.is_empty()),
            _ => false,
        };
        if !non_empty {
            return false;
        }
        self.annotations.push(annotation.clone());
        self.undo_stack.push(Command::Add(annotation));
        self.redo_stack.clear();
        self.dirty = true;
        true
    }

    pub fn create_text(&mut self, page: usize, origin: Point, style: &TextStyle) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        let annotation = Annotation {
            id,
            page,
            shape: Shape::Text {
                origin,
                text: "Text".to_string(),
                color: style.color,
                font_size: style.font_size,
            },
        };
        let before_text = "Text".to_string();
        self.annotations.push(annotation.clone());
        self.undo_stack.push(Command::Add(annotation));
        self.redo_stack.clear();
        self.editing_text = Some(EditingText {
            id,
            before_text,
            focus_requested: false,
        });
        self.selected_id = Some(id);
        self.dirty = true;
        id
    }

    pub fn text_content(&self, id: u64) -> Option<&str> {
        self.annotations.iter().find(|a| a.id == id).and_then(|a| {
            if let Shape::Text { text, .. } = &a.shape {
                Some(text.as_str())
            } else {
                None
            }
        })
    }

    pub fn finish_text_edit(&mut self) {
        let Some(editing) = self.editing_text.take() else {
            return;
        };
        let after = self.text_content(editing.id).unwrap_or("").to_string();
        let before = editing.before_text.clone();
        if after != before {
            self.undo_stack.push(Command::EditText {
                id: editing.id,
                before,
                after,
            });
            self.redo_stack.clear();
            self.dirty = true;
        }
    }

    pub fn start_move_text(&mut self, id: u64, grab: Point) -> bool {
        let Some(ann) = self.annotations.iter().find(|a| a.id == id) else {
            return false;
        };
        let Shape::Text { origin, .. } = ann.shape else {
            return false;
        };
        self.moving = Some(MovingText {
            id,
            before: origin,
            grab_offset: Point::new(grab.x - origin.x, grab.y - origin.y),
            moved: false,
        });
        self.selected_id = Some(id);
        true
    }

    pub fn update_move_text(&mut self, pointer_page: Point) {
        let Some(moving) = self.moving else {
            return;
        };
        let origin = Point::new(
            pointer_page.x - moving.grab_offset.x,
            pointer_page.y - moving.grab_offset.y,
        );
        if let Some(ann) = self.annotations.iter_mut().find(|a| a.id == moving.id) {
            if let Shape::Text { origin: target, .. } = &mut ann.shape {
                if (target.x - origin.x).abs() > 0.001 || (target.y - origin.y).abs() > 0.001 {
                    *target = origin;
                    if let Some(m) = self.moving.as_mut() {
                        m.moved = true;
                    }
                }
            }
        }
    }

    pub fn finish_move_text(&mut self) {
        let Some(moving) = self.moving.take() else {
            return;
        };
        if !moving.moved {
            return;
        }
        let after = self.annotations.iter().find(|a| a.id == moving.id).and_then(|a| {
            if let Shape::Text { origin, .. } = &a.shape {
                Some(*origin)
            } else {
                None
            }
        });
        if let Some(after) = after {
            if (after.x - moving.before.x).abs() > 0.01
                || (after.y - moving.before.y).abs() > 0.01
            {
                self.undo_stack.push(Command::Move {
                    id: moving.id,
                    before: moving.before,
                    after,
                });
                self.redo_stack.clear();
                self.dirty = true;
            }
        }
    }

    pub fn hit_text(&self, page: usize, point: Point, tolerance: f32) -> Option<u64> {
        for ann in self.annotations.iter().rev() {
            if ann.page != page {
                continue;
            }
            if let Shape::Text { origin, .. } = &ann.shape {
                let (origin, width, height) = ann.bounds().unwrap_or((*origin, 0.0, 0.0));
                if point.x >= origin.x - tolerance
                    && point.x <= origin.x + width + tolerance
                    && point.y <= origin.y + tolerance
                    && point.y >= origin.y - height - tolerance
                {
                    return Some(ann.id);
                }
            }
        }
        None
    }

    pub fn erase_at(&mut self, page: usize, point: Point, tolerance: f32) -> bool {
        let mut hit_index = None;
        for (i, ann) in self.annotations.iter().enumerate().rev() {
            if ann.page != page {
                continue;
            }
            let hit = match &ann.shape {
                Shape::Text { .. } => {
                    let (origin, width, height) =
                        ann.bounds().unwrap_or((Point::new(0.0, 0.0), 0.0, 0.0));
                    point.x >= origin.x - tolerance
                        && point.x <= origin.x + width + tolerance
                        && point.y <= origin.y + tolerance
                        && point.y >= origin.y - height - tolerance
                }
                Shape::Ink {
                    paths,
                    width,
                    ..
                } => {
                    let max_dist = *width * 0.5 + tolerance;
                    paths.iter().any(|path| {
                        if path.len() == 1 {
                            path[0].distance_to(point) <= max_dist
                        } else {
                            path.windows(2)
                                .any(|seg| distance_to_segment(point, seg[0], seg[1]) <= max_dist)
                        }
                    })
                }
            };
            if hit {
                hit_index = Some(i);
                break;
            }
        }
        let Some(index) = hit_index else {
            return false;
        };
        let removed = self.annotations.remove(index);
        self.undo_stack.push(Command::Remove(removed));
        self.redo_stack.clear();
        self.dirty = true;
        true
    }
}

fn distance_to_segment(p: Point, a: Point, b: Point) -> f32 {
    let abx = b.x - a.x;
    let aby = b.y - a.y;
    let len_sq = abx * abx + aby * aby;
    if len_sq < 1.0e-9 {
        return p.distance_to(a);
    }
    let t = (((p.x - a.x) * abx + (p.y - a.y) * aby) / len_sq).clamp(0.0, 1.0);
    let proj = Point::new(a.x + t * abx, a.y + t * aby);
    p.distance_to(proj)
}

pub fn smooth_path(points: &[Point]) -> Vec<Point> {
    if points.len() <= 2 {
        return points.to_vec();
    }
    let mut out = Vec::with_capacity(points.len());
    out.push(points[0]);
    for i in 1..points.len() - 1 {
        let prev = points[i - 1];
        let cur = points[i];
        let next = points[i + 1];
        out.push(Point::new(
            prev.x * 0.25 + cur.x * 0.5 + next.x * 0.25,
            prev.y * 0.25 + cur.y * 0.5 + next.y * 0.25,
        ));
    }
    out.push(points[points.len() - 1]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ink_undo_redo_roundtrip() {
        let mut editor = Editor::new();
        editor.begin_ink(0, Point::new(10.0, 10.0), &PenStyle::default(), None);
        editor.extend_draft(Point::new(40.0, 40.0), false);
        editor.extend_draft(Point::new(80.0, 20.0), false);
        assert!(editor.finish_ink());
        assert_eq!(editor.annotations.len(), 1);
        assert!(editor.can_undo());

        editor.undo();
        assert!(editor.annotations.is_empty());
        assert!(editor.can_redo());

        editor.redo();
        assert_eq!(editor.annotations.len(), 1);
    }

    #[test]
    fn erase_hits_ink_and_undo_restores_it() {
        let mut editor = Editor::new();
        editor.begin_ink(0, Point::new(0.0, 0.0), &PenStyle::default(), None);
        editor.extend_draft(Point::new(100.0, 0.0), false);
        editor.finish_ink();

        assert!(!editor.erase_at(0, Point::new(50.0, 30.0), 4.0));
        assert!(editor.erase_at(0, Point::new(50.0, 1.0), 4.0));
        assert!(editor.annotations.is_empty());

        editor.undo();
        assert_eq!(editor.annotations.len(), 1);
    }

    #[test]
    fn text_move_and_edit_are_undoable() {
        let mut editor = Editor::new();
        let id = editor.create_text(0, Point::new(100.0, 200.0), &TextStyle::default());
        let before = editor.text_content(id).unwrap().to_string();
        if let Some(Shape::Text { text, .. }) = editor
            .annotations
            .iter_mut()
            .find(|a| a.id == id)
            .map(|a| &mut a.shape)
        {
            *text = "Updated".to_string();
        }
        editor.finish_text_edit();
        assert_eq!(editor.text_content(id), Some("Updated"));
        editor.undo();
        assert_eq!(editor.text_content(id), Some(before.as_str()));
        editor.redo();
        assert_eq!(editor.text_content(id), Some("Updated"));

        assert!(editor.start_move_text(id, Point::new(105.0, 195.0)));
        editor.update_move_text(Point::new(205.0, 295.0));
        editor.finish_move_text();
        let origin = match &editor.annotations[0].shape {
            Shape::Text { origin, .. } => *origin,
            _ => panic!("expected text"),
        };
        assert!((origin.x - 200.0).abs() < 0.1 && (origin.y - 300.0).abs() < 0.1);
        editor.undo();
        let origin = match &editor.annotations[0].shape {
            Shape::Text { origin, .. } => *origin,
            _ => panic!("expected text"),
        };
        assert!((origin.x - 100.0).abs() < 0.1 && (origin.y - 200.0).abs() < 0.1);
    }

    #[test]
    fn highlight_shift_snaps_horizontal() {
        let mut editor = Editor::new();
        editor.begin_ink(
            0,
            Point::new(0.0, 50.0),
            &PenStyle::default(),
            Some(&HighlightStyle::default()),
        );
        editor.extend_draft(Point::new(80.0, 120.0), true);
        let Shape::Ink { paths, .. } = &editor.draft.as_ref().unwrap().annotation.shape else {
            panic!("expected ink");
        };
        assert_eq!(paths[0].len(), 2);
        assert!((paths[0][1].y - 50.0).abs() < 0.001);
    }

    #[test]
    fn text_hit_testing_respects_bounds() {
        let mut editor = Editor::new();
        let id = editor.create_text(0, Point::new(10.0, 100.0), &TextStyle::default());
        assert_eq!(editor.hit_text(0, Point::new(20.0, 90.0), 2.0), Some(id));
        assert_eq!(editor.hit_text(0, Point::new(400.0, 90.0), 2.0), None);
        assert_eq!(editor.hit_text(1, Point::new(20.0, 90.0), 2.0), None);
    }
}
