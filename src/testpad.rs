//! Test aid (feature `testpad`): plays a script through a virtual SDL
//! controller, so tests exercise the same path as a real one.
//! COUCHFIN_SCRIPT="wait 500; press a; hold right 900; shot /tmp/a.png; quit"
use egui_glow::glow::{self, HasContext};
use sdl2::sys::*;
use std::time::{Duration, Instant};

pub struct TestPad {
    joy: *mut SDL_Joystick,
    steps: Vec<String>,
    at: usize,
    next: Instant,
    release: Option<i32>,
    shot: Option<String>,
    mouse: (i32, i32),
}
const NAMES: [&str; 15] = [
    "a", "b", "x", "y", "back", "guide", "start", "ls", "rs", "lb", "rb", "up", "down", "left", "right",
];
impl TestPad {
    pub fn from_env() -> Option<Self> {
        let s = std::env::var("COUCHFIN_SCRIPT").ok()?;
        let joy = unsafe {
            let i = SDL_JoystickAttachVirtual(SDL_JoystickType::SDL_JOYSTICK_TYPE_GAMECONTROLLER, 6, 15, 0);
            assert!(i >= 0, "no virtual controller");
            SDL_JoystickOpen(i)
        };
        // Triggers rest at the bottom of their range.
        unsafe {
            SDL_JoystickSetVirtualAxis(joy, 4, -32768);
            SDL_JoystickSetVirtualAxis(joy, 5, -32768);
        }
        let steps = s.split(';').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        Some(Self { joy, steps, at: 0, next: Instant::now(), release: None, shot: None, mouse: (0, 0) })
    }
    fn button(&self, b: i32, on: bool) {
        unsafe { SDL_JoystickSetVirtualButton(self.joy, b, on as u8) };
    }
    fn mouse_event(&self, kind: SDL_EventType, n: i32) {
        unsafe {
            let mut e: SDL_Event = std::mem::zeroed();
            match kind {
                SDL_EventType::SDL_MOUSEMOTION => (e.motion.x, e.motion.y) = self.mouse,
                SDL_EventType::SDL_MOUSEWHEEL => e.wheel.y = n,
                _ => {
                    (e.button.x, e.button.y) = self.mouse;
                    (e.button.button, e.button.clicks) = (n as u8, 1);
                }
            }
            e.type_ = kind as u32;
            SDL_PushEvent(&mut e);
        }
    }
    pub fn step(&mut self) {
        if self.shot.is_some() || Instant::now() < self.next {
            return;
        }
        if let Some(b) = self.release.take() {
            self.button(b, false);
            self.next = Instant::now() + Duration::from_millis(120);
            return;
        }
        let Some(s) = self.steps.get(self.at).cloned() else { return };
        self.at += 1;
        let w: Vec<&str> = s.split_whitespace().collect();
        let mut wait = 0;
        match w[0] {
            "wait" => wait = w[1].parse().unwrap(),
            "press" | "hold" => {
                let b = NAMES.iter().position(|n| *n == w[1]).unwrap() as i32;
                self.button(b, true);
                self.release = Some(b);
                wait = w.get(2).map_or(60, |s| s.parse().unwrap());
            }
            "stick" => {
                for (a, v) in [(0, w[1]), (1, w[2])] {
                    unsafe { SDL_JoystickSetVirtualAxis(self.joy, a, (v.parse::<f32>().unwrap() * 32767.0) as i16) };
                }
                wait = 100;
            }
            "shot" => {
                self.shot = Some(w[1].into());
                eprintln!("{}: pointer {}", w[1], if unsafe { SDL_ShowCursor(-1) } == 1 { "shown" } else { "hidden" });
                crate::load::mark_dirty();
            }
            // Window units, like a real mouse: "mouse 800 450", "click", "wheel -1".
            "mouse" => {
                self.mouse = (w[1].parse().unwrap(), w[2].parse().unwrap());
                self.mouse_event(SDL_EventType::SDL_MOUSEMOTION, 0);
                wait = 60;
            }
            "click" | "down" | "up" | "right" => {
                let b = if w[0] == "right" { 3 } else { 1 };
                if w[0] != "up" {
                    self.mouse_event(SDL_EventType::SDL_MOUSEBUTTONDOWN, b);
                }
                if w[0] != "down" {
                    self.mouse_event(SDL_EventType::SDL_MOUSEBUTTONUP, b);
                }
                wait = 60;
            }
            "wheel" => {
                self.mouse_event(SDL_EventType::SDL_MOUSEWHEEL, w[1].parse().unwrap());
                wait = 60;
            }
            "unplug" => unsafe {
                for i in 0..SDL_NumJoysticks() {
                    if SDL_JoystickIsVirtual(i) == SDL_bool::SDL_TRUE {
                        SDL_JoystickDetachVirtual(i);
                        break;
                    }
                }
            },
            "quit" => unsafe {
                let mut e: SDL_Event = std::mem::zeroed();
                e.type_ = SDL_EventType::SDL_QUIT as u32;
                SDL_PushEvent(&mut e);
            },
            o => panic!("unknown step {o}"),
        }
        self.next = Instant::now() + Duration::from_millis(wait);
    }
    pub fn capture(&mut self, gl: &glow::Context, (w, h): (u32, u32)) {
        let Some(path) = self.shot.take() else { return };
        let mut buf = vec![0u8; (w * h * 4) as usize];
        unsafe {
            gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            gl.read_pixels(0, 0, w as i32, h as i32, glow::RGBA, glow::UNSIGNED_BYTE, glow::PixelPackData::Slice(Some(&mut buf)));
        }
        let mut img = image::RgbaImage::from_raw(w, h, buf).unwrap();
        image::imageops::flip_vertical_in_place(&mut img);
        image::DynamicImage::ImageRgba8(img).to_rgb8().save(path).unwrap();
    }
}
