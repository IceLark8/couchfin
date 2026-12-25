//! Controller, keyboard, mouse and text input, reduced to a few navigation keys.
use crate::ui::{Pad, Spot};
use sdl2::controller::{Axis, Button, GameController};
use sdl2::event::Event;
use sdl2::keyboard::{Keycode, Mod};
use sdl2::mouse::MouseButton;
use std::collections::HashMap;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    A,
    B,
    X,
    Y,
    LB,
    RB,
    LT,
    RT,
    Start,
}
#[derive(Clone, PartialEq, Debug)]
pub enum In {
    /// The number counts auto-repeats while held; 0 is the first press.
    Key(Key, u32),
    Text(String),
    Erase,
    PadLost,
    /// The mouse moved at all.
    Moved,
    /// The mouse is now over this.
    Over(Spot),
    Click(Spot),
    /// Pressing, dragging and letting go on the time bar, as a fraction of it.
    Bar(Drag, f32),
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drag {
    Start,
    Move,
    End,
}
/// The mouse as it comes from the system. `Ui` knows what is where.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Mouse {
    Move(i32, i32),
    /// True for the second press of a double click.
    Down(bool),
    Up,
    Back,
    Wheel(f32, f32),
}

struct Held {
    next: Instant,
    count: u32,
}
pub struct Input {
    sub: sdl2::GameControllerSubsystem,
    pads: HashMap<u32, (GameController, Pad)>,
    held: HashMap<Key, Held>,
    stick: [Option<Key>; 2],
    triggers: [bool; 2],
    out: Vec<In>,
    pub mouse: Vec<Mouse>,
    pub pad: Pad,
    pub quit: bool,
    pub toggle_fullscreen: bool,
}

const FIRST: Duration = Duration::from_millis(360);

impl Input {
    pub fn new(sub: sdl2::GameControllerSubsystem) -> Self {
        Self {
            sub,
            pads: HashMap::new(),
            held: HashMap::new(),
            stick: [None; 2],
            triggers: [false; 2],
            out: vec![],
            mouse: vec![],
            pad: Pad::Xbox,
            quit: false,
            toggle_fullscreen: false,
        }
    }

    fn down(&mut self, k: Key) {
        self.out.push(In::Key(k, 0));
        if matches!(k, Key::Up | Key::Down | Key::Left | Key::Right) {
            self.held.insert(k, Held { next: Instant::now() + FIRST, count: 0 });
        }
    }
    fn up(&mut self, k: Key) {
        self.held.remove(&k);
    }

    pub fn event(&mut self, e: Event) {
        match e {
            Event::Quit { .. } => self.quit = true,
            Event::ControllerDeviceAdded { which, .. } => {
                if let Ok(c) = self.sub.open(which) {
                    use sdl2::sys::SDL_GameControllerType::*;
                    let kind = match unsafe { sdl2::sys::SDL_GameControllerTypeForIndex(which as i32) } {
                        SDL_CONTROLLER_TYPE_PS3 | SDL_CONTROLLER_TYPE_PS4 | SDL_CONTROLLER_TYPE_PS5 => Pad::PlayStation,
                        _ => Pad::Xbox,
                    };
                    self.pad = kind;
                    self.pads.insert(c.instance_id(), (c, kind));
                }
            }
            Event::ControllerDeviceRemoved { which, .. } => {
                if self.pads.remove(&which).is_some() {
                    self.held.clear();
                    self.stick = [None; 2];
                    self.triggers = [false; 2];
                    self.out.push(In::PadLost);
                }
            }
            Event::ControllerButtonDown { which, button, .. } => {
                self.used(which);
                if let Some(k) = button_key(button) {
                    self.down(k);
                }
            }
            Event::ControllerButtonUp { button, .. } => {
                if let Some(k) = button_key(button) {
                    self.up(k);
                }
            }
            Event::ControllerAxisMotion { which, axis, value, .. } => {
                let v = value as f32 / 32767.0;
                if v.abs() > 0.5 {
                    self.used(which);
                }
                match axis {
                    Axis::LeftX => self.stick(0, v, Key::Left, Key::Right),
                    Axis::LeftY => self.stick(1, v, Key::Up, Key::Down),
                    Axis::TriggerLeft => self.trigger(0, v, Key::LT),
                    Axis::TriggerRight => self.trigger(1, v, Key::RT),
                    _ => {}
                }
            }
            Event::KeyDown { keycode: Some(k), keymod, repeat, .. } => {
                let ctrl = keymod.intersects(Mod::LCTRLMOD | Mod::RCTRLMOD);
                match k {
                    Keycode::F11 if !repeat => self.toggle_fullscreen = true,
                    Keycode::Return if keymod.intersects(Mod::LALTMOD | Mod::RALTMOD) => self.toggle_fullscreen = !repeat,
                    Keycode::Q if ctrl => self.quit = true,
                    Keycode::Backspace => self.out.push(In::Erase),
                    _ => {
                        if let (Some(k), false) = (key_key(k), repeat) {
                            self.pad = Pad::Keyboard;
                            self.down(k);
                        }
                    }
                }
            }
            Event::KeyUp { keycode: Some(k), .. } => {
                if let Some(k) = key_key(k) {
                    self.up(k);
                }
            }
            Event::MouseMotion { x, y, .. } => self.mouse.push(Mouse::Move(x, y)),
            Event::MouseButtonDown { mouse_btn, clicks, .. } => {
                if self.pads.is_empty() {
                    self.pad = Pad::Keyboard;
                }
                match mouse_btn {
                    MouseButton::Left => self.mouse.push(Mouse::Down(clicks == 2)),
                    MouseButton::Right | MouseButton::X1 => self.mouse.push(Mouse::Back),
                    _ => {}
                }
            }
            Event::MouseButtonUp { mouse_btn: MouseButton::Left, .. } => self.mouse.push(Mouse::Up),
            Event::MouseWheel { x, y, precise_x, precise_y, .. } => {
                // Touchpads send parts of a step; older systems only whole ones.
                let fine = |f: f32, n: i32| if f == 0.0 { n as f32 } else { f };
                self.mouse.push(Mouse::Wheel(fine(precise_x, x), fine(precise_y, y)));
            }
            Event::TextInput { text, .. } => self.out.push(In::Text(text)),
            Event::Window { win_event: sdl2::event::WindowEvent::FocusLost, .. } => {
                self.held.clear();
                self.stick = [None; 2];
            }
            _ => {}
        }
    }
    fn used(&mut self, which: u32) {
        if let Some((_, k)) = self.pads.get(&which) {
            self.pad = *k;
        }
    }
    /// Separate press and release points stop a resting thumb from flickering.
    fn stick(&mut self, i: usize, v: f32, neg: Key, pos: Key) {
        let now = match self.stick[i] {
            _ if v > 0.6 => Some(pos),
            _ if v < -0.6 => Some(neg),
            Some(k) if v.abs() > 0.4 && (k == pos) == (v > 0.0) => Some(k),
            _ => None,
        };
        if now != self.stick[i] {
            if let Some(k) = self.stick[i] {
                self.up(k);
            }
            if let Some(k) = now {
                self.down(k);
            }
            self.stick[i] = now;
        }
    }
    fn trigger(&mut self, i: usize, v: f32, k: Key) {
        let on = v > if self.triggers[i] { 0.25 } else { 0.5 };
        if on && !self.triggers[i] {
            self.down(k);
        }
        self.triggers[i] = on;
    }

    /// Everything since the last call, with auto-repeat for held directions.
    pub fn take(&mut self) -> Vec<In> {
        let now = Instant::now();
        for (k, h) in &mut self.held {
            if now >= h.next {
                h.count += 1;
                h.next = now + Duration::from_millis(if h.count < 8 { 115 } else { 70 });
                self.out.push(In::Key(*k, h.count));
            }
        }
        std::mem::take(&mut self.out)
    }
}

fn button_key(b: Button) -> Option<Key> {
    Some(match b {
        Button::DPadUp => Key::Up,
        Button::DPadDown => Key::Down,
        Button::DPadLeft => Key::Left,
        Button::DPadRight => Key::Right,
        Button::A => Key::A,
        Button::B => Key::B,
        Button::X => Key::X,
        Button::Y => Key::Y,
        Button::LeftShoulder => Key::LB,
        Button::RightShoulder => Key::RB,
        Button::Start => Key::Start,
        _ => return None,
    })
}
fn key_key(k: Keycode) -> Option<Key> {
    Some(match k {
        Keycode::Up => Key::Up,
        Keycode::Down => Key::Down,
        Keycode::Left => Key::Left,
        Keycode::Right => Key::Right,
        Keycode::Return | Keycode::KpEnter => Key::A,
        Keycode::Escape => Key::B,
        Keycode::PageUp => Key::LB,
        Keycode::PageDown => Key::RB,
        Keycode::Tab => Key::Start,
        _ => return None,
    })
}
