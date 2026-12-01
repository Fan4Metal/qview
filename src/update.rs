//! Update check and installation: the latest release from the GitHub
//! Releases API, asked only when enabled (the installer's task, or About;
//! at most once a day, at start-up) or with About's "Check now" button. A
//! newer version is offered as a toolbar button whose menu installs it or
//! opens its release page. Installing downloads the release's installer
//! into the temporary folder, checks its size and SHA-256 against the
//! release's answer, then the program quits (asking about unsaved edits
//! and a print job as any quit does) and starts it silently; the installer
//! starts the program again (`/relaunch=1`, tools/setup.iss). Only the
//! installed copy offers it: a portable one, or a build run from `target\`,
//! would have the installed copy updated instead of itself.
//!
//! The same module in every app of the family (the egui-windows-app
//! guide); what differs is `FILE_STEM`, `portable` and the comparison of
//! versions.

use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::{SystemTime, UNIX_EPOCH};

/// The release files' name before `_<version>_Setup.exe`, as
/// tools/make_release.py writes it; also the User-Agent's name.
const FILE_STEM: &str = "qview";

/// Whether the settings are kept next to the exe (a portable copy).
fn portable() -> bool {
    crate::portable_dir().is_some()
}

const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// Cargo's version, without the commit `main::VERSION` adds: between
/// releases the next one with `-dev`.
const CURRENT: &str = env!("CARGO_PKG_VERSION");
const API_HOST: &str = "api.github.com";
/// Automatic checks are at least this far apart, in seconds.
pub const INTERVAL: u64 = 24 * 60 * 60;
/// Resolving, connecting, sending and receiving each give up after this.
const TIMEOUT_MS: i32 = 10_000;
/// A release's JSON is a few kilobytes, its notes included.
const MAX_ANSWER: usize = 1 << 20;
/// An installer larger than this is not taken (it is about 10 MB).
const MAX_INSTALLER: u64 = 512 << 20;
/// The installer's command line: no wizard but its progress, no questions
/// (a running copy is closed by the Restart Manager), the previous choices
/// kept, the program started again when done.
const INSTALLER_ARGS: [&str; 5] = ["/SILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/CLOSEAPPLICATIONS", "/relaunch=1"];

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// Not checked in this run.
    Unknown,
    Checking,
    UpToDate,
    /// A newer release.
    Newer(Release),
    /// Why the check failed (technical, in English).
    Failed(String),
}

/// The latest release, as far as the update needs it.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// `v0.5.0`.
    pub tag: String,
    /// Its installer, when the release has one.
    pub installer: Option<Installer>,
}

/// The release's file `<FILE_STEM>_<version>_Setup.exe`.
#[derive(Clone, Debug, PartialEq)]
pub struct Installer {
    pub name: String,
    pub size: u64,
    /// GitHub's digest of the file; older releases have none.
    pub sha256: Option<[u8; 32]>,
}

/// The installer's download.
enum Download {
    Idle,
    Running {
        /// Bytes received so far.
        done: Arc<AtomicU64>,
        total: u64,
        cancel: Arc<AtomicBool>,
        rx: Receiver<Result<PathBuf, String>>,
    },
    /// Downloaded and checked: the file to start.
    Ready(PathBuf),
    /// Why it failed (technical, in English).
    Failed(String),
}

pub struct Updates {
    /// Check at start-up, at most once per [`INTERVAL`] (a setting).
    pub enabled: bool,
    /// Unix seconds of the last check that got an answer (a setting).
    pub last_check: u64,
    pub status: Status,
    rx: Option<Receiver<Result<Release, String>>>,
    download: Download,
    /// The installer is ready and should be started: the app quits for it
    /// when nothing else asks a question (`take_install_request`).
    install_requested: bool,
}

impl Updates {
    pub fn new(enabled: bool, last_check: u64) -> Self {
        remove_downloads();
        Self { enabled, last_check, status: Status::Unknown, rx: None, download: Download::Idle, install_requested: false }
    }

    /// Check now on a background thread, unless a check is running.
    pub fn start(&mut self, ctx: &egui::Context) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = sync_channel(1);
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("update check".into()).spawn(move || {
            let _ = tx.send(latest_release());
            ctx.request_repaint();
        });
        match spawned {
            Ok(_) => {
                self.rx = Some(rx);
                self.status = Status::Checking;
            }
            Err(e) => self.status = Status::Failed(e.to_string()),
        }
    }

    /// Check if enabled and the last check is older than [`INTERVAL`].
    pub fn start_if_due(&mut self, ctx: &egui::Context) {
        if self.enabled && due(now(), self.last_check) {
            self.start(ctx);
        }
    }

    /// Take the result of a finished check or download; call it every frame.
    pub fn poll(&mut self) {
        if let Some(result) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.rx = None;
            self.status = match result {
                Ok(release) => {
                    self.last_check = now();
                    match is_newer(&release.tag, CURRENT) {
                        Some(true) => Status::Newer(release),
                        Some(false) => Status::UpToDate,
                        None => Status::Failed(format!("unexpected release tag {:?}", release.tag)),
                    }
                }
                Err(e) => {
                    log::info!("update check failed: {e}");
                    Status::Failed(e)
                }
            };
        }
        if let Download::Running { rx, .. } = &self.download
            && let Ok(result) = rx.try_recv()
        {
            self.download = match result {
                Ok(file) => {
                    self.install_requested = true;
                    Download::Ready(file)
                }
                Err(e) => {
                    log::warn!("update download failed: {e}");
                    Download::Failed(e)
                }
            };
        }
    }

    /// Tag of a newer release, if one was found.
    pub fn newer(&self) -> Option<&str> {
        self.release().map(|r| r.tag.as_str())
    }

    fn release(&self) -> Option<&Release> {
        match &self.status {
            Status::Newer(release) => Some(release),
            _ => None,
        }
    }

    /// Whether the newer release can be installed from here: it has an
    /// installer, and this is the installed copy.
    pub fn can_install(&self) -> bool {
        self.release().is_some_and(|r| r.installer.is_some()) && installed_copy()
    }

    /// Downloads the newer release's installer on a background thread;
    /// once it is there and checked, the install is requested.
    pub fn start_download(&mut self, ctx: &egui::Context) {
        if matches!(self.download, Download::Running { .. }) {
            return;
        }
        if let Download::Ready(_) = self.download {
            self.install_requested = true;
            return;
        }
        let Some((tag, installer)) = self.release().and_then(|r| Some((r.tag.clone(), r.installer.clone()?))) else {
            return;
        };
        let (tx, rx) = sync_channel(1);
        let done = Arc::new(AtomicU64::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let total = installer.size;
        let (thread_done, thread_cancel, ctx) = (done.clone(), cancel.clone(), ctx.clone());
        let spawned = std::thread::Builder::new().name("update download".into()).spawn(move || {
            let result = download(&tag, &installer, &thread_done, &thread_cancel, &ctx);
            let _ = tx.send(result);
            ctx.request_repaint();
        });
        self.download = match spawned {
            Ok(_) => Download::Running { done, total, cancel, rx },
            Err(e) => Download::Failed(e.to_string()),
        };
    }

    /// Stops a download; its thread drops the partial file.
    pub fn cancel_download(&mut self) {
        if let Download::Running { cancel, .. } = &self.download {
            cancel.store(true, Ordering::Relaxed);
            self.download = Download::Idle;
        }
    }

    /// The share of the installer received, while it downloads.
    pub fn progress(&self) -> Option<f32> {
        match &self.download {
            Download::Running { done, total, .. } => Some((done.load(Ordering::Relaxed) as f64 / (*total).max(1) as f64).min(1.0) as f32),
            _ => None,
        }
    }

    /// Why the last download failed.
    pub fn download_error(&self) -> Option<&str> {
        match &self.download {
            Download::Failed(e) => Some(e),
            _ => None,
        }
    }

    /// Whether the installer is downloaded and waits (its quit was
    /// cancelled).
    pub fn ready(&self) -> bool {
        matches!(self.download, Download::Ready(_))
    }

    /// The install was requested (the download finished, or "Install now"
    /// chosen) and is now under way: `true` once.
    pub fn take_install_request(&mut self) -> bool {
        std::mem::take(&mut self.install_requested) && self.ready()
    }

    /// Starts the downloaded installer, which waits for this process to
    /// end; called as the program quits, its settings saved.
    pub fn launch_installer(&self) -> Result<(), String> {
        let Download::Ready(file) = &self.download else {
            return Err("the installer is not downloaded".into());
        };
        std::process::Command::new(file).args(INSTALLER_ARGS).spawn().map(|_| ()).map_err(|e| format!("cannot start {}: {e}", file.display()))
    }
}

/// Page of the release with `tag`, built from Cargo.toml's repository, not
/// taken from the answer.
pub fn release_url(tag: &str) -> String {
    format!("{REPOSITORY}/releases/tag/{tag}")
}

/// `v0.5.0` shown as `0.5.0`.
pub fn version_of(tag: &str) -> &str {
    tag.trim_start_matches(['v', 'V'])
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Whether an automatic check is due; a clock set back counts as due.
fn due(now: u64, last: u64) -> bool {
    now < last || now - last >= INTERVAL
}

/// Whether this exe is the installed copy: Inno Setup's uninstaller lies
/// beside it (not in the portable zip, nor in `target\`), and the settings
/// are not portable.
fn installed_copy() -> bool {
    static INSTALLED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *INSTALLED.get_or_init(|| {
        !portable()
            && std::env::current_exe().ok().and_then(|exe| exe.parent().map(|dir| dir.join("unins000.exe").is_file())).unwrap_or(false)
    })
}

/// The folder the installer is downloaded to.
fn downloads_dir() -> PathBuf {
    std::env::temp_dir().join(format!("{}-update", FILE_STEM.to_lowercase()))
}

/// The installers of earlier updates, removed at start-up off the UI
/// thread; one still running (it started this copy) is left for next time.
fn remove_downloads() {
    let dir = downloads_dir();
    if dir.exists() {
        let _ = std::thread::Builder::new().name("update cleanup".into()).spawn(move || {
            let _ = std::fs::remove_dir_all(dir);
        });
    }
}

/// The installer's file name in the release with `tag`, as
/// tools/make_release.py names it.
fn installer_name(tag: &str) -> String {
    format!("{FILE_STEM}_{}_Setup.exe", version_of(tag))
}

/// The host and the path of the release's file `name`, built from
/// Cargo.toml's repository, not taken from the answer.
fn download_location(tag: &str, name: &str) -> Option<(&'static str, String)> {
    let rest = REPOSITORY.strip_prefix("https://")?;
    let slash = rest.find('/')?;
    let (host, repo) = rest.split_at(slash);
    Some((host, format!("{repo}/releases/download/{tag}/{name}")))
}

/// Downloads `installer` of release `tag` into [`downloads_dir`] and checks
/// it: its size, its SHA-256 when the release gives one, and that it is a
/// Windows program. A partial file has a name of its own (a cancelled
/// download may still be writing one) and is removed on failure.
fn download(tag: &str, installer: &Installer, done: &AtomicU64, cancel: &AtomicBool, ctx: &egui::Context) -> Result<PathBuf, String> {
    if installer.size > MAX_INSTALLER {
        return Err(format!("the installer is too large ({} bytes)", installer.size));
    }
    let (host, path) = download_location(tag, &installer.name).ok_or("the repository is not on GitHub")?;
    let dir = downloads_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    static PART: AtomicU64 = AtomicU64::new(0);
    let part = dir.join(format!("{}.{}.part", installer.name, PART.fetch_add(1, Ordering::Relaxed)));
    let result = (|| {
        let file = std::fs::File::create(&part).map_err(|e| format!("cannot create {}: {e}", part.display()))?;
        let mut out = std::io::BufWriter::new(file);
        let mut hash = crate::win::Sha256::new()?;
        let mut received = 0u64;
        let mut head = Vec::with_capacity(2);
        // A repaint for each per cent, not for each piece.
        let mut shown = 0u64;
        let agent = format!("{FILE_STEM}/{}", crate::VERSION);
        let status = crate::win::https_stream(host, &path, &agent, "", TIMEOUT_MS, |chunk| {
            if cancel.load(Ordering::Relaxed) {
                return Err("cancelled".into());
            }
            received += chunk.len() as u64;
            if received > installer.size {
                return Err("the installer is larger than the release says".into());
            }
            let need = 2usize.saturating_sub(head.len());
            head.extend_from_slice(&chunk[..need.min(chunk.len())]);
            out.write_all(chunk).map_err(|e| format!("cannot write {}: {e}", part.display()))?;
            hash.update(chunk)?;
            done.store(received, Ordering::Relaxed);
            let percent = received * 100 / installer.size.max(1);
            if percent != shown {
                shown = percent;
                ctx.request_repaint();
            }
            Ok(())
        })?;
        if status != 200 {
            return Err(format!("GitHub answered with HTTP {status}"));
        }
        out.flush().map_err(|e| format!("cannot write {}: {e}", part.display()))?;
        drop(out);
        if received != installer.size {
            return Err(format!("the download ended at {received} of {} bytes", installer.size));
        }
        if head != b"MZ" {
            return Err("the download is not a Windows program".into());
        }
        if let Some(expected) = installer.sha256
            && hash.finish()? != expected
        {
            return Err("the installer's SHA-256 does not match the release".into());
        }
        if cancel.load(Ordering::Relaxed) {
            return Err("cancelled".into());
        }
        let file = dir.join(&installer.name);
        let _ = std::fs::remove_file(&file);
        std::fs::rename(&part, &file).map_err(|e| format!("cannot rename {}: {e}", part.display()))?;
        Ok(file)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&part);
    }
    result
}

/// The latest release: drafts and pre-releases are left out by the API
/// itself.
fn latest_release() -> Result<Release, String> {
    let repo = REPOSITORY
        .strip_prefix("https://github.com/")
        .ok_or("the repository is not on GitHub")?;
    let (status, body) = crate::win::https_get(
        API_HOST,
        &format!("/repos/{repo}/releases/latest"),
        &format!("{FILE_STEM}/{}", crate::VERSION),
        "Accept: application/vnd.github+json\r\nX-GitHub-Api-Version: 2022-11-28",
        TIMEOUT_MS,
        MAX_ANSWER,
    )?;
    match status {
        200 => {}
        404 => return Err("no release is published".into()),
        403 | 429 => return Err("GitHub refused the request (rate limit), try later".into()),
        s => return Err(format!("GitHub answered with HTTP {s}")),
    }
    parse_release(&body)
}

/// The release in a `/releases/latest` answer: its `tag_name`, and the
/// asset named as its installer with its `size` and `digest`
/// (`sha256:<64 hex digits>`, or null).
fn parse_release(json: &[u8]) -> Result<Release, String> {
    let root = parse_json(&String::from_utf8_lossy(json)).ok_or("the answer from GitHub is not JSON")?;
    let tag = root.get("tag_name").and_then(Json::as_str).ok_or("no tag_name in the answer")?;
    let name = installer_name(tag);
    let installer = root
        .get("assets")
        .and_then(Json::as_array)
        .and_then(|assets| assets.iter().find(|a| a.get("name").and_then(Json::as_str) == Some(name.as_str())))
        .and_then(|asset| {
            let size = asset.get("size").and_then(Json::as_u64).filter(|&s| s > 0)?;
            let sha256 = asset.get("digest").and_then(Json::as_str).and_then(parse_digest);
            Some(Installer { name: name.clone(), size, sha256 })
        });
    Ok(Release { tag: tag.to_owned(), installer })
}

/// A JSON value; numbers are kept as their text.
#[derive(Debug, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(String),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

impl Json {
    fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    fn as_u64(&self) -> Option<u64> {
        match self {
            Json::Number(n) => n.parse().ok(),
            _ => None,
        }
    }

    fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Array(items) => Some(items),
            _ => None,
        }
    }
}

/// A JSON text as a [`Json`] value, `None` if it is not one. Written out
/// rather than taken from serde_json: the apps of the family read one
/// answer of the GitHub API with it, and not all of them have serde.
fn parse_json(text: &str) -> Option<Json> {
    let mut parser = JsonParser { s: text.as_bytes(), i: 0 };
    let value = parser.value(0)?;
    parser.space();
    (parser.i == parser.s.len()).then_some(value)
}

struct JsonParser<'a> {
    s: &'a [u8],
    i: usize,
}

impl JsonParser<'_> {
    /// Nesting deeper than this is refused (GitHub's answer has 3 levels).
    const MAX_DEPTH: usize = 64;

    fn space(&mut self) {
        while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    /// Skips spaces and takes `c` if it comes next.
    fn eat(&mut self, c: u8) -> bool {
        self.space();
        let found = self.s.get(self.i) == Some(&c);
        if found {
            self.i += 1;
        }
        found
    }

    fn value(&mut self, depth: usize) -> Option<Json> {
        if depth > Self::MAX_DEPTH {
            return None;
        }
        self.space();
        match *self.s.get(self.i)? {
            b'{' => {
                self.i += 1;
                let mut members = Vec::new();
                if self.eat(b'}') {
                    return Some(Json::Object(members));
                }
                loop {
                    self.space();
                    let key = self.string()?;
                    if !self.eat(b':') {
                        return None;
                    }
                    members.push((key, self.value(depth + 1)?));
                    if self.eat(b'}') {
                        return Some(Json::Object(members));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'[' => {
                self.i += 1;
                let mut items = Vec::new();
                if self.eat(b']') {
                    return Some(Json::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    if self.eat(b']') {
                        return Some(Json::Array(items));
                    }
                    if !self.eat(b',') {
                        return None;
                    }
                }
            }
            b'"' => self.string().map(Json::Str),
            b't' => self.word("true", Json::Bool(true)),
            b'f' => self.word("false", Json::Bool(false)),
            b'n' => self.word("null", Json::Null),
            b'-' | b'0'..=b'9' => {
                let start = self.i;
                while matches!(self.s.get(self.i), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) {
                    self.i += 1;
                }
                Some(Json::Number(String::from_utf8_lossy(&self.s[start..self.i]).into_owned()))
            }
            _ => None,
        }
    }

    fn word(&mut self, word: &str, value: Json) -> Option<Json> {
        self.s[self.i..].starts_with(word.as_bytes()).then(|| {
            self.i += word.len();
            value
        })
    }

    /// A string at the current place, its escapes decoded (a lone
    /// surrogate becomes U+FFFD).
    fn string(&mut self) -> Option<String> {
        if self.s.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(out).ok(),
                b'\\' => {
                    let escape = *self.s.get(self.i)?;
                    self.i += 1;
                    let ch = match escape {
                        b'"' => '"',
                        b'\\' => '\\',
                        b'/' => '/',
                        b'b' => '\u{8}',
                        b'f' => '\u{c}',
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'u' => self.unicode_escape()?,
                        _ => return None,
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                c if c < 0x20 => return None,
                c => out.push(c),
            }
        }
    }

    /// The character of `\uXXXX` (the `\u` taken), joining a surrogate pair.
    fn unicode_escape(&mut self) -> Option<char> {
        let high = self.hex4()?;
        if !(0xD800..0xDC00).contains(&high) {
            return Some(char::from_u32(high).unwrap_or('\u{FFFD}'));
        }
        if self.s.get(self.i..self.i + 2) != Some(b"\\u") {
            return Some('\u{FFFD}');
        }
        self.i += 2;
        let low = self.hex4()?;
        if !(0xDC00..0xE000).contains(&low) {
            return Some('\u{FFFD}');
        }
        char::from_u32(0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00))
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.s.get(self.i..self.i + 4)?;
        if !digits.iter().all(u8::is_ascii_hexdigit) {
            return None;
        }
        self.i += 4;
        u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
    }
}

/// `sha256:` and 64 hex digits as bytes; another algorithm is not checked.
fn parse_digest(digest: &str) -> Option<[u8; 32]> {
    let hex = digest.strip_prefix("sha256:")?.as_bytes();
    if hex.len() != 64 || !hex.iter().all(u8::is_ascii_hexdigit) {
        return None;
    }
    let mut out = [0u8; 32];
    for (byte, pair) in out.iter_mut().zip(hex.chunks(2)) {
        *byte = u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok()?;
    }
    Some(out)
}

/// `v1.2.3` or `1.2.3` as numbers, and whether it is a release: `1.2.3-dev`,
/// the version between releases, comes before `1.2.3`. Any other suffix is
/// not understood.
fn parse_version(s: &str) -> Option<(u32, u32, u32, bool)> {
    let s = version_of(s.trim());
    let (numbers, release) = match s.strip_suffix("-dev") {
        Some(n) => (n, false),
        None => (s, true),
    };
    let mut parts = numbers.split('.').map(|p| p.parse::<u32>().ok());
    let v = (parts.next()??, parts.next()??, parts.next()??, release);
    parts.next().is_none().then_some(v)
}

/// Whether release `tag` is newer than `current`; `None` if either is not
/// understood. Releases are never `-dev`: only a build between them is.
fn is_newer(tag: &str, current: &str) -> Option<bool> {
    let release = parse_version(tag).filter(|v| v.3)?;
    Some(release > parse_version(current)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_release() {
        // Shortened answer of /releases/latest, nested objects included.
        let json = format!(
            r#"{{
  "url": "https://api.github.com/repos/Fan4Metal/app/releases/1",
  "author": {{ "login": "Fan4Metal", "html_url": "https://github.com/Fan4Metal" }},
  "tag_name" : "v0.4.0",
  "name": "{FILE_STEM} 0.4.0",
  "body": "Notes with \"quotes\", \\ and [links](https://example.com)",
  "assets": [
    {{ "name": "{FILE_STEM}_0.4.0_portable.zip", "size": 9000000, "digest": null,
      "uploader": {{ "login": "Fan4Metal" }} }},
    {{ "name": "{FILE_STEM}_0.4.0_Setup.exe", "size": 8123456,
      "digest": "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad" }}
  ]
}}"#
        );
        let release = parse_release(json.as_bytes()).unwrap();
        assert_eq!(release.tag, "v0.4.0");
        let installer = release.installer.unwrap();
        assert_eq!(installer.name, format!("{FILE_STEM}_0.4.0_Setup.exe"));
        assert_eq!(installer.size, 8_123_456);
        assert_eq!(installer.sha256.unwrap()[..4], [0xba, 0x78, 0x16, 0xbf]);
        // No installer, no digest, no assets at all.
        let json = format!(r#"{{"tag_name":"v1.0.0","assets":[{{"name":"{FILE_STEM}_1.0.0_Setup.exe","size":5}}]}}"#);
        let release = parse_release(json.as_bytes()).unwrap();
        assert_eq!(release.installer.unwrap().sha256, None);
        assert_eq!(parse_release(br#"{"tag_name":"v1.0.0"}"#).unwrap().installer, None);
        assert_eq!(parse_release(br#"{"tag_name":"v1.0.0","assets":[{"name":"other.exe","size":5}]}"#).unwrap().installer, None);
        assert!(parse_release(br#"{"name":"v1.0.0"}"#).is_err());
        assert!(parse_release(br#"{"tag_name": 5}"#).is_err());
    }

    #[test]
    fn parses_json() {
        // `\u` escapes built here: é, and 😀 as a surrogate pair.
        let u = |hex: &str| format!("{}u{hex}", '\\');
        let text = format!(r#" {{ "a" : [1, -2.5e3, true, false, null, {{}}], "b": "x\"\\\/\n{}{}{}", "c": {{"d": []}} }} "#, u("00e9"), u("d83d"), u("de00"));
        let value = parse_json(&text).unwrap();
        let a = value.get("a").and_then(Json::as_array).unwrap();
        assert_eq!(a[0].as_u64(), Some(1));
        assert_eq!(a[1], Json::Number("-2.5e3".into()));
        assert_eq!(&a[2..5], &[Json::Bool(true), Json::Bool(false), Json::Null]);
        assert_eq!(a[5], Json::Object(Vec::new()));
        assert_eq!(value.get("b").and_then(Json::as_str), Some("x\"\\/\né😀"));
        assert_eq!(value.get("c").and_then(|c| c.get("d")), Some(&Json::Array(Vec::new())));
        // A lone surrogate, Russian text as it is.
        assert_eq!(parse_json(&format!("\"{}!\"", u("d83d"))), Some(Json::Str("\u{FFFD}!".into())));
        assert_eq!(parse_json(r#""Выпуск""#), Some(Json::Str("Выпуск".into())));
        // Not JSON.
        let short = format!("\"{}\"", u("12"));
        for bad in ["", "{", r#"{"a" 1}"#, r#"{"a":1,}"#, "[1 2]", r#""a"#, r#""\x""#, &short, "tru", "{} x", "\"a\nb\""] {
            assert_eq!(parse_json(bad), None, "{bad:?}");
        }
        assert_eq!(parse_json(&"[".repeat(100)), None);
    }

    #[test]
    fn reads_digests() {
        let d = parse_digest("sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855").unwrap();
        assert_eq!((d[0], d[31]), (0xe3, 0x55));
        assert_eq!(parse_digest("sha512:e3b0"), None);
        assert_eq!(parse_digest("sha256:e3b0"), None);
        assert_eq!(parse_digest("sha256:zz b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b8"), None);
    }

    #[test]
    fn builds_the_download_location() {
        let name = format!("{FILE_STEM}_0.4.0_Setup.exe");
        assert_eq!(installer_name("v0.4.0"), name);
        let (host, path) = download_location("v0.4.0", &name).unwrap();
        assert_eq!(host, "github.com");
        let repo = REPOSITORY.strip_prefix("https://github.com").unwrap();
        assert!(repo.starts_with("/Fan4Metal/"), "{repo}");
        assert_eq!(path, format!("{repo}/releases/download/v0.4.0/{name}"));
    }

    #[test]
    fn compares_versions() {
        assert_eq!(parse_version("v0.4.0"), Some((0, 4, 0, true)));
        assert_eq!(parse_version("0.3.0-dev"), Some((0, 3, 0, false)));
        assert_eq!(parse_version("v1.2"), None);
        assert_eq!(parse_version("v1.2.3.4"), None);
        assert_eq!(parse_version("v1.2.3-beta"), None);
        assert_eq!(is_newer("v0.4.1", "0.4.0"), Some(true));
        assert_eq!(is_newer("v0.10.0", "0.9.9"), Some(true));
        assert_eq!(is_newer("v0.4.0", "0.4.0"), Some(false));
        assert_eq!(is_newer("v0.3.9", "0.4.0"), Some(false));
        // Between releases: after the last one, before the next.
        assert_eq!(is_newer("v0.2.0", "0.3.0-dev"), Some(false));
        assert_eq!(is_newer("v0.3.0", "0.3.0-dev"), Some(true));
        assert_eq!(is_newer("nightly", "0.4.0"), None);
        assert_eq!(is_newer("v0.4.0-dev", "0.3.0"), None);
        assert_eq!(version_of("v0.5.0"), "0.5.0");
    }

    /// Asks GitHub for real: `cargo test update -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn asks_github() {
        let release = latest_release().unwrap();
        assert!(parse_version(&release.tag).is_some(), "{}", release.tag);
        assert!(release.installer.is_some(), "no installer in {}", release.tag);
    }

    /// Downloads the latest release's installer for real and checks it:
    /// `cargo test update -- --ignored`.
    #[test]
    #[ignore = "needs the network"]
    fn downloads_the_installer() {
        let release = latest_release().unwrap();
        let installer = release.installer.unwrap();
        let (done, cancel) = (AtomicU64::new(0), AtomicBool::new(false));
        let file = download(&release.tag, &installer, &done, &cancel, &egui::Context::default()).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().len(), installer.size);
        assert_eq!(done.load(Ordering::Relaxed), installer.size);
        std::fs::remove_file(file).unwrap();
    }

    #[test]
    fn checks_once_a_day() {
        assert!(due(INTERVAL, 0));
        assert!(!due(1000 + INTERVAL - 1, 1000));
        assert!(due(1000 + INTERVAL, 1000));
        assert!(due(500, 1000));
    }
}
