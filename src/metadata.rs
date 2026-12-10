//! Metadata by kind: what Remove Metadata (`ui::remove_metadata`) and Save
//! With Options take out of a copy or of the file itself. A kind is what a
//! person asks about (the location, the date, the camera, the author, the
//! software, the embedded images, the colour profile), not a tag: each
//! entry of EXIF, property of XMP, resource and dataset of IPTC and segment
//! of a JPEG has the kinds it tells of, and goes when one of them is
//! removed. What is not known is the camera's, so that removing every kind
//! leaves nothing unknown behind.
//!
//! A JPEG keeps its compressed data. Its EXIF is cleaned in place
//! (`exif::without`) and the properties of its XMP are blanked with
//! spaces, which XMP allows as padding, so that nothing after them moves:
//! the images a phone appends after the end (an HDR gain map, a depth
//! map), which MPF finds by offsets from its own segment, stay as long as
//! nothing between the two moves, their own EXIF and XMP cleaned the same
//! way. Encoded anew, a file carries only EXIF and the ICC profile
//! (`edit::encode_anew`). What is written is read again (`found`) before
//! it is saved: a kind removed and still found is an error.

use std::borrow::Cow;
use std::ops::{BitAnd, BitOr, Range};
use std::path::Path;

/// A kind of metadata, as Remove Metadata lists them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// GPS position, altitude, direction; city and country.
    Location,
    /// When it was taken, digitised, changed.
    Date,
    /// Make, model, lens, serial numbers, exposure, the maker's notes, and
    /// whatever is not known.
    Camera,
    /// Author, copyright, title, description, comment, keywords, people,
    /// rating.
    Author,
    /// The program, the editing history, the document's identifiers.
    Software,
    /// The EXIF thumbnail (which may show the picture before a crop), the
    /// images appended after the end (HDR gain map, depth map, a motion
    /// photo's video).
    Embedded,
    /// The ICC colour profile: the colours' meaning.
    Profile,
}

impl Kind {
    pub const ALL: [Kind; 7] = [Kind::Location, Kind::Date, Kind::Camera, Kind::Author, Kind::Software, Kind::Embedded, Kind::Profile];

    /// Its name in the setting.
    fn id(self) -> &'static str {
        match self {
            Kind::Location => "location",
            Kind::Date => "date",
            Kind::Camera => "camera",
            Kind::Author => "author",
            Kind::Software => "software",
            Kind::Embedded => "embedded",
            Kind::Profile => "profile",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Kind::Location => tr!("Location", "Место съёмки"),
            Kind::Date => tr!("Date and time", "Дата и время"),
            Kind::Camera => tr!("Camera and settings", "Камера и съёмка"),
            Kind::Author => tr!("Author and description", "Автор и описание"),
            Kind::Software => tr!("Software and history", "Программа и история правки"),
            Kind::Embedded => tr!("Embedded images", "Встроенные изображения"),
            Kind::Profile => tr!("Colour profile", "Цветовой профиль"),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Kind::Location => tr!(
                "GPS coordinates, altitude and direction; city and country",
                "Координаты GPS, высота и направление; город и страна"
            ),
            Kind::Date => tr!(
                "When the picture was taken, digitised and changed",
                "Когда снимок сделан, оцифрован и изменён"
            ),
            Kind::Camera => tr!(
                "Make, model, lens, serial numbers, exposure, the maker's notes, and anything not recognised",
                "Производитель, модель, объектив, серийные номера, параметры съёмки, заметки производителя и всё неопознанное"
            ),
            Kind::Author => tr!(
                "Author, copyright, title, description, comment, keywords, people, rating",
                "Автор, авторские права, название, описание, комментарий, ключевые слова, люди на снимке, рейтинг"
            ),
            Kind::Software => tr!(
                "The program, the editing history, the document's identifiers",
                "Программа, история правки, идентификаторы документа"
            ),
            Kind::Embedded => tr!(
                "The thumbnail (it may show the picture before cropping), an HDR gain map, a depth map, a motion photo's video",
                "Миниатюра (может показывать кадр до обрезки), HDR-карта, карта глубины, видео живого фото"
            ),
            Kind::Profile => tr!(
                "The meaning of the colours: without it wide-gamut colours (Display P3, Adobe RGB) are shown wrong",
                "Смысл цветов: без него цвета широкого охвата (Display P3, Adobe RGB) показываются неверно"
            ),
        }
    }
}

/// A set of kinds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Kinds(u8);

impl BitOr for Kinds {
    type Output = Kinds;
    fn bitor(self, other: Kinds) -> Kinds {
        Kinds(self.0 | other.0)
    }
}

impl BitAnd for Kinds {
    type Output = Kinds;
    fn bitand(self, other: Kinds) -> Kinds {
        Kinds(self.0 & other.0)
    }
}

impl Kinds {
    pub const NONE: Kinds = Kinds(0);
    /// What tells of the picture: the location, the date, the camera, the
    /// author and the software.
    pub const TEXT: Kinds = Kinds(0b1_1111);
    /// Everything but the colour profile, the colours' meaning rather than
    /// information about the picture: Remove Metadata's first choice.
    pub const DEFAULT: Kinds = Kinds(0b11_1111);
    pub const ALL: Kinds = Kinds(0b111_1111);

    pub const fn of(kind: Kind) -> Kinds {
        Kinds(1 << kind as u8)
    }

    pub fn has(self, kind: Kind) -> bool {
        self.meets(Kinds::of(kind))
    }

    pub fn with(self, kind: Kind, on: bool) -> Kinds {
        if on { self | Kinds::of(kind) } else { Kinds(self.0 & !Kinds::of(kind).0) }
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Has any of `other`.
    pub fn meets(self, other: Kinds) -> bool {
        self.0 & other.0 != 0
    }

    /// Has all of `other`.
    pub fn contains(self, other: Kinds) -> bool {
        self.0 & other.0 == other.0
    }

    pub fn iter(self) -> impl Iterator<Item = Kind> {
        Kind::ALL.into_iter().filter(move |&k| self.has(k))
    }

    /// As kept in the settings: the kinds' ids, comma-separated.
    pub fn to_setting(self) -> String {
        self.iter().map(Kind::id).collect::<Vec<_>>().join(",")
    }

    pub fn from_setting(text: &str) -> Kinds {
        text.split(',').filter_map(|id| Kind::ALL.into_iter().find(|k| k.id() == id.trim())).fold(Kinds::NONE, |s, k| s | Kinds::of(k))
    }

    /// Added to the name of a copy without them.
    pub fn suffix(self) -> &'static str {
        if self == Kinds::of(Kind::Location) { "_nogps" } else { "_nometa" }
    }

    /// Their names, for a message.
    pub fn names(self) -> String {
        self.iter().map(Kind::name).collect::<Vec<_>>().join(", ")
    }
}

const EXIF: &[u8] = b"Exif\0\0";
const XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const XMP_EXTENSION: &[u8] = b"http://ns.adobe.com/xmp/extension/\0";
/// The extended XMP's GUID, full length and offset after its signature.
const XMP_EXTENSION_HEAD: usize = 32 + 4 + 4;
const ICC: &[u8] = b"ICC_PROFILE\0";
const MPF: &[u8] = b"MPF\0";
const PHOTOSHOP: &[u8] = b"Photoshop 3.0\0";
const JFXX: &[u8] = b"JFXX\0";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// What a JPEG segment before the image data holds.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Part {
    Exif,
    Xmp,
    /// The rest of an XMP too long for one segment.
    ExtendedXmp,
    Icc,
    /// Multi-Picture Format: where the appended images are.
    Mpf,
    /// Photoshop's resources: IPTC, a thumbnail, the resolution.
    Photoshop,
    Comment,
    /// JFIF's thumbnail.
    Jfxx,
    /// Needed to read the image (JFIF, Adobe's colour transform) or not
    /// metadata at all (tables, frame).
    Kept,
    /// Any other application segment: a maker's.
    Other,
}

fn part(code: u8, payload: &[u8]) -> Part {
    match code {
        0xe1 if payload.starts_with(EXIF) => Part::Exif,
        0xe1 if payload.starts_with(XMP) => Part::Xmp,
        0xe1 if payload.starts_with(XMP_EXTENSION) => Part::ExtendedXmp,
        0xe2 if payload.starts_with(ICC) => Part::Icc,
        0xe2 if payload.starts_with(MPF) => Part::Mpf,
        0xed if payload.starts_with(PHOTOSHOP) => Part::Photoshop,
        0xfe => Part::Comment,
        0xe0 if payload.starts_with(JFXX) => Part::Jfxx,
        0xe0 | 0xee => Part::Kept,
        0xe1..=0xef => Part::Other,
        _ => Part::Kept,
    }
}

/// Nothing but zeros and spaces: what cleaning in place leaves.
fn blank(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| b == 0 || b == b' ')
}

/// The kinds of the segment `payload` of `part`; `extended` those of the
/// file's extended XMP.
fn kinds_of(part: Part, payload: &[u8], extended: Kinds) -> Kinds {
    match part {
        Part::Exif if blank(&payload[EXIF.len()..]) => Kinds::NONE,
        Part::Exif => crate::exif::kinds(&payload[EXIF.len()..]),
        Part::Xmp => xmp_found(&payload[XMP.len()..]),
        Part::ExtendedXmp => extended,
        Part::Icc => Kinds::of(Kind::Profile),
        Part::Mpf | Part::Jfxx => Kinds::of(Kind::Embedded),
        Part::Photoshop => photoshop_kinds(&payload[PHOTOSHOP.len()..]),
        Part::Comment | Part::Other if blank(payload) => Kinds::NONE,
        Part::Comment => Kinds::of(Kind::Author),
        Part::Other => Kinds::of(Kind::Camera),
        Part::Kept => Kinds::NONE,
    }
}

/// The kinds of the top-level XMP property `name` of the namespace `ns`.
fn xmp_kinds(ns: &str, name: &str) -> Kinds {
    use Kind::*;
    let one = Kinds::of;
    match ns {
        "http://ns.adobe.com/exif/1.0/" => match name {
            "GPSTimeStamp" | "GPSDateStamp" => one(Location) | one(Date),
            n if n.starts_with("GPS") => one(Location),
            "DateTimeOriginal" | "DateTimeDigitized" | "SubSecTime" | "SubSecTimeOriginal" | "SubSecTimeDigitized" => one(Date),
            "UserComment" => one(Author),
            "PixelXDimension" | "PixelYDimension" | "ColorSpace" | "ExifVersion" | "FlashpixVersion" | "ComponentsConfiguration"
            | "NativeDigest" => Kinds::NONE,
            _ => one(Camera),
        },
        "http://cipa.jp/exif/1.0/" => match name {
            n if n.starts_with("OffsetTime") => one(Date),
            "CameraOwnerName" => one(Author),
            "ImageUniqueID" => one(Software),
            _ => one(Camera),
        },
        "http://ns.adobe.com/tiff/1.0/" => match name {
            "Make" | "Model" => one(Camera),
            "DateTime" => one(Date),
            "Artist" | "Copyright" | "ImageDescription" => one(Author),
            "Software" => one(Software),
            _ => Kinds::NONE,
        },
        "http://ns.adobe.com/exif/1.0/aux/" => one(Camera),
        "http://ns.adobe.com/xap/1.0/" => match name {
            "CreateDate" | "ModifyDate" | "MetadataDate" => one(Date),
            "CreatorTool" => one(Software),
            "Thumbnails" => one(Embedded),
            _ => one(Author),
        },
        "http://ns.adobe.com/photoshop/1.0/" => match name {
            "City" | "State" | "Country" => one(Location),
            "DateCreated" => one(Date),
            "History" | "DocumentAncestors" => one(Software),
            "ColorMode" | "ICCProfile" => Kinds::NONE,
            _ => one(Author),
        },
        "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/" => match name {
            "Location" | "CountryCode" => one(Location),
            _ => one(Author),
        },
        "http://iptc.org/std/Iptc4xmpExt/2008-02-29/" => match name {
            "LocationCreated" | "LocationShown" => one(Location),
            _ => one(Author),
        },
        "http://ns.microsoft.com/photo/1.0/" => match name {
            "DateAcquired" => one(Date),
            _ => one(Author),
        },
        "http://purl.org/dc/elements/1.1/"
        | "http://ns.adobe.com/xap/1.0/rights/"
        | "http://ns.adobe.com/lightroom/1.0/"
        | "http://www.metadataworkinggroup.com/schemas/regions/"
        | "http://ns.microsoft.com/photo/1.2/"
        | "http://ns.useplus.org/ldf/xmp/1.0/" => one(Author),
        "http://ns.adobe.com/xap/1.0/mm/" | "http://ns.adobe.com/camera-raw-settings/1.0/" => one(Software),
        // What finds and shows the images after the end: Ultra HDR's gain
        // map, a motion photo, a depth map.
        "http://ns.google.com/photos/1.0/container/"
        | "http://ns.google.com/photos/1.0/container/item/"
        | "http://ns.adobe.com/hdr-gain-map/1.0/"
        | "http://ns.google.com/photos/1.0/camera/"
        | "http://ns.google.com/photos/1.0/depthmap/"
        | "http://ns.google.com/photos/1.0/image/"
        | "http://ns.apple.com/HDRGainMap/1.0/" => one(Embedded),
        RDF | "http://ns.adobe.com/xmp/note/" | "http://ns.google.com/photos/1.0/panorama/" => Kinds::NONE,
        _ => one(Camera),
    }
}

/// The top-level properties of the XMP packet `text` (those of each
/// `rdf:Description` under `rdf:RDF`, as attributes or elements): their
/// kinds and where they are in it. None if it does not parse.
fn xmp_properties(text: &str) -> Option<Vec<(Kinds, Range<usize>)>> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let mut found = Vec::new();
    let descriptions = doc
        .descendants()
        .filter(|n| n.has_tag_name((RDF, "Description")) && n.parent_element().is_some_and(|p| p.has_tag_name((RDF, "RDF"))));
    for d in descriptions {
        for a in d.attributes() {
            if let Some(ns) = a.namespace() {
                found.push((xmp_kinds(ns, a.name()), a.range()));
            }
        }
        for c in d.children().filter(|c| c.is_element()) {
            found.push((xmp_kinds(c.tag_name().namespace().unwrap_or(""), c.tag_name().name()), c.range()));
        }
    }
    Some(found)
}

/// The XMP packet without the NULs some writers pad it with.
fn xmp_text(xmp: &[u8]) -> Option<&str> {
    std::str::from_utf8(xmp).ok().map(|t| t.trim_end_matches('\0'))
}

/// The kinds the XMP packet `xmp` holds; one that does not parse may hold
/// any.
fn xmp_found(xmp: &[u8]) -> Kinds {
    if blank(xmp) {
        return Kinds::NONE;
    }
    match xmp_text(xmp).and_then(xmp_properties) {
        Some(props) => props.iter().fold(Kinds::NONE, |s, (k, _)| s | *k),
        None => Kinds::TEXT,
    }
}

/// The XMP packet `xmp` with the properties of `remove` blanked with
/// spaces, as long as it was; None when nothing would be left of it, or it
/// does not parse.
fn xmp_without(xmp: &[u8], remove: Kinds) -> Option<Vec<u8>> {
    let props = xmp_text(xmp).and_then(xmp_properties)?;
    if props.iter().all(|(k, _)| k.meets(remove)) {
        return None;
    }
    let mut out = xmp.to_vec();
    for (k, range) in props {
        if k.meets(remove) {
            out[range].fill(b' ');
        }
    }
    Some(out)
}

/// The extended XMP of a JPEG, its pieces put together.
fn extended_xmp(jpeg: &[u8], segments: &[(u8, usize, usize, usize)]) -> Option<Vec<u8>> {
    let mut pieces: Vec<(u32, &[u8])> = segments
        .iter()
        .filter(|&&(code, _, p, e)| part(code, &jpeg[p..e]) == Part::ExtendedXmp)
        .filter_map(|&(_, _, p, e)| {
            let rest = jpeg[p..e].get(XMP_EXTENSION.len()..)?;
            let offset = u32::from_be_bytes(rest.get(36..40)?.try_into().ok()?);
            Some((offset, rest.get(XMP_EXTENSION_HEAD..)?))
        })
        .collect();
    if pieces.is_empty() {
        return None;
    }
    pieces.sort_by_key(|p| p.0);
    Some(pieces.into_iter().flat_map(|p| p.1.iter().copied()).collect())
}

/// The kinds of a JPEG's extended XMP: what it holds (a depth map's or a
/// gain map's data, mostly) and the embedded images; none without one.
fn extended_kinds(jpeg: &[u8], segments: &[(u8, usize, usize, usize)]) -> Kinds {
    extended_xmp(jpeg, segments).map_or(Kinds::NONE, |x| xmp_found(&x) | Kinds::of(Kind::Embedded))
}

/// The kinds of Photoshop's resource `id` but IPTC's (0x0404), read
/// dataset by dataset; none for those of the image (resolution, slices).
fn resource_kinds(id: u16) -> Kinds {
    match id {
        0x0409 | 0x040c => Kinds::of(Kind::Embedded),
        0x040f => Kinds::of(Kind::Profile),
        // EXIF and XMP kept by Photoshop: anything.
        0x0422..=0x0424 => Kinds::TEXT,
        // Caption, copyright flag, URL, URL list.
        0x03f0 | 0x040a | 0x040b | 0x041e => Kinds::of(Kind::Author),
        _ => Kinds::NONE,
    }
}

/// The kinds of the IPTC-IIM dataset `record:number`.
fn iim_kinds(record: u8, number: u8) -> Kinds {
    match (record, number) {
        // The envelope (the character set) and the version.
        (1, _) | (2, 0) => Kinds::NONE,
        (2, 26 | 27 | 90 | 92 | 95 | 100 | 101) => Kinds::of(Kind::Location),
        (2, 30 | 35 | 37 | 38 | 55 | 60 | 62 | 63) => Kinds::of(Kind::Date),
        (2, 65 | 70) => Kinds::of(Kind::Software),
        (2, _) => Kinds::of(Kind::Author),
        _ => Kinds::of(Kind::Camera),
    }
}

/// One of Photoshop's resources: its id, its bytes whole, and its data's range within them.
type Resource<'a> = (u16, &'a [u8], Range<usize>);

/// The 8BIM resources of Photoshop's APP13 `body` (after its signature):
/// each one's id, its bytes whole, and its data's range within them.
fn resources(body: &[u8]) -> Option<Vec<Resource<'_>>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < body.len() && !blank(&body[i..]) {
        if body.get(i..i + 4)? != b"8BIM" {
            return None;
        }
        let id = u16::from_be_bytes(body.get(i + 4..i + 6)?.try_into().ok()?);
        // A Pascal string padded to an even length.
        let name = 1 + *body.get(i + 6)? as usize;
        let at = i + 6 + name + name % 2;
        let size = u32::from_be_bytes(body.get(at..at + 4)?.try_into().ok()?) as usize;
        let data = at + 4;
        let end = data.checked_add(size).filter(|&end| end <= body.len())?;
        let next = (end + size % 2).min(body.len());
        found.push((id, &body[i..next], data - i..end - i));
        i = next;
    }
    Some(found)
}

/// The datasets of IPTC-IIM `data`: record, number, bytes whole. None for
/// one it cannot read (an extended length).
fn datasets(data: &[u8]) -> Option<Vec<(u8, u8, &[u8])>> {
    let mut found = Vec::new();
    let mut i = 0;
    while i < data.len() && !blank(&data[i..]) {
        if data[i] != 0x1c {
            return None;
        }
        let (record, number) = (*data.get(i + 1)?, *data.get(i + 2)?);
        let len = u16::from_be_bytes([*data.get(i + 3)?, *data.get(i + 4)?]) as usize;
        if len & 0x8000 != 0 {
            return None;
        }
        let end = (i + 5 + len).min(data.len());
        found.push((record, number, &data[i..end]));
        i = end;
    }
    Some(found)
}

/// The kinds Photoshop's resources `body` hold.
fn photoshop_kinds(body: &[u8]) -> Kinds {
    let Some(list) = resources(body) else { return Kinds::TEXT | Kinds::of(Kind::Embedded) };
    list.iter().fold(Kinds::NONE, |s, (id, block, data)| {
        s | if *id == 0x0404 {
            datasets(&block[data.clone()]).map_or(Kinds::TEXT, |sets| sets.iter().fold(Kinds::NONE, |s, d| s | iim_kinds(d.0, d.1)))
        } else {
            resource_kinds(*id)
        }
    })
}

/// Photoshop's APP13 `payload` without the resources and IPTC datasets of
/// `remove`; None when none is left, or it cannot be read.
fn photoshop_without(payload: &[u8], remove: Kinds) -> Option<Vec<u8>> {
    let list = resources(&payload[PHOTOSHOP.len()..])?;
    let mut kept: Vec<(u16, Cow<[u8]>)> = Vec::new();
    let mut iptc_changed = false;
    for (id, block, data) in list {
        if id != 0x0404 {
            if !resource_kinds(id).meets(remove) {
                kept.push((id, Cow::Borrowed(block)));
            }
            continue;
        }
        let Some(sets) = datasets(&block[data.clone()]) else {
            if !remove.meets(Kinds::TEXT) {
                kept.push((id, Cow::Borrowed(block)));
            }
            continue;
        };
        let left: Vec<_> = sets.iter().filter(|d| !iim_kinds(d.0, d.1).meets(remove)).collect();
        if left.len() == sets.len() {
            kept.push((id, Cow::Borrowed(block)));
            continue;
        }
        iptc_changed = true;
        // Only the version and the character set: nothing to keep.
        if left.iter().all(|d| iim_kinds(d.0, d.1).is_empty()) {
            continue;
        }
        let left: Vec<u8> = left.iter().flat_map(|d| d.2.iter().copied()).collect();
        let mut new = block[..data.start - 4].to_vec();
        new.extend((left.len() as u32).to_be_bytes());
        new.extend(&left);
        if left.len() % 2 == 1 {
            new.push(0);
        }
        kept.push((id, Cow::Owned(new)));
    }
    // The digest of the IPTC no longer matches it.
    if iptc_changed {
        kept.retain(|(id, _)| *id != 0x0425);
    }
    if kept.is_empty() {
        return None;
    }
    let mut out = PHOTOSHOP.to_vec();
    for (_, block) in kept {
        out.extend(block.iter());
    }
    Some(out)
}

/// The images MPF lists after the first, as offsets and lengths in
/// `jpeg`, its TIFF data starting at `tiff`; None unless each is a JPEG
/// after `end`, the first image's end, within the file.
fn mpf_images(jpeg: &[u8], tiff: usize, end: usize) -> Option<Vec<(usize, usize)>> {
    use crate::exif::{big_endian, entry, u32_at};
    let d = jpeg.get(tiff..)?;
    let big = big_endian(d)?;
    let ifd = u32_at(d, big, 4)? as usize;
    // MPEntry: 16 bytes an image.
    let e = entry(d, big, ifd, 0xb002)?;
    let count = u32_at(d, big, e + 4)? as usize;
    let at = u32_at(d, big, e + 8)? as usize;
    let list = d.get(at..at.checked_add(count)?)?;
    let mut images = Vec::new();
    for item in list.as_chunks::<16>().0 {
        let size = u32_at(item, big, 4)? as usize;
        let offset = u32_at(item, big, 8)? as usize;
        // The first image, this one.
        if offset == 0 {
            continue;
        }
        let start = tiff.checked_add(offset)?;
        if start < end || start.checked_add(size)? > jpeg.len() || jpeg.get(start..start + 2)? != [0xff, 0xd8] {
            return None;
        }
        images.push((start, size));
    }
    Some(images)
}

/// The images a phone appends after the JPEG `jpeg` that MPF lists (an HDR
/// gain map, a depth map): their offsets and lengths.
pub(crate) fn appended_images(jpeg: &[u8]) -> Vec<(usize, usize)> {
    let Some(segments) = crate::edit::jpeg_segments(jpeg) else { return Vec::new() };
    let data = segments.last().map_or(2, |s| s.3);
    let Some(end) = crate::edit::jpeg_end(jpeg, data) else { return Vec::new() };
    let mpf = segments.iter().find(|&&(code, _, p, e)| part(code, &jpeg[p..e]) == Part::Mpf);
    mpf.and_then(|s| mpf_images(jpeg, s.2 + MPF.len(), end)).unwrap_or_default()
}

/// Whether the JPEG segment `code` with `payload` is MPF's.
pub(crate) fn is_mpf(code: u8, payload: &[u8]) -> bool {
    part(code, payload) == Part::Mpf
}

/// An appended JPEG `img` without the metadata of `remove`, as long as it
/// was: EXIF cleaned in place, XMP properties blanked, other segments of
/// those kinds blanked whole. One that cannot be read is zeroed.
fn embedded_without(img: &[u8], remove: Kinds) -> Vec<u8> {
    let Some(segments) = crate::edit::jpeg_segments(img) else { return vec![0; img.len()] };
    let mut out = img.to_vec();
    for (code, _, p, e) in segments {
        let payload = &img[p..e];
        let part = part(code, payload);
        if !kinds_of(part, payload, Kinds::of(Kind::Embedded)).meets(remove) {
            continue;
        }
        match part {
            Part::Exif => {
                let at = p + EXIF.len();
                out[at..e].fill(0);
                if let Some(tiff) = crate::exif::without(&payload[EXIF.len()..], remove).filter(|t| t.len() <= e - at) {
                    out[at..at + tiff.len()].copy_from_slice(&tiff);
                }
            }
            Part::Xmp => {
                let at = p + XMP.len();
                match xmp_without(&payload[XMP.len()..], remove) {
                    Some(xmp) => out[at..e].copy_from_slice(&xmp),
                    None => out[at..e].fill(b' '),
                }
            }
            Part::Photoshop => out[p + PHOTOSHOP.len()..e].fill(0),
            _ => out[p..e].fill(0),
        }
    }
    out
}

/// What becomes of what follows a JPEG's end.
enum Tail {
    Drop,
    Keep,
    /// The images MPF lists, cleaned; the rest zeroed.
    Clean(Vec<(usize, usize)>),
}

/// The JPEG `jpeg` without the metadata of `remove`, its compressed data
/// as it is; None if its segments cannot be read, or one grows past a
/// segment's length. Without every kind but the profile, its EXIF is the
/// orientation alone, when it is not upright, as it always was.
pub fn jpeg_without(jpeg: &[u8], remove: Kinds) -> Option<Vec<u8>> {
    let segments = crate::edit::jpeg_segments(jpeg)?;
    let data = segments.last().map_or(2, |s| s.3);
    let end = crate::edit::jpeg_end(jpeg, data).unwrap_or(jpeg.len());
    let mpf = segments.iter().find(|&&(code, _, p, e)| part(code, &jpeg[p..e]) == Part::Mpf);
    let tail = if end >= jpeg.len() || remove.has(Kind::Embedded) {
        Tail::Drop
    } else if !remove.meets(Kinds::TEXT) {
        Tail::Keep
    } else {
        mpf.and_then(|s| mpf_images(jpeg, s.2 + MPF.len(), end)).map_or(Tail::Drop, Tail::Clean)
    };
    let (mut out, tail) = match rebuild(jpeg, &segments, remove, !matches!(tail, Tail::Drop))? {
        // The images MPF points at are no longer where it says.
        (_, true) => (rebuild(jpeg, &segments, remove, false)?.0, Tail::Drop),
        (out, false) => (out, tail),
    };
    out.extend(&jpeg[data..end]);
    match tail {
        Tail::Drop => {}
        Tail::Keep => out.extend(&jpeg[end..]),
        Tail::Clean(images) => {
            let last = images.iter().map(|&(at, len)| at + len).max().unwrap_or(end);
            let mut appended = vec![0; last - end];
            for (at, len) in images {
                appended[at - end..at - end + len].copy_from_slice(&embedded_without(&jpeg[at..at + len], remove));
            }
            out.extend(appended);
        }
    }
    Some(out)
}

/// The segments of `jpeg` before its image data without the metadata of
/// `remove`, its MPF segment kept if `keep_mpf`; and whether a segment
/// after that one changed its length.
fn rebuild(jpeg: &[u8], segments: &[(u8, usize, usize, usize)], remove: Kinds, keep_mpf: bool) -> Option<(Vec<u8>, bool)> {
    let whole = remove.contains(Kinds::TEXT | Kinds::of(Kind::Embedded));
    let extended = extended_kinds(jpeg, segments);
    let mut out = Vec::with_capacity(jpeg.len());
    out.extend(&jpeg[..2]);
    let (mut after_mpf, mut moved) = (false, false);
    for &(code, s, p, e) in segments {
        let payload = &jpeg[p..e];
        let part = part(code, payload);
        let new: Option<Cow<[u8]>> = match part {
            Part::Mpf => keep_mpf.then_some(Cow::Borrowed(payload)),
            // Without everything: what is left of these is only what
            // repeats the image's own description.
            Part::Exif if whole => {
                let orientation = crate::exif::orientation(&payload[EXIF.len()..]).unwrap_or(1);
                (orientation != 1).then(|| Cow::Owned([EXIF, &crate::exif::minimal(orientation)].concat()))
            }
            Part::Xmp | Part::Photoshop if whole => None,
            _ if !kinds_of(part, payload, extended).meets(remove) => Some(Cow::Borrowed(payload)),
            Part::Exif => crate::exif::without(&payload[EXIF.len()..], remove).map(|t| Cow::Owned([EXIF, &t].concat())),
            Part::Xmp => xmp_without(&payload[XMP.len()..], remove).map(|x| Cow::Owned([XMP, &x].concat())),
            Part::Photoshop => photoshop_without(payload, remove).map(Cow::Owned),
            _ => None,
        };
        let before = out.len();
        match &new {
            Some(new) if **new == *payload => out.extend(&jpeg[s..e]),
            Some(new) => {
                if new.len() == payload.len() {
                    out.extend(&jpeg[s..p]);
                } else {
                    out.extend([0xff, code]);
                    out.extend(u16::try_from(new.len() + 2).ok()?.to_be_bytes());
                }
                out.extend(new.iter());
            }
            None => {}
        }
        moved |= after_mpf && out.len() - before != e - s;
        after_mpf |= part == Part::Mpf && new.is_some();
    }
    Some((out, moved))
}

/// The kinds of metadata the file `bytes` holds, as saving would carry
/// them: a JPEG's segments and appended images; of anything else, the EXIF
/// and the profile its decoder gives (`edit::source_metadata`). `path`
/// helps tell the format.
pub fn found(path: &Path, bytes: &[u8]) -> Kinds {
    if bytes.starts_with(&[0xff, 0xd8]) {
        return found_jpeg(bytes);
    }
    let (exif, icc) = crate::edit::source_metadata(path, bytes);
    let exif = exif.map_or(Kinds::NONE, |e| crate::exif::kinds(&e));
    if icc.is_some() { exif | Kinds::of(Kind::Profile) } else { exif }
}

fn found_jpeg(jpeg: &[u8]) -> Kinds {
    let Some(segments) = crate::edit::jpeg_segments(jpeg) else { return Kinds::ALL };
    let extended = extended_kinds(jpeg, &segments);
    let kinds = |img: &[u8], segments: &[(u8, usize, usize, usize)], extended| {
        segments.iter().fold(Kinds::NONE, |s, &(code, _, p, e)| s | kinds_of(part(code, &img[p..e]), &img[p..e], extended))
    };
    let mut found = kinds(jpeg, &segments, extended);
    let data = segments.last().map_or(2, |s| s.3);
    if let Some(end) = crate::edit::jpeg_end(jpeg, data)
        && !jpeg[end..].iter().all(|&b| b == 0)
    {
        found = found | Kinds::of(Kind::Embedded);
        let mpf = segments.iter().find(|&&(code, _, p, e)| part(code, &jpeg[p..e]) == Part::Mpf);
        for (at, len) in mpf.and_then(|s| mpf_images(jpeg, s.2 + MPF.len(), end)).unwrap_or_default() {
            let img = &jpeg[at..at + len];
            if let Some(segments) = crate::edit::jpeg_segments(img) {
                found = found | kinds(img, &segments, Kinds::NONE);
            }
        }
    }
    found
}

/// What Remove Metadata shows of a file: the kinds it holds and, for some,
/// what they say.
#[derive(Clone, Debug, Default)]
pub struct Survey {
    pub kinds: Kinds,
    /// By kind (`Kind as usize`): what it holds, in short.
    pub details: [Option<String>; 7],
}

/// Read what `path` holds. Windows' codecs may read its header, so the
/// calling thread has COM initialised.
pub fn survey(path: &Path) -> Survey {
    let Ok(bytes) = std::fs::read(path) else { return Survey::default() };
    let kinds = found(path, &bytes);
    let info = crate::info::read(path);
    let x = &info.exif;
    let mut details: [Option<String>; 7] = Default::default();
    details[Kind::Location as usize] = x.gps.map(|g| format!("{:.5}, {:.5}", g.latitude, g.longitude));
    details[Kind::Date as usize] = x.taken.and_then(crate::win::date_time);
    let camera = crate::format::camera(x.make.as_deref(), x.model.as_deref());
    details[Kind::Camera as usize] = match (camera, &x.lens) {
        (Some(c), Some(l)) => Some(format!("{c}, {l}")),
        (c, l) => c.or_else(|| l.clone()),
    };
    details[Kind::Author as usize] = [&x.artist, &x.title, &x.comment, &x.keywords, &x.copyright]
        .into_iter()
        .find_map(Clone::clone)
        .or_else(|| x.rating.filter(|&r| r > 0).map(|r| "★".repeat(r.min(5) as usize)));
    details[Kind::Software as usize] = x.software.clone();
    details[Kind::Embedded as usize] = embedded_detail(&bytes);
    details[Kind::Profile as usize] = info.profile.clone();
    Survey { kinds, details }
}

/// The embedded images of a JPEG, in words.
fn embedded_detail(jpeg: &[u8]) -> Option<String> {
    let segments = crate::edit::jpeg_segments(jpeg)?;
    let thumbnail = segments.iter().any(|&(code, _, p, e)| {
        let payload = &jpeg[p..e];
        match part(code, payload) {
            Part::Exif => crate::exif::has_thumbnail(&payload[EXIF.len()..]),
            Part::Jfxx => true,
            Part::Photoshop => photoshop_kinds(&payload[PHOTOSHOP.len()..]).has(Kind::Embedded),
            _ => false,
        }
    });
    let data = segments.last().map_or(2, |s| s.3);
    let end = crate::edit::jpeg_end(jpeg, data).filter(|&end| !jpeg[end..].iter().all(|&b| b == 0));
    let mpf = segments.iter().find(|&&(code, _, p, e)| part(code, &jpeg[p..e]) == Part::Mpf);
    let images = end.map(|end| mpf.and_then(|s| mpf_images(jpeg, s.2 + MPF.len(), end)).map_or(0, |i| i.len()));
    let mut parts = Vec::new();
    if thumbnail {
        parts.push(tr!("thumbnail".to_string(), "миниатюра".to_string()));
    }
    match images {
        Some(0) => parts.push(tr!("data after the image".to_string(), "данные после изображения".to_string())),
        Some(n) => parts.push(tr!(format!("appended images: {n}"), format!("вложенных изображений: {n}"))),
        None => {}
    }
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::exif::tests::tiff;

    /// An APP segment of `code` holding `payload`.
    pub fn segment(code: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0xff, code];
        out.extend(((payload.len() + 2) as u16).to_be_bytes());
        out.extend(payload);
        out
    }

    /// A small JPEG with `segments` after its SOI.
    pub fn jpeg_with(segments: &[Vec<u8>]) -> Vec<u8> {
        let mut plain = Vec::new();
        image::DynamicImage::ImageRgb8(image::RgbImage::from_fn(16, 8, |x, _| image::Rgb([(x * 15) as u8, 90, 200])))
            .write_to(&mut std::io::Cursor::new(&mut plain), image::ImageFormat::Jpeg)
            .unwrap();
        let mut out = plain[..2].to_vec();
        for s in segments {
            out.extend(s);
        }
        out.extend(&plain[2..]);
        out
    }

    /// EXIF with a GPS IFD, a date, a make and an artist, in either order.
    pub fn exif_payload(big: bool) -> Vec<u8> {
        // Tags with SHORT values; the GPS pointer added by hand below.
        let mut t = tiff(big, &[(0x010f, 1), (0x0112, 6), (0x0132, 2), (0x013b, 3)], Some((16, 8)));
        // Append a GPS IFD with one entry (latitude ref, ASCII in place).
        let gps_at = t.len() as u32;
        let n = |v: u16| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        let l = |v: u32| if big { v.to_be_bytes() } else { v.to_le_bytes() };
        t.extend(n(1));
        t.extend(n(1));
        t.extend(n(2));
        t.extend(l(2));
        t.extend(*b"N\0\0\0");
        t.extend(l(0));
        // Point IFD0's last entry at it: add the pointer by rebuilding IFD0
        // is complex, so the test replaces the artist's entry with it.
        let count = crate::exif::ifd_entries(&t, big, 8).unwrap();
        let e = (0..count).map(|k| 8 + 2 + 12 * k).find(|&e| crate::exif::u16_at(&t, big, e) == Some(0x013b)).unwrap();
        t[e..e + 2].copy_from_slice(&n(0x8825));
        t[e + 2..e + 4].copy_from_slice(&n(4));
        t[e + 4..e + 8].copy_from_slice(&l(1));
        t[e + 8..e + 12].copy_from_slice(&l(gps_at));
        [EXIF, &t].concat()
    }

    #[test]
    fn exif_entries_go_by_kind() {
        for big in [false, true] {
            let payload = exif_payload(big);
            let tiff = &payload[EXIF.len()..];
            let kinds = crate::exif::kinds(tiff);
            assert!(kinds.has(Kind::Location) && kinds.has(Kind::Date) && kinds.has(Kind::Camera), "{kinds:?}");
            assert!(crate::exif::has_thumbnail(tiff) || !kinds.has(Kind::Embedded));
            // Without the location: the GPS IFD and its pointer gone, the
            // rest where it was.
            let clean = crate::exif::without(tiff, Kinds::of(Kind::Location)).unwrap();
            let left = crate::exif::kinds(&clean);
            assert!(!left.has(Kind::Location) && left.has(Kind::Date) && left.has(Kind::Camera), "{left:?}");
            assert_eq!(crate::exif::orientation(&clean), Some(6));
            assert!(!clean.windows(2).any(|w| w == b"N\0"), "the GPS value is zeroed");
            // Without the date and the camera too.
            let clean = crate::exif::without(tiff, Kinds::TEXT).unwrap();
            assert_eq!(crate::exif::kinds(&clean) & Kinds::TEXT, Kinds::NONE);
            assert_eq!(crate::exif::orientation(&clean), Some(6));
        }
    }

    /// `QVIEW_BENCH_FILE`: the kinds a file holds, then what is left and
    /// the length after each kind is removed, and the time it took.
    #[test]
    #[ignore = "needs QVIEW_BENCH_FILE"]
    fn metadata_file() {
        let path = std::path::PathBuf::from(std::env::var("QVIEW_BENCH_FILE").expect("QVIEW_BENCH_FILE"));
        let bytes = std::fs::read(&path).unwrap();
        println!("{}: {} bytes, holds {:?}", path.display(), bytes.len(), found(&path, &bytes));
        println!("{:?}", survey(&path).details);
        if !bytes.starts_with(&[0xff, 0xd8]) {
            return;
        }
        for remove in Kind::ALL.map(Kinds::of).into_iter().chain([Kinds::DEFAULT, Kinds::ALL]) {
            let start = std::time::Instant::now();
            let out = jpeg_without(&bytes, remove).expect("readable");
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let left = found_jpeg(&out);
            println!("without {remove:?}: {} bytes, {ms:.1} ms, holds {left:?}", out.len());
            assert!(!left.meets(remove));
            assert_eq!(image::load_from_memory(&out).unwrap().to_rgb8(), image::load_from_memory(&bytes).unwrap().to_rgb8());
        }
    }

    #[test]
    fn settings_round_trip() {
        for kinds in [Kinds::NONE, Kinds::DEFAULT, Kinds::ALL, Kinds::of(Kind::Location)] {
            assert_eq!(Kinds::from_setting(&kinds.to_setting()), kinds);
        }
        assert_eq!(Kinds::from_setting("date, nonsense"), Kinds::of(Kind::Date));
        assert_eq!(Kinds::of(Kind::Location).suffix(), "_nogps");
        assert_eq!(Kinds::DEFAULT.suffix(), "_nometa");
    }

    const XMP_TEXT: &str = concat!(
        "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>",
        "<x:xmpmeta xmlns:x='adobe:ns:meta/'><rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>",
        "<rdf:Description rdf:about='' xmlns:exif='http://ns.adobe.com/exif/1.0/' xmlns:tiff='http://ns.adobe.com/tiff/1.0/'",
        " xmlns:dc='http://purl.org/dc/elements/1.1/' xmlns:xmp='http://ns.adobe.com/xap/1.0/'",
        " exif:GPSLatitude='55,45.07N' tiff:Orientation='6' xmp:CreateDate='2024-05-12T14:31:00'>",
        "<exif:GPSLongitude>37,37.1E</exif:GPSLongitude>",
        "<dc:creator><rdf:Seq><rdf:li>Someone</rdf:li></rdf:Seq></dc:creator>",
        "</rdf:Description></rdf:RDF></x:xmpmeta>",
        "<?xpacket end='w'?>"
    );

    #[test]
    fn xmp_properties_are_blanked_in_place() {
        let xmp = XMP_TEXT.as_bytes();
        let found = xmp_found(xmp);
        assert_eq!(found, Kinds::of(Kind::Location) | Kinds::of(Kind::Date) | Kinds::of(Kind::Author));
        let out = xmp_without(xmp, Kinds::of(Kind::Location)).unwrap();
        assert_eq!(out.len(), xmp.len());
        let text = std::str::from_utf8(&out).unwrap();
        assert!(!text.contains("GPS") && text.contains("Someone") && text.contains("tiff:Orientation='6'"), "{text}");
        assert_eq!(xmp_found(&out), Kinds::of(Kind::Date) | Kinds::of(Kind::Author));
        // Every kind: only the orientation is left, so it stays.
        let out = xmp_without(xmp, Kinds::ALL).unwrap();
        assert_eq!(xmp_found(&out), Kinds::NONE);
        // Not XML: dropped.
        assert_eq!(xmp_without(b"<x:xmpmeta", Kinds::ALL), None);
        assert_eq!(xmp_found(b"<x:xmpmeta"), Kinds::TEXT);
    }

    /// IPTC with a city, a byline and the version, plus its digest.
    fn photoshop_payload() -> Vec<u8> {
        let mut iim = Vec::new();
        for (number, value) in [(0u8, &b"\x00\x04"[..]), (90, b"Moscow"), (80, b"Someone")] {
            iim.extend([0x1c, 2, number]);
            iim.extend((value.len() as u16).to_be_bytes());
            iim.extend(value);
        }
        let mut out = PHOTOSHOP.to_vec();
        for (id, data) in [(0x0404u16, iim), (0x0425, vec![0; 16]), (0x03ed, vec![0; 16])] {
            out.extend(b"8BIM");
            out.extend(id.to_be_bytes());
            out.extend([0, 0]);
            out.extend((data.len() as u32).to_be_bytes());
            out.extend(&data);
            if data.len() % 2 == 1 {
                out.push(0);
            }
        }
        out
    }

    #[test]
    fn iptc_datasets_go_by_kind() {
        let payload = photoshop_payload();
        assert_eq!(photoshop_kinds(&payload[PHOTOSHOP.len()..]), Kinds::of(Kind::Location) | Kinds::of(Kind::Author));
        let out = photoshop_without(&payload, Kinds::of(Kind::Location)).unwrap();
        let ids: Vec<u16> = resources(&out[PHOTOSHOP.len()..]).unwrap().iter().map(|r| r.0).collect();
        assert_eq!(ids, [0x0404, 0x03ed], "the digest goes with the change");
        assert!(!out.windows(6).any(|w| w == b"Moscow") && out.windows(7).any(|w| w == b"Someone"));
        assert_eq!(photoshop_kinds(&out[PHOTOSHOP.len()..]), Kinds::of(Kind::Author));
        // Without the author too, only the resolution is left.
        let out = photoshop_without(&payload, Kinds::TEXT).unwrap();
        let ids: Vec<u16> = resources(&out[PHOTOSHOP.len()..]).unwrap().iter().map(|r| r.0).collect();
        assert_eq!(ids, [0x03ed]);
    }

    /// An MPF segment pointing at one image `size` bytes long, `offset`
    /// bytes from its TIFF header.
    fn mpf_segment(offset: u32, size: u32) -> Vec<u8> {
        let mut t = b"MM\0\x2a\0\0\0\x08".to_vec();
        t.extend(1u16.to_be_bytes());
        // MPEntry, UNDEFINED, two entries' bytes, at the data after the IFD.
        t.extend(0xb002u16.to_be_bytes());
        t.extend(7u16.to_be_bytes());
        t.extend(32u32.to_be_bytes());
        t.extend((8 + 2 + 12 + 4u32).to_be_bytes());
        t.extend(0u32.to_be_bytes());
        // The first image (offset 0), then the appended one.
        t.extend([0u8; 16]);
        t.extend(0u32.to_be_bytes());
        t.extend(size.to_be_bytes());
        t.extend(offset.to_be_bytes());
        t.extend([0u8; 4]);
        segment(0xe2, &[MPF, &t].concat())
    }

    /// A phone's photo: EXIF with GPS, XMP with GPS, an MPF segment, the
    /// segments `after` it, and an appended image with GPS of its own in
    /// its EXIF.
    fn phone_photo(after: &[Vec<u8>]) -> Vec<u8> {
        let exif = segment(0xe1, &exif_payload(false));
        let xmp = segment(0xe1, &[XMP, XMP_TEXT.as_bytes()].concat());
        let appended = jpeg_with(&[segment(0xe1, &exif_payload(true))]);
        let build = |mpf: Vec<u8>| {
            let mut segments = vec![exif.clone(), xmp.clone(), mpf];
            segments.extend(after.iter().cloned());
            jpeg_with(&segments)
        };
        // The MPF segment's length is fixed, so its offset can be found
        // from a first build.
        let first = build(mpf_segment(0, appended.len() as u32));
        let tiff_at = 2 + exif.len() + xmp.len() + 4 + MPF.len();
        let mut out = build(mpf_segment((first.len() - tiff_at) as u32, appended.len() as u32));
        out.extend(&appended);
        out
    }

    /// The images MPF lists in `jpeg`.
    fn appended(jpeg: &[u8]) -> Option<Vec<(usize, usize)>> {
        let segments = crate::edit::jpeg_segments(jpeg).unwrap();
        let s = segments.iter().find(|s| part(s.0, &jpeg[s.2..s.3]) == Part::Mpf)?;
        let data = segments.last().unwrap().3;
        mpf_images(jpeg, s.2 + MPF.len(), crate::edit::jpeg_end(jpeg, data).unwrap())
    }

    #[test]
    fn a_phone_photo_loses_its_location_and_keeps_its_appended_image() {
        let photo = phone_photo(&[]);
        assert_eq!(appended(&photo).map(|i| i.len()), Some(1));
        let found = found_jpeg(&photo);
        assert!(found.contains(Kinds::of(Kind::Location) | Kinds::of(Kind::Embedded)), "{found:?}");
        assert!(embedded_detail(&photo).is_some());
        let out = jpeg_without(&photo, Kinds::of(Kind::Location)).unwrap();
        assert_eq!(out.len(), photo.len(), "cleaned in place");
        let left = found_jpeg(&out);
        assert!(!left.has(Kind::Location) && left.has(Kind::Embedded) && left.has(Kind::Date), "{left:?}");
        // The appended image is where MPF says, its GPS gone too.
        let images = appended(&out).unwrap();
        assert_eq!(images.len(), 1);
        let (at, len) = images[0];
        let img = &out[at..at + len];
        let segments = crate::edit::jpeg_segments(img).unwrap();
        let &(_, _, p, e) = segments.iter().find(|s| part(s.0, &img[s.2..s.3]) == Part::Exif).unwrap();
        let kinds = crate::exif::kinds(&img[p + EXIF.len()..e]);
        assert!(!kinds.has(Kind::Location) && kinds.has(Kind::Date), "{kinds:?}");
        assert_eq!(image::load_from_memory(&out).unwrap().to_rgb8(), image::load_from_memory(&photo).unwrap().to_rgb8());
        // With the embedded images: the tail and MPF gone.
        let out = jpeg_without(&photo, Kinds::of(Kind::Location) | Kinds::of(Kind::Embedded)).unwrap();
        assert!(out.len() < photo.len());
        assert!(!found_jpeg(&out).meets(Kinds::of(Kind::Location) | Kinds::of(Kind::Embedded)));
        // Everything but the profile: the orientation alone.
        let out = jpeg_without(&photo, Kinds::DEFAULT).unwrap();
        assert_eq!(found_jpeg(&out), Kinds::NONE);
        let segments = crate::edit::jpeg_segments(&out).unwrap();
        let exif: Vec<_> = segments.iter().filter(|s| s.0 == 0xe1).collect();
        assert_eq!(exif.len(), 1);
        assert_eq!(&out[exif[0].2 + EXIF.len()..exif[0].3], crate::exif::minimal(6));
    }

    #[test]
    fn a_segment_that_moves_after_mpf_drops_the_tail() {
        // A comment after MPF: removing it would move the appended image.
        let with_comment = phone_photo(&[segment(0xfe, b"by someone")]);
        assert!(appended(&with_comment).is_some());
        let out = jpeg_without(&with_comment, Kinds::of(Kind::Author)).unwrap();
        assert!(!found_jpeg(&out).has(Kind::Embedded), "the tail went, MPF with it");
        // Removing what lies before MPF keeps it.
        let out = jpeg_without(&with_comment, Kinds::of(Kind::Location)).unwrap();
        assert!(found_jpeg(&out).has(Kind::Embedded));
    }
}
