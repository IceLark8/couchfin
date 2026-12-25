//! Playback screen: video underneath, couch-style controls on top.
use crate::api::{Api, Item, PlayOpts, PlayPlan, RemoteSub, Report, Segment, Stream, TICKS, Trickplay};
use crate::config::Config;
use crate::input::{Drag, In, Key};
use crate::load::Load;
use crate::mpv::{Ev, Mpv};
use crate::sheet::{Col, Kind, Row, Sheet};
use crate::ui::*;
use anyhow::Result;
use egui::{Color32, Rect, pos2, vec2};
use serde_json::Value;

const CLEAR: Color32 = Color32::TRANSPARENT;
const SIZES: [(&str, f32); 4] = [("Small", 0.8), ("Medium", 1.0), ("Large", 1.3), ("Extra large", 1.6)];
const SPEEDS: [&str; 7] = ["0.5", "0.75", "1", "1.25", "1.5", "1.75", "2"];
/// Label, crop to fill, keep proportions, extra zoom (as a power of two).
const PICTURES: [(&str, &str, &str, &str); 4] = [
    ("Whole picture", "0", "yes", "0"),
    ("Fill the screen", "1", "yes", "0"),
    ("Zoom in", "0", "yes", "0.415"),
    ("Stretch", "0", "no", "0"),
];
pub const QUALITIES: [(&str, u64); 7] = [
    ("Original", 0),
    ("20 Mbps", 20_000_000),
    ("10 Mbps", 10_000_000),
    ("6 Mbps", 6_000_000),
    ("4 Mbps", 4_000_000),
    ("2 Mbps", 2_000_000),
    ("1 Mbps", 1_000_000),
];
/// Languages offered for the online subtitle search.
const FIND_LANGS: [&str; 10] = ["eng", "ukr", "pol", "ger", "fre", "spa", "ita", "por", "cze", "jpn"];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Btn {
    Play,
    Back,
    Fwd,
    Restart,
    Next,
    Episodes,
    Tracks,
    Options,
}
/// Looking for subtitles online.
struct Find {
    lang: usize,
    list: Load<Vec<RemoteSub>>,
    at: usize,
    getting: Option<Load<(Vec<Stream>, i64)>>,
    error: Option<String>,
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
    sheet: Option<Sheet>,
    find: Option<Find>,
    /// Shifting subtitles while the film goes on.
    timing: bool,
    sub_delay: f64,
    opts: PlayOpts,
    picture: usize,
    /// When the server converts, mpv does not know the file's own tracks.
    server_sub: Option<i64>,
    /// End of the last segment skipped without asking, and the way back.
    auto_skipped: f64,
    undo: Option<(f64, f64)>,
    /// Episodes started since anyone last touched the controller.
    alone: u32,
    asking: bool,
    episodes: Option<Episodes>,
    last_report: f64,
    /// The latest regular report, so that a slow server is not sent more.
    reporting: Option<Load<Value>>,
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
    pub fn new(api: Api, cfg: &Config, id: String, start_at: Option<f64>, source: Option<String>) -> Result<Self> {
        let mpv = Mpv::new()?;
        let opts = PlayOpts {
            source,
            max_bitrate: cfg.max_bitrate,
            audio: None,
            audio_lang: cfg.audio_lang.clone(),
            sub_lang: cfg.sub_lang.clone(),
        };
        mpv.set("audio-device", &cfg.audio_device);
        mpv.set("audio-channels", cfg.channels());
        mpv.set("sub-scale", &cfg.sub_scale.to_string());
        let (a, o) = (api.clone(), opts.clone());
        Ok(Self {
            mpv,
            plan: Load::start(move || a.plan(&id, &o)),
            opts,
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
            sheet: None,
            find: None,
            timing: false,
            sub_delay: 0.0,
            picture: 0,
            server_sub: None,
            auto_skipped: -1.0,
            undo: None,
            alone: 0,
            asking: false,
            episodes: None,
            last_report: 0.0,
            reporting: None,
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
        Some(Load::queued(move || api.report(what, &plan, pos, paused)))
    }
    pub fn exit(&mut self) -> Out {
        let l = self.report(Report::Stop);
        self.started = false;
        Out::Exit(l)
    }
    /// Go on to another title.
    fn switch(&mut self, id: String) {
        (self.opts.source, self.opts.audio) = (None, None);
        self.sub_delay = 0.0;
        self.open(id, None);
    }
    /// The same title from the same spot, after a choice only the server can carry out.
    fn reopen(&mut self) {
        if let Some(id) = self.plan.ok().map(|p| p.item.id.clone()) {
            self.open(id, Some(self.pos));
        }
    }
    /// The next episode, unless nobody seems to be watching any more.
    fn advance(&mut self, id: String, ask_after: u32) {
        if ask_after > 0 && self.alone >= ask_after {
            self.asking = true;
            self.controls = false;
            self.countdown = None;
            self.set_pause(true);
            return;
        }
        self.alone += 1;
        self.switch(id);
    }
    fn next_id(&self) -> Option<String> {
        self.plan.ok()?.next.as_ref().map(|n| n.id.clone())
    }
    fn open(&mut self, id: String, start_at: Option<f64>) {
        self.report(Report::Stop);
        let _ = self.mpv.command(&["stop"]);
        let (a, o) = (self.api.clone(), self.opts.clone());
        self.plan = Load::start(move || a.plan(&id, &o));
        (self.loaded, self.started, self.paused) = (false, false, false);
        (self.pos, self.dur) = (0.0, 0.0);
        (self.sheet, self.episodes, self.scrub, self.countdown) = (None, None, None, None);
        (self.find, self.timing, self.asking, self.server_sub, self.undo) = (None, false, false, None, None);
        self.auto_skipped = -1.0;
        self.start_at = start_at;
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
        v.push(Btn::Options);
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
            // Whatever is still waiting is about the title before.
            self.mpv.poll();
            if let Some(p) = self.plan.ok() {
                let start = self.start_at.unwrap_or_else(|| p.item.position());
                self.dur = p.item.duration();
                self.pos = start;
                self.mpv.set("start", &format!("{start:.3}"));
                self.mpv.set("force-media-title", &p.item.name);
                // Track numbers differ between files; languages do not.
                self.mpv.set("aid", "auto");
                self.mpv.set("alang", &self.opts.audio_lang);
                let off = self.opts.sub_lang == "no";
                self.mpv.set("sid", if off || p.converted { "no" } else { "auto" });
                self.mpv.set("slang", if off { "" } else { &self.opts.sub_lang });
                self.mpv.set("sub-delay", &format!("{:.1}", self.sub_delay));
                let url = self.api.stream_url(p);
                // The original file could be a playlist made to send the sign-in
                // to someone else, so mpv must not follow anything inside it. A
                // converted stream is a playlist, but the server's own; its
                // addresses carry the sign-in, and it gets no header.
                self.mpv.set("access-references", if p.converted { "yes" } else { "no" });
                self.mpv.set("http-header-fields", "");
                let ready = if p.converted {
                    Ok(())
                } else {
                    // `append` takes one header literally, so commas inside it are safe.
                    let h = format!("Authorization: {}", self.api.auth());
                    self.mpv.command(&["change-list", "http-header-fields", "append", &h])
                };
                if let Err(e) = ready.and_then(|_| self.mpv.command(&["loadfile", &url])) {
                    self.error = Some(e.to_string());
                }
            } else {
                self.error = self.plan.err().map(Into::into);
            }
        }
        for e in self.mpv.poll() {
            if self.plan.pending() {
                continue;
            }
            match e {
                Ev::Loaded => {
                    self.loaded = true;
                    self.started = true;
                    self.idle = 0.0;
                    self.sub_pref_until = self.clock + 10.0;
                    self.sound_check = self.clock + 3.0;
                    let chapters = self.chapters();
                    let dur = self.mpv.get_f64("duration").unwrap_or(self.dur);
                    // The server knows best; named chapters fill in when it says nothing.
                    if let Some(p) = self.plan.ok_mut().filter(|p| p.segments.is_empty()) {
                        p.segments = from_chapters(&chapters, dur);
                    }
                    if self.plan.ok().is_some_and(|p| p.converted) {
                        self.first_server_sub();
                    } else if let Some(p) = self.plan.ok() {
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
                    match self.next_id() {
                        Some(id) => self.advance(id, cfg.ask_after),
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
            if self.clock < self.sub_pref_until && self.plan.ok().is_some_and(|p| !p.converted) {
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
        self.poll_find();
        if self.undo.is_some_and(|u| u.1 < self.clock) {
            self.undo = None;
        }
        let answered = self.reporting.as_mut().is_none_or(|l| l.poll() || !l.pending());
        if self.started && self.clock - self.last_report > 10.0 && answered {
            self.reporting = self.report(Report::Progress);
        }

        if !inputs.is_empty() {
            self.alone = 0;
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
        let panel = self.sheet.is_some() || self.episodes.is_some() || self.find.is_some();
        let busy = self.paused || self.scrub.is_some() || panel || self.timing || self.asking;
        if cfg.auto_skip && !busy && self.loaded && !self.buffering && self.clock > self.settled
            && let Some((what, end)) = self.skippable().filter(|s| matches!(s.0, "Skip Intro" | "Skip Recap"))
            && end > self.auto_skipped
        {
            self.auto_skipped = end;
            self.undo = Some((self.pos, self.clock + 6.0));
            let what = if what == "Skip Intro" { "Intro" } else { "Recap" };
            self.notice = Some((format!("{what} skipped. Press X to go back."), self.clock + 6.0));
            self.skipped_until = end;
            self.seek(end);
        }
        if self.controls && !busy && self.loaded && self.idle > 4.0 {
            self.controls = false;
        }
        // Keep subtitles clear of whatever is on screen, so they stay readable
        // while choosing a language or size.
        let sub_pos = if panel {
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
            && let Some(id) = self.next_id() {
                self.advance(id, cfg.ask_after);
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
                // Controllers switch themselves off to save power, so the film goes
                // on. Only a search for a spot ends, because it holds the film.
                if self.scrub.is_some() {
                    self.scrub_key((Key::B, 0));
                }
                if self.loaded {
                    self.notice = Some(("Controller disconnected".into(), self.clock + 4.0));
                }
                return None;
            }
            In::Moved => {
                self.idle = 0.0;
                self.paused_for = 0.0;
                if self.loaded && !self.timing && !self.asking {
                    self.controls = true;
                }
                return None;
            }
            In::Over(s) => {
                self.point(*s);
                return None;
            }
            In::Click(Spot::Leave) => return Some(self.exit()),
            In::Click(Spot::Skip) => {
                self.skip();
                return None;
            }
            In::Click(Spot::Film) => {
                if self.scrub.is_some() {
                    self.scrub_key((Key::A, 0));
                } else {
                    self.toggle();
                }
                return None;
            }
            In::Click(s) if self.point(*s) => (Key::A, 0),
            In::Bar(d, f) => {
                self.drag(*d, *f);
                return None;
            }
            _ => return None,
        };
        self.idle = 0.0;
        self.paused_for = 0.0;
        if self.error.is_some() || !self.loaded {
            return (k.0 == Key::B || (k.0 == Key::A && self.error.is_some())).then(|| self.exit());
        }
        if self.asking {
            match (k.0, self.next_id()) {
                (Key::A, Some(id)) => self.switch(id),
                (Key::B, _) => return Some(self.exit()),
                _ => {}
            }
            return None;
        }
        if self.timing {
            self.timing_key(k.0);
            return None;
        }
        if self.find.is_some() {
            self.find_key(k.0, cfg);
            return None;
        }
        if let Some(s) = &mut self.sheet {
            if matches!(k.0, Key::B | Key::Y) {
                self.sheet = None;
            } else if let Some((kind, row)) = s.key(k.0) {
                self.choose(kind, row, cfg);
            }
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
                if let Some((back, _)) = self.undo.take() {
                    self.notice = None;
                    self.skipped_until = -1.0;
                    self.seek(back);
                } else {
                    self.skip();
                }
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
                Btn::Options => self.open_options(),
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
            && let Some(id) = self.next_id() {
                self.switch(id);
            }
    }

    // ---- mouse ----
    /// Focus what the mouse is over. True if a click should then press it.
    fn point(&mut self, s: Spot) -> bool {
        match s {
            Spot::Sheet(c, r) => return self.sheet.as_mut().is_some_and(|s| s.point(c, r)),
            Spot::Episode(i) => {
                let Some(e) = self.episodes.as_mut().filter(|e| e.list.ok().is_some_and(|l| i < l.len())) else { return false };
                e.at = i;
            }
            Spot::Cell(i) => {
                let Some(f) = self.find.as_mut().filter(|f| f.list.ok().is_some_and(|l| i < l.len())) else { return false };
                f.at = i;
            }
            Spot::Btn(i) if i < self.buttons().len() => (self.btn, self.on_bar) = (i, false),
            Spot::Bar => {
                self.on_bar = true;
                return false;
            }
            _ => return false,
        }
        true
    }
    fn drag(&mut self, d: Drag, f: f32) {
        let to = (f as f64 * self.dur).min((self.dur - 2.0).max(0.0));
        self.idle = 0.0;
        if d == Drag::Start && self.loaded && self.scrub.is_none() {
            self.scrub = Some(Scrub { target: to, was_paused: self.paused });
            self.mpv.set("pause", "yes");
        }
        let Some(s) = &mut self.scrub else { return };
        s.target = to;
        if d == Drag::End {
            // Unlike with a controller, a click on the bar leaves a paused film paused.
            let was = s.was_paused;
            self.scrub = None;
            self.seek(to);
            self.mpv.set("pause", if was { "yes" } else { "no" });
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
            let fits = |n: u32, size: u32| n > 0 && size > 0 && n.checked_mul(size).is_some_and(|px| px <= max_side());
            t.interval > 0 && t.thumbnail_count > 0 && fits(t.tile_width, t.width) && fits(t.tile_height, t.height)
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
    fn read_tracks(&self, kind: &str) -> (Vec<Row>, usize) {
        let (mut v, mut sel) = (vec![], 0);
        if kind == "sub" {
            v.push(Row { id: "no".into(), label: "Off".into(), lang: "no".into() });
        }
        if let Some(p) = self.plan.ok().filter(|p| p.converted) {
            let want = if kind == "sub" { "Subtitle" } else { "Audio" };
            for t in p.source.media_streams.iter().filter(|t| t.kind == want) {
                if Some(t.index) == (if kind == "sub" { self.server_sub } else { p.audio }) {
                    sel = v.len();
                }
                let label = t.display_title.clone().unwrap_or_else(|| format!("Track {}", t.index));
                v.push(Row { id: t.index.to_string(), label, lang: t.language.clone().unwrap_or_default() });
            }
            return (v, sel);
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
            v.push(Row { id: g("id").unwrap_or_default(), label, lang });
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
    /// With a converted stream, subtitles come as separate files, fetched when
    /// chosen: having the server extract all of them would take minutes.
    fn show_server_sub(&mut self, index: Option<i64>) {
        self.server_sub = index;
        let Some(p) = self.plan.ok() else { return };
        match index.and_then(|i| p.source.media_streams.iter().find(|s| s.index == i)) {
            Some(s) => self.mpv.command_async(&[
                "sub-add",
                &self.api.subtitle_url(p, s),
                "cached",
                s.display_title.as_deref().unwrap_or("Subtitles"),
                s.language.as_deref().unwrap_or(""),
            ]),
            None => self.mpv.set("sid", "no"),
        }
    }
    fn first_server_sub(&mut self) {
        let Some(p) = self.plan.ok() else { return };
        let want = self.opts.sub_lang.as_str();
        let mut subs = p.source.media_streams.iter().filter(|s| s.kind == "Subtitle");
        let i = match want {
            "no" => None,
            "" => subs.find(|s| s.is_default || s.is_forced),
            l => subs.find(|s| s.language.as_deref() == Some(l)),
        };
        if let Some(i) = i.map(|s| s.index) {
            self.show_server_sub(Some(i));
        }
    }
    fn open_tracks(&mut self, cfg: &Config) {
        let ((a, ai), (mut s, si)) = (self.read_tracks("audio"), self.read_tracks("sub"));
        s.push(Row::new("find", "Find online…"));
        let size = SIZES.iter().position(|s| (s.1 - cfg.sub_scale).abs() < 0.05);
        let mut style: Vec<Row> = SIZES.iter().map(|s| Row::new("", s.0)).collect();
        style.push(Row::new("", "Fix timing…"));
        let o: Vec<Row> = self.mpv.audio_devices().into_iter().map(|(id, label)| Row::new(id, label)).collect();
        let oi = o.iter().position(|t| t.id == cfg.audio_device).unwrap_or(0);
        self.notice = None;
        self.sheet = Some(Sheet::new(vec![
            Col::new(Kind::Audio, "Audio", 430.0, a, Some(ai)),
            Col::new(Kind::Subs, "Subtitles", 440.0, s, Some(si)),
            Col::new(Kind::SubStyle, "Subtitle size", 300.0, style, size),
            Col::new(Kind::Output, "Sound output", 500.0, o, Some(oi)),
        ]));
        self.show();
    }
    fn open_options(&mut self) {
        let Some(p) = self.plan.ok() else { return };
        let speed = self.mpv.get_f64("speed").unwrap_or(1.0);
        let speeds = SPEEDS.iter().map(|s| Row::new(*s, if *s == "1" { "Normal".into() } else { format!("{s}x") })).collect();
        let si = SPEEDS.iter().position(|s| s.parse::<f64>().is_ok_and(|v| (v - speed).abs() < 0.01));
        let pictures = PICTURES.iter().map(|p| Row::new("", p.0)).collect();
        let q = QUALITIES.iter().map(|q| Row::new("", q.0)).collect();
        let qi = QUALITIES.iter().position(|q| q.1 == self.opts.max_bitrate);
        let mut cols = vec![
            Col::new(Kind::Speed, "Speed", 220.0, speeds, si),
            Col::new(Kind::Picture, "Picture", 310.0, pictures, Some(self.picture)),
            Col::new(Kind::Quality, "Quality", 250.0, q, qi),
        ];
        if p.versions.len() > 1 {
            let v = p.versions.iter().map(|(id, n)| Row::new(id, n)).collect();
            let vi = p.versions.iter().position(|v| v.0 == p.source.id);
            cols.push(Col::new(Kind::Version, "Version", 400.0, v, vi));
        }
        let marks = self.chapters();
        if marks.len() > 1 {
            let now = marks.iter().rposition(|c| c.0 <= self.pos + 0.5);
            let rows = marks.iter().map(|(t, n)| Row::new(t.to_string(), format!("{}  {n}", clock(*t)))).collect();
            cols.push(Col::new(Kind::Chapters, "Chapters", 440.0, rows, now));
        }
        self.notice = None;
        self.sheet = Some(Sheet::new(cols));
        self.show();
    }
    fn chapters(&self) -> Vec<(f64, String)> {
        // A converted stream has lost them, but the server remembers.
        let own = self.plan.ok().map(|p| &p.item.chapters).into_iter().flatten();
        let mut v: Vec<(f64, String)> =
            own.map(|c| (c.start_position_ticks as f64 / TICKS, c.name.clone().unwrap_or_default())).collect();
        if v.is_empty() {
            v = read_chapters(&self.mpv);
        }
        v
    }
    fn choose(&mut self, kind: Kind, row: usize, cfg: &mut Config) {
        let Some(sheet) = &mut self.sheet else { return };
        let col = &mut sheet.cols[sheet.col];
        let picked = col.rows[row].clone();
        let converted = self.plan.ok().is_some_and(|p| p.converted);
        if !(picked.id == "find" || (kind == Kind::SubStyle && row >= SIZES.len())) {
            col.chosen = Some(row);
        }
        match kind {
            Kind::SubStyle if row >= SIZES.len() => {
                self.sheet = None;
                self.controls = false;
                self.timing = true;
            }
            Kind::SubStyle => {
                cfg.sub_scale = SIZES[row].1;
                self.mpv.set("sub-scale", &cfg.sub_scale.to_string());
                cfg.save();
            }
            Kind::Output => {
                cfg.audio_device = picked.id;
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
            Kind::Audio => {
                cfg.audio_lang = picked.lang.clone();
                cfg.save();
                self.opts.audio_lang = picked.lang;
                if converted {
                    self.opts.audio = picked.id.parse().ok();
                    self.reopen();
                } else {
                    self.mpv.set("aid", &picked.id);
                }
            }
            Kind::Subs if picked.id == "find" => {
                self.sheet = None;
                let last = [cfg.find_lang.as_str(), cfg.sub_lang.as_str()];
                let lang = last.iter().find_map(|l| FIND_LANGS.iter().position(|f| f == l)).unwrap_or(0);
                self.start_find(lang);
            }
            Kind::Subs => {
                cfg.sub_lang = picked.lang.clone();
                cfg.save();
                self.opts.sub_lang = picked.lang;
                self.sub_pref_until = 0.0;
                if converted {
                    self.show_server_sub(picked.id.parse().ok());
                } else {
                    self.mpv.set("sid", &picked.id);
                }
            }
            Kind::Speed => self.mpv.set("speed", &picked.id),
            Kind::Picture => {
                self.picture = row;
                let (_, crop, keep, zoom) = PICTURES[row];
                self.mpv.set("panscan", crop);
                self.mpv.set("keepaspect", keep);
                self.mpv.set("video-zoom", zoom);
            }
            Kind::Quality => {
                cfg.max_bitrate = QUALITIES[row].1;
                cfg.save();
                if self.opts.max_bitrate != cfg.max_bitrate {
                    self.opts.max_bitrate = cfg.max_bitrate;
                    self.opts.source = self.plan.ok().map(|p| p.source.id.clone());
                    self.reopen();
                }
            }
            Kind::Version => {
                if self.plan.ok().is_some_and(|p| p.source.id != picked.id) {
                    (self.opts.source, self.opts.audio) = (Some(picked.id), None);
                    self.reopen();
                }
            }
            Kind::Chapters => {
                self.sheet = None;
                self.seek(picked.id.parse().unwrap_or(0.0));
            }
            Kind::Sort | Kind::Show | Kind::Genre => {}
        }
    }
    fn timing_key(&mut self, k: Key) {
        let by = match k {
            Key::Left => -0.1,
            Key::Right => 0.1,
            Key::LB => -1.0,
            Key::RB => 1.0,
            Key::X => -self.sub_delay,
            Key::A | Key::B => {
                self.timing = false;
                return;
            }
            _ => return,
        };
        self.sub_delay = ((self.sub_delay + by) * 10.0).round().clamp(-3000.0, 3000.0) / 10.0;
        self.mpv.set("sub-delay", &format!("{:.1}", self.sub_delay));
    }

    // ---- subtitles from the internet ----
    fn start_find(&mut self, lang: usize) {
        let Some(source) = self.plan.ok().map(|p| p.source.id.clone()) else { return };
        let api = self.api.clone();
        let list = Load::start(move || api.find_subs(&source, FIND_LANGS[lang]));
        self.find = Some(Find { lang, list, at: 0, getting: None, error: None });
    }
    fn find_key(&mut self, k: Key, cfg: &mut Config) {
        let Some(f) = &mut self.find else { return };
        // Once asked for, let the server finish; only closing the panel is possible.
        if f.getting.is_some() && k != Key::B {
            return;
        }
        let n = f.list.ok().map_or(0, |l| l.len());
        match k {
            Key::B => self.find = None,
            Key::Left | Key::Right => {
                let to = if k == Key::Left { f.lang.saturating_sub(1) } else { (f.lang + 1).min(FIND_LANGS.len() - 1) };
                if to != f.lang {
                    cfg.find_lang = FIND_LANGS[to].into();
                    cfg.save();
                    self.start_find(to);
                }
            }
            Key::Up => f.at = f.at.saturating_sub(1),
            Key::Down => f.at = (f.at + 1).min(n.saturating_sub(1)),
            Key::A if n > 0 => {
                let Some(p) = self.plan.ok() else { return };
                let known: Vec<String> = p.source.media_streams.iter().filter_map(|s| s.path.clone()).collect();
                let (api, item, source) = (self.api.clone(), p.item.id.clone(), p.source.id.clone());
                let sub = f.list.ok().unwrap()[f.at].id.clone();
                f.error = None;
                f.getting = Some(Load::start(move || api.get_sub(&item, &source, &sub, &known)));
            }
            _ => {}
        }
    }
    fn poll_find(&mut self) {
        let Some(f) = &mut self.find else { return };
        if f.list.poll() {
            crate::load::mark_dirty();
        }
        if !f.getting.as_mut().is_some_and(|g| g.poll()) {
            return;
        }
        let g = f.getting.take().unwrap();
        let Some((streams, index)) = g.ok().cloned() else {
            f.error = g.err().map(Into::into);
            return;
        };
        self.find = None;
        if let Some(p) = self.plan.ok_mut() {
            p.source.media_streams = streams;
        }
        self.sub_pref_until = 0.0;
        self.show_server_sub(Some(index));
        self.notice = Some(("Subtitles added".into(), self.clock + 3.0));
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
            // The place in the list is not known before it has loaded.
            Key::Left | Key::Right if e.at == usize::MAX => {}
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
        let sheet = self.sheet.is_some() || self.episodes.is_some() || self.find.is_some();
        let scrubbing = self.scrub.is_some();
        let c = ui.ease_from("ctl", 0.0, (self.controls && !sheet) as u8 as f32, 12.0);
        let s = ui.ease_from("sheet", 0.0, sheet as u8 as f32, 12.0);
        let resting = self.paused && self.paused_for > 6.0 && !sheet && !scrubbing && !self.asking && !self.timing;
        let r = ui.ease_from("rest", 0.0, resting as u8 as f32, 5.0);

        let shade = Color32::from_black_alpha;
        if c > 0.0 {
            ui.grad_v(rect(0.0, 0.0, w, 300.0), alpha(shade(190), c), CLEAR);
            ui.grad_v(rect(0.0, h - 520.0, w, 520.0), CLEAR, alpha(shade(235), c));
            if self.paused || scrubbing {
                ui.fill(rect(0.0, 0.0, w, h), 0.0, alpha(shade(70), c));
            }
        }
        ui.spot(rect(0.0, 0.0, w, h), Spot::Film);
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
        if c > 0.5 && !scrubbing && ui.over == Some(Spot::Bar) {
            self.draw_peek(ui);
        }
        if c > 0.5 && !sheet {
            ui.back_button(86.0, Spot::Leave);
        }
        if !sheet && !scrubbing && !self.asking {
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
            if let Some(s) = &self.sheet {
                s.draw(ui);
            } else if self.find.is_some() {
                self.draw_find(ui);
            } else if self.episodes.is_some() {
                self.draw_episodes(ui);
            }
        });
        if self.timing {
            let at = match self.sub_delay {
                d if d > 0.04 => format!("Subtitles {d:.1} s later"),
                d if d < -0.04 => format!("Subtitles {:.1} s earlier", -d),
                _ => "Subtitles in their own time".into(),
            };
            let r = Rect::from_center_size(pos2(w / 2.0, 130.0), vec2(620.0, 100.0));
            ui.fill(r, 16.0, Color32::from_rgba_unmultiplied(24, 24, 30, 240));
            ui.cover(None);
            ui.spot(Rect::from_min_max(r.min, pos2(r.left() + 100.0, r.bottom())), Spot::Key(Key::Left));
            ui.spot(Rect::from_min_max(pos2(r.right() - 100.0, r.top()), r.max), Spot::Key(Key::Right));
            ui.text(pos2(r.left() + 40.0, r.center().y - 22.0), 0.0, "‹", 36.0, Heavy, WHITE);
            ui.text(pos2(r.right() - 40.0, r.center().y - 22.0), 1.0, "›", 36.0, Heavy, WHITE);
            ui.text(r.center() - vec2(0.0, 18.0), 0.5, &at, 29.0, Semi, WHITE);
            ui.grad_v(rect(0.0, h - 110.0, w, 110.0), CLEAR, shade(220));
            ui.hints(&[(Glyph::Shoulders, "One second"), (Glyph::X, "Reset"), (Glyph::A, "Done")]);
        }
        if self.asking {
            ui.fill(rect(0.0, 0.0, w, h), 0.0, shade(225));
            ui.cover(None);
            ui.text(pos2(w / 2.0, h * 0.36), 0.5, "Are you still watching?", 58.0, Heavy, WHITE);
            if let Some(n) = &plan.next {
                let s = format!("Next: {}", n.episode_label());
                ui.text_max(pos2(w / 2.0, h * 0.36 + 88.0), 0.5, &s, 28.0, Regular, DIM, 1200.0);
            }
            ui.hints(&[(Glyph::A, "Keep watching"), (Glyph::B, "Stop")]);
        }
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
        ui.spot(Rect::from_min_max(pos2(b.left(), b.top() - 26.0), pos2(b.right(), b.bottom() + 18.0)), Spot::Bar);
        let k = pos2(b.left() + b.width() * f, b.center().y);
        ui.p.circle_filled(k, 11.0 + t * 5.0, if t > 0.5 { WHITE } else { ACCENT });
        ui.text(pos2(ui.w - MARGIN, b.center().y - 16.0), 1.0, &clock(self.dur - shown), 27.0, Semi, WHITE);
    }
    fn draw_buttons(&self, ui: &mut Ui) {
        let btns = self.buttons();
        let y = ui.h - 104.0;
        let split = btns.iter().position(|b| matches!(b, Btn::Next | Btn::Episodes | Btn::Tracks | Btn::Options)).unwrap_or(0);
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
            Btn::Options => (Icon::Options, "Options"),
        };
        let mut x = MARGIN + 28.0;
        for (i, b) in btns[..split].iter().enumerate() {
            let t = ui.ease(("pb", i), on(i), 20.0);
            let (icon, label) = look(*b);
            let c = pos2(x, y);
            ui.spot(Rect::from_center_size(c, vec2(96.0, 96.0)), Spot::Btn(i));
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
            ui.spot(r.expand(5.0), Spot::Btn(i));
            ui.fill(r.expand(t * 3.0), 33.0, Color32::from_white_alpha((t * 255.0) as u8));
            ui.icon(icon, pos2(r.left() + 42.0, y), 32.0, fg);
            ui.p.galley(pos2(r.left() + 70.0, y - g.size().y / 2.0), g, fg);
            x = r.left() - 14.0;
        }
    }
    /// The time under the mouse, with its picture if there is one.
    fn draw_peek(&self, ui: &mut Ui) {
        let b = self.bar_rect(ui);
        let f = ((ui.pointer.x - b.left()) / b.width()).clamp(0.0, 1.0);
        let at = f as f64 * self.dur;
        let mut y = b.top() - 74.0;
        if let (Some((name, t)), Some(plan)) = (self.trickplay(), self.plan.ok()) {
            let i = ((at * 1000.0 / t.interval as f64) as u32).min(t.thumbnail_count - 1);
            let (iw, ih) = (320.0, 320.0 * t.height as f32 / t.width as f32);
            let x = (b.left() + b.width() * f - iw / 2.0).min(ui.w - MARGIN - iw).max(MARGIN);
            let (url, tile) = self.frame(plan, name, t, i);
            ui.sprite(rect(x, b.top() - 40.0 - ih, iw, ih), &url, tile, 8.0, 1.0);
            y = b.top() - 66.0;
        }
        let c = pos2((b.left() + b.width() * f).min(ui.w - MARGIN - 160.0).max(MARGIN + 160.0), y);
        ui.fill(Rect::from_center_size(c, vec2(130.0, 42.0)), 8.0, WHITE);
        ui.text(c - vec2(0.0, 16.0), 0.5, &clock(at), 26.0, Heavy, BG);
    }
    /// The sheet that holds preview frame `i`, and its place on it.
    fn frame(&self, plan: &PlayPlan, name: &str, t: &Trickplay, i: u32) -> (String, Rect) {
        let per = t.tile_width * t.tile_height;
        let (sheet, k) = (i / per, i % per);
        let (tw, th) = (t.width as f32, t.height as f32);
        let tile = rect((k % t.tile_width) as f32 * tw, (k / t.tile_width) as f32 * th, tw, th);
        (self.api.trickplay_url(plan, name, sheet), tile)
    }
    /// Row of preview frames around the scrub position, the chosen one larger.
    fn draw_strip(&self, ui: &mut Ui) {
        let Some(s) = &self.scrub else { return };
        let b = self.bar_rect(ui);
        let f = if self.dur > 0.0 { (s.target / self.dur) as f32 } else { 0.0 };
        let Some((name, t)) = self.trickplay() else {
            let c = pos2((b.left() + b.width() * f).min(ui.w - MARGIN - 60.0).max(MARGIN + 60.0), b.top() - 74.0);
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
            let (url, tile) = self.frame(plan, name, t, i as u32);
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
            let over = ui.over == Some(Spot::Skip);
            let bw = ui.button(pos2(ui.w - MARGIN - g.size().x - 112.0, y), Some(Icon::Next), label, if over { 1.0 } else { 1.0 - controls });
            ui.spot(rect(ui.w - MARGIN - g.size().x - 112.0, y, bw, 68.0), Spot::Skip);
            if controls > 0.5 && !ui.mouse {
                ui.text(pos2(ui.w - MARGIN - g.size().x - 130.0, y + 20.0), 1.0, &format!("Press {}", ui.name(Glyph::X)), 22.0, Regular, alpha(DIM, controls));
            }
        } else if let (Some(_), Some(n)) = (self.credits(), &plan.next) {
            let r = rect(ui.w - MARGIN - 640.0, y - 110.0, 640.0, 180.0);
            ui.fill(r, 14.0, Color32::from_rgba_unmultiplied(24, 24, 30, 240));
            ui.spot(r, Spot::Skip);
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
            if controls < 0.5 || ui.over == Some(Spot::Skip) {
                ui.ring(r.shrink(3.0), 11.0, 1.0);
            }
        }
    }
    fn draw_find(&self, ui: &mut Ui) {
        let Some(f) = &self.find else { return };
        let (top, w) = (ui.h - 600.0, 1300.0);
        ui.cover(Some(Key::B));
        ui.spot(rect(0.0, top - 30.0, ui.w, 630.0), Spot::Nothing);
        ui.spot(rect(MARGIN + w - 330.0, top - 6.0, 165.0, 60.0), Spot::Key(Key::Left));
        ui.spot(rect(MARGIN + w - 165.0, top - 6.0, 175.0, 60.0), Spot::Key(Key::Right));
        ui.text(pos2(MARGIN, top), 0.0, "Find subtitles", 38.0, Heavy, WHITE);
        ui.text(pos2(MARGIN + w, top + 4.0), 1.0, &format!("‹  {}  ›", language(FIND_LANGS[f.lang])), 30.0, Semi, WHITE);
        let say = |s: &str| {
            ui.para(pos2(MARGIN, top + 90.0), s, 27.0, Regular, DIM, w, 3);
        };
        match (f.list.ok(), f.list.err()) {
            (Some(l), _) if l.is_empty() => {
                say("Nothing found in this language. If that is always so, the server may have no subtitle service set up.");
            }
            (Some(l), _) => {
                let view = rect(MARGIN, top + 64.0, w, 440.0);
                let max = l.len() as f32 * 72.0 - 432.0;
                let scroll = ui.scroll(("find", f.lang), f.at.saturating_sub(4) as f32 * 72.0, max, 18.0, view, 144.0);
                let first = (scroll / 72.0).round() as usize;
                for (i, s) in l.iter().enumerate().skip(first).take(6) {
                    let r = rect(MARGIN, top + 68.0 + (i - first) as f32 * 72.0, w, 64.0);
                    ui.spot(r.expand(4.0), Spot::Cell(i));
                    let on = (i == f.at) as u8 as f32;
                    ui.fill(r, 10.0, alpha(WHITE, on));
                    let mut facts = vec![s.provider_name.clone().unwrap_or_default()];
                    if s.is_hash_match == Some(true) {
                        facts.insert(0, "Best match".into());
                    }
                    if s.hearing_impaired == Some(true) {
                        facts.push("With sound descriptions".into());
                    }
                    if let Some(n) = s.download_count.filter(|n| *n > 0) {
                        facts.push(format!("{n} downloads"));
                    }
                    facts.retain(|f| !f.is_empty());
                    let fw = ui.text(
                        pos2(r.right() - 24.0, r.top() + 19.0), 1.0, &facts.join("  ·  "), 22.0, Regular,
                        if i == f.at { BG } else { DIM },
                    );
                    let name = s.name.as_deref().unwrap_or("Untitled");
                    let fg = if i == f.at { BG } else { WHITE };
                    ui.text_max(pos2(r.left() + 24.0, r.top() + 16.0), 0.0, name, 26.0, Semi, fg, w - fw - 80.0);
                }
            }
            (_, Some(e)) => say(e),
            _ => ui.spinner(pos2(MARGIN + w / 2.0, top + 220.0), 34.0),
        }
        if f.getting.is_some() {
            ui.fill(rect(0.0, top + 60.0, ui.w, 450.0), 0.0, Color32::from_black_alpha(170));
            ui.spinner(pos2(MARGIN + w / 2.0, top + 220.0), 34.0);
        }
        if let Some(e) = &f.error {
            ui.text_max(pos2(MARGIN, ui.h - 58.0), 0.0, e, 24.0, Semi, ACCENT, 1000.0);
        }
        ui.hints(&[(Glyph::A, "Use"), (Glyph::B, "Close")]);
    }
    fn draw_episodes(&mut self, ui: &mut Ui) {
        let current = self.plan.ok().map(|p| p.item.id.clone()).unwrap_or_default();
        let api = self.api.clone();
        let Some(e) = &mut self.episodes else { return };
        e.list.poll();
        let top = ui.h - 560.0;
        ui.cover(Some(Key::B));
        ui.spot(rect(0.0, top - 30.0, ui.w, 590.0), Spot::Nothing);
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
    let area = rect(0.0, y, ui.w, ch);
    let scroll = ui.scroll_x(("eps", first), (at as f32 * (cw + gap)).min(max), max, 14.0, area, cw + gap);
    for (i, e) in list.iter().enumerate() {
        let r = rect(MARGIN + i as f32 * (cw + gap) - scroll, y, cw, ch);
        if r.right() < -20.0 || r.left() > ui.w + 20.0 {
            continue;
        }
        ui.spot(rect(r.left(), r.top(), cw + gap / 2.0, ch + 170.0), Spot::Episode(i));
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
    ui.arrows(("eps", first), area);
}

fn read_chapters(mpv: &Mpv) -> Vec<(f64, String)> {
    let one = |c: &Value| (c["time"].as_f64().unwrap_or(0.0), c["title"].as_str().unwrap_or("").to_string());
    mpv.json("chapter-list").iter().map(one).collect()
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
