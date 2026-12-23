//! Images inside ZIP, RAR and 7z archives (comic books, `.cbz`, `.cbr` and
//! `.cb7`), read without unpacking.
//!
//! An image in an archive has a path made of the archive's and its own
//! within it, `D:\Comics\book.cbz\012.jpg` or `...\book.cbz\ch1\001.png`;
//! the archive is listed as a folder of those (`folder::scan_archive`), and
//! the code that reads files reads through [`read`] and [`metadata`]. Such
//! images are read-only: what would change the file (deletion, renaming,
//! saving over, conversion beside it, the favourites) is refused by `App`,
//! and only the `image` crate decodes them (Windows' codecs and libheif
//! read from a file). The archive is opened anew for each read: its central
//! directory is read in about a millisecond for a few hundred pages.
//!
//! Which of the three an archive is comes from its first bytes, not its
//! extension: many `.cbr` files are ZIPs renamed. RAR is read by RARLab's
//! UnRAR (`unrar-ng-sys`), which opens the file by name and goes through
//! its entries in order (see [`rar`]); 7z by `sevenz-rust2` (see
//! [`sevenz`]).

use std::fs::File;
use std::io::{BufReader, Read};
use std::path::{Component, Path, PathBuf};

use zip::ZipArchive;

/// Extensions of the archives opened as folders, lowercase.
pub const EXTENSIONS: &[&str] = &["cbz", "zip", "cbr", "rar", "cb7", "7z"];

/// What an archive holds its files in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Zip,
    Rar,
    SevenZ,
}

/// The format of `archive` from its signature: RAR 1.5-4 and RAR 5 start
/// with `Rar!\x1a\x07`, 7z with `7z\xbc\xaf\x27\x1c`; anything else is left
/// to the ZIP reader.
fn format(archive: &Path) -> std::io::Result<Format> {
    let mut head = [0u8; 6];
    let mut file = File::open(archive)?;
    let mut n = 0;
    while n < head.len() {
        match file.read(&mut head[n..])? {
            0 => break,
            k => n += k,
        }
    }
    Ok(match &head[..n] {
        b"Rar!\x1a\x07" => Format::Rar,
        b"7z\xbc\xaf\x27\x1c" => Format::SevenZ,
        _ => Format::Zip,
    })
}

/// Extensions of comic book archives, lowercase: shown in the gallery
/// among the sub-folders (`folder::read`), other archives are not.
pub const COMICS: &[&str] = &["cbz", "cbr", "cb7"];

/// Whether `path` has a comic book archive's extension.
pub fn is_comic(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| COMICS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Whether `path` has an archive's extension (it may not exist).
pub fn is_archive(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(e)))
}

/// Whether `path` is an archive file that is there.
pub fn is_archive_file(path: &Path) -> bool {
    is_archive(path) && path.is_file()
}

/// The archive `path` is in and its name within it (`/` between folders),
/// if it is in one. Only paths with a folder named like an archive are
/// looked at on disk, so that this costs nothing for the others.
pub fn split(path: &Path) -> Option<(PathBuf, String)> {
    let archive = path.ancestors().skip(1).find(|a| is_archive(a) && a.is_file())?;
    let inner = path.strip_prefix(archive).ok()?;
    let parts: Vec<String> = inner.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| (archive.to_path_buf(), parts.join("/")))
}

/// Another folder or archive than `dir` is shown: what is kept of a solid
/// archive read before is let go (see `solid`).
pub fn release_unless(dir: &Path) {
    solid::release_unless(dir);
}

/// Keeps the solid archives of `paths` open while it lives (see
/// `solid`), so that a pass over their pages unpacks each once.
pub struct Hold {
    _archives: solid::Hold,
}

/// A [`Hold`] of the archives of `paths` (images in archives).
pub fn hold(paths: &[PathBuf]) -> Hold {
    Hold { _archives: solid::hold(paths.iter().filter_map(|p| split(p).map(|(archive, _)| archive)).collect()) }
}

/// Whether `path` is an image in an archive.
pub fn inside(path: &Path) -> bool {
    split(path).is_some()
}

/// The folder on disk that holds `path`: its own, or its archive's.
pub fn folder_of(path: &Path) -> Option<PathBuf> {
    match split(path) {
        Some((archive, _)) => archive.parent().map(Path::to_path_buf),
        None if is_archive_file(path) => path.parent().map(Path::to_path_buf),
        None => path.parent().map(Path::to_path_buf),
    }
}

/// The folder of the tree that stands for `dir`: an archive is not in it,
/// its folder is.
pub fn tree_folder(dir: &Path) -> PathBuf {
    match dir.parent() {
        Some(parent) if is_archive_file(dir) => parent.to_path_buf(),
        _ => dir.to_path_buf(),
    }
}

/// Whether `path` is a file to show: one on disk, or an image in an
/// archive that is there.
pub fn is_file(path: &Path) -> bool {
    path.is_file() || inside(path)
}

/// The contents of `path`, a file or an image in an archive.
pub fn read(path: &Path) -> std::io::Result<Vec<u8>> {
    let Some((archive, inner)) = split(path) else { return std::fs::read(path) };
    match format(&archive)? {
        Format::Rar => return rar::read(&archive, &inner),
        Format::SevenZ => return sevenz::read(&archive, &inner),
        Format::Zip => {}
    }
    let mut zip = open(&archive)?;
    let i = find(&zip, &inner).ok_or(std::io::ErrorKind::NotFound)?;
    let mut entry = zip.by_index(i).map_err(std::io::Error::other)?;
    let mut bytes = Vec::with_capacity(entry.size().min(1 << 30) as usize);
    entry.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The size and the last write time (FILETIME) of `path`, a file or an
/// image in an archive.
pub fn metadata(path: &Path) -> Option<(u64, u64)> {
    use std::os::windows::fs::MetadataExt;
    let Some((archive, inner)) = split(path) else {
        let m = std::fs::metadata(path).ok()?;
        return Some((m.len(), m.last_write_time()));
    };
    match format(&archive).ok()? {
        Format::Rar => return rar::metadata(&archive, &inner),
        Format::SevenZ => return sevenz::metadata(&archive, &inner),
        Format::Zip => {}
    }
    let mut zip = open(&archive).ok()?;
    let i = find(&zip, &inner)?;
    let entry = zip.by_index(i).ok()?;
    Some((entry.size(), modified(&entry, &archive)))
}

/// An image of an archive's listing.
pub struct Item {
    pub path: PathBuf,
    pub size: u64,
    /// FILETIME.
    pub modified: u64,
}

/// The images in `archive` that the `image` crate reads, in the order they
/// are stored. Folders, macOS's resource forks (`__MACOSX`) and hidden
/// files are left out, and names that would leave the archive (`..`, a
/// drive) too.
pub fn list(archive: &Path) -> std::io::Result<Vec<Item>> {
    match format(archive)? {
        Format::Rar => return rar::list(archive),
        Format::SevenZ => return sevenz::list(archive),
        Format::Zip => {}
    }
    let mut zip = open(archive)?;
    let mut items = Vec::new();
    for i in 0..zip.len() {
        let Ok(entry) = zip.by_index(i) else { continue };
        if entry.is_dir() {
            continue;
        }
        // With `\` between folders: paths are compared as text.
        let Some(name) = entry.enclosed_name().map(|n| n.components().collect::<PathBuf>()) else { continue };
        if !shown(&name) {
            continue;
        }
        items.push(Item { path: archive.join(name), size: entry.size(), modified: modified(&entry, archive) });
    }
    Ok(items)
}

/// Whether the entry `name` (within the archive, `\` between folders) is
/// listed: an image the `image` crate reads, not hidden and not macOS's
/// leftovers.
fn shown(name: &Path) -> bool {
    let hidden = name.components().any(|c| {
        let c = c.as_os_str().to_string_lossy();
        c.starts_with('.') || c.eq_ignore_ascii_case("__MACOSX")
    });
    !hidden && own_format(name)
}

/// An entry's name as `split` gives it: `/` between folders,
/// lowercase, to be compared ignoring case.
fn key(name: &Path) -> String {
    name.to_string_lossy().replace('\\', "/").to_lowercase()
}

/// An entry's name within the archive with `\` between folders, unless
/// it would leave the archive (`..`, a drive, a root).
fn enclosed(name: &Path) -> Option<PathBuf> {
    let parts: Vec<Component> = name.components().collect();
    (!parts.is_empty() && parts.iter().all(|c| matches!(c, Component::Normal(_)))).then(|| parts.iter().collect())
}

/// An entry's time `modified` (FILETIME), or the archive's when it keeps none.
fn time(modified: u64, archive: &Path) -> u64 {
    use std::os::windows::fs::MetadataExt;
    if modified != 0 {
        return modified;
    }
    std::fs::metadata(archive).map_or(0, |m| m.last_write_time())
}

/// Entries of RAR archives, read through RARLab's UnRAR (its C API, from
/// `unrar-ng-sys`; the `unrar-ng` wrapper brought `regex` with its Unicode
/// tables, ~360 KB). UnRAR goes through the entries in the order stored: an
/// entry is found by reading the headers before it (skipping their data,
/// which costs nothing in an ordinary archive; in a solid one the data
/// before it is unpacked, see `solid`).
mod rar {
    use std::io::{Error, ErrorKind};
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use unrar_ng_sys as ffi;

    use super::{enclosed, key, shown, solid, time};

    /// An archive opened by UnRAR, closed when dropped, with its place
    /// among the entries.
    pub struct Open {
        handle: *const ffi::Handle,
        pub solid: bool,
        /// The header read last (large: kept off the stack).
        header: Box<ffi::HeaderDataEx>,
        /// Where the callback puts the data of the entry being read; its
        /// address is UnRAR's user data, so it stays in its box when the
        /// `Open` moves (into `solid`'s state).
        #[allow(clippy::box_collection)]
        sink: Box<Vec<u8>>,
    }

    // SAFETY: UnRAR's handle is heap data of its own with no tie to the
    // thread that opened it; an `Open` is used by one thread at a time
    // (moved into `solid`'s state, used under its lock).
    unsafe impl Send for Open {}

    impl Drop for Open {
        fn drop(&mut self) {
            // SAFETY: opened by `RAROpenArchiveEx`, closed once.
            unsafe { ffi::RARCloseArchive(self.handle) };
        }
    }

    /// An entry's header.
    pub struct Entry {
        /// Within the archive, as stored (`\` between folders).
        pub name: PathBuf,
        pub size: u64,
        /// FILETIME.
        pub modified: u64,
        flags: u32,
    }

    impl Entry {
        pub fn is_file(&self) -> bool {
            self.flags & ffi::RHDF_DIRECTORY == 0
        }

        /// Encrypted (no password is asked for), or the part of a file
        /// continued from or into another volume: not readable here.
        pub fn unreadable(&self) -> bool {
            self.flags & (ffi::RHDF_ENCRYPTED | ffi::RHDF_SPLITBEFORE | ffi::RHDF_SPLITAFTER) != 0
        }
    }

    /// UnRAR's callback: the data of the entry being read goes to the sink;
    /// passwords and other volumes are refused, as is a dictionary larger
    /// than UnRAR's default limit.
    extern "C" fn callback(msg: ffi::UINT, user: ffi::LPARAM, p1: ffi::LPARAM, p2: ffi::LPARAM) -> std::os::raw::c_int {
        match msg {
            ffi::UCM_PROCESSDATA => {
                // SAFETY: `user` is the `Vec` in `Open::sink`, alive while
                // the archive is open; UnRAR hands `p2` bytes at `p1`.
                let sink = unsafe { &mut *(user as *mut Vec<u8>) };
                if p2 > 0 {
                    sink.extend_from_slice(unsafe { std::slice::from_raw_parts(p1 as *const u8, p2 as usize) });
                }
                1
            }
            ffi::UCM_LARGEDICT => 0,
            _ => -1,
        }
    }

    fn error(code: u32) -> Error {
        let text = match code as i32 {
            ffi::ERAR_NO_MEMORY => "not enough memory",
            ffi::ERAR_BAD_DATA => "the archive is damaged (CRC error)",
            ffi::ERAR_BAD_ARCHIVE => "not a RAR archive",
            ffi::ERAR_UNKNOWN_FORMAT => "unknown archive format",
            ffi::ERAR_EOPEN => "cannot open the archive",
            ffi::ERAR_EREAD => "cannot read the archive",
            ffi::ERAR_MISSING_PASSWORD | ffi::ERAR_BAD_PASSWORD => "the archive is encrypted",
            ffi::ERAR_LARGE_DICT => "the archive's dictionary is too large",
            _ => return Error::other(format!("RAR error {code}")),
        };
        Error::other(text)
    }

    impl Open {
        /// Open `archive` to list its headers (`extract` false) or to read
        /// entries too.
        pub fn new(archive: &Path, extract: bool) -> std::io::Result<Open> {
            let wide: Vec<u16> = archive.as_os_str().encode_wide().chain(Some(0)).collect();
            let mut sink = Box::new(Vec::new());
            // SAFETY: plain C structs, valid all zero.
            let mut data: ffi::OpenArchiveDataEx = unsafe { std::mem::zeroed() };
            data.archive_name_w = wide.as_ptr();
            data.open_mode = if extract { ffi::RAR_OM_EXTRACT } else { ffi::RAR_OM_LIST };
            data.callback = Some(callback);
            data.user_data = &mut *sink as *mut Vec<u8> as ffi::LPARAM;
            // SAFETY: `data` and the name it points to outlive the call.
            // UnRAR writes the result into it: a pointer from `&raw mut`.
            let handle = unsafe { ffi::RAROpenArchiveEx((&raw mut data).cast_const()) };
            let result = data.open_result;
            if handle.is_null() || result != 0 {
                if !handle.is_null() {
                    // SAFETY: just opened.
                    unsafe { ffi::RARCloseArchive(handle) };
                }
                return Err(error(result));
            }
            let flags = data.flags;
            // SAFETY: as above.
            let header = Box::new(unsafe { std::mem::zeroed() });
            Ok(Open { handle, solid: flags & ffi::ROADF_SOLID != 0, header, sink })
        }

        /// The next entry's header, None after the last.
        pub fn next(&mut self) -> std::io::Result<Option<Entry>> {
            // SAFETY: an open handle and a header struct of the right size.
            match unsafe { ffi::RARReadHeaderEx(self.handle, (&raw mut *self.header).cast_const()) } {
                ffi::ERAR_SUCCESS => {}
                ffi::ERAR_END_ARCHIVE => return Ok(None),
                code => return Err(error(code as u32)),
            }
            let h = &*self.header;
            let wide = h.filename_w;
            let len = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
            let name = PathBuf::from(String::from_utf16_lossy(&wide[..len]));
            let (size_low, size_high, flags) = (h.unp_size, h.unp_size_high, h.flags);
            let (mtime_low, mtime_high, dos) = (h.mtime_low, h.mtime_high, h.file_time);
            let mtime = (mtime_high as u64) << 32 | mtime_low as u64;
            let modified = if mtime != 0 { mtime } else { dos_filetime(dos).unwrap_or(0) };
            Ok(Some(Entry { name, size: (size_high as u64) << 32 | size_low as u64, modified, flags }))
        }

        /// Go past the entry whose header was read last.
        pub fn skip(&mut self) -> std::io::Result<()> {
            self.process(ffi::RAR_SKIP)
        }

        /// The contents of the entry whose header was read last.
        pub fn read(&mut self, size: u64) -> std::io::Result<Vec<u8>> {
            self.sink.clear();
            // Room for the size the header claims, which a damaged header
            // may overstate: when it cannot be had, the sink grows as the
            // data comes.
            let _ = self.sink.try_reserve(size.min(256 << 20) as usize);
            self.process(ffi::RAR_TEST)?;
            Ok(std::mem::take(&mut *self.sink))
        }

        fn process(&mut self, operation: std::os::raw::c_int) -> std::io::Result<()> {
            // SAFETY: an open handle; nothing is written to disk (no path).
            match unsafe { ffi::RARProcessFileW(self.handle, operation, std::ptr::null(), std::ptr::null()) } {
                ffi::ERAR_SUCCESS => Ok(()),
                code => Err(error(code as u32)),
            }
        }
    }

    /// An MS-DOS date and time (local) as a FILETIME, for the archives
    /// that keep no other.
    fn dos_filetime(dos: u32) -> Option<u64> {
        let (date, time) = ((dos >> 16) as u16, dos as u16);
        let (month, day) = (((date >> 5) & 0x0f) as u8, (date & 0x1f) as u8);
        let (hour, minute, second) = ((time >> 11) as u8, ((time >> 5) & 0x3f) as u8, ((time & 0x1f) * 2) as u8);
        crate::win::local_filetime(1980 + (date >> 9), month, day, hour, minute, second)
    }

    /// The contents of the entry `inner` (`/` between folders, any case).
    pub fn read(archive: &Path, inner: &str) -> std::io::Result<Vec<u8>> {
        let wanted = inner.to_lowercase();
        if let Some(bytes) = solid::cached(archive, &wanted) {
            return Ok(bytes);
        }
        let mut open = Open::new(archive, true)?;
        if open.solid {
            return solid::read(archive, &wanted, Box::new(open));
        }
        while let Some(entry) = open.next()? {
            if entry.is_file() && key(&entry.name) == wanted {
                return open.read(entry.size);
            }
            open.skip()?;
        }
        Err(ErrorKind::NotFound.into())
    }

    /// The size and time of the entry `inner`.
    pub fn metadata(archive: &Path, inner: &str) -> Option<(u64, u64)> {
        let wanted = inner.to_lowercase();
        let mut open = Open::new(archive, false).ok()?;
        while let Some(entry) = open.next().ok()? {
            if entry.is_file() && key(&entry.name) == wanted {
                return Some((entry.size, time(entry.modified, archive)));
            }
            open.skip().ok()?;
        }
        None
    }

    /// The images of `archive`, as `super::list` gives a ZIP's. Encrypted
    /// entries are left out (no password is asked for), as are the parts
    /// of an entry continued from another volume.
    pub fn list(archive: &Path) -> std::io::Result<Vec<super::Item>> {
        let mut open = Open::new(archive, false)?;
        let mut items = Vec::new();
        while let Some(entry) = open.next()? {
            if entry.is_file()
                && !entry.unreadable()
                && let Some(name) = enclosed(&entry.name)
                && shown(&name)
            {
                items.push(super::Item { path: archive.join(name), size: entry.size, modified: time(entry.modified, archive) });
            }
            open.skip()?;
        }
        Ok(items)
    }

    impl solid::Pass for Open {
        fn advance(&mut self, wanted: &str) -> std::io::Result<Option<solid::Passed>> {
            let Some(entry) = self.next()? else { return Ok(None) };
            let name = key(&entry.name);
            let unpack = entry.is_file() && (name == wanted || !entry.unreadable() && shown(&entry.name));
            let bytes = if unpack {
                Some(self.read(entry.size)?)
            } else {
                self.skip()?;
                None
            };
            Ok(Some(solid::Passed { name, bytes }))
        }
    }
}

/// Entries of 7z archives, read through `sevenz-rust2` (LZMA, LZMA2 and
/// stored data, with their filters; its other methods are left out). The
/// entries' data is in blocks, each unpacked from its start: one file's in
/// an archive packed without "solid", many files' (often all) by default,
/// and those are read as `solid` says.
mod sevenz {
    use std::fs::File;
    use std::io::{BufReader, Error, ErrorKind, Read};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
    use std::sync::Arc;

    use sevenz_rust2::{Archive, ArchiveEntry, BlockDecoder, Password};

    use super::{enclosed, key, shown, solid, time};

    /// The most memory a dictionary may take, in KB: a damaged or malicious
    /// archive may ask for any (7-Zip's own levels take up to 256 MB). With
    /// a limit LZMA2 is unpacked on one thread, which is wanted as well:
    /// several take whole runs of tens of megabytes before giving anything.
    const MEMORY_KB: usize = 1 << 20;

    /// How many images a pass unpacks ahead of those asked for, besides the
    /// one it waits with.
    const AHEAD: usize = 1;

    type Source = BufReader<File>;

    fn error(e: sevenz_rust2::Error) -> Error {
        use sevenz_rust2::Error as E;
        match e {
            E::Io(e, _) => e,
            E::PasswordRequired | E::MaybeBadPassword(_) => Error::other("the archive is encrypted"),
            E::UnsupportedCompressionMethod(m) if m.contains("AES") => Error::other("the archive is encrypted"),
            E::UnsupportedCompressionMethod(m) => Error::other(format!("unsupported 7z compression method {m}")),
            E::MaxMemLimited { .. } => Error::other("the archive's dictionary is too large"),
            E::ChecksumVerificationFailed | E::NextHeaderCrcMismatch => Error::other("the archive is damaged (CRC error)"),
            e => Error::other(format!("7z error: {e}")),
        }
    }

    /// The archive's file and its listing, read whole.
    fn open(path: &Path) -> std::io::Result<(Source, Archive)> {
        let mut source = BufReader::with_capacity(1 << 16, File::open(path)?);
        let archive = Archive::read_with_memory_limit(&mut source, &Password::empty(), MEMORY_KB).map_err(error)?;
        Ok((source, archive))
    }

    fn is_file(entry: &ArchiveEntry) -> bool {
        entry.has_stream && !entry.is_directory && !entry.is_anti_item
    }

    /// The index of the file `wanted` (`key`).
    fn find(archive: &Archive, wanted: &str) -> Option<usize> {
        archive.files.iter().position(|f| is_file(f) && key(Path::new(&f.name)) == wanted)
    }

    fn modified(entry: &ArchiveEntry) -> u64 {
        if entry.has_last_modified_date { entry.last_modified_date.into() } else { 0 }
    }

    /// The contents of the entry `inner` (`/` between folders, any case).
    pub fn read(path: &Path, inner: &str) -> std::io::Result<Vec<u8>> {
        let wanted = inner.to_lowercase();
        if let Some(bytes) = solid::cached(path, &wanted) {
            return Ok(bytes);
        }
        let (source, archive) = open(path)?;
        let i = find(&archive, &wanted).ok_or(ErrorKind::NotFound)?;
        let blocks = &archive.stream_map.file_block_index;
        let block = blocks[i].ok_or(ErrorKind::NotFound)?;
        let shared = archive.files.iter().zip(blocks).filter(|(f, b)| f.has_stream && **b == Some(block)).count() > 1;
        // A pass unpacks only images.
        if shared && shown(Path::new(&archive.files[i].name)) {
            return solid::read(path, &wanted, Box::new(Pass::new(source, archive, block)));
        }
        let mut found = None;
        unpack(source, &archive, block, &AtomicBool::new(false), |k| k == i, |_, bytes| {
            found = Some(bytes);
            false
        })?;
        found.ok_or_else(|| ErrorKind::NotFound.into())
    }

    /// The size and time of the entry `inner`.
    pub fn metadata(path: &Path, inner: &str) -> Option<(u64, u64)> {
        let (_, archive) = open(path).ok()?;
        let entry = &archive.files[find(&archive, &inner.to_lowercase())?];
        Some((entry.size, time(modified(entry), path)))
    }

    /// The images of the archive, as `super::list` gives a ZIP's. Encrypted
    /// entries are left out (no password is asked for).
    pub fn list(path: &Path) -> std::io::Result<Vec<super::Item>> {
        let (_, archive) = open(path)?;
        let mut items = Vec::new();
        for (i, entry) in archive.files.iter().enumerate() {
            if is_file(entry)
                && !archive.is_file_encrypted(i)
                && let Some(name) = enclosed(&PathBuf::from(&entry.name))
                && shown(&name)
            {
                items.push(super::Item { path: path.join(name), size: entry.size, modified: time(modified(entry), path) });
            }
        }
        Ok(items)
    }

    /// Goes through the entries of `block` in order and hands the contents
    /// of those `wants` names (by index) to `give`, until it returns false
    /// or `stop` is set.
    fn unpack(
        mut source: Source,
        archive: &Archive,
        block: usize,
        stop: &AtomicBool,
        wants: impl Fn(usize) -> bool,
        mut give: impl FnMut(usize, Vec<u8>) -> bool,
    ) -> std::io::Result<()> {
        let password = Password::empty();
        let decoder = BlockDecoder::new_with_memory_limit(1, MEMORY_KB, block, archive, &password, &mut source);
        let mut next = archive.stream_map.block_first_file_index[block];
        let mut each = |entry: &ArchiveEntry, reader: &mut dyn Read| {
            let i = next;
            next += 1;
            let wanted = is_file(entry) && wants(i);
            let mut bytes = Vec::new();
            if wanted {
                // Room for the size the header claims, which may be
                // overstated: when it cannot be had, it grows with the data.
                let _ = bytes.try_reserve(entry.size.min(256 << 20) as usize);
            }
            // In parts, to stop soon when nobody waits for it any more.
            loop {
                if stop.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                let mut part = reader.take(1 << 18);
                let n = if wanted { part.read_to_end(&mut bytes)? as u64 } else { std::io::copy(&mut part, &mut std::io::sink())? };
                if n == 0 {
                    break;
                }
            }
            Ok(!wanted || give(i, bytes))
        };
        decoder.for_each_entries(&mut each).map(|_| ()).map_err(error)
    }

    /// An image unpacked, by the index of its entry.
    type Image = (usize, Vec<u8>);

    /// A pass over a block of several files. The library hands the entries
    /// to a callback and cannot pause between them, so it runs on a thread
    /// that waits while `AHEAD` images are not taken; thus the next pages
    /// are unpacked while the one before is looked at. Dropping the pass
    /// ends the thread, which closes the file (opened with deletion shared,
    /// so that it is in nobody's way meanwhile).
    struct Pass {
        archive: Arc<Archive>,
        block: usize,
        /// The entries before it have been passed.
        next: usize,
        /// Until the thread starts, with the first image asked for.
        source: Option<Source>,
        images: Option<Receiver<std::io::Result<Image>>>,
        stop: Arc<AtomicBool>,
    }

    impl Pass {
        fn new(source: Source, archive: Archive, block: usize) -> Pass {
            Pass { archive: Arc::new(archive), block, next: 0, source: Some(source), images: None, stop: Arc::default() }
        }

        fn start(&mut self, source: Source) -> std::io::Result<()> {
            let (send, receive) = sync_channel(AHEAD);
            let (archive, block, stop) = (self.archive.clone(), self.block, self.stop.clone());
            std::thread::Builder::new().name("7z".into()).spawn(move || run(source, &archive, block, &stop, &send))?;
            self.images = Some(receive);
            Ok(())
        }
    }

    fn run(source: Source, archive: &Archive, block: usize, stop: &AtomicBool, send: &SyncSender<std::io::Result<Image>>) {
        let wants = |i: usize| shown(Path::new(&archive.files[i].name));
        if let Err(e) = unpack(source, archive, block, stop, wants, |i, bytes| send.send(Ok((i, bytes))).is_ok()) {
            let _ = send.send(Err(e));
        }
    }

    impl Drop for Pass {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
        }
    }

    impl solid::Pass for Pass {
        fn may_come(&self, wanted: &str) -> bool {
            find(&self.archive, wanted)
                .is_some_and(|i| i >= self.next && self.archive.stream_map.file_block_index[i] == Some(self.block))
        }

        fn advance(&mut self, _wanted: &str) -> std::io::Result<Option<solid::Passed>> {
            if let Some(source) = self.source.take() {
                self.start(source)?;
            }
            // The thread is done when nothing more comes.
            let Some(Ok(image)) = self.images.as_ref().map(Receiver::recv) else { return Ok(None) };
            let (i, bytes) = image?;
            self.next = i + 1;
            Ok(Some(solid::Passed { name: key(Path::new(&self.archive.files[i].name)), bytes: Some(bytes) }))
        }
    }
}

/// Reading a solid archive, whose entries are unpacked one after
/// another: an entry costs unpacking all those before it (the last of
/// 120 pages of 2.9 MB: ~570 ms, the first ~9 ms). So the archive read
/// last stays open after the entry read last, to go on from there, and
/// the images passed on the way are kept, up to `BUDGET` bytes, the
/// ones used longest ago leaving first: browsing on and the gallery's
/// thumbnails, which ask for the pages nearly in order from several
/// threads, unpack the archive about once. One thread at a time reads
/// it; the others wait, then find their pages kept.
///
/// The archive stays open only while it is the one shown (`release_unless`
/// names it), since UnRAR holds the file open without sharing deletion: a
/// cover read for the archive's cell in another folder leaves it closed,
/// and it can be renamed, deleted or replaced.
mod solid {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex, TryLockError};

    /// A pass over the entries of a solid archive, in the order stored.
    pub trait Pass: Send {
        /// Whether the entry `wanted` (`key`) may still come; when not, the
        /// archive is begun anew without going to its end.
        fn may_come(&self, _wanted: &str) -> bool {
            true
        }

        /// The next entry, None after the last: unpacked if it is `wanted`
        /// or an image, which costs nothing more in a solid archive.
        fn advance(&mut self, wanted: &str) -> std::io::Result<Option<Passed>>;
    }

    /// An entry a [`Pass`] went past.
    pub struct Passed {
        /// Its `key`.
        pub name: String,
        /// Its contents, if it was unpacked.
        pub bytes: Option<Vec<u8>>,
    }

    /// The bytes of unpacked images kept.
    const BUDGET: usize = 256 << 20;

    struct State {
        archive: PathBuf,
        /// Its size and time, so that an archive changed is read anew.
        stamp: (u64, u64),
        /// Open after the entry read last.
        cursor: Option<Box<dyn Pass>>,
        /// Images unpacked, by `key`, with when each was last used.
        kept: HashMap<String, (Arc<Vec<u8>>, u64)>,
        bytes: usize,
        clock: u64,
    }

    static STATE: Mutex<Option<State>> = Mutex::new(None);

    /// The folder or archive shown (`release_unless`): only this
    /// archive is kept open after a read. Apart from `STATE`, which a
    /// reading thread holds for a whole pass.
    static SHOWN: Mutex<Option<PathBuf>> = Mutex::new(None);

    /// Archives a pass over many of their pages holds (`hold`): kept as
    /// if shown until it is done.
    static HELD: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

    fn is_held(archive: &Path) -> bool {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|a| a == archive)
    }

    fn is_shown(archive: &Path) -> bool {
        SHOWN.lock().unwrap_or_else(|e| e.into_inner()).as_deref() == Some(archive) || is_held(archive)
    }

    /// Keeps `archives` open after a read while it lives.
    pub struct Hold(Vec<PathBuf>);

    /// Keep `archives` open and their pages until the `Hold` is
    /// dropped, though another folder is shown: Copy of a book's pages
    /// went on after the user left it, and each page was unpacked from
    /// the start of the archive.
    pub fn hold(mut archives: Vec<PathBuf>) -> Hold {
        archives.sort();
        archives.dedup();
        HELD.lock().unwrap_or_else(|e| e.into_inner()).extend(archives.iter().cloned());
        Hold(archives)
    }

    impl Drop for Hold {
        fn drop(&mut self) {
            {
                let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
                for archive in &self.0 {
                    if let Some(i) = held.iter().position(|a| a == archive) {
                        held.remove(i);
                    }
                }
            }
            // Let go of one no longer shown, as `release_unless` would
            // have (on the thread that held it, which may wait).
            let mut slot = STATE.lock().unwrap_or_else(|e| e.into_inner());
            if slot.as_ref().is_some_and(|s| !is_shown(&s.archive)) {
                *slot = None;
            }
        }
    }

    fn stamp(archive: &Path) -> Option<(u64, u64)> {
        use std::os::windows::fs::MetadataExt;
        std::fs::metadata(archive).ok().map(|m| (m.len(), m.last_write_time()))
    }

    impl State {
        fn take(&mut self, wanted: &str) -> Option<Vec<u8>> {
            self.clock += 1;
            let (bytes, used) = self.kept.get_mut(wanted)?;
            *used = self.clock;
            Some(bytes.as_ref().clone())
        }

        fn keep(&mut self, name: String, bytes: Vec<u8>) {
            if bytes.len() > BUDGET / 4 || self.kept.contains_key(&name) {
                return;
            }
            self.clock += 1;
            self.bytes += bytes.len();
            self.kept.insert(name, (Arc::new(bytes), self.clock));
            while self.bytes > BUDGET {
                let Some(oldest) = self.kept.iter().min_by_key(|(_, (_, used))| *used).map(|(k, _)| k.clone()) else { break };
                if let Some((b, _)) = self.kept.remove(&oldest) {
                    self.bytes -= b.len();
                }
            }
        }
    }

    /// The state of `archive` as it is now on disk, made anew for
    /// another archive or one changed.
    fn state<'a>(slot: &'a mut Option<State>, archive: &Path) -> Option<&'a mut State> {
        let stamp = stamp(archive)?;
        if !slot.as_ref().is_some_and(|s| s.archive == archive && s.stamp == stamp) {
            *slot = Some(State { archive: archive.to_path_buf(), stamp, cursor: None, kept: HashMap::new(), bytes: 0, clock: 0 });
        }
        slot.as_mut()
    }

    /// The entry `wanted` (`key`) if it is kept.
    pub fn cached(archive: &Path, wanted: &str) -> Option<Vec<u8>> {
        let mut slot = STATE.lock().unwrap_or_else(|e| e.into_inner());
        if !slot.as_ref().is_some_and(|s| s.archive == archive) {
            return None;
        }
        state(&mut slot, archive)?.take(wanted)
    }

    /// Read the entry `wanted` (`key`) of the solid `archive`, `fresh` a
    /// pass not begun: from the place kept, or from the start. The
    /// archive stays open afterwards only if it is the one shown.
    pub fn read(archive: &Path, wanted: &str, fresh: Box<dyn Pass>) -> std::io::Result<Vec<u8>> {
        let mut slot = STATE.lock().unwrap_or_else(|e| e.into_inner());
        let result = read_on(&mut slot, archive, wanted, fresh);
        // Another folder is shown (or came to be shown during the
        // read, `release_unless` not waiting): closed, nothing kept.
        if !is_shown(archive) {
            *slot = None;
        }
        result
    }

    fn read_on(slot: &mut Option<State>, archive: &Path, wanted: &str, fresh: Box<dyn Pass>) -> std::io::Result<Vec<u8>> {
        let state = state(slot, archive).ok_or(std::io::ErrorKind::NotFound)?;
        // Another thread may have passed it meanwhile.
        if let Some(bytes) = state.take(wanted) {
            return Ok(bytes);
        }
        // On from the place kept; from the start if it was not after it.
        let mut fresh = Some(fresh);
        let mut pass = match state.cursor.take().filter(|p| p.may_come(wanted)) {
            Some(pass) => pass,
            None => fresh.take().ok_or(std::io::ErrorKind::NotFound)?,
        };
        loop {
            let Some(Passed { name, bytes }) = pass.advance(wanted)? else {
                pass = fresh.take().ok_or(std::io::ErrorKind::NotFound)?;
                continue;
            };
            // Images passed on the way are unpacked anyway: kept.
            let Some(bytes) = bytes else { continue };
            if name == wanted {
                state.keep(name, bytes.clone());
                state.cursor = Some(pass);
                return Ok(bytes);
            }
            state.keep(name, bytes);
        }
    }

    /// `dir` (a folder or an archive) is shown now: let go of the
    /// archive kept unless it is `dir`, its pages, the dictionary and
    /// the file. Without waiting (the UI thread calls it): a thread
    /// reading it now lets go when its read is done (`read`).
    pub fn release_unless(dir: &Path) {
        *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = Some(dir.to_path_buf());
        let mut slot = match STATE.try_lock() {
            Ok(slot) => slot,
            Err(TryLockError::Poisoned(e)) => e.into_inner(),
            Err(TryLockError::WouldBlock) => return,
        };
        if slot.as_ref().is_some_and(|s| s.archive != dir && !is_held(&s.archive)) {
            *slot = None;
        }
    }
}

/// One of the formats the `image` crate reads (`folder::EXTENSIONS`): the
/// others need a file on disk.
fn own_format(name: &Path) -> bool {
    let Some(ext) = name.extension().and_then(|e| e.to_str()) else { return false };
    crate::folder::EXTENSIONS.iter().any(|x| x.eq_ignore_ascii_case(ext))
}

fn open(archive: &Path) -> std::io::Result<ZipArchive<BufReader<File>>> {
    ZipArchive::new(BufReader::new(File::open(archive)?)).map_err(std::io::Error::other)
}

/// The index of `inner` (`/` between folders) in `zip`: as stored, or
/// written with `\` by a Windows program, ignoring case.
fn find<R: Read + std::io::Seek>(zip: &ZipArchive<R>, inner: &str) -> Option<usize> {
    zip.index_for_name(inner).or_else(|| {
        let wanted = inner.to_lowercase();
        let stored = zip.file_names().find(|n| n.replace('\\', "/").to_lowercase() == wanted)?;
        zip.index_for_name(stored)
    })
}

/// The entry's time (local, as ZIP keeps it) as a FILETIME; the archive's
/// own when it has none.
fn modified<R: Read>(entry: &zip::read::ZipFile<'_, R>, archive: &Path) -> u64 {
    use std::os::windows::fs::MetadataExt;
    entry
        .last_modified()
        .and_then(|t| crate::win::local_filetime(t.year(), t.month(), t.day(), t.hour(), t.minute(), t.second()))
        .or_else(|| std::fs::metadata(archive).ok().map(|m| m.last_write_time()))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// A ZIP of a red PNG `a.png`, a folder `ch1` with `b.jpg`, a text file
    /// and macOS's leftovers.
    pub fn sample(path: &Path) {
        let mut zip = zip::ZipWriter::new(File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let png = |c: [u8; 3]| {
            let mut out = Vec::new();
            image::RgbImage::from_pixel(4, 3, image::Rgb(c)).write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png).unwrap();
            out
        };
        zip.start_file("a.png", options).unwrap();
        zip.write_all(&png([255, 0, 0])).unwrap();
        zip.add_directory("ch1/", options).unwrap();
        zip.start_file("ch1/b.jpg", options).unwrap();
        let mut jpg = Vec::new();
        image::RgbImage::from_pixel(8, 2, image::Rgb([0, 0, 255])).write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        zip.write_all(&jpg).unwrap();
        zip.start_file("notes.txt", options).unwrap();
        zip.write_all(b"text").unwrap();
        zip.start_file("__MACOSX/._a.png", options).unwrap();
        zip.write_all(b"fork").unwrap();
        zip.finish().unwrap();
    }

    #[test]
    fn reads_images_inside() {
        let dir = std::env::temp_dir().join(format!("qview_archive_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cbz = dir.join("Book.CBZ");
        sample(&cbz);
        let items = list(&cbz).unwrap();
        let paths: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
        assert_eq!(paths, [cbz.join("a.png"), cbz.join("ch1").join("b.jpg")]);
        assert!(items.iter().all(|i| i.size > 0 && i.modified > 0));

        let page = cbz.join("ch1").join("b.jpg");
        assert_eq!(split(&page), Some((cbz.clone(), "ch1/b.jpg".into())));
        assert!(inside(&page) && is_file(&page));
        assert_eq!(folder_of(&page).as_deref(), Some(dir.as_path()));
        let img = image::load_from_memory(&read(&page).unwrap()).unwrap();
        assert_eq!((img.width(), img.height()), (8, 2));
        // Names ignore case, as Windows paths do.
        assert!(read(&cbz.join("A.PNG")).is_ok());
        assert_eq!(metadata(&page).map(|m| m.0), Some(items[1].size));
        assert!(read(&cbz.join("missing.png")).is_err());

        // Paths outside archives are left alone.
        let plain = dir.join("x.png");
        std::fs::write(&plain, b"x").unwrap();
        assert_eq!(split(&plain), None);
        assert_eq!(read(&plain).unwrap(), b"x");
        assert_eq!(split(&cbz), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// What is kept of a solid archive is one for the program: the tests
    /// that look at it take turns.
    static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// RAR archives (made by WinRAR, `testdata`): `a.png` (4x3), `ch1\b.png`
    /// (8x2), the folder `ch1` and `notes.txt`, ordinary and solid; and a
    /// `.cbr` that is a ZIP inside.
    #[test]
    fn reads_rar_archives() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("qview_rar_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: [(&str, &[u8]); 2] =
            [("Book.cbr", include_bytes!("../testdata/sample.rar")), ("Solid.CBR", include_bytes!("../testdata/sample_solid.rar"))];
        let size = |bytes: Vec<u8>| {
            let img = image::load_from_memory(&bytes).unwrap();
            (img.width(), img.height())
        };
        for (name, bytes) in samples {
            let cbr = dir.join(name);
            std::fs::write(&cbr, bytes).unwrap();
            assert_eq!(format(&cbr).unwrap(), Format::Rar);
            let items = list(&cbr).unwrap();
            let paths: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
            assert_eq!(paths, [cbr.join("a.png"), cbr.join("ch1").join("b.png")], "{name}");
            assert!(items.iter().all(|i| i.size > 0 && i.modified > 0));
            // Shown, as when opened: a solid archive stays open after the
            // page read last. The last first, then the first: it goes on
            // from its place, then starts over (or finds it kept).
            release_unless(&cbr);
            assert_eq!(size(read(&items[1].path).unwrap()), (8, 2));
            assert_eq!(size(read(&cbr.join("A.PNG")).unwrap()), (4, 3));
            assert_eq!(size(read(&items[1].path).unwrap()), (8, 2));
            assert_eq!(metadata(&items[1].path).map(|m| m.0), Some(items[1].size));
            assert!(read(&cbr.join("missing.png")).is_err());
            assert!(read(&cbr.join("notes.txt")).is_ok());
            assert_eq!(split(&items[0].path), Some((cbr.clone(), "a.png".into())));
            // Its folder shown instead: closed, so it can be renamed (the
            // solid one was held open by UnRAR, which shares no deletion).
            release_unless(&dir);
            let moved = dir.join(format!("moved_{name}"));
            if name == "Solid.CBR" {
                // Held for a pass over its pages: kept open though another
                // folder is shown, let go when the pass ends.
                let held = hold(&[items[0].path.clone(), items[1].path.clone()]);
                assert_eq!(size(read(&items[0].path).unwrap()), (4, 3));
                release_unless(&dir);
                assert!(std::fs::rename(&cbr, &moved).is_err(), "held open");
                drop(held);
            }
            std::fs::rename(&cbr, &moved).unwrap();
            // A cover read for its cell in that folder leaves it closed.
            assert_eq!(size(read(&moved.join("a.png")).unwrap()), (4, 3));
            std::fs::remove_file(&moved).unwrap();
        }
        // Many .cbr files are ZIPs: told by their contents.
        let zip = dir.join("zip.cbr");
        sample(&zip);
        assert_eq!(format(&zip).unwrap(), Format::Zip);
        assert_eq!(list(&zip).unwrap().len(), 2);
        release_unless(Path::new(""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// 7z archives of the same files as the RAR ones (made by py7zr): a
    /// block for each file, and solid, all in one.
    #[test]
    fn reads_7z_archives() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("qview_7z_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let samples: [(&str, &[u8]); 2] =
            [("Book.cb7", include_bytes!("../testdata/sample.7z")), ("Solid.CB7", include_bytes!("../testdata/sample_solid.7z"))];
        let size = |bytes: Vec<u8>| {
            let img = image::load_from_memory(&bytes).unwrap();
            (img.width(), img.height())
        };
        for (name, bytes) in samples {
            let cb7 = dir.join(name);
            std::fs::write(&cb7, bytes).unwrap();
            assert_eq!(format(&cb7).unwrap(), Format::SevenZ);
            assert!(is_comic(&cb7));
            let items = list(&cb7).unwrap();
            let paths: Vec<&Path> = items.iter().map(|i| i.path.as_path()).collect();
            assert_eq!(paths, [cb7.join("a.png"), cb7.join("ch1").join("b.png")], "{name}");
            assert!(items.iter().all(|i| i.size > 0 && i.modified > 0));
            release_unless(&cb7);
            assert_eq!(size(read(&items[1].path).unwrap()), (8, 2));
            assert_eq!(size(read(&cb7.join("A.PNG")).unwrap()), (4, 3));
            assert_eq!(size(read(&items[1].path).unwrap()), (8, 2));
            assert_eq!(metadata(&items[1].path).map(|m| m.0), Some(items[1].size));
            assert!(read(&cb7.join("missing.png")).is_err());
            assert_eq!(read(&cb7.join("notes.txt")).unwrap(), b"text");
            // Shown, and so held open when solid: renamed all the same.
            let moved = dir.join(format!("moved_{name}"));
            std::fs::rename(&cb7, &moved).unwrap();
            // Not the one shown: nothing is kept.
            assert_eq!(size(read(&moved.join("a.png")).unwrap()), (4, 3));
            assert!(solid::cached(&moved, "a.png").is_none());
            std::fs::remove_file(&moved).unwrap();
        }
        // Encrypted files are left out of the listing.
        let locked = dir.join("locked.cb7");
        std::fs::write(&locked, include_bytes!("../testdata/sample_encrypted.7z")).unwrap();
        assert!(list(&locked).unwrap().is_empty());
        assert_eq!(read(&locked.join("a.png")).unwrap_err().to_string(), "the archive is encrypted");
        release_unless(Path::new(""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Damaged 7z archives give errors: a panic would close the program,
    /// a pass that never ends would hang a thread.
    #[test]
    fn damaged_7z_archives_are_refused() {
        let _turn = TURN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("qview_7z_bad_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let cb7 = dir.join("bad.cb7");
        for good in [&include_bytes!("../testdata/sample.7z")[..], include_bytes!("../testdata/sample_solid.7z")] {
            let whole = read_all(&cb7, good);
            assert!(whole.iter().all(|r| r.is_some()) && whole.len() == 2);
            for i in 0..good.len() {
                let mut bad = good.to_vec();
                bad[i] ^= 0x55;
                // What is read in spite of the damage is right (CRC).
                for (page, right) in read_all(&cb7, &bad).iter().zip(&whole) {
                    assert!(page.is_none() || page == right, "byte {i}");
                }
                read_all(&cb7, &good[..i]);
            }
        }
        release_unless(Path::new(""));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The pages of the sample `bytes` written to `path`, None for one that
    /// is not readable; none at all when the listing fails.
    fn read_all(path: &Path, bytes: &[u8]) -> Vec<Option<Vec<u8>>> {
        std::fs::write(path, bytes).unwrap();
        if format(path).unwrap() != Format::SevenZ {
            return Vec::new();
        }
        // Not kept from the archive written before.
        release_unless(Path::new(""));
        release_unless(path);
        let listed = list(path).is_ok();
        ["a.png", r"ch1\b.png"].iter().filter(|_| listed).map(|n| read(&path.join(n)).ok()).collect()
    }

    /// Times listing an archive and reading its first, middle and last
    /// images: `$env:QVIEW_ARCHIVE_FILE="<cbr, cbz or cb7>"; cargo test --release
    /// archive_timings -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn archive_timings() {
        let Some(file) = std::env::var_os("QVIEW_ARCHIVE_FILE").map(PathBuf::from) else { return };
        let ms = |t: std::time::Instant| t.elapsed().as_secs_f64() * 1000.0;
        // Shown, as when opened: a solid archive keeps its cursor.
        release_unless(&file);
        let t = std::time::Instant::now();
        let format = format(&file).unwrap();
        println!("{format:?}: signature read in {:.2} ms", ms(t));
        let t = std::time::Instant::now();
        let items = list(&file).unwrap();
        println!("{} images listed in {:.1} ms", items.len(), ms(t));
        let n = items.len();
        for k in [0, n / 2, n.saturating_sub(1)] {
            let t = std::time::Instant::now();
            let size = metadata(&items[k].path).unwrap().0;
            let meta = ms(t);
            let t = std::time::Instant::now();
            let bytes = read(&items[k].path).unwrap();
            assert_eq!(bytes.len() as u64, size);
            println!("image {} of {n}: metadata {meta:.1} ms, read {:.1} ms ({:.1} MB)", k + 1, ms(t), bytes.len() as f64 / 1e6);
        }
        // All of them in order, as the gallery's thumbnails ask, then the
        // first again.
        let t = std::time::Instant::now();
        for item in &items {
            read(&item.path).unwrap();
        }
        println!("all {n} in order: {:.0} ms", ms(t));
        let t = std::time::Instant::now();
        read(&items[0].path).unwrap();
        println!("image 1 again: {:.1} ms", ms(t));
        // From several threads at once, after letting go of what is kept
        // (another folder shown, then the archive again).
        release_unless(Path::new(""));
        release_unless(&file);
        let t = std::time::Instant::now();
        std::thread::scope(|s| {
            for w in 0..3 {
                let items = &items;
                s.spawn(move || {
                    for item in items.iter().skip(w).step_by(3) {
                        read(&item.path).unwrap();
                    }
                });
            }
        });
        println!("all {n} on 3 threads: {:.0} ms", ms(t));
    }
}
