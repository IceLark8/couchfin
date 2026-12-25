//! Minimal libmpv binding, loaded at runtime so the same binary works with
//! `libmpv-2.dll` on Windows and `libmpv.so.2` on Linux.
use anyhow::{Context, Result, anyhow, bail};
use libloading::Library;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicBool, Ordering};

type Handle = *mut c_void;
type RenderCtx = *mut c_void;
const AO_INIT_FAILED: c_int = -14;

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
        struct Api { $($name: unsafe extern "C" fn($($a),*) $(-> $r)?,)* _lib: Library }
        impl Api {
            unsafe fn load(lib: Library) -> Result<Self> {
                unsafe { Ok(Self { $($name: *lib.get(concat!("mpv_", stringify!($name), "\0").as_bytes())?,)* _lib: lib }) }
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
    Error(String),
}

pub struct Mpv {
    api: Api,
    h: Handle,
    rc: RenderCtx,
    wake: Box<AtomicBool>,
    last_log: String,
}

extern "C" fn on_update(p: *mut c_void) {
    // SAFETY: points at `Mpv::wake`, which outlives the render context.
    unsafe { (*(p as *const AtomicBool)).store(true, Ordering::Release) }
}
extern "C" fn get_proc(_: *mut c_void, name: *const c_char) -> *mut c_void {
    unsafe { sdl2::sys::SDL_GL_GetProcAddress(name) as *mut c_void }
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
        for cand in [dir.as_ref().map(|d| d.join(n)), dir.as_ref().map(|d| d.join("lib").join(n)), Some(n.into())]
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

impl Mpv {
    /// Must be called with the GL context current; the value must also be
    /// dropped on that thread, before the GL context.
    pub fn new() -> Result<Self> {
        // libmpv refuses to start unless numbers use the C locale.
        #[cfg(unix)]
        unsafe {
            unsafe extern "C" {
                fn setlocale(cat: c_int, l: *const c_char) -> *mut c_char;
            }
            const LC_NUMERIC: c_int = 1;
            setlocale(LC_NUMERIC, c"C".as_ptr());
        }
        unsafe {
            let api = Api::load(open_lib()?)?;
            let h = (api.create)();
            if h.is_null() {
                bail!("mpv could not start");
            }
            let mut m =
                Self { api, h, rc: null_mut(), wake: Box::new(AtomicBool::new(true)), last_log: String::new() };
            for (k, v) in [
                ("vo", "libmpv"),
                ("hwdec", "auto-safe"),
                ("config", "no"),
                ("osc", "no"),
                ("osd-level", "0"),
                ("input-default-bindings", "no"),
                ("input-vo-keyboard", "no"),
                ("terminal", "no"),
                ("ytdl", "no"),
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
            #[cfg(feature = "testpad")]
            if let Ok(ao) = std::env::var("COUCHFIN_AO") {
                m.option("ao", &ao);
            }
            m.check((m.api.initialize)(m.h))?;
            (m.api.request_log_messages)(m.h, c"error".as_ptr());

            let mut init = GlInit { get_proc, ctx: null_mut() };
            let mut params = [
                RenderParam { kind: 1, data: c"opengl".as_ptr() as *mut c_void },
                RenderParam { kind: 2, data: &mut init as *mut _ as *mut c_void },
                RenderParam { kind: 0, data: null_mut() },
            ];
            let mut rc = null_mut();
            m.check((m.api.render_context_create)(&mut rc, m.h, params.as_mut_ptr()))
                .context("mpv could not use OpenGL")?;
            m.rc = rc;
            (m.api.render_context_set_update_callback)(rc, on_update, &*m.wake as *const _ as *mut c_void);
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
    pub fn flag(&self, k: &str) -> bool {
        self.get(k).as_deref() == Some("yes")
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
                        let s = CStr::from_ptr(l.text).to_string_lossy().trim().to_string();
                        eprintln!("mpv: {s}");
                        self.last_log = s;
                    }
                    7 => {
                        let f = &*(e.data as *const EndFile);
                        match f.reason {
                            0 => out.push(Ev::Eof),
                            // Without a sound device mpv still plays the picture, and
                            // only reports this once the file is over.
                            4 if f.error == AO_INIT_FAILED => out.push(Ev::Eof),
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

fn cs(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}
fn argv(args: &[&str]) -> (Vec<CString>, Vec<*const c_char>) {
    let own: Vec<_> = args.iter().map(|a| cs(a)).collect();
    let ptrs = own.iter().map(|c| c.as_ptr()).chain([null()]).collect();
    (own, ptrs)
}
