//! Saving an image turned, mirrored and cropped (see `crop` for the frame).
//!
//! A JPEG that is only turned or mirrored keeps its compressed data: its EXIF
//! orientation is changed instead (and the XMP one, if it has one), so
//! nothing is lost. Anything else is decoded, turned, cropped and encoded
//! anew by the `image` crate, with the ICC profile and the EXIF data of the
//! original (the orientation reset, the dimensions updated, the thumbnail
//! dropped). Kinds of metadata can be left out (`Job::remove`, see
//! `metadata`). A file is never written in place: the new data goes to a
//! temporary file, which then replaces the old one (`ReplaceFileW`, which
//! keeps its creation date and permissions). The old contents come back so
//! that Ctrl+Z can restore them.

use std::fs::File;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use image::{DynamicImage, ImageEncoder, ImageFormat, ImageReader, metadata::Orientation};

use crate::metadata::{Kind, Kinds};

/// Quality of JPEGs encoded anew: little visible loss, files about the size
/// of a camera's.
pub const JPEG_QUALITY: u8 = 92;

/// The quality a job without its own encodes a JPEG with: the one chosen in
/// the settings, `JPEG_QUALITY` until then.
static QUALITY: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(JPEG_QUALITY);

/// Make `quality` the one of the jobs that name none.
pub fn set_quality(quality: u8) {
    QUALITY.store(quality.clamp(1, 100), std::sync::atomic::Ordering::Relaxed);
}

fn quality() -> u8 {
    QUALITY.load(std::sync::atomic::Ordering::Relaxed)
}

/// The formats an image can be saved in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Jpeg,
    Png,
    /// Lossless only: the `image` crate has no lossy WebP encoder.
    WebP,
    Bmp,
    Tiff,
}

impl Format {
    /// In the order the Save As dialog offers them.
    pub const ALL: [Format; 5] = [Format::Jpeg, Format::Png, Format::WebP, Format::Tiff, Format::Bmp];

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            Format::Jpeg => &["jpg", "jpeg", "jpe", "jfif"],
            Format::Png => &["png"],
            Format::WebP => &["webp"],
            Format::Bmp => &["bmp", "dib"],
            Format::Tiff => &["tif", "tiff"],
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Format::Jpeg => "JPEG",
            Format::Png => "PNG",
            Format::WebP => tr!("WebP (lossless)", "WebP (без потерь)"),
            Format::Bmp => "BMP",
            Format::Tiff => "TIFF",
        }
    }

    /// The format of `path`'s extension.
    pub fn of(path: &Path) -> Option<Format> {
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        Format::ALL.into_iter().find(|f| f.extensions().contains(&ext.as_str()))
    }
}

/// `path` can be saved over in its own format: one of `Format`, and for a
/// WebP a lossless one (a lossy one would come back several times larger);
/// never an image in an archive, nor a TIFF of several pages (one would be
/// left).
pub fn can_overwrite(path: &Path) -> bool {
    if crate::archive::inside(path) {
        return false;
    }
    match Format::of(path) {
        Some(Format::WebP) => std::fs::read(path).is_ok_and(|b| webp_lossless(&b)),
        Some(Format::Tiff) => crate::pages::tiff_pages_of(path) == 1,
        Some(_) => true,
        None => false,
    }
}

/// A WebP whose image is lossless (a "VP8L" chunk, not "VP8 ").
pub(crate) fn webp_lossless(b: &[u8]) -> bool {
    if b.len() < 12 || &b[..4] != b"RIFF" || &b[8..12] != b"WEBP" {
        return false;
    }
    let mut i = 12;
    while let Some(head) = b.get(i..i + 8) {
        match &head[..4] {
            b"VP8L" => return true,
            b"VP8 " | b"ANIM" => return false,
            _ => {}
        }
        let len = u32::from_le_bytes(head[4..].try_into().expect("4 bytes")) as usize;
        // Chunks are padded to an even length.
        i += 8 + len + len % 2;
    }
    false
}

/// The file name Save As suggests for `path` saved with the extension
/// `ext`: its name with `suffix` ("_crop", "_rotate"; English whatever the
/// language, as file names go), which a copy made before already has
/// ("photo_crop" or "photo_crop_2" gets no second one), numbered "_2",
/// "_3"… past the names `taken` in its folder, so that nothing is
/// overwritten unasked.
pub fn suggested_name(path: &Path, ext: &str, suffix: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    // "photo_crop_2" is "photo_crop" numbered.
    let unnumbered = match stem.rsplit_once('_') {
        Some((base, n)) if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
        _ => stem.as_str(),
    };
    let base = if suffix.is_empty() {
        stem.clone()
    } else if unnumbered.ends_with(suffix) {
        unnumbered.to_string()
    } else {
        format!("{stem}{suffix}")
    };
    (1..)
        .map(|n| if n == 1 { format!("{base}.{ext}") } else { format!("{base}_{n}.{ext}") })
        .find(|name| !taken(name))
        .expect("the numbers go on")
}

/// What to save: `src` mirrored left to right if `flip`, turned by `turns`
/// clockwise quarter turns, then cropped to `crop` (x, y, width, height in
/// the turned image's pixels), into `dst`, which may be `src`.
#[derive(Clone, Debug)]
pub struct Job {
    pub src: PathBuf,
    /// The page of `src` (`pages`), from 0: the one on screen.
    pub page: usize,
    pub dst: PathBuf,
    /// The upright size `crop` was chosen on: a file that has changed since
    /// is not cropped at the wrong place. Unused without a crop.
    pub size: [u32; 2],
    pub turns: u8,
    pub flip: bool,
    pub crop: Option<[u32; 4]>,
    /// Drawn over it last (see `annotate`), in pixels of the image turned.
    pub marks: Vec<crate::annotate::Mark>,
    /// What it is shrunk to after all that (Save With Options).
    pub resize: Option<Resize>,
    /// The quality of a JPEG, the settings' (`set_quality`) when None; a JPEG given one
    /// is encoded anew even when only turned.
    pub quality: Option<u8>,
    /// The kinds of metadata left out (see `metadata`): a JPEG only turned
    /// keeps its pixels, the rest of its metadata where it was; one
    /// without every kind but the profile has an orientation tag alone,
    /// when it is not upright. What is written is checked for them.
    pub remove: Kinds,
}

/// What an image is shrunk to; never enlarged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resize {
    /// This size: of the one image Save With Options was shown, whose size
    /// it knew (`Job::size`).
    To([u32; 2]),
    /// Its longer side at most this many pixels, its proportions kept
    /// (several images at once).
    LongSide(u32),
    /// This share of its sides, in percent.
    Percent(f64),
}

impl Resize {
    /// The size an image of `w` x `h` is shrunk to: at least a pixel, at
    /// most its own.
    pub fn of(self, w: u32, h: u32) -> [u32; 2] {
        let scaled = |k: f64| [w, h].map(|v| ((f64::from(v) * k).round() as u32).clamp(1, v.max(1)));
        match self {
            Resize::To([tw, th]) => [tw.min(w), th.min(h)],
            Resize::LongSide(side) if w.max(h) > side => scaled(f64::from(side.max(1)) / f64::from(w.max(h))),
            Resize::LongSide(_) => [w, h],
            Resize::Percent(p) => scaled((p / 100.0).clamp(0.0, 1.0)),
        }
    }
}

/// The contents of a file before it was saved over, for Ctrl+Z.
pub struct Before {
    pub bytes: Vec<u8>,
    pub modified: Option<SystemTime>,
}

pub struct Saved {
    /// None when `dst` did not exist.
    pub before: Option<Before>,
    /// Turned or mirrored through the EXIF orientation, the pixels
    /// untouched.
    pub lossless: bool,
}

/// Carry out `job`. Windows' codecs may be needed to decode the source, so
/// the calling thread has COM initialised.
pub fn save(job: &Job) -> Result<Saved, String> {
    let format = Format::of(&job.dst).ok_or_else(|| {
        tr!("This format cannot be saved; JPEG, PNG, WebP, TIFF and BMP can", "Этот формат не сохраняется; можно JPEG, PNG, WebP, TIFF и BMP")
            .to_string()
    })?;
    let bytes = crate::archive::read(&job.src).map_err(|e| e.to_string())?;
    // Only the page saved would be left of the others.
    if crate::folder::same_path(&job.src, &job.dst) && crate::pages::tiff_frames(&bytes).len() > 1 {
        return Err(tr!(
            "A file of several pages is not saved over; save it as a new file",
            "Файл из нескольких страниц не перезаписывается; сохраните его в новый файл"
        )
        .into());
    }
    let kept = job.crop.is_none() && job.marks.is_empty() && job.resize.is_none() && job.quality.is_none();
    let lossless = (kept && format == Format::Jpeg && bytes.starts_with(&[0xff, 0xd8]))
        .then(|| {
            if job.remove.is_empty() {
                return turn_jpeg(&bytes, job.turns, job.flip);
            }
            let turned = if !job.turns.is_multiple_of(4) || job.flip {
                std::borrow::Cow::Owned(turn_jpeg(&bytes, job.turns, job.flip)?)
            } else {
                std::borrow::Cow::Borrowed(&bytes[..])
            };
            crate::metadata::jpeg_without(&turned, job.remove)
        })
        .flatten();
    let (out, lossless) = match lossless {
        Some(out) => (out, true),
        None => (encode_anew(job, &bytes, format)?, false),
    };
    let left = if job.remove.is_empty() { Kinds::NONE } else { crate::metadata::found(&job.dst, &out) & job.remove };
    if !left.is_empty() {
        return Err(tr!(
            format!("the metadata could not be removed: {}", left.names()),
            format!("не удалось удалить метаданные: {}", left.names())
        ));
    }
    let before = if crate::folder::same_path(&job.src, &job.dst) {
        Some(Before { bytes, modified: modified(&job.src) })
    } else if job.dst.exists() {
        Some(Before { bytes: std::fs::read(&job.dst).map_err(|e| e.to_string())?, modified: modified(&job.dst) })
    } else {
        None
    };
    // Saved over: not made again if renamed or deleted while it was encoded.
    write_file(&job.dst, &out, !crate::folder::same_path(&job.src, &job.dst))?;
    Ok(Saved { before, lossless })
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// Put `before` back into `path`, with its date.
pub fn restore(path: &Path, before: &Before) -> Result<(), String> {
    write_file(path, &before.bytes, true)?;
    if let Some(time) = before.modified {
        // The contents are back; an old date is only a nicety.
        let _ = File::options().write(true).open(path).and_then(|f| f.set_modified(time));
    }
    Ok(())
}

/// Write `data` into `path` through a temporary file beside it, which then
/// takes its place: a failure leaves the old file whole. Unless `create`,
/// a `path` that is gone (renamed or deleted meanwhile) is not made anew.
pub fn write_file(path: &Path, data: &[u8], create: bool) -> Result<(), String> {
    let name = path.file_name().ok_or_else(|| tr!("no file name", "нет имени файла").to_string())?.to_string_lossy();
    if !create && !path.exists() {
        return Err(tr!("the file is no longer there", "файла больше нет").into());
    }
    let tmp = path.with_file_name(format!("{name}.{}.qview-tmp", std::process::id()));
    let written = File::create(&tmp).and_then(|mut f| {
        f.write_all(data)?;
        f.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    put_in_place(path, &tmp, path.exists() || !create)
}

/// Put the file `tmp`, written beside `path`, in its place: over it when
/// `replace`, else renamed there. A failure leaves the old file whole and
/// `tmp` deleted.
pub fn put_in_place(path: &Path, tmp: &Path, replace: bool) -> Result<(), String> {
    let result = if replace { crate::win::replace_file(path, tmp) } else { std::fs::rename(tmp, path) };
    let Err(e) = result else { return Ok(()) };
    // ReplaceFileW can fail after taking the old file away
    // (ERROR_UNABLE_TO_MOVE_REPLACEMENT, an antivirus holding the new
    // file): the new contents are then the only copy left, so they go in
    // its place, or stay where they are. Otherwise the old file is whole.
    const ERROR_UNABLE_TO_MOVE_REPLACEMENT: i32 = 1176;
    if e.raw_os_error() != Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT) || path.exists() {
        let _ = std::fs::remove_file(tmp);
        return Err(e.to_string());
    }
    std::fs::rename(tmp, path).map_err(|_| {
        tr!(
            format!("{e}; the new contents are in {}", tmp.display()),
            format!("{e}; новое содержимое сохранено в {}", tmp.display())
        )
    })
}

/// The EXIF orientation that shows an image as `orientation` does, then
/// mirrored left to right if `mirror`, then turned `turns` clockwise
/// quarter turns.
pub fn turned_orientation(orientation: u8, turns: u8, mirror: bool) -> u8 {
    // Each orientation as the `image` crate applies it: turned clockwise by
    // quarter turns, then flipped horizontally or not.
    const AS_TURNS: [(u8, bool); 8] =
        [(0, false), (0, true), (2, false), (2, true), (1, true), (1, false), (3, true), (3, false)];
    let (r, flip) = AS_TURNS[(orientation.clamp(1, 8) - 1) as usize];
    // Two flips undo each other; turning after a flip is the flip after
    // turning the other way.
    let flip = flip != mirror;
    let r = if flip { (r + 4 - turns % 4) % 4 } else { (r + turns) % 4 };
    AS_TURNS.iter().position(|&o| o == (r, flip)).expect("all eight are listed") as u8 + 1
}

/// The JPEG segments before the image data: (marker, offset of its first
/// 0xFF, offset of its payload, offset past its end). Fill bytes (more
/// 0xFF) may come before a marker.
pub(crate) fn jpeg_segments(b: &[u8]) -> Option<Vec<(u8, usize, usize, usize)>> {
    let mut segments = Vec::new();
    let mut i = 2;
    loop {
        let start = i;
        if *b.get(i)? != 0xff {
            return None;
        }
        while *b.get(i)? == 0xff {
            i += 1;
        }
        let code = b[i];
        i += 1;
        if matches!(code, 0x01 | 0xd0..=0xd7) {
            continue;
        }
        if matches!(code, 0xd9 | 0xda) {
            return Some(segments);
        }
        let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        let end = i + len;
        if len < 2 || end > b.len() {
            return None;
        }
        segments.push((code, start, i + 2, end));
        i = end;
    }
}

const EXIF_HEADER: &[u8] = b"Exif\0\0";
const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// `jpeg` mirrored if `flip`, then turned `turns` clockwise quarter turns,
/// by its orientation, its compressed data as it is. None if its segments
/// or its EXIF cannot be read, or the EXIF would outgrow its segment.
pub fn turn_jpeg(jpeg: &[u8], turns: u8, flip: bool) -> Option<Vec<u8>> {
    let segments = jpeg_segments(jpeg)?;
    let exif = segments.iter().find(|&&(code, _, p, e)| code == 0xe1 && jpeg[p..e].starts_with(EXIF_HEADER));
    let mut out = Vec::with_capacity(jpeg.len() + 64);
    let value = match exif {
        Some(&(_, s, p, e)) => {
            let tiff = &jpeg[p + EXIF_HEADER.len()..e];
            let value = turned_orientation(crate::exif::orientation(tiff).unwrap_or(1), turns, flip);
            let tiff = crate::exif::with_orientation(tiff, value)?;
            out.extend(&jpeg[..s]);
            push_app1(&mut out, &tiff)?;
            out.extend(&jpeg[e..]);
            value
        }
        None => {
            let value = turned_orientation(1, turns, flip);
            // After APP0 (JFIF), which must come first.
            let at = segments.iter().take_while(|s| s.0 == 0xe0).last().map_or(2, |s| s.3);
            out.extend(&jpeg[..at]);
            push_app1(&mut out, &crate::exif::minimal(value))?;
            out.extend(&jpeg[at..]);
            value
        }
    };
    set_xmp_orientation(&mut out, value);
    Some(out)
}

/// The offset past the JPEG's EOI marker, walking from `from` (the first
/// marker after the segments `jpeg_segments` gives) over the scans and the
/// segments between them (a progressive JPEG's); None if it is not found.
pub(crate) fn jpeg_end(b: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    loop {
        if *b.get(i)? != 0xff {
            return None;
        }
        while *b.get(i)? == 0xff {
            i += 1;
        }
        let code = b[i];
        i += 1;
        match code {
            0xd9 => return Some(i),
            0x01 | 0xd0..=0xd7 => continue,
            _ => {}
        }
        let len = u16::from_be_bytes([*b.get(i)?, *b.get(i + 1)?]) as usize;
        if len < 2 {
            return None;
        }
        i += len;
        if code == 0xda {
            // The entropy-coded data: a 0xFF in it is followed by 0x00, or
            // is a restart marker; anything else is the next marker.
            loop {
                let at = i + b.get(i..)?.iter().position(|&x| x == 0xff)?;
                match *b.get(at + 1)? {
                    0x00 | 0xd0..=0xd7 => i = at + 2,
                    _ => {
                        i = at;
                        break;
                    }
                }
            }
        }
    }
}

/// An APP1 segment with `tiff` as its EXIF; None if it is too long.
fn push_app1(out: &mut Vec<u8>, tiff: &[u8]) -> Option<()> {
    let len = u16::try_from(2 + EXIF_HEADER.len() + tiff.len()).ok()?;
    out.extend([0xff, 0xe1]);
    out.extend(len.to_be_bytes());
    out.extend(EXIF_HEADER);
    out.extend(tiff);
    Some(())
}

/// The orientation in the JPEG's XMP, if it has one, set to `value` (one
/// digit for another, so nothing moves). Programs that read XMP first
/// would otherwise turn the image back.
fn set_xmp_orientation(jpeg: &mut [u8], value: u8) {
    let Some(segments) = jpeg_segments(jpeg) else { return };
    for (code, _, p, e) in segments {
        if code != 0xe1 || !jpeg[p..e].starts_with(XMP_HEADER) {
            continue;
        }
        let xmp = &mut jpeg[p..e];
        for pattern in [&b"tiff:Orientation=\""[..], b"<tiff:Orientation>"] {
            let mut from = 0;
            while let Some(at) = xmp[from..].windows(pattern.len()).position(|w| w == pattern) {
                let digit = from + at + pattern.len();
                if xmp.get(digit).is_some_and(u8::is_ascii_digit) && !xmp.get(digit + 1).is_some_and(u8::is_ascii_digit) {
                    xmp[digit] = b'0' + value;
                }
                from = digit;
            }
        }
    }
}

/// Decode `bytes` (from `job.src`), mirror, turn and crop it, and encode
/// it as `format`.
fn encode_anew(job: &Job, bytes: &[u8], format: Format) -> Result<Vec<u8>, String> {
    if image::guess_format(bytes).is_ok_and(|f| crate::anim::is_animated(bytes, f)) || (crate::jxl::is_jxl(bytes) && crate::jxl::is_animated(bytes)) {
        return Err(tr!("Animated images cannot be edited", "Анимированные изображения не редактируются").into());
    }
    let Decoded { img, icc, exif } = decode(&job.src, bytes, job.page)?;
    let img = transform(job, img)?;
    // The thumbnail shows the old pixels: it goes whatever is removed.
    let remove = job.remove | Kinds::of(Kind::Embedded);
    let exif = exif
        .filter(|_| !remove.contains(Kinds::TEXT))
        .and_then(|e| crate::exif::without(&e, remove))
        .and_then(|e| crate::exif::for_new_pixels(&e, img.width(), img.height()));
    let icc = icc.filter(|_| !job.remove.has(Kind::Profile));
    encode(&img, format, icc, exif, job.quality.unwrap_or_else(quality)).map_err(|e| e.to_string())
}

/// The EXIF and ICC profile `decode` would give with `src`'s pixels (from
/// `bytes`), read without decoding them.
pub(crate) fn source_metadata(src: &Path, bytes: &[u8]) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    if crate::svg::is_svg(src, bytes) {
        return (None, None);
    }
    if crate::jxl::is_jxl(bytes) {
        return crate::jxl::metadata(Cursor::new(bytes));
    }
    if crate::psd::is_psd(bytes) {
        return crate::psd::metadata(Cursor::new(bytes));
    }
    if !crate::wic::takes(src)
        && let Ok(mut reader) = ImageReader::new(Cursor::new(bytes)).with_guessed_format()
    {
        if reader.format().is_none()
            && let Ok(format) = ImageFormat::from_path(src)
        {
            reader.set_format(format);
        }
        if let Ok(mut decoder) = reader.into_decoder() {
            let icc = image::ImageDecoder::icc_profile(&mut decoder).ok().flatten();
            let exif = image::ImageDecoder::exif_metadata(&mut decoder).ok().flatten();
            return (exif, icc);
        }
    }
    let icc = if crate::heif::takes(src) { crate::heif::metadata(src).and_then(|(_, icc)| icc) } else { None };
    (None, icc)
}

/// `job.src` decoded, mirrored, turned and cropped: what would be saved,
/// without its metadata (Copy Image). An animation gives its first frame.
pub fn render(job: &Job) -> Result<DynamicImage, String> {
    let bytes = crate::archive::read(&job.src).map_err(|e| e.to_string())?;
    transform(job, decode(&job.src, &bytes, job.page)?.img)
}

/// `render`'s image as a PNG with the ICC profile of `job.src`, quickly
/// compressed: a file for Windows to show or print (the wallpaper, Print).
pub fn render_png(job: &Job) -> Result<Vec<u8>, String> {
    use image::codecs::png::{CompressionType, FilterType, PngEncoder};
    let bytes = crate::archive::read(&job.src).map_err(|e| e.to_string())?;
    let Decoded { img, icc, .. } = decode(&job.src, &bytes, job.page)?;
    let img = transform(job, img)?;
    let mut out = Vec::new();
    let mut encoder = PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Adaptive);
    if let Some(icc) = icc {
        let _ = encoder.set_icc_profile(icc);
    }
    img.write_with_encoder(encoder).map_err(|e| e.to_string())?;
    Ok(out)
}

/// `img`, decoded upright from `job.src`, mirrored, turned, cropped,
/// marked and shrunk.
fn transform(job: &Job, img: DynamicImage) -> Result<DynamicImage, String> {
    let exact = matches!(job.resize, Some(Resize::To(_)));
    if (job.crop.is_some() || !job.marks.is_empty() || exact) && [img.width(), img.height()] != job.size {
        return Err(tr!("The file has changed on disk; open it again", "Файл изменился на диске; откройте его заново").into());
    }
    let img = if job.flip { img.fliph() } else { img };
    let img = match job.turns % 4 {
        1 => img.rotate90(),
        2 => img.rotate180(),
        3 => img.rotate270(),
        _ => img,
    };
    let img = match job.crop {
        Some([x, y, w, h]) if x + w <= img.width() && y + h <= img.height() && w > 0 && h > 0 => img.crop_imm(x, y, w, h),
        Some(_) => return Err(tr!("the crop is outside the image", "рамка выходит за изображение").into()),
        None => img,
    };
    let img = crate::annotate::draw(img, &job.marks)?;
    Ok(match job.resize {
        Some(resize) => {
            let size = resize.of(img.width(), img.height());
            resized(img, size)
        }
        None => img,
    })
}

/// `img` shrunk to `size` (Lanczos 3, in its own colour space); with alpha,
/// premultiplied for it, so that the colour of transparent pixels does not
/// bleed into their neighbours, and kept in its own type. Never enlarged.
fn resized(img: DynamicImage, [w, h]: [u32; 2]) -> DynamicImage {
    use image::imageops::FilterType;
    if w == 0 || h == 0 || w > img.width() || h > img.height() || [w, h] == [img.width(), img.height()] {
        return img;
    }
    if !img.color().has_alpha() {
        return img.resize_exact(w, h, FilterType::Lanczos3);
    }
    let colour = img.color();
    if colour.bytes_per_pixel() / colour.channel_count() > 1 {
        // Deeper than 8 bits: in floats, back to its own type.
        let mut rgba = img.into_rgba32f();
        for p in rgba.pixels_mut() {
            let a = p[3];
            p[0] *= a;
            p[1] *= a;
            p[2] *= a;
        }
        let mut out = image::imageops::resize(&rgba, w, h, FilterType::Lanczos3);
        for p in out.pixels_mut() {
            let a = p[3].clamp(0.0, 1.0);
            p[3] = a;
            for c in &mut p.0[..3] {
                *c = if a > 0.0 { (*c / a).clamp(0.0, 1.0) } else { 0.0 };
            }
        }
        let out = DynamicImage::ImageRgba32F(out);
        return match colour {
            image::ColorType::La16 => DynamicImage::ImageLumaA16(out.to_luma_alpha16()),
            image::ColorType::Rgba16 => DynamicImage::ImageRgba16(out.to_rgba16()),
            _ => out,
        };
    }
    let (sw, sh) = (img.width(), img.height());
    let mut data = img.into_rgba8().into_raw();
    crate::annotate::premultiply(&mut data);
    let rgba = image::RgbaImage::from_raw(sw, sh, data).expect("its own size");
    let mut data = image::imageops::resize(&rgba, w, h, FilterType::Lanczos3).into_raw();
    crate::svg::unpremultiply(&mut data);
    let out = DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, data).expect("the size asked for"));
    // Grey stays grey.
    if colour == image::ColorType::La8 { DynamicImage::ImageLumaA8(out.to_luma_alpha8()) } else { out }
}

/// An image decoded upright, with the metadata carried into the new file.
pub(crate) struct Decoded {
    pub img: DynamicImage,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
}

/// Page `page` of `src` (`pages`; 0 for any other file) decoded upright,
/// with its ICC profile and EXIF data: by the `image` crate, or by
/// Windows' codecs (no metadata then).
pub(crate) fn decode(src: &Path, bytes: &[u8], page: usize) -> Result<Decoded, String> {
    // A page, or an icon's image as the viewer chose it (the largest).
    if page > 0 || crate::pages::ico_pages(bytes).is_some() {
        let (img, _, icc) = crate::loader::read(src, page)?;
        return Ok(Decoded { img, icc, exif: None });
    }
    // A drawing at its size (`svg`), which the crop refers to.
    if crate::svg::is_svg(src, bytes) {
        let svg = crate::svg::Svg::parse(src, bytes, true)?;
        let mut rgba = svg.render(svg.width, svg.height)?;
        crate::svg::unpremultiply(&mut rgba);
        let img = image::RgbaImage::from_raw(svg.width, svg.height, rgba).ok_or("bad image size")?;
        return Ok(Decoded { img: DynamicImage::ImageRgba8(img), icc: None, exif: None });
    }
    // Upright already, in the colours of `icc` (XYB is decoded to sRGB);
    // 8 bits a channel, even from a file of more.
    if crate::jxl::is_jxl(bytes) {
        let jxl = crate::jxl::decode(bytes, false)?;
        let img = image::RgbaImage::from_raw(jxl.width, jxl.height, jxl.pixels).ok_or("bad image size")?;
        let exif = crate::jxl::exif(&mut Cursor::new(bytes));
        return Ok(Decoded { img: DynamicImage::ImageRgba8(img), icc: jxl.icc, exif });
    }
    // The composite, in the colours of an RGB document's profile.
    if crate::psd::is_psd(bytes) {
        let psd = crate::psd::decode(Cursor::new(bytes))?;
        let img = image::RgbaImage::from_raw(psd.width, psd.height, psd.pixels).ok_or("bad image size")?;
        let exif = crate::psd::metadata(Cursor::new(bytes)).0;
        return Ok(Decoded { img: DynamicImage::ImageRgba8(img), icc: psd.icc, exif });
    }
    let first = match (!crate::wic::takes(src)).then(|| decode_image(src, bytes)) {
        Some(Ok(decoded)) => return Ok(decoded),
        Some(Err(e)) => Some(e),
        None => None,
    };
    let (img, _) = crate::loader::read_wic(src, false).map_err(|e| first.unwrap_or(e))?;
    // libheif gives the profile (an iPhone's Display P3); Windows' codecs
    // are not asked for one.
    let icc = if crate::heif::takes(src) { crate::heif::metadata(src).and_then(|(_, icc)| icc) } else { None };
    Ok(Decoded { img, icc, exif: None })
}

fn decode_image(src: &Path, bytes: &[u8]) -> Result<Decoded, String> {
    let mut reader = ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string())?;
    if reader.format().is_none()
        && let Ok(format) = ImageFormat::from_path(src)
    {
        reader.set_format(format);
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(crate::loader::MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let icc = image::ImageDecoder::icc_profile(&mut decoder).ok().flatten();
    let exif = image::ImageDecoder::exif_metadata(&mut decoder).ok().flatten();
    let orientation = image::ImageDecoder::orientation(&mut decoder).unwrap_or(Orientation::NoTransforms);
    let mut img = DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    img.apply_orientation(orientation);
    Ok(Decoded { img, icc, exif })
}

/// `img` in `format`, with `icc` and `exif` where the format holds them.
fn encode(img: &DynamicImage, format: Format, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>, quality: u8) -> image::ImageResult<Vec<u8>> {
    use image::codecs::{bmp::BmpEncoder, jpeg::JpegEncoder, png::PngEncoder, tiff::TiffEncoder, webp::WebPEncoder};
    fn metadata(encoder: &mut impl ImageEncoder, icc: Option<Vec<u8>>, exif: Option<Vec<u8>>) {
        // Formats without a place for them refuse; the pixels still count.
        if let Some(icc) = icc {
            let _ = encoder.set_icc_profile(icc);
        }
        if let Some(exif) = exif {
            let _ = encoder.set_exif_metadata(exif);
        }
    }
    let mut out = Cursor::new(Vec::new());
    match format {
        Format::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100));
            metadata(&mut encoder, icc, exif);
            on_white(img).write_with_encoder(encoder)?;
        }
        Format::Png => {
            let mut encoder = PngEncoder::new(&mut out);
            metadata(&mut encoder, icc, exif);
            img.write_with_encoder(encoder)?;
        }
        Format::WebP => {
            let mut encoder = WebPEncoder::new_lossless(&mut out);
            metadata(&mut encoder, icc, exif);
            eight_bit(img).write_with_encoder(encoder)?;
        }
        Format::Tiff => {
            let mut encoder = TiffEncoder::new(&mut out);
            metadata(&mut encoder, icc, None);
            img.write_with_encoder(encoder)?;
        }
        Format::Bmp => {
            let mut encoder = BmpEncoder::new(&mut out);
            metadata(&mut encoder, icc, None);
            eight_bit(img).write_with_encoder(encoder)?;
        }
    }
    Ok(out.into_inner())
}

/// `img` laid on white where it is transparent, for JPEG, which has no
/// alpha: the encoder drops it, and the transparent pixels came out in
/// whatever colour they held (black for a drawing, most of it).
pub(crate) fn on_white(img: &DynamicImage) -> std::borrow::Cow<'_, DynamicImage> {
    if !img.color().has_alpha() {
        return std::borrow::Cow::Borrowed(img);
    }
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for p in rgba.as_raw().as_chunks::<4>().0 {
        let a = u32::from(p[3]);
        rgb.extend(p[..3].iter().map(|&c| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8));
    }
    match image::RgbImage::from_raw(width, height, rgb) {
        Some(rgb) => std::borrow::Cow::Owned(DynamicImage::ImageRgb8(rgb)),
        None => std::borrow::Cow::Borrowed(img),
    }
}

/// `img` with 8 bits per channel, as WebP and BMP take it.
pub(crate) fn eight_bit(img: &DynamicImage) -> std::borrow::Cow<'_, DynamicImage> {
    use image::ColorType::*;
    use std::borrow::Cow;
    match img.color() {
        L8 | La8 | Rgb8 | Rgba8 => Cow::Borrowed(img),
        L16 => Cow::Owned(img.to_luma8().into()),
        La16 => Cow::Owned(img.to_luma_alpha8().into()),
        c if c.has_alpha() => Cow::Owned(img.to_rgba8().into()),
        _ => Cow::Owned(img.to_rgb8().into()),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("qview_edit_{name}_{}", std::process::id()));
        // Left by a run that failed, whose process had the same number.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// The names in `dir`, sorted, once there are `count` of them, or what
    /// is there after 2 s. A file deleted while another program has it
    /// open (an antivirus scanning the file just written) stays listed
    /// until that program lets it go: a test saw one more file now and
    /// then, gone by the time the folder was looked at.
    pub(crate) fn names_settled(dir: &Path, count: usize) -> Vec<String> {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        loop {
            let mut names: Vec<String> =
                std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
            names.sort();
            if names.len() == count || std::time::Instant::now() > deadline {
                return names;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// A 3x2 image whose every pixel differs, so that any turn or flip
    /// shows.
    fn asymmetric() -> DynamicImage {
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(3, 2, |x, y| image::Rgb([x as u8 * 50, y as u8 * 100, 7])))
    }

    #[test]
    fn turning_composes_with_every_orientation() {
        for o in 1..=8u8 {
            for turns in 0..4u8 {
                for flip in [false, true] {
                    let mut expected = asymmetric();
                    expected.apply_orientation(Orientation::from_exif(o).unwrap());
                    if flip {
                        expected = expected.fliph();
                    }
                    for _ in 0..turns {
                        expected = expected.rotate90();
                    }
                    let mut got = asymmetric();
                    got.apply_orientation(Orientation::from_exif(turned_orientation(o, turns, flip)).unwrap());
                    assert_eq!(got, expected, "orientation {o}, {turns} turns, flip {flip}");
                }
            }
        }
    }

    /// Transparent pixels come out white in a JPEG, half-transparent ones
    /// between their colour and white.
    #[test]
    fn jpeg_lays_transparency_on_white() {
        let img = DynamicImage::ImageRgba8(image::RgbaImage::from_fn(16, 16, |x, _| match x / 8 {
            0 => image::Rgba([0, 0, 0, 0]),
            _ => image::Rgba([0, 0, 0, 128]),
        }));
        let bytes = encode(&img, Format::Jpeg, None, None, JPEG_QUALITY).unwrap();
        let back = image::load_from_memory(&bytes).unwrap().to_rgb8();
        let grey = |x: u32| back.get_pixel(x, 8).0;
        assert!(grey(3).iter().all(|&c| c >= 250), "{:?}", grey(3));
        assert!(grey(12).iter().all(|&c| c.abs_diff(127) <= 4), "{:?}", grey(12));
    }

    fn jpeg(w: u32, h: u32) -> Vec<u8> {
        let mut out = Vec::new();
        DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, _| image::Rgb([(x * 30) as u8, 90, 200])))
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Jpeg)
            .unwrap();
        out
    }

    fn decoded(bytes: &[u8]) -> DynamicImage {
        decode_image(Path::new("x.jpg"), bytes).unwrap().img
    }

    #[test]
    fn a_turned_jpeg_keeps_its_image_data() {
        let plain = jpeg(40, 10);
        // Without EXIF: one is added.
        let turned = turn_jpeg(&plain, 1, false).unwrap();
        assert_eq!((decoded(&turned).width(), decoded(&turned).height()), (10, 40));
        let scan = |b: &[u8]| b[b.windows(2).position(|w| w == [0xff, 0xda]).unwrap()..].to_vec();
        assert_eq!(scan(&turned), scan(&plain));
        // With EXIF: changed in place; three more turns are a whole one.
        let back = turn_jpeg(&turned, 3, false).unwrap();
        assert_eq!(back.len(), turned.len());
        assert_eq!(decoded(&back).to_rgb8(), decoded(&plain).to_rgb8());
        let segments = jpeg_segments(&back).unwrap();
        assert_eq!(segments.iter().filter(|s| s.0 == 0xe1).count(), 1);
        // Fill bytes before the EXIF's marker: still found, not doubled.
        let at = turned.windows(2).position(|w| w == [0xff, 0xe1]).unwrap();
        let mut filled = turned[..at].to_vec();
        filled.extend([0xff, 0xff]);
        filled.extend(&turned[at + 1..]);
        let back = turn_jpeg(&filled, 3, false).unwrap();
        assert_eq!(jpeg_segments(&back).unwrap().iter().filter(|s| s.0 == 0xe1).count(), 1);
        assert_eq!(decoded(&back).to_rgb8(), decoded(&plain).to_rgb8());
    }

    #[test]
    fn xmp_orientation_follows() {
        let plain = jpeg(8, 8);
        let xmp = b"<x:xmpmeta><rdf:Description tiff:Orientation=\"1\"/><tiff:Orientation>1</tiff:Orientation></x:xmpmeta>";
        let mut payload = XMP_HEADER.to_vec();
        payload.extend(xmp);
        let mut with_xmp = plain[..2].to_vec();
        with_xmp.extend([0xff, 0xe1]);
        with_xmp.extend(((payload.len() + 2) as u16).to_be_bytes());
        with_xmp.extend(&payload);
        with_xmp.extend(&plain[2..]);
        let turned = turn_jpeg(&with_xmp, 3, false).unwrap();
        let text = String::from_utf8_lossy(&turned);
        assert!(text.contains("tiff:Orientation=\"8\""), "{text}");
        assert!(text.contains("<tiff:Orientation>8<"), "{text}");
    }

    #[test]
    fn webp_kinds() {
        let mut lossless = Vec::new();
        asymmetric().write_to(&mut Cursor::new(&mut lossless), ImageFormat::WebP).unwrap();
        assert!(webp_lossless(&lossless));
        let mut lossy = b"RIFF\0\0\0\0WEBPVP8 \x04\0\0\0abcd".to_vec();
        assert!(!webp_lossless(&lossy));
        lossy[12..16].copy_from_slice(b"XXXX");
        assert!(!webp_lossless(&lossy));
        assert!(!webp_lossless(b"RIFF"));
    }

    #[test]
    fn suggested_names() {
        let free = |_: &str| false;
        let name = |path: &str, ext, suffix, taken: &[&str]| {
            suggested_name(Path::new(path), ext, suffix, |n| taken.contains(&n))
        };
        assert_eq!(suggested_name(Path::new("C:/p/photo.jpg"), "jpg", "_crop", free), "photo_crop.jpg");
        assert_eq!(name("photo.png", "png", "_rotate", &[]), "photo_rotate.png");
        // Taken: numbered.
        assert_eq!(name("photo.jpg", "jpg", "_crop", &["photo_crop.jpg", "photo_crop_2.jpg"]), "photo_crop_3.jpg");
        // A copy cropped again: no second suffix.
        assert_eq!(name("photo_crop.jpg", "jpg", "_crop", &["photo_crop.jpg"]), "photo_crop_2.jpg");
        assert_eq!(name("photo_crop_2.jpg", "jpg", "_crop", &["photo_crop.jpg", "photo_crop_2.jpg"]), "photo_crop_3.jpg");
        // A number that is not a copy's stays.
        assert_eq!(name("img_2024.jpg", "jpg", "_crop", &[]), "img_2024_crop.jpg");
        // Rotated after cropping is another edit.
        assert_eq!(name("photo_crop.jpg", "jpg", "_rotate", &[]), "photo_crop_rotate.jpg");
        // Only converted: the name as it is, unless taken.
        assert_eq!(name("photo.heic", "jpg", "", &[]), "photo.jpg");
        assert_eq!(name("photo.jpg", "jpg", "", &["photo.jpg"]), "photo_2.jpg");
    }

    #[test]
    fn formats_by_extension() {
        assert_eq!(Format::of(Path::new("a.JPG")), Some(Format::Jpeg));
        assert_eq!(Format::of(Path::new("a.tif")), Some(Format::Tiff));
        assert_eq!(Format::of(Path::new("a.heic")), None);
        assert_eq!(Format::of(Path::new("a")), None);
    }

    #[test]
    fn saves_turned_and_cropped_and_restores() {
        let dir = temp_dir("save");
        let src = dir.join("a.png");
        asymmetric().save(&src).unwrap();
        let original = std::fs::read(&src).unwrap();
        // Turned right the image is 2x3; its middle row.
        let job = Job { src: src.clone(), page: 0, dst: src.clone(), size: [3, 2], turns: 1, flip: false, crop: Some([0, 1, 2, 1]), marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        let saved = save(&job).unwrap();
        assert!(!saved.lossless);
        let expected = asymmetric().rotate90().crop_imm(0, 1, 2, 1);
        assert_eq!(image::open(&src).unwrap().to_rgb8(), expected.to_rgb8());
        // No temporary file is left behind.
        assert_eq!(names_settled(&dir, 1), ["a.png"]);
        let before = saved.before.unwrap();
        assert_eq!(before.bytes, original);
        restore(&src, &before).unwrap();
        assert_eq!(std::fs::read(&src).unwrap(), original);

        // Into a new file, as JPEG: the turn is in the pixels.
        let dst = dir.join("b.jpg");
        let job = Job { src: src.clone(), page: 0, dst: dst.clone(), size: [3, 2], turns: 2, flip: false, crop: None, marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        let saved = save(&job).unwrap();
        assert!(saved.before.is_none());
        assert_eq!((image::open(&dst).unwrap().width(), image::open(&dst).unwrap().height()), (3, 2));

        // A JPEG only turned stays as it was but for its orientation.
        let job = Job { src: dst.clone(), page: 0, dst: dst.clone(), size: [3, 2], turns: 1, flip: false, crop: None, marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        assert!(save(&job).unwrap().lossless);
        assert_eq!(decoded(&std::fs::read(&dst).unwrap()).width(), 2);
        // Mirrored too.
        let before = decoded(&std::fs::read(&dst).unwrap());
        let job = Job { flip: true, turns: 0, ..job };
        assert!(save(&job).unwrap().lossless);
        assert_eq!(decoded(&std::fs::read(&dst).unwrap()), before.fliph());

        // Mirrored and turned anew: as the view shows it.
        let job = Job { src: src.clone(), page: 0, dst: dir.join("m.png"), size: [3, 2], turns: 1, flip: true, crop: None, marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        save(&job).unwrap();
        let expected = asymmetric().fliph().rotate90();
        assert_eq!(image::open(dir.join("m.png")).unwrap().to_rgb8(), expected.to_rgb8());
        std::fs::remove_file(dir.join("m.png")).unwrap();

        // A file changed since the crop was chosen is not cropped.
        let job = Job { src: src.clone(), page: 0, dst: src.clone(), size: [30, 20], turns: 0, flip: false, crop: Some([0, 0, 1, 1]), marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        assert!(save(&job).is_err());
        assert!(save(&Job { dst: dir.join("c.gif"), ..job }).is_err());
        // Without a crop the size is not needed (the gallery has none).
        let job = Job { src: src.clone(), page: 0, dst: dir.join("d.bmp"), size: [0, 0], turns: 0, flip: false, crop: None, marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        assert!(save(&job).is_ok());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn exif_is_carried_with_the_orientation_reset() {
        let dir = temp_dir("exif");
        let src = dir.join("a.jpg");
        std::fs::write(&src, turn_jpeg(&jpeg(40, 10), 1, false).unwrap()).unwrap();
        // Upright it is 10x40; its top half.
        let job = Job { src: src.clone(), page: 0, dst: src.clone(), size: [10, 40], turns: 0, flip: false, crop: Some([0, 0, 10, 20]), marks: Vec::new(), resize: None, quality: None, remove: Kinds::NONE };
        save(&job).unwrap();
        let bytes = std::fs::read(&src).unwrap();
        let img = decoded(&bytes);
        assert_eq!((img.width(), img.height()), (10, 20));
        let (_, _, p, e) = jpeg_segments(&bytes).unwrap().into_iter().find(|s| s.0 == 0xe1).expect("EXIF kept");
        assert_eq!(crate::exif::orientation(&bytes[p + EXIF_HEADER.len()..e]), Some(1));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Without metadata: a JPEG only turned keeps its pixels and gets an
    /// EXIF of the orientation alone (none when upright), its XMP and
    /// comment gone; one cropped is encoded anew with no EXIF at all.
    #[test]
    fn saving_without_metadata() {
        let dir = temp_dir("strip");
        let src = dir.join("a.jpg");
        // Orientation 6 (a quarter turn), an XMP segment and a comment.
        let mut turned = turn_jpeg(&jpeg(40, 10), 1, false).unwrap();
        let at = jpeg_segments(&turned).unwrap().iter().find(|s| s.0 == 0xe1).unwrap().3;
        let xmp: Vec<u8> = XMP_HEADER.iter().copied().chain(*b"<x:xmpmeta/>").collect();
        let mut extra = vec![0xff, 0xe1];
        extra.extend(((xmp.len() + 2) as u16).to_be_bytes());
        extra.extend(&xmp);
        extra.extend([0xff, 0xfe, 0, 7, b'h', b'e', b'l', b'l', b'o']);
        // An MPF segment and the image it points to after the end.
        extra.extend([0xff, 0xe2, 0, 8, b'M', b'P', b'F', 0, 1, 2]);
        turned.splice(at..at, extra);
        let end = turned.len();
        turned.extend(turn_jpeg(&jpeg(4, 4), 1, false).unwrap());
        std::fs::write(&src, &turned).unwrap();
        let strip = |dst: PathBuf, turns: u8, crop: Option<[u32; 4]>| Job {
            src: src.clone(),
            page: 0,
            dst,
            size: [10, 40],
            turns,
            flip: false,
            crop,
            marks: Vec::new(),
            resize: None,
            quality: None,
            remove: Kinds::DEFAULT,
        };
        let kinds = |bytes: &[u8]| -> Vec<u8> { jpeg_segments(bytes).unwrap().iter().map(|s| s.0).collect() };

        // Still a quarter turn: an EXIF of the orientation alone, after JFIF.
        let dst = dir.join("b.jpg");
        assert!(save(&strip(dst.clone(), 0, None)).unwrap().lossless);
        let bytes = std::fs::read(&dst).unwrap();
        let segments = jpeg_segments(&bytes).unwrap();
        let app1: Vec<_> = segments.iter().filter(|s| s.0 == 0xe1).collect();
        assert_eq!(app1.len(), 1);
        let (_, _, p, e) = *app1[0];
        assert_eq!(&bytes[p + EXIF_HEADER.len()..e], crate::exif::minimal(6));
        assert!(!kinds(&bytes).contains(&0xfe) && !kinds(&bytes).contains(&0xe2));
        assert_eq!(jpeg_end(&turned, jpeg_segments(&turned).unwrap().last().unwrap().3), Some(end));
        assert!(bytes.ends_with(&[0xff, 0xd9]) && bytes.windows(4).filter(|w| *w == b"Exif").count() == 1, "the appended image is gone");
        assert_eq!(segments[0].0, 0xe0);
        assert_eq!(decoded(&bytes).to_rgb8(), decoded(&turned).to_rgb8());

        // Turned back upright: no EXIF at all.
        let dst = dir.join("c.jpg");
        assert!(save(&strip(dst.clone(), 3, None)).unwrap().lossless);
        let bytes = std::fs::read(&dst).unwrap();
        assert!(!kinds(&bytes).contains(&0xe1), "{:x?}", kinds(&bytes));

        // Cropped: encoded anew, nothing carried over.
        let dst = dir.join("d.jpg");
        assert!(!save(&strip(dst.clone(), 0, Some([0, 0, 10, 20]))).unwrap().lossless);
        let bytes = std::fs::read(&dst).unwrap();
        assert!(!kinds(&bytes).contains(&0xe1));
        assert_eq!((decoded(&bytes).width(), decoded(&bytes).height()), (10, 20));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Kinds removed one by one: a JPEG saved over in place keeps its
    /// pixels and the other kinds; formats encoded anew carry the EXIF
    /// without them; what is written is checked.
    #[test]
    fn removing_kinds_of_metadata() {
        use crate::metadata::tests::{exif_payload, jpeg_with, segment};
        let dir = temp_dir("kinds");
        let location = Kinds::of(Kind::Location);
        let src = dir.join("a.jpg");
        let original = jpeg_with(&[segment(0xe1, &exif_payload(false))]);
        std::fs::write(&src, &original).unwrap();
        let job = Job { src: src.clone(), page: 0, dst: src.clone(), size: [0, 0], turns: 0, flip: false, crop: None, marks: Vec::new(), resize: None, quality: None, remove: location };
        let saved = save(&job).unwrap();
        assert!(saved.lossless);
        assert_eq!(saved.before.unwrap().bytes, original);
        let bytes = std::fs::read(&src).unwrap();
        let found = crate::metadata::found(&src, &bytes);
        assert!(!found.has(Kind::Location) && found.has(Kind::Date) && found.has(Kind::Camera), "{found:?}");
        assert_eq!(decoded(&bytes).to_rgb8(), decoded(&original).to_rgb8());

        // A PNG with the same EXIF, into PNG, WebP and TIFF.
        let png = dir.join("b.png");
        let tiff = exif_payload(true)[EXIF_HEADER.len()..].to_vec();
        std::fs::write(&png, encode(&asymmetric(), Format::Png, None, Some(tiff), JPEG_QUALITY).unwrap()).unwrap();
        assert!(crate::metadata::found(&png, &std::fs::read(&png).unwrap()).has(Kind::Location));
        for name in ["c.png", "c.webp", "c.tiff"] {
            let dst = dir.join(name);
            let job = Job { src: png.clone(), page: 0, dst: dst.clone(), remove: location, ..job.clone() };
            save(&job).unwrap();
            let found = crate::metadata::found(&dst, &std::fs::read(&dst).unwrap());
            assert!(!found.has(Kind::Location), "{name}: {found:?}");
            if name != "c.tiff" {
                assert!(found.has(Kind::Date), "{name}: {found:?}");
            }
            let job = Job { remove: Kinds::DEFAULT, ..job };
            save(&job).unwrap();
            assert_eq!(crate::metadata::found(&dst, &std::fs::read(&dst).unwrap()), Kinds::NONE, "{name}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Shrinking keeps the kind of image and the colour of what is opaque
    /// beside what is transparent; it never enlarges. A JPEG given a
    /// quality is encoded anew, smaller at a lower one.
    #[test]
    fn saving_shrinks_and_takes_a_quality() {
        let mut rgba = image::RgbaImage::from_pixel(40, 20, image::Rgba([0, 0, 0, 0]));
        for y in 0..20 {
            for x in 0..20 {
                rgba.put_pixel(x, y, image::Rgba([200, 30, 30, 255]));
            }
        }
        let small = resized(DynamicImage::ImageRgba8(rgba.clone()), [20, 10]);
        assert_eq!((small.width(), small.height()), (20, 10));
        // The edge between red and transparent stays red, not darkened.
        let edge = small.to_rgba8().get_pixel(10, 5).0;
        assert!(edge[3] > 0 && edge[3] < 255 && edge[0] > 190, "{edge:?}");
        assert_eq!(resized(DynamicImage::ImageRgba8(rgba.clone()), [80, 40]).width(), 40);
        let rgb = resized(DynamicImage::ImageRgb8(DynamicImage::ImageRgba8(rgba.clone()).to_rgb8()), [10, 5]);
        assert_eq!((rgb.width(), rgb.height(), rgb.color().has_alpha()), (10, 5, false));
        // Deeper or grey with alpha: kept so.
        let deep = DynamicImage::ImageRgba8(rgba.clone());
        let deep = resized(DynamicImage::ImageRgba16(deep.to_rgba16()), [20, 10]);
        assert_eq!(deep.color(), image::ColorType::Rgba16);
        assert!(deep.to_rgba8().get_pixel(10, 5).0[0] > 190);
        let grey = resized(DynamicImage::ImageLumaA8(DynamicImage::ImageRgba8(rgba.clone()).to_luma_alpha8()), [20, 10]);
        assert_eq!(grey.color(), image::ColorType::La8);

        let dir = temp_dir("resize");
        let src = dir.join("a.jpg");
        std::fs::write(&src, jpeg(64, 48)).unwrap();
        let job = Job { src: src.clone(), page: 0, dst: dir.join("b.jpg"), size: [64, 48], turns: 0, flip: false, crop: None, marks: Vec::new(), resize: Some(Resize::To([32, 24])), quality: None, remove: Kinds::NONE };
        let saved = save(&job).unwrap();
        assert!(!saved.lossless);
        let img = decoded(&std::fs::read(dir.join("b.jpg")).unwrap());
        assert_eq!((img.width(), img.height()), (32, 24));
        // Only turned, but with a quality: encoded anew.
        let low = Job { dst: dir.join("c.jpg"), resize: None, quality: Some(20), turns: 1, ..job.clone() };
        assert!(!save(&low).unwrap().lossless);
        let high = Job { dst: dir.join("d.jpg"), quality: Some(98), ..low.clone() };
        save(&high).unwrap();
        let size = |n: &str| std::fs::metadata(dir.join(n)).unwrap().len();
        assert!(size("c.jpg") < size("d.jpg"), "{} {}", size("c.jpg"), size("d.jpg"));
        // As Save With Options for several gives them: no size chosen on.
        let batch = |name: &str, resize: Resize| {
            let job = Job { dst: dir.join(name), size: [0, 0], resize: Some(resize), ..job.clone() };
            save(&job).unwrap();
            let img = image::open(dir.join(name)).unwrap();
            (img.width(), img.height())
        };
        assert_eq!(batch("e.png", Resize::LongSide(16)), (16, 12));
        assert_eq!(batch("f.jpg", Resize::Percent(25.0)), (16, 12));
        assert_eq!(batch("g.jpg", Resize::LongSide(100)), (64, 48));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Shrinking a 24 MP photo-sized image to some sizes, timed.
    #[test]
    #[ignore]
    fn resize_timings() {
        let (w, h) = (6000u32, 4000u32);
        let img = DynamicImage::ImageRgb8(image::RgbImage::from_fn(w, h, |x, y| {
            image::Rgb([(x * 255 / w) as u8, (y * 255 / h) as u8, ((x ^ y) & 0xff) as u8])
        }));
        for (name, size) in [("75%", [4500, 3000]), ("50%", [3000, 2000]), ("1920", [1920, 1280]), ("10%", [600, 400])] {
            let t = std::time::Instant::now();
            let out = resized(img.clone(), size);
            println!("{w}x{h} to {name} ({}x{}): {:.0} ms", out.width(), out.height(), t.elapsed().as_secs_f64() * 1e3);
        }
    }
}
