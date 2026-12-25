use crate::api::User;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub server: String,
    pub token: String,
    pub user: User,
    pub device_id: String,
    /// Remembered from the last choice in the player, e.g. "ukr".
    pub audio_lang: String,
    /// "" = the file's default, "no" = off, else a language.
    pub sub_lang: String,
    pub sub_scale: f32,
    /// mpv's name for the sound output, or "auto".
    pub audio_device: String,
    /// Mix surround down to two speakers.
    pub stereo: bool,
    pub light: bool,
    /// Bits per second the server may send; 0 plays the original file.
    pub max_bitrate: u64,
    /// Skip intros and recaps without asking.
    pub auto_skip: bool,
    /// Ask "Are you still watching?" after this many episodes left alone; 0 = never.
    pub ask_after: u32,
    /// Language last used to look for subtitles online.
    pub find_lang: String,
}
impl Default for Config {
    fn default() -> Self {
        Self {
            server: String::new(),
            token: String::new(),
            user: User::default(),
            device_id: String::new(),
            audio_lang: String::new(),
            sub_lang: String::new(),
            sub_scale: 1.0,
            audio_device: "auto".into(),
            stereo: false,
            light: false,
            max_bitrate: 0,
            auto_skip: false,
            ask_after: 3,
            find_lang: String::new(),
        }
    }
}

pub fn dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".config")))
    };
    base.unwrap_or_else(|| ".".into()).join("couchfin")
}
fn path() -> PathBuf {
    dir().join("config.json")
}

impl Config {
    pub fn channels(&self) -> &'static str {
        if self.stereo { "stereo" } else { "auto-safe" }
    }
    pub fn load() -> Self {
        let mut c: Config =
            std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        if c.device_id.is_empty() {
            use std::hash::{BuildHasher, RandomState};
            c.device_id = format!("couchfin-{:016x}", RandomState::new().hash_one(std::process::id()));
            c.save();
        }
        c
    }
    /// The file holds an access token, so only the owner may read it.
    pub fn save(&self) {
        let p = path();
        let write = || -> std::io::Result<()> {
            std::fs::create_dir_all(p.parent().unwrap())?;
            let tmp = p.with_extension("tmp");
            let mut o = std::fs::OpenOptions::new();
            o.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
            std::io::Write::write_all(&mut o.open(&tmp)?, &serde_json::to_vec_pretty(self).unwrap())?;
            std::fs::rename(&tmp, &p)
        };
        if let Err(e) = write() {
            eprintln!("could not save settings: {e}");
        }
    }
}
