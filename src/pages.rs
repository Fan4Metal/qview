//! Files of several images: the pages of a TIFF, the sizes of an icon
//! (ICO), the images of a HEIF file (`heif`).
//!
//! The first page is shown like any image (decoded ahead, `loader`), which
//! counts them (`Meta::pages`). `.` and `,` turn the page, as they step an
//! animation's frames: a thread decodes the page asked for
//! (`loader::decode_page`) and its picture takes the place of the file's
//! in the cache, so the view, Save As, Copy Image and printing go on with
//! it (`edit::Job::page`). One page is decoded at a time; keys pressed
//! meanwhile move the page wanted, which is decoded next.
//!
//! A TIFF's pages beyond the first are decoded by Windows (`wic`), which
//! gives each IFD of the file as a frame; an icon's sizes by the `image`
//! crate, each entry alone in an icon of its own (`ico_single`), the
//! largest first.

use std::collections::HashSet;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::loader::{Meta, Pixels};

/// More are not looked for: a broken file's chain of IFDs could go on.
const MAX_FRAMES: u32 = 10_000;

/// The frames (the IFDs of the chain, from 0) of a TIFF that are its pages
/// as Windows' decoder gives them: every IFD but those of a reduced
/// resolution (a preview, a level of a pyramid), the first always.
/// `read(offset, len)` gives bytes of the file. Empty if it is not a
/// classic TIFF (BigTIFF is not looked into).
fn tiff_frames_with(mut read: impl FnMut(u64, usize) -> Option<Vec<u8>>) -> Vec<u32> {
    let Some(head) = read(0, 8) else { return Vec::new() };
    let le = match &head[..4] {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return Vec::new(),
    };
    let u16_at = |b: &[u8], at: usize| {
        let v = [b[at], b[at + 1]];
        if le { u16::from_le_bytes(v) } else { u16::from_be_bytes(v) }
    };
    let u32_at = |b: &[u8], at: usize| {
        let v = [b[at], b[at + 1], b[at + 2], b[at + 3]];
        if le { u32::from_le_bytes(v) } else { u32::from_be_bytes(v) }
    };
    let mut frames = Vec::new();
    let mut seen = HashSet::new();
    let mut offset = u64::from(u32_at(&head, 4));
    let mut index = 0u32;
    while offset != 0 && index < MAX_FRAMES && seen.insert(offset) {
        let Some(count) = read(offset, 2) else { break };
        let n = usize::from(u16_at(&count, 0));
        let Some(ifd) = read(offset + 2, n * 12 + 4) else { break };
        // NewSubfileType's bit 0, or the old SubfileType 2: a reduced image.
        let reduced = ifd[..n * 12].as_chunks::<12>().0.iter().any(|e| {
            let value = match u16_at(e, 2) {
                3 => u32::from(u16_at(e, 8)),
                4 => u32_at(e, 8),
                _ => return false,
            };
            match u16_at(e, 0) {
                0xfe => value & 1 != 0,
                0xff => value == 2,
                _ => false,
            }
        });
        if index == 0 || !reduced {
            frames.push(index);
        }
        index += 1;
        offset = u64::from(u32_at(&ifd, n * 12));
    }
    frames
}

/// `tiff_frames_with` of a TIFF read whole.
pub fn tiff_frames(bytes: &[u8]) -> Vec<u32> {
    tiff_frames_with(|at, len| {
        let at = usize::try_from(at).ok()?;
        bytes.get(at..at.checked_add(len)?).map(<[u8]>::to_vec)
    })
}

/// `tiff_frames_with` of the file `path`, reading only its IFDs.
pub fn tiff_frames_of(path: &Path) -> Vec<u32> {
    let Ok(mut file) = std::fs::File::open(path) else { return Vec::new() };
    tiff_frames_with(|at, len| {
        file.seek(SeekFrom::Start(at)).ok()?;
        let mut buf = vec![0; len];
        file.read_exact(&mut buf).ok()?;
        Some(buf)
    })
}

/// The pages of the file `path` on disk when it is a TIFF of several, by
/// its extension and its IFDs; 1 otherwise. For what may not be saved over
/// (`edit::can_overwrite`): only the first page would be left.
pub fn tiff_pages_of(path: &Path) -> usize {
    let tiff = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("tif") || e.eq_ignore_ascii_case("tiff"));
    if tiff { tiff_frames_of(path).len().max(1) } else { 1 }
}

/// The directory entries of the icon `b` (an ICO file) whose images are in
/// it, largest first (by area, then by bits a pixel; otherwise in the
/// file's order): its pages. None if it is not an icon.
fn ico_entries(b: &[u8]) -> Option<Vec<&[u8; 16]>> {
    if b.get(..4)? != [0, 0, 1, 0] {
        return None;
    }
    let count = usize::from(u16::from_le_bytes([*b.get(4)?, *b.get(5)?]));
    let dir = b.get(6..6 + count * 16)?;
    let mut entries: Vec<&[u8; 16]> = dir
        .as_chunks::<16>()
        .0
        .iter()
        .filter(|e| {
            let size = u32::from_le_bytes([e[8], e[9], e[10], e[11]]) as usize;
            let at = u32::from_le_bytes([e[12], e[13], e[14], e[15]]) as usize;
            size > 0 && at.checked_add(size).is_some_and(|end| end <= b.len())
        })
        .collect();
    if entries.is_empty() {
        return None;
    }
    // 0 is 256 pixels; the bit depth of a PNG entry is often left 0.
    let side = |v: u8| if v == 0 { 256u32 } else { u32::from(v) };
    entries.sort_by_key(|e| {
        let bits = match u16::from_le_bytes([e[6], e[7]]) {
            0 => 32,
            n => n,
        };
        std::cmp::Reverse((side(e[0]) * side(e[1]), bits))
    });
    Some(entries)
}

/// The bits a pixel of page `page` of the icon `b`, as its directory says
/// (the decoder gives every image as 32-bit RGBA); None if it says 0.
pub fn ico_bits(b: &[u8], page: usize) -> Option<u16> {
    let entry = *ico_entries(b)?.get(page)?;
    Some(u16::from_le_bytes([entry[6], entry[7]])).filter(|&bits| bits > 0)
}

/// The number of images in the icon `b`; None if it is not one.
pub fn ico_pages(b: &[u8]) -> Option<usize> {
    ico_entries(b).map(|e| e.len())
}

/// Page `page` of the icon `b` alone, as an icon of one image, which the
/// `image` crate decodes as it is (given the whole file, it would choose
/// one itself). None if it is not an icon or has no such page.
pub fn ico_single(b: &[u8], page: usize) -> Option<Vec<u8>> {
    let entry = *ico_entries(b)?.get(page)?;
    let size = u32::from_le_bytes([entry[8], entry[9], entry[10], entry[11]]) as usize;
    let at = u32::from_le_bytes([entry[12], entry[13], entry[14], entry[15]]) as usize;
    let mut out = Vec::with_capacity(22 + size);
    out.extend([0, 0, 1, 0, 1, 0]);
    out.extend(&entry[..12]);
    out.extend(22u32.to_le_bytes());
    out.extend(&b[at..at + size]);
    Some(out)
}

/// A page decoded: its number and its pixels, or why not.
pub type Done = (usize, Result<(Pixels, Meta), String>);

/// The pages of `path` being turned: one decoded at a time on a thread.
pub struct Pager {
    pub path: PathBuf,
    /// The page asked for last, from 0.
    pub wanted: usize,
    /// Being decoded now.
    busy: bool,
    tx: mpsc::Sender<Done>,
    rx: mpsc::Receiver<Done>,
    ctx: egui::Context,
}

impl Pager {
    pub fn new(path: PathBuf, page: usize, ctx: egui::Context) -> Self {
        let (tx, rx) = mpsc::channel();
        Self { path, wanted: page, busy: false, tx, rx, ctx }
    }

    pub fn busy(&self) -> bool {
        self.busy
    }

    /// Decode `page` (larger than `max_side` shrunk; with `count`, its
    /// histogram counted), now unless a page is being decoded, else after
    /// it ([`Pager::poll`] says when).
    pub fn want(&mut self, page: usize, max_side: usize, count: bool) {
        self.wanted = page;
        if self.busy {
            return;
        }
        self.busy = true;
        let (path, tx, ctx) = (self.path.clone(), self.tx.clone(), self.ctx.clone());
        let spawned = std::thread::Builder::new().name("page".into()).spawn(move || {
            // Windows decodes a TIFF's pages.
            let _com = crate::win::com_init();
            let started = std::time::Instant::now();
            let mut result = crate::loader::decode_page(&path, page, max_side, count);
            if let Ok((_, meta)) = &mut result {
                meta.decode_ms = started.elapsed().as_secs_f32() * 1e3;
            }
            log::debug!("page {} of {} decoded in {:.1} ms", page + 1, path.display(), started.elapsed().as_secs_f64() * 1e3);
            if tx.send((page, result)).is_ok() {
                ctx.request_repaint();
            }
        });
        if let Err(e) = spawned {
            self.busy = false;
            log::warn!("cannot start a thread for a page: {e}");
        }
    }

    /// The page decoded, if one is; it may not be the one wanted now
    /// (`wanted`), which the caller asks for then.
    pub fn poll(&mut self) -> Option<Done> {
        let done = self.rx.try_recv().ok()?;
        self.busy = false;
        Some(done)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A little-endian TIFF of `ifds` IFDs, each with a NewSubfileType of
    /// the value given, chained in order.
    fn tiff(ifds: &[u32]) -> Vec<u8> {
        let mut b = b"II*\0".to_vec();
        b.extend(8u32.to_le_bytes());
        for (i, &kind) in ifds.iter().enumerate() {
            let next = if i + 1 < ifds.len() { b.len() as u32 + 18 } else { 0 };
            b.extend(1u16.to_le_bytes());
            b.extend(0xfeu16.to_le_bytes());
            b.extend(4u16.to_le_bytes());
            b.extend(1u32.to_le_bytes());
            b.extend(kind.to_le_bytes());
            b.extend(next.to_le_bytes());
        }
        b
    }

    #[test]
    fn tiff_pages_leave_out_reduced_images() {
        assert_eq!(tiff_frames(&tiff(&[0])), [0]);
        // Pages (bit 1), a preview after the first (bit 0), another page.
        assert_eq!(tiff_frames(&tiff(&[2, 1, 2])), [0, 2]);
        // The first counts whatever it says.
        assert_eq!(tiff_frames(&tiff(&[1, 0])), [0, 1]);
        // A chain back to itself ends.
        let mut looped = tiff(&[0, 0]);
        let n = looped.len();
        looped[n - 4..].copy_from_slice(&8u32.to_le_bytes());
        assert_eq!(tiff_frames(&looped), [0, 1]);
        // Cut short anywhere: no panic, at most what is there.
        let whole = tiff(&[0, 0, 0]);
        for n in 0..whole.len() {
            assert!(tiff_frames(&whole[..n]).len() <= 3);
        }
        assert!(tiff_frames(b"not a tiff").is_empty());
        // From the file, read by its IFDs.
        let path = std::env::temp_dir().join(format!("qview_pages_{}.tif", std::process::id()));
        std::fs::write(&path, tiff(&[2, 1, 2, 2])).unwrap();
        assert_eq!(tiff_frames_of(&path), [0, 2, 3]);
        assert_eq!(tiff_pages_of(&path), 3);
        std::fs::remove_file(&path).unwrap();
    }

    /// An icon of an 8x8 PNG and a 16x16 one: its pages are the larger
    /// first, each decoded alone at its size.
    #[test]
    fn icon_sizes_are_pages() {
        let png = |side: u32| {
            let mut out = Vec::new();
            image::RgbaImage::from_pixel(side, side, image::Rgba([side as u8, 0, 0, 255]))
                .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
                .unwrap();
            out
        };
        let (small, large) = (png(8), png(16));
        let mut ico = vec![0, 0, 1, 0, 2, 0];
        let mut at = 6 + 2 * 16;
        for (side, data) in [(8u8, &small), (16, &large)] {
            ico.extend([side, side, 0, 0, 1, 0, 32, 0]);
            ico.extend((data.len() as u32).to_le_bytes());
            ico.extend((at as u32).to_le_bytes());
            at += data.len();
        }
        ico.extend(&small);
        ico.extend(&large);
        assert_eq!(ico_pages(&ico), Some(2));
        for (page, side) in [(0, 16), (1, 8)] {
            let single = ico_single(&ico, page).unwrap();
            let img = image::load_from_memory_with_format(&single, image::ImageFormat::Ico).unwrap();
            assert_eq!((img.width(), img.to_rgba8().get_pixel(0, 0)[0]), (side, side as u8));
        }
        assert!(ico_single(&ico, 2).is_none());
        // An entry outside the file is no page.
        let mut broken = ico.clone();
        broken[6 + 12] = 0xff;
        assert_eq!(ico_pages(&broken), Some(1));
        assert_eq!(ico_pages(b"\0\0\x01\0\0\0"), None);
        assert_eq!(ico_pages(b"GIF89a"), None);
        // As the viewer and saving read it.
        let path = std::env::temp_dir().join(format!("qview_pages_{}.ico", std::process::id()));
        std::fs::write(&path, &ico).unwrap();
        let (_, meta) = crate::loader::decode(&path, 16384, false).unwrap();
        assert_eq!((meta.width, meta.pages, meta.page), (16, 2, 0));
        let (_, meta) = crate::loader::decode_page(&path, 1, 16384, false).unwrap();
        assert_eq!((meta.width, meta.pages, meta.page), (8, 2, 1));
        assert!(crate::loader::decode_page(&path, 2, 16384, false).is_err());
        assert_eq!(crate::edit::decode(&path, &ico, 1).unwrap().img.width(), 8);
        std::fs::remove_file(&path).unwrap();
    }

    /// An uncompressed grey TIFF of a page for each `(width, height,
    /// value)`.
    fn grey_pages(pages: &[(u16, u16, u8)]) -> Vec<u8> {
        let mut b = b"II*\0".to_vec();
        b.extend(0u32.to_le_bytes());
        let mut link = 4;
        for &(w, h, value) in pages {
            let data = b.len() as u32;
            b.extend(std::iter::repeat_n(value, usize::from(w) * usize::from(h)));
            if b.len() % 2 == 1 {
                b.push(0);
            }
            let ifd = b.len() as u32;
            b[link..link + 4].copy_from_slice(&ifd.to_le_bytes());
            // NewSubfileType: a page; then the size, 8 bits of grey,
            // uncompressed, black at 0, one strip.
            let short = |v: u16| u32::from(v);
            let entries: [(u16, u16, u32); 10] = [
                (0xfe, 4, 2),
                (0x100, 3, short(w)),
                (0x101, 3, short(h)),
                (0x102, 3, 8),
                (0x103, 3, 1),
                (0x106, 3, 1),
                (0x111, 4, data),
                (0x115, 3, 1),
                (0x116, 3, short(h)),
                (0x117, 4, u32::from(w) * u32::from(h)),
            ];
            b.extend((entries.len() as u16).to_le_bytes());
            for (tag, kind, value) in entries {
                b.extend(tag.to_le_bytes());
                b.extend(kind.to_le_bytes());
                b.extend(1u32.to_le_bytes());
                b.extend(value.to_le_bytes());
            }
            link = b.len();
            b.extend(0u32.to_le_bytes());
        }
        b
    }

    /// A TIFF of two pages of other sizes: the first read by the `image`
    /// crate, the second by Windows; saved over it would lose a page, so it
    /// is not, and Save As saves the page shown.
    #[test]
    fn a_tiff_of_two_pages() {
        let _com = crate::win::com_init();
        let dir = std::env::temp_dir().join(format!("qview_tiff_pages_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("two.tif");
        std::fs::write(&path, grey_pages(&[(4, 3, 10), (6, 5, 200)])).unwrap();
        let (_, meta) = crate::loader::decode(&path, 16384, false).unwrap();
        assert_eq!((meta.width, meta.height, meta.pages, meta.page), (4, 3, 2, 0));
        let (_, meta) = crate::loader::decode_page(&path, 1, 16384, false).unwrap();
        assert_eq!((meta.width, meta.height, meta.pages, meta.page, meta.format), (6, 5, 2, 1, "TIFF"));
        let (img, ..) = crate::loader::read(&path, 1).unwrap();
        assert_eq!(img.to_rgba8().get_pixel(5, 4).0, [200, 200, 200, 255]);
        assert!(crate::loader::read(&path, 2).is_err());
        assert!(!crate::edit::can_overwrite(&path));
        let job = crate::edit::Job {
            src: path.clone(),
            page: 1,
            dst: path.clone(),
            size: [6, 5],
            turns: 1,
            flip: false,
            crop: None,
            marks: Vec::new(),
            resize: None,
            quality: None,
            remove: crate::metadata::Kinds::NONE,
        };
        assert_eq!(crate::edit::render(&job).unwrap().width(), 5);
        assert!(crate::edit::save(&job).is_err());
        let png = dir.join("page2.png");
        crate::edit::save(&crate::edit::Job { dst: png.clone(), ..job }).unwrap();
        let saved = image::open(&png).unwrap();
        assert_eq!((saved.width(), saved.height()), (5, 6));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Every page of the file `QVIEW_BENCH_FILE` as the viewer decodes it:
    /// its size and time, printed with `--nocapture`.
    #[test]
    #[ignore]
    fn pages_file() {
        let path = PathBuf::from(std::env::var("QVIEW_BENCH_FILE").expect("QVIEW_BENCH_FILE"));
        let _com = crate::win::com_init();
        let mut page = 0;
        loop {
            let started = std::time::Instant::now();
            let (_, meta) = crate::loader::decode_page(&path, page, 16384, false).unwrap();
            let ms = started.elapsed().as_secs_f64() * 1e3;
            println!("page {} of {}: {}x{}x{}b {} in {ms:.1} ms", page + 1, meta.pages, meta.width, meta.height, meta.bits, meta.format);
            page += 1;
            if page >= meta.pages {
                break;
            }
        }
    }
}
