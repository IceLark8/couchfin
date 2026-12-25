//! Drawing helpers on top of egui's painter. The canvas is always 1080 points
//! high, so sizes below read as pixels on a 1080p TV and scale up on 4K.
use crate::api::Api;
use crate::input::{Drag, In, Key, Mouse};
use crate::load::mark_dirty;
use egui::epaint::{Mesh, PathShape, RectShape, StrokeKind, Vertex};
use egui::text::{LayoutJob, TextFormat};
use egui::*;
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};

pub const BG: Color32 = Color32::from_rgb(11, 11, 15);
pub const PANEL: Color32 = Color32::from_rgb(30, 30, 37);
pub const ACCENT: Color32 = Color32::from_rgb(232, 62, 66);
pub const WHITE: Color32 = Color32::WHITE;
pub const DIM: Color32 = Color32::from_rgb(178, 178, 188);
pub const FAINT: Color32 = Color32::from_rgb(122, 122, 134);
pub const MARGIN: f32 = 96.0;

static LIGHT: AtomicBool = AtomicBool::new(false);
/// The player always uses dark, because it draws over video.
pub fn set_light(on: bool) {
    LIGHT.store(on, Ordering::Relaxed);
}
pub fn is_light() -> bool {
    LIGHT.load(Ordering::Relaxed)
}
static MAX_SIDE: AtomicU32 = AtomicU32::new(4096);
/// What the graphics driver allows. Larger pictures would end the app.
pub fn set_max_side(px: u32) {
    MAX_SIDE.store(px.clamp(1024, 8192), Ordering::Relaxed);
}
pub fn max_side() -> u32 {
    MAX_SIDE.load(Ordering::Relaxed)
}
/// Pictures come from outside, so their claimed size is checked before any
/// memory is set aside for them.
fn decode(b: &[u8]) -> Option<ColorImage> {
    let mut r = image::ImageReader::new(std::io::Cursor::new(b)).with_guessed_format().ok()?;
    let mut l = image::Limits::default();
    (l.max_image_width, l.max_image_height) = (Some(max_side()), Some(max_side()));
    l.max_alloc = Some(256 << 20);
    r.limits(l);
    // A decoder's bug must not take the worker thread with it.
    let i = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| r.decode())).ok()?.ok()?;
    let i = i.to_rgba8();
    let fits = i.width() > 0 && i.height() > 0 && i.width().max(i.height()) <= max_side();
    fits.then(|| ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()))
}
fn pick(dark: Color32, light: Color32) -> Color32 {
    if is_light() { light } else { dark }
}
/// Page background. The constants above are for things drawn over pictures.
pub fn paper() -> Color32 {
    pick(BG, Color32::from_rgb(244, 244, 247))
}
/// Main text, and the fill of whatever has focus.
pub fn ink() -> Color32 {
    pick(WHITE, Color32::from_rgb(20, 20, 26))
}
pub fn dim() -> Color32 {
    pick(DIM, Color32::from_rgb(76, 76, 88))
}
pub fn faint() -> Color32 {
    pick(FAINT, Color32::from_rgb(108, 108, 120))
}
pub fn panel() -> Color32 {
    pick(PANEL, Color32::from_rgb(226, 226, 232))
}
/// A light wash over the page, for buttons and fields.
pub fn tint(a: u8) -> Color32 {
    if is_light() { Color32::from_black_alpha((a as f32 * 0.7) as u8) } else { Color32::from_white_alpha(a) }
}


#[derive(Clone, Copy, PartialEq)]
pub enum Weight {
    Regular,
    Semi,
    Heavy,
}
pub use Weight::*;

#[derive(Clone, Copy, PartialEq)]
pub enum Pad {
    Xbox,
    PlayStation,
    Keyboard,
}
/// Things on screen that the mouse can point at, noted down while drawing.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Spot {
    /// The same as pressing this key.
    Key(Key),
    /// Stops clicks from reaching what is behind.
    Nothing,
    Nav(usize),
    Row(usize),
    /// Row and place in a home row.
    Card(usize, usize),
    Cell(usize),
    Osk(usize, usize),
    Sheet(usize, usize),
    Btn(usize),
    Season(usize),
    Episode(usize),
    Similar(usize),
    /// Moves a scrolling row by so many points.
    Slide(u64, f32),
    Bar,
    Skip,
    Film,
    Leave,
}
/// A number no one else has, for telling scroll positions apart.
pub fn next_id() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Glyph {
    A,
    B,
    X,
    Y,
    Shoulders,
    Start,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Play,
    Pause,
    Back10,
    Fwd10,
    Next,
    Episodes,
    Captions,
    Plus,
    Check,
    Eye,
    Search,
    Restart,
    User,
    Options,
}

enum Slot {
    Loading,
    Ready { tex: TextureHandle, bytes: usize, born: f64, used: u64 },
    Failed(f64),
}
type Queue = Arc<(Mutex<Vec<(String, Api)>>, Condvar)>;

/// Network images: decoded on worker threads, newest request first.
pub struct Images {
    slots: HashMap<String, Slot>,
    queue: Queue,
    rx: mpsc::Receiver<(String, Option<ColorImage>)>,
}
impl Images {
    fn new() -> Self {
        let queue: Queue = Default::default();
        let (tx, rx) = mpsc::channel();
        for _ in 0..4 {
            let (q, tx) = (queue.clone(), tx.clone());
            std::thread::spawn(move || {
                loop {
                    let (url, api) = {
                        let mut g = q.0.lock().unwrap();
                        loop {
                            match g.pop() {
                                Some(j) => break j,
                                None => g = q.1.wait(g).unwrap(),
                            }
                        }
                    };
                    let img = api.bytes(&url).ok().and_then(|b| decode(&b));
                    if tx.send((url, img)).is_err() {
                        return;
                    }
                    mark_dirty();
                }
            });
        }
        Self { slots: HashMap::new(), queue, rx }
    }
    fn collect(&mut self, ctx: &Context, now: f64, frame: u64) {
        while let Ok((url, img)) = self.rx.try_recv() {
            let slot = match img {
                Some(i) => Slot::Ready {
                    // Smaller copies for scaling add a third.
                    bytes: i.pixels().len() * 4 * 4 / 3,
                    tex: ctx.load_texture("net", i, TextureOptions::LINEAR.with_mipmap_mode(Some(TextureFilter::Linear))),
                    born: now,
                    used: frame,
                },
                None => Slot::Failed(now),
            };
            self.slots.insert(url, slot);
        }
        const KEEP: usize = 260;
        const KEEP_BYTES: usize = 600 << 20;
        let mut ages: Vec<(u64, usize)> = self
            .slots
            .values()
            .filter_map(|s| if let Slot::Ready { used, bytes, .. } = s { Some((*used, *bytes)) } else { None })
            .collect();
        if ages.len() > KEEP || ages.iter().map(|a| a.1).sum::<usize>() > KEEP_BYTES {
            // Keep the latest three quarters of what is allowed.
            ages.sort_unstable_by(|a, b| b.cmp(a));
            let mut sum = 0;
            let cut = ages.iter().take(KEEP * 3 / 4).take_while(|a| {
                sum += a.1;
                sum <= KEEP_BYTES * 3 / 4
            });
            // What was on screen a moment ago always stays.
            let cut = cut.last().map_or(frame, |a| a.0).min(frame.saturating_sub(2));
            self.slots.retain(|_, s| !matches!(s, Slot::Ready { used, .. } if *used < cut));
        }
    }
    fn get(&mut self, api: &Api, url: &str, now: f64, frame: u64) -> Option<(TextureId, Vec2, f64)> {
        match self.slots.get_mut(url) {
            Some(Slot::Ready { tex, born, used, .. }) => {
                *used = frame;
                return Some((tex.id(), tex.resolution_vec2(), *born));
            }
            Some(Slot::Loading) => return None,
            Some(Slot::Failed(t)) if now - *t < 20.0 => return None,
            _ => {}
        }
        self.slots.insert(url.into(), Slot::Loading);
        self.queue.0.lock().unwrap().push((url.into(), api.clone()));
        self.queue.1.notify_one();
        None
    }
}

#[derive(Default)]
struct Backdrop {
    cur: Option<String>,
    prev: Option<String>,
    want: Option<String>,
    since: f64,
    fade: f32,
}

pub struct Ui {
    pub ctx: Context,
    pub p: Painter,
    pub w: f32,
    pub h: f32,
    pub ppp: f32,
    pub dt: f32,
    pub now: f64,
    pub pad: Pad,
    /// Set while something is still moving, so the main loop keeps drawing.
    pub moving: bool,
    pub api: Option<Api>,
    frame: u64,
    anims: HashMap<u64, (f32, u64)>,
    images: Images,
    back: Backdrop,
    /// The mouse was used last, not the controller or keyboard.
    pub mouse: bool,
    pub pointer: Pos2,
    pub over: Option<Spot>,
    moved: f64,
    /// Where the mouse was when it was put aside, so that a nudge does not count.
    rest: Option<Pos2>,
    drag: Option<Rect>,
    wheel: Vec2,
    spots: Vec<(Rect, Spot)>,
    /// Where each list is scrolled to, and how far it goes.
    scrolls: HashMap<u64, (f32, f32)>,
}

fn key(k: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    k.hash(&mut h);
    h.finish()
}
pub fn alpha(c: Color32, a: f32) -> Color32 {
    c.gamma_multiply(a.clamp(0.0, 1.0))
}
pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect::from_min_size(pos2(x, y), vec2(w, h))
}

impl Ui {
    pub fn new() -> Self {
        let ctx = Context::default();
        let mut f = FontDefinitions::default();
        for (n, b) in [
            ("regular", &include_bytes!("../assets/Inter-Regular.otf")[..]),
            ("semi", include_bytes!("../assets/Inter-SemiBold.otf")),
            ("heavy", include_bytes!("../assets/Inter-ExtraBold.otf")),
        ] {
            f.font_data.insert(n.into(), Arc::new(FontData::from_static(b)));
            // egui's own fonts stay behind as fallback for symbols and emoji.
            let mut chain = vec![n.to_string()];
            chain.extend(f.families[&FontFamily::Proportional].iter().filter(|x| *x != "regular").cloned());
            f.families.insert(FontFamily::Name(n.into()), chain);
        }
        ctx.set_fonts(f);
        let p = Painter::new(ctx.clone(), LayerId::background(), Rect::EVERYTHING);
        Self {
            ctx,
            p,
            w: 1920.0,
            h: 1080.0,
            ppp: 1.0,
            dt: 0.0,
            now: 0.0,
            pad: Pad::Xbox,
            moving: false,
            api: None,
            frame: 0,
            anims: HashMap::new(),
            images: Images::new(),
            back: Backdrop::default(),
            mouse: false,
            pointer: Pos2::ZERO,
            over: None,
            moved: f64::MIN,
            rest: None,
            drag: None,
            wheel: Vec2::ZERO,
            spots: vec![],
            scrolls: HashMap::new(),
        }
    }

    // ---- mouse ----
    /// Something to point at. Later ones lie on top of earlier ones.
    pub fn spot(&mut self, r: Rect, s: Spot) {
        let r = r.intersect(self.p.clip_rect());
        if r.is_positive() && self.p.opacity() > 0.5 {
            self.spots.push((r, s));
        }
    }
    /// A window opens over everything drawn so far; `outside` is what a click
    /// beside it does.
    pub fn cover(&mut self, outside: Option<Key>) {
        self.spots.clear();
        self.spot(rect(0.0, 0.0, self.w, self.h), outside.map_or(Spot::Nothing, Spot::Key));
    }
    fn hit(&self) -> Option<(Rect, Spot)> {
        self.spots.iter().rev().find(|s| s.0.contains(self.pointer)).copied()
    }
    /// Turns mouse events into inputs, using what was on screen last. `px` is
    /// pixels per window unit. True when full screen should be switched.
    pub fn mouse_input(&mut self, raw: Vec<Mouse>, out: &mut Vec<In>, px: f32, now: f64) -> bool {
        if out.iter().any(|i| matches!(i, In::Key(..))) {
            self.mouse = false;
            self.over = None;
            self.rest = Some(self.pointer);
        }
        let mut full = false;
        for m in raw {
            if !matches!(m, Mouse::Move(..)) {
                (self.mouse, self.moved) = (true, now);
            }
            match m {
                Mouse::Move(x, y) => {
                    self.pointer = pos2(x as f32, y as f32) * px / self.ppp;
                    // The first position is only where the mouse has been lying.
                    let from = *self.rest.get_or_insert(self.pointer);
                    if !self.mouse && from.distance(self.pointer) < 8.0 {
                        continue;
                    }
                    (self.mouse, self.moved) = (true, now);
                    out.push(In::Moved);
                    if let Some(r) = self.drag {
                        out.push(In::Bar(Drag::Move, self.along(r)));
                    }
                }
                Mouse::Down(twice) => match self.hit() {
                    Some((_, Spot::Key(k))) => out.push(In::Key(k, 0)),
                    Some((_, Spot::Nothing)) | None => {}
                    Some((_, Spot::Slide(id, by))) => {
                        if let Some(s) = self.scrolls.get_mut(&id) {
                            s.0 = (s.0 + by).clamp(0.0, s.1);
                        }
                        mark_dirty();
                    }
                    Some((r, Spot::Bar)) => {
                        self.drag = Some(r);
                        out.push(In::Bar(Drag::Start, self.along(r)));
                    }
                    Some((_, s)) => {
                        full ^= twice && s == Spot::Film;
                        out.push(In::Click(s));
                    }
                },
                Mouse::Up => {
                    if let Some(r) = self.drag.take() {
                        out.push(In::Bar(Drag::End, self.along(r)));
                    }
                }
                Mouse::Back => out.push(In::Key(Key::B, 0)),
                Mouse::Wheel(x, y) => {
                    self.wheel += vec2(x, y);
                    mark_dirty();
                }
            }
        }
        if self.mouse && self.drag.is_none() {
            // Also when the page moved under a mouse lying still.
            let over = self.hit().map(|h| h.1);
            if over != self.over {
                self.over = over;
                out.extend(over.map(In::Over));
                mark_dirty();
            }
        }
        full
    }
    fn along(&self, r: Rect) -> f32 {
        ((self.pointer.x - r.left()) / r.width()).clamp(0.0, 1.0)
    }
    /// Whether to show the pointer; over a film it goes away when left alone.
    pub fn pointer_shown(&self, film: bool, now: f64) -> bool {
        self.mouse && (!film || now - self.moved < 3.5)
    }
    /// How far a list is scrolled. Keys keep the chosen place in view, which is
    /// `want`. The mouse only scrolls with its wheel, `step` points at a time:
    /// if pointing at things moved them, the list would run away from it.
    pub fn scroll(&mut self, k: impl Hash, want: f32, max: f32, speed: f32, area: Rect, step: f32) -> f32 {
        let turn = if self.mouse && area.contains(self.pointer) { std::mem::take(&mut self.wheel.y) } else { 0.0 };
        self.scroll_by(key(k), want, max, speed, -turn * step)
    }
    /// The same for a row that goes sideways. Call `arrows` after drawing it.
    pub fn scroll_x(&mut self, k: impl Hash, want: f32, max: f32, speed: f32, area: Rect, step: f32) -> f32 {
        let turn = if self.mouse && area.contains(self.pointer) { std::mem::take(&mut self.wheel.x) } else { 0.0 };
        self.scroll_by(key(k), want, max, speed, turn * step)
    }
    fn scroll_by(&mut self, id: u64, want: f32, max: f32, speed: f32, by: f32) -> f32 {
        let max = max.max(0.0);
        let s = self.scrolls.entry(id).or_insert((want, max));
        *s = if self.mouse { ((s.0 + by).clamp(0.0, max), max) } else { (want, max) };
        let to = s.0;
        self.ease(("scroll", id), to, speed)
    }
    /// Buttons at both ends of a sideways row, while the mouse is on it.
    pub fn arrows(&mut self, k: impl Hash, area: Rect) {
        let id = key(k);
        let Some(&(at, max)) = self.scrolls.get(&id) else { return };
        if !self.mouse || !area.contains(self.pointer) {
            return;
        }
        let page = (self.w - MARGIN * 2.0) * 0.8;
        for (on, x, dir) in [(at > 1.0, MARGIN / 2.0, -1.0), (at < max - 1.0, self.w - MARGIN / 2.0, 1.0)] {
            if !on {
                continue;
            }
            let (c, s) = (pos2(x, area.center().y), Spot::Slide(id, page * dir));
            self.round_button(c, dir, s);
        }
    }
    /// A round button with an arrow pointing left (-1) or right (1).
    fn round_button(&mut self, c: Pos2, dir: f32, s: Spot) {
        let on = self.over == Some(s);
        self.spot(Rect::from_center_size(c, vec2(84.0, 84.0)), s);
        self.p.circle_filled(c, 32.0, if on { ink() } else { panel() });
        let pts = vec![c + vec2(-5.0 * dir, -12.0), c + vec2(7.0 * dir, 0.0), c + vec2(-5.0 * dir, 12.0)];
        self.line(pts, 4.5, if on { paper() } else { ink() });
    }
    /// A way back for the mouse, which has no B button.
    pub fn back_button(&mut self, y: f32, s: Spot) {
        if self.mouse {
            self.round_button(pos2(MARGIN / 2.0, y), -1.0, s);
        }
    }
    /// What a button is called on whatever is in use.
    pub fn name(&self, g: Glyph) -> &'static str {
        match (self.pad, g) {
            (Pad::Keyboard, Glyph::B) => "Esc",
            (Pad::PlayStation, Glyph::B) => "Circle",
            (_, Glyph::B) => "B",
            (Pad::PlayStation, Glyph::X) => "Square",
            (_, Glyph::X) => "X",
            _ => "the button",
        }
    }

    pub fn begin(&mut self, px: (u32, u32), now: f64, dt: f32) {
        // Fit 1920x1080 inside the window; wider windows simply get more room.
        self.ppp = (px.1 as f32 / 1080.0).min(px.0 as f32 / 1920.0).max(0.25);
        (self.w, self.h) = (px.0 as f32 / self.ppp, px.1 as f32 / self.ppp);
        let mut input = RawInput {
            screen_rect: Some(rect(0.0, 0.0, self.w, self.h)),
            time: Some(now),
            max_texture_side: Some(max_side() as usize),
            ..Default::default()
        };
        input.viewports.entry(ViewportId::ROOT).or_default().native_pixels_per_point = Some(self.ppp);
        self.ctx.begin_pass(input);
        (self.now, self.dt, self.moving) = (now, dt, false);
        self.frame += 1;
        self.spots.clear();
        self.p = self.ctx.layer_painter(LayerId::background());
        self.images.collect(&self.ctx, now, self.frame);
        let f = self.frame;
        self.anims.retain(|_, a| a.1 + 120 > f);
    }

    /// A turn of the wheel over nothing that scrolls is forgotten.
    pub fn end(&mut self) {
        self.wheel = Vec2::ZERO;
    }

    /// Move smoothly towards `target`; the first call starts there.
    pub fn ease(&mut self, k: impl Hash, target: f32, speed: f32) -> f32 {
        self.ease_from(k, target, target, speed)
    }
    pub fn ease_from(&mut self, k: impl Hash, start: f32, target: f32, speed: f32) -> f32 {
        let a = self.anims.entry(key(k)).or_insert((start, self.frame));
        a.1 = self.frame;
        a.0 += (target - a.0) * (1.0 - (-self.dt * speed).exp());
        if (target - a.0).abs() < 0.002 * target.abs().max(1.0) {
            a.0 = target;
        } else {
            self.moving = true;
        }
        a.0
    }

    // ---- text ----
    pub fn layout(&self, s: &str, size: f32, w: Weight, c: Color32, width: f32, rows: usize) -> Arc<Galley> {
        let fam = match w {
            Regular => "regular",
            Semi => "semi",
            Heavy => "heavy",
        };
        let mut j = LayoutJob::single_section(
            // Nothing on screen needs more, and endless text would freeze it.
            s.chars().take(4000).collect(),
            TextFormat {
                font_id: FontId::new(size, FontFamily::Name(fam.into())),
                color: c,
                line_height: Some((size * if rows > 1 { 1.38 } else { 1.2 }).round()),
                ..Default::default()
            },
        );
        j.wrap.max_width = width;
        j.wrap.max_rows = rows;
        j.wrap.break_anywhere = rows == 1;
        self.p.layout_job(j)
    }
    /// One line; `align` 0 = left, 0.5 = centre, 1 = right of `at`. Returns its width.
    pub fn text(&self, at: Pos2, align: f32, s: &str, size: f32, w: Weight, c: Color32) -> f32 {
        self.text_max(at, align, s, size, w, c, f32::INFINITY)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn text_max(&self, at: Pos2, align: f32, s: &str, size: f32, w: Weight, c: Color32, max: f32) -> f32 {
        let g = self.layout(s, size, w, c, max, 1);
        let width = g.size().x;
        self.p.galley(at - vec2(width * align, 0.0), g, c);
        width
    }
    #[allow(clippy::too_many_arguments)]
    pub fn para(&self, at: Pos2, s: &str, size: f32, w: Weight, c: Color32, width: f32, rows: usize) -> f32 {
        let g = self.layout(s, size, w, c, width, rows);
        let h = g.size().y;
        self.p.galley(at, g, c);
        h
    }

    // ---- shapes ----
    pub fn fill(&self, r: Rect, radius: f32, c: Color32) {
        self.p.rect_filled(r, radius, c);
    }
    /// Corner colours: top-left, top-right, bottom-left, bottom-right.
    pub fn grad(&self, r: Rect, c: [Color32; 4]) {
        let mut m = Mesh::default();
        for (p, c) in [r.left_top(), r.right_top(), r.left_bottom(), r.right_bottom()].into_iter().zip(c) {
            m.vertices.push(Vertex { pos: p, uv: epaint::WHITE_UV, color: c });
        }
        m.indices = vec![0, 1, 2, 2, 1, 3];
        self.p.add(m);
    }
    pub fn grad_v(&self, r: Rect, top: Color32, bottom: Color32) {
        self.grad(r, [top, top, bottom, bottom]);
    }
    pub fn grad_h(&self, r: Rect, left: Color32, right: Color32) {
        self.grad(r, [left, right, left, right]);
    }
    /// The white focus ring around a card, `t` in 0..=1.
    pub fn ring(&self, r: Rect, radius: f32, t: f32) {
        if t > 0.01 {
            self.p.rect_stroke(r.expand(7.0), radius + 7.0, Stroke::new(4.0, alpha(ink(), t)), StrokeKind::Inside);
        }
    }
    pub fn bar(&self, r: Rect, t: f32) {
        self.fill(r, r.height() / 2.0, tint(80));
        if t > 0.0 {
            let w = (r.width() * t).max(r.height());
            self.fill(Rect::from_min_size(r.min, vec2(w, r.height())), r.height() / 2.0, ACCENT);
        }
    }

    // ---- images ----
    pub fn px(&self, points: f32) -> u32 {
        // Round up to steps so window sizes do not multiply cached variants.
        (((points * self.ppp) / 160.0).ceil() as u32 * 160).min(2560)
    }
    /// Draw a network image cropped to fill `r`. False while it is not there yet.
    pub fn image(&mut self, r: Rect, url: Option<&str>, radius: f32, a: f32) -> bool {
        if !self.p.clip_rect().intersects(r) {
            return false;
        }
        let got = match (&self.api, url) {
            (Some(api), Some(u)) => self.images.get(api, u, self.now, self.frame),
            _ => None,
        };
        let fade = got.map_or(0.0, |g| ((self.now - g.2) / 0.22).clamp(0.0, 1.0) as f32);
        if fade < 1.0 {
            self.fill(r, radius, alpha(panel(), a));
        }
        let Some((id, size, _)) = got else { return false };
        self.moving |= fade < 1.0;
        let (ri, rr) = (size.x / size.y, r.width() / r.height());
        let uv = if ri > rr { vec2(rr / ri, 1.0) } else { vec2(1.0, ri / rr) };
        self.p.add(
            RectShape::filled(r, radius, alpha(WHITE, a * fade))
                .with_texture(id, Rect::from_center_size(pos2(0.5, 0.5), uv)),
        );
        true
    }
    /// One tile out of a sprite sheet; `tile` is in the sheet's own pixels.
    /// Sheets may be cut short, so positions are taken from the real picture size.
    pub fn sprite(&mut self, r: Rect, url: &str, tile: Rect, radius: f32, a: f32) {
        self.fill(r, radius, alpha(panel(), a));
        let Some(api) = &self.api else { return };
        if let Some((id, s, _)) = self.images.get(api, url, self.now, self.frame) {
            let uv = Rect::from_min_max((tile.min.to_vec2() / s).to_pos2(), (tile.max.to_vec2() / s).to_pos2());
            self.p.add(RectShape::filled(r, radius, alpha(WHITE, a)).with_texture(id, uv));
        }
    }
    /// Draw a logo at its own aspect ratio, bottom-left at `at`.
    pub fn logo(&mut self, at: Pos2, max: Vec2, url: Option<&str>) -> bool {
        let (Some(api), Some(u)) = (&self.api, url) else { return false };
        let Some((id, s, _)) = self.images.get(api, u, self.now, self.frame) else { return false };
        let s = s * (max.x / s.x).min(max.y / s.y);
        self.p.image(
            id,
            Rect::from_min_size(at - vec2(0.0, s.y), s),
            Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)),
            WHITE,
        );
        true
    }

    /// Full-screen art that cross-fades once the next picture has loaded.
    pub fn backdrop(&mut self, url: Option<String>, strength: f32) {
        self.fill(rect(0.0, 0.0, self.w, self.h), 0.0, paper());
        if url != self.back.want {
            self.back.want = url;
            self.back.since = self.now;
        }
        // Wait for the focus to settle before downloading full-size art.
        if self.back.want != self.back.cur {
            if self.now - self.back.since > 0.14 {
                let ready = match (&self.api, &self.back.want) {
                    (Some(api), Some(u)) => self.images.get(api, u, self.now, self.frame).is_some(),
                    _ => true,
                };
                if ready {
                    self.back.prev = self.back.cur.take();
                    self.back.cur = self.back.want.clone();
                    self.back.fade = 0.0;
                }
            } else {
                self.moving = true;
            }
        }
        if self.back.fade < 1.0 {
            self.back.fade = (self.back.fade + self.dt / 0.35).min(1.0);
            self.moving = true;
        }
        // Art sits top right and melts into the background, like a streaming app.
        let art = rect(self.w * 0.28, 0.0, self.w * 0.72, self.w * 0.72 * 9.0 / 16.0);
        let f = self.back.fade;
        for (u, a) in [(self.back.prev.clone(), 1.0 - f), (self.back.cur.clone(), f)] {
            let (Some(api), Some(u)) = (&self.api, u) else { continue };
            if a <= 0.0 {
                continue;
            }
            if let Some((id, size, _)) = self.images.get(api, &u, self.now, self.frame) {
                let ri = size.x / size.y / (16.0 / 9.0);
                let uv = if ri > 1.0 { vec2(1.0 / ri, 1.0) } else { vec2(1.0, ri) };
                self.p.image(id, art, Rect::from_center_size(pos2(0.5, 0.5), uv), alpha(WHITE, a * strength));
            }
        }
        let clear = Color32::TRANSPARENT;
        self.grad_h(rect(art.left() - 1.0, 0.0, art.width() * 0.62, art.height()), paper(), clear);
        self.grad_v(rect(art.left() - 1.0, art.height() * 0.35, art.width() + 2.0, art.height() * 0.65 + 1.0), clear, paper());
        self.grad_v(rect(0.0, 0.0, self.w, 170.0), alpha(paper(), 0.75), clear);
    }

    // ---- icons ----
    fn poly(&self, pts: Vec<Pos2>, c: Color32) {
        self.p.add(PathShape::convex_polygon(pts, c, Stroke::NONE));
    }
    fn line(&self, pts: Vec<Pos2>, w: f32, c: Color32) {
        self.p.add(PathShape::line(pts, Stroke::new(w, c)));
    }
    pub fn icon(&self, i: Icon, o: Pos2, s: f32, c: Color32) {
        let at = |x: f32, y: f32| o + vec2(x, y) * s; // icon space is -0.5..0.5
        let w = (s * 0.09).max(2.0);
        let arc = |from: f32, to: f32, r: f32| -> Vec<Pos2> {
            (0..=28)
                .map(|k| (from + (to - from) * k as f32 / 28.0).to_radians())
                .map(|a| at(a.cos() * r, a.sin() * r))
                .collect()
        };
        match i {
            Icon::Play => self.poly(vec![at(-0.32, -0.42), at(0.44, 0.0), at(-0.32, 0.42)], c),
            Icon::Pause => {
                for x in [-0.32, 0.1] {
                    self.fill(Rect::from_min_max(at(x, -0.4), at(x + 0.22, 0.4)), s * 0.05, c);
                }
            }
            Icon::Back10 | Icon::Fwd10 | Icon::Restart => {
                let m = if i == Icon::Fwd10 { -1.0 } else { 1.0 };
                let pts = arc(-65.0, 215.0, 0.44).into_iter().map(|p| pos2(o.x + (p.x - o.x) * m, p.y)).collect();
                self.line(pts, w, c);
                let tip = |x: f32, y: f32| at(x * m, y);
                self.poly(vec![tip(-0.02, -0.40), tip(0.24, -0.62), tip(0.24, -0.18)], c);
                if i != Icon::Restart {
                    self.text(at(0.0, -0.2), 0.5, "10", s * 0.34, Heavy, c);
                }
            }
            Icon::Next => {
                self.poly(vec![at(-0.38, -0.38), at(0.24, 0.0), at(-0.38, 0.38)], c);
                self.fill(Rect::from_min_max(at(0.26, -0.38), at(0.38, 0.38)), 1.0, c);
            }
            Icon::Episodes => {
                self.p.rect_stroke(
                    Rect::from_min_max(at(-0.44, -0.12), at(0.24, 0.40)),
                    s * 0.06,
                    Stroke::new(w, c),
                    StrokeKind::Inside,
                );
                self.line(vec![at(-0.26, -0.26), at(0.36, -0.26), at(0.36, 0.22)], w, c);
                self.line(vec![at(-0.12, -0.42), at(0.48, -0.42), at(0.48, 0.06)], w, c);
            }
            Icon::Captions => {
                self.p.rect_stroke(
                    Rect::from_min_max(at(-0.46, -0.38), at(0.46, 0.32)),
                    s * 0.08,
                    Stroke::new(w, c),
                    StrokeKind::Inside,
                );
                self.line(vec![at(-0.28, 0.12), at(0.06, 0.12)], w, c);
                self.line(vec![at(0.16, 0.12), at(0.28, 0.12)], w, c);
                self.line(vec![at(-0.28, -0.08), at(-0.12, -0.08)], w, c);
                self.line(vec![at(-0.02, -0.08), at(0.28, -0.08)], w, c);
            }
            Icon::Options => {
                for (y, knob) in [(-0.3, 0.18), (0.0, -0.2), (0.3, 0.08)] {
                    self.line(vec![at(-0.44, y), at(0.44, y)], w, c);
                    self.p.circle_filled(at(knob, y), s * 0.12, c);
                }
            }
            Icon::Plus => {
                self.line(vec![at(-0.38, 0.0), at(0.38, 0.0)], w, c);
                self.line(vec![at(0.0, -0.38), at(0.0, 0.38)], w, c);
            }
            Icon::Check => self.line(vec![at(-0.38, 0.02), at(-0.1, 0.3), at(0.4, -0.3)], w * 1.1, c),
            Icon::Eye => {
                let lid = |m: f32| (0..=16).map(|k| k as f32 / 16.0).map(|t| at(t - 0.5, m * 0.3 * (t * std::f32::consts::PI).sin())).collect();
                self.line(lid(1.0), w, c);
                self.line(lid(-1.0), w, c);
                self.p.circle_filled(o, s * 0.13, c);
            }
            Icon::Search => {
                self.p.circle_stroke(at(-0.08, -0.08), s * 0.3, Stroke::new(w, c));
                self.line(vec![at(0.14, 0.14), at(0.42, 0.42)], w, c);
            }
            Icon::User => {
                self.p.circle_filled(at(0.0, -0.2), s * 0.2, c);
                let mut body = arc(180.0, 360.0, 0.38);
                body.iter_mut().for_each(|p| p.y += s * 0.42);
                self.poly(body, c);
            }
        }
    }

    /// Pill button; `t` is how focused it is. Returns its width.
    pub fn button(&self, at: Pos2, icon: Option<Icon>, label: &str, t: f32) -> f32 {
        let fg = ink().lerp_to_gamma(paper(), t);
        let g = self.layout(label, 28.0, Semi, fg, 700.0, 1);
        let pad = 34.0;
        let iw = if icon.is_some() { 44.0 } else { 0.0 };
        let r = Rect::from_min_size(at, vec2(g.size().x + iw + pad * 2.0, 68.0));
        self.fill(r.expand(t * 3.0), 12.0, tint(38).lerp_to_gamma(ink(), t));
        if let Some(i) = icon {
            self.icon(i, pos2(at.x + pad + 13.0, r.center().y), 27.0, fg);
        }
        self.p.galley(pos2(at.x + pad + iw, r.center().y - g.size().y / 2.0), g, fg);
        r.width()
    }

    fn glyph(&self, g: Glyph, c: Pos2) -> f32 {
        let word = |s: &str| {
            let gal = self.layout(s, 18.0, Semi, paper(), 200.0, 1);
            let r = Rect::from_center_size(c + vec2(gal.size().x / 2.0 - 6.0, 0.0), gal.size() + vec2(18.0, 8.0));
            self.fill(r, 7.0, dim());
            self.p.galley(r.center() - gal.size() / 2.0, gal, paper());
            r.right() - c.x
        };
        match (self.pad, g) {
            (Pad::Keyboard, _) => word(match g {
                Glyph::A => "Enter",
                Glyph::B => "Esc",
                Glyph::X => "X",
                Glyph::Y => "Y",
                Glyph::Shoulders => "PgUp / PgDn",
                Glyph::Start => "Tab",
            }),
            (Pad::PlayStation, Glyph::Shoulders) => word("L1 / R1"),
            (_, Glyph::Shoulders) => word("LB / RB"),
            (Pad::PlayStation, Glyph::Start) => word("Options"),
            (_, Glyph::Start) => word("Menu"),
            (pad, g) => {
                self.p.circle_filled(c, 16.0, dim());
                if pad == Pad::PlayStation {
                    let s = Stroke::new(3.0, paper());
                    let l = |a: Vec2, b: Vec2| self.p.line_segment([c + a, c + b], s);
                    match g {
                        Glyph::A => {
                            l(vec2(-6., -6.), vec2(6., 6.));
                            l(vec2(-6., 6.), vec2(6., -6.));
                        }
                        Glyph::B => {
                            self.p.circle_stroke(c, 7.0, s);
                        }
                        Glyph::X => {
                            self.p.rect_stroke(Rect::from_center_size(c, vec2(14., 14.)), 0.0, s, StrokeKind::Middle);
                        }
                        _ => {
                            let v = [c + vec2(0., -8.), c + vec2(8., 6.), c + vec2(-8., 6.)];
                            self.p.add(PathShape::closed_line(v.to_vec(), s));
                        }
                    }
                } else {
                    let s = match g {
                        Glyph::A => "A",
                        Glyph::B => "B",
                        Glyph::X => "X",
                        _ => "Y",
                    };
                    self.text(c - vec2(0.0, 11.5), 0.5, s, 19.0, Heavy, paper());
                }
                16.0
            }
        }
    }
    /// Controller hints, right-aligned along the bottom edge.
    pub fn hints(&mut self, items: &[(Glyph, &str)]) {
        let mut widths = vec![];
        for (_, s) in items {
            widths.push(self.layout(s, 22.0, Regular, dim(), 600.0, 1).size().x);
        }
        let pad = self.pad;
        let glyph_w = |g: Glyph| match (pad, g) {
            (Pad::Keyboard, Glyph::X | Glyph::Y) => 38.0,
            (Pad::Keyboard, Glyph::Shoulders) => 128.0,
            (Pad::Keyboard, _) => 66.0,
            (_, Glyph::Shoulders | Glyph::Start) => 88.0,
            _ => 40.0,
        };
        let total: f32 = items.iter().zip(&widths).map(|((g, _), w)| glyph_w(*g) + w + 34.0).sum::<f32>() - 34.0;
        let (mut x, y) = (self.w - MARGIN - total, self.h - 46.0);
        for ((g, s), w) in items.iter().zip(widths) {
            let k = match g {
                Glyph::A => Some(Key::A),
                Glyph::B => Some(Key::B),
                Glyph::X => Some(Key::X),
                Glyph::Y => Some(Key::Y),
                Glyph::Start => Some(Key::Start),
                Glyph::Shoulders => None,
            };
            if let Some(k) = k {
                self.spot(rect(x - 10.0, y - 28.0, glyph_w(*g) + w + 24.0, 56.0), Spot::Key(k));
            }
            self.glyph(*g, pos2(x + 16.0, y));
            x += glyph_w(*g);
            self.text(pos2(x + 4.0, y - 13.0), 0.0, s, 22.0, Regular, dim());
            x += w + 34.0;
        }
    }

    pub fn spinner(&mut self, c: Pos2, r: f32) {
        self.moving = true;
        let a = (self.now * 5.0) as f32;
        let pts = (0..=24).map(|i| a + i as f32 / 24.0 * 4.6).map(|t| c + vec2(t.cos(), t.sin()) * r).collect();
        self.line(pts, r * 0.16, ink());
    }
    pub fn clip(&mut self, r: Rect, f: impl FnOnce(&mut Self)) {
        let outer = self.p.clone();
        self.p = outer.with_clip_rect(r);
        f(self);
        self.p = outer;
    }
    pub fn with_alpha(&mut self, a: f32, f: impl FnOnce(&mut Self)) {
        let outer = self.p.clone();
        self.p.set_opacity(a);
        f(self);
        self.p = outer;
    }
    /// Forget pictures from another server.
    pub fn reset_images(&mut self) {
        self.images.slots.clear();
        self.back = Backdrop::default();
        self.images.queue.0.lock().unwrap().clear();
    }
}
