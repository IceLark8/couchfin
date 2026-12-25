//! A bottom sheet of columns, each a list with one chosen row.
//! The player and the library screens share it.
use crate::input::Key;
use crate::ui::*;
use egui::{pos2, vec2};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Audio,
    Subs,
    Output,
    SubStyle,
    Speed,
    Picture,
    Quality,
    Version,
    Chapters,
    Sort,
    Show,
    Genre,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub id: String,
    pub label: String,
    pub lang: String,
}
impl Row {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> Self {
        Self { id: id.into(), label: label.into(), lang: String::new() }
    }
}
pub struct Col {
    pub kind: Kind,
    pub title: &'static str,
    pub width: f32,
    pub rows: Vec<Row>,
    pub chosen: Option<usize>,
    pub at: usize,
}
impl Col {
    pub fn new(kind: Kind, title: &'static str, width: f32, rows: Vec<Row>, chosen: Option<usize>) -> Self {
        Self { kind, title, width, rows, chosen, at: chosen.unwrap_or(0) }
    }
}
pub struct Sheet {
    pub cols: Vec<Col>,
    pub col: usize,
    /// Tells this sheet's scrolling from the one before.
    id: u64,
}
impl Sheet {
    pub fn new(cols: Vec<Col>) -> Self {
        Self { cols, col: 0, id: next_id() }
    }
    /// Move to a row the mouse is over.
    pub fn point(&mut self, col: usize, row: usize) -> bool {
        let ok = self.cols.get(col).is_some_and(|c| row < c.rows.len());
        if ok {
            self.col = col;
            self.cols[col].at = row;
        }
        ok
    }
    /// Moves around; returns the column and row that A was pressed on.
    pub fn key(&mut self, k: Key) -> Option<(Kind, usize)> {
        let last = self.cols.len().checked_sub(1)?;
        match k {
            Key::Left => self.col = self.col.saturating_sub(1),
            Key::Right => self.col = (self.col + 1).min(last),
            _ => {}
        }
        let c = &mut self.cols[self.col];
        match k {
            Key::Up => c.at = c.at.saturating_sub(1),
            Key::Down => c.at = (c.at + 1).min(c.rows.len().saturating_sub(1)),
            Key::A if c.at < c.rows.len() => return Some((c.kind, c.at)),
            _ => {}
        }
        None
    }
    pub fn draw(&self, ui: &mut Ui) {
        ui.cover(Some(Key::B));
        let top = ui.h - 600.0;
        // A click beside the rows does nothing; one above the sheet closes it.
        ui.spot(rect(0.0, top - 50.0, ui.w, 650.0), Spot::Nothing);
        let mut x = MARGIN;
        for (n, c) in self.cols.iter().enumerate() {
            ui.text(pos2(x + 24.0, top), 0.0, c.title, 32.0, Heavy, if self.col == n { ink() } else { dim() });
            let view = rect(x - 12.0, top + 60.0, c.width + 24.0, 446.0);
            let max = c.rows.len() as f32 * 62.0 + 10.0 - view.height();
            let scroll = ui.scroll(("sheet", self.id, n), (c.at as f32 - 4.0).max(0.0) * 62.0, max, 18.0, view, 124.0);
            ui.clip(view, |ui| {
                for (i, l) in c.rows.iter().enumerate() {
                    let r = rect(x, top + 68.0 + i as f32 * 62.0 - scroll, c.width, 56.0);
                    if r.bottom() < view.top() || r.top() > view.bottom() {
                        continue;
                    }
                    ui.spot(r.expand(3.0), Spot::Sheet(n, i));
                    let on = ui.ease(("sheet-row", c.title, i), (self.col == n && c.at == i) as u8 as f32, 24.0);
                    ui.fill(r, 10.0, alpha(ink(), on));
                    let fg = ink().lerp_to_gamma(paper(), on);
                    if c.chosen == Some(i) {
                        ui.icon(Icon::Check, r.left_center() + vec2(32.0, 0.0), 24.0, fg);
                    }
                    ui.text_max(pos2(r.left() + 62.0, r.top() + 12.0), 0.0, &l.label, 26.0, Semi, fg, c.width - 78.0);
                }
            });
            x += c.width + 24.0;
        }
        ui.hints(&[(Glyph::A, "Choose"), (Glyph::B, "Close")]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn keys_stay_inside() {
        let mut s = Sheet::new(vec![
            Col::new(Kind::Speed, "Speed", 200.0, vec![Row::new("1", "1x"), Row::new("2", "2x")], Some(1)),
            Col::new(Kind::Chapters, "Chapters", 200.0, vec![], None),
        ]);
        s.key(Key::Down);
        assert_eq!(s.key(Key::A), Some((Kind::Speed, 1)));
        s.key(Key::Right);
        s.key(Key::Right);
        s.key(Key::Down);
        assert_eq!(s.key(Key::A), None);
        assert_eq!(Sheet::new(vec![]).key(Key::A), None);
    }
}
