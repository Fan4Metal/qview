//! Thumbnails of the gallery, made on background threads.
//!
//! Windows keeps the thumbnails Explorer has shown in its thumbnail cache,
//! and `IShellItemImageFactory::GetImage` returns one of those in a
//! millisecond or two; for a file it has not seen, Windows makes the
//! thumbnail (with its own codecs, the EXIF orientation applied, a JPEG
//! decoded at a fraction of its size) and caches it for next time.
//! Formats Windows makes no thumbnails of (QOI, TGA, PNM, ...) are decoded
//! here and shrunk ([`loader::read`]).
//!
//! As with `loader::Loader`, the UI replaces the list of wanted thumbnails
//! wholesale ([`Thumbs::want`], the visible cells first), so cells the user
//! has scrolled past are never made.

use std::collections::VecDeque;
use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, OnceLock, mpsc};
use std::time::Instant;

use crate::loader::{self, Pixels};

/// A thumbnail asked for: `path` fitted into `side` x `side` pixels.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    pub path: PathBuf,
    pub side: u32,
}

/// What [`make`] found out about a file.
pub struct Made {
    pub request: Request,
    pub result: Result<Thumbnail, String>,
    /// `Shared::generation` when it was started.
    generation: u64,
}

pub struct Thumbnail {
    /// The thumbnail, BGRA with its mip levels, as `texture::Texture`
    /// takes it.
    pub pixels: Pixels,
    /// Size of the image, upright; 0 when unknown.
    pub width: u32,
    pub height: u32,
    pub file_size: u64,
    /// Last write time as a FILETIME, 0 if unknown.
    pub modified: u64,
    /// Creation time as a FILETIME, 0 if unknown (an image in an archive).
    pub created: u64,
}

#[derive(Default)]
struct Queue {
    wanted: VecDeque<Request>,
    busy: Vec<Request>,
    /// Made and sent, not taken by [`Thumbs::poll`] yet.
    done: Vec<Request>,
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    ctx: OnceLock<egui::Context>,
    /// Raised by [`Thumbs::forget`]: what was started before is dropped.
    generation: AtomicU64,
}

pub struct Thumbs {
    shared: Arc<Shared>,
    rx: mpsc::Receiver<Made>,
}

impl Thumbs {
    /// Start `workers` threads; they repaint `ctx` when a thumbnail is
    /// ready.
    pub fn new(workers: usize, ctx: egui::Context) -> Self {
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            ctx: OnceLock::new(),
            generation: AtomicU64::new(0),
        });
        let _ = shared.ctx.set(ctx);
        let (tx, rx) = mpsc::channel();
        for i in 0..workers.max(1) {
            let shared = shared.clone();
            let tx = tx.clone();
            std::thread::Builder::new()
                .name(format!("thumbnails {i}"))
                .spawn(move || worker(&shared, &tx))
                .expect("spawn thumbnail thread");
        }
        Self { shared, rx }
    }

    /// Make `requests`, in this order, instead of whatever was wanted
    /// before (thumbnails being made now finish anyway).
    pub fn want(&self, requests: Vec<Request>) {
        let mut q = self.shared.queue.lock().unwrap();
        let wanted: VecDeque<Request> =
            requests.into_iter().filter(|r| !q.busy.contains(r) && !q.done.contains(r)).collect();
        if wanted != q.wanted {
            q.wanted = wanted;
            self.shared.wake.notify_all();
        }
    }

    /// A thumbnail, if one is ready.
    pub fn poll(&self) -> Option<Made> {
        loop {
            let made = self.rx.try_recv().ok()?;
            self.shared.queue.lock().unwrap().done.retain(|r| *r != made.request);
            if made.generation == self.shared.generation.load(Relaxed) {
                return Some(made);
            }
        }
    }

    /// Drop the thumbnails being made now, and those made but not polled
    /// yet: the files may have changed (F5).
    pub fn forget(&self) {
        self.shared.generation.fetch_add(1, Relaxed);
    }
}

fn worker(shared: &Shared, tx: &mpsc::Sender<Made>) {
    // The shell's thumbnail providers are COM objects.
    let _com = crate::win::com_init();
    loop {
        let (request, generation) = {
            let mut q = shared.queue.lock().unwrap();
            loop {
                if let Some(r) = q.wanted.pop_front() {
                    q.busy.push(r.clone());
                    // Read under the lock: `forget` and a later `want` are
                    // seen in that order.
                    break (r, shared.generation.load(Relaxed));
                }
                q = shared.wake.wait(q).unwrap();
            }
        };
        let (result, pending) = match make_storing(&request.path, request.side) {
            Ok((t, pending)) => (Ok(t), pending),
            Err(e) => (Err(e), None),
        };
        {
            let mut q = shared.queue.lock().unwrap();
            q.busy.retain(|r| *r != request);
            q.done.push(request.clone());
        }
        if tx.send(Made { request, result, generation }).is_err() {
            return;
        }
        if let Some(ctx) = shared.ctx.get() {
            ctx.request_repaint();
        }
        // After the thumbnail is on its way: the encoding takes 1-8 ms.
        if let Some(pending) = pending {
            pending.write();
        }
    }
}

/// The thumbnail of `path` fitted into `side` x `side` pixels (a smaller
/// image is not enlarged): Windows' own, or decoded here if Windows has
/// none. Call it on a thread where COM is initialised (`win::com_init`).
pub fn make(path: &Path, side: u32) -> Result<Thumbnail, String> {
    let (thumbnail, pending) = make_storing(path, side)?;
    if let Some(pending) = pending {
        pending.write();
    }
    Ok(thumbnail)
}

/// [`make`], with the thumbnail to put into qview's own cache
/// (`thumbcache`) when it was decoded here and is not in it yet, to be
/// written once the thumbnail has been handed over.
pub fn make_storing(path: &Path, side: u32) -> Result<(Thumbnail, Option<crate::thumbcache::Pending>), String> {
    use std::os::windows::fs::MetadataExt;
    let started = Instant::now();
    // Before the shell: `GetImage` took ~280 ms to fail for an AVIF with
    // the HEIF extension installed but not the AV1 one (WIC's HEIF decoder
    // loaded and torn down), while a hit costs ~1 ms.
    if let Some(t) = crate::thumbcache::get(path, side) {
        log::trace!("thumbnail of {} from the cache in {:.1} ms", path.display(), started.elapsed().as_secs_f64() * 1e3);
        return Ok((t, None));
    }
    // Windows' thumbnail cache knows nothing of the images in an archive,
    // and libheif decodes a HEIC or AVIF (an iPhone HEIC's own thumbnail
    // in 4-5 ms, an AVIF in 16-40 ms) faster than the shell fails without
    // the Store codec; the result is cached here either way.
    let shell = if crate::archive::inside(path) {
        Err("in an archive".into())
    } else if crate::heif::takes(path) {
        Err("libheif decodes it".into())
    } else if crate::jxl::takes(path) {
        // Windows 10 has no codec for it; the thumbnail is made here and
        // cached either way.
        Err("jxl decodes it".into())
    } else if crate::psd::takes(path) {
        // Windows has no codec for it either.
        Err("psd decodes it".into())
    } else {
        shell_thumbnail(path, side)
    };
    let (thumbnail, pending) = match shell {
        Ok((w, h, bgra)) => {
            let file = std::fs::metadata(path).ok();
            let (width, height) = image_size(path, w, h).unwrap_or((0, 0));
            let t = Thumbnail {
                pixels: Pixels { width: w, height: h, levels: loader::mip_levels(bgra, w as usize, h as usize) },
                width,
                height,
                file_size: file.as_ref().map_or(0, |m| m.len()),
                modified: file.as_ref().map_or(0, |m| m.last_write_time()),
                created: file.as_ref().map_or(0, |m| m.creation_time()),
            };
            (t, None)
        }
        Err(e) => {
            log::debug!("no shell thumbnail of {}: {e}", path.display());
            // Before reading: a file saved meanwhile is not stored as it was.
            let stamp = crate::thumbcache::stamp(path);
            let (mut img, meta, icc) = loader::read_within(path, side)?;
            if img.width() > side || img.height() > side {
                img = img.thumbnail(side, side);
            }
            let img = crate::colour::to_srgb(img, icc.as_deref());
            let pending = stamp.and_then(|stamp| crate::thumbcache::Pending::new(path, side, &img, meta.width, meta.height, meta.file_size, meta.modified, stamp));
            let t = Thumbnail {
                pixels: loader::to_pixels(img),
                width: meta.width,
                height: meta.height,
                file_size: meta.file_size,
                modified: meta.modified,
                // Not in `Meta`; an image in an archive has no file of its own.
                created: if crate::archive::inside(path) { 0 } else { std::fs::metadata(path).map_or(0, |m| m.creation_time()) },
            };
            (t, pending)
        }
    };
    log::trace!("thumbnail of {} in {:.1} ms", path.display(), started.elapsed().as_secs_f64() * 1e3);
    Ok((thumbnail, pending))
}

/// Size of the image in `path` from its header, turned to match the
/// thumbnail `tw` x `th`: whatever orientation Windows applied to it.
fn image_size(path: &Path, tw: u32, th: u32) -> Option<(u32, u32)> {
    let size = crate::header::read(path)?;
    let (w, h) = (size.width, size.height);
    let aspect = |a: u32, b: u32| a as f32 / b.max(1) as f32;
    let thumb = aspect(tw, th);
    if (aspect(h, w) - thumb).abs() < (aspect(w, h) - thumb).abs() { Some((h, w)) } else { Some((w, h)) }
}

/// `IShellItemImageFactory`, declared by hand: `windows-sys` has no COM
/// interfaces. Only `Release` and `GetImage` are called.
#[repr(C)]
struct ImageFactoryVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(this: *mut c_void) -> u32,
    get_image: unsafe extern "system" fn(
        this: *mut c_void,
        size: windows_sys::Win32::Foundation::SIZE,
        flags: i32,
        bitmap: *mut windows_sys::Win32::Graphics::Gdi::HBITMAP,
    ) -> windows_sys::core::HRESULT,
}

const IID_ISHELLITEMIMAGEFACTORY: windows_sys::core::GUID =
    windows_sys::core::GUID::from_u128(0xbcc18b79_ba16_442f_80c4_8a59c30c463b);

/// The shell's thumbnail of `path` within `side` x `side` pixels, as
/// premultiplied BGRA: `(width, height, pixels)`. Fails for a file the
/// shell has no thumbnail of (rather than returning its icon).
fn shell_thumbnail(path: &Path, side: u32) -> Result<(u32, u32, Vec<u8>), String> {
    use windows_sys::Win32::Foundation::SIZE;
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    use windows_sys::Win32::UI::Shell::{SHCreateItemFromParsingName, SIIGBF_THUMBNAILONLY};
    let wide = crate::win::wide(path);
    let mut factory: *mut c_void = std::ptr::null_mut();
    let hr = unsafe {
        SHCreateItemFromParsingName(wide.as_ptr(), std::ptr::null_mut(), &IID_ISHELLITEMIMAGEFACTORY, &mut factory)
    };
    if hr < 0 || factory.is_null() {
        return Err(format!("SHCreateItemFromParsingName failed: {hr:#x}"));
    }
    let mut bitmap = std::ptr::null_mut();
    let hr = unsafe {
        let vtbl = &**factory.cast::<*const ImageFactoryVtbl>();
        let size = SIZE { cx: side as i32, cy: side as i32 };
        let hr = (vtbl.get_image)(factory, size, SIIGBF_THUMBNAILONLY, &mut bitmap);
        (vtbl.release)(factory);
        hr
    };
    if hr < 0 || bitmap.is_null() {
        return Err(format!("GetImage failed: {hr:#x}"));
    }
    let pixels = bitmap_pixels(bitmap);
    unsafe { DeleteObject(bitmap) };
    pixels
}

/// The pixels of `bitmap` as premultiplied BGRA, top row first.
fn bitmap_pixels(bitmap: windows_sys::Win32::Graphics::Gdi::HBITMAP) -> Result<(u32, u32, Vec<u8>), String> {
    use windows_sys::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, GetDC, GetDIBits, GetObjectW, ReleaseDC,
    };
    let mut bm: BITMAP = unsafe { std::mem::zeroed() };
    if unsafe { GetObjectW(bitmap, size_of::<BITMAP>() as i32, (&raw mut bm).cast()) } == 0 {
        return Err("GetObject failed".into());
    }
    let (w, h) = (bm.bmWidth, bm.bmHeight.abs());
    if w <= 0 || h <= 0 {
        return Err("empty thumbnail".into());
    }
    let mut info: BITMAPINFO = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: w,
        // Negative: top row first.
        biHeight: -h,
        biPlanes: 1,
        biBitCount: 32,
        biCompression: BI_RGB,
        ..unsafe { std::mem::zeroed() }
    };
    let mut out = vec![0u8; w as usize * h as usize * 4];
    let lines = unsafe {
        let dc = GetDC(std::ptr::null_mut());
        let lines = GetDIBits(dc, bitmap, 0, h as u32, out.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
        ReleaseDC(std::ptr::null_mut(), dc);
        lines
    };
    if lines != h {
        return Err("GetDIBits failed".into());
    }
    fix_alpha(&mut out, bm.bmBitsPixel == 32);
    Ok((w as u32, h as u32, out))
}

/// The shell's bitmaps of opaque images leave alpha at 0: make those
/// opaque. Bitmaps with alpha come premultiplied, as `AlphaBlend` takes
/// them; any that are not are premultiplied here.
fn fix_alpha(bgra: &mut [u8], has_alpha: bool) {
    let px = bgra.as_chunks_mut::<4>().0;
    if !has_alpha || px.iter().all(|p| p[3] == 0) {
        px.iter_mut().for_each(|p| p[3] = 255);
    } else if px.iter().any(|p| p[0] > p[3] || p[1] > p[3] || p[2] > p[3]) {
        for p in px {
            let a = p[3] as u32;
            for c in &mut p[..3] {
                *c = ((*c as u32 * a + 127) / 255) as u8;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qview_thumbs_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn alpha_is_fixed() {
        let mut opaque = vec![10, 20, 30, 0, 40, 50, 60, 0];
        fix_alpha(&mut opaque, true);
        assert_eq!(opaque, [10, 20, 30, 255, 40, 50, 60, 255]);
        let mut straight = vec![200, 100, 0, 128];
        fix_alpha(&mut straight, true);
        assert_eq!(straight, [100, 50, 0, 128]);
        let mut premultiplied = vec![100, 50, 0, 128];
        fix_alpha(&mut premultiplied, true);
        assert_eq!(premultiplied, [100, 50, 0, 128]);
    }

    /// Windows' thumbnail of a PNG, or the fallback where thumbnails are
    /// turned off; a QOI, which Windows has no thumbnails of, decoded
    /// here. Either way upright, fitted, with the image's size.
    #[test]
    fn makes_thumbnails() {
        let _com = crate::win::com_init();
        let dir = temp_dir("make");
        let png = dir.join("wide.png");
        image::RgbImage::from_pixel(600, 300, image::Rgb([200, 30, 30])).save(&png).unwrap();
        let t = make(&png, 256).unwrap();
        assert_eq!((t.pixels.width, t.pixels.height), (256, 128));
        assert_eq!((t.width, t.height), (600, 300));
        assert_eq!(t.file_size, std::fs::metadata(&png).unwrap().len());
        // Red, opaque, in the middle.
        let mid = (64 * 256 + 128) * 4;
        let p = &t.pixels.levels[0][mid..mid + 4];
        assert!(p[2] > 150 && p[1] < 80 && p[3] == 255, "{p:?}");

        let qoi = dir.join("tall.qoi");
        image::RgbImage::new(100, 400).save(&qoi).unwrap();
        let t = make(&qoi, 96).unwrap();
        assert_eq!((t.pixels.width, t.pixels.height), (24, 96));
        assert_eq!((t.width, t.height), (100, 400));

        // A small image is not enlarged.
        let small = dir.join("small.png");
        image::RgbImage::new(20, 10).save(&small).unwrap();
        let t = make(&small, 256).unwrap();
        assert!(t.pixels.width <= 20, "{}", t.pixels.width);
        assert!(make(&dir.join("missing.png"), 256).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Thumbnails of every image in `QVIEW_THUMB_DIR` (a folder or an
    /// archive), timed, printed with `--nocapture`: twice, the second pass
    /// with qview's own cache (the real one) holding what the first one
    /// decoded.
    #[test]
    #[ignore]
    fn thumbnail_timings() {
        let _com = crate::win::com_init();
        let dir = PathBuf::from(std::env::var("QVIEW_THUMB_DIR").expect("QVIEW_THUMB_DIR"));
        let files = if crate::archive::is_archive_file(&dir) {
            crate::folder::list_archive(&dir, Default::default(), false).unwrap()
        } else {
            crate::folder::list(&dir, None, Default::default()).unwrap()
        };
        let _hold = crate::archive::hold(&files);
        crate::thumbcache::configure(true, crate::thumbcache::DEFAULT_LIMIT_MB);
        for pass in ["first pass", "second pass, qview's cache warm"] {
            let started = Instant::now();
            let mut slowest = (0.0, PathBuf::new());
            for f in &files {
                let t = Instant::now();
                let thumb = make(f, 256);
                let ms = t.elapsed().as_secs_f64() * 1e3;
                let size = thumb.map_or_else(|e| e, |t| format!("{}x{} of {}x{}", t.pixels.width, t.pixels.height, t.width, t.height));
                println!("{ms:7.1} ms {size} {}", f.display());
                if ms > slowest.0 {
                    slowest = (ms, f.clone());
                }
            }
            println!("{pass}: {} files in {:.0} ms, slowest {:.1} ms", files.len(), started.elapsed().as_secs_f64() * 1e3, slowest.0);
        }
    }
}
