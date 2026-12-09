//! Photoshop's documents, PSD and PSB (its large document format): the
//! composite image Photoshop stores after the layers when "Maximize
//! Compatibility" is on (its default), never the layers themselves.
//!
//! The format: a 26-byte header, the colour mode data (an indexed image's
//! palette), the image resources (`8BIM` blocks: the ICC profile, EXIF,
//! the resolution), the layers and masks, then the composite, its
//! channels one after another (planar), raw, PackBits or zlib.

use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

/// At most this many pixels, 4 bytes each when decoded.
const MAX_PIXELS: u64 = 1 << 28;
/// The image resources read for the metadata, at most.
const MAX_RESOURCES: u64 = 64 << 20;
/// The colour mode data read, at most (a palette is 768 bytes, a
/// duotone's curves a few KB).
const MAX_COLOUR_DATA: u64 = 1 << 20;
/// Threads decoding and converting the rows, at most.
const MAX_THREADS: usize = 8;

/// Image resource IDs.
const RESOLUTION: u16 = 1005;
const ICC: u16 = 1039;
const TRANSPARENT_INDEX: u16 = 1047;
const VERSION_INFO: u16 = 1057;
const EXIF: u16 = 1058;

/// Colour modes.
const BITMAP: u16 = 0;
const GRAY: u16 = 1;
const INDEXED: u16 = 2;
const RGB: u16 = 3;
const CMYK: u16 = 4;
const DUOTONE: u16 = 8;
const LAB: u16 = 9;

/// Whether `path` is named as a Photoshop document.
pub fn takes(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("psd") || e.eq_ignore_ascii_case("psb"))
}

/// Whether `bytes` start as a Photoshop document does.
pub fn is_psd(bytes: &[u8]) -> bool {
    bytes.len() >= 26 && bytes.starts_with(b"8BPS") && matches!(be16(bytes, 4), 1 | 2)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Header {
    /// PSB, the large document format: some lengths have 8 bytes.
    pub large: bool,
    pub channels: u16,
    pub width: u32,
    pub height: u32,
    /// Bits a channel: 1, 8, 16 or 32 (float).
    pub depth: u16,
    pub mode: u16,
}

impl Header {
    /// The header at the start of `bytes`, when it is one this module
    /// reads.
    pub fn parse(b: &[u8]) -> Option<Header> {
        if !is_psd(b) {
            return None;
        }
        let h = Header {
            large: be16(b, 4) == 2,
            channels: be16(b, 12),
            height: be32(b, 14),
            width: be32(b, 18),
            depth: be16(b, 22),
            mode: be16(b, 24),
        };
        let limit = if h.large { 300_000 } else { 30_000 };
        let sides = (1..=limit).contains(&h.width) && (1..=limit).contains(&h.height);
        (sides && (1..=56).contains(&h.channels) && matches!(h.depth, 1 | 8 | 16 | 32)).then_some(h)
    }

    /// Bytes of a row of one channel.
    fn row_bytes(&self) -> usize {
        if self.depth == 1 { (self.width as usize).div_ceil(8) } else { self.width as usize * self.depth as usize / 8 }
    }

    /// The channels of colour of its mode, before any alpha.
    fn colours(&self) -> usize {
        match self.mode {
            RGB | LAB => 3,
            CMYK => 4,
            _ => 1,
        }
    }

    /// "PSD" or "PSB".
    pub fn format(&self) -> &'static str {
        if self.large { "PSB" } else { "PSD" }
    }
}

/// The composite image, upright: straight RGBA, 8 bits a channel.
pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Bits a pixel in the file (its channels used, alpha included).
    pub bits: u16,
    pub alpha: bool,
    pub pixels: Vec<u8>,
    /// The profile of the pixels: an RGB document's own.
    pub icc: Option<Vec<u8>>,
    pub format: &'static str,
}

/// The parts of a document that the composite needs.
struct Parts {
    header: Header,
    colour_data: Vec<u8>,
    resources: Vec<u8>,
    /// The first channel after the colours is the composite's
    /// transparency (the layer count is negative).
    transparent: bool,
    /// The image data section: the compression, then the channels.
    image: Vec<u8>,
}

/// Decode the composite image of the document `r`.
pub fn decode<R: Read + Seek>(mut r: R) -> Result<Image, String> {
    let parts = read_parts(&mut r)?;
    let h = parts.header;
    if (h.width as u64) * (h.height as u64) > MAX_PIXELS {
        return Err(format!("the image is too large: {}x{} pixels", h.width, h.height));
    }
    // Saved with "Maximize Compatibility" off: the composite is blank.
    if resource(&parts.resources, VERSION_INFO).is_some_and(|v| v.get(4) == Some(&0)) {
        return Err(tr!(
            "The document has no composite image: it was saved with \"Maximize Compatibility\" off",
            "В документе нет составного изображения: он сохранён без «Максимальной совместимости»"
        )
        .to_string());
    }
    match (h.mode, h.depth) {
        (BITMAP, 1) | (GRAY | DUOTONE, 8 | 16 | 32) | (INDEXED, 8) | (RGB, 8 | 16 | 32) | (CMYK | LAB, 8 | 16) => {}
        _ => return Err(format!("Photoshop colour mode {} at {} bits is not supported", h.mode, h.depth)),
    }
    let colours = h.colours();
    if (h.channels as usize) < colours {
        return Err(format!("{} channels for colour mode {}", h.channels, h.mode));
    }
    if h.mode == INDEXED && parts.colour_data.len() < 768 {
        return Err("the palette is missing".into());
    }
    let alpha = parts.transparent && h.channels as usize > colours && h.mode != INDEXED;
    let wanted = colours + alpha as usize;
    let planes = planes(&h, &parts.image, wanted)?;
    let transparent_index = (h.mode == INDEXED).then(|| resource(&parts.resources, TRANSPARENT_INDEX)).flatten().filter(|d| d.len() >= 2).map(|d| be16(d, 0));
    let convert = Convert { header: h, planes: &planes, alpha, palette: &parts.colour_data, transparent_index };
    let pixels = convert.run();
    // An RGB profile; others describe the colours before the conversion
    // made here.
    let icc = matches!(h.mode, RGB | INDEXED).then(|| resource(&parts.resources, ICC)).flatten().map(<[u8]>::to_vec);
    let alpha = alpha || transparent_index.is_some();
    let bits = match h.mode {
        BITMAP => 1,
        INDEXED => 8,
        _ => h.depth * wanted as u16,
    };
    Ok(Image { width: h.width, height: h.height, bits, alpha, pixels, icc, format: h.format() })
}

/// The size of the document starting with `head`, from its header.
pub fn size(head: &[u8]) -> Option<(u32, u32)> {
    Header::parse(head).map(|h| (h.width, h.height))
}

/// The raw EXIF (TIFF data) and the ICC profile in the image resources
/// of the document `r`.
pub fn metadata<R: Read + Seek>(mut r: R) -> (Option<Vec<u8>>, Option<Vec<u8>>) {
    let Ok(resources) = read_resources(&mut r) else { return (None, None) };
    let exif = resource(&resources, EXIF).filter(|d| d.len() > 8).map(<[u8]>::to_vec);
    let icc = resource(&resources, ICC).filter(|d| !d.is_empty()).map(<[u8]>::to_vec);
    (exif, icc)
}

/// The image resources of a document read by `at(offset, len)`.
pub fn resources_at(at: impl Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Vec<u8>> {
    Header::parse(&at(0, 26)?)?;
    let colour = be32(&at(26, 4)?, 0) as u64;
    let len = be32(&at(30 + colour, 4)?, 0) as u64;
    at(34 + colour, len.min(MAX_RESOURCES) as usize)
}

/// The resolution, in pixels per inch, from the image resources.
pub fn dpi(resources: &[u8]) -> Option<(f64, f64)> {
    let d = resource(resources, RESOLUTION).filter(|d| d.len() >= 16)?;
    // 16.16 fixed point, per inch whatever unit is shown.
    let (x, y) = (be32(d, 0) as f64 / 65536.0, be32(d, 8) as f64 / 65536.0);
    (x > 0.0 && y > 0.0).then_some((x, y))
}

fn read_resources<R: Read + Seek>(r: &mut R) -> Result<Vec<u8>, String> {
    r.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut head = [0u8; 26];
    r.read_exact(&mut head).map_err(|e| e.to_string())?;
    Header::parse(&head).ok_or("not a Photoshop document")?;
    let colour = read_u32(r)? as i64;
    r.seek(SeekFrom::Current(colour)).map_err(|e| e.to_string())?;
    let len = read_u32(r)? as u64;
    read_vec(r, len.min(MAX_RESOURCES))
}

/// Read what the composite needs: the layers are skipped, but for their
/// count, whose sign says whether the composite has transparency.
fn read_parts<R: Read + Seek>(r: &mut R) -> Result<Parts, String> {
    r.seek(SeekFrom::Start(0)).map_err(|e| e.to_string())?;
    let mut head = [0u8; 26];
    r.read_exact(&mut head).map_err(|e| e.to_string())?;
    let header = Header::parse(&head).ok_or("not a Photoshop document, or one of an unknown kind")?;
    let len = read_u32(r)? as u64;
    if len > MAX_COLOUR_DATA {
        return Err("the colour mode data is too long".into());
    }
    let colour_data = read_vec(r, len)?;
    let len = read_u32(r)? as u64;
    let resources = if len <= MAX_RESOURCES {
        read_vec(r, len)?
    } else {
        r.seek(SeekFrom::Current(len as i64)).map_err(|e| e.to_string())?;
        Vec::new()
    };
    let len = read_len(r, header.large)?;
    let start = r.stream_position().map_err(|e| e.to_string())?;
    let end = start.checked_add(len).ok_or("bad length")?;
    let transparent = len > 0 && layer_count(r, header.large, end).is_some_and(|n| n < 0);
    r.seek(SeekFrom::Start(end)).map_err(|e| e.to_string())?;
    let mut image = Vec::new();
    r.read_to_end(&mut image).map_err(|e| e.to_string())?;
    Ok(Parts { header, colour_data, resources, transparent, image })
}

/// The layer count of the layer and mask section (up to `end`): of its
/// layer info, or of the `Lr16`/`Lr32` block a document of 16 or 32 bits
/// keeps it in, its layer info left empty.
fn layer_count<R: Read + Seek>(r: &mut R, large: bool, end: u64) -> Option<i16> {
    let info = read_len(r, large).ok()?;
    if info >= 2 {
        return Some(read_u16(r).ok()? as i16);
    }
    let after = r.stream_position().ok()?.checked_add(info)?;
    r.seek(SeekFrom::Start(after)).ok()?;
    // The global layer mask info, then tagged blocks.
    let mask = read_u32(r).ok()? as i64;
    r.seek(SeekFrom::Current(mask)).ok()?;
    for _ in 0..64 {
        let at = r.stream_position().ok()?;
        if at + 12 > end {
            return None;
        }
        let mut sig = [0u8; 8];
        r.read_exact(&mut sig).ok()?;
        if &sig[..4] != b"8BIM" && &sig[..4] != b"8B64" {
            return None;
        }
        let key = &sig[4..];
        // PSB gives these 8-byte lengths.
        let long = large && matches!(key, b"LMsk" | b"Lr16" | b"Lr32" | b"Layr" | b"Mt16" | b"Mt32" | b"Mtrn" | b"Alph" | b"FMsk" | b"lnk2" | b"FEid" | b"FXid" | b"PxSD");
        let len = read_len(r, long).ok()?;
        if matches!(key, b"Lr16" | b"Lr32" | b"Layr") {
            return (len >= 2).then(|| read_u16(r).ok().map(|n| n as i16)).flatten();
        }
        // Padded to 4 bytes.
        r.seek(SeekFrom::Current(len.next_multiple_of(4) as i64)).ok()?;
    }
    None
}

/// The data of the image resource `id`.
fn resource(resources: &[u8], id: u16) -> Option<&[u8]> {
    let mut at = 0usize;
    while at + 12 <= resources.len() {
        // "8BIM", rarely another signature.
        let this = be16(resources, at + 4);
        // A Pascal string, padded to an even length.
        let name = (resources[at + 6] as usize + 2) & !1;
        let size_at = at + 6 + name;
        let len = be32(resources.get(size_at..size_at + 4)?, 0) as usize;
        let data = size_at + 4;
        let data_end = data.checked_add(len)?;
        if this == id {
            return resources.get(data..data_end);
        }
        at = data_end + (len & 1);
    }
    None
}

/// The first `wanted` channels of the image data section `image`,
/// decompressed: `wanted` planes of `height` rows of `row_bytes`.
fn planes<'a>(h: &Header, image: &'a [u8], wanted: usize) -> Result<Cow<'a, [u8]>, String> {
    let rb = h.row_bytes();
    let rows = h.height as usize;
    let size = wanted * rows * rb;
    let compression = image.get(..2).map(|b| be16(b, 0)).ok_or("the image data is missing")?;
    let data = &image[2..];
    match compression {
        0 if data.len() >= size => Ok(Cow::Borrowed(&data[..size])),
        0 => {
            log::debug!("the composite is cut short: {} of {size} bytes", data.len());
            let mut out = data.to_vec();
            out.resize(size, 0);
            Ok(Cow::Owned(out))
        }
        1 => packbits_planes(h, data, wanted).map(Cow::Owned),
        2 | 3 => {
            let mut out = Vec::with_capacity(size);
            flate2::read::ZlibDecoder::new(data).take(size as u64).read_to_end(&mut out).map_err(|e| e.to_string())?;
            out.resize(size, 0);
            if compression == 3 {
                for row in out.chunks_exact_mut(rb) {
                    unpredict(row, h.depth, h.width as usize);
                }
            }
            Ok(Cow::Owned(out))
        }
        n => Err(format!("unknown compression {n}")),
    }
}

/// The rows of PackBits: a table of every row's length (2 bytes each,
/// 4 in PSB) for all the channels, then the rows; decoded on threads.
fn packbits_planes(h: &Header, data: &[u8], wanted: usize) -> Result<Vec<u8>, String> {
    let rb = h.row_bytes();
    let all_rows = h.channels as usize * h.height as usize;
    let rows = wanted * h.height as usize;
    let width = if h.large { 4 } else { 2 };
    let table = data.get(..all_rows * width).ok_or("the row lengths are cut short")?;
    let mut starts = Vec::with_capacity(rows + 1);
    let mut at = all_rows * width;
    for i in 0..rows {
        starts.push(at);
        at += if h.large { be32(table, i * 4) as usize } else { be16(table, i * 2) as usize };
    }
    starts.push(at);
    let mut out = vec![0u8; rows * rb];
    let threads = threads(out.len());
    let band = rows.div_ceil(threads);
    std::thread::scope(|s| {
        for (k, chunk) in out.chunks_mut(band * rb).enumerate() {
            let starts = &starts;
            s.spawn(move || {
                for (j, row) in chunk.chunks_exact_mut(rb).enumerate() {
                    let i = k * band + j;
                    let src = data.get(starts[i].min(data.len())..starts[i + 1].min(data.len())).unwrap_or_default();
                    unpack(src, row);
                }
            });
        }
    });
    Ok(out)
}

/// PackBits `src` into `dst`; what is missing stays 0.
fn unpack(src: &[u8], dst: &mut [u8]) {
    let (mut i, mut o) = (0, 0);
    while i < src.len() && o < dst.len() {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let k = (n as usize + 1).min(dst.len() - o).min(src.len() - i);
            dst[o..o + k].copy_from_slice(&src[i..i + k]);
            i += n as usize + 1;
            o += k;
        } else if n != -128 {
            let k = ((1 - n as isize) as usize).min(dst.len() - o);
            let Some(&b) = src.get(i) else { break };
            dst[o..o + k].fill(b);
            i += 1;
            o += k;
        }
    }
}

/// Undo the prediction of a row: each sample the difference from the one
/// before it; of 32 bits, the bytes too, then the floats' bytes
/// gathered from the four quarters of the row.
fn unpredict(row: &mut [u8], depth: u16, width: usize) {
    match depth {
        16 => {
            let mut last = 0u16;
            for b in row.as_chunks_mut::<2>().0 {
                last = last.wrapping_add(u16::from_be_bytes(*b));
                *b = last.to_be_bytes();
            }
        }
        32 => {
            for i in 1..row.len() {
                row[i] = row[i].wrapping_add(row[i - 1]);
            }
            let shuffled = row.to_vec();
            for x in 0..width.min(row.len() / 4) {
                for k in 0..4 {
                    row[4 * x + k] = shuffled[k * width + x];
                }
            }
        }
        _ => {
            for i in 1..row.len() {
                row[i] = row[i].wrapping_add(row[i - 1]);
            }
        }
    }
}

fn threads(bytes: usize) -> usize {
    let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
    cores.min(MAX_THREADS).min(bytes.div_ceil(1 << 20)).max(1)
}

/// The conversion of the planes to RGBA.
struct Convert<'a> {
    header: Header,
    planes: &'a [u8],
    alpha: bool,
    palette: &'a [u8],
    transparent_index: Option<u16>,
}

impl Convert<'_> {
    fn run(&self) -> Vec<u8> {
        let (w, rows) = (self.header.width as usize, self.header.height as usize);
        let mut out = vec![0u8; w * rows * 4];
        let band = rows.div_ceil(threads(out.len()));
        std::thread::scope(|s| {
            for (k, chunk) in out.chunks_mut(band * w * 4).enumerate() {
                s.spawn(move || {
                    let mut values = vec![0f32; w * (self.header.colours() + 1)];
                    for (j, row) in chunk.chunks_exact_mut(w * 4).enumerate() {
                        self.row(k * band + j, &mut values, row);
                    }
                });
            }
        });
        out
    }

    /// Row `y` into `out`, through `values`, a row of each plane in 0..1.
    fn row(&self, y: usize, values: &mut [f32], out: &mut [u8]) {
        let h = &self.header;
        let (w, rb) = (h.width as usize, h.row_bytes());
        let colours = h.colours();
        let planes = colours + self.alpha as usize;
        for p in 0..planes {
            let at = (p * h.height as usize + y) * rb;
            samples(&self.planes[at..at + rb], h.depth, &mut values[p * w..(p + 1) * w]);
        }
        let linear = h.depth == 32;
        for x in 0..w {
            let v = |p: usize| values[p * w + x];
            let a = if self.alpha { v(colours) } else { 1.0 };
            // The composite is matted with white where it is transparent.
            let unmatte = |c: f32| if self.alpha && a > 0.0 { (c - (1.0 - a)) / a } else { c };
            let (r, g, b, alpha) = match h.mode {
                INDEXED => {
                    let i = (v(0) * 255.0).round() as usize;
                    let p = self.palette;
                    let alpha = if self.transparent_index == Some(i as u16) { 0 } else { 255 };
                    out[4 * x..4 * x + 4].copy_from_slice(&[p[i], p[256 + i], p[512 + i], alpha]);
                    continue;
                }
                RGB => (unmatte(v(0)), unmatte(v(1)), unmatte(v(2)), a),
                // Stored as 1 - ink.
                CMYK => {
                    let k = unmatte(v(3));
                    (unmatte(v(0)) * k, unmatte(v(1)) * k, unmatte(v(2)) * k, a)
                }
                LAB => {
                    let (r, g, b) = lab_to_srgb(v(0) * 100.0, v(1) * 255.0 - 128.0, v(2) * 255.0 - 128.0);
                    out[4 * x..4 * x + 4].copy_from_slice(&[r, g, b, to_byte(a)]);
                    continue;
                }
                _ => {
                    let g = unmatte(v(0));
                    (g, g, g, a)
                }
            };
            let encode = |c: f32| if linear { to_byte(srgb(c)) } else { to_byte(c) };
            out[4 * x..4 * x + 4].copy_from_slice(&[encode(r), encode(g), encode(b), to_byte(alpha)]);
        }
    }
}

/// The samples of a row of a plane in 0..1 (a bitmap's 1 is black;
/// floats as they are).
fn samples(row: &[u8], depth: u16, out: &mut [f32]) {
    match depth {
        1 => {
            for (x, o) in out.iter_mut().enumerate() {
                *o = if row[x / 8] >> (7 - x % 8) & 1 == 1 { 0.0 } else { 1.0 };
            }
        }
        8 => {
            for (o, &b) in out.iter_mut().zip(row) {
                *o = b as f32 * (1.0 / 255.0);
            }
        }
        16 => {
            for (o, b) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                *o = u16::from_be_bytes(*b) as f32 * (1.0 / 65535.0);
            }
        }
        _ => {
            for (o, b) in out.iter_mut().zip(row.as_chunks::<4>().0) {
                let f = f32::from_be_bytes(*b);
                *o = if f.is_nan() { 0.0 } else { f };
            }
        }
    }
}

fn to_byte(c: f32) -> u8 {
    (c * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

/// The sRGB encoding of a linear value.
fn srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// CIE L*a*b* (D50, as Photoshop keeps it) to sRGB, adapted to D65 by
/// Bradford.
fn lab_to_srgb(l: f32, a: f32, b: f32) -> (u8, u8, u8) {
    let finv = |t: f32| if t > 6.0 / 29.0 { t * t * t } else { 3.0 * (6.0f32 / 29.0).powi(2) * (t - 4.0 / 29.0) };
    let fy = (l + 16.0) / 116.0;
    let (x, y, z) = (0.964_22 * finv(fy + a / 500.0), finv(fy), 0.825_21 * finv(fy - b / 200.0));
    let r = 3.133_856 * x - 1.616_867 * y - 0.490_615 * z;
    let g = -0.978_768 * x + 1.916_142 * y + 0.033_454 * z;
    let bl = 0.071_945 * x - 0.228_991 * y + 1.405_243 * z;
    (to_byte(srgb(r)), to_byte(srgb(g)), to_byte(srgb(bl)))
}

fn be16(b: &[u8], at: usize) -> u16 {
    u16::from_be_bytes([b[at], b[at + 1]])
}

fn be32(b: &[u8], at: usize) -> u32 {
    u32::from_be_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

fn read_u16<R: Read>(r: &mut R) -> Result<u16, String> {
    let mut b = [0u8; 2];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u16::from_be_bytes(b))
}

fn read_u32<R: Read>(r: &mut R) -> Result<u32, String> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u32::from_be_bytes(b))
}

/// A length of 4 bytes, or of 8 with `long`.
fn read_len<R: Read>(r: &mut R, long: bool) -> Result<u64, String> {
    if !long {
        return read_u32(r).map(u64::from);
    }
    let mut b = [0u8; 8];
    r.read_exact(&mut b).map_err(|e| e.to_string())?;
    Ok(u64::from_be_bytes(b))
}

fn read_vec<R: Read>(r: &mut R, len: u64) -> Result<Vec<u8>, String> {
    let mut v = Vec::new();
    r.take(len).read_to_end(&mut v).map_err(|e| e.to_string())?;
    if (v.len() as u64) < len {
        return Err("the document is cut short".into());
    }
    Ok(v)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Cursor;

    /// A document written as Photoshop does: `planes` (rows of each
    /// channel) with `compression`, `layers` as the layer count (none
    /// when 0), `resources` as the resource section.
    pub(crate) struct Doc {
        pub large: bool,
        pub mode: u16,
        pub depth: u16,
        pub width: u32,
        pub height: u32,
        pub planes: Vec<Vec<u8>>,
        pub compression: u16,
        pub layers: i16,
        /// The count in an `Lr16` block, the layer info left empty.
        pub lr16: bool,
        pub palette: Vec<u8>,
        pub resources: Vec<u8>,
    }

    impl Default for Doc {
        fn default() -> Doc {
            Doc { large: false, mode: RGB, depth: 8, width: 1, height: 1, planes: Vec::new(), compression: 0, layers: 0, lr16: false, palette: Vec::new(), resources: Vec::new() }
        }
    }

    pub(crate) fn res(id: u16, data: &[u8]) -> Vec<u8> {
        let mut v = b"8BIM".to_vec();
        v.extend(id.to_be_bytes());
        v.extend([0, 0]);
        v.extend((data.len() as u32).to_be_bytes());
        v.extend(data);
        if data.len() % 2 == 1 {
            v.push(0);
        }
        v
    }

    fn len(v: &mut Vec<u8>, n: u64, long: bool) {
        if long { v.extend(n.to_be_bytes()) } else { v.extend((n as u32).to_be_bytes()) }
    }

    /// PackBits of a row: a run where bytes repeat, literals otherwise.
    fn pack(row: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        while i < row.len() {
            let mut run = 1;
            while i + run < row.len() && row[i + run] == row[i] && run < 128 {
                run += 1;
            }
            if run >= 2 {
                out.push((1 - run as i32) as i8 as u8);
                out.push(row[i]);
                i += run;
            } else {
                let n = (row.len() - i).min(128);
                let mut k = 1;
                while k < n && !(i + k + 1 < row.len() && row[i + k] == row[i + k + 1]) {
                    k += 1;
                }
                out.push((k - 1) as u8);
                out.extend(&row[i..i + k]);
                i += k;
            }
        }
        out
    }

    impl Doc {
        pub(crate) fn bytes(&self) -> Vec<u8> {
            let mut v = b"8BPS".to_vec();
            v.extend((if self.large { 2u16 } else { 1 }).to_be_bytes());
            v.extend([0; 6]);
            v.extend((self.planes.len() as u16).to_be_bytes());
            v.extend(self.height.to_be_bytes());
            v.extend(self.width.to_be_bytes());
            v.extend(self.depth.to_be_bytes());
            v.extend(self.mode.to_be_bytes());
            v.extend((self.palette.len() as u32).to_be_bytes());
            v.extend(&self.palette);
            v.extend((self.resources.len() as u32).to_be_bytes());
            v.extend(&self.resources);
            // The layer and mask section: no layer records, only the count.
            let mut section = Vec::new();
            if self.layers != 0 {
                if self.lr16 {
                    len(&mut section, 0, self.large);
                    section.extend(0u32.to_be_bytes());
                    section.extend(b"8BIMLr16");
                    len(&mut section, 4, self.large);
                    section.extend(self.layers.to_be_bytes());
                    section.extend([0, 0]);
                } else {
                    len(&mut section, 2, self.large);
                    section.extend(self.layers.to_be_bytes());
                    section.extend(0u32.to_be_bytes());
                }
            }
            len(&mut v, section.len() as u64, self.large);
            v.extend(section);
            v.extend(self.compression.to_be_bytes());
            let rows: Vec<&[u8]> = self.planes.iter().flat_map(|p| p.chunks(p.len() / self.height as usize)).collect();
            match self.compression {
                1 => {
                    let packed: Vec<Vec<u8>> = rows.iter().map(|r| pack(r)).collect();
                    for p in &packed {
                        if self.large { v.extend((p.len() as u32).to_be_bytes()) } else { v.extend((p.len() as u16).to_be_bytes()) }
                    }
                    packed.iter().for_each(|p| v.extend(p));
                }
                2 | 3 => {
                    let mut raw: Vec<u8> = Vec::new();
                    for r in &rows {
                        let mut r = r.to_vec();
                        if self.compression == 3 {
                            predict(&mut r, self.depth, self.width as usize);
                        }
                        raw.extend(r);
                    }
                    let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
                    std::io::Write::write_all(&mut z, &raw).unwrap();
                    v.extend(z.finish().unwrap());
                }
                _ => rows.iter().for_each(|r| v.extend(*r)),
            }
            v
        }
    }

    fn predict(row: &mut [u8], depth: u16, width: usize) {
        match depth {
            16 => {
                let samples: Vec<u16> = row.as_chunks::<2>().0.iter().map(|b| u16::from_be_bytes(*b)).collect();
                for (i, b) in row.as_chunks_mut::<2>().0.iter_mut().enumerate() {
                    let before = if i == 0 { 0 } else { samples[i - 1] };
                    *b = samples[i].wrapping_sub(before).to_be_bytes();
                }
            }
            32 => {
                let floats = row.to_vec();
                for x in 0..width {
                    for k in 0..4 {
                        row[k * width + x] = floats[4 * x + k];
                    }
                }
                for i in (1..row.len()).rev() {
                    row[i] = row[i].wrapping_sub(row[i - 1]);
                }
            }
            _ => {
                for i in (1..row.len()).rev() {
                    row[i] = row[i].wrapping_sub(row[i - 1]);
                }
            }
        }
    }

    fn decoded(doc: &Doc) -> Image {
        decode(Cursor::new(doc.bytes())).unwrap()
    }

    #[test]
    fn rgb_raw_and_packbits() {
        let planes = vec![vec![255, 0, 10, 10, 10, 10], vec![0, 255, 20, 20, 20, 21], vec![0, 0, 30, 30, 30, 22]];
        for compression in [0, 1] {
            let doc = Doc { width: 3, height: 2, planes: planes.clone(), compression, ..Doc::default() };
            let img = decoded(&doc);
            assert_eq!((img.width, img.height, img.bits, img.alpha, img.format), (3, 2, 24, false, "PSD"));
            assert_eq!(&img.pixels[..8], &[255, 0, 0, 255, 0, 255, 0, 255]);
            assert_eq!(&img.pixels[20..], &[10, 21, 22, 255]);
        }
    }

    #[test]
    fn transparency_is_unmatted_from_white() {
        // Red at half opacity over white is (255, 127, 127).
        let planes = vec![vec![255, 255], vec![127, 255], vec![127, 255], vec![128, 0]];
        let doc = Doc { width: 2, height: 1, planes: planes.clone(), compression: 1, layers: -1, ..Doc::default() };
        let img = decoded(&doc);
        assert!(img.alpha);
        assert_eq!(img.bits, 32);
        assert_eq!(&img.pixels[..4], &[255, 0, 0, 128]);
        assert_eq!(img.pixels[7], 0);
        // A positive count: the fourth channel is a saved selection.
        let img = decoded(&Doc { layers: 1, ..doc });
        assert!(!img.alpha);
        assert_eq!(&img.pixels[..4], &[255, 127, 127, 255]);
        // A 16-bit document keeps the count in an Lr16 block.
        let wide: Vec<Vec<u8>> = planes.iter().map(|p| p.iter().flat_map(|&b| [b, b]).collect()).collect();
        let img = decoded(&Doc { width: 2, height: 1, depth: 16, planes: wide, layers: -1, lr16: true, ..Doc::default() });
        assert!(img.alpha);
        assert_eq!(&img.pixels[..4], &[255, 0, 0, 128]);
    }

    #[test]
    fn gray_of_16_bits_zipped_with_prediction() {
        let samples: [u16; 4] = [0, 0x8080, 0xffff, 0x0101];
        let plane: Vec<u8> = samples.iter().flat_map(|s| s.to_be_bytes()).collect();
        for compression in [2, 3] {
            let img = decoded(&Doc { mode: GRAY, depth: 16, width: 2, height: 2, planes: vec![plane.clone()], compression, ..Doc::default() });
            let grey: Vec<u8> = img.pixels.chunks(4).map(|p| p[0]).collect();
            assert_eq!(grey, [0, 128, 255, 1]);
            assert_eq!(img.bits, 16);
        }
    }

    #[test]
    fn floats_are_linear() {
        let plane: Vec<u8> = [0.0f32, 0.5, 1.0, 2.0].iter().flat_map(|f| f.to_be_bytes()).collect();
        for compression in [0, 3] {
            let img = decoded(&Doc { mode: GRAY, depth: 32, width: 4, height: 1, planes: vec![plane.clone()], compression, ..Doc::default() });
            let grey: Vec<u8> = img.pixels.chunks(4).map(|p| p[0]).collect();
            assert_eq!(grey, [0, 188, 255, 255]);
        }
    }

    #[test]
    fn cmyk_lab_indexed_and_bitmap() {
        // Stored as 1 - ink: no ink is white, full black is black, cyan.
        let cmyk = vec![vec![255, 255, 0], vec![255, 255, 255], vec![255, 255, 255], vec![255, 0, 255]];
        let img = decoded(&Doc { mode: CMYK, width: 3, height: 1, planes: cmyk, compression: 1, ..Doc::default() });
        assert_eq!(img.pixels, [255, 255, 255, 255, 0, 0, 0, 255, 0, 255, 255, 255]);
        let lab = vec![vec![255, 0], vec![128, 128], vec![128, 128]];
        let img = decoded(&Doc { mode: LAB, width: 2, height: 1, planes: lab, ..Doc::default() });
        assert_eq!(&img.pixels[..3], &[255, 255, 255]);
        assert_eq!(&img.pixels[4..7], &[0, 0, 0]);
        let mut palette = vec![0u8; 768];
        palette[1] = 200;
        palette[256 + 1] = 100;
        palette[512 + 1] = 50;
        let resources = res(TRANSPARENT_INDEX, &[0, 0]);
        let img = decoded(&Doc { mode: INDEXED, width: 2, height: 1, planes: vec![vec![1, 0]], palette, resources, ..Doc::default() });
        assert!(img.alpha);
        assert_eq!(img.pixels, [200, 100, 50, 255, 0, 0, 0, 0]);
        // 1 is black, rows padded to bytes.
        let img = decoded(&Doc { mode: BITMAP, depth: 1, width: 3, height: 1, planes: vec![vec![0b0100_0000]], ..Doc::default() });
        assert_eq!(img.pixels.chunks(4).map(|p| p[0]).collect::<Vec<_>>(), [255, 0, 255]);
    }

    #[test]
    fn large_documents() {
        let planes = vec![vec![1, 2], vec![3, 4], vec![5, 6], vec![255, 0]];
        let doc = Doc { large: true, width: 2, height: 1, planes, compression: 1, layers: -3, ..Doc::default() };
        let img = decoded(&doc);
        assert_eq!(img.format, "PSB");
        assert_eq!(&img.pixels[..4], &[1, 3, 5, 255]);
        assert_eq!(img.pixels[7], 0);
    }

    #[test]
    fn metadata_from_the_resources() {
        let mut exif = b"MM\0\x2a\0\0\0\x08\0\0".to_vec();
        exif.push(0);
        let mut resources = res(RESOLUTION, &[0, 0x48, 0, 0, 0, 1, 0, 2, 0, 0x96, 0, 0, 0, 1, 0, 2]);
        resources.extend(res(ICC, b"profile"));
        resources.extend(res(EXIF, &exif));
        let doc = Doc { planes: vec![vec![1], vec![2], vec![3]], resources: resources.clone(), ..Doc::default() };
        let bytes = doc.bytes();
        let (e, icc) = metadata(Cursor::new(&bytes));
        assert_eq!(e.as_deref(), Some(&exif[..]));
        assert_eq!(icc.as_deref(), Some(&b"profile"[..]));
        assert_eq!(decoded(&doc).icc.as_deref(), Some(&b"profile"[..]));
        let found = resources_at(|at, len| bytes.get(at as usize..at as usize + len).map(<[u8]>::to_vec)).unwrap();
        assert_eq!(dpi(&found), Some((72.0, 150.0)));
        assert_eq!(size(&bytes), Some((1, 1)));
    }

    /// `QVIEW_PSD_FILE`: the header, what the composite has, the time to
    /// decode it; with `QVIEW_PSD_OUT` the composite as a PNG.
    #[test]
    #[ignore]
    fn psd_file() {
        let path = std::path::PathBuf::from(std::env::var("QVIEW_PSD_FILE").expect("QVIEW_PSD_FILE"));
        let file = std::fs::File::open(&path).unwrap();
        let mut r = std::io::BufReader::new(file);
        let parts = read_parts(&mut r).unwrap();
        let h = parts.header;
        println!("{h:?}");
        println!("compression {}, transparent {}", be16(&parts.image, 0), parts.transparent);
        let mut at = 0;
        while at + 12 <= parts.resources.len() {
            let name = (parts.resources[at + 6] as usize + 2) & !1;
            let len = be32(&parts.resources, at + 6 + name) as usize;
            println!("resource {} of {len} bytes", be16(&parts.resources, at + 4));
            at += 10 + name + len + (len & 1);
        }
        let started = std::time::Instant::now();
        let img = decode(std::io::BufReader::new(std::fs::File::open(&path).unwrap())).unwrap();
        println!("decoded in {:.1} ms: {}x{}, {} bits, alpha {}, profile {:?} bytes", started.elapsed().as_secs_f64() * 1e3, img.width, img.height, img.bits, img.alpha, img.icc.as_ref().map(Vec::len));
        if let Ok(out) = std::env::var("QVIEW_PSD_OUT") {
            image::RgbaImage::from_raw(img.width, img.height, img.pixels).unwrap().save(out).unwrap();
        }
    }

    /// The composite of a 24 MP RGB document with transparency, packed and
    /// raw, decoded and timed.
    #[test]
    #[ignore]
    fn psd_timings() {
        let (w, h) = (6000u32, 4000u32);
        let plane = |k: u32| (0..h).flat_map(|y| (0..w).map(move |x| ((x / 7 + y / 5 + k * 40) % 256) as u8)).collect::<Vec<u8>>();
        let planes = vec![plane(0), plane(1), plane(2), plane(3)];
        for compression in [0, 1] {
            let doc = Doc { width: w, height: h, planes: planes.clone(), compression, layers: -1, ..Doc::default() };
            let bytes = doc.bytes();
            let started = std::time::Instant::now();
            let img = decode(Cursor::new(&bytes)).unwrap();
            println!("compression {compression}, {} MB: {:.1} ms", bytes.len() >> 20, started.elapsed().as_secs_f64() * 1e3);
            assert_eq!(img.pixels.len(), (w * h * 4) as usize);
        }
    }

    #[test]
    fn refuses_what_it_cannot_show() {
        let mut info = vec![0, 0, 0, 1, 0];
        info.extend([0; 4]);
        let doc = Doc { planes: vec![vec![1], vec![2], vec![3]], resources: res(VERSION_INFO, &info), ..Doc::default() };
        assert!(decode(Cursor::new(doc.bytes())).is_err());
        let mut bytes = Doc { planes: vec![vec![1], vec![2], vec![3]], ..Doc::default() }.bytes();
        bytes[22] = 7;
        assert!(decode(Cursor::new(&bytes)).is_err());
        assert!(!is_psd(b"8BPS\0\x03"));
        // Cut short: what is there is shown.
        let bytes = Doc { width: 4, height: 1, planes: vec![vec![9; 4], vec![9; 4], vec![9; 4]], ..Doc::default() }.bytes();
        let img = decode(Cursor::new(&bytes[..bytes.len() - 3])).unwrap();
        assert_eq!(&img.pixels[..4], &[9, 9, 9, 255]);
    }
}
