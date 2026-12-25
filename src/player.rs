//! Playback screen: video underneath, couch-style controls on top.
use crate::api::{Api, Item, PlayPlan, Report, Segment, TICKS, Trickplay};
use crate::config::Config;
use crate::input::{In, Key};
use crate::load::Load;
use crate::mpv::{Ev, Mpv};
use crate::ui::*;
use anyhow::Result;
use egui::{Color32, Rect, pos2, vec2};
use serde_json::Value;

const CLEAR: Color32 = Color32::TRANSPARENT;
const SIZES: [(&str, f32); 4] = [("Small", 0.8), ("Medium", 1.0), ("Large", 1.3), ("Extra large", 1.6)];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Play,
    Back,
    Fwd,
    Restart,
    Next,
    Episodes,
    Tracks,
}
#[derive(Clone, Debug, PartialEq)]
struct Track {
    id: String,
    label: String,
    lang: String,
}
struct Tracks {
    /// Audio, subtitles, sound outputs.
    lists: [Vec<Track>; 3],
    chosen: [usize; 3],
    col: usize,
    row: [usize; 4],
}
struct Episodes {
    list: Load<Vec<Item>>,
    at: usize,
}
struct Scrub {
    target: f64,
    was_paused: bool,
}
pub enum Out {
    Stay,
    /// Leave the player; the load finishes once the server knows where we stopped.
    Exit(Option<Load<Value>>),
}

pub struct Player {
    pub mpv: Mpv,
    api: Api,
    plan: Load<PlayPlan>,
    start_at: Option<f64>,
    loaded: bool,
    started: bool,
    error: Option<String>,
    pos: f64,
    dur: f64,
    paused: bool,
    buffering: bool,
    controls: bool,
    on_bar: bool,
    btn: usize,
    idle: f64,
    paused_for: f64,
    scrub: Option<Scrub>,
    tracks: Option<Tracks>,
    episodes: Option<Episodes>,
    last_report: f64,
    last_poll: f64,
    settled: f64,
    sub_pref_until: f64,
    skipped_until: f64,
    credits_dismissed: bool,
    countdown: Option<f64>,
    sub_pos: &'static str,
    /// Something about the sound the viewer should know, and until when.
    notice: Option<(String, f64)>,
    sound_check: f64,
    clock: f64,
    /// Second shown on screen, so that a visible clock forces redraws.
    shown_second: i64,
}

impl Player {
    pub fn new(api: Api, cfg: &Config, id: String, start_at: Option<f64>) -> Result<Self> {
        let mpv = Mpv::new()?;
        if !cfg.audio_lang.is_empty() {
            mpv.set("alang", &cfg.audio_lang);
        }
        match cfg.sub_lang.as_str() {
            "" => {}
            "no" => mpv.set("sid", "no"),
            l => mpv.set("slang", l),
        }
        mpv.set("audio-device", &cfg.audio_device);
        mpv.set("audio-channels", cfg.channels());
        mpv.set("sub-scale", &cfg.sub_scale.to_string());
        // `append` takes one header literally, so commas inside it are safe.
        mpv.command(&["change-list", "http-header-fields", "append", &format!("Authorization: {}", api.auth())])?;
        let a = api.clone();
        Ok(Self {
            mpv,
            plan: Load::start(move || a.plan(&id)),
            api,
            start_at,
            loaded: false,
            started: false,
            error: None,
            pos: 0.0,
            dur: 0.0,
            paused: false,
            buffering: false,
            controls: true,
            on_bar: false,
            btn: 0,
            idle: 0.0,
            paused_for: 0.0,
            scrub: None,
            tracks: None,
            episodes: None,
            last_report: 0.0,
            last_poll: 0.0,
            settled: 0.0,
            sub_pref_until: 0.0,
            skipped_until: -1.0,
            credits_dismissed: false,
            countdown: None,
            sub_pos: "100",
            notice: None,
            sound_check: f64::MAX,
            clock: 0.0,
            shown_second: -1,
        })
    }

    pub fn playing(&self) -> bool {
        self.loaded && !self.paused
    }
    pub fn has_video(&self) -> bool {
        self.loaded && self.error.is_none()
    }
    fn report(&mut self, what: Report) -> Option<Load<Value>> {
        let plan = self.plan.ok()?.clone();
        if !self.started {
            return None;
        }
        let (api, pos, paused) = (self.api.clone(), self.pos, self.paused);
        self.last_report = self.clock;
        Some(Load::start(move || api.report(what, &plan, pos, paused)))
    }
    pub fn exit(&mut self) -> Out {
        let l = self.report(Report::Stop);
        self.started = false;
        Out::Exit(l)
    }
    fn switch(&mut self, id: String) {
        self.report(Report::Stop);
        let _ = self.mpv.command(&["stop"]);
        let a = self.api.clone();
        self.plan = Load::start(move || a.plan(&id));
        (self.loaded, self.started, self.paused) = (false, false, false);
        (self.pos, self.dur) = (0.0, 0.0);
        (self.tracks, self.episodes, self.scrub, self.countdown) = (None, None, None, None);
        self.start_at = None;
        self.credits_dismissed = false;
        self.skipped_until = -1.0;
        self.error = None;
        self.controls = true;
        self.on_bar = false;
        self.btn = 0;
        self.idle = 0.0;
        self.mpv.set("pause", "no");
    }
    fn set_pause(&mut self, on: bool) {
        self.paused = on;
        self.paused_for = 0.0;
        self.mpv.set("pause", if on { "yes" } else { "no" });
        self.report(Report::Progress);
    }
    fn seek(&mut self, to: f64) {
        let to = to.clamp(0.0, (self.dur - 1.0).max(0.0));
        self.pos = to;
        self.settled = self.clock + 0.25;
        self.mpv.command_async(&["seek", &format!("{to:.3}"), "absolute+exact"]);
    }
    fn show(&mut self) {
        self.controls = true;
        self.idle = 0.0;
    }

    fn buttons(&self) -> Vec<Btn> {
        let mut v = vec![Btn::Play, Btn::Back, Btn::Fwd, Btn::Restart];
        if let Some(p) = self.plan.ok() {
            if p.next.is_some() {
                v.push(Btn::Next);
            }
            if p.item.is_episode() {
                v.push(Btn::Episodes);
            }
        }
        v.push(Btn::Tracks);
        v
    }
    /// Intro, recap and similar segments that offer a skip button right now.
    fn skippable(&self) -> Option<(&'static str, f64)> {
        let p = self.plan.ok()?;
        let s = p.segments.iter().find(|s| {
            let (a, b) = (s.start_ticks as f64 / TICKS, s.end_ticks as f64 / TICKS);
            self.pos >= a && self.pos < b - 1.0 && b > self.skipped_until
        })?;
        let end = s.end_ticks as f64 / TICKS;
        match s.kind.as_str() {
            "Intro" => Some(("Skip Intro", end)),
            "Recap" => Some(("Skip Recap", end)),
            "Preview" => Some(("Skip Preview", end)),
            "Commercial" => Some(("Skip Ad", end)),
            // Credits lead to the next episode, or to a scene after them.
            "Outro" if p.next.is_none() && end < self.dur - 5.0 => Some(("Skip Credits", end)),
            _ => None,
        }
    }
    /// Whether the "next episode" card belongs on screen, and whether it may count down.
    fn credits(&self) -> Option<bool> {
        let p = self.plan.ok()?;
        p.next.as_ref()?;
        if self.dur <= 0.0 || self.credits_dismissed {
            return None;
        }
        let outro = p.segments.iter().filter(|s| s.kind == "Outro").map(|s| s.start_ticks as f64 / TICKS).next_back();
        match outro {
            Some(s) if self.pos >= s => Some(true),
            Some(_) => None,
            // Without credit markers, only offer the button; never cut the ending.
            None => (self.dur - self.pos < (self.dur * 0.05).min(30.0)).then_some(false),
        }
    }

    pub fn update(&mut self, inputs: &[In], dt: f32, cfg: &mut Config) -> Out {
        self.clock += dt as f64;
        if self.plan.poll() {
            if let Some(p) = self.plan.ok() {
                let start = self.start_at.unwrap_or_else(|| p.item.position());
                self.dur = p.item.duration();
                self.pos = start;
                self.mpv.set("start", &format!("{start:.3}"));
                self.mpv.set("force-media-title", &p.item.name);
                let url = self.api.stream_url(p);
                if let Err(e) = self.mpv.command(&["loadfile", &url]) {
                    self.error = Some(e.to_string());
                }
            } else {
                self.error = self.plan.err().map(Into::into);
            }
        }
        for e in self.mpv.poll() {
            match e {
                Ev::Loaded => {
                    self.loaded = true;
                    self.started = true;
                    self.idle = 0.0;
                    self.sub_pref_until = self.clock + 10.0;
                    self.sound_check = self.clock + 3.0;
                    let chapters: Vec<(f64, String)> = self
                        .mpv
                        .json("chapter-list")
                        .iter()
                        .map(|c| (c["time"].as_f64().unwrap_or(0.0), c["title"].as_str().unwrap_or("").to_string()))
                        .collect();
                    let dur = self.mpv.get_f64("duration").unwrap_or(self.dur);
                    // The server knows best; named chapters fill in when it says nothing.
                    if let Some(p) = self.plan.ok_mut().filter(|p| p.segments.is_empty()) {
                        p.segments = from_chapters(&chapters, dur);
                    }
                    if let Some(p) = self.plan.ok() {
                        for s in p.source.media_streams.iter().filter(|s| s.kind == "Subtitle" && s.is_external) {
                            self.mpv.command_async(&[
                                "sub-add",
                                &self.api.subtitle_url(p, s),
                                "auto",
                                s.display_title.as_deref().unwrap_or("External"),
                                s.language.as_deref().unwrap_or(""),
                            ]);
                        }
                    }
                    self.report(Report::Start);
                }
                Ev::Eof | Ev::EofSilent => {
                    self.pos = self.dur;
                    match self.plan.ok().and_then(|p| p.next.as_ref()).map(|n| n.id.clone()) {
                        Some(id) => self.switch(id),
                        None => return self.exit(),
                    }
                }
                Ev::Error(e) => {
                    self.error = Some(e);
                    self.controls = false;
                }
            }
        }
        if self.loaded && self.clock - self.last_poll > 0.1 {
            self.last_poll = self.clock;
            if let Some(d) = self.mpv.get_f64("duration").filter(|d| *d > 0.0) {
                self.dur = d;
            }
            self.buffering = self.mpv.flag("paused-for-cache") || self.mpv.flag("seeking");
            // A fresh seek has not reached mpv yet; the old position would flash.
            if self.clock > self.settled && !self.mpv.flag("seeking")
                && let Some(p) = self.mpv.get_f64("time-pos") {
                    self.pos = p;
                }
            if self.clock < self.sub_pref_until {
                self.apply_sub_pref(cfg);
            }
        }
        if self.clock > self.sound_check && self.pos > 0.0 {
            self.sound_check = f64::MAX;
            self.notice = self.sound_problem().map(|s| (s, self.clock + 9.0));
        }
        if self.notice.as_ref().is_some_and(|n| n.1 < self.clock) {
            self.notice = None;
            crate::load::mark_dirty();
        }
        if self.started && self.clock - self.last_report > 10.0 {
            self.report(Report::Progress);
        }

        for i in inputs {
            if let Some(o) = self.key(i, cfg) {
                return o;
            }
        }

        self.idle += dt as f64;
        if self.paused {
            self.paused_for += dt as f64;
        }
        let busy = self.paused || self.scrub.is_some() || self.tracks.is_some() || self.episodes.is_some();
        if self.controls && !busy && self.loaded && self.idle > 4.0 {
            self.controls = false;
        }
        // Keep subtitles clear of whatever is on screen, so they stay readable
        // while choosing a language or size.
        let sub_pos = if self.tracks.is_some() || self.episodes.is_some() {
            "38"
        } else if self.scrub.is_some() {
            "50"
        } else if self.controls {
            "76"
        } else {
            "100"
        };
        if sub_pos != self.sub_pos {
            self.sub_pos = sub_pos;
            self.mpv.set("sub-pos", sub_pos);
        }
        self.countdown = match (self.credits(), self.countdown) {
            (Some(true), _) if busy => None,
            (Some(true), c) => Some(c.unwrap_or(10.0) - dt as f64),
            _ => None,
        };
        if self.countdown.is_some_and(|c| c <= 0.0)
            && let Some(id) = self.plan.ok().and_then(|p| p.next.as_ref()).map(|n| n.id.clone()) {
                self.switch(id);
            }
        Out::Stay
    }

    /// Whether the overlay needs redrawing even without a new video frame.
    pub fn overlay_changed(&mut self) -> bool {
        let visible = self.controls || self.countdown.is_some() || self.scrub.is_some();
        let s = (self.pos * 2.0) as i64;
        let on = self.shown_second != s && visible;
        self.shown_second = s;
        on || self.countdown.is_some() || self.notice.is_some() || !self.loaded || self.buffering
    }

    fn key(&mut self, i: &In, cfg: &mut Config) -> Option<Out> {
        let k = match i {
            In::Key(k, n) => (*k, *n),
            In::Text(s) if s == " " => {
                self.toggle();
                return None;
            }
            In::PadLost => {
                // Batteries die mid-film; do not let it run on without its viewer.
                if self.playing() {
                    self.set_pause(true);
                    self.show();
                }
                return None;
            }
            _ => return None,
        };
        self.idle = 0.0;
        self.paused_for = 0.0;
        if self.error.is_some() || !self.loaded {
            return (k.0 == Key::B || (k.0 == Key::A && self.error.is_some())).then(|| self.exit());
        }
        if self.tracks.is_some() {
            self.tracks_key(k.0, cfg);
            return None;
        }
        if self.episodes.is_some() {
            self.episodes_key(k.0);
            return None;
        }
        if self.scrub.is_some() {
            self.scrub_key(k);
            return None;
        }
        // Buttons that work whether or not the controls are showing.
        match k.0 {
            Key::LB => return self.jump(-10.0),
            Key::RB => return self.jump(10.0),
            Key::LT => return self.jump(-60.0),
            Key::RT => return self.jump(60.0),
            Key::Start => {
                self.toggle();
                return None;
            }
            Key::Y => {
                self.open_tracks(cfg);
                return None;
            }
            Key::X => {
                self.skip();
                return None;
            }
            _ => {}
        }
        if !self.controls {
            match k.0 {
                Key::A if self.skippable().is_some() || self.credits().is_some() => self.skip(),
                Key::A => self.toggle(),
                Key::B if self.credits().is_some() => self.credits_dismissed = true,
                Key::B => return Some(self.exit()),
                Key::Left | Key::Right => {
                    self.show();
                    self.on_bar = true;
                    self.begin_scrub(k);
                }
                _ => {
                    self.show();
                    self.on_bar = false;
                    self.btn = 0;
                }
            }
            return None;
        }
        let n = self.buttons().len();
        match k.0 {
            Key::B => {
                if self.paused {
                    return Some(self.exit());
                }
                self.controls = false;
            }
            Key::Up => self.on_bar = true,
            Key::Down => self.on_bar = false,
            Key::Left | Key::Right if self.on_bar => self.begin_scrub(k),
            Key::Left => self.btn = self.btn.saturating_sub(1),
            Key::Right => self.btn = (self.btn + 1).min(n - 1),
            Key::A if self.on_bar => self.toggle(),
            Key::A => match self.buttons()[self.btn.min(n - 1)] {
                Btn::Play => self.toggle(),
                Btn::Back => return self.jump(-10.0),
                Btn::Fwd => return self.jump(10.0),
                Btn::Restart => self.seek(0.0),
                Btn::Next => {
                    let id = self.plan.ok()?.next.as_ref()?.id.clone();
                    self.switch(id);
                }
                Btn::Episodes => self.open_episodes(),
                Btn::Tracks => self.open_tracks(cfg),
            },
            _ => {}
        }
        None
    }
    fn toggle(&mut self) {
        if self.loaded {
            self.set_pause(!self.paused);
            self.show();
            self.on_bar = false;
            self.btn = 0;
        }
    }
    fn jump(&mut self, by: f64) -> Option<Out> {
        self.show();
        self.seek(self.pos + by);
        None
    }
    fn skip(&mut self) {
        if let Some((_, end)) = self.skippable() {
            self.skipped_until = end;
            self.seek(end);
        } else if self.credits().is_some()
            && let Some(id) = self.plan.ok().and_then(|p| p.next.as_ref()).map(|n| n.id.clone()) {
                self.switch(id);
            }
    }

    // ---- scrubbing ----
    fn begin_scrub(&mut self, k: (Key, u32)) {
        self.scrub = Some(Scrub { target: self.pos, was_paused: self.paused });
        self.mpv.set("pause", "yes");
        self.scrub_key(k);
    }
    fn scrub_key(&mut self, (k, n): (Key, u32)) {
        let dur = self.dur;
        let Some(s) = &mut self.scrub else { return };
        // Holding a direction speeds up: 10 s steps, then 30 s, then 1% of the film.
        let step = match n {
            0..=7 => 10.0,
            8..=20 => 30.0,
            _ => (dur / 100.0).max(30.0),
        };
        match k {
            Key::Left | Key::LB => s.target = (s.target - step).max(0.0),
            Key::Right | Key::RB => s.target = (s.target + step).min((dur - 2.0).max(0.0)),
            Key::A | Key::Start => {
                let to = s.target;
                self.scrub = None;
                self.seek(to);
                // Choosing a new spot means "watch from here", even if paused before.
                self.set_pause(false);
                self.idle = 2.0;
            }
            Key::B => {
                let was = s.was_paused;
                self.scrub = None;
                self.mpv.set("pause", if was { "yes" } else { "no" });
            }
            _ => {}
        }
    }
    fn trickplay(&self) -> Option<(&str, &Trickplay)> {
        let p = self.plan.ok()?;
        let sizes = p.item.trickplay.as_ref()?.get(&p.source.id)?;
        // The largest one up to 480 px wide is sharp enough for the strip.
        let best = sizes.iter().filter(|(_, t)| t.width <= 480).max_by_key(|(_, t)| t.width);
        best.or_else(|| sizes.iter().next()).map(|(k, t)| (k.as_str(), t)).filter(|(_, t)| {
            t.interval > 0 && t.thumbnail_count > 0 && t.tile_width > 0 && t.tile_height > 0
        })
    }

    // ---- audio and subtitles ----
    /// Why there is nothing to hear, if so. Also leaves the facts in sound.txt.
    fn sound_problem(&self) -> Option<String> {
        let mut facts = String::new();
        for k in [
            "current-ao", "audio-device", "audio-codec-name", "audio-params/format", "audio-params/hr-channels",
            "audio-out-params/format", "audio-out-params/hr-channels", "audio-out-params/samplerate", "aid", "mute",
            "volume", "ao-mute", "ao-volume",
        ] {
            facts += &format!("{k}: {}\n", self.mpv.get(k).unwrap_or_else(|| "none".into()));
        }
        for (n, d) in self.mpv.audio_devices() {
            facts += &format!("output: {d} [{n}]\n");
        }
        let _ = std::fs::write(crate::config::dir().join("sound.txt"), facts);
        if self.read_tracks("audio").0.is_empty() {
            Some("This file has no sound track".into())
        } else if self.mpv.get("current-ao").is_none() {
            Some("No sound: the output could not be opened. Press Y to choose another.".into())
        } else if self.mpv.muted() {
            Some("Couchfin is muted in the system's volume mixer. Settings > Play test sound turns it on.".into())
        } else {
            None
        }
    }
    fn read_tracks(&self, kind: &str) -> (Vec<Track>, usize) {
        let (mut v, mut sel) = (vec![], 0);
        if kind == "sub" {
            v.push(Track { id: "no".into(), label: "Off".into(), lang: "no".into() });
        }
        let n = self.mpv.get_f64("track-list/count").unwrap_or(0.0) as usize;
        for i in 0..n {
            let g = |k: &str| self.mpv.get(&format!("track-list/{i}/{k}")).filter(|s| !s.is_empty());
            if g("type").as_deref() != Some(kind) {
                continue;
            }
            let lang = g("lang").unwrap_or_default();
            let mut label = language(&lang).to_string();
            if let Some(t) = g("title") {
                label = if label.is_empty() { t } else { format!("{label} ({t})") };
            }
            if label.is_empty() {
                label = format!("Track {}", v.len() + (kind == "audio") as usize);
            }
            if kind == "audio" {
                match g("demux-channel-count").as_deref() {
                    Some("6") => label += "  5.1",
                    Some("8") => label += "  7.1",
                    _ => {}
                }
            }
            if g("selected").as_deref() == Some("yes") {
                sel = v.len();
            }
            v.push(Track { id: g("id").unwrap_or_default(), label, lang });
        }
        (v, sel)
    }
    /// External subtitles arrive after the film starts, so the remembered
    /// language is looked for again during the first seconds.
    fn apply_sub_pref(&mut self, cfg: &Config) {
        if matches!(cfg.sub_lang.as_str(), "" | "no") || self.mpv.get("sid").as_deref() != Some("no") {
            return;
        }
        if let Some(t) = self.read_tracks("sub").0.iter().find(|t| t.lang == cfg.sub_lang) {
            self.mpv.set("sid", &t.id);
        }
    }
    fn open_tracks(&mut self, cfg: &Config) {
        let ((a, ai), (s, si)) = (self.read_tracks("audio"), self.read_tracks("sub"));
        let size = SIZES.iter().position(|s| (s.1 - cfg.sub_scale).abs() < 0.05).unwrap_or(1);
        let o: Vec<Track> = self
            .mpv
            .audio_devices()
            .into_iter()
            .map(|(id, label)| Track { id, label, lang: String::new() })
            .collect();
        let oi = o.iter().position(|t| t.id == cfg.audio_device).unwrap_or(0);
        self.notice = None;
        self.tracks = Some(Tracks { lists: [a, s, o], chosen: [ai, si, oi], col: 0, row: [ai, si, oi, size] });
        self.show();
    }
    fn tracks_key(&mut self, k: Key, cfg: &mut Config) {
        let Some(t) = &mut self.tracks else { return };
        let len = [t.lists[0].len(), t.lists[1].len(), t.lists[2].len(), SIZES.len()];
        match k {
            Key::B | Key::Y => self.tracks = None,
            Key::Left => t.col = t.col.saturating_sub(1),
            Key::Right => t.col = (t.col + 1).min(3),
            Key::Up => t.row[t.col] = t.row[t.col].saturating_sub(1),
            Key::Down => t.row[t.col] = (t.row[t.col] + 1).min(len[t.col].saturating_sub(1)),
            Key::A if t.col == 3 => {
                cfg.sub_scale = SIZES[t.row[3]].1;
                self.mpv.set("sub-scale", &cfg.sub_scale.to_string());
                cfg.save();
            }
            Key::A if t.col == 2 => {
                t.chosen[2] = t.row[2];
                cfg.audio_device = t.lists[2][t.row[2]].id.clone();
                cfg.save();
                let dead = self.mpv.get("current-ao").is_none();
                self.mpv.set("audio-device", &cfg.audio_device);
                if dead {
                    // mpv drops the track when an output fails; pick it up again.
                    self.mpv.set("aid", "no");
                    self.mpv.set("aid", "auto");
                }
                self.sound_check = self.clock + 2.0;
            }
            Key::A if len[t.col] > 0 => {
                let c = t.col;
                t.chosen[c] = t.row[c];
                let tr = &t.lists[c][t.row[c]];
                self.mpv.set(if c == 0 { "aid" } else { "sid" }, &tr.id);
                if c == 0 {
                    cfg.audio_lang = tr.lang.clone();
                } else {
                    cfg.sub_lang = tr.lang.clone();
                    self.sub_pref_until = 0.0;
                }
                cfg.save();
            }
            _ => {}
        }
    }

    // ---- episodes ----
    fn open_episodes(&mut self) {
        let Some(i) = self.plan.ok().map(|p| p.item.clone()) else { return };
        let (Some(series), Some(season)) = (i.series_id, i.season_id) else { return };
        let api = self.api.clone();
        self.episodes = Some(Episodes { list: Load::start(move || api.episodes(&series, &season)), at: usize::MAX });
    }
    fn episodes_key(&mut self, k: Key) {
        let Some(e) = &mut self.episodes else { return };
        let list = e.list.ok().map_or(&[][..], |v| v);
        match k {
            Key::B => self.episodes = None,
            Key::Left => e.at = e.at.saturating_sub(1),
            Key::Right => e.at = (e.at + 1).min(list.len().saturating_sub(1)),
            Key::A => {
                if let Some(id) = list.get(e.at).map(|i| i.id.clone()) {
                    if self.plan.ok().is_some_and(|p| p.item.id == id) {
                        self.episodes = None;
                    } else {
                        self.switch(id);
                    }
                }
            }
            _ => {}
        }
    }

    // ---- drawing ----
    pub fn draw(&mut self, ui: &mut Ui) {
        let (w, h) = (ui.w, ui.h);
        if let Some(e) = &self.error {
            ui.fill(rect(0.0, 0.0, w, h), 0.0, BG);
            ui.text(pos2(w / 2.0, h * 0.4), 0.5, "This title can't be played right now", 46.0, Heavy, WHITE);
            let g = ui.layout(e, 26.0, Regular, DIM, 1100.0, 3);
            ui.p.galley(pos2(w / 2.0 - g.size().x / 2.0, h * 0.4 + 80.0), g, DIM);
            ui.hints(&[(Glyph::B, "Back")]);
            return;
        }
        if !self.loaded {
            let item = self.plan.ok().map(|p| p.item.clone());
            let art = item.as_ref().and_then(|i| self.api.backdrop(i, ui.px(1400.0)));
            ui.backdrop(art, 0.55);
            if let Some(i) = &item {
                self.title(ui, i, 1.0);
            }
            ui.spinner(pos2(w / 2.0, h / 2.0), 38.0);
            return;
        }
        let sheet = self.tracks.is_some() || self.episodes.is_some();
        let scrubbing = self.scrub.is_some();
        let c = ui.ease_from("ctl", 0.0, (self.controls && !sheet) as u8 as f32, 12.0);
        let s = ui.ease_from("sheet", 0.0, sheet as u8 as f32, 12.0);
        let resting = self.paused && self.paused_for > 6.0 && !sheet && !scrubbing;
        let r = ui.ease_from("rest", 0.0, resting as u8 as f32, 5.0);

        let shade = Color32::from_black_alpha;
        if c > 0.0 {
            ui.grad_v(rect(0.0, 0.0, w, 300.0), alpha(shade(190), c), CLEAR);
            ui.grad_v(rect(0.0, h - 520.0, w, 520.0), CLEAR, alpha(shade(235), c));
            if self.paused || scrubbing {
                ui.fill(rect(0.0, 0.0, w, h), 0.0, alpha(shade(70), c));
            }
        }
        if s > 0.0 {
            ui.fill(rect(0.0, 0.0, w, h), 0.0, alpha(shade(110), s));
            ui.grad_v(rect(0.0, h - 900.0, w, 900.0), CLEAR, alpha(shade(250), s));
        }
        let plan = self.plan.ok().cloned().unwrap_or_default();
        ui.with_alpha(c * (1.0 - r), |ui| self.title(ui, &plan.item, 1.0));
        if r > 0.0 {
            ui.grad_h(rect(0.0, 0.0, w * 0.75, h), alpha(shade(215), r), CLEAR);
            ui.with_alpha(r, |ui| self.resting(ui, &plan.item));
        }
        ui.with_alpha(c, |ui| self.draw_bar(ui));
        if scrubbing {
            self.draw_strip(ui);
        }
        if c > 0.0 && !scrubbing {
            ui.with_alpha(c, |ui| self.draw_buttons(ui));
        }
        if !sheet && !scrubbing {
            self.draw_skip(ui, &plan, c);
        }
        if self.buffering && !scrubbing {
            ui.spinner(pos2(w / 2.0, h / 2.0), 38.0);
        }
        if let Some((n, _)) = &self.notice {
            let g = ui.layout(n, 26.0, Semi, WHITE, 1300.0, 2);
            let r = Rect::from_center_size(pos2(w / 2.0, 200.0), g.size() + vec2(56.0, 32.0));
            ui.fill(r, 12.0, Color32::from_rgba_unmultiplied(24, 24, 30, 240));
            ui.p.galley(r.min + vec2(28.0, 16.0), g, WHITE);
        }
        ui.with_alpha(s, |ui| {
            if self.tracks.is_some() {
                self.draw_tracks(ui);
            } else if self.episodes.is_some() {
                self.draw_episodes(ui);
            }
        });
    }

    fn title(&self, ui: &mut Ui, i: &Item, a: f32) {
        ui.text_max(pos2(MARGIN, 64.0), 0.0, i.headline(), 44.0, Heavy, alpha(WHITE, a), ui.w * 0.7);
        if i.is_episode() {
            ui.text_max(pos2(MARGIN, 122.0), 0.0, &i.episode_label(), 28.0, Semi, alpha(DIM, a), ui.w * 0.7);
        }
    }
    /// Shown after a few seconds of pause: what is this, and what is it about.
    fn resting(&self, ui: &mut Ui, i: &Item) {
        let y = 250.0;
        ui.text(pos2(MARGIN, y), 0.0, "You're watching", 28.0, Regular, DIM);
        ui.text_max(pos2(MARGIN, y + 44.0), 0.0, i.headline(), 72.0, Heavy, WHITE, ui.w * 0.55);
        let mut y = y + 150.0;
        if i.is_episode() {
            ui.text_max(pos2(MARGIN, y), 0.0, &i.episode_label(), 34.0, Semi, WHITE, ui.w * 0.5);
            y += 60.0;
        }
        ui.para(pos2(MARGIN, y), i.overview.as_deref().unwrap_or(""), 27.0, Regular, DIM, 860.0, 5);
    }

    fn bar_rect(&self, ui: &Ui) -> Rect {
        rect(MARGIN, ui.h - 196.0, ui.w - MARGIN * 2.0 - 130.0, 8.0)
    }
    fn draw_bar(&self, ui: &mut Ui) {
        let b = self.bar_rect(ui);
        let shown = self.scrub.as_ref().map_or(self.pos, |s| s.target);
        let f = if self.dur > 0.0 { (shown / self.dur).clamp(0.0, 1.0) as f32 } else { 0.0 };
        let t = ui.ease("bar", (self.on_bar || self.scrub.is_some()) as u8 as f32, 18.0);
        let b = b.expand2(vec2(0.0, t * 2.0));
        ui.bar(b, f);
        if self.scrub.is_some() && self.dur > 0.0 {
            // Leave a mark where playback was, to find the way back.
            let x = b.left() + b.width() * (self.pos / self.dur) as f32;
            ui.fill(rect(x - 1.5, b.top() - 6.0, 3.0, b.height() + 12.0), 1.0, DIM);
        }
        let k = pos2(b.left() + b.width() * f, b.center().y);
        ui.p.circle_filled(k, 11.0 + t * 5.0, if t > 0.5 { WHITE } else { ACCENT });
        ui.text(pos2(ui.w - MARGIN, b.center().y - 16.0), 1.0, &clock(self.dur - shown), 27.0, Semi, WHITE);
    }
    fn draw_buttons(&self, ui: &mut Ui) {
        let btns = self.buttons();
        let y = ui.h - 104.0;
        let split = btns.iter().position(|b| matches!(b, Btn::Next | Btn::Episodes | Btn::Tracks)).unwrap_or(0);
        let on = |i: usize| (!self.on_bar && i == self.btn.min(btns.len() - 1)) as u8 as f32;
        let look = |b: Btn| match b {
            Btn::Play if self.paused => (Icon::Play, "Play"),
            Btn::Play => (Icon::Pause, "Pause"),
            Btn::Back => (Icon::Back10, "Back 10 seconds"),
            Btn::Fwd => (Icon::Fwd10, "Forward 10 seconds"),
            Btn::Restart => (Icon::Restart, "From the beginning"),
            Btn::Next => (Icon::Next, "Next Episode"),
            Btn::Episodes => (Icon::Episodes, "Episodes"),
            Btn::Tracks => (Icon::Captions, "Audio & Subtitles"),
        };
        let mut x = MARGIN + 28.0;
        for (i, b) in btns[..split].iter().enumerate() {
            let t = ui.ease(("pb", i), on(i), 20.0);
            let (icon, label) = look(*b);
            let c = pos2(x, y);
            ui.p.circle_filled(c, 38.0 + t * 3.0, Color32::from_white_alpha((t * 255.0) as u8));
            ui.icon(icon, c, if *b == Btn::Play { 36.0 } else { 40.0 }, WHITE.lerp_to_gamma(BG, t));
            if t > 0.05 {
                ui.text(pos2(c.x.max(MARGIN + 40.0), y + 52.0), 0.5, label, 20.0, Semi, alpha(WHITE, t));
            }
            x += 100.0;
        }
        let mut x = ui.w - MARGIN;
        for (i, b) in btns.iter().enumerate().skip(split).rev() {
            let t = ui.ease(("pb", i), on(i), 20.0);
            let (icon, label) = look(*b);
            let fg = WHITE.lerp_to_gamma(BG, t);
            let g = ui.layout(label, 25.0, Semi, fg, 400.0, 1);
            let r = rect(x - g.size().x - 96.0, y - 33.0, g.size().x + 96.0, 66.0);
            ui.fill(r.expand(t * 3.0), 33.0, Color32::from_white_alpha((t * 255.0) as u8));
            ui.icon(icon, pos2(r.left() + 42.0, y), 32.0, fg);
            ui.p.galley(pos2(r.left() + 70.0, y - g.size().y / 2.0), g, fg);
            x = r.left() - 14.0;
        }
    }
    /// Row of preview frames around the scrub position, the chosen one larger.
    fn draw_strip(&self, ui: &mut Ui) {
        let Some(s) = &self.scrub else { return };
        let b = self.bar_rect(ui);
        let f = if self.dur > 0.0 { (s.target / self.dur) as f32 } else { 0.0 };
        let Some((name, t)) = self.trickplay() else {
            let c = pos2((b.left() + b.width() * f).clamp(MARGIN + 60.0, ui.w - MARGIN - 60.0), b.top() - 74.0);
            ui.fill(Rect::from_center_size(c, vec2(140.0, 58.0)), 10.0, WHITE);
            ui.text(c - vec2(0.0, 18.0), 0.5, &clock(s.target), 30.0, Heavy, BG);
            ui.hints(&[(Glyph::A, "Play from here"), (Glyph::B, "Cancel")]);
            return;
        };
        let plan = self.plan.ok().unwrap();
        let every = t.interval as f64 / 1000.0;
        let mid = ((s.target / every).floor() as i64).min(t.thumbnail_count as i64 - 1);
        let ar = t.width as f32 / t.height.max(1) as f32;
        // The strip slides by whole frames, so ease between them.
        let slide = ui.ease("strip", mid as f32, 22.0);
        let (sw, bw, gap) = (270.0, 400.0, 18.0);
        let base = b.top() - 60.0;
        for i in (slide.floor() as i64 - 5)..=(slide.ceil() as i64 + 5) {
            if i < 0 || i >= t.thumbnail_count as i64 {
                continue;
            }
            let d = i as f32 - slide;
            let big = (1.0 - d.abs()).max(0.0);
            let cw = sw + (bw - sw) * big;
            let push = d.clamp(-1.0, 1.0) * (bw - sw) / 2.0;
            let cx = ui.w / 2.0 + d * (sw + gap) + push;
            let r = Rect::from_min_size(pos2(cx - cw / 2.0, base - cw / ar), vec2(cw, cw / ar));
            if r.right() < 0.0 || r.left() > ui.w {
                continue;
            }
            let per = t.tile_width * t.tile_height;
            let (sheet, k) = (i as u32 / per, i as u32 % per);
            let (tw, th) = (t.width as f32, t.height as f32);
            let tile = rect((k % t.tile_width) as f32 * tw, (k / t.tile_width) as f32 * th, tw, th);
            let url = self.api.trickplay_url(plan, name, sheet);
            ui.sprite(r, &url, tile, 8.0, 0.55 + 0.45 * big);
            if i == mid {
                ui.ring(r.shrink(3.0), 6.0, big);
            }
        }
        ui.fill(Rect::from_center_size(pos2(ui.w / 2.0, base + 28.0), vec2(150.0, 42.0)), 8.0, WHITE);
        ui.text(pos2(ui.w / 2.0, base + 12.0), 0.5, &clock(s.target), 27.0, Heavy, BG);
        ui.hints(&[(Glyph::A, "Play from here"), (Glyph::B, "Cancel")]);
    }
    fn draw_skip(&self, ui: &mut Ui, plan: &PlayPlan, controls: f32) {
        let y = ui.h - 170.0 - controls * 130.0;
        if let Some((label, _)) = self.skippable() {
            let g = ui.layout(label, 28.0, Semi, WHITE, 500.0, 1);
            ui.button(pos2(ui.w - MARGIN - g.size().x - 112.0, y), Some(Icon::Next), label, 1.0 - controls);
            if controls > 0.5 {
                ui.text(pos2(ui.w - MARGIN - g.size().x - 130.0, y + 20.0), 1.0, "Press X", 22.0, Regular, alpha(DIM, controls));
            }
        } else if let (Some(_), Some(n)) = (self.credits(), &plan.next) {
            let r = rect(ui.w - MARGIN - 640.0, y - 110.0, 640.0, 180.0);
            ui.fill(r, 14.0, Color32::from_rgba_unmultiplied(24, 24, 30, 240));
            let art = self.api.wide(n, ui.px(320.0));
            ui.image(rect(r.left() + 14.0, r.top() + 14.0, 270.0, 152.0), art.as_deref(), 8.0, 1.0);
            let x = r.left() + 306.0;
            let head = match self.countdown {
                Some(c) => format!("Next episode in {}", c.ceil().max(1.0) as i64),
                None => "Next episode".into(),
            };
            ui.text(pos2(x, r.top() + 24.0), 0.0, &head, 23.0, Regular, DIM);
            ui.para(pos2(x, r.top() + 54.0), &n.episode_label(), 27.0, Semi, WHITE, 310.0, 2);
            if let Some(c) = self.countdown {
                ui.bar(rect(x, r.bottom() - 26.0, 306.0, 6.0), 1.0 - (c / 10.0) as f32);
            }
            if controls < 0.5 {
                ui.ring(r.shrink(3.0), 11.0, 1.0);
            }
        }
    }
    fn draw_tracks(&self, ui: &mut Ui) {
        let Some(t) = &self.tracks else { return };
        let top = ui.h - 600.0;
        let cols = ["Audio", "Subtitles", "Sound output", "Subtitle size"];
        let widths = [430.0, 430.0, 480.0, 280.0];
        let mut x = MARGIN;
        for c in 0..4 {
            ui.text(pos2(x + 24.0, top), 0.0, cols[c], 34.0, Heavy, if t.col == c { WHITE } else { DIM });
            let labels: Vec<&str> = match c {
                3 => SIZES.iter().map(|s| s.0).collect(),
                _ => t.lists[c].iter().map(|t| t.label.as_str()).collect(),
            };
            let view = rect(x - 12.0, top + 60.0, widths[c] + 24.0, 440.0);
            let scroll = ui.ease(("trk", c), (t.row[c] as f32 - 4.0).max(0.0) * 66.0, 18.0);
            let current = if c == 3 { None } else { Some(t.chosen[c]) };
            ui.clip(view, |ui| {
                for (i, l) in labels.iter().enumerate() {
                    let r = rect(x, top + 68.0 + i as f32 * 66.0 - scroll, widths[c], 60.0);
                    let on = ui.ease(("tr", c, i), (t.col == c && t.row[c] == i) as u8 as f32, 24.0);
                    ui.fill(r, 10.0, Color32::from_white_alpha((on * 255.0) as u8));
                    let fg = WHITE.lerp_to_gamma(BG, on);
                    if current == Some(i) || (c == 3 && (self.sub_scale() - SIZES[i].1).abs() < 0.05) {
                        ui.icon(Icon::Check, pos2(r.left() + 32.0, r.center().y), 24.0, fg);
                    }
                    ui.text_max(pos2(r.left() + 62.0, r.top() + 14.0), 0.0, l, 26.0, Semi, fg, widths[c] - 80.0);
                }
            });
            x += widths[c] + 36.0;
        }
        ui.hints(&[(Glyph::A, "Choose"), (Glyph::B, "Close")]);
    }
    fn sub_scale(&self) -> f32 {
        self.mpv.get_f64("sub-scale").unwrap_or(1.0) as f32
    }
    fn draw_episodes(&mut self, ui: &mut Ui) {
        let current = self.plan.ok().map(|p| p.item.id.clone()).unwrap_or_default();
        let api = self.api.clone();
        let Some(e) = &mut self.episodes else { return };
        e.list.poll();
        let top = ui.h - 560.0;
        ui.text(pos2(MARGIN, top), 0.0, "Episodes", 38.0, Heavy, WHITE);
        let Some(list) = e.list.ok() else {
            match e.list.err() {
                Some(m) => _ = ui.text(pos2(MARGIN, top + 90.0), 0.0, m, 26.0, Regular, DIM),
                None => ui.spinner(pos2(ui.w / 2.0, top + 200.0), 34.0),
            }
            return;
        };
        if e.at == usize::MAX {
            e.at = list.iter().position(|i| i.id == current).unwrap_or(0);
        }
        episode_row(ui, &api, list, e.at, true, top + 84.0, Some(&current));
        ui.hints(&[(Glyph::A, "Play"), (Glyph::B, "Close")]);
    }
}

/// Episode cards with still, number, title and synopsis. Also used on series pages.
pub fn episode_row(ui: &mut Ui, api: &Api, list: &[Item], at: usize, active: bool, y: f32, current: Option<&str>) {
    let (cw, ch, gap) = (400.0, 225.0, 30.0);
    let first = list.first().map(|i| i.id.as_str()).unwrap_or("");
    let max = (list.len() as f32 * (cw + gap) - gap - (ui.w - MARGIN * 2.0)).max(0.0);
    let scroll = ui.ease(("eps", first), (at as f32 * (cw + gap)).min(max), 14.0);
    for (i, e) in list.iter().enumerate() {
        let r = rect(MARGIN + i as f32 * (cw + gap) - scroll, y, cw, ch);
        if r.right() < -20.0 || r.left() > ui.w + 20.0 {
            continue;
        }
        let t = ui.ease(("ep", first, i), (active && i == at) as u8 as f32, 18.0);
        let art = api.wide(e, ui.px(cw));
        ui.image(r, art.as_deref(), 10.0, 1.0);
        if e.progress() > 0.0 && !e.user_data.played {
            ui.bar(rect(r.left() + 12.0, r.bottom() - 18.0, cw - 24.0, 6.0), e.progress());
        }
        let badge = if current == Some(&e.id) {
            Some("Now playing")
        } else if e.user_data.played {
            Some("Watched")
        } else {
            None
        };
        if let Some(b) = badge {
            let g = ui.layout(b, 19.0, Semi, WHITE, 300.0, 1);
            ui.fill(rect(r.left() + 12.0, r.top() + 12.0, g.size().x + 20.0, 32.0), 6.0, Color32::from_black_alpha(200));
            ui.p.galley(pos2(r.left() + 22.0, r.top() + 16.0), g, WHITE);
        }
        ui.ring(r, 10.0, t);
        let name = match e.index_number {
            Some(n) => format!("{n}. {}", e.name),
            None => e.name.clone(),
        };
        let c = dim().lerp_to_gamma(ink(), t);
        let len = minutes(e.duration());
        let lw = ui.text(pos2(r.right(), r.bottom() + 20.0), 1.0, &len, 22.0, Regular, faint());
        ui.text_max(pos2(r.left(), r.bottom() + 18.0), 0.0, &name, 26.0, Semi, c, cw - lw - 16.0);
        ui.para(pos2(r.left(), r.bottom() + 54.0), e.overview.as_deref().unwrap_or(""), 21.0, Regular, faint(), cw, 3);
    }
}

/// Many releases name their chapters; an "Opening" chapter is an intro to skip.
fn from_chapters(ch: &[(f64, String)], dur: f64) -> Vec<Segment> {
    let mut out = vec![];
    for (i, (start, title)) in ch.iter().enumerate() {
        let end = ch.get(i + 1).map_or(dur, |c| c.0);
        let t = title.to_lowercase();
        let words: Vec<&str> = t.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let has = |list: &[&str]| words.iter().any(|w| list.contains(w));
        let kind = if has(&["recap", "previously"]) {
            "Recap"
        } else if has(&["intro", "opening", "op", "заставка", "опенінг", "інтро"]) {
            "Intro"
        } else if has(&["outro", "ending", "ed", "credits", "титри", "ендінг"]) && *start > dur * 0.5 {
            "Outro"
        } else {
            continue;
        };
        // A long "Intro" chapter is part of the story, not a title sequence.
        if kind != "Outro" && !(5.0..=200.0).contains(&(end - start)) {
            continue;
        }
        out.push(Segment { kind: kind.into(), start_ticks: (start * TICKS) as i64, end_ticks: (end * TICKS) as i64 });
    }
    out
}

pub fn clock(s: f64) -> String {
    let s = s.max(0.0).round() as i64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}
pub fn minutes(s: f64) -> String {
    let m = (s / 60.0).round() as i64;
    match (m / 60, m % 60) {
        (0, 0) => String::new(),
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}
fn language(code: &str) -> &str {
    match code.split('-').next().unwrap_or("") {
        "uk" | "ukr" => "Ukrainian",
        "en" | "eng" => "English",
        "ja" | "jpn" => "Japanese",
        "pl" | "pol" => "Polish",
        "de" | "ger" | "deu" => "German",
        "fr" | "fre" | "fra" => "French",
        "es" | "spa" => "Spanish",
        "it" | "ita" => "Italian",
        "pt" | "por" => "Portuguese",
        "ru" | "rus" => "Russian",
        "ko" | "kor" => "Korean",
        "zh" | "chi" | "zho" => "Chinese",
        "cs" | "cze" | "ces" => "Czech",
        "tr" | "tur" => "Turkish",
        "sv" | "swe" => "Swedish",
        "no" | "nor" | "nob" => "Norwegian",
        "da" | "dan" => "Danish",
        "fi" | "fin" => "Finnish",
        "nl" | "dut" | "nld" => "Dutch",
        "ar" | "ara" => "Arabic",
        "hi" | "hin" => "Hindi",
        "und" => "",
        _ => code,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chapters_give_skips() {
        let c = |t: f64, s: &str| (t, s.to_string());
        let v = from_chapters(&[c(0.0, "Prologue"), c(60.0, "Opening"), c(150.0, "Part A"), c(1300.0, "Ending")], 1400.0);
        let k: Vec<_> = v.iter().map(|s| (s.kind.as_str(), s.end_ticks / TICKS as i64)).collect();
        assert_eq!(k, [("Intro", 150), ("Outro", 1400)]);
        assert!(from_chapters(&[c(0.0, "Intro"), c(900.0, "Hopeful")], 1400.0).is_empty());
    }
    #[test]
    fn times() {
        assert_eq!(clock(3725.0), "1:02:05");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(minutes(5400.0), "1h 30m");
        assert_eq!(minutes(3600.0), "1h");
    }
}
