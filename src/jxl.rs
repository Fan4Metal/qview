//! JPEG XL through jxl-rs (the `jxl` crate: the decoder of Chrome and
//! Firefox, pure Rust, BSD-3-Clause).
//!
//! Chosen against jxl-oxide by measuring both on a 24 MP photo (see
//! `doc/PERFORMANCE.md`): on 8 threads jxl-rs decodes a lossy file in
//! ~80 ms and a recompressed JPEG in ~67, as libjxl does, jxl-oxide in 580
//! and 1080. It gives the pixels in the order and the alpha the viewer
//! wants (premultiplied BGRA), runs on threads it is handed
//! ([`Threads`]), and gives the colour profile as ICC, which `colour`
//! takes as it is.
//!
//! Only the first frame of an animation is shown; boxes compressed with
//! Brotli (`brob`) are not read, so EXIF kept in one is not found.

use std::io::{BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::Path;

use jxl::api::{
    AlphaMode, Event, ExtraChannel, JxlColorType, JxlDataFormat, JxlDecoder, JxlDecoderOptions, JxlOutputBuffer,
    JxlParallelRunner, JxlParallelRunnerFun, JxlPixelFormat,
};

/// A bare codestream starts so.
const CODESTREAM: [u8; 2] = [0xff, 0x0a];
/// A file of boxes (ISO BMFF) starts with this signature box.
const CONTAINER: [u8; 12] = [0, 0, 0, 0x0c, b'J', b'X', b'L', b' ', 0x0d, 0x0a, 0x87, 0x0a];

/// Samples (pixels times channels) of the largest image decoded: 16384 x
/// 16384 with alpha; a corrupt header claiming more does not take the
/// machine's memory.
const MAX_SAMPLES: usize = 1 << 30;

/// Threads a frame is decoded on: 8 took 81 ms for a lossy 24 MP photo,
/// 1 took 403.
const MAX_THREADS: usize = 8;

/// Whether the file starting with `head` is a JPEG XL, a bare codestream
/// or a file of boxes.
pub fn is_jxl(head: &[u8]) -> bool {
    head.starts_with(&CODESTREAM) || head.starts_with(&CONTAINER)
}

/// Whether `path` is named as a JPEG XL.
pub fn takes(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("jxl"))
}

/// A frame decoded.
pub struct Image {
    /// Upright: the orientation of the header is applied.
    pub width: u32,
    pub height: u32,
    /// Four bytes a pixel: premultiplied BGRA or straight RGBA, as asked.
    pub pixels: Vec<u8>,
    /// Bits per pixel in the file: 24 for colour without alpha at 8 bits.
    pub bits: u16,
    pub alpha: bool,
    /// The profile of the pixels given: the file's own, or sRGB (or the
    /// file's described colour space) for an image coded in XYB, which
    /// the decoder converts.
    pub icc: Option<Vec<u8>>,
}

/// Decode the first frame of `bytes`, upright: premultiplied BGRA with
/// `bgra`, else straight RGBA.
pub fn decode(bytes: &[u8], bgra: bool) -> Result<Image, String> {
    let mut options = JxlDecoderOptions::default();
    options.alpha_mode = if bgra { AlphaMode::Premultiplied } else { AlphaMode::Unpremultiplied };
    options.sample_limit = Some(MAX_SAMPLES);
    let mut decoder = JxlDecoder::new(options);
    let mut input = bytes;
    let mut threads = Threads(std::thread::available_parallelism().map_or(1, |n| n.get()).min(MAX_THREADS));
    loop {
        match decoder.process(&mut input, None, Some(&mut threads)).map_err(|e| e.to_string())? {
            Event::BasicInfo => break,
            Event::NeedMoreInput { .. } => return Err("the file ends before its header".into()),
            _ => {}
        }
    }
    let info = decoder.basic_info().ok_or("no header")?.clone();
    let (width, height) = info.size;
    let alpha = info.extra_channels.iter().any(|c| c.ec_type == ExtraChannel::Alpha);
    let grey = decoder.embedded_color_profile().is_some_and(|p| p.channels() == 1);
    let color_type = match (grey, alpha, bgra) {
        (true, false, _) => JxlColorType::Grayscale,
        (true, true, _) => JxlColorType::GrayscaleAlpha,
        (false, _, true) => JxlColorType::Bgra,
        (false, _, false) => JxlColorType::Rgba,
    };
    decoder
        .set_pixel_format(JxlPixelFormat {
            color_type,
            color_data_format: Some(JxlDataFormat::U8 { bit_depth: 8 }),
            extra_channel_format: vec![None; info.extra_channels.len()],
        })
        .map_err(|e| e.to_string())?;
    let icc = decoder.output_color_profile().and_then(|p| p.try_as_icc()).map(|icc| icc.into_owned());
    let channels = color_type.samples_per_pixel();
    let row = width.checked_mul(channels).ok_or("the image is too large")?;
    let mut pixels = vec![0u8; row.checked_mul(height).ok_or("the image is too large")?];
    {
        let mut output = JxlOutputBuffer::new(&mut pixels, height, row);
        loop {
            match decoder.process(&mut input, Some(std::slice::from_mut(&mut output)), Some(&mut threads)).map_err(|e| e.to_string())? {
                Event::FrameComplete { .. } | Event::Complete => break,
                Event::NeedMoreInput { .. } => return Err("the file ends before its first frame".into()),
                _ => {}
            }
        }
    }
    let pixels = match channels {
        1 => pixels.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        // Premultiplied or not, grey is the same in all three.
        2 => pixels.as_chunks::<2>().0.iter().flat_map(|&[g, a]| [g, g, g, a]).collect(),
        _ => pixels,
    };
    let colours = if grey { 1 } else { 3 } + alpha as u32;
    Ok(Image {
        width: width as u32,
        height: height as u32,
        pixels,
        bits: (info.bit_depth.bits_per_sample() * colours) as u16,
        alpha,
        icc,
    })
}

/// What the header of a JPEG XL says.
#[derive(Clone, Debug)]
pub struct Header {
    /// As stored, before the orientation.
    pub width: u32,
    pub height: u32,
    /// As EXIF numbers it: 1 is upright, 5 to 8 turn it a quarter.
    pub orientation: u8,
    /// Coded in XYB, the colours of lossy coding.
    pub xyb: bool,
    /// The file's colour profile, made from its description when it has
    /// no ICC profile of its own.
    pub icc: Option<Vec<u8>>,
}

/// The header of the JPEG XL read from `r` (only as much of it as the
/// header takes).
pub fn header<R: Read + Seek>(r: R) -> Option<Header> {
    let mut options = JxlDecoderOptions::default();
    options.adjust_orientation = false;
    let mut decoder = JxlDecoder::new(options);
    let mut input = BufReader::with_capacity(16 * 1024, r);
    input.seek(SeekFrom::Start(0)).ok()?;
    loop {
        match decoder.process(&mut input, None, None).ok()? {
            Event::BasicInfo => break,
            Event::NeedMoreInput { .. } => return None,
            _ => {}
        }
    }
    let info = decoder.basic_info()?;
    let (width, height) = info.size;
    Some(Header {
        width: width as u32,
        height: height as u32,
        orientation: info.orientation as u8,
        xyb: !info.uses_original_profile,
        icc: decoder.embedded_color_profile().and_then(|p| p.try_as_icc()).map(|icc| icc.into_owned()),
    })
}

/// The EXIF (TIFF data) and the ICC profile of the JPEG XL read from `r`.
pub fn metadata<R: Read + Seek>(mut r: R) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let exif = exif(&mut r);
    (exif, header(r).and_then(|h| h.icc))
}

/// The TIFF data of the `Exif` box, after the offset that starts it.
pub fn exif<R: Read + Seek>(r: &mut R) -> Option<Vec<u8>> {
    let data = read_box(r, b"Exif", 64 << 20)?;
    let offset = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
    data.get(4usize.checked_add(offset)?..).filter(|t| !t.is_empty()).map(<[u8]>::to_vec)
}

/// Whether the JPEG XL `bytes` lost something in its coding: coded in
/// XYB, or a JPEG recompressed (which keeps the JPEG's loss).
pub fn lossy(bytes: &[u8]) -> bool {
    header(Cursor::new(bytes)).is_some_and(|h| h.xyb) || find_box(&mut Cursor::new(bytes), b"jbrd").is_some()
}

/// The contents of the first box `kind`, when at most `limit` bytes.
fn read_box<R: Read + Seek>(r: &mut R, kind: &[u8; 4], limit: u64) -> Option<Vec<u8>> {
    let (at, len) = find_box(r, kind)?;
    if len > limit {
        return None;
    }
    let mut data = vec![0; len as usize];
    r.seek(SeekFrom::Start(at)).ok()?;
    r.read_exact(&mut data).ok()?;
    Some(data)
}

/// Where the contents of the first box `kind` start, and their length;
/// None for a bare codestream, which has no boxes.
fn find_box<R: Read + Seek>(r: &mut R, kind: &[u8; 4]) -> Option<(u64, u64)> {
    let end = r.seek(SeekFrom::End(0)).ok()?;
    let mut head = [0u8; 12];
    r.seek(SeekFrom::Start(0)).ok()?;
    r.read_exact(&mut head).ok()?;
    if head != CONTAINER {
        return None;
    }
    let mut at = CONTAINER.len() as u64;
    while at + 8 <= end {
        let mut b = [0u8; 8];
        r.seek(SeekFrom::Start(at)).ok()?;
        r.read_exact(&mut b).ok()?;
        let (header, size) = match u32::from_be_bytes([b[0], b[1], b[2], b[3]]) {
            // To the end of the file.
            0 => (8, end - at),
            // A 64-bit size follows the type.
            1 => {
                let mut large = [0u8; 8];
                r.read_exact(&mut large).ok()?;
                (16, u64::from_be_bytes(large))
            }
            size => (8, size as u64),
        };
        if size < header || at.checked_add(size)? > end {
            return None;
        }
        if b[4..8] == *kind {
            return Some((at + header, size - header));
        }
        at += size;
    }
    None
}

/// Threads of `std::thread::scope` for the decoder's parallel parts, each
/// taking the next piece until none is left.
struct Threads(usize);

impl JxlParallelRunner for Threads {
    fn run(&mut self, num: usize, fun: &JxlParallelRunnerFun<'_>) -> jxl::error::Result<()> {
        use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
        let threads = self.0.min(num);
        if threads <= 1 {
            return (0..num).try_for_each(fun);
        }
        let next = AtomicUsize::new(0);
        let work = || loop {
            let i = next.fetch_add(1, Relaxed);
            if i >= num {
                return Ok(());
            }
            fun(i)?;
        };
        std::thread::scope(|s| {
            let others: Vec<_> = (1..threads).map(|_| s.spawn(work)).collect();
            // This thread takes its share too.
            let mine = work();
            others.into_iter().map(|h| h.join().unwrap_or(Ok(()))).fold(mine, Result::and)
        })
    }

    fn num_threads(&self) -> usize {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signatures() {
        assert!(is_jxl(&[0xff, 0x0a, 0xfa]));
        assert!(is_jxl(&CONTAINER));
        assert!(!is_jxl(&[0xff, 0xd8, 0xff]));
        assert!(!is_jxl(b""));
        assert!(takes(Path::new("a.JXL")) && !takes(Path::new("a.jxr")));
    }

    /// A file of boxes: the signature, `ftyp`, an `Exif` box, and
    /// `jxlc` with `size`.
    fn container(exif: &[u8], codestream: &[u8]) -> Vec<u8> {
        let mut file = CONTAINER.to_vec();
        let mut push = |kind: &[u8; 4], data: &[u8]| {
            file.extend_from_slice(&(8 + data.len() as u32).to_be_bytes());
            file.extend_from_slice(kind);
            file.extend_from_slice(data);
        };
        push(b"ftyp", b"jxl \0\0\0\0jxl ");
        push(b"Exif", exif);
        push(b"jxlc", codestream);
        file
    }

    #[test]
    fn the_exif_box_is_found_after_its_offset() {
        let mut exif = vec![0, 0, 0, 2, b'x', b'y'];
        exif.extend_from_slice(b"II*\0");
        let file = container(&exif, &[0xff, 0x0a]);
        assert_eq!(super::exif(&mut Cursor::new(&file)).as_deref(), Some(&b"II*\0"[..]));
        // No boxes in a bare codestream; a box running past the end.
        assert_eq!(super::exif(&mut Cursor::new(&[0xff, 0x0a, 0, 0][..])), None);
        let mut cut = file.clone();
        cut.truncate(file.len() - 1);
        assert_eq!(find_box(&mut Cursor::new(&cut), b"jxlc"), None);
        assert_eq!(super::exif(&mut Cursor::new(&container(&[0, 0, 0, 9], &[]))), None);
    }

    /// The test files (`testdata/jxl`, made by libjxl through imagecodecs)
    /// are 16 x 12: r 16x, g 20y, b 8(x + y), and a 255 - 12x where they
    /// have alpha.
    fn expected(x: u32, y: u32) -> [u8; 4] {
        [(x * 16) as u8, (y * 20) as u8, ((x + y) * 8) as u8, (255 - x * 12) as u8]
    }

    fn at(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.pixels[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn lossless_files_give_their_values() {
        for (file, bytes) in [("rgb", &include_bytes!("../testdata/jxl/rgb.jxl")[..]), ("boxes", include_bytes!("../testdata/jxl/boxes.jxl")), ("rgb16", include_bytes!("../testdata/jxl/rgb16.jxl"))] {
            let img = decode(bytes, false).unwrap();
            assert_eq!((img.width, img.height, img.alpha), (16, 12, false), "{file}");
            assert_eq!(img.bits, if file == "rgb16" { 48 } else { 24 }, "{file}");
            for (x, y) in [(0, 0), (3, 2), (15, 11)] {
                let [r, g, b, _] = expected(x, y);
                assert_eq!(at(&img, x, y), [r, g, b, 255], "{file} at {x},{y}");
            }
            // BGRA: the same, red and blue swapped.
            let bgra = decode(bytes, true).unwrap();
            let [r, g, b, _] = expected(5, 7);
            assert_eq!(at(&bgra, 5, 7), [b, g, r, 255], "{file}");
            assert!(!lossy(bytes), "{file}");
        }
    }

    #[test]
    fn alpha_is_straight_or_premultiplied_as_asked() {
        let bytes = include_bytes!("../testdata/jxl/rgba.jxl");
        let straight = decode(bytes, false).unwrap();
        let premultiplied = decode(bytes, true).unwrap();
        assert!(straight.alpha && straight.bits == 32);
        for (x, y) in [(0, 0), (10, 3), (15, 11)] {
            let e = expected(x, y);
            assert_eq!(at(&straight, x, y), e);
            let p = at(&premultiplied, x, y);
            let times = |c: u8| (c as u32 * e[3] as u32) as f32 / 255.0;
            assert_eq!(p[3], e[3]);
            for (got, want) in [(p[0], times(e[2])), (p[1], times(e[1])), (p[2], times(e[0]))] {
                assert!((got as f32 - want).abs() <= 1.0, "{p:?} at {x},{y}");
            }
        }
    }

    #[test]
    fn grey_is_given_as_colour() {
        let img = decode(include_bytes!("../testdata/jxl/grey.jxl"), true).unwrap();
        assert_eq!((img.bits, img.alpha), (8, false));
        assert_eq!(at(&img, 9, 4), [144, 144, 144, 255]);
    }

    #[test]
    fn lossy_files_are_near_and_known_as_lossy() {
        let bytes = include_bytes!("../testdata/jxl/lossy.jxl");
        assert!(lossy(bytes));
        let img = decode(bytes, false).unwrap();
        // sRGB, made from the description in the header.
        assert!(img.icc.as_ref().is_some_and(|icc| icc.get(16..20) == Some(b"RGB ")));
        for (x, y) in [(2, 2), (8, 6), (13, 9)] {
            let (got, want) = (at(&img, x, y), expected(x, y));
            assert!(got[..3].iter().zip(&want[..3]).all(|(a, b)| a.abs_diff(*b) <= 12), "{got:?} against {want:?}");
        }
    }

    #[test]
    fn the_header_is_read_alone() {
        for bytes in [&include_bytes!("../testdata/jxl/rgb.jxl")[..], include_bytes!("../testdata/jxl/boxes.jxl")] {
            let h = header(Cursor::new(bytes)).unwrap();
            assert_eq!((h.width, h.height, h.orientation, h.xyb), (16, 12, 1, false));
            assert!(h.icc.is_some());
        }
        assert!(header(Cursor::new(include_bytes!("../testdata/jxl/lossy.jxl"))).unwrap().xyb);
        assert!(find_box(&mut Cursor::new(include_bytes!("../testdata/jxl/boxes.jxl")), b"jxlc").is_some());
    }

    /// `$env:QVIEW_BENCH_FILE="<jxl>"; cargo test --release jxl_timings --
    /// --ignored --nocapture`: the decoding alone, the header and the
    /// metadata from the file, and the loader's whole work (with the mip
    /// levels and colour management).
    #[test]
    #[ignore]
    fn jxl_timings() {
        use std::time::Instant;
        let path = std::path::PathBuf::from(std::env::var("QVIEW_BENCH_FILE").expect("QVIEW_BENCH_FILE"));
        let bytes = std::fs::read(&path).unwrap();
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        for round in 0..3 {
            let t = Instant::now();
            let img = decode(&bytes, true).unwrap();
            let decoded = ms(t);
            let t = Instant::now();
            let h = header(std::fs::File::open(&path).unwrap()).unwrap();
            let head = ms(t);
            let t = Instant::now();
            let (exif, icc) = metadata(std::fs::File::open(&path).unwrap());
            let meta = ms(t);
            let t = Instant::now();
            crate::loader::decode(&path, 16384, false).unwrap();
            let loaded = ms(t);
            println!(
                "round {round}: {}x{} ({} bits, orientation {}, xyb {}), lossy {}, EXIF {} B, ICC {} B",
                img.width,
                img.height,
                img.bits,
                h.orientation,
                h.xyb,
                lossy(&bytes),
                exif.map_or(0, |e| e.len()),
                icc.map_or(0, |i| i.len())
            );
            println!("  decode {decoded:.1} ms, header {head:.2} ms, metadata {meta:.2} ms, loader {loaded:.1} ms");
        }
    }

    #[test]
    fn broken_files_are_refused() {
        assert!(decode(&[0xff, 0x0a], true).is_err());
        assert!(decode(&[0xff, 0x0a, 1, 2, 3, 4, 5, 6, 7, 8], false).is_err());
        assert!(header(Cursor::new(&[0xff, 0x0a][..])).is_none());
    }
}
