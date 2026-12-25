//! Updates from the project's GitHub releases. A release carries update.json,
//! which names the packages and their checksums, and update.json.sig, a
//! signature made with a key that is not on GitHub. Whoever takes over the
//! repository can therefore still not hand out a changed app.
use anyhow::{Context, Result, anyhow, bail};
use ring::{digest, signature};
use serde::Deserialize;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

const REPO: &str = "https://github.com/IceLark8/couchfin/releases";
const PUBLIC_KEY: &str = "8c26073cf348621e936de4c7605009ba3ce7395550e475246478cea5cbcbd711";
const SYSTEM: &str = if cfg!(windows) { "windows-x86_64" } else { "linux-x86_64" };
const EXE: &str = if cfg!(windows) { "couchfin.exe" } else { "couchfin" };
const MAX_PACKAGE: u64 = 300 << 20;
const MAX_UNPACKED: u64 = 900 << 20;

#[derive(Clone, Debug, Deserialize)]
struct File {
    name: String,
    size: u64,
    sha256: String,
}
#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    version: String,
    #[serde(default)]
    notes: String,
    files: HashMap<String, File>,
}
/// A newer version than this one.
#[derive(Clone, Debug)]
pub struct Offer {
    pub version: String,
    pub notes: String,
    file: File,
}
#[derive(Default)]
pub struct Progress {
    pub got: AtomicU64,
    pub cancel: AtomicBool,
}

/// Where the app lives. Asked once at the start, because the answer changes
/// when an update moves the running program aside.
fn exe() -> Option<&'static Path> {
    static EXE: OnceLock<Option<PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_deref()
}
pub fn remember_place() {
    exe();
}
/// Only a folder made from our package may be replaced: not a source build,
/// and not a copy that a package manager or another user looks after.
pub fn can_install() -> bool {
    let lib = if cfg!(windows) { "libmpv-2.dll" } else { "lib/libmpv.so.2" };
    exe().and_then(Path::parent).is_some_and(|d| {
        let probe = d.join(".couchfin-write-test");
        let packaged = exe().unwrap().ends_with(EXE) && d.join(lib).exists() && d.join("README.txt").exists();
        let ok = packaged && std::fs::write(&probe, b"").is_ok();
        let _ = std::fs::remove_file(&probe);
        ok
    })
}
/// Start the app again, now from the new files.
pub fn restart() -> Result<()> {
    let mut c = std::process::Command::new(exe().context("own path unknown")?);
    c.args(std::env::args_os().skip(1));
    #[cfg(unix)]
    {
        // The same process carries on, so Steam does not think the app has closed.
        Err(std::os::unix::process::CommandExt::exec(&mut c).into())
    }
    #[cfg(not(unix))]
    {
        c.spawn()?;
        Ok(())
    }
}

fn test_base() -> Option<String> {
    if cfg!(feature = "testpad") { std::env::var("COUCHFIN_UPDATE_URL").ok() } else { None }
}
fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(20)))
        .timeout_global(Some(Duration::from_secs(1800)))
        .https_only(test_base().is_none())
        .http_status_as_error(false)
        .user_agent("Couchfin")
        .build()
        .into()
}
fn small(url: &str) -> Result<Option<Vec<u8>>> {
    let mut r = agent().get(url).call().map_err(|_| anyhow!("GitHub can't be reached"))?;
    match r.status().as_u16() {
        200 => Ok(Some(r.body_mut().with_config().limit(256 << 10).read_to_vec()?)),
        // No release yet, or the project is not public.
        404 => Ok(None),
        s => bail!("GitHub answered with an error ({s})"),
    }
}

/// Looks for a newer version. `None` when this is the latest.
pub fn check() -> Result<Option<Offer>> {
    let base = test_base().unwrap_or_else(|| format!("{REPO}/latest/download"));
    let Some(text) = small(&format!("{base}/update.json"))? else { return Ok(None) };
    let sig = small(&format!("{base}/update.json.sig"))?.context("The update is not signed")?;
    read_manifest(&text, &sig, PUBLIC_KEY, env!("CARGO_PKG_VERSION"))
}

fn read_manifest(text: &[u8], sig: &[u8], key: &str, have: &str) -> Result<Option<Offer>> {
    // Nothing in the file is looked at before the signature has been checked.
    signature::UnparsedPublicKey::new(&signature::ED25519, unhex(key))
        .verify(text, sig)
        .map_err(|_| anyhow!("The update's signature is wrong, so it was ignored"))?;
    let mut m: Manifest = serde_json::from_slice(text).context("The update file can't be read")?;
    let new = number(&m.version).context("The update has no proper version")?;
    // Never backwards: an old release could bring back a fixed hole.
    if Some(new) <= number(have) {
        return Ok(None);
    }
    let Some(file) = m.files.remove(SYSTEM) else { return Ok(None) };
    let plain = |c: char| c.is_ascii_alphanumeric() || "-_.".contains(c);
    if !file.name.chars().all(plain) || file.size > MAX_PACKAGE {
        bail!("The update file can't be used");
    }
    Ok(Some(Offer { version: m.version, notes: m.notes, file }))
}
fn number(v: &str) -> Option<[u32; 3]> {
    let mut n = v.split('.').map(|p| p.parse().ok());
    let r = [n.next()??, n.next()??, n.next()??];
    n.next().is_none().then_some(r)
}
fn unhex(s: &str) -> Vec<u8> {
    (0..s.len() / 2).filter_map(|i| u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()).collect()
}

impl Offer {
    pub fn size(&self) -> u64 {
        self.file.size
    }
    /// Downloads, checks and puts the new version in place. On any failure the
    /// installed version is left as it was.
    pub fn install(&self, p: &Progress) -> Result<()> {
        let base = test_base().unwrap_or_else(|| format!("{REPO}/download/v{}", self.version));
        let mut r = agent()
            .get(format!("{base}/{}", self.file.name))
            .call()
            .map_err(|_| anyhow!("GitHub can't be reached"))?;
        if r.status() != 200 {
            bail!("The download is not there ({})", r.status());
        }
        let mut data = Vec::with_capacity(self.file.size as usize);
        let mut from = r.body_mut().with_config().limit(self.file.size + 1).reader();
        let mut buf = vec![0; 128 << 10];
        loop {
            if p.cancel.load(Ordering::Relaxed) {
                bail!("Cancelled");
            }
            let n = from.read(&mut buf).map_err(|_| anyhow!("The download was interrupted"))?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&buf[..n]);
            p.got.store(data.len() as u64, Ordering::Relaxed);
            crate::load::mark_dirty();
        }
        let sum = digest::digest(&digest::SHA256, &data);
        if data.len() as u64 != self.file.size || sum.as_ref() != unhex(&self.file.sha256) {
            bail!("The download was damaged");
        }
        put(&data, exe().and_then(Path::parent).context("own folder unknown")?, EXE)
    }
}

/// Unpack beside the installed files, then swap them.
fn put(package: &[u8], home: &Path, exe: &str) -> Result<()> {
    let new = home.join(".update-new");
    let _ = std::fs::remove_dir_all(&new);
    std::fs::create_dir(&new).context("The app's folder can't be written")?;
    let r = unpack(package, &new).and_then(|_| {
        if !new.join(exe).is_file() {
            bail!("The update is incomplete");
        }
        swap(home, &new, exe)
    });
    let _ = std::fs::remove_dir_all(&new);
    r
}
fn unpack(package: &[u8], to: &Path) -> Result<()> {
    let mut left = MAX_UNPACKED;
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(package));
    for e in tar.entries()? {
        let mut e = e?;
        let path = e.path()?.into_owned();
        // The package has one folder at the top, which is dropped here.
        let mut parts = path.components();
        parts.next();
        let rel = parts.as_path();
        if rel.as_os_str().is_empty() {
            continue;
        }
        if !path.components().all(|c| matches!(c, Component::Normal(_))) {
            bail!("The update has an unexpected path");
        }
        let at = to.join(rel);
        match e.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&at)?,
            tar::EntryType::Regular => {
                left = left.checked_sub(e.size()).context("The update is too large")?;
                std::fs::create_dir_all(at.parent().unwrap())?;
                let mut f = std::fs::File::options().write(true).create_new(true).open(&at)?;
                std::io::copy(&mut e, &mut f)?;
                f.sync_all()?;
                #[cfg(unix)]
                {
                    let run = e.header().mode()? & 0o100 != 0;
                    let mode = if run { 0o755 } else { 0o644 };
                    std::fs::set_permissions(&at, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
                }
            }
            _ => bail!("The update has an unexpected kind of file"),
        }
    }
    Ok(())
}
/// Renames only, so it also works on files in use. The program itself goes
/// last: until then a restart still finds the old one.
fn swap(home: &Path, new: &Path, exe: &str) -> Result<()> {
    let old = home.join("previous");
    if old.exists() {
        std::fs::remove_dir_all(&old).context("The previous version can't be removed")?;
    }
    std::fs::create_dir(&old)?;
    let mut names: Vec<_> = std::fs::read_dir(new)?.map(|e| Ok(e?.file_name())).collect::<Result<_>>()?;
    names.sort_by_key(|n| n == exe);
    let mut done = vec![];
    let r = (|| -> std::io::Result<()> {
        for n in &names {
            let had = home.join(n).exists();
            if had {
                std::fs::rename(home.join(n), old.join(n))?;
            }
            done.push((n, had, false));
            std::fs::rename(new.join(n), home.join(n))?;
            done.last_mut().unwrap().2 = true;
        }
        Ok(())
    })();
    if let Err(e) = r {
        for (n, had, placed) in done.into_iter().rev() {
            if placed {
                let _ = std::fs::rename(home.join(n), new.join(n));
            }
            if had {
                let _ = std::fs::rename(old.join(n), home.join(n));
            }
        }
        return Err(anyhow!("The new files can't be put in place ({e})"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    fn pack(files: &[(&str, &str)]) -> Vec<u8> {
        let mut t = tar::Builder::new(flate2::write::GzEncoder::new(vec![], flate2::Compression::fast()));
        for (n, s) in files {
            let mut h = tar::Header::new_gnu();
            // Written directly, because the crate refuses to make bad paths.
            h.as_old_mut().name[..n.len()].copy_from_slice(n.as_bytes());
            h.set_size(s.len() as u64);
            h.set_mode(0o755);
            h.set_cksum();
            t.append(&h, s.as_bytes()).unwrap();
        }
        t.into_inner().unwrap().finish().unwrap()
    }
    fn home(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("couchfin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("lib")).unwrap();
        std::fs::write(d.join("app"), "old").unwrap();
        std::fs::write(d.join("lib/a"), "old").unwrap();
        d
    }

    #[test]
    fn only_signed_and_newer() {
        let k = Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap();
        let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let key = hex(k.public_key().as_ref());
        let text = format!(r#"{{"version":"1.10.0","files":{{"{SYSTEM}":{{"name":"a.tar.gz","size":5,"sha256":"00"}}}}}}"#);
        let sig = k.sign(text.as_bytes());
        let read = |t: &str, have| read_manifest(t.as_bytes(), sig.as_ref(), &key, have);
        assert_eq!(read(&text, "1.9.3").unwrap().unwrap().version, "1.10.0");
        assert!(read(&text, "1.10.0").unwrap().is_none());
        assert!(read(&text, "2.0.0").unwrap().is_none());
        assert!(read(&text.replace("1.10.0", "1.11.0"), "1.9.3").is_err());
        assert_eq!(unhex(PUBLIC_KEY).len(), 32);
        assert!(read_manifest(text.as_bytes(), sig.as_ref(), PUBLIC_KEY, "1.0.0").is_err());
    }
    #[test]
    fn replaces_and_keeps_the_previous_version() {
        let d = home("swap");
        put(&pack(&[("c/app", "new"), ("c/lib/b", "new"), ("c/extra", "x")]), &d, "app").unwrap();
        let read = |p: &str| std::fs::read_to_string(d.join(p)).ok();
        assert_eq!(read("app").as_deref(), Some("new"));
        assert_eq!(read("lib/b").as_deref(), Some("new"));
        assert_eq!(read("lib/a"), None);
        assert_eq!(read("previous/app").as_deref(), Some("old"));
        assert_eq!(read("previous/lib/a").as_deref(), Some("old"));
        assert!(!d.join(".update-new").exists());
        // And once more over the leftovers.
        put(&pack(&[("c/app", "newer")]), &d, "app").unwrap();
        assert_eq!(read("previous/app").as_deref(), Some("new"));
        let _ = std::fs::remove_dir_all(d);
    }
    #[test]
    fn bad_packages_change_nothing() {
        let d = home("bad");
        for p in [
            pack(&[("c/app", "new"), ("c/../../evil", "x")]),
            pack(&[("/c/app", "new")]),
            pack(&[("c/other", "new")]),
            b"not a package".to_vec(),
        ] {
            assert!(put(&p, &d, "app").is_err());
            assert_eq!(std::fs::read_to_string(d.join("app")).unwrap(), "old");
        }
        assert!(!d.join("../evil").exists());
        let _ = std::fs::remove_dir_all(d);
    }
}
