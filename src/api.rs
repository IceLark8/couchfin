//! Jellyfin HTTP client. Works with 10.10+ and 12.x (no legacy auth headers).
use crate::load::mark_dirty;
use anyhow::{Result, anyhow, bail};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::net::UdpSocket;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use ureq::Agent;

pub const TICKS: f64 = 10_000_000.0;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct UserData {
    pub played: bool,
    pub is_favorite: bool,
    pub playback_position_ticks: i64,
    pub unplayed_item_count: Option<i32>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Trickplay {
    pub width: u32,
    pub height: u32,
    pub tile_width: u32,
    pub tile_height: u32,
    pub thumbnail_count: u32,
    pub interval: u32,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Person {
    pub name: String,
    #[serde(rename = "Type")]
    pub kind: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Chapter {
    pub name: Option<String>,
    pub start_position_ticks: i64,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Item {
    pub id: String,
    pub name: String,
    #[serde(rename = "Type")]
    pub kind: String,
    pub overview: Option<String>,
    pub production_year: Option<i32>,
    pub official_rating: Option<String>,
    pub community_rating: Option<f32>,
    pub run_time_ticks: Option<i64>,
    pub genres: Vec<String>,
    pub people: Vec<Person>,
    pub image_tags: HashMap<String, String>,
    pub backdrop_image_tags: Vec<String>,
    pub parent_backdrop_item_id: Option<String>,
    pub parent_backdrop_image_tags: Vec<String>,
    pub parent_logo_item_id: Option<String>,
    pub parent_logo_image_tag: Option<String>,
    pub series_id: Option<String>,
    pub series_name: Option<String>,
    pub season_id: Option<String>,
    pub index_number: Option<i32>,
    pub parent_index_number: Option<i32>,
    pub child_count: Option<i32>,
    pub collection_type: Option<String>,
    pub user_data: UserData,
    pub media_sources: Vec<Source>,
    pub chapters: Vec<Chapter>,
    pub trickplay: Option<HashMap<String, BTreeMap<String, Trickplay>>>,
}
impl Item {
    pub fn is_episode(&self) -> bool {
        self.kind == "Episode"
    }
    pub fn is_series(&self) -> bool {
        self.kind == "Series"
    }
    /// A collection, such as a film series.
    pub fn is_set(&self) -> bool {
        self.kind == "BoxSet"
    }
    pub fn duration(&self) -> f64 {
        self.run_time_ticks.unwrap_or(0) as f64 / TICKS
    }
    pub fn position(&self) -> f64 {
        self.user_data.playback_position_ticks as f64 / TICKS
    }
    pub fn progress(&self) -> f32 {
        if self.duration() > 0.0 { (self.position() / self.duration()).clamp(0.0, 1.0) as f32 } else { 0.0 }
    }
    pub fn headline(&self) -> &str {
        self.series_name.as_deref().unwrap_or(&self.name)
    }
    /// `S1:E2 “Name”`
    pub fn episode_label(&self) -> String {
        match (self.parent_index_number, self.index_number) {
            (Some(s), Some(e)) => format!("S{s}:E{e}  {}", self.name),
            _ => self.name.clone(),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Page {
    pub items: Vec<Item>,
    pub total_record_count: usize,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Stream {
    pub index: i64,
    #[serde(rename = "Type")]
    pub kind: String,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub display_title: Option<String>,
    pub is_external: bool,
    pub height: Option<u32>,
    pub is_default: bool,
    pub is_forced: bool,
    pub path: Option<String>,
    /// Where the server offers this subtitle as its own file.
    pub delivery_url: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Source {
    pub id: String,
    pub name: Option<String>,
    pub bitrate: Option<u64>,
    pub transcoding_url: Option<String>,
    pub media_streams: Vec<Stream>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct PlaybackInfo {
    pub media_sources: Vec<Source>,
    pub play_session_id: Option<String>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Segment {
    #[serde(rename = "Type")]
    pub kind: String,
    pub start_ticks: i64,
    pub end_ticks: i64,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
struct Segments {
    items: Vec<Segment>,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct QuickConnect {
    pub code: String,
    pub secret: String,
    pub authenticated: bool,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct User {
    pub id: String,
    pub name: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Login {
    pub user: User,
    pub access_token: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct ServerInfo {
    pub server_name: String,
    pub version: String,
}
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct Found {
    pub address: String,
    pub name: String,
    /// Who actually answered, when the address points elsewhere.
    #[serde(skip)]
    pub from: Option<String>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase", default)]
pub struct RemoteSub {
    pub id: String,
    pub name: Option<String>,
    pub provider_name: Option<String>,
    pub download_count: Option<i64>,
    pub is_hash_match: Option<bool>,
    pub hearing_impaired: Option<bool>,
}

/// How to play: which file, how much bandwidth, which sound track.
#[derive(Clone, Debug, Default)]
pub struct PlayOpts {
    pub source: Option<String>,
    /// 0 = the original file, whatever its size.
    pub max_bitrate: u64,
    pub audio: Option<i64>,
    pub audio_lang: String,
    pub sub_lang: String,
}

impl Source {
    /// Tells the files of one title apart: "1080p", or "Extended, 1080p".
    pub fn label(&self, title: &str) -> String {
        let size = self.media_streams.iter().find(|s| s.kind == "Video").and_then(|s| s.height).map(|h| format!("{h}p"));
        // The main file is usually named after the title, which says nothing here.
        let name = self.name.as_deref().filter(|n| !n.is_empty() && !n.starts_with(title));
        match (name, size) {
            (Some(n), Some(s)) if !n.contains(&s) => format!("{n}, {s}"),
            (Some(n), _) => n.into(),
            (None, Some(s)) => s,
            (None, None) => self.name.clone().unwrap_or_else(|| "Unnamed".into()),
        }
    }
}

/// Everything the player needs to start an item.
#[derive(Clone, Debug, Default)]
pub struct PlayPlan {
    pub item: Item,
    pub source: Source,
    /// All files of this title, for choosing between them.
    pub versions: Vec<(String, String)>,
    /// The server converts the video; the sound track is then its choice, not mpv's.
    pub converted: bool,
    pub audio: Option<i64>,
    pub session: String,
    pub segments: Vec<Segment>,
    pub next: Option<Item>,
}

#[derive(Clone)]
pub struct Api {
    pub base: String,
    pub token: String,
    pub user: User,
    device_id: String,
    agent: Agent,
}

const FIELDS: &str = "Overview,Genres,ChildCount";

impl Api {
    pub fn new(base: &str, device_id: &str) -> Self {
        let agent = Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            .timeout_connect(Some(Duration::from_secs(5)))
            .max_redirects(4)
            .http_status_as_error(false)
            .proxy(None)
            .build()
            .into();
        Self {
            base: base.trim_end_matches('/').into(),
            token: String::new(),
            user: User::default(),
            device_id: device_id.into(),
            agent,
        }
    }

    pub fn auth(&self) -> String {
        let os = if cfg!(windows) { "Windows" } else { "Linux" };
        let mut s = format!(
            "MediaBrowser Client=\"Couchfin\", Device=\"{os}\", DeviceId=\"{}\", Version=\"{}\"",
            self.device_id,
            env!("CARGO_PKG_VERSION")
        );
        if !self.token.is_empty() {
            s += &format!(", Token=\"{}\"", self.token);
        }
        s
    }

    fn read<T: DeserializeOwned>(r: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<T> {
        let mut r = r.map_err(|e| match e {
            ureq::Error::Timeout(_) => anyhow!("The server did not answer in time"),
            e => anyhow!("Can't reach the server ({})", crate::mpv::redact(&e.to_string())),
        })?;
        match r.status().as_u16() {
            200..=299 => {}
            401 => bail!("Not signed in, or the name or password is wrong"),
            403 => bail!("This account is not allowed to do that"),
            404 => bail!("The server could not find that"),
            s => bail!("The server answered with error {s}"),
        }
        let s = r.body_mut().with_config().limit(64 << 20).read_to_string()?;
        Ok(serde_json::from_str(if s.trim().is_empty() { "null" } else { &s })?)
    }
    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        Self::read(self.agent.get(format!("{}{path}", self.base)).header("Authorization", self.auth()).call())
    }
    fn post<T: DeserializeOwned>(&self, path: &str, body: Value) -> Result<T> {
        Self::read(
            self.agent.post(format!("{}{path}", self.base)).header("Authorization", self.auth()).send_json(body),
        )
    }
    fn delete(&self, path: &str) -> Result<Value> {
        Self::read(self.agent.delete(format!("{}{path}", self.base)).header("Authorization", self.auth()).call())
    }
    pub fn bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut r = self.agent.get(url).header("Authorization", self.auth()).call()?;
        if !r.status().is_success() {
            bail!("HTTP {}", r.status());
        }
        Ok(r.body_mut().with_config().limit(40 << 20).read_to_vec()?)
    }

    // ---- connecting ----
    pub fn info(&self) -> Result<ServerInfo> {
        let i: ServerInfo = self.get("/System/Info/Public")?;
        if i.version.is_empty() {
            bail!("That address is not a Jellyfin server");
        }
        Ok(i)
    }
    /// Accepts "192.168.1.5", "host:8096" or a full URL and finds what answers.
    pub fn resolve(input: &str, device_id: &str) -> Result<(String, ServerInfo)> {
        let s = input.trim().trim_end_matches('/');
        if s.is_empty() {
            bail!("Enter a server address");
        }
        // "http://known-server@evil" would go to evil.
        if s.contains(['@', '\\', '?', '#']) || s.contains(char::is_whitespace) {
            bail!("That is not a server address");
        }
        let tries = if s.contains("://") {
            vec![s.to_string()]
        } else if s.rsplit(':').next().is_some_and(|p| p.parse::<u16>().is_ok()) {
            let (plain, safe) = (format!("http://{s}"), format!("https://{s}"));
            if at_home(host(s)) { vec![plain, safe] } else { vec![safe, plain] }
        } else if !at_home(host(s)) {
            // Out on the internet, encryption first.
            vec![format!("https://{s}"), format!("https://{s}:8920"), format!("http://{s}:8096"), format!("http://{s}")]
        } else {
            vec![format!("http://{s}:8096"), format!("https://{s}"), format!("http://{s}")]
        };
        let mut err = anyhow!("Can't reach the server");
        for t in tries {
            match Api::new(&t, device_id).info() {
                Ok(i) => return Ok((t, i)),
                Err(e) => err = e,
            }
        }
        Err(err)
    }
    pub fn quick_start(&self) -> Result<QuickConnect> {
        if !self.get::<bool>("/QuickConnect/Enabled")? {
            bail!("Quick Connect is turned off on this server");
        }
        self.post("/QuickConnect/Initiate", json!({}))
    }
    pub fn quick_wait(&self, secret: &str, gone: &AtomicBool) -> Result<Login> {
        // Codes expire on the server; stop polling well after that.
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(600) && !gone.load(Ordering::Relaxed) {
            let q: QuickConnect = self.get(&format!("/QuickConnect/Connect?secret={}", enc(secret)))?;
            if q.authenticated {
                return self.post("/Users/AuthenticateWithQuickConnect", json!({ "Secret": secret }));
            }
            std::thread::sleep(Duration::from_secs(2));
        }
        bail!("The code expired")
    }
    pub fn login(&self, name: &str, pw: &str) -> Result<Login> {
        self.post("/Users/AuthenticateByName", json!({ "Username": name, "Pw": pw }))
    }
    pub fn public_users(&self) -> Result<Vec<User>> {
        self.get("/Users/Public")
    }
    pub fn me(&self) -> Result<User> {
        self.get("/Users/Me")
    }
    pub fn logout(&self) -> Result<Value> {
        self.post("/Sessions/Logout", json!({}))
    }

    // ---- browsing ----
    pub fn home(&self) -> Result<Vec<(String, Vec<Item>)>> {
        let views: Page = self.get("/UserViews")?;
        let mut rows = vec![];
        // One broken section should not take the whole home screen down.
        let mut add = |t: String, r: Result<Vec<Item>>| match r {
            Ok(v) if !v.is_empty() => rows.push((t, v)),
            Ok(_) => {}
            Err(e) => eprintln!("{t}: {e}"),
        };
        let page = |p: String| self.get::<Page>(&p).map(|p| p.items);
        add(
            "Continue Watching".into(),
            page(format!("/UserItems/Resume?limit=20&mediaTypes=Video&enableImageTypes=Primary,Backdrop,Thumb,Logo&fields={FIELDS}")),
        );
        add("Next Up".into(), page(format!("/Shows/NextUp?limit=20&enableResumable=false&fields={FIELDS}")));
        for v in &views.items {
            if matches!(v.collection_type.as_deref(), Some("movies" | "tvshows")) {
                add(
                    format!("New in {}", v.name),
                    self.get(&format!("/Items/Latest?parentId={}&limit=20&groupItems=true&fields={FIELDS}", v.id)),
                );
            }
        }
        add(
            "My List".into(),
            page(format!("/Items?recursive=true&isFavorite=true&includeItemTypes=Movie,Series&sortBy=SortName&limit=50&fields={FIELDS}")),
        );
        add(
            "Something Different".into(),
            page(format!("/Items?recursive=true&isPlayed=false&includeItemTypes=Movie,Series&sortBy=Random&limit=20&fields={FIELDS}")),
        );
        Ok(rows)
    }
    pub fn library(&self, kind: &str, sort: &str, show: &str, genre: &str, start: usize) -> Result<Page> {
        let genre = if genre.is_empty() { String::new() } else { format!("&genres={}", enc(genre)) };
        self.get(&format!(
            "/Items?recursive=true&includeItemTypes={kind}&sortBy={sort}{show}{genre}&startIndex={start}&limit=100&fields={FIELDS}"
        ))
    }
    pub fn genres(&self, kind: &str) -> Result<Vec<String>> {
        let p: Page = self.get(&format!("/Genres?includeItemTypes={kind}&sortBy=SortName"))?;
        Ok(p.items.into_iter().map(|i| i.name).collect())
    }
    /// What a collection holds, in its own order.
    pub fn children(&self, id: &str) -> Result<Vec<Item>> {
        Ok(self.get::<Page>(&format!("/Items?parentId={id}&limit=200&fields={FIELDS}"))?.items)
    }
    pub fn search(&self, q: &str) -> Result<Vec<Item>> {
        let p: Page = self.get(&format!(
            "/Items?recursive=true&searchTerm={}&includeItemTypes=Movie,Series,Episode&limit=40&fields={FIELDS}",
            enc(q)
        ))?;
        Ok(p.items)
    }
    pub fn item(&self, id: &str) -> Result<Item> {
        self.get(&format!("/Items/{id}"))
    }
    pub fn similar(&self, id: &str) -> Result<Vec<Item>> {
        Ok(self.get::<Page>(&format!("/Items/{id}/Similar?limit=12&fields={FIELDS}"))?.items)
    }
    pub fn seasons(&self, series: &str) -> Result<Vec<Item>> {
        Ok(self.get::<Page>(&format!("/Shows/{series}/Seasons"))?.items)
    }
    pub fn episodes(&self, series: &str, season: &str) -> Result<Vec<Item>> {
        Ok(self
            .get::<Page>(&format!("/Shows/{series}/Episodes?seasonId={season}&fields=Overview&isMissing=false"))?
            .items)
    }
    /// The episode "Play" should start for a series.
    pub fn next_for_series(&self, series: &str) -> Result<Option<Item>> {
        let p: Page = self.get(&format!("/Shows/NextUp?seriesId={series}&limit=1&enableResumable=true&fields={FIELDS}"))?;
        if let Some(i) = p.items.into_iter().next() {
            return Ok(Some(i));
        }
        let eps: Page = self.get(&format!("/Shows/{series}/Episodes?limit=200&fields={FIELDS}&isMissing=false"))?;
        let first = eps.items.iter().position(|e| e.parent_index_number != Some(0)).unwrap_or(0);
        Ok(eps.items.into_iter().nth(first))
    }
    fn after(&self, ep: &Item) -> Result<Option<Item>> {
        let Some(series) = &ep.series_id else { return Ok(None) };
        let p: Page =
            self.get(&format!("/Shows/{series}/Episodes?startItemId={}&limit=2&fields={FIELDS}&isMissing=false", ep.id))?;
        Ok(p.items.into_iter().find(|i| i.id != ep.id))
    }
    pub fn set_favorite(&self, id: &str, on: bool) -> Result<Value> {
        let p = format!("/UserFavoriteItems/{id}");
        if on { self.post(&p, json!({})) } else { self.delete(&p) }
    }
    pub fn set_played(&self, id: &str, on: bool) -> Result<Value> {
        let p = format!("/UserPlayedItems/{id}");
        if on { self.post(&p, json!({})) } else { self.delete(&p) }
    }

    // ---- playing ----
    pub fn plan(&self, id: &str, o: &PlayOpts) -> Result<PlayPlan> {
        let item = self.item(id)?;
        let path = format!("/Items/{id}/PlaybackInfo?userId={}", self.user.id);
        let mut info: PlaybackInfo = self.post(&path, json!({}))?;
        let versions: Vec<_> = info
            .media_sources
            .iter()
            .map(|s| (s.id.clone(), s.label(&item.name)))
            .collect();
        let at = info.media_sources.iter().position(|s| Some(&s.id) == o.source.as_ref()).unwrap_or(0);
        if info.media_sources.is_empty() {
            bail!("The server has no playable file for this title");
        }
        let mut source = info.media_sources.swap_remove(at);
        let mut session = info.play_session_id.unwrap_or_default();
        let audio = o.audio.or_else(|| pick_audio(&source.media_streams, &o.audio_lang));
        // A file already small enough is better left as it is.
        let converted = o.max_bitrate > 0 && source.bitrate.is_none_or(|b| b > o.max_bitrate);
        if converted {
            let mut body = json!({
                "MediaSourceId": source.id, "MaxStreamingBitrate": o.max_bitrate,
                "EnableDirectPlay": false, "EnableDirectStream": false, "EnableTranscoding": true,
                "DeviceProfile": profile(o.max_bitrate),
            });
            if let Some(a) = audio {
                body["AudioStreamIndex"] = a.into();
            }
            let info: PlaybackInfo = self.post(&path, body)?;
            session = info.play_session_id.unwrap_or_default();
            source = info
                .media_sources
                .into_iter()
                .find(|s| s.id == source.id && s.transcoding_url.is_some())
                .ok_or_else(|| anyhow!("The server can't lower the quality of this title. Choose Original in Options."))?;
        }
        let segments = self.get::<Segments>(&format!("/MediaSegments/{id}")).map(|s| s.items).unwrap_or_default();
        let next = if item.is_episode() { self.after(&item).unwrap_or(None) } else { None };
        Ok(PlayPlan { item, source, versions, converted, audio, session, segments, next })
    }
    pub fn stream_url(&self, p: &PlayPlan) -> String {
        if let Some(u) = p.source.transcoding_url.as_ref().filter(|u| p.converted && u.starts_with('/')) {
            return format!("{}{u}", self.base);
        }
        format!(
            "{}/Videos/{}/stream?static=true&mediaSourceId={}&playSessionId={}",
            self.base,
            p.item.id,
            enc(&p.source.id),
            enc(&p.session)
        )
    }
    pub fn subtitle_url(&self, p: &PlayPlan, s: &Stream) -> String {
        if let Some(u) = s.delivery_url.as_ref().filter(|u| u.starts_with('/')) {
            return format!("{}{u}", self.base);
        }
        let ext = match s.codec.as_deref() {
            Some("subrip") | None => "srt",
            Some(c) => c,
        };
        let u = format!("{}/Videos/{}/{}/Subtitles/{}/0/Stream.{ext}", self.base, p.item.id, p.source.id, s.index);
        // Converted films play without the sign-in header, see the player.
        if p.converted { format!("{u}?ApiKey={}", enc(&self.token)) } else { u }
    }

    // ---- subtitles from the internet, through the server's plugins ----
    pub fn find_subs(&self, source: &str, lang: &str) -> Result<Vec<RemoteSub>> {
        let mut v: Vec<RemoteSub> = self.get(&format!("/Items/{source}/RemoteSearch/Subtitles/{lang}"))?;
        // Made for exactly this file first, then what most people chose.
        v.sort_by_key(|s| (!s.is_hash_match.unwrap_or(false), -s.download_count.unwrap_or(0)));
        Ok(v)
    }
    /// Has the server store a subtitle, then waits for it to show up.
    /// Returns the file's streams and the index of the new one.
    pub fn get_sub(&self, item: &str, source: &str, sub: &str, known: &[String]) -> Result<(Vec<Stream>, i64)> {
        self.post::<Value>(&format!("/Items/{source}/RemoteSearch/Subtitles/{}", enc(sub)), json!({}))?;
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            std::thread::sleep(Duration::from_secs(1));
            let info: PlaybackInfo = self.post(&format!("/Items/{item}/PlaybackInfo?userId={}", self.user.id), json!({}))?;
            let Some(s) = info.media_sources.into_iter().find(|s| s.id == source) else { continue };
            let new = s.media_streams.iter().find(|m| {
                m.kind == "Subtitle" && m.is_external && m.path.as_ref().is_some_and(|p| !known.contains(p))
            });
            if let Some(i) = new.map(|n| n.index) {
                return Ok((s.media_streams, i));
            }
        }
        bail!("The server did not add the subtitle. It may already have the same one.")
    }
    pub fn report(&self, what: Report, p: &PlayPlan, pos: f64, paused: bool) -> Result<Value> {
        let path = match what {
            Report::Start => "/Sessions/Playing",
            Report::Progress => "/Sessions/Playing/Progress",
            Report::Stop => "/Sessions/Playing/Stopped",
        };
        self.post(
            path,
            json!({
                "ItemId": p.item.id, "MediaSourceId": p.source.id, "PlaySessionId": p.session,
                "PositionTicks": (pos * TICKS) as i64, "IsPaused": paused, "CanSeek": true,
                "PlayMethod": if p.converted { "Transcode" } else { "DirectPlay" },
            }),
        )
    }

    // ---- images ----
    fn img(&self, id: &str, kind: &str, tag: &str, w: u32) -> String {
        format!("{}/Items/{id}/Images/{kind}?maxWidth={w}&maxHeight={}&quality=88&tag={tag}", self.base, w * 2)
    }
    pub fn poster(&self, i: &Item, w: u32) -> Option<String> {
        i.image_tags.get("Primary").map(|t| self.img(&i.id, "Primary", t, w))
    }
    /// 16:9 card art: episode still, thumb, else backdrop.
    pub fn wide(&self, i: &Item, w: u32) -> Option<String> {
        if i.is_episode()
            && let Some(u) = self.poster(i, w) {
                return Some(u);
            }
        if let Some(t) = i.image_tags.get("Thumb") {
            return Some(self.img(&i.id, "Thumb", t, w));
        }
        self.backdrop(i, w)
    }
    pub fn backdrop(&self, i: &Item, w: u32) -> Option<String> {
        if let Some(t) = i.backdrop_image_tags.first() {
            return Some(self.img(&i.id, "Backdrop/0", t, w));
        }
        let (id, t) = (i.parent_backdrop_item_id.as_ref()?, i.parent_backdrop_image_tags.first()?);
        Some(self.img(id, "Backdrop/0", t, w))
    }
    pub fn logo(&self, i: &Item, w: u32) -> Option<String> {
        if let Some(t) = i.image_tags.get("Logo") {
            return Some(self.img(&i.id, "Logo", t, w));
        }
        Some(self.img(i.parent_logo_item_id.as_ref()?, "Logo", i.parent_logo_image_tag.as_ref()?, w))
    }
    pub fn trickplay_url(&self, p: &PlayPlan, width: &str, tile: u32) -> String {
        format!("{}/Videos/{}/Trickplay/{width}/{tile}.jpg?mediaSourceId={}", self.base, p.item.id, enc(&p.source.id))
    }
}

/// What the app can take when the server converts: H.264 and stereo AAC in HLS.
fn profile(bitrate: u64) -> Value {
    let subs: Vec<Value> =
        ["srt", "subrip", "ass", "ssa", "vtt", "pgssub"].iter().map(|f| json!({ "Format": f, "Method": "External" })).collect();
    json!({
        "MaxStreamingBitrate": bitrate,
        "DirectPlayProfiles": [],
        "TranscodingProfiles": [{
            "Type": "Video", "Context": "Streaming", "Protocol": "hls", "Container": "ts",
            "VideoCodec": "h264", "AudioCodec": "aac", "MaxAudioChannels": "2",
            "MinSegments": 1, "BreakOnNonKeyFrames": true,
        }],
        "CodecProfiles": [{
            "Type": "Video", "Codec": "h264",
            "Conditions": [{ "Condition": "LessThanEqual", "Property": "VideoBitDepth", "Value": "8", "IsRequired": false }],
        }],
        "SubtitleProfiles": subs,
    })
}
/// The sound track in the remembered language, else the file's default.
fn pick_audio(streams: &[Stream], lang: &str) -> Option<i64> {
    let audio = || streams.iter().filter(|s| s.kind == "Audio");
    let known = audio().find(|s| !lang.is_empty() && s.language.as_deref() == Some(lang));
    known.or_else(|| audio().find(|s| s.is_default)).or_else(|| audio().next()).map(|s| s.index)
}

#[derive(Clone, Copy, PartialEq)]
pub enum Report {
    Start,
    Progress,
    Stop,
}

/// Ask the local network which Jellyfin servers exist (UDP 7359).
pub fn discover() -> Result<Vec<Found>> {
    let s = UdpSocket::bind("0.0.0.0:0")?;
    s.set_broadcast(true)?;
    s.set_read_timeout(Some(Duration::from_millis(300)))?;
    for to in ["255.255.255.255:7359", "127.0.0.1:7359"] {
        let _ = s.send_to(b"Who is JellyfinServer?", to);
    }
    let (mut out, mut buf, t) = (Vec::<Found>::new(), [0u8; 2048], Instant::now());
    while t.elapsed() < Duration::from_millis(1800) {
        if let Ok((n, who)) = s.recv_from(&mut buf)
            && let Ok(mut f) = serde_json::from_slice::<Found>(&buf[..n])
                && (f.address.starts_with("http://") || f.address.starts_with("https://"))
                && !f.address.contains(['@', '\\', '?', '#'])
                && out.len() < 12
                && !out.iter().any(|o| o.address == f.address) {
                    // Anyone on the network can answer, so show who did.
                    let ip = who.ip().to_string();
                    let own = matches!(host(&f.address), "127.0.0.1" | "localhost");
                    f.from = (host(&f.address) != ip && !own).then_some(ip);
                    out.push(f);
                }
    }
    mark_dirty();
    Ok(out)
}

/// The host in an address, without scheme, port or path.
pub fn host(s: &str) -> &str {
    let s = s.split_once("://").map_or(s, |p| p.1);
    let s = s.split('/').next().unwrap_or("");
    if let Some(v6) = s.strip_prefix('[') {
        return v6.split(']').next().unwrap_or("");
    }
    s.split(':').next().unwrap_or("")
}
/// Addresses inside a home network, where Jellyfin rarely uses encryption.
/// Tailscale's range is included: it encrypts everything itself.
pub fn at_home(host: &str) -> bool {
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let o = ip.octets();
        return ip.is_private() || ip.is_loopback() || ip.is_link_local() || (o[0] == 100 && (64..128).contains(&o[1]));
    }
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        return ip.is_loopback() || matches!(ip.segments()[0] & 0xfe00, 0xfc00) || ip.segments()[0] & 0xffc0 == 0xfe80;
    }
    let h = host.to_lowercase();
    !h.contains('.') || [".local", ".lan", ".home", ".internal", ".home.arpa", ".ts.net"].iter().any(|e| h.ends_with(e))
}
/// Whether passwords would cross the internet unprotected.
pub fn exposed(base: &str) -> bool {
    base.starts_with("http://") && !at_home(host(base))
}

pub fn enc(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn tells_home_from_internet() {
        for h in ["192.168.1.5", "127.0.0.1", "100.100.1.2", "mediabox", "nas.local", "fe80::1", "box.tail1.ts.net"] {
            assert!(at_home(h), "{h}");
        }
        for h in ["jellyfin.example.com", "8.8.8.8", "100.128.0.1", "2001:db8::1"] {
            assert!(!at_home(h), "{h}");
        }
        assert!(exposed("http://jellyfin.example.com:8096"));
        assert!(!exposed("https://jellyfin.example.com"));
        assert_eq!(host("http://[fe80::1]:8096/x"), "fe80::1");
        assert_eq!(host("https://a.example:8096/jf"), "a.example");
    }
    #[test]
    fn refuses_misleading_addresses() {
        for a in ["http://192.168.1.5:8096@evil", "a b", "http://x?y", "http:\\\\evil"] {
            assert!(Api::resolve(a, "id").is_err_and(|e| e.to_string().contains("not a server address")), "{a}");
        }
    }
    #[test]
    fn audio_follows_language_then_default() {
        let a = |index, l: &str, is_default| Stream {
            index, is_default, kind: "Audio".into(), language: Some(l.into()), ..Default::default()
        };
        let v = [a(1, "eng", false), a(2, "jpn", true), a(3, "ukr", false)];
        assert_eq!(pick_audio(&v, "ukr"), Some(3));
        assert_eq!(pick_audio(&v, "deu"), Some(2));
        assert_eq!(pick_audio(&v, ""), Some(2));
        assert_eq!(pick_audio(&[], "ukr"), None);
    }
    #[test]
    fn encodes_cyrillic_and_reserved() {
        assert_eq!(enc("Вій & a/b"), "%D0%92%D1%96%D0%B9%20%26%20a%2Fb");
    }
    #[test]
    fn item_parses_with_missing_fields() {
        let i: Item = serde_json::from_str(r#"{"Id":"1","Name":"Low Tide","Type":"Episode","IndexNumber":2,"ParentIndexNumber":1,"RunTimeTicks":1000,"UserData":{"PlaybackPositionTicks":500}}"#).unwrap();
        assert_eq!(i.episode_label(), "S1:E2  Low Tide");
        assert_eq!(i.progress(), 0.5);
    }
}
