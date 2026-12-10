//! Change Date Taken (`ui::dates`): the dates a photo's metadata keeps of
//! when it was taken, digitised and changed, moved together by the same
//! amount (a camera whose clock was wrong, another time zone), a date
//! given to a JPEG that has none, and the file's own dates (created,
//! modified) set to its date taken.
//!
//! The dates are text of a fixed length: EXIF's "YYYY:MM:DD HH:MM:SS" and
//! XMP's "YYYY-MM-DDThh:mm:ss" with what follows (a fraction, the zone)
//! kept as it is. Moved, they keep their length, so they are written over
//! where they are and nothing else in the file moves or changes: a JPEG's
//! appended images (whose own dates move too), a HEIC's boxes, a TIFF's
//! offsets; a PNG's chunks get their CRC again. Only a JPEG without a date
//! grows, by the entry added to its EXIF (`exif::with_date_taken`).
//!
//! The date taken is EXIF's DateTimeOriginal, else its DateTime (as `info`
//! reads it), else XMP's. GPS dates are UTC from the satellites and stay;
//! IPTC's are not touched.

use std::fs::File;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::info::DateTime;

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
/// Seconds in a day.
const DAY: i64 = 86_400;

/// Days from 1970-01-01 to the day `y`-`m`-`d` of the proleptic Gregorian
/// calendar (H. Hinnant's `days_from_civil`).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The day `days` after 1970-01-01: year, month, day.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

fn days_in_month(year: u16, month: u8) -> u8 {
    match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// A real date and time of the years 1 to 9999.
pub fn valid(t: DateTime) -> bool {
    (1..=9999).contains(&t.year)
        && (1..=12).contains(&t.month)
        && (1..=days_in_month(t.year, t.month)).contains(&t.day)
        && t.hour < 24
        && t.minute < 60
        && t.second < 60
}

/// `t` in seconds from 1970-01-01 00:00:00 (no time zone).
pub fn seconds(t: DateTime) -> i64 {
    days_from_civil(t.year.into(), t.month.into(), t.day.into()) * DAY
        + i64::from(t.hour) * 3600
        + i64::from(t.minute) * 60
        + i64::from(t.second)
}

/// The date and time `s` seconds after 1970-01-01 00:00:00; None outside
/// the years 1 to 9999.
pub fn from_seconds(s: i64) -> Option<DateTime> {
    let (y, m, d) = civil_from_days(s.div_euclid(DAY));
    let rest = s.rem_euclid(DAY);
    let year = u16::try_from(y).ok().filter(|y| (1..=9999).contains(y))?;
    let (hour, minute, second) = ((rest / 3600) as u8, (rest / 60 % 60) as u8, (rest % 60) as u8);
    Some(DateTime { year, month: m as u8, day: d as u8, hour, minute, second })
}

/// `t` moved by `by` seconds.
pub fn shifted(t: DateTime, by: i64) -> Option<DateTime> {
    from_seconds(seconds(t).checked_add(by)?)
}

/// Two digits at `at` of `b`.
fn two(b: &[u8], at: usize) -> Option<u8> {
    match b.get(at..at + 2)? {
        &[a @ b'0'..=b'9', c @ b'0'..=b'9'] => Some((a - b'0') * 10 + c - b'0'),
        _ => None,
    }
}

fn four(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from(two(b, at)?) * 100 + u16::from(two(b, at + 2)?))
}

/// An EXIF date, "YYYY:MM:DD HH:MM:SS" (any separators); None for the
/// blanks or zeros a camera writes without a clock.
pub fn parse_exif(b: &[u8]) -> Option<DateTime> {
    if b.len() < 19 || b[..19].iter().enumerate().any(|(i, c)| matches!(i, 4 | 7 | 10 | 13 | 16) == c.is_ascii_digit()) {
        return None;
    }
    let t = DateTime { year: four(b, 0)?, month: two(b, 5)?, day: two(b, 8)?, hour: two(b, 11)?, minute: two(b, 14)?, second: two(b, 17)? };
    valid(t).then_some(t)
}

/// `t` as EXIF writes it.
pub fn exif_text(t: DateTime) -> [u8; 19] {
    let text = format!("{:04}:{:02}:{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    text.as_bytes().try_into().expect("19 characters")
}

/// An XMP date: "YYYY-MM-DD", then "Thh:mm" and ":ss" if it has them; what
/// follows (a fraction, the zone) is not part of it. A date alone counts
/// as noon, so that a shift of hours does not move its day.
#[derive(Clone, Copy, Debug, PartialEq)]
struct XmpDate {
    t: DateTime,
    /// Bytes read: 10, 16 or 19.
    len: usize,
}

fn parse_xmp(b: &[u8]) -> Option<XmpDate> {
    if b.get(4) != Some(&b'-') || b.get(7) != Some(&b'-') {
        return None;
    }
    let mut t = DateTime { year: four(b, 0)?, month: two(b, 5)?, day: two(b, 8)?, hour: 12, minute: 0, second: 0 };
    let mut len = 10;
    if b.get(10) == Some(&b'T') && b.get(13) == Some(&b':') {
        (t.hour, t.minute, len) = (two(b, 11)?, two(b, 14)?, 16);
        if b.get(16) == Some(&b':')
            && let Some(s) = two(b, 17)
        {
            (t.second, len) = (s, 19);
        }
    } else if b.get(10).is_some_and(u8::is_ascii_alphanumeric) {
        return None;
    }
    valid(t).then_some(XmpDate { t, len })
}

/// `t` written as `like` was, as long.
fn xmp_text(like: XmpDate, t: DateTime) -> String {
    let text = format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second);
    text[..like.len].to_string()
}

/// What a date in a file says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Taken,
    Digitized,
    Changed,
}

/// The XMP properties that hold the dates moved, by namespace and name.
fn xmp_role(ns: &str, name: &str) -> Option<Role> {
    match (ns, name) {
        ("http://ns.adobe.com/exif/1.0/", "DateTimeOriginal") | ("http://ns.adobe.com/photoshop/1.0/", "DateCreated") => Some(Role::Taken),
        ("http://ns.adobe.com/exif/1.0/", "DateTimeDigitized") | ("http://ns.adobe.com/xap/1.0/", "CreateDate") => Some(Role::Digitized),
        ("http://ns.adobe.com/xap/1.0/", "ModifyDate") | ("http://ns.adobe.com/tiff/1.0/", "DateTime") => Some(Role::Changed),
        _ => None,
    }
}

/// The dates in the XMP packet `text`: what each says and where its text
/// is, as an attribute's value or an element's text.
fn xmp_fields(text: &str) -> Vec<(Role, Range<usize>)> {
    let Ok(doc) = roxmltree::Document::parse(text) else { return Vec::new() };
    let mut found = Vec::new();
    for node in doc.descendants().filter(roxmltree::Node::is_element) {
        for a in node.attributes() {
            if let Some(role) = a.namespace().and_then(|ns| xmp_role(ns, a.name())) {
                found.push((role, a.range_value()));
            }
        }
        let name = node.tag_name();
        if let Some(role) = xmp_role(name.namespace().unwrap_or(""), name.name())
            && let Some(child) = node.first_child().filter(|c| c.is_text() && c.next_sibling().is_none())
        {
            let range = child.range();
            let raw = &text[range.clone()];
            let start = range.start + (raw.len() - raw.trim_start().len());
            found.push((role, start..start + raw.trim().len()));
        }
    }
    found
}

/// Where a file keeps its metadata: TIFF data (EXIF) and XMP packets, each
/// with whether it is the main image's (not an appended one's), and the
/// PNG chunks to give a CRC again (their type and data).
#[derive(Default, Debug)]
struct Places {
    exif: Vec<(Range<usize>, bool)>,
    xmp: Vec<(Range<usize>, bool)>,
    crc: Vec<Range<usize>>,
}

fn unsupported() -> String {
    tr!(
        "the date cannot be changed in this type of file; JPEG, TIFF, PNG, WebP, HEIC and AVIF can",
        "в файлах этого типа дату не изменить; можно в JPEG, TIFF, PNG, WebP, HEIC и AVIF"
    )
    .into()
}

/// The types whose dates are changed here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Type {
    Jpeg,
    Tiff,
    Png,
    WebP,
    /// HEIC, AVIF: an ISO media file libheif reads.
    Heif,
}

/// The type of `path`, from the start of its data `head` (12 bytes).
fn type_of(path: &Path, head: &[u8]) -> Option<Type> {
    if head.starts_with(&[0xff, 0xd8]) {
        Some(Type::Jpeg)
    } else if crate::exif::big_endian(head).is_some() && crate::edit::Format::of(path) == Some(crate::edit::Format::Tiff) {
        Some(Type::Tiff)
    } else if head.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some(Type::Png)
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some(Type::WebP)
    } else if head.len() >= 12 && &head[4..8] == b"ftyp" && crate::heif::takes(path) {
        Some(Type::Heif)
    } else {
        None
    }
}

/// Where the file `b` (`path`, for its type and for libheif) keeps its
/// metadata; Err for a type whose dates are not changed here.
fn places(path: &Path, b: &[u8]) -> Result<Places, String> {
    let mut p = Places::default();
    match type_of(path, &b[..b.len().min(12)]).ok_or_else(unsupported)? {
        Type::Jpeg => {
            jpeg_places(b, 0, true, &mut p);
            for (at, len) in crate::metadata::appended_images(b) {
                jpeg_places(&b[at..at + len], at, false, &mut p);
            }
        }
        Type::Tiff => {
            p.exif.push((0..b.len(), true));
            if let Some(xmp) = crate::exif::xmp_range(b) {
                p.xmp.push((xmp, true));
            }
        }
        Type::Png => png_places(b, &mut p),
        Type::WebP => webp_places(b, &mut p),
        Type::Heif => {
            // libheif finds the Exif item; it is where its bytes are.
            if let Some(tiff) = crate::heif::metadata(path).and_then(|(exif, _)| exif)
                && let Some(at) = find_once(b, &tiff)
            {
                p.exif.push((at..at + tiff.len(), true));
            }
            p.xmp.extend(xmp_packets(b).into_iter().map(|r| (r, true)));
        }
    }
    Ok(p)
}

/// The EXIF and XMP of the JPEG `jpeg`, found at `base` in the file.
fn jpeg_places(jpeg: &[u8], base: usize, main: bool, p: &mut Places) {
    for (code, _, start, end) in crate::edit::jpeg_segments(jpeg).unwrap_or_default() {
        let payload = &jpeg[start..end];
        if code != 0xe1 {
            continue;
        }
        if payload.starts_with(EXIF) {
            p.exif.push((base + start + EXIF.len()..base + end, main));
        } else if payload.starts_with(XMP) {
            p.xmp.push((base + start + XMP.len()..base + end, main));
        }
    }
}

/// A PNG's eXIf chunk and its uncompressed XMP (an iTXt chunk).
fn png_places(b: &[u8], p: &mut Places) {
    const KEY: &[u8] = b"XML:com.adobe.xmp\0";
    let mut at = 8;
    while let Some(head) = b.get(at..at + 8) {
        let len = u32::from_be_bytes(head[..4].try_into().expect("4 bytes")) as usize;
        let data = at + 8..at + 8 + len;
        if data.end + 4 > b.len() {
            break;
        }
        match &head[4..] {
            b"eXIf" => {
                let skip = if b[data.clone()].starts_with(EXIF) { EXIF.len() } else { 0 };
                p.exif.push((data.start + skip..data.end, true));
                p.crc.push(at + 4..data.end);
            }
            b"iTXt" if b[data.clone()].starts_with(KEY) => {
                // Compressed or not, the method, then the language and the
                // translated keyword, each ended by a NUL.
                let d = &b[data.clone()];
                let mut i = KEY.len() + 2;
                if d.get(KEY.len()) == Some(&0) {
                    for _ in 0..2 {
                        i += d.get(i..).and_then(|r| r.iter().position(|&c| c == 0)).map_or(d.len(), |n| n + 1);
                    }
                    if i <= d.len() {
                        p.xmp.push((data.start + i..data.end, true));
                        p.crc.push(at + 4..data.end);
                    }
                }
            }
            b"IEND" => break,
            _ => {}
        }
        at = data.end + 4;
    }
}

/// A WebP's EXIF and XMP chunks.
fn webp_places(b: &[u8], p: &mut Places) {
    let mut at = 12;
    while let Some(head) = b.get(at..at + 8) {
        let len = u32::from_le_bytes(head[4..].try_into().expect("4 bytes")) as usize;
        let data = at + 8..at + 8 + len;
        if data.end > b.len() {
            break;
        }
        match &head[..4] {
            b"EXIF" => {
                let skip = if b[data.clone()].starts_with(EXIF) { EXIF.len() } else { 0 };
                p.exif.push((data.start + skip..data.end, true));
            }
            b"XMP " => p.xmp.push((data, true)),
            _ => {}
        }
        // Chunks are padded to an even length.
        at = at + 8 + len + len % 2;
    }
}

/// Where `needle` is in `hay`, if it is there once.
fn find_once(hay: &[u8], needle: &[u8]) -> Option<usize> {
    let first = *needle.first()?;
    let mut found = None;
    let mut i = 0;
    while i + needle.len() <= hay.len() {
        let Some(k) = hay[i..hay.len() - needle.len() + 1].iter().position(|&c| c == first) else { break };
        let at = i + k;
        if hay[at..].starts_with(needle) {
            if found.is_some() {
                return None;
            }
            found = Some(at);
        }
        i = at + 1;
    }
    found
}

/// The XMP packets of a file whose boxes are not read here (a HEIC's):
/// each `x:xmpmeta` element, as text.
fn xmp_packets(b: &[u8]) -> Vec<Range<usize>> {
    const OPEN: &[u8] = b"<x:xmpmeta";
    const CLOSE: &[u8] = b"</x:xmpmeta>";
    let mut found = Vec::new();
    let mut i = 0;
    while let Some(k) = b[i..].windows(OPEN.len()).position(|w| w == OPEN) {
        let start = i + k;
        let within = &b[start..b.len().min(start + (4 << 20))];
        let Some(end) = within.windows(CLOSE.len()).position(|w| w == CLOSE).map(|e| start + e + CLOSE.len()) else { break };
        if std::str::from_utf8(&b[start..end]).is_ok() {
            found.push(start..end);
        }
        i = end;
    }
    found
}

/// A date in a file: where its text is, as EXIF or XMP writes it, what it
/// says, and whether it is the main image's.
#[derive(Clone, Debug)]
struct Field {
    at: Range<usize>,
    xmp: bool,
    role: Role,
    main: bool,
}

/// The dates the file `b` keeps where `p` says.
fn fields(b: &[u8], p: &Places) -> Vec<Field> {
    let mut found = Vec::new();
    for (range, main) in &p.exif {
        for (tag, at) in crate::exif::date_fields(&b[range.clone()]) {
            let role = match tag {
                crate::exif::DATE_TAKEN => Role::Taken,
                crate::exif::DATE_DIGITIZED => Role::Digitized,
                _ => Role::Changed,
            };
            let at = range.start + at;
            found.push(Field { at: at..at + 19, xmp: false, role, main: *main });
        }
    }
    for (range, main) in &p.xmp {
        let Ok(text) = std::str::from_utf8(&b[range.clone()]) else { continue };
        let text = text.trim_end_matches('\0');
        for (role, r) in xmp_fields(text) {
            if parse_xmp(&text.as_bytes()[r.clone()]).is_some() {
                found.push(Field { at: range.start + r.start..range.start + r.end, xmp: true, role, main: *main });
            }
        }
    }
    found
}

/// What the field at `f` of `b` says.
fn read_field(b: &[u8], f: &Field) -> Option<DateTime> {
    if f.xmp { parse_xmp(&b[f.at.clone()]).map(|d| d.t) } else { parse_exif(&b[f.at.clone()]) }
}

/// When the picture in `b` was taken: the main image's EXIF
/// DateTimeOriginal, else its DateTime, else XMP's date taken or created
/// (one with a time first).
fn reference(b: &[u8], fields: &[Field]) -> Option<DateTime> {
    let pick = |xmp: bool, role: Role, timed: bool| {
        fields
            .iter()
            .filter(|f| f.main && f.xmp == xmp && f.role == role && (!timed || f.at.len() > 10))
            .find_map(|f| read_field(b, f))
    };
    pick(false, Role::Taken, false)
        .or_else(|| pick(false, Role::Changed, false))
        .or_else(|| pick(true, Role::Taken, true))
        .or_else(|| pick(true, Role::Digitized, true))
        .or_else(|| pick(true, Role::Taken, false))
        .or_else(|| pick(true, Role::Digitized, false))
}

/// The CRC-32 of PNG (and zip).
fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
        }
    }
    !crc
}

fn out_of_range() -> String {
    tr!("the date would leave the years 1 to 9999", "дата вышла бы за пределы 1-9999 годов").into()
}

fn no_date() -> String {
    tr!("no date taken in the file", "в файле нет даты съёмки").into()
}

/// The file `b` (`path`) with every date moved by `shift` seconds, or so
/// that its date taken is `set`, which a JPEG without one is given; and
/// its date taken after that.
fn changed(path: &Path, b: &[u8], shift: i64, set: Option<DateTime>) -> Result<(Vec<u8>, DateTime), String> {
    let p = places(path, b)?;
    let fields = fields(b, &p);
    let Some(taken) = reference(b, &fields) else {
        return match set {
            Some(t) if b.starts_with(&[0xff, 0xd8]) => Ok((jpeg_with_date(b, t)?, t)),
            Some(_) => Err(tr!("only a JPEG can be given a date taken", "дату съёмки можно добавить только в JPEG").into()),
            None => Err(no_date()),
        };
    };
    let by = set.map_or(shift, |t| seconds(t) - seconds(taken));
    let mut out = b.to_vec();
    for f in &fields {
        let Some(t) = read_field(b, f) else { continue };
        let new = shifted(t, by).ok_or_else(out_of_range)?;
        if f.xmp {
            let like = parse_xmp(&b[f.at.clone()]).expect("read above");
            let text = xmp_text(like, new);
            out[f.at.start..f.at.start + like.len].copy_from_slice(text.as_bytes());
        } else {
            out[f.at.clone()].copy_from_slice(&exif_text(new));
        }
    }
    for chunk in &p.crc {
        let crc = crc32(&out[chunk.clone()]);
        out[chunk.end..chunk.end + 4].copy_from_slice(&crc.to_be_bytes());
    }
    let after = shifted(taken, by).ok_or_else(out_of_range)?;
    // Read back where it was written.
    if reference(&out, &fields) != Some(after) {
        return Err(tr!("the dates could not be written", "не удалось записать даты").into());
    }
    Ok((out, after))
}

/// The JPEG `jpeg`, which has no date taken, with a DateTimeOriginal of
/// `t` added to its EXIF, or in a new APP1 segment after its JFIF one.
fn jpeg_with_date(jpeg: &[u8], t: DateTime) -> Result<Vec<u8>, String> {
    let unreadable = || tr!("its metadata cannot be read", "его метаданные не читаются").to_string();
    let segments = crate::edit::jpeg_segments(jpeg).ok_or_else(unreadable)?;
    let text = exif_text(t);
    let exif = segments.iter().find(|&&(code, _, p, e)| code == 0xe1 && jpeg[p..e].starts_with(EXIF));
    let (at, end, tiff) = match exif {
        Some(&(_, s, p, e)) => {
            // MPF finds the appended images from its own segment: one that
            // grows before them moves them away.
            let mpf_before = segments.iter().any(|&(code, st, p, e)| st < s && crate::metadata::is_mpf(code, &jpeg[p..e]));
            if mpf_before && !crate::metadata::appended_images(jpeg).is_empty() {
                return Err(unreadable());
            }
            (s, e, crate::exif::with_date_taken(&jpeg[p + EXIF.len()..e], &text))
        }
        None => {
            let at = segments.first().filter(|s| s.0 == 0xe0).map_or(2, |s| s.3);
            (at, at, crate::exif::with_date_taken(&crate::exif::empty(), &text))
        }
    };
    let payload = [EXIF, &tiff.ok_or_else(unreadable)?].concat();
    let len = u16::try_from(payload.len() + 2).map_err(|_| unreadable())?;
    let mut out = Vec::with_capacity(jpeg.len() + payload.len() + 4);
    out.extend(&jpeg[..at]);
    out.extend([0xff, 0xe1]);
    out.extend(len.to_be_bytes());
    out.extend(payload);
    out.extend(&jpeg[end..]);
    Ok(out)
}

/// What the dialog shows of a file.
#[derive(Clone, Debug)]
pub struct Survey {
    /// When it was taken, as its metadata says.
    pub taken: Option<DateTime>,
    /// Why the dates in it cannot be changed, if they cannot.
    pub writable: Result<(), String>,
    /// A JPEG, which can be given a date taken.
    pub jpeg: bool,
}

/// Read what `path` says of when it was taken, as `info` does (only the
/// parts of the file it needs), and whether its type is written here.
/// Windows' codecs may read the header of a type not written here, so the
/// calling thread has COM initialised.
pub fn survey(path: &Path) -> Survey {
    use std::io::Read;
    let mut head = Vec::new();
    let read = File::open(path).and_then(|f| f.take(12).read_to_end(&mut head));
    let kind = type_of(path, &head);
    let writable = match (read, kind) {
        (Err(e), _) => Err(e.to_string()),
        (Ok(_), None) => Err(unsupported()),
        (Ok(_), Some(_)) => Ok(()),
    };
    Survey { taken: crate::info::taken_and_rating(path).0, writable, jpeg: kind == Some(Type::Jpeg) }
}

/// What to do to a file.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Change {
    /// Every date in it moved by this many seconds.
    pub shift: i64,
    /// Its date taken made this one instead, the other dates moved with
    /// it; given to a JPEG that has none.
    pub set: Option<DateTime>,
    /// Its own dates set to its date taken (after the change).
    pub created: bool,
    pub modified: bool,
}

/// A file as it was before a change, for Ctrl+Z: its contents if they
/// changed, and its dates.
pub struct Before {
    pub path: PathBuf,
    pub bytes: Option<Vec<u8>>,
    pub created: Option<SystemTime>,
    pub modified: Option<SystemTime>,
}

/// A local date and time (as EXIF keeps it) as a time of the file system,
/// through this computer's time zone.
fn system_time(t: DateTime) -> Option<SystemTime> {
    // FILETIME ticks (100 ns since 1601) at 1970.
    const UNIX: i128 = 116_444_736_000_000_000;
    let ns = (i128::from(crate::win::local_to_filetime(t)?) - UNIX) * 100;
    let d = Duration::from_nanos(u64::try_from(ns.unsigned_abs()).ok()?);
    if ns >= 0 { UNIX_EPOCH.checked_add(d) } else { UNIX_EPOCH.checked_sub(d) }
}

/// Set the dates of the file `path` that are given.
fn set_times(path: &Path, created: Option<SystemTime>, modified: Option<SystemTime>) -> std::io::Result<()> {
    use std::os::windows::fs::FileTimesExt;
    if created.is_none() && modified.is_none() {
        return Ok(());
    }
    let mut times = std::fs::FileTimes::new();
    if let Some(c) = created {
        times = times.set_created(c);
    }
    if let Some(m) = modified {
        times = times.set_modified(m);
    }
    File::options().write(true).open(path)?.set_times(times)
}

/// Make `change` to `path`: its dates moved, or one given, written over
/// it; its own dates then set to its date taken where asked, kept
/// otherwise (a folder sorted by date keeps its order). How it was before,
/// and its date taken now.
pub fn apply(path: &Path, change: Change) -> Result<(Before, Option<DateTime>), String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let (created, modified) = (meta.created().ok(), meta.modified().ok());
    let mut before = Before { path: path.to_path_buf(), bytes: None, created, modified };
    let taken = if change.shift != 0 || change.set.is_some() {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let (out, taken) = changed(path, &bytes, change.shift, change.set)?;
        crate::edit::write_file(path, &out, false)?;
        before.bytes = Some(bytes);
        Some(taken)
    } else {
        survey(path).taken
    };
    let want = |on: bool| on.then(|| taken.and_then(system_time));
    let (new_created, new_modified) = (want(change.created), want(change.modified));
    if (new_created.is_some_and(|t| t.is_none()) || new_modified.is_some_and(|t| t.is_none())) && before.bytes.is_none() {
        return Err(no_date());
    }
    // Written over, the file has a new date modified: the old one back
    // unless another is asked for.
    let modified_now = new_modified.flatten().or(if before.bytes.is_some() { modified } else { None });
    let set = set_times(path, new_created.flatten(), modified_now);
    if before.bytes.is_none() {
        set.map_err(|e| e.to_string())?;
    }
    Ok((before, taken))
}

/// Put `before` back: the contents, then the dates.
pub fn restore(before: &Before) -> Result<(), String> {
    if let Some(bytes) = &before.bytes {
        crate::edit::write_file(&before.path, bytes, false)?;
    }
    set_times(&before.path, before.created, before.modified).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::tests::{jpeg_with, segment};

    fn at(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> DateTime {
        DateTime { year, month, day, hour, minute, second }
    }

    #[test]
    fn date_arithmetic() {
        for t in [at(1970, 1, 1, 0, 0, 0), at(2000, 2, 29, 23, 59, 59), at(1, 1, 1, 0, 0, 0), at(9999, 12, 31, 23, 59, 59), at(1900, 3, 1, 12, 0, 0)] {
            assert_eq!(from_seconds(seconds(t)), Some(t));
        }
        assert_eq!(seconds(at(1970, 1, 2, 0, 0, 1)), DAY + 1);
        assert_eq!(shifted(at(2023, 12, 31, 23, 30, 0), 3600), Some(at(2024, 1, 1, 0, 30, 0)));
        assert_eq!(shifted(at(2024, 3, 1, 1, 0, 0), -2 * 3600), Some(at(2024, 2, 29, 23, 0, 0)));
        assert_eq!(shifted(at(9999, 12, 31, 23, 0, 0), 3600), None);
        assert!(!valid(at(2023, 2, 29, 0, 0, 0)));
        assert!(!valid(at(0, 1, 1, 0, 0, 0)));
    }

    #[test]
    fn exif_and_xmp_text() {
        assert_eq!(parse_exif(b"2023:05:01 12:34:56"), Some(at(2023, 5, 1, 12, 34, 56)));
        assert_eq!(parse_exif(b"0000:00:00 00:00:00"), None);
        assert_eq!(parse_exif(b"    :  :     :  :  "), None);
        assert_eq!(&exif_text(at(2023, 5, 1, 2, 3, 4)), b"2023:05:01 02:03:04");
        let d = parse_xmp(b"2023-05-01T12:34:56.789+03:00").unwrap();
        assert_eq!((d.t, d.len), (at(2023, 5, 1, 12, 34, 56), 19));
        let d = parse_xmp(b"2023-05-01T12:34+03:00").unwrap();
        assert_eq!((d.t, d.len), (at(2023, 5, 1, 12, 34, 0), 16));
        assert_eq!(xmp_text(d, at(2024, 1, 2, 3, 4, 5)), "2024-01-02T03:04");
        let d = parse_xmp(b"2023-05-01").unwrap();
        assert_eq!((d.t.hour, d.len), (12, 10));
        assert_eq!(parse_xmp(b"2023-05"), None);
        assert_eq!(parse_xmp(b"2023-05-01x"), None);
    }

    /// EXIF with a date taken and an XMP packet with two dates.
    fn photo(taken: &str) -> Vec<u8> {
        let tiff = crate::exif::with_date_taken(&crate::exif::empty(), taken.as_bytes().try_into().unwrap()).unwrap();
        let xmp = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:exif="http://ns.adobe.com/exif/1.0/" xmp:CreateDate="2020-01-01T10:00:00+03:00"><exif:DateTimeOriginal> 2020-01-01T10:00:00.12 </exif:DateTimeOriginal></rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        jpeg_with(&[segment(0xe1, &[EXIF, &tiff].concat()), segment(0xe1, &[XMP, xmp.as_bytes()].concat())])
    }

    #[test]
    fn a_jpeg_has_its_dates_moved_in_place() {
        let jpeg = photo("2020:01:01 10:00:00");
        let path = Path::new("a.jpg");
        assert_eq!(survey_bytes(path, &jpeg), Some(at(2020, 1, 1, 10, 0, 0)));
        let (out, after) = changed(path, &jpeg, DAY + 3600, None).unwrap();
        assert_eq!(out.len(), jpeg.len());
        assert_eq!(after, at(2020, 1, 2, 11, 0, 0));
        let text = String::from_utf8_lossy(&out);
        assert!(text.contains("2020:01:02 11:00:00"));
        assert!(text.contains(r#"xmp:CreateDate="2020-01-02T11:00:00+03:00""#));
        assert!(text.contains("> 2020-01-02T11:00:00.12 <"));
        image::load_from_memory(&out).expect("still decodes");
        // Back again, by setting the date it had.
        assert_eq!(changed(path, &out, 0, Some(at(2020, 1, 1, 10, 0, 0))).unwrap().0, jpeg);
    }

    fn survey_bytes(path: &Path, b: &[u8]) -> Option<DateTime> {
        reference(b, &fields(b, &places(path, b).unwrap()))
    }

    #[test]
    fn a_jpeg_without_a_date_is_given_one() {
        let t = at(1999, 12, 31, 23, 59, 58);
        // No EXIF at all.
        let plain = jpeg_with(&[]);
        let (out, after) = changed(Path::new("a.jpg"), &plain, 0, Some(t)).unwrap();
        assert_eq!((after, survey_bytes(Path::new("a.jpg"), &out)), (t, Some(t)));
        image::load_from_memory(&out).expect("still decodes");
        // EXIF without an Exif IFD, and with one.
        for sub in [None, Some((16, 8))] {
            let tiff = crate::exif::tests::tiff(false, &[(0x0112, 6)], sub);
            let jpeg = jpeg_with(&[segment(0xe1, &[EXIF, &tiff].concat())]);
            let (out, _) = changed(Path::new("a.jpg"), &jpeg, 0, Some(t)).unwrap();
            assert_eq!(survey_bytes(Path::new("a.jpg"), &out), Some(t));
            let segments = crate::edit::jpeg_segments(&out).unwrap();
            let (_, _, p, e) = segments.iter().find(|s| s.0 == 0xe1).copied().unwrap();
            assert_eq!(crate::exif::orientation(&out[p + 6..e]), Some(6), "the rest is kept");
        }
        // Not a JPEG.
        assert!(changed(Path::new("a.png"), &png_with(None), 0, Some(t)).is_err());
    }

    /// A PNG with an eXIf chunk holding `exif`, if any.
    fn png_with(exif: Option<&[u8]>) -> Vec<u8> {
        let mut png = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::new(4, 4))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let Some(exif) = exif else { return png };
        let ihdr_end = 8 + 8 + 13 + 4;
        let mut chunk = (exif.len() as u32).to_be_bytes().to_vec();
        chunk.extend(b"eXIf");
        chunk.extend(exif);
        chunk.extend(crc32(&chunk[4..]).to_be_bytes());
        [&png[..ihdr_end], &chunk, &png[ihdr_end..]].concat()
    }

    #[test]
    fn a_png_gets_its_crc_again() {
        assert_eq!(crc32(b"IEND"), 0xae42_6082);
        let tiff = crate::exif::with_date_taken(&crate::exif::empty(), b"2021:06:15 08:00:00").unwrap();
        let png = png_with(Some(&tiff));
        let path = Path::new("a.png");
        let (out, after) = changed(path, &png, -60, None).unwrap();
        assert_eq!(after, at(2021, 6, 15, 7, 59, 0));
        let p = places(path, &out).unwrap();
        let chunk = p.crc[0].clone();
        assert_eq!(out[chunk.end..chunk.end + 4], crc32(&out[chunk]).to_be_bytes());
        image::load_from_memory(&out).expect("still decodes");
    }

    #[test]
    fn found_once() {
        assert_eq!(find_once(b"abcabd", b"abd"), Some(3));
        assert_eq!(find_once(b"abcabc", b"abc"), None);
        assert_eq!(find_once(b"ab", b"abc"), None);
    }

    #[test]
    fn file_dates_follow_the_date_taken() {
        let path = std::env::temp_dir().join(format!("qview-dates-{}.jpg", std::process::id()));
        std::fs::write(&path, photo("2015:07:04 09:30:00")).unwrap();
        let change = Change { shift: 3600, set: None, created: true, modified: true };
        let (before, taken) = apply(&path, change).unwrap();
        assert_eq!(taken, Some(at(2015, 7, 4, 10, 30, 0)));
        let meta = std::fs::metadata(&path).unwrap();
        let want = system_time(at(2015, 7, 4, 10, 30, 0)).unwrap();
        assert_eq!((meta.created().unwrap(), meta.modified().unwrap()), (want, want));
        // The file's dates alone.
        let only = Change { created: true, ..Change::default() };
        let (unchanged, _) = apply(&path, only).unwrap();
        assert!(unchanged.bytes.is_none());
        restore(&before).unwrap();
        let meta = std::fs::metadata(&path).unwrap();
        assert_eq!(meta.modified().ok(), before.modified);
        assert_eq!(survey(&path).taken, Some(at(2015, 7, 4, 9, 30, 0)));
        std::fs::remove_file(&path).unwrap();
    }

    /// `$env:QVIEW_BENCH_FILE="<file>"; cargo test --release dates_file --
    /// --ignored --nocapture`: the dates found in a file, and how long
    /// moving them takes.
    #[test]
    #[ignore]
    fn dates_file() {
        let path = PathBuf::from(std::env::var("QVIEW_BENCH_FILE").expect("QVIEW_BENCH_FILE"));
        let bytes = std::fs::read(&path).unwrap();
        let p = places(&path, &bytes).unwrap();
        println!("{p:?}");
        for f in fields(&bytes, &p) {
            println!("{:?} xmp {} main {}: {}", f.role, f.xmp, f.main, String::from_utf8_lossy(&bytes[f.at.clone()]));
        }
        let start = std::time::Instant::now();
        let result = changed(&path, &bytes, 3600, None).map(|(_, t)| t);
        println!("{result:?} in {:?}", start.elapsed());
    }
}
