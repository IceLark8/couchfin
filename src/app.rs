//! Screens: connect, sign in, browse, details. The player lives in player.rs.
use crate::api::{self, Api, Found, Item, Login, Page, QuickConnect, ServerInfo, User};
use crate::config::Config;
use crate::input::{In, Key};
use crate::load::{Load, mark_dirty};
use crate::osk::{Osk, OskEvent};
use crate::player::{Out, Player, QUALITIES, episode_row, minutes};
use crate::sheet::{Col, Kind, Row, Sheet};
use crate::ui::*;
use crate::update::{self, Offer, Progress};
use anyhow::{Result, anyhow};
use egui::{Color32, pos2, vec2};
use serde_json::Value;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const CARD: (f32, f32) = (416.0, 234.0);
const POSTER: (f32, f32) = (220.0, 330.0);
const GAP: f32 = 26.0;

// ---- connect ----
struct Connect {
    found: Load<Vec<Found>>,
    osk: Option<Osk>,
    at: usize,
    trying: Option<Load<(String, ServerInfo)>>,
    error: Option<String>,
}
impl Connect {
    fn new() -> Self {
        Self { found: Load::start(api::discover), osk: None, at: 0, trying: None, error: None }
    }
}

// ---- sign in ----
#[derive(PartialEq)]
enum Ask {
    Name,
    Password,
}
struct SignIn {
    quick: Load<QuickConnect>,
    wait: Option<Load<Login>>,
    users: Load<Vec<User>>,
    at: usize,
    osk: Option<(Ask, Osk)>,
    name: String,
    login: Option<Load<Login>>,
    error: Option<String>,
    /// Set when this screen closes, so that a code entered later signs no one in.
    gone: Arc<AtomicBool>,
}
impl Drop for SignIn {
    fn drop(&mut self) {
        self.gone.store(true, Ordering::Relaxed);
    }
}
impl SignIn {
    fn new(api: &Api) -> Self {
        let (a, b) = (api.clone(), api.clone());
        Self {
            quick: Load::start(move || a.quick_start()),
            wait: None,
            users: Load::start(move || b.public_users()),
            at: 0,
            osk: None,
            name: String::new(),
            login: None,
            error: None,
            gone: Default::default(),
        }
    }
}

// ---- browse ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tab {
    Search,
    Home,
    Movies,
    Shows,
    Collections,
    Settings,
}
const TABS: [(Tab, &str); 6] = [
    (Tab::Search, "Search"),
    (Tab::Home, "Home"),
    (Tab::Movies, "Movies"),
    (Tab::Shows, "Shows"),
    (Tab::Collections, "Collections"),
    (Tab::Settings, "Settings"),
];
const SORTS: [(&str, &str); 4] = [
    ("SortName", "A to Z"),
    ("DateCreated,SortName&sortOrder=Descending", "Recently added"),
    ("PremiereDate,SortName&sortOrder=Descending", "Release date"),
    ("CommunityRating,SortName&sortOrder=Descending", "Rating"),
];
const SHOWS: [(&str, &str); 5] = [
    ("", "Everything"),
    ("&isPlayed=false", "Not watched"),
    ("&isPlayed=true", "Watched"),
    ("&filters=IsResumable", "Started"),
    ("&isFavorite=true", "My List"),
];
struct Grid {
    kind: &'static str,
    items: Vec<Item>,
    total: Option<usize>,
    load: Option<Load<Page>>,
    error: Option<String>,
    sort: usize,
    show: usize,
    genre: String,
    genres: Option<Load<Vec<String>>>,
    at: usize,
    /// The filter panel, while open.
    sheet: Option<Sheet>,
}
impl Grid {
    fn new(kind: &'static str) -> Self {
        Self { kind, items: vec![], total: None, load: None, error: None, sort: 0, show: 0, genre: String::new(), genres: None, at: 0, sheet: None }
    }
    fn more(&mut self, api: &Api) {
        if self.load.is_some() || self.error.is_some() || self.total.is_some_and(|t| self.items.len() >= t) {
            return;
        }
        if self.genres.is_none() && self.kind != "BoxSet" {
            let (a, kind) = (api.clone(), self.kind);
            self.genres = Some(Load::start(move || a.genres(kind)));
        }
        let (api, kind, sort, n) = (api.clone(), self.kind, SORTS[self.sort].0, self.items.len());
        let (show, genre) = (SHOWS[self.show].0, self.genre.clone());
        self.load = Some(Load::start(move || api.library(kind, sort, show, &genre, n)));
    }
    /// Start over with the current sorting and filters.
    fn restart(&mut self) {
        (self.items, self.total, self.load, self.error, self.at) = (vec![], None, None, None, 0);
    }
    fn open_sheet(&mut self) {
        let rows = |l: &[(&str, &str)]| l.iter().map(|s| Row::new("", s.1)).collect();
        let mut cols = vec![Col::new(Kind::Sort, "Sort by", 380.0, rows(&SORTS), Some(self.sort))];
        if self.kind != "BoxSet" {
            cols.push(Col::new(Kind::Show, "Show", 380.0, rows(&SHOWS), Some(self.show)));
            let mut g = vec![Row::new("", "All genres")];
            let known = self.genres.as_ref().and_then(|g| g.ok()).map_or(&[][..], |v| v);
            g.extend(known.iter().map(|n| Row::new(n, n)));
            let at = g.iter().position(|r| r.id == self.genre);
            cols.push(Col::new(Kind::Genre, "Genre", 520.0, g, at));
        }
        self.sheet = Some(Sheet::new(cols));
    }
    fn sheet_key(&mut self, k: Key) {
        let Some(s) = &mut self.sheet else { return };
        if matches!(k, Key::B | Key::X) {
            self.sheet = None;
            return;
        }
        let Some((kind, row)) = s.key(k) else { return };
        let col = &mut s.cols[s.col];
        col.chosen = Some(row);
        match kind {
            Kind::Sort => self.sort = row,
            Kind::Show => self.show = row,
            _ => self.genre = col.rows[row].id.clone(),
        }
        self.restart();
    }
    /// What the list is narrowed to, for the heading.
    fn summary(&self) -> String {
        let mut v = vec![SORTS[self.sort].1];
        if self.show > 0 {
            v.push(SHOWS[self.show].1);
        }
        if !self.genre.is_empty() {
            v.push(&self.genre);
        }
        v.join("  ·  ")
    }
    fn poll(&mut self) {
        if let Some(g) = &mut self.genres {
            g.poll();
        }
        let Some(l) = &mut self.load else { return };
        if !l.poll() {
            return;
        }
        if let Some(e) = l.err() {
            self.error = Some(e.into());
        } else if let Some(p) = l.ok_mut() {
            let got = std::mem::take(&mut p.items);
            // An empty page means the count was off; stop asking.
            self.total = Some(if got.is_empty() { self.items.len() } else { p.total_record_count });
            self.items.extend(got);
        }
        self.load = None;
    }
}
struct Search {
    osk: Osk,
    asked: String,
    typed: f64,
    load: Option<Load<Vec<Item>>>,
    items: Vec<Item>,
    in_results: bool,
    at: usize,
}
struct Browse {
    tab: Tab,
    in_nav: bool,
    rows: Load<Vec<(String, Vec<Item>)>>,
    /// Refreshed rows replace the old ones without a loading screen.
    fresh: Option<Load<Vec<(String, Vec<Item>)>>>,
    row: usize,
    cols: Vec<usize>,
    movies: Grid,
    shows: Grid,
    sets: Grid,
    search: Search,
    set_at: usize,
    /// Outputs, once asked for, and the row picked while the list is open.
    outputs: Load<Vec<(String, String)>>,
    picking: Option<usize>,
    testing: Option<Load<String>>,
    heard: Option<Result<String, String>>,
}

impl Browse {
    /// The library page that is open, if one is.
    fn grid(&mut self) -> Option<&mut Grid> {
        match self.tab {
            Tab::Movies => Some(&mut self.movies),
            Tab::Shows => Some(&mut self.shows),
            Tab::Collections => Some(&mut self.sets),
            _ => None,
        }
    }
}

// ---- details ----
#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Buttons,
    Seasons,
    Episodes,
    Similar,
}
#[derive(Clone, Copy, PartialEq)]
enum Act {
    Play,
    Restart,
    List,
    Watched,
    Version,
}
struct Details {
    /// Tells this page's scrolling from others.
    id: u64,
    item: Item,
    full: Load<Item>,
    similar: Load<Vec<Item>>,
    next: Option<Load<Option<Item>>>,
    seasons: Option<Load<Vec<Item>>>,
    season: usize,
    want_season: Option<String>,
    episodes: Option<Load<Vec<Item>>>,
    ep: usize,
    want_ep: Option<String>,
    zone: Zone,
    btn: usize,
    sim: usize,
    version: usize,
}
impl Details {
    fn new(api: &Api, item: Item) -> Self {
        // An episode opens its series page, on that episode.
        let id = if item.is_episode() { item.series_id.clone().unwrap_or(item.id.clone()) } else { item.id.clone() };
        let series = item.is_series() || item.is_episode();
        let set = item.is_set();
        let (want_season, want_ep) =
            if item.is_episode() { (item.season_id.clone(), Some(item.id.clone())) } else { (None, None) };
        let item = if item.is_episode() {
            Item {
                id: id.clone(),
                kind: "Series".into(),
                name: item.series_name.clone().unwrap_or_default(),
                backdrop_image_tags: vec![],
                ..item
            }
        } else {
            item
        };
        let mut d = Self {
            id: next_id(),
            full: load(api, &id, |a, id| a.item(id)),
            similar: load(api, &id, if set { Api::children } else { Api::similar }),
            next: None,
            seasons: series.then(|| load(api, &id, |a, id| a.seasons(id))),
            season: 0,
            want_season,
            episodes: None,
            ep: 0,
            zone: if want_ep.is_some() {
                Zone::Episodes
            } else if set {
                Zone::Similar
            } else {
                Zone::Buttons
            },
            want_ep,
            btn: 0,
            sim: 0,
            version: 0,
            item,
        };
        d.load_next(api);
        d
    }
    fn load_next(&mut self, api: &Api) {
        if self.item.is_series() {
            self.next = Some(load(api, &self.item.id, |a, id| a.next_for_series(id)));
        }
    }
    fn load_episodes(&mut self, api: &Api) {
        let Some(s) = self.seasons.as_ref().and_then(|s| s.ok()).and_then(|s| s.get(self.season)) else { return };
        let (api, series, season) = (api.clone(), self.item.id.clone(), s.id.clone());
        self.episodes = Some(Load::start(move || api.episodes(&series, &season)));
    }
    /// Watched marks and progress change while playing.
    fn refresh(&mut self, api: &Api) {
        self.full = load(api, &self.item.id, |a, id| a.item(id));
        self.want_ep = self.episodes.as_ref().and_then(|e| e.ok()).and_then(|e| e.get(self.ep)).map(|e| e.id.clone());
        self.load_next(api);
        self.load_episodes(api);
    }
    fn acts(&self) -> Vec<(Act, Icon, String)> {
        let i = &self.item;
        let mut v = vec![];
        if i.is_set() {
            // A collection is only a way to its titles.
        } else if i.is_series() {
            let label = match self.next.as_ref().and_then(|n| n.ok()) {
                Some(Some(e)) => {
                    let n = match (e.parent_index_number, e.index_number) {
                        (Some(s), Some(n)) => format!(" S{s}:E{n}"),
                        _ => String::new(),
                    };
                    format!("{}{n}", if e.position() > 0.0 { "Resume" } else { "Play" })
                }
                _ => "Play".into(),
            };
            v.push((Act::Play, Icon::Play, label));
        } else if i.position() > 0.0 {
            v.push((Act::Play, Icon::Play, "Resume".into()));
            v.push((Act::Restart, Icon::Restart, "From the beginning".into()));
        } else {
            v.push((Act::Play, Icon::Play, "Play".into()));
        }
        let fav = i.user_data.is_favorite;
        v.push((Act::List, if fav { Icon::Check } else { Icon::Plus }, "My List".into()));
        let seen = i.user_data.played;
        v.push((
            Act::Watched,
            if seen { Icon::Check } else { Icon::Eye },
            if seen { "Watched" } else { "Mark watched" }.into(),
        ));
        if let Some(s) = i.media_sources.get(self.version).filter(|_| i.media_sources.len() > 1) {
            v.push((Act::Version, Icon::Episodes, format!("Version: {}", s.label(&i.name))));
        }
        v
    }
    fn n_seasons(&self) -> usize {
        self.seasons.as_ref().and_then(|s| s.ok()).map_or(0, |s| s.len())
    }
    fn source(&self) -> Option<String> {
        self.item.media_sources.get(self.version).filter(|_| self.version > 0).map(|s| s.id.clone())
    }
    fn zones(&self) -> Vec<Zone> {
        let mut z = vec![Zone::Buttons];
        if self.seasons.as_ref().and_then(|s| s.ok()).is_some_and(|s| s.len() > 1) {
            z.push(Zone::Seasons);
        }
        if self.episodes.as_ref().and_then(|e| e.ok()).is_some_and(|e| !e.is_empty()) {
            z.push(Zone::Episodes);
        }
        if self.similar.ok().is_some_and(|s| !s.is_empty()) {
            z.push(Zone::Similar);
        }
        z
    }
}

fn load<T: Send + 'static>(api: &Api, id: &str, f: impl FnOnce(&Api, &str) -> Result<T> + Send + 'static) -> Load<T> {
    let (api, id) = (api.clone(), id.to_string());
    Load::start(move || f(&api, &id))
}

/// Like `load`, for changes that must reach the server in order.
fn save(api: &Api, id: &str, f: impl FnOnce(&Api, &str) -> Result<Value> + Send + 'static) -> Load<Value> {
    let (api, id) = (api.clone(), id.to_string());
    Load::queued(move || f(&api, &id).map_err(|e| anyhow!("Not saved: {e}")))
}

/// Getting a newer version of the app.
enum Upd {
    Idle,
    /// Whether someone asked and wants to hear that there is none.
    Looking(Load<Option<Offer>>, bool),
    /// On screen since when; `None` while waiting for a good moment.
    Asking(Offer, Option<f64>),
    Getting(Offer, Load<()>, Arc<Progress>),
}

enum Screen {
    Connect(Connect),
    SignIn(SignIn),
    Main { browse: Box<Browse>, details: Vec<Details> },
}
enum Go {
    /// Item, where to start, which of its files.
    Play(String, Option<f64>, Option<String>),
    Open(Item),
    Close,
    /// Load the home rows again after a failure.
    Reload,
    SignOut,
    Server,
    Update,
    Quit,
}

pub struct App {
    cfg: Config,
    api: Option<Api>,
    screen: Screen,
    pub player: Option<Player>,
    after_stop: Option<Load<Value>>,
    /// Fire-and-forget changes; failures are shown, not swallowed.
    saving: Vec<Load<Value>>,
    check: Option<Load<User>>,
    first_try: Option<Load<(String, ServerInfo)>>,
    toast: Option<(String, f64)>,
    clock: f64,
    asking_quit: bool,
    new_server: bool,
    upd: Upd,
    /// What the last look for updates found, for Settings.
    upd_note: String,
    next_look: f64,
    last_input: f64,
    pub quit: bool,
    /// Start again after quitting.
    pub restart: bool,
}

impl App {
    pub fn new(cfg: Config, server: Option<String>) -> Self {
        let mut a = Self {
            cfg,
            api: None,
            screen: Screen::Connect(Connect::new()),
            player: None,
            after_stop: None,
            saving: vec![],
            check: None,
            first_try: None,
            toast: None,
            clock: 0.0,
            asking_quit: false,
            new_server: true,
            upd: Upd::Idle,
            upd_note: String::new(),
            next_look: 3.0,
            last_input: 0.0,
            quit: false,
            restart: false,
        };
        // Versions up to 0.3.0 left the sign-in in their log.
        let log = crate::config::dir().join("player.log");
        if !a.cfg.token.is_empty() && std::fs::read(&log).is_ok_and(|l| String::from_utf8_lossy(&l).contains(&a.cfg.token)) {
            let _ = std::fs::remove_file(log);
        }
        let asked = server.filter(|s| s.trim_end_matches('/') != a.cfg.server);
        if asked.is_none() && !a.cfg.server.is_empty() && !a.cfg.token.is_empty() {
            let mut api = Api::new(&a.cfg.server, &a.cfg.device_id);
            api.token = a.cfg.token.clone();
            api.user = a.cfg.user.clone();
            let b = api.clone();
            a.check = Some(Load::start(move || b.me()));
            a.enter(api);
        } else {
            // On the server itself this skips the address question entirely.
            let s = asked
                .or_else(|| (!a.cfg.server.is_empty()).then(|| a.cfg.server.clone()))
                .unwrap_or_else(|| "127.0.0.1:8096".into());
            let id = a.cfg.device_id.clone();
            a.first_try = Some(Load::start(move || Api::resolve(&s, &id)));
        }
        a
    }
    fn enter(&mut self, api: Api) {
        let b = api.clone();
        self.screen = Screen::Main {
            browse: Box::new(Browse {
                tab: Tab::Home,
                in_nav: false,
                rows: Load::start(move || b.home()),
                fresh: None,
                row: 0,
                cols: vec![],
                movies: Grid::new("Movie"),
                shows: Grid::new("Series"),
                sets: Grid::new("BoxSet"),
                search: Search {
                    osk: Osk::new("", false),
                    asked: String::new(),
                    typed: 0.0,
                    load: None,
                    items: vec![],
                    in_results: false,
                    at: 0,
                },
                set_at: 0,
                outputs: Load::start(crate::mpv::list_audio_devices),
                picking: None,
                testing: None,
                heard: None,
            }),
            details: vec![],
        };
        self.api = Some(api);
        self.new_server = true;
    }
    fn to_sign_in(&mut self, base: &str) {
        let api = Api::new(base, &self.cfg.device_id);
        self.screen = Screen::SignIn(SignIn::new(&api));
        self.api = Some(api);
        self.new_server = true;
    }
    fn signed_in(&mut self, l: Login) {
        let Some(mut api) = self.api.clone() else { return };
        api.token = l.access_token.clone();
        api.user = l.user.clone();
        // The sign-in being replaced would otherwise stay valid for ever.
        if !self.cfg.token.is_empty() && self.cfg.token != l.access_token {
            let mut old = Api::new(&self.cfg.server, &self.cfg.device_id);
            old.token = self.cfg.token.clone();
            self.saving.push(Load::queued(move || Ok(old.logout().unwrap_or_default())));
        }
        self.check = None;
        self.cfg.server = api.base.clone();
        self.cfg.token = l.access_token;
        self.cfg.user = l.user;
        if !self.cfg.save() {
            self.say("Your settings could not be saved, so you will have to sign in again next time");
        }
        self.enter(api);
    }
    fn say(&mut self, s: impl Into<String>) {
        self.toast = Some((s.into(), self.clock + 4.0));
        mark_dirty();
    }
    pub fn shutdown(&mut self) {
        // Give the server a moment to store where the film was left.
        if let Some(p) = self.player.take() {
            self.finish(p);
        }
        for _ in 0..40 {
            self.saving.retain_mut(|l| !l.poll());
            if self.after_stop.as_mut().is_none_or(|l| l.poll() || !l.pending()) && self.saving.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    fn finish(&mut self, mut p: Player) {
        if let Out::Exit(l) = p.exit() {
            self.after_stop = l;
        }
    }

    // ---- update ----
    pub fn update(&mut self, inputs: &[In], dt: f32) {
        self.clock += dt as f64;
        if self.toast.as_ref().is_some_and(|t| t.1 < self.clock) {
            self.toast = None;
            mark_dirty();
        }
        self.background();
        self.look_for_updates(!inputs.is_empty());

        if let Some(p) = &mut self.player {
            if let Out::Exit(l) = p.update(inputs, dt, &mut self.cfg) {
                self.after_stop = l;
                self.player = None;
                mark_dirty();
                if self.after_stop.is_none() {
                    self.refresh();
                }
            }
            return;
        }
        for i in inputs {
            if self.update_key(i) {
                continue;
            }
            if self.asking_quit {
                match i {
                    In::Key(Key::A, _) => self.quit = true,
                    In::Key(Key::B, _) => self.asking_quit = false,
                    _ => {}
                }
                continue;
            }
            // Pointing moves the focus; a click also confirms.
            let i = match i {
                In::Over(s) => {
                    self.point(*s, false);
                    continue;
                }
                In::Click(s) if self.point(*s, true) => &In::Key(Key::A, 0),
                i => i,
            };
            let go = match &mut self.screen {
                Screen::Connect(_) => self.connect_key(i),
                Screen::SignIn(_) => self.sign_in_key(i),
                Screen::Main { .. } => self.main_key(i),
            };
            if let Some(g) = go {
                self.go(g);
            }
        }
    }

    fn go(&mut self, g: Go) {
        match g {
            Go::Play(id, at, source) => {
                let Some(api) = self.api.clone() else { return };
                match Player::new(api, &self.cfg, id, at, source) {
                    Ok(p) => self.player = Some(p),
                    Err(e) => self.say(format!("{e:#}")),
                }
            }
            Go::Open(i) => {
                if let (Screen::Main { details, .. }, Some(api)) = (&mut self.screen, &self.api) {
                    details.push(Details::new(api, i));
                }
            }
            Go::Close => {
                if let Screen::Main { details, .. } = &mut self.screen {
                    details.pop();
                }
            }
            Go::Reload => {
                if let (Screen::Main { browse, .. }, Some(api)) = (&mut self.screen, self.api.clone()) {
                    browse.rows = Load::start(move || api.home());
                }
            }
            Go::SignOut => {
                if let Some(api) = self.api.clone() {
                    let base = api.base.clone();
                    self.saving.push(Load::queued(move || {
                        api.logout().map_err(|e| {
                            anyhow!("Signed out here, but the server still lists this device: {e}")
                        })
                    }));
                    self.check = None;
                    self.cfg.token.clear();
                    self.cfg.user = User::default();
                    self.cfg.save();
                    let _ = std::fs::remove_file(crate::config::dir().join("player.log"));
                    self.to_sign_in(&base);
                }
            }
            Go::Server => {
                self.check = None;
                self.screen = Screen::Connect(Connect::new());
            }
            Go::Update if matches!(self.upd, Upd::Idle) => {
                self.upd = Upd::Looking(Load::start(update::check), true);
            }
            Go::Update => {}
            Go::Quit => self.asking_quit = true,
        }
    }
    fn refresh(&mut self) {
        let Some(api) = &self.api else { return };
        if let Screen::Main { browse, details } = &mut self.screen {
            let b = api.clone();
            browse.fresh = Some(Load::start(move || b.home()));
            for d in details {
                d.refresh(api);
            }
        }
    }

    /// Collect everything that finished on other threads.
    fn background(&mut self) {
        if self.after_stop.as_mut().is_some_and(|l| l.poll()) {
            self.after_stop = None;
            self.refresh();
        }
        let mut failed = None;
        self.saving.retain_mut(|l| {
            let done = l.poll();
            if let Some(e) = l.err() {
                failed = Some(e.to_string());
            }
            !done
        });
        if let Some(f) = failed {
            self.say(f);
        }
        if self.check.as_mut().is_some_and(|c| c.poll()) {
            let c = self.check.take().unwrap();
            // Only a refused token means signing in again; a sleeping server does not.
            if c.err().is_some_and(|e| e.contains("Not signed in")) {
                let base = self.cfg.server.clone();
                self.to_sign_in(&base);
            }
        }
        if self.first_try.as_mut().is_some_and(|c| c.poll()) {
            let c = self.first_try.take().unwrap();
            if let (Some((base, _)), Screen::Connect(_)) = (c.ok(), &self.screen) {
                let base = base.clone();
                self.to_sign_in(&base);
            }
        }
        let clock = self.clock;
        match &mut self.screen {
            Screen::Connect(c) => {
                c.found.poll();
                if c.trying.as_mut().is_some_and(|t| t.poll()) {
                    let t = c.trying.take().unwrap();
                    if let Some((base, _)) = t.ok() {
                        let base = base.clone();
                        self.to_sign_in(&base);
                    } else {
                        c.error = t.err().map(Into::into);
                    }
                }
            }
            Screen::SignIn(s) => {
                s.users.poll();
                let Some(api) = &self.api else { return };
                if s.quick.poll()
                    && let Some(q) = s.quick.ok() {
                        #[cfg(feature = "testpad")]
                        eprintln!("quick connect code {}", q.code);
                        let (a, secret, gone) = (api.clone(), q.secret.clone(), s.gone.clone());
                        s.wait = Some(Load::start(move || a.quick_wait(&secret, &gone)));
                    }
                let mut done = None;
                if s.wait.as_mut().is_some_and(|w| w.poll()) {
                    let w = s.wait.take().unwrap();
                    match w.ok() {
                        Some(l) => done = Some(l.clone()),
                        None => {
                            // Expired: get a new code.
                            let a = api.clone();
                            s.quick = Load::start(move || {
                                std::thread::sleep(std::time::Duration::from_secs(2));
                                a.quick_start()
                            });
                        }
                    }
                }
                if s.login.as_mut().is_some_and(|w| w.poll()) {
                    let w = s.login.take().unwrap();
                    match w.ok() {
                        Some(l) => done = Some(l.clone()),
                        None => s.error = w.err().map(Into::into),
                    }
                }
                if let Some(l) = done {
                    self.signed_in(l);
                }
            }
            Screen::Main { browse: b, details } => {
                let Some(api) = &self.api else { return };
                b.rows.poll();
                if b.outputs.poll() || b.picking == Some(usize::MAX) {
                    if let Some(l) = b.outputs.ok().filter(|_| b.picking.is_some()) {
                        b.picking = Some(l.iter().position(|d| d.0 == self.cfg.audio_device).unwrap_or(0));
                    } else if b.outputs.err().is_some() {
                        b.picking = None;
                    }
                }
                if b.testing.as_mut().is_some_and(|t| t.poll()) {
                    let t = b.testing.take().unwrap();
                    b.heard = match (t.ok(), t.err()) {
                        (Some(s), _) => Some(Ok(s.clone())),
                        (_, e) => Some(Err(e.unwrap_or("").to_string())),
                    };
                }
                if b.fresh.as_mut().is_some_and(|f| f.poll()) {
                    let f = b.fresh.take().unwrap();
                    if f.ok().is_some() {
                        // Stay on the same row and title if they still exist.
                        let old = b.rows.ok().and_then(|r| {
                            let (t, items) = r.get(b.row)?;
                            Some((t.clone(), items.get(*b.cols.get(b.row)?)?.id.clone()))
                        });
                        b.rows = f;
                        let rows = b.rows.ok().unwrap();
                        b.cols = vec![0; rows.len()];
                        b.row = b.row.min(rows.len().saturating_sub(1));
                        if let Some((t, id)) = old
                            && let Some(r) = rows.iter().position(|r| r.0 == t) {
                                b.row = r;
                                b.cols[r] = rows[r].1.iter().position(|i| i.id == id).unwrap_or(0);
                            }
                    }
                }
                if let Some(r) = b.rows.ok() {
                    b.cols.resize(r.len(), 0);
                }
                for g in [&mut b.movies, &mut b.shows, &mut b.sets] {
                    g.poll();
                }
                match b.tab {
                    Tab::Movies if b.movies.at + 40 > b.movies.items.len() => b.movies.more(api),
                    Tab::Collections if b.sets.at + 40 > b.sets.items.len() => b.sets.more(api),
                    Tab::Shows if b.shows.at + 40 > b.shows.items.len() => b.shows.more(api),
                    _ => {}
                }
                let s = &mut b.search;
                if s.load.as_mut().is_some_and(|l| l.poll()) {
                    let mut l = s.load.take().unwrap();
                    s.items = l.ok_mut().map(std::mem::take).unwrap_or_default();
                    s.at = 0;
                    s.in_results &= !s.items.is_empty();
                }
                let q = s.osk.text.trim().to_string();
                if s.load.is_none() && q != s.asked && clock - s.typed > 0.25 {
                    s.asked = q.clone();
                    if q.is_empty() {
                        s.items.clear();
                        s.in_results = false;
                    } else {
                        s.load = Some(load(api, &q, |a, q| a.search(q)));
                    }
                    mark_dirty();
                }
                for d in details {
                    if d.full.poll()
                        && let Some(f) = d.full.ok() {
                            d.item = f.clone();
                        }
                    d.similar.poll();
                    if let Some(n) = &mut d.next {
                        n.poll();
                    }
                    if d.seasons.as_mut().is_some_and(|s| s.poll()) {
                        let list = d.seasons.as_ref().and_then(|s| s.ok()).map_or(&[][..], |v| v);
                        d.season = match &d.want_season {
                            Some(w) => list.iter().position(|s| s.id == *w),
                            // Specials come first in the list, but are rarely wanted first.
                            None => list.iter().position(|s| s.index_number != Some(0)),
                        }
                        .unwrap_or(0);
                        d.load_episodes(api);
                    }
                    if d.episodes.as_mut().is_some_and(|e| e.poll()) {
                        let list = d.episodes.as_ref().and_then(|e| e.ok()).map_or(&[][..], |v| v);
                        d.ep = match d.want_ep.take() {
                            Some(w) => list.iter().position(|e| e.id == w).unwrap_or(0),
                            None => 0,
                        };
                    }
                }
            }
        }
    }

    // ---- new versions ----
    fn look_for_updates(&mut self, busy: bool) {
        if busy {
            self.last_input = self.clock;
        }
        if self.cfg.auto_update && self.clock > self.next_look && matches!(self.upd, Upd::Idle) {
            self.next_look = self.clock + 24.0 * 3600.0;
            self.upd = Upd::Looking(Load::start(update::check), false);
        }
        match &mut self.upd {
            Upd::Looking(l, asked) => {
                if !l.poll() {
                    return;
                }
                let (asked, found) = (*asked, l.ok().cloned());
                let failed = l.err().map(String::from);
                self.upd = Upd::Idle;
                match found.flatten() {
                    Some(o) => {
                        self.upd_note = format!("{} is available", o.version);
                        if !update::can_install() {
                            if asked {
                                self.say("This copy can't update itself. Get the new version from github.com/IceLark8/couchfin");
                            }
                        } else if asked {
                            self.upd = Upd::Asking(o, Some(self.clock));
                        } else if o.version != self.cfg.declined {
                            self.upd = Upd::Asking(o, None);
                        }
                    }
                    None if asked => {
                        self.upd_note = failed.unwrap_or_else(|| "This is the latest version".into());
                    }
                    None => {}
                }
                mark_dirty();
            }
            // Never over a film, and not in the middle of pressing buttons.
            Upd::Asking(_, since @ None) => {
                let quiet = self.clock - self.last_input > 1.5;
                if quiet && self.player.is_none() && !self.asking_quit && matches!(self.screen, Screen::Main { .. }) {
                    *since = Some(self.clock);
                    mark_dirty();
                }
            }
            Upd::Getting(_, l, _) => {
                if !l.poll() {
                    return;
                }
                let failed = l.err().map(String::from);
                self.upd = Upd::Idle;
                match failed {
                    None => (self.restart, self.quit) = (true, true),
                    Some(e) if e == "Cancelled" => {}
                    Some(e) => self.say(format!("Not updated. {e}.")),
                }
            }
            _ => {}
        }
    }
    /// True when the key was for the update window.
    fn update_key(&mut self, i: &In) -> bool {
        let In::Key(k, held) = i else { return !matches!(self.upd, Upd::Idle | Upd::Looking(..) | Upd::Asking(_, None)) };
        match &self.upd {
            Upd::Asking(o, Some(since)) => {
                match k {
                    // The window may have appeared just before the press.
                    Key::A if *held == 0 && self.clock - since > 0.7 => {
                        let (o, p) = (o.clone(), Arc::new(Progress::default()));
                        let (o2, p2) = (o.clone(), p.clone());
                        self.upd = Upd::Getting(o, Load::start(move || o2.install(&p2)), p);
                    }
                    Key::B => {
                        self.cfg.declined = o.version.clone();
                        self.cfg.save();
                        self.upd = Upd::Idle;
                    }
                    _ => {}
                }
                true
            }
            Upd::Getting(_, _, p) => {
                if *k == Key::B {
                    p.cancel.store(true, Ordering::Relaxed);
                }
                true
            }
            _ => false,
        }
    }
    fn draw_update(&self, ui: &mut Ui) {
        let (o, progress) = match &self.upd {
            Upd::Asking(o, Some(_)) => (o, None),
            Upd::Getting(o, _, p) => (o, Some(p)),
            _ => return,
        };
        ui.fill(rect(0.0, 0.0, ui.w, ui.h), 0.0, Color32::from_black_alpha(190));
        let notes = ui.layout(&o.notes, 26.0, Regular, dim(), 780.0, 7);
        let h = 330.0 + notes.size().y;
        let r = egui::Rect::from_center_size(pos2(ui.w / 2.0, ui.h / 2.0), vec2(900.0, h));
        let x = r.left() + 60.0;
        ui.fill(r, 18.0, panel());
        ui.cover(None);
        ui.text(pos2(x, r.top() + 50.0), 0.0, &format!("Couchfin {} is available", o.version), 44.0, Heavy, ink());
        let have = format!("You have {}. The download is {} MB.", env!("CARGO_PKG_VERSION"), (o.size() >> 20).max(1));
        ui.text(pos2(x, r.top() + 114.0), 0.0, &have, 24.0, Regular, faint());
        ui.p.galley(pos2(x, r.top() + 166.0), notes, dim());
        let y = r.bottom() - 118.0;
        let Some(p) = progress else {
            let w = ui.button(pos2(x, y), None, "Update now", 1.0);
            let no = format!("Press {} for not now", ui.name(Glyph::B));
            let nw = ui.text(pos2(x + w + 40.0, y + 18.0), 0.0, &no, 26.0, Regular, dim());
            ui.spot(rect(x, y, w, 68.0), Spot::Key(Key::A));
            ui.spot(rect(x + w + 20.0, y, nw + 40.0, 68.0), Spot::Key(Key::B));
            return;
        };
        let t = p.got.load(Ordering::Relaxed) as f32 / o.size().max(1) as f32;
        let say = if p.cancel.load(Ordering::Relaxed) {
            "Stopping…"
        } else if t < 1.0 {
            &format!("Downloading. Press {} to cancel.", ui.name(Glyph::B))
        } else {
            "Installing. Couchfin will restart by itself."
        };
        let w = ui.text(pos2(x, y), 0.0, say, 26.0, Regular, dim());
        ui.spot(rect(x, y - 16.0, w, 60.0), Spot::Key(Key::B));
        ui.bar(rect(x, y + 50.0, 780.0, 8.0), t.min(1.0));
    }

    // ---- mouse ----
    /// Focus what the mouse is over. True if a click should then press it.
    /// Lists may have changed since they were drawn, so every place is checked.
    fn point(&mut self, s: Spot, click: bool) -> bool {
        let (b, d) = match &mut self.screen {
            Screen::Connect(c) => {
                return match (s, &mut c.osk) {
                    (Spot::Osk(r, k), Some(o)) => o.point(r, k),
                    (Spot::Row(i), None) if i < c.found.ok().map_or(0, |f| f.len()) + 2 => {
                        c.at = i;
                        true
                    }
                    _ => false,
                };
            }
            Screen::SignIn(p) => {
                return match (s, &mut p.osk) {
                    (Spot::Osk(r, k), Some((_, o))) => o.point(r, k),
                    (Spot::Row(i), None) if i < p.users.ok().map_or(0, |u| u.len()) + 2 => {
                        p.at = i;
                        true
                    }
                    _ => false,
                };
            }
            Screen::Main { browse, details } => (browse, details.last_mut()),
        };
        if let Some(d) = d {
            match s {
                Spot::Btn(i) if i < d.acts().len() => (d.zone, d.btn) = (Zone::Buttons, i),
                Spot::Season(i) => {
                    // Not on pointing alone, because it loads the episodes.
                    if let Some(api) = self.api.as_ref().filter(|_| click && i < d.n_seasons()) {
                        d.zone = Zone::Seasons;
                        set_season(d, i, api);
                    }
                    return false;
                }
                Spot::Episode(i) if d.episodes.as_ref().and_then(|e| e.ok()).is_some_and(|e| i < e.len()) => {
                    (d.zone, d.ep) = (Zone::Episodes, i);
                }
                Spot::Similar(i) if d.similar.ok().is_some_and(|l| i < l.len()) => (d.zone, d.sim) = (Zone::Similar, i),
                _ => return false,
            }
            return true;
        }
        match s {
            Spot::Nav(i) => {
                if click {
                    (b.tab, b.in_nav, b.picking) = (TABS[i].0, false, None);
                }
                return false;
            }
            Spot::Sheet(c, r) => return b.grid().and_then(|g| g.sheet.as_mut()).is_some_and(|s| s.point(c, r)),
            Spot::Row(i) => match &mut b.picking {
                Some(at) if b.outputs.ok().is_some_and(|l| i < l.len()) => *at = i,
                None if i < SETTINGS => b.set_at = i,
                _ => return false,
            },
            Spot::Card(r, i) => {
                let there = b.rows.ok().and_then(|l| l.get(r)).is_some_and(|l| i < l.1.len());
                if !there || r >= b.cols.len() {
                    return false;
                }
                (b.row, b.cols[r]) = (r, i);
            }
            Spot::Cell(i) if b.tab == Tab::Search && i < b.search.items.len() => {
                (b.search.in_results, b.search.at) = (true, i);
            }
            Spot::Cell(i) => match b.grid() {
                Some(g) if i < g.items.len() => g.at = i,
                _ => return false,
            },
            Spot::Osk(r, c) if b.search.osk.point(r, c) => b.search.in_results = false,
            _ => return false,
        }
        b.in_nav = false;
        true
    }

    // ---- input per screen ----
    fn connect_key(&mut self, i: &In) -> Option<Go> {
        let Screen::Connect(c) = &mut self.screen else { return None };
        if c.trying.is_some() {
            return None;
        }
        let id = self.cfg.device_id.clone();
        if let Some(o) = &mut c.osk {
            match o.input(i) {
                OskEvent::Done => {
                    let s = o.text.clone();
                    c.error = None;
                    c.trying = Some(Load::start(move || Api::resolve(&s, &id)));
                }
                OskEvent::Cancel => c.osk = None,
                _ => {}
            }
            return None;
        }
        let found = c.found.ok().map_or(0, |f| f.len());
        match i {
            In::Key(Key::Up, _) => c.at = c.at.saturating_sub(1),
            In::Key(Key::Down, _) => c.at = (c.at + 1).min(found + 1),
            In::Key(Key::B, _) => return Some(Go::Quit),
            In::Key(Key::A, _) => {
                c.error = None;
                if c.at < found {
                    let s = c.found.ok()?[c.at].address.clone();
                    c.trying = Some(Load::start(move || Api::resolve(&s, &id)));
                } else if c.at == found {
                    c.osk = Some(Osk::new(self.cfg.server.trim_start_matches("http://"), false));
                } else {
                    c.found = Load::start(api::discover);
                }
            }
            _ => {}
        }
        None
    }

    fn sign_in_key(&mut self, i: &In) -> Option<Go> {
        let Screen::SignIn(s) = &mut self.screen else { return None };
        if s.login.is_some() {
            return None;
        }
        if let Some((ask, o)) = &mut s.osk {
            match o.input(i) {
                OskEvent::Done if *ask == Ask::Name => {
                    if !o.text.trim().is_empty() {
                        s.name = o.text.trim().into();
                        s.osk = Some((Ask::Password, Osk::new("", true)));
                    }
                }
                OskEvent::Done => {
                    let (api, n, p) = (self.api.clone()?, s.name.clone(), o.text.clone());
                    s.error = None;
                    s.login = Some(Load::start(move || api.login(&n, &p)));
                }
                OskEvent::Cancel => {
                    s.osk = None;
                    s.error = None;
                }
                _ => {}
            }
            return None;
        }
        let users = s.users.ok().map_or(0, |u| u.len());
        match i {
            In::Key(Key::Up, _) => s.at = s.at.saturating_sub(1),
            In::Key(Key::Down, _) => s.at = (s.at + 1).min(users + 1),
            In::Key(Key::B, _) => return Some(Go::Server),
            In::Key(Key::A, _) => {
                s.error = None;
                if s.at < users {
                    s.name = s.users.ok()?[s.at].name.clone();
                    s.osk = Some((Ask::Password, Osk::new("", true)));
                } else if s.at == users {
                    s.osk = Some((Ask::Name, Osk::new("", false)));
                } else {
                    return Some(Go::Server);
                }
            }
            _ => {}
        }
        None
    }

    fn main_key(&mut self, i: &In) -> Option<Go> {
        let Screen::Main { browse, details } = &mut self.screen else { return None };
        let api = self.api.as_ref()?;
        // On a keyboard, plain X and Y stand in for the face buttons,
        // except where letters are being typed.
        let typing = details.is_empty() && browse.tab == Tab::Search && !browse.in_nav && !browse.search.in_results;
        let mapped = match i {
            In::Text(t) if !typing => match t.to_lowercase().as_str() {
                "x" | "ч" => In::Key(Key::X, 0),
                "y" | "н" => In::Key(Key::Y, 0),
                _ => return None,
            },
            In::Erase if !typing => In::Key(Key::B, 0),
            o => o.clone(),
        };
        if let Some(d) = details.last_mut() {
            return details_key(d, &mapped, api, &mut self.saving);
        }
        browse_key(browse, &mapped, self.clock, &mut self.cfg)
    }

    // ---- drawing ----
    pub fn draw(&mut self, ui: &mut Ui) {
        set_light(self.cfg.light && self.player.is_none());
        if std::mem::take(&mut self.new_server) {
            ui.reset_images();
            ui.api = self.api.clone();
        }
        if let Some(p) = &mut self.player {
            p.draw(ui);
        } else {
            let api = self.api.clone();
            match &mut self.screen {
                Screen::Connect(c) => draw_connect(ui, c, self.first_try.is_some()),
                Screen::SignIn(s) => draw_sign_in(ui, s, api.as_ref().map_or("", |a| &a.base)),
                Screen::Main { browse, details } => {
                    let Some(api) = api else { return };
                    match details.last_mut() {
                        Some(d) => draw_details(ui, d, &api),
                        None => {
                            let upd = match &self.upd {
                                Upd::Looking(..) => "Looking…",
                                _ => &self.upd_note,
                            };
                            draw_browse(ui, browse, &api, &self.cfg, upd)
                        }
                    }
                }
            }
        }
        if self.asking_quit {
            ui.fill(rect(0.0, 0.0, ui.w, ui.h), 0.0, Color32::from_black_alpha(190));
            let c = pos2(ui.w / 2.0, ui.h / 2.0);
            ui.fill(egui::Rect::from_center_size(c, vec2(720.0, 250.0)), 18.0, panel());
            ui.text(c - vec2(0.0, 75.0), 0.5, "Exit Couchfin?", 44.0, Heavy, ink());
            ui.cover(Some(Key::B));
            ui.spot(egui::Rect::from_center_size(c, vec2(720.0, 250.0)), Spot::Nothing);
            let w = ui.button(c + vec2(-176.0, 20.0), None, "Exit", 1.0);
            ui.spot(egui::Rect::from_min_size(c + vec2(-176.0, 20.0), vec2(w, 68.0)), Spot::Key(Key::A));
            let stay = format!("Press {} to stay", ui.name(Glyph::B));
            ui.text(c + vec2(130.0, 37.0), 0.5, &stay, 26.0, Regular, dim());
            ui.spot(egui::Rect::from_center_size(c + vec2(130.0, 54.0), vec2(280.0, 68.0)), Spot::Key(Key::B));
        }
        if self.player.is_none() {
            self.draw_update(ui);
        }
        if let Some((t, _)) = &self.toast {
            let g = ui.layout(t, 26.0, Semi, WHITE, 1200.0, 2);
            let r = egui::Rect::from_center_size(pos2(ui.w / 2.0, ui.h - 120.0), g.size() + vec2(56.0, 32.0));
            ui.fill(r, 12.0, Color32::from_rgb(52, 52, 62));
            ui.p.galley(r.min + vec2(28.0, 16.0), g, WHITE);
        }
    }
}

fn browse_key(b: &mut Browse, i: &In, clock: f64, cfg: &mut Config) -> Option<Go> {
    let tab_at = TABS.iter().position(|t| t.0 == b.tab).unwrap();
    let turn = |b: &mut Browse, by: i32| {
        let n = (tab_at as i32 + by).clamp(0, TABS.len() as i32 - 1) as usize;
        b.tab = TABS[n].0;
    };
    let panel = b.movies.sheet.is_some() || b.shows.sheet.is_some() || b.sets.sheet.is_some() || b.picking.is_some();
    match i {
        In::Key(Key::LB | Key::RB, _) if panel => return None,
        In::Key(Key::LB, _) => {
            turn(b, -1);
            return None;
        }
        In::Key(Key::RB, _) => {
            turn(b, 1);
            return None;
        }
        _ => {}
    }
    if b.in_nav {
        match i {
            In::Key(Key::Left, _) => turn(b, -1),
            In::Key(Key::Right, _) => turn(b, 1),
            In::Key(Key::Down | Key::A, _) => b.in_nav = false,
            In::Key(Key::B, _) if b.tab != Tab::Home => b.tab = Tab::Home,
            In::Key(Key::B, _) => return Some(Go::Quit),
            _ => {}
        }
        return None;
    }
    match b.tab {
        Tab::Home => {
            let Some(rows) = b.rows.ok() else {
                match i {
                    In::Key(Key::A, _) if b.rows.err().is_some() => return Some(Go::Reload),
                    In::Key(Key::Up | Key::B, _) => b.in_nav = true,
                    _ => {}
                }
                return None;
            };
            let Some((title, items)) = rows.get(b.row) else {
                b.in_nav = matches!(i, In::Key(Key::Up | Key::B, _));
                return None;
            };
            let col = &mut b.cols[b.row];
            let item = &items[(*col).min(items.len() - 1)];
            match i {
                In::Key(Key::Left, _) => *col = col.saturating_sub(1),
                In::Key(Key::Right, _) => *col = (*col + 1).min(items.len() - 1),
                In::Key(Key::Down, _) => b.row = (b.row + 1).min(rows.len() - 1),
                // Holding up stops at the first row instead of jumping to the menu.
                In::Key(Key::Up, n) if b.row == 0 => b.in_nav = *n == 0,
                In::Key(Key::Up, _) => b.row -= 1,
                In::Key(Key::B, _) if b.row > 0 || *col > 0 => {
                    b.row = 0;
                    b.cols[0] = 0;
                }
                In::Key(Key::B, _) => b.in_nav = true,
                // These rows mean "carry on", so confirm starts playing.
                In::Key(Key::A, _) if matches!(title.as_str(), "Continue Watching" | "Next Up") => {
                    return Some(Go::Play(item.id.clone(), None, None));
                }
                In::Key(Key::A | Key::Y, _) => return Some(Go::Open(item.clone())),
                _ => {}
            }
        }
        Tab::Movies | Tab::Shows | Tab::Collections => {
            let g = match b.tab {
                Tab::Movies => &mut b.movies,
                Tab::Shows => &mut b.shows,
                _ => &mut b.sets,
            };
            let n = g.items.len();
            match i {
                In::Key(k, _) if g.sheet.is_some() => g.sheet_key(*k),
                In::Key(Key::X, _) => g.open_sheet(),
                In::Key(Key::A, _) if g.error.is_some() => g.error = None,
                In::Key(Key::B, _) => {
                    if g.at >= COLS {
                        g.at = 0;
                    } else {
                        b.in_nav = true;
                    }
                }
                In::Key(Key::Up, r) if g.at < COLS => b.in_nav = *r == 0,
                In::Key(Key::A, _) => return g.items.get(g.at).cloned().map(Go::Open),
                In::Key(k, _) => g.at = grid_move(g.at, n, COLS, *k),
                _ => {}
            }
        }
        Tab::Search => {
            let s = &mut b.search;
            if s.in_results {
                match i {
                    In::Key(Key::B, _) => s.in_results = false,
                    In::Key(Key::Left, _) if s.at.is_multiple_of(FOUND_COLS) => s.in_results = false,
                    In::Key(Key::Up, r) if s.at < FOUND_COLS => b.in_nav = *r == 0,
                    In::Key(Key::A, _) => return s.items.get(s.at).cloned().map(Go::Open),
                    In::Key(k, _) => s.at = grid_move(s.at, s.items.len(), FOUND_COLS, *k),
                    _ => {}
                }
                return None;
            }
            match s.osk.input(i) {
                OskEvent::Changed => s.typed = clock,
                OskEvent::Leave(Key::Right) | OskEvent::Done if !s.items.is_empty() => s.in_results = true,
                OskEvent::Leave(Key::Up) | OskEvent::Cancel => b.in_nav = true,
                _ => {}
            }
        }
        Tab::Settings => return settings_key(b, i, cfg),
    }
    None
}

const SETTINGS: usize = 12;
const ASK_AFTER: [u32; 4] = [3, 5, 1, 0];
fn settings_key(b: &mut Browse, i: &In, cfg: &mut Config) -> Option<Go> {
    let In::Key(k, _) = i else { return None };
    if let Some(at) = &mut b.picking {
        let list = b.outputs.ok().map_or(&[][..], |v| v);
        match k {
            Key::Up => *at = at.saturating_sub(1),
            Key::Down => *at = (*at + 1).min(list.len().saturating_sub(1)),
            Key::B => b.picking = None,
            Key::A => {
                if let Some((name, _)) = list.get(*at) {
                    cfg.audio_device = name.clone();
                    cfg.save();
                    test_sound(b, cfg);
                }
                b.picking = None;
            }
            _ => {}
        }
        return None;
    }
    match k {
        Key::Up if b.set_at == 0 => b.in_nav = true,
        Key::Up => b.set_at -= 1,
        Key::Down => b.set_at = (b.set_at + 1).min(SETTINGS - 1),
        Key::B => b.in_nav = true,
        Key::A | Key::Left | Key::Right if matches!(b.set_at, 1 | 3..=7) => {
            // Left goes back through the choices; the others go forward.
            let turn = |at: usize, n: usize| if *k == Key::Left { (at + n - 1) % n } else { (at + 1) % n };
            match b.set_at {
                1 => cfg.stereo = !cfg.stereo,
                3 => {
                    let at = QUALITIES.iter().position(|q| q.1 == cfg.max_bitrate).unwrap_or(0);
                    cfg.max_bitrate = QUALITIES[turn(at, QUALITIES.len())].1;
                }
                4 => cfg.auto_skip = !cfg.auto_skip,
                5 => {
                    let at = ASK_AFTER.iter().position(|a| *a == cfg.ask_after).unwrap_or(0);
                    cfg.ask_after = ASK_AFTER[turn(at, ASK_AFTER.len())];
                }
                6 => cfg.light = !cfg.light,
                _ => cfg.auto_update = !cfg.auto_update,
            }
            cfg.save();
        }
        Key::A => match b.set_at {
            0 => {
                // Ask again each time, because TVs and headsets come and go.
                b.outputs = Load::start(crate::mpv::list_audio_devices);
                b.picking = Some(usize::MAX);
            }
            2 => test_sound(b, cfg),
            8 => return Some(Go::Update),
            9 => return Some(Go::SignOut),
            10 => return Some(Go::Server),
            _ => return Some(Go::Quit),
        },
        _ => {}
    }
    None
}
fn test_sound(b: &mut Browse, cfg: &Config) {
    if b.testing.is_none() {
        let (d, s) = (cfg.audio_device.clone(), cfg.stereo);
        b.heard = None;
        b.testing = Some(Load::start(move || crate::mpv::test_sound(&d, s)));
    }
}

const COLS: usize = 7;
const FOUND_COLS: usize = 4;
fn grid_move(at: usize, n: usize, cols: usize, k: Key) -> usize {
    if n == 0 {
        return 0;
    }
    match k {
        Key::Left if !at.is_multiple_of(cols) => at - 1,
        Key::Right if at % cols + 1 < cols && at + 1 < n => at + 1,
        Key::Up if at >= cols => at - cols,
        // From a full row onto a shorter last row, land on its last title.
        Key::Down if at / cols < (n - 1) / cols => (at + cols).min(n - 1),
        _ => at,
    }
}

fn details_key(d: &mut Details, i: &In, api: &Api, saving: &mut Vec<Load<Value>>) -> Option<Go> {
    let In::Key(k, _) = i else { return None };
    let zones = d.zones();
    let z = zones.iter().position(|z| *z == d.zone).unwrap_or(0);
    let n_seasons = d.n_seasons();
    match k {
        Key::B => return Some(Go::Close),
        Key::Up => d.zone = zones[z.saturating_sub(1)],
        Key::Down => d.zone = zones[(z + 1).min(zones.len() - 1)],
        Key::LB | Key::RB if n_seasons > 1 => {
            let to = if *k == Key::LB { d.season.saturating_sub(1) } else { (d.season + 1).min(n_seasons - 1) };
            set_season(d, to, api);
        }
        Key::X if d.zone == Zone::Episodes => {
            // Toggle watched on the focused episode, shown at once.
            let ep = d.ep;
            let e = d.episodes.as_mut()?.ok_mut()?.get_mut(ep)?;
            let on = !e.user_data.played;
            e.user_data.played = on;
            saving.push(save(api, &e.id, move |a, id| a.set_played(id, on)));
        }
        Key::Left | Key::Right => {
            let step = |at: usize, n: usize| {
                if *k == Key::Left { at.saturating_sub(1) } else { (at + 1).min(n.saturating_sub(1)) }
            };
            match zones[z] {
                Zone::Buttons => d.btn = step(d.btn, d.acts().len()),
                Zone::Seasons => set_season(d, step(d.season, n_seasons), api),
                Zone::Episodes => d.ep = step(d.ep, d.episodes.as_ref()?.ok()?.len()),
                Zone::Similar => d.sim = step(d.sim, d.similar.ok()?.len()),
            }
        }
        Key::A => match zones[z] {
            Zone::Buttons => {
                let acts = d.acts();
                match acts[d.btn.min(acts.len() - 1)].0 {
                    Act::Play if d.item.is_series() => {
                        let e = d.next.as_ref()?.ok()?.as_ref()?;
                        return Some(Go::Play(e.id.clone(), None, None));
                    }
                    Act::Play => return Some(Go::Play(d.item.id.clone(), None, d.source())),
                    Act::Restart => return Some(Go::Play(d.item.id.clone(), Some(0.0), d.source())),
                    Act::Version => d.version = (d.version + 1) % d.item.media_sources.len().max(1),
                    Act::List => {
                        let on = !d.item.user_data.is_favorite;
                        d.item.user_data.is_favorite = on;
                        saving.push(save(api, &d.item.id, move |a, id| a.set_favorite(id, on)));
                    }
                    Act::Watched => {
                        let on = !d.item.user_data.played;
                        d.item.user_data.played = on;
                        d.item.user_data.playback_position_ticks = 0;
                        saving.push(save(api, &d.item.id, move |a, id| a.set_played(id, on)));
                    }
                }
            }
            Zone::Seasons => d.zone = Zone::Episodes,
            Zone::Episodes => return Some(Go::Play(d.episodes.as_ref()?.ok()?.get(d.ep)?.id.clone(), None, None)),
            Zone::Similar => return Some(Go::Open(d.similar.ok()?.get(d.sim)?.clone())),
        },
        _ => {}
    }
    None
}
fn set_season(d: &mut Details, to: usize, api: &Api) {
    if to != d.season {
        d.season = to;
        d.ep = 0;
        d.want_ep = None;
        d.load_episodes(api);
    }
}

// ---------------------------------------------------------------- drawing

fn wordmark(ui: &Ui, at: egui::Pos2, size: f32) {
    let w = ui.text(at, 0.0, "couch", size, Heavy, ink());
    ui.text(at + vec2(w, 0.0), 0.0, "fin", size, Heavy, ACCENT);
}
fn list_row(ui: &mut Ui, k: &str, i: usize, at: usize, x: f32, y: f32, w: f32, main: &str, sub: &str) {
    let t = ui.ease((k, i), (i == at) as u8 as f32, 22.0);
    let r = rect(x, y, w, 82.0);
    ui.spot(r.expand(4.0), Spot::Row(i));
    ui.fill(r.expand(t * 3.0), 12.0, tint(24).lerp_to_gamma(ink(), t));
    ui.text_max(pos2(x + 30.0, y + 23.0), 0.0, main, 29.0, Semi, ink().lerp_to_gamma(paper(), t), w * 0.6);
    ui.text_max(pos2(r.right() - 30.0, y + 27.0), 1.0, sub, 22.0, Regular, dim().lerp_to_gamma(panel(), t), w * 0.36);
}

fn draw_connect(ui: &mut Ui, c: &Connect, first: bool) {
    ui.fill(rect(0.0, 0.0, ui.w, ui.h), 0.0, paper());
    wordmark(ui, pos2(MARGIN, 60.0), 40.0);
    if first {
        ui.spinner(pos2(ui.w / 2.0, ui.h / 2.0), 34.0);
        return;
    }
    let x = ui.w / 2.0 - 520.0;
    if let Some(o) = &c.osk {
        ui.text(pos2(x, 220.0), 0.0, "Server address", 50.0, Heavy, ink());
        ui.text(pos2(x, 290.0), 0.0, "The same address you open Jellyfin with in a browser", 26.0, Regular, dim());
        o.draw(ui, x, 350.0, 1040.0, true, "192.168.1.20:8096");
    } else {
        ui.text(pos2(x, 220.0), 0.0, "Choose your Jellyfin server", 50.0, Heavy, ink());
        let found = c.found.ok().cloned().unwrap_or_default();
        let sub = if c.found.pending() {
            "Looking on your network…"
        } else if found.is_empty() {
            "None found on this network. Enter the address instead."
        } else {
            "Found on your network"
        };
        ui.text(pos2(x, 290.0), 0.0, sub, 26.0, Regular, dim());
        let mut rows: Vec<(String, String)> = found
            .iter()
            .map(|f| {
                let from = f.from.as_ref().map(|ip| format!("  (answer from {ip})")).unwrap_or_default();
                (f.name.clone(), f.address.clone() + &from)
            })
            .collect();
        rows.push(("Enter an address".into(), String::new()));
        rows.push(("Search again".into(), String::new()));
        for (i, (a, b)) in rows.iter().enumerate() {
            list_row(ui, "srv", i, c.at, x, 360.0 + i as f32 * 98.0, 1040.0, a, b);
        }
    }
    if c.trying.is_some() {
        ui.spinner(pos2(x + 1010.0, 250.0), 24.0);
    }
    if let Some(e) = &c.error {
        ui.para(pos2(x, 850.0), e, 26.0, Semi, ACCENT, 1040.0, 2);
    }
    if c.osk.is_some() {
        ui.hints(&[(Glyph::Start, "Connect"), (Glyph::X, "Delete"), (Glyph::B, "Back")]);
    } else {
        ui.hints(&[(Glyph::A, "Choose"), (Glyph::B, "Exit")]);
    }
}

fn draw_sign_in(ui: &mut Ui, s: &SignIn, base: &str) {
    ui.fill(rect(0.0, 0.0, ui.w, ui.h), 0.0, paper());
    wordmark(ui, pos2(MARGIN, 60.0), 40.0);
    if let Some((ask, o)) = &s.osk {
        let x = ui.w / 2.0 - 520.0;
        let (t, p) = match ask {
            Ask::Name => ("What's your user name?".to_string(), "User name"),
            Ask::Password => (format!("Password for {}", s.name), "Leave empty if there is none"),
        };
        ui.text_max(pos2(x, 220.0), 0.0, &t, 50.0, Heavy, ink(), 1040.0);
        o.draw(ui, x, 330.0, 1040.0, true, p);
        if s.login.is_some() {
            ui.spinner(pos2(x + 1010.0, 250.0), 24.0);
        }
        if let Some(e) = &s.error {
            ui.para(pos2(x, 350.0 + Osk::HEIGHT + 14.0), e, 26.0, Semi, ACCENT, 1040.0, 2);
        }
        let done = if *ask == Ask::Name { "Next" } else { "Sign in" };
        ui.hints(&[(Glyph::Start, done), (Glyph::X, "Delete"), (Glyph::B, "Back")]);
        return;
    }
    let mid = ui.w / 2.0;
    ui.text(pos2(MARGIN, 220.0), 0.0, "Sign in", 60.0, Heavy, ink());
    ui.text_max(pos2(MARGIN, 300.0), 0.0, base, 26.0, Regular, faint(), mid - 200.0);
    if api::exposed(base) {
        let s = "Not encrypted: others on the way could read your password";
        ui.text_max(pos2(MARGIN, 336.0), 0.0, s, 24.0, Semi, ACCENT, mid - 200.0);
    }
    let users = s.users.ok().cloned().unwrap_or_default();
    let mut rows: Vec<String> = users.iter().map(|u| u.name.clone()).collect();
    rows.push("Type user name and password".into());
    rows.push("Use another server".into());
    // Long user lists scroll with the selection.
    let area = rect(0.0, 370.0, mid, 600.0);
    let max = rows.len() as f32 * 98.0 - 588.0;
    let first = (ui.scroll("usr", s.at.saturating_sub(4) as f32 * 98.0, max, 18.0, area, 98.0) / 98.0).round() as usize;
    for (i, r) in rows.iter().enumerate().skip(first).take(6) {
        list_row(ui, "usr", i, s.at, MARGIN, 380.0 + (i - first) as f32 * 98.0, mid - MARGIN - 90.0, r, "");
    }
    let card = rect(mid + 30.0, 220.0, ui.w - MARGIN - mid - 30.0, 560.0);
    ui.fill(card, 20.0, panel());
    let x = card.left() + 56.0;
    ui.text(pos2(x, card.top() + 50.0), 0.0, "Or use your phone", 38.0, Heavy, ink());
    match (s.quick.ok(), s.quick.err()) {
        (Some(q), _) => {
            ui.para(
                pos2(x, card.top() + 116.0),
                "Where you're already signed in to Jellyfin, open your profile, choose Quick Connect and enter this code.",
                26.0,
                Regular,
                dim(),
                card.width() - 112.0,
                4,
            );
            let mut dx = x;
            for ch in q.code.chars() {
                ui.fill(rect(dx, card.top() + 290.0, 96.0, 130.0), 12.0, tint(22));
                ui.text(pos2(dx + 48.0, card.top() + 312.0), 0.5, &ch.to_string(), 72.0, Heavy, ink());
                dx += 110.0;
            }
            ui.text(pos2(x, card.top() + 468.0), 0.0, "You'll be signed in here automatically.", 24.0, Regular, faint());
        }
        (_, Some(e)) => _ = ui.para(pos2(x, card.top() + 120.0), e, 26.0, Regular, dim(), card.width() - 112.0, 3),
        _ => ui.spinner(pos2(x + 24.0, card.top() + 160.0), 22.0),
    }
    ui.hints(&[(Glyph::A, "Choose"), (Glyph::B, "Back")]);
}

fn meta_line(ui: &Ui, i: &Item, at: egui::Pos2) {
    let mut x = at.x;
    let mut put = |s: String, c: Color32| {
        x += ui.text(pos2(x, at.y), 0.0, &s, 26.0, Semi, c) + 24.0;
    };
    if let Some(r) = i.community_rating {
        put(format!("★ {r:.1}"), if is_light() { Color32::from_rgb(150, 100, 0) } else { Color32::from_rgb(245, 200, 90) });
    }
    if let Some(y) = i.production_year {
        put(y.to_string(), ink());
    }
    if i.is_series() {
        if let Some(n) = i.child_count.filter(|n| *n > 0) {
            put(format!("{n} season{}", if n == 1 { "" } else { "s" }), ink());
        }
    } else if i.duration() > 59.0 {
        put(minutes(i.duration()), ink());
    }
    if let Some(r) = i.official_rating.as_ref().filter(|r| !r.is_empty()) {
        let g = ui.layout(r, 21.0, Semi, dim(), 200.0, 1);
        let b = rect(x, at.y, g.size().x + 20.0, 32.0);
        ui.p.rect_stroke(b, 5.0, egui::Stroke::new(2.0, faint()), egui::StrokeKind::Inside);
        ui.p.galley(pos2(x + 10.0, at.y + 4.0), g, dim());
        x = b.right() + 24.0;
    }
    if !i.genres.is_empty() {
        let g = i.genres.iter().take(3).cloned().collect::<Vec<_>>().join(", ");
        ui.text_max(pos2(x, at.y), 0.0, &g, 26.0, Regular, dim(), 500.0);
    }
}

/// Big title, facts and synopsis for the focused item.
fn hero(ui: &mut Ui, api: &Api, i: &Item, y: f32) {
    let w = 860.0;
    let logo = api.logo(i, 800);
    let mut ty = y + 120.0;
    if !ui.logo(pos2(MARGIN, y + 130.0), vec2(620.0, 150.0), logo.as_deref()) {
        let g = ui.layout(i.headline(), 66.0, Heavy, ink(), w, 1);
        ui.p.galley(pos2(MARGIN, y + 120.0 - g.size().y), g, ink());
    }
    ty += 28.0;
    if i.is_episode() {
        ui.text_max(pos2(MARGIN, ty), 0.0, &i.episode_label(), 30.0, Semi, ink(), w);
        ty += 48.0;
    }
    meta_line(ui, i, pos2(MARGIN, ty));
    ui.para(pos2(MARGIN, ty + 50.0), i.overview.as_deref().unwrap_or(""), 26.0, Regular, dim(), w, 3);
}

fn draw_nav(ui: &mut Ui, b: &Browse, cfg: &Config) {
    wordmark(ui, pos2(MARGIN, 46.0), 34.0);
    let mut widths = vec![];
    for (t, s) in TABS {
        let extra = if t == Tab::Search { 34.0 } else { 0.0 };
        widths.push(ui.layout(s, 26.0, Semi, ink(), 300.0, 1).size().x + 48.0 + extra);
    }
    let mut x = ui.w / 2.0 - (widths.iter().sum::<f32>() + (TABS.len() - 1) as f32 * 10.0) / 2.0;
    for (n, ((t, s), w)) in TABS.into_iter().zip(widths).enumerate() {
        let sel = ui.ease(("nav", s), (t == b.tab) as u8 as f32, 18.0);
        let foc = ui.ease(("navf", s), (t == b.tab && b.in_nav) as u8 as f32, 18.0);
        let r = rect(x, 38.0, w, 54.0);
        let over = ui.over == Some(Spot::Nav(n));
        ui.spot(r.expand2(vec2(5.0, 14.0)), Spot::Nav(n));
        let base = tint(((sel * 46.0) as u8).max(if over { 30 } else { 0 }));
        ui.fill(r, 27.0, base.lerp_to_gamma(ink(), foc));
        let fg = dim().lerp_to_gamma(ink(), if over { 1.0 } else { sel }).lerp_to_gamma(paper(), foc);
        let mut tx = x + 24.0;
        if t == Tab::Search {
            ui.icon(Icon::Search, pos2(tx + 10.0, 65.0), 26.0, fg);
            tx += 34.0;
        }
        ui.text(pos2(tx, 49.0), 0.0, s, 26.0, Semi, fg);
        x += w + 10.0;
    }
    ui.icon(Icon::User, pos2(ui.w - MARGIN - 14.0, 64.0), 32.0, dim());
    ui.text_max(pos2(ui.w - MARGIN - 42.0, 50.0), 1.0, &cfg.user.name, 24.0, Semi, dim(), 260.0);
}

fn message(ui: &mut Ui, head: &str, sub: &str) {
    let c = pos2(ui.w / 2.0, ui.h / 2.0 - 60.0);
    ui.text(c, 0.5, head, 42.0, Heavy, ink());
    ui.text(c + vec2(0.0, 66.0), 0.5, sub, 26.0, Regular, dim());
}

fn draw_browse(ui: &mut Ui, b: &mut Browse, api: &Api, cfg: &Config, upd: &str) {
    match b.tab {
        Tab::Home => draw_home(ui, b, api),
        Tab::Movies | Tab::Shows | Tab::Collections => {
            let active = !b.in_nav;
            let g = match b.tab {
                Tab::Movies => &mut b.movies,
                Tab::Shows => &mut b.shows,
                _ => &mut b.sets,
            };
            draw_grid(ui, g, api, active);
        }
        Tab::Search => draw_search(ui, b, api),
        Tab::Settings => draw_settings(ui, b, api, cfg, upd),
    }
    draw_nav(ui, b, cfg);
}

fn draw_settings(ui: &mut Ui, b: &mut Browse, api: &Api, cfg: &Config, upd: &str) {
    ui.backdrop(None, 0.0);
    let (w, x) = (1100.0, ui.w / 2.0 - 550.0);
    if let Some(at) = b.picking {
        ui.text(pos2(x, 140.0), 0.0, "Sound output", 46.0, Heavy, ink());
        ui.text(pos2(x, 200.0), 0.0, "Choosing one plays a short test sound", 25.0, Regular, dim());
        match b.outputs.ok() {
            Some(l) if at != usize::MAX => {
                let area = rect(x, 260.0, w, 680.0);
                let max = l.len() as f32 * 94.0 - 658.0;
                let first = (ui.scroll("out", at.saturating_sub(5) as f32 * 94.0, max, 18.0, area, 94.0) / 94.0).round() as usize;
                for (i, (n, d)) in l.iter().enumerate().skip(first).take(7) {
                    let now = if *n == cfg.audio_device { "In use" } else { "" };
                    let sub = if n == "auto" { "Follows the system" } else { now };
                    list_row(ui, "out", i, at, x, 270.0 + (i - first) as f32 * 94.0, w, d, if now.is_empty() { sub } else { now });
                }
            }
            _ => ui.spinner(pos2(ui.w / 2.0, 420.0), 30.0),
        }
        ui.hints(&[(Glyph::A, "Choose"), (Glyph::B, "Back")]);
        return;
    }
    let out = if cfg.audio_device == "auto" {
        "Automatic"
    } else {
        let known = b.outputs.ok().and_then(|l| l.iter().find(|d| d.0 == cfg.audio_device));
        known.map_or(if b.outputs.pending() { "" } else { "Not connected" }, |d| d.1.as_str())
    };
    let at = if b.in_nav { usize::MAX } else { b.set_at };
    let test = if b.testing.is_some() { "Playing…" } else { "" };
    let quality = match QUALITIES.iter().find(|q| q.1 == cfg.max_bitrate) {
        Some((n, b)) if *b > 0 => format!("Up to {n}"),
        _ => "Original file".into(),
    };
    let ask = match cfg.ask_after {
        0 => "Never".into(),
        1 => "After 1 episode".into(),
        n => format!("After {n} episodes"),
    };
    let rows = [
        ("Sound output", out),
        ("Speakers", if cfg.stereo { "Stereo" } else { "Automatic, surround if available" }),
        ("Play test sound", test),
        ("Streaming quality", quality.as_str()),
        ("Intros and recaps", if cfg.auto_skip { "Skip automatically" } else { "Show a Skip button" }),
        ("Ask if still watching", ask.as_str()),
        ("Theme", if cfg.light { "Light" } else { "Dark" }),
        ("Automatic updates", if cfg.auto_update { "On, asks first" } else { "Off" }),
        ("Check for updates", upd),
        ("Sign out", cfg.user.name.as_str()),
        ("Use another server", api.base.as_str()),
        ("Exit Couchfin", ""),
    ];
    ui.text(pos2(x, 132.0), 0.0, "Settings", 46.0, Heavy, ink());
    let (top, pitch) = (212.0, 92.0);
    let view = egui::Rect::from_min_max(pos2(x - 14.0, top - 8.0), pos2(x + w + 14.0, ui.h - 96.0));
    let max = rows.len() as f32 * pitch + 26.0 - view.height();
    let max = max.max(0.0);
    let scroll = ui.scroll("set-scroll", ((b.set_at as f32 - 4.0) * pitch).clamp(0.0, max), max, 14.0, view, pitch);
    ui.clip(view, |ui| {
        for (i, (a, s)) in rows.into_iter().enumerate() {
            // A gap sets the account rows apart from the preferences.
            let y = top + i as f32 * pitch + if i > 8 { 26.0 } else { 0.0 } - scroll;
            list_row(ui, "set", i, at, x, y, w, a, s);
        }
    });
    let v = format!("Couchfin {}", env!("CARGO_PKG_VERSION"));
    ui.text(pos2(MARGIN, ui.h - 58.0), 0.0, &v, 22.0, Regular, faint());
    match &b.heard {
        Some(Ok(s)) => _ = ui.text(pos2(x + w, 150.0), 1.0, s, 25.0, Semi, ink()),
        Some(Err(s)) => _ = ui.text(pos2(x + w, 150.0), 1.0, s, 25.0, Semi, ACCENT),
        None => {}
    }
    ui.hints(&[(Glyph::A, "Change"), (Glyph::B, "Back")]);
}

fn draw_home(ui: &mut Ui, b: &mut Browse, api: &Api) {
    let Some(rows) = b.rows.ok() else {
        ui.backdrop(None, 0.0);
        if let Some(e) = b.rows.err() {
            message(ui, "Can't load your library", e);
            ui.hints(&[(Glyph::A, "Try again")]);
        } else {
            ui.spinner(pos2(ui.w / 2.0, ui.h / 2.0), 36.0);
        }
        return;
    };
    if rows.is_empty() {
        ui.backdrop(None, 0.0);
        message(ui, "Nothing here yet", "Movies and shows you add to Jellyfin will appear here.");
        return;
    }
    let row = b.row.min(rows.len() - 1);
    let focus = &rows[row].1[b.cols[row].min(rows[row].1.len() - 1)];
    ui.backdrop(api.backdrop(focus, ui.px(1400.0)), 1.0);
    hero(ui, api, focus, 170.0);

    let all = rect(0.0, 0.0, ui.w, ui.h);
    let scroll = ui.scroll("home-row", row as f32, rows.len() as f32 - 1.0, 13.0, all, 1.0);
    let (top, pitch) = (622.0, CARD.1 + 104.0);
    // Rows above the focused one slip away under the title block.
    for (r, (title, items)) in rows.iter().enumerate() {
        let y = top + (r as f32 - scroll) * pitch;
        if y > ui.h || y < top - pitch {
            continue;
        }
        let a = ((y - (top - pitch * 0.55)) / (pitch * 0.5)).clamp(0.0, 1.0);
        let active = r == row && !b.in_nav;
        let col = b.cols[r].min(items.len() - 1);
        ui.with_alpha(a, |ui| {
            ui.text(pos2(MARGIN, y), 0.0, title, 30.0, Heavy, if r == row { ink() } else { dim() });
            draw_cards(ui, api, items, ("home", title.as_str()), col, active, y + 54.0, |i| Spot::Card(r, i));
        });
    }
}

/// A row of 16:9 cards that scrolls so the focused one stays at the left edge.
#[allow(clippy::too_many_arguments)]
fn draw_cards(ui: &mut Ui, api: &Api, items: &[Item], k: (&str, &str), at: usize, active: bool, y: f32, spot: impl Fn(usize) -> Spot) {
    let step = CARD.0 + GAP;
    let max = (items.len() as f32 * step - GAP - (ui.w - MARGIN * 2.0)).max(0.0);
    let area = rect(0.0, y, ui.w, CARD.1);
    let scroll = ui.scroll_x(("cards", k), (at as f32 * step).min(max), max, 13.0, area, step);
    for (i, it) in items.iter().enumerate() {
        let r = rect(MARGIN + i as f32 * step - scroll, y, CARD.0, CARD.1);
        if r.right() < -20.0 || r.left() > ui.w + 20.0 {
            continue;
        }
        ui.spot(r.expand(GAP / 2.0), spot(i));
        let t = ui.ease(("card", k, i), (active && i == at) as u8 as f32, 18.0);
        let r = r.expand(t * 4.0);
        let art = api.wide(it, ui.px(CARD.0));
        ui.image(r, art.as_deref(), 10.0, 1.0);
        // Thumbs carry the title in the picture; stills and backdrops do not.
        if it.is_episode() || !it.image_tags.contains_key("Thumb") {
            let g = rect(r.left(), r.bottom() - 110.0, r.width(), 110.0);
            ui.clip(g, |ui| {
                ui.fill(r, 10.0, Color32::from_black_alpha(60));
            });
            ui.grad_v(g.shrink2(vec2(1.0, 0.0)).translate(vec2(0.0, -8.0)), Color32::TRANSPARENT, Color32::from_black_alpha(170));
            let up = if it.progress() > 0.0 { 14.0 } else { 0.0 };
            let (x, w) = (r.left() + 18.0, r.width() - 36.0);
            if it.is_episode() {
                ui.text_max(pos2(x, r.bottom() - 72.0 - up), 0.0, it.headline(), 25.0, Semi, WHITE, w);
                ui.text_max(pos2(x, r.bottom() - 40.0 - up), 0.0, &it.episode_label(), 20.0, Regular, DIM, w);
            } else {
                ui.text_max(pos2(x, r.bottom() - 46.0 - up), 0.0, &it.name, 25.0, Semi, WHITE, w);
            }
        }
        if it.progress() > 0.0 {
            ui.bar(rect(r.left() + 16.0, r.bottom() - 18.0, r.width() - 32.0, 6.0), it.progress());
        }
        ui.ring(r, 10.0, t);
    }
    ui.arrows(("cards", k), area);
}

fn poster_card(ui: &mut Ui, api: &Api, it: &Item, r: egui::Rect, t: f32) {
    let r = r.expand(t * 4.0);
    // Episodes only have wide stills, so search shows them cropped.
    let url = api.poster(it, ui.px(r.width()));
    let there = ui.image(r, url.as_deref(), 10.0, 1.0);
    if !there && url.is_none() {
        ui.para(r.min + vec2(18.0, 24.0), &it.name, 26.0, Semi, dim(), r.width() - 36.0, 5);
    }
    if it.user_data.played {
        let c = pos2(r.right() - 26.0, r.top() + 26.0);
        ui.p.circle_filled(c, 17.0, Color32::from_black_alpha(190));
        ui.icon(Icon::Check, c, 19.0, WHITE);
    } else if it.progress() > 0.0 {
        ui.bar(rect(r.left() + 14.0, r.bottom() - 18.0, r.width() - 28.0, 6.0), it.progress());
    }
    ui.ring(r, 10.0, t);
}

#[allow(clippy::too_many_arguments)]
fn draw_posters(ui: &mut Ui, api: &Api, k: &str, items: &[Item], at: usize, active: bool, x: f32, top: f32, w: f32, cols: usize) {
    let cw = ((w - GAP * (cols as f32 - 1.0)) / cols as f32).min(POSTER.0 * 1.2);
    let ch = cw * 1.5;
    let gap = (w - cw * cols as f32) / (cols as f32 - 1.0);
    let pitch = ch + 74.0;
    let last = items.len().saturating_sub(1) / cols;
    let fit = (ui.h - top - 60.0) / pitch;
    let max = ((last + 1) as f32 - fit).max(0.0) * pitch;
    let view = egui::Rect::from_min_max(pos2(x - 14.0, top - 14.0), pos2(x + w + 14.0, ui.h));
    let scroll = ui.scroll(("grid", k), ((at / cols) as f32 * pitch).min(max), max, 13.0, view, pitch / 2.0);
    ui.clip(view, |ui| {
        for (i, it) in items.iter().enumerate() {
            let y = top + (i / cols) as f32 * pitch - scroll;
            if y > ui.h || y + pitch < top {
                continue;
            }
            let r = rect(x + (i % cols) as f32 * (cw + gap), y, cw, ch);
            ui.spot(rect(r.left() - gap / 2.0, r.top() - 10.0, cw + gap, pitch), Spot::Cell(i));
            let t = ui.ease(("poster", k, i), (active && i == at) as u8 as f32, 18.0);
            poster_card(ui, api, it, r, t);
            let c = dim().lerp_to_gamma(ink(), t);
            ui.text_max(pos2(r.left(), r.bottom() + 16.0), 0.0, it.headline(), 23.0, Semi, c, cw);
        }
    });
}

fn draw_grid(ui: &mut Ui, g: &mut Grid, api: &Api, active: bool) {
    ui.backdrop(None, 0.0);
    let head = match g.kind {
        "Movie" => "Movies",
        "Series" => "Shows",
        _ => "Collections",
    };
    let w = ui.text(pos2(MARGIN, 132.0), 0.0, head, 46.0, Heavy, ink());
    if let Some(t) = g.total {
        ui.text(pos2(MARGIN + w + 20.0, 152.0), 0.0, &t.to_string(), 26.0, Regular, faint());
    }
    let c = if ui.over == Some(Spot::Key(Key::X)) { ink() } else { dim() };
    let sw = ui.text(pos2(ui.w - MARGIN, 148.0), 1.0, &g.summary(), 25.0, Regular, c);
    ui.spot(rect(ui.w - MARGIN - sw - 20.0, 134.0, sw + 40.0, 60.0), Spot::Key(Key::X));
    draw_grid_body(ui, g, api, active && g.sheet.is_none());
    let s = ui.ease_from(("grid-sheet", g.kind), 0.0, g.sheet.is_some() as u8 as f32, 14.0);
    if let Some(sheet) = &g.sheet {
        ui.fill(rect(0.0, 0.0, ui.w, ui.h), 0.0, alpha(paper(), 0.55 * s));
        ui.fill(rect(0.0, ui.h - 650.0, ui.w, 650.0), 0.0, alpha(panel(), s));
        ui.with_alpha(s, |ui| sheet.draw(ui));
    }
}
fn draw_grid_body(ui: &mut Ui, g: &Grid, api: &Api, active: bool) {
    if g.items.is_empty() {
        match (&g.error, g.total) {
            (Some(e), _) => {
                message(ui, "Can't load this library", e);
                ui.hints(&[(Glyph::A, "Try again")]);
            }
            (_, Some(_)) => {
                if g.show > 0 || !g.genre.is_empty() {
                    message(ui, "Nothing matches", "Press X to choose other filters.");
                } else if g.kind == "BoxSet" {
                    message(ui, "No collections yet", "Group films into a collection in Jellyfin and it will appear here.");
                } else {
                    message(ui, "Nothing here yet", "Titles you add to Jellyfin will appear here.");
                }
                ui.hints(&[(Glyph::X, "Sort and filter"), (Glyph::Shoulders, "Switch tab")]);
            }
            _ => ui.spinner(pos2(ui.w / 2.0, ui.h / 2.0), 36.0),
        }
        return;
    }
    let w = ui.w - MARGIN * 2.0;
    draw_posters(ui, api, g.kind, &g.items, g.at, active, MARGIN, 220.0, w, COLS);
    ui.grad_v(rect(0.0, ui.h - 110.0, ui.w, 110.0), Color32::TRANSPARENT, paper());
    ui.hints(&[(Glyph::A, "Open"), (Glyph::X, "Sort and filter"), (Glyph::Shoulders, "Switch tab")]);
}

fn draw_search(ui: &mut Ui, b: &mut Browse, api: &Api) {
    ui.backdrop(None, 0.0);
    let s = &b.search;
    let kw = 680.0;
    s.osk.draw(ui, MARGIN, 190.0, kw, !b.in_nav && !s.in_results, "Movies, shows, episodes");
    let x = MARGIN + kw + 70.0;
    let w = ui.w - MARGIN - x;
    if s.items.is_empty() {
        let m = if s.asked.is_empty() {
            "Start typing to search your library"
        } else if s.load.is_some() {
            "Searching…"
        } else {
            "No titles match that"
        };
        ui.text(pos2(x + w / 2.0, 420.0), 0.5, m, 28.0, Regular, faint());
    } else {
        draw_posters(ui, api, "found", &s.items, s.at, s.in_results && !b.in_nav, x, 190.0, w, FOUND_COLS);
        ui.grad_v(rect(x - 20.0, ui.h - 110.0, ui.w - x + 20.0, 110.0), Color32::TRANSPARENT, paper());
    }
    if s.in_results {
        ui.hints(&[(Glyph::A, "Open"), (Glyph::B, "Keyboard")]);
    } else {
        ui.hints(&[(Glyph::X, "Delete"), (Glyph::Y, "Space"), (Glyph::Start, "Results")]);
    }
}

fn draw_details(ui: &mut Ui, d: &mut Details, api: &Api) {
    let i = d.item.clone();
    let zones = d.zones();
    let zone = if zones.contains(&d.zone) { d.zone } else { Zone::Buttons };
    let series = i.is_series();
    // Section positions on one tall page; the page scrolls to the focused one.
    let y_buttons = 560.0;
    let y_seasons = 690.0;
    let y_eps = if zones.contains(&Zone::Seasons) { 778.0 } else { 700.0 };
    let y_sim = if series { y_eps + 480.0 } else if i.is_set() { 690.0 } else { 800.0 };
    let want = match zone {
        Zone::Buttons => 0.0,
        Zone::Seasons | Zone::Episodes => y_seasons - 330.0,
        Zone::Similar if i.is_set() => 0.0,
        Zone::Similar => y_sim - 560.0,
    };
    let end = if zones.contains(&Zone::Similar) { y_sim + 370.0 } else if series { y_eps + 420.0 } else { 0.0 };
    let all = rect(0.0, 0.0, ui.w, ui.h);
    let off = ui.scroll(("page", d.id), want, end - ui.h, 11.0, all, 180.0);
    ui.backdrop(api.backdrop(&i, ui.px(1400.0)), 1.0 - (off / 700.0).clamp(0.0, 0.75));
    hero(ui, api, &i, 180.0 - off);
    let y = |v: f32| v - off;

    if !i.people.is_empty() && !series {
        let names: Vec<_> = i.people.iter().filter(|p| p.kind == "Actor").take(4).map(|p| p.name.as_str()).collect();
        if !names.is_empty() {
            ui.text_max(pos2(MARGIN, y(500.0)), 0.0, &format!("Starring {}", names.join(", ")), 23.0, Regular, faint(), 860.0);
        }
    }
    let mut x = MARGIN;
    let acts = d.acts();
    for (n, (_, icon, label)) in acts.iter().enumerate() {
        let on = zone == Zone::Buttons && n == d.btn.min(acts.len() - 1);
        let t = ui.ease(("act", n), on as u8 as f32, 20.0);
        let w = ui.button(pos2(x, y(y_buttons)), Some(*icon), label, t);
        ui.spot(rect(x, y(y_buttons), w, 68.0).expand(6.0), Spot::Btn(n));
        x += w + 18.0;
    }
    if !series && i.progress() > 0.0 {
        ui.bar(rect(MARGIN, y(y_buttons + 92.0), 420.0, 6.0), i.progress());
        let left = format!("{} left", minutes(i.duration() - i.position()));
        ui.text(pos2(MARGIN + 440.0, y(y_buttons + 81.0)), 0.0, &left, 22.0, Regular, dim());
    }
    if zones.contains(&Zone::Seasons) {
        let list = d.seasons.as_ref().and_then(|s| s.ok()).cloned().unwrap_or_default();
        let widths: Vec<f32> = list.iter().map(|s| ui.layout(&s.name, 27.0, Semi, ink(), 400.0, 1).size().x + 44.0).collect();
        let before: f32 = widths[..d.season].iter().map(|w| w + 10.0).sum();
        let all: f32 = widths.iter().map(|w| w + 10.0).sum::<f32>() - (ui.w - MARGIN * 2.0);
        let want = (before + widths[d.season] - (ui.w - MARGIN * 2.0)).max(0.0);
        let area = rect(0.0, y(y_seasons), ui.w, 56.0);
        let shift = ui.scroll_x(("seasons", d.id), want, all, 13.0, area, 200.0);
        let mut x = MARGIN - shift;
        for (n, s) in list.iter().enumerate() {
            let sel = n == d.season;
            let f = ui.ease(("seas", n), (sel && zone == Zone::Seasons) as u8 as f32, 20.0);
            let r = rect(x, y(y_seasons), widths[n], 56.0);
            ui.spot(r.expand(5.0), Spot::Season(n));
            let over = ui.over == Some(Spot::Season(n));
            ui.fill(r, 28.0, tint(if sel { 46 } else if over { 24 } else { 0 }).lerp_to_gamma(ink(), f));
            let fg = if sel { ink() } else { dim() }.lerp_to_gamma(paper(), f);
            ui.text(pos2(x + 22.0, y(y_seasons) + 12.0), 0.0, &s.name, 27.0, Semi, fg);
            x += widths[n] + 10.0;
        }
        ui.arrows(("seasons", d.id), area);
    }
    if series {
        match d.episodes.as_ref().map(|e| (e.ok(), e.err())) {
            Some((Some(list), _)) if !list.is_empty() => {
                episode_row(ui, api, list, d.ep, zone == Zone::Episodes, y(y_eps), None);
            }
            Some((_, Some(e))) => _ = ui.text(pos2(MARGIN, y(y_eps)), 0.0, e, 26.0, Regular, dim()),
            Some((Some(_), _)) => _ = ui.text(pos2(MARGIN, y(y_eps)), 0.0, "No episodes yet", 26.0, Regular, dim()),
            _ => ui.spinner(pos2(MARGIN + 30.0, y(y_eps) + 80.0), 24.0),
        }
    }
    if let Some(sim) = d.similar.ok().filter(|s| !s.is_empty()) {
        ui.text(pos2(MARGIN, y(y_sim)), 0.0, if i.is_set() { "In This Collection" } else { "More Like This" }, 30.0, Heavy, if zone == Zone::Similar { ink() } else { dim() });
        draw_cards(ui, api, sim, ("sim", i.id.as_str()), d.sim, zone == Zone::Similar, y(y_sim) + 54.0, Spot::Similar);
    }
    ui.back_button(64.0, Spot::Key(Key::B));
    if zone == Zone::Episodes {
        ui.grad_v(rect(0.0, ui.h - 90.0, ui.w, 90.0), Color32::TRANSPARENT, paper());
        let mut h = vec![(Glyph::A, "Play"), (Glyph::X, "Watched on/off")];
        if zones.contains(&Zone::Seasons) {
            h.push((Glyph::Shoulders, "Season"));
        }
        h.push((Glyph::B, "Back"));
        ui.hints(&h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn grid_moves_stay_inside() {
        // 7 columns, 9 titles: the second row has two.
        assert_eq!(grid_move(6, 9, 7, Key::Right), 6);
        assert_eq!(grid_move(6, 9, 7, Key::Down), 8);
        assert_eq!(grid_move(8, 9, 7, Key::Right), 8);
        assert_eq!(grid_move(8, 9, 7, Key::Down), 8);
        assert_eq!(grid_move(8, 9, 7, Key::Up), 1);
        assert_eq!(grid_move(0, 0, 7, Key::Down), 0);
    }
}
