//! EXIF metadata (TIFF-structured) read and patched: the orientation, the
//! pixel dimensions and the link to the thumbnail, which change when an
//! image is turned or cropped, and the entries of the kinds of metadata
//! removed (`without`, see `metadata`). Everything else is kept byte for
//! byte.
//!
//! Functions take the TIFF data, which starts with "II" or "MM": what
//! follows "Exif\0\0" in a JPEG's APP1 segment, and what the `image` crate's
//! decoders return as `exif_metadata`.

use crate::metadata::{Kind, Kinds};

const ORIENTATION: u16 = 0x0112;
/// The pointer to the Exif sub-IFD, which holds the pixel dimensions.
const EXIF_IFD: u16 = 0x8769;
const GPS_IFD: u16 = 0x8825;
const INTEROP_IFD: u16 = 0xa005;
const PIXEL_X: u16 = 0xa002;
const PIXEL_Y: u16 = 0xa003;
const MAKER_NOTE: u16 = 0x927c;
/// The thumbnail's JPEG data in IFD1, and its length.
const THUMB_OFFSET: u16 = 0x0201;
const THUMB_LENGTH: u16 = 0x0202;
/// An uncompressed thumbnail's strips, and their lengths.
const STRIP_OFFSETS: u16 = 0x0111;
const STRIP_COUNTS: u16 = 0x0117;
const SHORT: u16 = 3;
const LONG: u16 = 4;

/// Byte order: big endian for "MM", little for "II".
pub(crate) fn big_endian(tiff: &[u8]) -> Option<bool> {
    match tiff.get(..4)? {
        [b'M', b'M', 0, 42] => Some(true),
        [b'I', b'I', 42, 0] => Some(false),
        _ => None,
    }
}

pub(crate) fn u16_at(d: &[u8], big: bool, i: usize) -> Option<u16> {
    let b: [u8; 2] = d.get(i..i + 2)?.try_into().ok()?;
    Some(if big { u16::from_be_bytes(b) } else { u16::from_le_bytes(b) })
}

pub(crate) fn u32_at(d: &[u8], big: bool, i: usize) -> Option<u32> {
    let b: [u8; 4] = d.get(i..i + 4)?.try_into().ok()?;
    Some(if big { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
}

fn u16_bytes(big: bool, v: u16) -> [u8; 2] {
    if big { v.to_be_bytes() } else { v.to_le_bytes() }
}

fn u32_bytes(big: bool, v: u32) -> [u8; 4] {
    if big { v.to_be_bytes() } else { v.to_le_bytes() }
}

/// Offset of the IFD at `ifd` with its entries checked to be in `d`, and
/// their number.
pub(crate) fn ifd_entries(d: &[u8], big: bool, ifd: usize) -> Option<usize> {
    let count = u16_at(d, big, ifd)? as usize;
    // The entries and the offset of the next IFD after them.
    (ifd + 2 + 12 * count + 4 <= d.len()).then_some(count)
}

/// Offset of the 12-byte entry of `tag` in the IFD at `ifd`.
pub(crate) fn entry(d: &[u8], big: bool, ifd: usize, tag: u16) -> Option<usize> {
    let count = ifd_entries(d, big, ifd)?;
    (0..count).map(|k| ifd + 2 + 12 * k).find(|&e| u16_at(d, big, e) == Some(tag))
}

/// The entry at `e` as one value of `kind` (SHORT or LONG), held in the
/// entry itself.
fn set_entry(d: &mut [u8], big: bool, e: usize, kind: u16, value: u32) {
    d[e + 2..e + 4].copy_from_slice(&u16_bytes(big, kind));
    d[e + 4..e + 8].copy_from_slice(&u32_bytes(big, 1));
    let field = if kind == SHORT {
        let [a, b] = u16_bytes(big, value as u16);
        [a, b, 0, 0]
    } else {
        u32_bytes(big, value)
    };
    d[e + 8..e + 12].copy_from_slice(&field);
}

/// The orientation, 1 to 8, if the first IFD has one.
pub fn orientation(tiff: &[u8]) -> Option<u8> {
    let big = big_endian(tiff)?;
    let ifd = u32_at(tiff, big, 4)? as usize;
    let e = entry(tiff, big, ifd, ORIENTATION)?;
    // A SHORT, in the first two bytes of the value field.
    let value = u16_at(tiff, big, e + 8)?;
    (1..=8).contains(&value).then_some(value as u8)
}

/// `tiff` with the orientation `value`. A first IFD without one is copied
/// to the end with the tag added and the header pointed at the copy: every
/// offset in the data stays valid, since nothing moves. None if `tiff` is
/// not readable.
pub fn with_orientation(tiff: &[u8], value: u8) -> Option<Vec<u8>> {
    let big = big_endian(tiff)?;
    let ifd = u32_at(tiff, big, 4)? as usize;
    let count = ifd_entries(tiff, big, ifd)?;
    let mut out = tiff.to_vec();
    if let Some(e) = entry(tiff, big, ifd, ORIENTATION) {
        set_entry(&mut out, big, e, SHORT, value as u32);
        return Some(out);
    }
    let mut entries: Vec<[u8; 12]> =
        (0..count).map(|k| tiff[ifd + 2 + 12 * k..ifd + 14 + 12 * k].try_into().expect("12 bytes")).collect();
    let mut added = [0u8; 12];
    added[..2].copy_from_slice(&u16_bytes(big, ORIENTATION));
    set_entry(&mut added, big, 0, SHORT, value as u32);
    // Entries are sorted by tag.
    let at = entries.iter().position(|e| u16_at(e, big, 0).is_some_and(|t| t > ORIENTATION)).unwrap_or(count);
    entries.insert(at, added);
    let next = u32_at(tiff, big, ifd + 2 + 12 * count)?;
    // IFDs start on a word boundary.
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let moved = u32::try_from(out.len()).ok()?;
    out.extend(u16_bytes(big, entries.len() as u16));
    out.extend(entries.iter().flatten());
    out.extend(u32_bytes(big, next));
    out[4..8].copy_from_slice(&u32_bytes(big, moved));
    Some(out)
}

/// The smallest EXIF with an orientation: for a JPEG that has none.
pub fn minimal(value: u8) -> Vec<u8> {
    let mut out = b"II\x2a\x00\x08\x00\x00\x00\x01\x00".to_vec();
    let mut e = [0u8; 12];
    e[..2].copy_from_slice(&ORIENTATION.to_le_bytes());
    set_entry(&mut e, false, 0, SHORT, value as u32);
    out.extend(e);
    out.extend([0, 0, 0, 0]);
    out
}

/// `tiff` for an image saved anew at `width` x `height`, upright: the
/// orientation 1, the pixel dimensions of the new image, and no link to the
/// thumbnail, which shows the old picture. None if it is not readable.
pub fn for_new_pixels(tiff: &[u8], width: u32, height: u32) -> Option<Vec<u8>> {
    let big = big_endian(tiff)?;
    let ifd = u32_at(tiff, big, 4)? as usize;
    let count = ifd_entries(tiff, big, ifd)?;
    let mut out = tiff.to_vec();
    if let Some(e) = entry(tiff, big, ifd, ORIENTATION) {
        set_entry(&mut out, big, e, SHORT, 1);
    }
    let next = ifd + 2 + 12 * count;
    out[next..next + 4].copy_from_slice(&[0; 4]);
    if let Some(e) = entry(tiff, big, ifd, EXIF_IFD)
        && let Some(sub) = u32_at(tiff, big, e + 8)
    {
        for (tag, value) in [(PIXEL_X, width), (PIXEL_Y, height)] {
            if let Some(e) = entry(tiff, big, sub as usize, tag) {
                // Either type is allowed; a SHORT only while the value fits.
                let short = u16_at(tiff, big, e + 2) == Some(SHORT) && value <= u16::MAX as u32;
                set_entry(&mut out, big, e, if short { SHORT } else { LONG }, value);
            }
        }
    }
    Some(out)
}

/// Which IFD an entry is in: tags mean different things in each.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Ifd {
    /// IFD0, the image's.
    Main,
    Exif,
    Gps,
    Interop,
    /// IFD1, the thumbnail's.
    Thumbnail,
}

/// The IFD the entry of `tag` in `ifd` points at, if it is a pointer.
fn sub_ifd(ifd: Ifd, tag: u16) -> Option<Ifd> {
    match (ifd, tag) {
        (Ifd::Main, EXIF_IFD) => Some(Ifd::Exif),
        (Ifd::Main, GPS_IFD) => Some(Ifd::Gps),
        (Ifd::Exif, INTEROP_IFD) => Some(Ifd::Interop),
        _ => None,
    }
}

/// The kinds of metadata the entry of `tag` in `ifd` holds; none for what
/// reading the image needs (its size, orientation, resolution, colour
/// space, the pointers to the other IFDs). A tag not known here is the
/// camera's, so that removing every kind leaves nothing unknown behind.
fn tag_kinds(ifd: Ifd, tag: u16) -> Kinds {
    let one = Kinds::of;
    match ifd {
        // The GPS clock's date and time are the date's too.
        Ifd::Gps if matches!(tag, 0x0007 | 0x001d) => one(Kind::Location) | one(Kind::Date),
        Ifd::Gps => one(Kind::Location),
        Ifd::Interop | Ifd::Thumbnail => Kinds::NONE,
        Ifd::Main | Ifd::Exif => match tag {
            GPS_IFD => one(Kind::Location),
            // DateTime, DateTimeOriginal, DateTimeDigitized, their offsets
            // from UTC and fractions of a second.
            0x0132 | 0x9003 | 0x9004 | 0x9010..=0x9012 | 0x9290..=0x9292 => one(Kind::Date),
            // DocumentName, ImageDescription, Artist, Copyright,
            // UserComment, Windows' XP tags and rating, the camera's owner.
            0x010d | 0x010e | 0x013b | 0x8298 | 0x9286 | 0x9c9b..=0x9c9f | 0x4746 | 0x4749 | 0xa430 => one(Kind::Author),
            // ProcessingSoftware, Software, HostComputer, ImageUniqueID.
            0x000b | 0x0131 | 0x013c | 0xa420 => one(Kind::Software),
            // XMP, IPTC and Photoshop's resources held in a tag: anything.
            0x02bc | 0x83bb | 0x8649 => Kinds::TEXT,
            0x8773 => one(Kind::Profile),
            0x00fe
            | 0x0100..=0x0103
            | 0x0106
            | 0x0111
            | ORIENTATION
            | 0x0115..=0x011c
            | 0x0128
            | 0x012d
            | 0x013d..=0x0140
            | 0x0152
            | 0x0153
            | THUMB_OFFSET
            | THUMB_LENGTH
            | 0x0211..=0x0214
            | EXIF_IFD
            | INTEROP_IFD
            | 0x9000
            | 0x9101
            | 0xa000..=0xa003
            | 0xa500 => Kinds::NONE,
            _ => one(Kind::Camera),
        },
    }
}

/// Bytes a value of the TIFF type `kind` takes; None for a type not known.
fn type_size(kind: u16) -> Option<usize> {
    match kind {
        1 | 2 | 6 | 7 => Some(1),
        3 | 8 => Some(2),
        4 | 9 | 11 | 13 => Some(4),
        5 | 10 | 12 => Some(8),
        _ => None,
    }
}

/// Where the value of the entry at `e` lies when it does not fit in the
/// entry (more than 4 bytes) and lies within `d`: its offset and length.
fn outside(d: &[u8], big: bool, e: usize) -> Option<(usize, usize)> {
    let size = type_size(u16_at(d, big, e + 2)?)?.checked_mul(u32_at(d, big, e + 4)? as usize)?;
    if size <= 4 {
        return None;
    }
    let at = u32_at(d, big, e + 8)? as usize;
    (at.checked_add(size)? <= d.len()).then_some((at, size))
}

/// The values of the entry at `e`, SHORTs or LONGs (strip offsets and the
/// like), up to a sane number of them.
fn numbers(d: &[u8], big: bool, e: usize) -> Vec<u32> {
    let (Some(kind), Some(count)) = (u16_at(d, big, e + 2), u32_at(d, big, e + 4)) else { return Vec::new() };
    let (size, count) = match kind {
        SHORT => (2, count as usize),
        LONG => (4, count as usize),
        _ => return Vec::new(),
    };
    if count > 65536 {
        return Vec::new();
    }
    let at = if size * count <= 4 { e + 8 } else { u32_at(d, big, e + 8).map_or(usize::MAX, |a| a as usize) };
    (0..count)
        .map_while(|k| if size == 2 { u16_at(d, big, at.checked_add(2 * k)?).map(u32::from) } else { u32_at(d, big, at.checked_add(4 * k)?) })
        .collect()
}

/// The pieces of data an IFD's pair of entries points at (offsets and
/// lengths): a thumbnail's JPEG, or its strips.
fn pieces(d: &[u8], big: bool, ifd: usize, offsets: u16, lengths: u16) -> Vec<(usize, usize)> {
    let (Some(o), Some(l)) = (entry(d, big, ifd, offsets), entry(d, big, ifd, lengths)) else { return Vec::new() };
    numbers(d, big, o).into_iter().zip(numbers(d, big, l)).map(|(o, l)| (o as usize, l as usize)).collect()
}

/// A walk over `src`'s IFDs writing the cleaned data into `out`, which
/// starts as a copy: entries removed from their IFD, their values zeroed.
struct Clean<'a> {
    src: &'a [u8],
    out: Vec<u8>,
    big: bool,
    /// IFDs gone through: a loop in the data is not followed twice.
    seen: Vec<usize>,
}

impl Clean<'_> {
    fn zero(&mut self, at: usize, len: usize) {
        let end = at.saturating_add(len).min(self.out.len());
        if at < end {
            self.out[at..end].fill(0);
        }
    }

    /// The value of the entry at `e`, where it lies outside the entry.
    fn zero_value(&mut self, e: usize) {
        if let Some((at, len)) = outside(self.src, self.big, e) {
            self.zero(at, len);
        }
    }

    /// Take the entries of `remove`'s kinds out of the IFD at `ifd`, of the
    /// kind `kind`, and out of the IFDs it points at; the rest move up, the
    /// link to the next IFD after them.
    fn clean(&mut self, ifd: usize, kind: Ifd, remove: Kinds, depth: u32) -> Option<()> {
        if depth > 4 || self.seen.contains(&ifd) {
            return None;
        }
        self.seen.push(ifd);
        let (src, big) = (self.src, self.big);
        let count = ifd_entries(src, big, ifd)?;
        let mut kept = Vec::with_capacity(count);
        for k in 0..count {
            let e = ifd + 2 + 12 * k;
            let tag = u16_at(src, big, e)?;
            let sub = sub_ifd(kind, tag).and_then(|s| Some((s, u32_at(src, big, e + 8)? as usize)));
            if tag_kinds(kind, tag).meets(remove) {
                self.zero_value(e);
                if let Some((sub, at)) = sub {
                    self.erase(at, sub, depth + 1);
                }
            } else {
                if let Some((sub, at)) = sub {
                    self.clean(at, sub, remove, depth + 1)?;
                }
                kept.push(e);
            }
        }
        if kept.len() < count {
            let size = 2 + 12 * count + 4;
            let mut table = Vec::with_capacity(size);
            table.extend(u16_bytes(big, kept.len() as u16));
            for &e in &kept {
                table.extend(&src[e..e + 12]);
            }
            table.extend(&src[ifd + 2 + 12 * count..ifd + size]);
            table.resize(size, 0);
            self.out[ifd..ifd + size].copy_from_slice(&table);
        }
        Some(())
    }

    /// Zero the IFD at `ifd`, every value it holds, the IFDs it points at,
    /// and a thumbnail's data.
    fn erase(&mut self, ifd: usize, kind: Ifd, depth: u32) {
        if depth > 4 || self.seen.contains(&ifd) {
            return;
        }
        self.seen.push(ifd);
        let (src, big) = (self.src, self.big);
        let Some(count) = ifd_entries(src, big, ifd) else { return };
        for k in 0..count {
            let e = ifd + 2 + 12 * k;
            self.zero_value(e);
            if let Some(tag) = u16_at(src, big, e)
                && let Some(sub) = sub_ifd(kind, tag)
                && let Some(at) = u32_at(src, big, e + 8)
            {
                self.erase(at as usize, sub, depth + 1);
            }
        }
        if kind == Ifd::Thumbnail {
            for (offsets, lengths) in [(THUMB_OFFSET, THUMB_LENGTH), (STRIP_OFFSETS, STRIP_COUNTS)] {
                for (at, len) in pieces(src, big, ifd, offsets, lengths) {
                    self.zero(at, len);
                }
            }
        }
        self.zero(ifd, 2 + 12 * count + 4);
    }
}

/// Past the last byte the IFD at `ifd` (and the chain and the IFDs it
/// points at) still uses in `d`; None when that cannot be told: a value of
/// an unknown type, or a maker's note, whose own offsets may point outside
/// it.
fn used_end(d: &[u8], big: bool, ifd: usize, kind: Ifd, seen: &mut Vec<usize>) -> Option<usize> {
    if seen.len() > 16 || seen.contains(&ifd) {
        return None;
    }
    seen.push(ifd);
    let count = ifd_entries(d, big, ifd)?;
    let mut end = ifd + 2 + 12 * count + 4;
    for k in 0..count {
        let e = ifd + 2 + 12 * k;
        let tag = u16_at(d, big, e)?;
        type_size(u16_at(d, big, e + 2)?)?;
        if tag == MAKER_NOTE {
            return None;
        }
        if let Some((at, len)) = outside(d, big, e) {
            end = end.max(at + len);
        }
        if let Some(sub) = sub_ifd(kind, tag) {
            end = end.max(used_end(d, big, u32_at(d, big, e + 8)? as usize, sub, seen)?);
        }
    }
    if kind == Ifd::Thumbnail {
        for (offsets, lengths) in [(THUMB_OFFSET, THUMB_LENGTH), (STRIP_OFFSETS, STRIP_COUNTS)] {
            for (at, len) in pieces(d, big, ifd, offsets, lengths) {
                end = end.max(at.saturating_add(len).min(d.len()));
            }
        }
    }
    let next = u32_at(d, big, ifd + 2 + 12 * count)? as usize;
    if kind == Ifd::Main && next != 0 {
        end = end.max(used_end(d, big, next, Ifd::Thumbnail, seen)?);
    }
    Some(end)
}

/// `tiff` without the metadata of `remove`'s kinds: their entries are
/// taken out of their IFDs and their values zeroed where they lie, so that
/// every offset left stays valid (a maker's note's own ones too); the GPS
/// IFD goes whole with the location, the thumbnail's IFD and data with the
/// embedded images, and what follows the last byte still used is cut off.
/// None if it is not readable.
pub fn without(tiff: &[u8], remove: Kinds) -> Option<Vec<u8>> {
    let big = big_endian(tiff)?;
    let ifd0 = u32_at(tiff, big, 4)? as usize;
    let mut walk = Clean { src: tiff, out: tiff.to_vec(), big, seen: Vec::new() };
    walk.clean(ifd0, Ifd::Main, remove, 0)?;
    let count = ifd_entries(&walk.out, big, ifd0)?;
    let link = ifd0 + 2 + 12 * count;
    let next = u32_at(&walk.out, big, link)? as usize;
    if remove.has(Kind::Embedded) && next != 0 {
        walk.erase(next, Ifd::Thumbnail, 1);
        walk.out[link..link + 4].fill(0);
    }
    let mut out = walk.out;
    if let Some(end) = used_end(&out, big, ifd0, Ifd::Main, &mut Vec::new()) {
        out.truncate(end.max(8));
    }
    Some(out)
}

/// The kinds of metadata `tiff` holds: of its entries, and the embedded
/// images for a thumbnail's IFD. An unreadable one counts as every kind
/// but the profile.
pub fn kinds(tiff: &[u8]) -> Kinds {
    fn walk(d: &[u8], big: bool, ifd: usize, kind: Ifd, seen: &mut Vec<usize>, found: &mut Kinds) -> Option<()> {
        if seen.len() > 16 || seen.contains(&ifd) {
            return None;
        }
        seen.push(ifd);
        let count = ifd_entries(d, big, ifd)?;
        for k in 0..count {
            let e = ifd + 2 + 12 * k;
            let tag = u16_at(d, big, e)?;
            *found = *found | tag_kinds(kind, tag);
            if let Some(sub) = sub_ifd(kind, tag) {
                walk(d, big, u32_at(d, big, e + 8)? as usize, sub, seen, found)?;
            }
        }
        Some(())
    }
    let Some(big) = big_endian(tiff) else { return Kinds::TEXT | Kinds::of(Kind::Embedded) };
    let Some(ifd0) = u32_at(tiff, big, 4).map(|a| a as usize) else { return Kinds::TEXT | Kinds::of(Kind::Embedded) };
    let mut found = Kinds::NONE;
    if walk(tiff, big, ifd0, Ifd::Main, &mut Vec::new(), &mut found).is_none() {
        return Kinds::TEXT | Kinds::of(Kind::Embedded);
    }
    if has_thumbnail(tiff) {
        found = found | Kinds::of(Kind::Embedded);
    }
    found
}

/// Whether `tiff` has a thumbnail's IFD.
pub fn has_thumbnail(tiff: &[u8]) -> bool {
    let Some(big) = big_endian(tiff) else { return false };
    let Some(ifd0) = u32_at(tiff, big, 4).map(|a| a as usize) else { return false };
    let next = ifd_entries(tiff, big, ifd0).and_then(|n| u32_at(tiff, big, ifd0 + 2 + 12 * n)).unwrap_or(0) as usize;
    next != 0 && ifd_entries(tiff, big, next).is_some_and(|n| n > 0)
}

/// When the picture was taken (DateTimeOriginal, in the Exif IFD).
pub const DATE_TAKEN: u16 = 0x9003;
/// When it was digitised (DateTimeDigitized, in the Exif IFD).
pub const DATE_DIGITIZED: u16 = 0x9004;
/// When the file was last changed (DateTime, in IFD0).
pub const DATE_CHANGED: u16 = 0x0132;
/// The XMP packet a TIFF file keeps in IFD0.
const XMP: u16 = 0x02bc;
const ASCII: u16 = 2;
/// "YYYY:MM:DD HH:MM:SS" and its NUL.
const DATE_LEN: usize = 20;

/// The dates of `tiff`: the tag and where its 19 characters are, for each
/// of DateTime, DateTimeOriginal and DateTimeDigitized in the chain of
/// IFDs (IFD0, the thumbnail's, a TIFF file's other pages) and their Exif
/// IFDs, those that hold a date at all (not blanks or zeros).
pub fn date_fields(tiff: &[u8]) -> Vec<(u16, usize)> {
    let mut found = Vec::new();
    let Some(big) = big_endian(tiff) else { return found };
    let mut seen = Vec::new();
    let add = |ifd: usize, tags: &[u16], found: &mut Vec<(u16, usize)>| {
        for &tag in tags {
            let Some(e) = entry(tiff, big, ifd, tag) else { continue };
            if u16_at(tiff, big, e + 2) != Some(ASCII) || u32_at(tiff, big, e + 4).is_none_or(|n| (n as usize) < DATE_LEN - 1) {
                continue;
            }
            let Some(at) = u32_at(tiff, big, e + 8).map(|a| a as usize) else { continue };
            if tiff.get(at..at + DATE_LEN - 1).is_some_and(|t| crate::dates::parse_exif(t).is_some()) {
                found.push((tag, at));
            }
        }
    };
    let mut ifd = u32_at(tiff, big, 4).unwrap_or(0) as usize;
    while ifd != 0 && seen.len() < 16 && !seen.contains(&ifd) {
        seen.push(ifd);
        let Some(count) = ifd_entries(tiff, big, ifd) else { break };
        add(ifd, &[DATE_CHANGED], &mut found);
        if let Some(sub) = entry(tiff, big, ifd, EXIF_IFD).and_then(|e| u32_at(tiff, big, e + 8)).map(|s| s as usize)
            && !seen.contains(&sub)
            && ifd_entries(tiff, big, sub).is_some()
        {
            seen.push(sub);
            add(sub, &[DATE_TAKEN, DATE_DIGITIZED], &mut found);
        }
        ifd = u32_at(tiff, big, ifd + 2 + 12 * count).unwrap_or(0) as usize;
    }
    found
}

/// Where IFD0 of `tiff` (a TIFF file) keeps its XMP packet.
pub fn xmp_range(tiff: &[u8]) -> Option<std::ops::Range<usize>> {
    let big = big_endian(tiff)?;
    let ifd = u32_at(tiff, big, 4)? as usize;
    let e = entry(tiff, big, ifd, XMP)?;
    let (at, len) = outside(tiff, big, e)?;
    Some(at..at + len)
}

/// TIFF data with nothing in it: an empty IFD0.
pub fn empty() -> Vec<u8> {
    b"II\x2a\x00\x08\x00\x00\x00\x00\x00\x00\x00\x00\x00".to_vec()
}

/// `tiff` given a DateTimeOriginal of `date` ("YYYY:MM:DD HH:MM:SS"): the
/// Exif IFD copied to the end with the entry added, or made there and
/// IFD0 copied with the pointer to it added; the old data stays where it
/// was, so every offset in it stays valid. None if `tiff` is not readable
/// or has one already.
pub fn with_date_taken(tiff: &[u8], date: &[u8; DATE_LEN - 1]) -> Option<Vec<u8>> {
    let big = big_endian(tiff)?;
    let ifd0 = u32_at(tiff, big, 4)? as usize;
    ifd_entries(tiff, big, ifd0)?;
    let mut out = tiff.to_vec();
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let value = u32::try_from(out.len()).ok()?;
    out.extend(date);
    out.push(0);
    let date_entry = new_entry(big, DATE_TAKEN, ASCII, DATE_LEN as u32, value);
    match entry(tiff, big, ifd0, EXIF_IFD) {
        Some(e) => {
            let sub = u32_at(tiff, big, e + 8)? as usize;
            if entry(tiff, big, sub, DATE_TAKEN).is_some() {
                return None;
            }
            let moved = copy_ifd_with(&mut out, tiff, big, sub, date_entry)?;
            out[e + 8..e + 12].copy_from_slice(&u32_bytes(big, moved));
        }
        None => {
            let sub = u32::try_from(out.len()).ok()?;
            out.extend(u16_bytes(big, 1));
            out.extend(date_entry);
            out.extend([0; 4]);
            let pointer = new_entry(big, EXIF_IFD, LONG, 1, sub);
            let moved = copy_ifd_with(&mut out, tiff, big, ifd0, pointer)?;
            out[4..8].copy_from_slice(&u32_bytes(big, moved));
        }
    }
    Some(out)
}

/// A 12-byte IFD entry.
fn new_entry(big: bool, tag: u16, kind: u16, count: u32, field: u32) -> [u8; 12] {
    let mut e = [0u8; 12];
    e[..2].copy_from_slice(&u16_bytes(big, tag));
    e[2..4].copy_from_slice(&u16_bytes(big, kind));
    e[4..8].copy_from_slice(&u32_bytes(big, count));
    e[8..].copy_from_slice(&u32_bytes(big, field));
    e
}

/// Append to `out` a copy of the IFD at `ifd` in `tiff` with `added` among
/// its entries, in the order of their tags; its offset.
fn copy_ifd_with(out: &mut Vec<u8>, tiff: &[u8], big: bool, ifd: usize, added: [u8; 12]) -> Option<u32> {
    let count = ifd_entries(tiff, big, ifd)?;
    let mut entries: Vec<[u8; 12]> =
        (0..count).map(|k| tiff[ifd + 2 + 12 * k..ifd + 14 + 12 * k].try_into().expect("12 bytes")).collect();
    let tag = u16_at(&added, big, 0)?;
    let at = entries.iter().position(|e| u16_at(e, big, 0).is_some_and(|t| t > tag)).unwrap_or(count);
    entries.insert(at, added);
    let next = u32_at(tiff, big, ifd + 2 + 12 * count)?;
    if out.len() % 2 == 1 {
        out.push(0);
    }
    let moved = u32::try_from(out.len()).ok()?;
    out.extend(u16_bytes(big, entries.len() as u16));
    out.extend(entries.iter().flatten());
    out.extend(u32_bytes(big, next));
    Some(moved)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// TIFF data with the given first-IFD entries (SHORT values) and,
    /// with `sub`, an Exif sub-IFD holding the pixel dimensions as LONGs.
    pub fn tiff(big: bool, tags: &[(u16, u16)], sub: Option<(u32, u32)>) -> Vec<u8> {
        let mut out = if big { b"MM\0\x2a".to_vec() } else { b"II\x2a\0".to_vec() };
        out.extend(u32_bytes(big, 8));
        let n = tags.len() + usize::from(sub.is_some());
        out.extend(u16_bytes(big, n as u16));
        let sub_at = 8 + 2 + 12 * n as u32 + 4;
        let mut all: Vec<(u16, u16, u32)> = tags.iter().map(|&(t, v)| (t, SHORT, v as u32)).collect();
        if sub.is_some() {
            all.push((EXIF_IFD, LONG, sub_at));
        }
        all.sort_by_key(|e| e.0);
        for (tag, kind, value) in all {
            let mut e = [0u8; 12];
            e[..2].copy_from_slice(&u16_bytes(big, tag));
            set_entry(&mut e, big, 0, kind, value);
            out.extend(e);
        }
        // A thumbnail IFD would follow; pointed at, though absent.
        out.extend(u32_bytes(big, 0x1234));
        if let Some((w, h)) = sub {
            out.extend(u16_bytes(big, 2));
            for (tag, value) in [(PIXEL_X, w), (PIXEL_Y, h)] {
                let mut e = [0u8; 12];
                e[..2].copy_from_slice(&u16_bytes(big, tag));
                set_entry(&mut e, big, 0, LONG, value);
                out.extend(e);
            }
            out.extend([0; 4]);
        }
        out
    }

    #[test]
    fn orientation_is_read_and_set() {
        for big in [false, true] {
            let t = tiff(big, &[(0x010f, 7), (ORIENTATION, 6)], None);
            assert_eq!(orientation(&t), Some(6));
            let set = with_orientation(&t, 3).unwrap();
            assert_eq!(set.len(), t.len());
            assert_eq!(orientation(&set), Some(3));
            // The other tag is untouched.
            assert_eq!(entry(&set, big, 8, 0x010f).and_then(|e| u16_at(&set, big, e + 8)), Some(7));
        }
        assert_eq!(orientation(b"nonsense"), None);
        assert_eq!(with_orientation(b"nonsense", 1), None);
    }

    #[test]
    fn a_missing_orientation_is_added_in_a_moved_ifd() {
        for big in [false, true] {
            let t = tiff(big, &[(0x010f, 7), (0x0131, 9)], Some((4000, 3000)));
            assert_eq!(orientation(&t), None);
            let set = with_orientation(&t, 8).unwrap();
            assert_eq!(orientation(&set), Some(8));
            // The old data is where it was, the IFD copied after it.
            assert_eq!(&set[8..t.len()], &t[8..]);
            let ifd = u32_at(&set, big, 4).unwrap() as usize;
            assert!(ifd >= t.len() && ifd.is_multiple_of(2));
            let tags: Vec<u16> = (0..4).map(|k| u16_at(&set, big, ifd + 2 + 12 * k).unwrap()).collect();
            assert_eq!(tags, [0x010f, 0x0112, 0x0131, EXIF_IFD]);
            // The link to the next IFD and the sub-IFD's offset are kept.
            assert_eq!(u32_at(&set, big, ifd + 2 + 48), Some(0x1234));
            let sub = entry(&set, big, ifd, EXIF_IFD).and_then(|e| u32_at(&set, big, e + 8)).unwrap();
            assert!(entry(&set, big, sub as usize, PIXEL_X).is_some());
        }
    }

    #[test]
    fn new_pixels_reset_the_orientation_and_dimensions() {
        for big in [false, true] {
            let t = tiff(big, &[(ORIENTATION, 6)], Some((4000, 3000)));
            let new = for_new_pixels(&t, 1200, 70000).unwrap();
            assert_eq!(orientation(&new), Some(1));
            let ifd = 8;
            let count = ifd_entries(&new, big, ifd).unwrap();
            assert_eq!(u32_at(&new, big, ifd + 2 + 12 * count), Some(0), "the thumbnail is unlinked");
            let sub = entry(&new, big, ifd, EXIF_IFD).and_then(|e| u32_at(&new, big, e + 8)).unwrap() as usize;
            let value = |tag| entry(&new, big, sub, tag).and_then(|e| u32_at(&new, big, e + 8));
            assert_eq!((value(PIXEL_X), value(PIXEL_Y)), (Some(1200), Some(70000)));
        }
    }

    #[test]
    fn minimal_exif_reads_back() {
        assert_eq!(orientation(&minimal(6)), Some(6));
        assert_eq!(image::metadata::Orientation::from_exif_chunk(&minimal(6)), Some(image::metadata::Orientation::Rotate90));
    }
}
