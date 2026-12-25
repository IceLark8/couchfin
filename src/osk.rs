//! On-screen keyboard, Latin and Ukrainian.
use crate::input::{In, Key};
use crate::ui::*;
use egui::{pos2, vec2};

const LATIN: [&str; 4] = ["1234567890", "qwertyuiop", "asdfghjkl-", "zxcvbnm.:/"];
const UKR: [&str; 4] = ["1234567890'", "йцукенгшщзх", "фівапролджє", "ячсмитьбюїґ"];
const SYMBOLS: [&str; 4] = ["1234567890", "!@#$%^&*()", "-_=+[]{}\\|", ";:'\",.<>/?"];
const LAST: [&str; 5] = ["Shift", "", "Space", "Delete", "Done"];

#[derive(PartialEq)]
pub enum OskEvent {
    None,
    Changed,
    Done,
    Cancel,
    /// Moved off an edge; the screen decides where focus goes.
    Leave(Key),
}
#[derive(Default)]
pub struct Osk {
    pub text: String,
    pub secret: bool,
    layout: usize,
    shift: bool,
    row: usize,
    col: usize,
}
impl Osk {
    pub fn new(text: &str, secret: bool) -> Self {
        Self { text: text.into(), secret, row: 1, ..Default::default() }
    }
    fn rows(&self) -> [&'static str; 4] {
        [LATIN, UKR, SYMBOLS][self.layout]
    }
    fn len(&self, row: usize) -> usize {
        self.rows().get(row).map_or(LAST.len(), |r| r.chars().count())
    }
    fn type_str(&mut self, s: &str) -> OskEvent {
        if self.text.chars().count() < 200 {
            self.text.push_str(s);
        }
        OskEvent::Changed
    }
    fn erase(&mut self) -> OskEvent {
        if self.text.pop().is_some() { OskEvent::Changed } else { OskEvent::None }
    }
    fn go(&mut self, row: usize) {
        // Keep the horizontal position when rows have a different number of keys.
        let (a, b) = (self.len(self.row) as f32, self.len(row) as f32);
        self.col = (((self.col as f32 + 0.5) / a * b) as usize).min(self.len(row) - 1);
        self.row = row;
    }
    pub fn input(&mut self, i: &In) -> OskEvent {
        match i {
            In::Text(s) => self.type_str(s),
            In::Erase | In::Key(Key::X, _) => self.erase(),
            In::Key(Key::Y, _) => self.type_str(" "),
            In::Key(Key::B, _) => OskEvent::Cancel,
            In::Key(Key::Start, _) => OskEvent::Done,
            In::Key(Key::LT, _) => {
                self.shift = !self.shift;
                OskEvent::None
            }
            In::Key(Key::Up, _) if self.row > 0 => {
                self.go(self.row - 1);
                OskEvent::None
            }
            In::Key(Key::Down, _) if self.row < 4 => {
                self.go(self.row + 1);
                OskEvent::None
            }
            In::Key(Key::Left, _) if self.col > 0 => {
                self.col -= 1;
                OskEvent::None
            }
            In::Key(Key::Right, _) if self.col + 1 < self.len(self.row) => {
                self.col += 1;
                OskEvent::None
            }
            In::Key(k @ (Key::Up | Key::Down | Key::Left | Key::Right), _) => OskEvent::Leave(*k),
            In::Key(Key::A, _) if self.row < 4 => {
                let c = self.rows()[self.row].chars().nth(self.col).unwrap_or(' ');
                let s = if self.shift { c.to_uppercase().to_string() } else { c.to_string() };
                self.shift = false;
                self.type_str(&s)
            }
            In::Key(Key::A, _) => match self.col {
                0 => {
                    self.shift = !self.shift;
                    OskEvent::None
                }
                1 => {
                    self.layout = (self.layout + 1) % 3;
                    OskEvent::None
                }
                2 => self.type_str(" "),
                3 => self.erase(),
                _ => OskEvent::Done,
            },
            _ => OskEvent::None,
        }
    }
    /// Move to a key the mouse is over.
    pub fn point(&mut self, row: usize, col: usize) -> bool {
        let ok = row < 5 && col < self.len(row);
        if ok {
            (self.row, self.col) = (row, col);
        }
        ok
    }
    pub fn draw(&self, ui: &mut Ui, x: f32, y: f32, w: f32, active: bool, placeholder: &str) {
        let field = rect(x, y, w, 76.0);
        ui.fill(field, 10.0, tint(26));
        let shown = if self.secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() };
        let ty = y + 20.0;
        if shown.is_empty() {
            ui.text(pos2(x + 24.0, ty), 0.0, placeholder, 30.0, Regular, faint());
        } else {
            // Long addresses scroll so the end being typed stays visible.
            let tw = ui.layout(&shown, 30.0, Semi, ink(), f32::INFINITY, 1).size().x;
            let off = (tw - (w - 60.0)).max(0.0);
            ui.clip(field.shrink2(vec2(20.0, 0.0)), |ui| {
                ui.text(pos2(x + 24.0 - off, ty), 0.0, &shown, 30.0, Semi, ink());
                ui.fill(rect(x + 28.0 - off + tw, y + 18.0, 3.0, 40.0), 1.0, ACCENT);
            });
        }
        let next = ["УКР", "#+=", "ABC"][self.layout];
        for r in 0..5 {
            let n = self.len(r);
            let gap = 8.0;
            let kw = (w - gap * (n as f32 - 1.0)) / n as f32;
            for c in 0..n {
                let on = active && self.row == r && self.col == c;
                let t = ui.ease(("osk", self.layout, r, c), on as u8 as f32, 26.0);
                let k = rect(x + c as f32 * (kw + gap), y + 96.0 + r as f32 * 72.0, kw, 64.0);
                ui.spot(k.expand(gap / 2.0), Spot::Osk(r, c));
                let lit = r == 4 && c == 0 && self.shift;
                ui.fill(k.expand(t * 3.0), 9.0, tint(if lit { 90 } else { 26 }).lerp_to_gamma(ink(), t));
                let fg = ink().lerp_to_gamma(paper(), t);
                let (label, size) = if r < 4 {
                    let ch = self.rows()[r].chars().nth(c).unwrap();
                    (if self.shift { ch.to_uppercase().to_string() } else { ch.to_string() }, 30.0)
                } else {
                    (if c == 1 { next } else { LAST[c] }.to_string(), 23.0)
                };
                ui.text(pos2(k.center().x, k.center().y - size * 0.6), 0.5, &label, size, Semi, fg);
            }
        }
    }
    pub const HEIGHT: f32 = 96.0 + 5.0 * 72.0;
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn types_with_controller_only() {
        let mut o = Osk::new("", false);
        o.input(&In::Key(Key::A, 0)); // q
        o.input(&In::Key(Key::Right, 0));
        o.input(&In::Key(Key::LT, 0));
        o.input(&In::Key(Key::A, 0)); // W, then shift releases
        o.input(&In::Key(Key::A, 0));
        assert_eq!(o.text, "qWw");
        o.input(&In::Key(Key::X, 0));
        assert_eq!(o.text, "qW");
    }
    #[test]
    fn rows_of_different_length_never_go_out_of_range() {
        let mut o = Osk::new("", false);
        for l in 0..3 {
            o.layout = l;
            o.row = 0;
            o.col = o.len(0) - 1;
            for _ in 0..6 {
                assert!(o.col < o.len(o.row));
                o.input(&In::Key(Key::Down, 0));
            }
            assert!(o.col < o.len(o.row));
        }
    }
}
