//! Minimal libmpv binding, loaded at runtime so the same binary works with
//! `libmpv-2.dll` on Windows and `libmpv.so.2` on Linux.
use anyhow::{Context, Result, anyhow, bail};
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::Write;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

type Handle = *mut c_void;
type RenderCtx = *mut c_void;
const AO_INIT_FAILED: c_int = -14;
const LOG_ERROR: c_int = 20;
/// Where Linux systems keep the certificates they trust. The bundled player
/// cannot know which system it runs on.
#[cfg(unix)]
const CA_FILES: [&str; 4] = [
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/ssl/ca-bundle.pem",
    "/etc/ssl/cert.pem",
];

#[repr(C)]
struct Event {
    id: c_int,
    error: c_int,
    userdata: u64,
    data: *mut c_void,
}
#[repr(C)]
struct EndFile {
    reason: c_int,
    error: c_int,
}
#[repr(C)]
struct LogMessage {
    prefix: *const c_char,
    level: *const c_char,
    text: *const c_char,
    log_level: c_int,
}
#[repr(C)]
struct RenderParam {
    kind: c_int,
    data: *mut c_void,
}
#[repr(C)]
struct GlInit {
    get_proc: extern "C" fn(*mut c_void, *const c_char) -> *mut c_void,
    ctx: *mut c_void,
}
#[repr(C)]
struct GlFbo {
    fbo: c_int,
    w: c_int,
    h: c_int,
    internal_format: c_int,
}

macro_rules! api {
    ($($name:ident : fn($($a:ty),*) $(-> $r:ty)?;)*) => {
        struct Api { $($name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* }
        impl Api {
            unsafe fn load(lib: &Library) -> Result<Self> {
                unsafe { Ok(Self { $($name: *lib.get(concat!("mpv_", stringify!($name), "\0").as_bytes())?,)* }) }
            }
        }
    };
}
api! {
    create: fn() -> Handle;
    initialize: fn(Handle) -> c_int;
    terminate_destroy: fn(Handle);
    set_option_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    set_property_string: fn(Handle, *const c_char, *const c_char) -> c_int;
    get_property_string: fn(Handle, *const c_char) -> *mut c_char;
    command: fn(Handle, *const *const c_char) -> c_int;
    command_async: fn(Handle, u64, *const *const c_char) -> c_int;
    free: fn(*mut c_void);
    error_string: fn(c_int) -> *const c_char;
    wait_event: fn(Handle, f64) -> *mut Event;
    request_log_messages: fn(Handle, *const c_char) -> c_int;
    render_context_create: fn(*mut RenderCtx, Handle, *mut RenderParam) -> c_int;
    render_context_set_update_callback: fn(RenderCtx, extern "C" fn(*mut c_void), *mut c_void);
    render_context_update: fn(RenderCtx) -> u64;
    render_context_render: fn(RenderCtx, *mut RenderParam) -> c_int;
    render_context_report_swap: fn(RenderCtx);
    render_context_free: fn(RenderCtx);
}

pub enum Ev {
    Loaded,
    /// Playback finished on its own.
    Eof,
    /// The same, but the sound output never opened.
    EofSilent,
    Error(String),
}

pub struct Mpv {
    api: Api,
    h: Handle,
    rc: RenderCtx,
    wake: Box<AtomicBool>,
    last_log: String,
    /// Opened with --log.
    log: Option<std::fs::File>,
}

extern "C" fn on_update(p: *mut c_void) {
    // SAFETY: points at `Mpv::wake`, which outlives the render context.
    unsafe { (*(p as *const AtomicBool)).store(true, Ordering::Release) }
}
extern "C" fn get_proc(_: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { sdl2::sys::SDL_GL_GetProcAddress(name) as *mut c_void }
}

/// Loaded once and never unloaded: mpv's own threads can still be finishing
/// after it reports being destroyed, and would crash without their code.
fn lib() -> Result<&'static Library> {
    static LIB: OnceLock<Library> = OnceLock::new();
    if let Some(l) = LIB.get() {
        return Ok(l);
    }
    let l = open_lib()?;
    Ok(LIB.get_or_init(|| l))
}
/// Windows would otherwise also look for libraries in the folder the app was
/// started from. Called before anything else is loaded.
pub fn safe_dll_search() {
    #[cfg(windows)]
    unsafe {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn SetDefaultDllDirectories(flags: u32) -> c_int;
        }
        const LOAD_LIBRARY_SEARCH_DEFAULT_DIRS: u32 = 0x1000;
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
    }
}
fn open_lib() -> Result<Library> {
    let names: &[&str] = if cfg!(windows) {
        &["libmpv-2.dll", "mpv-2.dll"]
    } else {
        &["libmpv.so.2", "libmpv.so"]
    };
    let dir = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.to_path_buf()));
    let mut last = None;
    for n in names {
        for cand in [dir.as_ref().map(|d| d.join(n)), dir.as_ref().map(|d| d.join("lib").join(n)), 
            // The system's own copy, for builds from source. Never by bare name on
            // Windows, where that could pick up a planted file.
            cfg!(unix).then(|| n.into())]
            .into_iter()
            .flatten()
        {
            if cand.is_absolute() && !cand.exists() {
                continue;
            }
            match unsafe { Library::new(&cand) } {
                Ok(l) => return Ok(l),
                Err(e) => last = Some(e),
            }
        }
    }
    Err(anyhow!("{last:?}")).context("The video library (libmpv) could not be loaded")
}

/// libmpv refuses to start unless numbers use the C locale. Not thread-safe,
/// so this belongs at the start of the program.
pub fn plain_numbers() {
    #[cfg(unix)]
    unsafe {
        unsafe extern "C" {
            fn setlocale(cat: c_int, l: *const c_char) -> *mut c_char;
        }
        const LC_NUMERIC: c_int = 1;
        setlocale(LC_NUMERIC, c"C".as_ptr());
    }
}

impl Mpv {
    /// Must be called with the GL context current; the value must also be
    /// dropped on that thread, before the GL context.
    pub fn new() -> Result<Self> {
        let mut m = Self::bare(&[("vo", "libmpv"), ("hwdec", "auto-safe")])?;
        let mut init = GlInit { get_proc, ctx: null_mut() };
        let mut params = [
            RenderParam { kind: 1, data: c"opengl".as_ptr() as *mut c_void },
            RenderParam { kind: 2, data: &mut init as *mut _ as *mut c_void },
            RenderParam { kind: 0, data: null_mut() },
        ];
        let mut rc = null_mut();
        unsafe {
            m.check((m.api.render_context_create)(&mut rc, m.h, params.as_mut_ptr()))
                .context("mpv could not use OpenGL")?;
            m.rc = rc;
            (m.api.render_context_set_update_callback)(rc, on_update, &*m.wake as *const _ as *mut c_void);
        }
        Ok(m)
    }

    /// An mpv without a picture, for asking about and testing sound.
    fn bare(extra: &[(&str, &str)]) -> Result<Self> {
        unsafe {
            let api = Api::load(lib()?)?;
            let h = (api.create)();
            if h.is_null() {
                bail!("mpv could not start");
            }
            let mut m =
                Self { api, h, rc: null_mut(), wake: Box::new(AtomicBool::new(true)), last_log: String::new(), log: None };
            for (k, v) in [
                ("config", "no"),
                ("osc", "no"),
                ("osd-level", "0"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("ytdl", "no"),
                // Without these, a file that is really a playlist could send the
                // player, sign-in and all, to someone else's server.
                ("access-references", "no"),
                ("autoload-files", "no"),
                ("tls-verify", "yes"),
                // The built-in scripts are for mpv's own window.
                ("load-scripts", "no"),
                ("load-stats-overlay", "no"),
                ("load-console", "no"),
                ("load-auto-profiles", "no"),
                ("load-select", "no"),
                ("load-positioning", "no"),
                ("load-commands", "no"),
                ("load-context-menu", "no"),
                ("keep-open", "no"),
                ("idle", "yes"),
                ("cache", "yes"),
                ("demuxer-max-bytes", "256MiB"),
                ("demuxer-max-back-bytes", "96MiB"),
                ("audio-client-name", "Couchfin"),
                ("sub-font", "Inter"),
                ("sub-border-size", "2.5"),
                ("sub-shadow-offset", "1"),
                ("sub-margin-y", "54"),
            ] {
                m.option(k, v);
            }
            for (k, v) in extra {
                m.option(k, v);
            }
            #[cfg(unix)]
            if let Some(ca) = CA_FILES.iter().find(|p| std::path::Path::new(p).exists()) {
                m.option("tls-ca-file", ca);
            }
            // Written here and not by mpv, whose own log would hold the sign-in.
            if std::env::args().any(|a| a == "--log") {
                m.log = crate::config::private_file("player.log").ok();
            }
            #[cfg(feature = "testpad")]
            if let Ok(ao) = std::env::var("COUCHFIN_AO") {
                m.option("ao", &ao);
            }
            #[cfg(feature = "testpad")]
            for o in std::env::var("COUCHFIN_MPV").unwrap_or_default().split(' ') {
                if let Some((k, v)) = o.split_once('=') {
                    m.option(k, v);
                }
            }
            m.check((m.api.initialize)(m.h))?;
            let level = if m.log.is_some() { c"v" } else { c"error" };
            (m.api.request_log_messages)(m.h, level.as_ptr());

            Ok(m)
        }
    }

    fn check(&self, code: c_int) -> Result<()> {
        if code >= 0 { Ok(()) } else { Err(anyhow!(self.err(code))) }
    }
    fn err(&self, code: c_int) -> String {
        unsafe { CStr::from_ptr((self.api.error_string)(code)).to_string_lossy().into_owned() }
    }
    fn option(&mut self, k: &str, v: &str) {
        let (k, v) = (cs(k), cs(v));
        unsafe { (self.api.set_option_string)(self.h, k.as_ptr(), v.as_ptr()) };
    }
    pub fn set(&self, k: &str, v: &str) {
        let (k, v) = (cs(k), cs(v));
        unsafe { (self.api.set_property_string)(self.h, k.as_ptr(), v.as_ptr()) };
    }
    pub fn get(&self, k: &str) -> Option<String> {
        let k = cs(k);
        unsafe {
            let p = (self.api.get_property_string)(self.h, k.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.free)(p as *mut c_void);
            Some(s)
        }
    }
    pub fn get_f64(&self, k: &str) -> Option<f64> {
        self.get(k)?.parse().ok()
    }
    /// Muted or turned to zero for this app in the system's mixer.
    pub fn muted(&self) -> bool {
        self.flag("ao-mute") || self.get_f64("ao-volume").is_some_and(|v| v < 1.0)
    }
    pub fn flag(&self, k: &str) -> bool {
        self.get(k).as_deref() == Some("yes")
    }
    /// Sound outputs as (name for mpv, name for people).
    pub fn audio_devices(&self) -> Vec<(String, String)> {
        let list = self.json("audio-device-list");
        let all: Vec<(String, String)> = list
            .iter()
            .filter_map(|d| Some((d["name"].as_str()?.to_string(), d["description"].as_str()?.to_string())))
            .collect();
        tidy_devices(all)
    }
    pub fn json(&self, k: &str) -> Vec<serde_json::Value> {
        self.get(k).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }
    pub fn command(&self, args: &[&str]) -> Result<()> {
        let (_own, ptrs) = argv(args);
        self.check(unsafe { (self.api.command)(self.h, ptrs.as_ptr()) })
    }
    /// For commands that may touch the network and must not stall the interface.
    pub fn command_async(&self, args: &[&str]) {
        let (_own, ptrs) = argv(args);
        unsafe { (self.api.command_async)(self.h, 0, ptrs.as_ptr()) };
    }

    pub fn poll(&mut self) -> Vec<Ev> {
        let mut out = vec![];
        loop {
            unsafe {
                let e = &*(self.api.wait_event)(self.h, 0.0);
                match e.id {
                    0 => return out,
                    2 => {
                        let l = &*(e.data as *const LogMessage);
                        let s = redact(CStr::from_ptr(l.text).to_string_lossy().trim());
                        if let Some(f) = &mut self.log {
                            let _ = writeln!(f, "[{}] {s}", CStr::from_ptr(l.prefix).to_string_lossy());
                        }
                        if l.log_level <= LOG_ERROR {
                            eprintln!("mpv: {s}");
                            self.last_log = s;
                        }
                    }
                    7 => {
                        let f = &*(e.data as *const EndFile);
                        match f.reason {
                            0 => out.push(Ev::Eof),
                            // Without a sound device mpv still plays the picture, and
                            // only reports this once the file is over.
                            4 if f.error == AO_INIT_FAILED => out.push(Ev::EofSilent),
                            4 => {
                                let mut s = self.err(f.error);
                                if !self.last_log.is_empty() {
                                    s = format!("{s} ({})", self.last_log);
                                }
                                out.push(Ev::Error(s));
                            }
                            _ => {}
                        }
                    }
                    8 => out.push(Ev::Loaded),
                    _ => {}
                }
            }
        }
    }

    /// True once per new video frame.
    pub fn frame_ready(&self) -> bool {
        self.wake.swap(false, Ordering::AcqRel) && unsafe { (self.api.render_context_update)(self.rc) } & 1 != 0
    }
    pub fn render(&self, w: i32, h: i32) {
        let mut fbo = GlFbo { fbo: 0, w, h, internal_format: 0 };
        let (mut flip, mut block): (c_int, c_int) = (1, 0);
        let mut p = [
            RenderParam { kind: 3, data: &mut fbo as *mut _ as *mut c_void },
            RenderParam { kind: 4, data: &mut flip as *mut _ as *mut c_void },
            RenderParam { kind: 12, data: &mut block as *mut _ as *mut c_void },
            RenderParam { kind: 0, data: null_mut() },
        ];
        unsafe { (self.api.render_context_render)(self.rc, p.as_mut_ptr()) };
    }
    pub fn swapped(&self) {
        unsafe { (self.api.render_context_report_swap)(self.rc) }
    }
}

/// Linux lists the same speakers once per sound system; keep the main one.
fn tidy_devices(all: Vec<(String, String)>) -> Vec<(String, String)> {
    let driver = |n: &str| n.split_once('/').map(|p| p.0.to_string());
    let main = ["wasapi", "pipewire", "pulse", "alsa"]
        .into_iter()
        .find(|m| all.iter().any(|(n, _)| driver(n).as_deref() == Some(m)));
    let mut out = vec![("auto".to_string(), "Automatic".to_string())];
    out.extend(all.into_iter().filter(|(n, _)| main.is_some() && driver(n).as_deref() == main));
    out
}

pub fn list_audio_devices() -> Result<Vec<(String, String)>> {
    Ok(Mpv::bare(&[("vo", "null")])?.audio_devices())
}

/// Two rising tones on the chosen output. The answer is a sentence for the user.
pub fn test_sound(device: &str, stereo: bool) -> Result<String> {
    let name = "test-sound.wav";
    crate::config::private_file(name)?.write_all(&chime())?;
    let file = crate::config::dir().join(name);
    let r = (|| {
        let mut m = Mpv::bare(&[
            ("vo", "null"),
            ("audio-device", device),
            ("audio-channels", if stereo { "stereo" } else { "auto-safe" }),
        ])?;
        m.command(&["loadfile", &file.to_string_lossy()])?;
        let (start, mut unmuted, mut played) = (std::time::Instant::now(), false, false);
        while start.elapsed().as_secs() < 6 {
            for e in m.poll() {
                match e {
                    Ev::Eof if unmuted => {
                        return Ok("Couchfin was muted in the system's volume mixer. It is on again now.".into());
                    }
                    Ev::Eof if played => return Ok("Played. If you heard nothing, choose another output.".into()),
                    Ev::Eof | Ev::EofSilent => bail!("This output could not be opened. Choose another one."),
                    Ev::Error(e) => bail!("No sound: {e}"),
                    Ev::Loaded => {}
                }
            }
            played |= m.get("current-ao").is_some();
            if m.muted() {
                m.set("ao-mute", "no");
                if m.get_f64("ao-volume").is_some_and(|v| v < 1.0) {
                    m.set("ao-volume", "100");
                }
                unmuted = true;
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        bail!("The output did not answer. Choose another one.")
    })();
    let _ = std::fs::remove_file(&file);
    r
}

fn chime() -> Vec<u8> {
    const RATE: u32 = 48000;
    let mut pcm = vec![];
    for (hz, secs) in [(523.25f32, 0.45f32), (783.99, 0.9)] {
        let n = (RATE as f32 * secs) as usize;
        for i in 0..n {
            let t = i as f32 / RATE as f32;
            let fade = (t * 60.0).min(1.0) * (1.0 - i as f32 / n as f32);
            let v = ((t * hz * std::f32::consts::TAU).sin() * fade * 9000.0) as i16;
            pcm.extend([v.to_le_bytes(), v.to_le_bytes()].concat());
        }
    }
    let mut w = b"RIFF".to_vec();
    w.extend((36 + pcm.len() as u32).to_le_bytes());
    w.extend(b"WAVEfmt ");
    w.extend(16u32.to_le_bytes());
    w.extend([1u16.to_le_bytes(), 2u16.to_le_bytes()].concat());
    w.extend(RATE.to_le_bytes());
    w.extend((RATE * 4).to_le_bytes());
    w.extend([4u16.to_le_bytes(), 16u16.to_le_bytes()].concat());
    w.extend(b"data");
    w.extend((pcm.len() as u32).to_le_bytes());
    w.extend(pcm);
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn logs_hide_the_sign_in() {
        let s = redact("Failed to open http://h:8096/videos/1/master.m3u8?DeviceId=a&ApiKey=SECRET.\nnext line");
        assert_eq!(s, "Failed to open http://h:8096/videos/1/master.m3u8?\nnext line");
        assert!(!redact("header: Authorization: MediaBrowser Token=\"SECRET\"").contains("SECRET"));
        assert!(!redact("url='http://h/a?api_key=SECRET' x").contains("SECRET"));
    }
    #[test]
    fn keeps_one_sound_system() {
        let v = [("auto", "Autoselect"), ("pulse/a", "TV"), ("alsa/a", "TV raw"), ("sdl", "SDL")];
        let t = tidy_devices(v.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
        assert_eq!(t.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["auto", "pulse/a"]);
    }
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe {
            if !self.rc.is_null() {
                (self.api.render_context_free)(self.rc);
            }
            (self.api.terminate_destroy)(self.h);
        }
    }
}

/// Removes what could sign someone in: the query part of addresses, and
/// authorization headers.
pub fn redact(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for (n, line) in s.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let low = line.to_ascii_lowercase();
        if ["authorization", "token=", "token:", "mediabrowser"].iter().any(|w| low.contains(w)) {
            out += "(hidden: sign-in details)";
            continue;
        }
        let mut inside = false;
        for c in line.chars() {
            if c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | ')') {
                inside = false;
            }
            if !inside {
                out.push(c);
            }
            inside |= c == '?';
        }
    }
    out
}

fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}
fn argv(args: &[&str]) -> (Vec<CString>, Vec<*const c_char>) {
    let own: Vec<_> = args.iter().map(|a| cs(a)).collect();
    let ptrs = own.iter().map(|c| c.as_ptr()).chain([null()]).collect();
    (own, ptrs)
}
