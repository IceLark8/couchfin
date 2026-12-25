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
    /// Look for a new version at the start and offer it.
    pub auto_update: bool,
    /// A version the viewer said no to; only offered again when asked for.
    pub declined: String,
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
            auto_update: true,
            declined: String::new(),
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
/// The settings folder, closed to other users of the computer.
fn make_dir() -> std::io::Result<()> {
    std::fs::create_dir_all(dir())?;
    #[cfg(unix)]
    std::fs::set_permissions(dir(), std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    Ok(())
}
/// A new, empty file in the settings folder that only its owner can read.
pub fn private_file(name: &str) -> std::io::Result<std::fs::File> {
    make_dir()?;
    let p = dir().join(name);
    // An older file could have looser permissions.
    let _ = std::fs::remove_file(&p);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(p)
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
    pub fn save(&self) -> bool {
        let p = path();
        let write = || -> std::io::Result<()> {
            std::io::Write::write_all(&mut private_file("config.tmp")?, &serde_json::to_vec_pretty(self).unwrap())?;
            std::fs::rename(p.with_extension("tmp"), &p)
        };
        match write() {
            Ok(()) => true,
            Err(e) => {
                eprintln!("could not save settings: {e}");
                false
            }
        }
    }
}
