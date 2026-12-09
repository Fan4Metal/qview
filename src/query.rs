//! The gallery's filter (`App::name_filter`): words of the names and masks
//! with `*` and `?`, and terms of the images' properties (`type:png`,
//! `>5mb`, `size:1mb..5mb`, `date:2024-05`, `taken:2023`, `created:`,
//! `width:`, `height:`, `mp:`, `portrait`, `landscape`, `square`,
//! `rating:>=3`), every one of which must hold; `-` before a term turns it
//! round. The keys may be written in Russian too. What the listing does
//! not carry is read by [`Reading`] on threads, only what the query asks
//! for, and kept in `App::props` as [`Props`].

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, mpsc};

/// What of an image's properties a query needs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Need {
    /// The size and the dates of the file.
    pub stat: bool,
    /// The image's upright size, from its header.
    pub dims: bool,
    /// The date taken and the rating, from its metadata.
    pub exif: bool,
}

impl Need {
    pub fn any(self) -> bool {
        self.stat || self.dims || self.exif
    }

    /// What of `self` is not in `props` yet.
    pub fn missing(self, props: Option<&Props>) -> Need {
        let p = props.copied().unwrap_or_default();
        Need { stat: self.stat && p.stat.is_none(), dims: self.dims && p.dims.is_none(), exif: self.exif && p.exif.is_none() }
    }
}

/// The size of a file and its dates, local days as `yyyymmdd`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stat {
    pub size: u64,
    pub modified: Option<u32>,
    pub created: Option<u32>,
}

/// The date taken (a local day as `yyyymmdd`) and Windows' rating (0:
/// none) of an image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exif {
    pub taken: Option<u32>,
    pub rating: u32,
}

/// What is known of an image's properties: None for what has not been
/// read. `dims` is Some(None) when its header could not be read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Props {
    pub stat: Option<Stat>,
    pub dims: Option<Option<(u32, u32)>>,
    pub exif: Option<Exif>,
}

impl Props {
    /// What `other` has read, added to what is known.
    pub fn merge(&mut self, other: Props) {
        self.stat = other.stat.or(self.stat);
        self.dims = other.dims.or(self.dims);
        self.exif = other.exif.or(self.exif);
    }
}

/// A filter as typed: its terms, and the words not understood (left out).
#[derive(Clone, Debug, Default)]
pub struct Query {
    terms: Vec<Term>,
    pub unknown: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Term {
    not: bool,
    test: Test,
}

#[derive(Clone, Debug, PartialEq)]
enum Test {
    /// A part of the name as shown (with the folders under the one listed
    /// when the sub-folders are), lower case.
    Name(String),
    /// A mask of the file name, lower case.
    Mask(Vec<char>),
    /// Extensions, lower case.
    Type(Vec<String>),
    Size(Span),
    Date(When, Span),
    Width(Span),
    Height(Span),
    Pixels(Span),
    Shape(Shape),
    Rating(Span),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum When {
    Modified,
    Created,
    /// The date taken, else the date modified (as the sort by it).
    Taken,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shape {
    Portrait,
    Landscape,
    Square,
}

impl Shape {
    /// Within 1% the sides count as equal.
    fn fits(self, w: u32, h: u32) -> bool {
        let (w, h) = (w as u64, h as u64);
        match self {
            Shape::Portrait => h * 100 > w * 101,
            Shape::Landscape => w * 100 > h * 101,
            Shape::Square => h * 100 <= w * 101 && w * 100 <= h * 101,
        }
    }
}

/// Values from `lo` to `hi`, both included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Span {
    lo: u64,
    hi: u64,
}

impl Span {
    fn has(self, v: u64) -> bool {
        self.lo <= v && v <= self.hi
    }
}

impl Query {
    pub fn parse(text: &str) -> Query {
        let mut query = Query::default();
        for word in text.split_whitespace() {
            match term(word) {
                Some(t) => query.terms.push(t),
                None => query.unknown.push(word.to_string()),
            }
        }
        query
    }

    /// No term: everything passes.
    pub fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }

    /// What of the images' properties the terms need.
    pub fn needs(&self) -> Need {
        let mut need = Need::default();
        for t in &self.terms {
            match t.test {
                Test::Size(_) | Test::Date(When::Modified | When::Created, _) => need.stat = true,
                Test::Date(When::Taken, _) => {
                    need.stat = true;
                    need.exif = true;
                }
                Test::Width(_) | Test::Height(_) | Test::Pixels(_) | Test::Shape(_) => need.dims = true,
                Test::Rating(_) => need.exif = true,
                Test::Name(_) | Test::Mask(_) | Test::Type(_) => {}
            }
        }
        need
    }

    /// Only words of the names and masks: the sub-folders' cells are
    /// filtered by them too, while any other term leaves no folder.
    pub fn names_only(&self) -> bool {
        self.terms.iter().all(|t| matches!(t.test, Test::Name(_) | Test::Mask(_)))
    }

    /// Whether the image `path`, shown as `shown`, passes; None when a
    /// property it needs is not known yet.
    pub fn matches(&self, shown: &str, path: &Path, props: Option<&Props>) -> Option<bool> {
        let shown = shown.to_lowercase();
        let name = shown.rsplit(['\\', '/']).next().unwrap_or(&shown);
        let mut known = true;
        for t in &self.terms {
            match t.test.holds(&shown, name, path, props) {
                Some(holds) if holds == t.not => return Some(false),
                Some(_) => {}
                None => known = false,
            }
        }
        known.then_some(true)
    }
}

impl Test {
    fn holds(&self, shown: &str, name: &str, path: &Path, props: Option<&Props>) -> Option<bool> {
        let p = props.copied().unwrap_or_default();
        let day = |d: Option<u32>, s: &Span| d.is_some_and(|d| s.has(d as u64));
        let dims = |f: &dyn Fn(u32, u32) -> bool| p.dims.map(|d| d.is_some_and(|(w, h)| f(w, h)));
        Some(match self {
            Test::Name(word) => shown.contains(word.as_str()),
            Test::Mask(mask) => crate::folder::wildcard(mask, &name.chars().collect::<Vec<_>>()),
            Test::Type(exts) => {
                let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                exts.contains(&ext)
            }
            Test::Size(s) => s.has(p.stat?.size),
            Test::Date(When::Modified, s) => day(p.stat?.modified, s),
            Test::Date(When::Created, s) => day(p.stat?.created, s),
            Test::Date(When::Taken, s) => {
                let (exif, stat) = (p.exif?, p.stat?);
                day(exif.taken.or(stat.modified), s)
            }
            Test::Width(s) => dims(&|w, _| s.has(w as u64))?,
            Test::Height(s) => dims(&|_, h| s.has(h as u64))?,
            Test::Pixels(s) => dims(&|w, h| s.has(w as u64 * h as u64))?,
            Test::Shape(shape) => dims(&|w, h| shape.fits(w, h))?,
            Test::Rating(s) => s.has(p.exif?.rating as u64),
        })
    }
}

/// One word of the filter as a term; None when it is not understood.
fn term(word: &str) -> Option<Term> {
    let lower = word.to_lowercase();
    match lower.strip_prefix('-').filter(|rest| !rest.is_empty()) {
        Some(rest) => Some(Term { not: true, test: test(rest)? }),
        None => Some(Term { not: false, test: test(&lower)? }),
    }
}

fn test(word: &str) -> Option<Test> {
    if let Some((key, value)) = word.split_once(':') {
        return Some(match key {
            "name" | "имя" => name(value)?,
            "type" | "тип" => Test::Type(types(value)?),
            "size" | "размер" => Test::Size(span(value, size, false)?),
            "date" | "modified" | "дата" | "изменён" | "изменен" => Test::Date(When::Modified, span(value, day, true)?),
            "created" | "создан" => Test::Date(When::Created, span(value, day, true)?),
            "taken" | "снят" | "снято" | "съёмка" | "съемка" => Test::Date(When::Taken, span(value, day, true)?),
            "width" | "ширина" => Test::Width(span(value, whole, false)?),
            "height" | "высота" => Test::Height(span(value, whole, false)?),
            "mp" | "мп" => Test::Pixels(span(value, megapixels, false)?),
            "rating" | "stars" | "рейтинг" | "звёзды" | "звезды" => Test::Rating(span(value, stars, false)?),
            "orientation" | "ориентация" => Test::Shape(shape(value)?),
            // A drive among the favourites' paths: `d:`.
            _ if key.chars().count() == 1 && key.chars().all(|c| c.is_ascii_alphabetic()) => name(word)?,
            _ => return None,
        });
    }
    if word.starts_with(['<', '>', '=']) {
        return Some(Test::Size(span(word, size, false)?));
    }
    match shape(word) {
        Some(s) => Some(Test::Shape(s)),
        None => name(word),
    }
}

fn name(word: &str) -> Option<Test> {
    if word.is_empty() {
        return None;
    }
    Some(if word.contains(['*', '?']) { Test::Mask(word.chars().collect()) } else { Test::Name(word.to_string()) })
}

fn shape(word: &str) -> Option<Shape> {
    Some(match word {
        "portrait" | "портрет" | "портретные" | "книжная" | "книжные" => Shape::Portrait,
        "landscape" | "пейзаж" | "альбомная" | "альбомные" => Shape::Landscape,
        "square" | "квадрат" | "квадратные" => Shape::Square,
        _ => return None,
    })
}

/// Extensions, or names of types (`jpg` and `jpeg` take every extension of
/// JPEG, `raw` the cameras' formats), separated by commas.
fn types(value: &str) -> Option<Vec<String>> {
    let mut exts = Vec::new();
    for t in value.split(',').map(|t| t.trim_start_matches('.')).filter(|t| !t.is_empty()) {
        let group = crate::filetypes::FILE_TYPES
            .iter()
            .find(|f| f.id == t || f.label.eq_ignore_ascii_case(t) || f.extensions.contains(&t));
        match group {
            Some(f) => exts.extend(f.extensions.iter().map(|e| e.to_string())),
            None => exts.push(t.to_string()),
        }
    }
    (!exts.is_empty()).then_some(exts)
}

/// A value, a comparison (`>5mb`, `<=2024-05`) or a range (`1mb..5mb`, an
/// end left out for no limit) of the values `point` reads, each a span
/// itself: `2024` is every day of the year, `5mb` from 5 MB to just under
/// 6. Unless they `cover` it in comparisons and ranges too (dates: `>2024`
/// is from 2025), a number stands for itself there (`>5mb` is more than
/// 5 MB) and for its span only alone.
fn span(text: &str, point: fn(&str) -> Option<Span>, cover: bool) -> Option<Span> {
    let exact = |p: Span| if cover { p } else { Span { lo: p.lo, hi: p.lo } };
    if let Some((a, b)) = text.split_once("..") {
        if a.is_empty() && b.is_empty() {
            return None;
        }
        let lo = if a.is_empty() { 0 } else { point(a)?.lo };
        let hi = if b.is_empty() { u64::MAX } else { exact(point(b)?).hi };
        return (lo <= hi).then_some(Span { lo, hi });
    }
    let (op, rest) = ["<=", ">=", "<", ">", "="]
        .iter()
        .find_map(|op| text.strip_prefix(op).map(|rest| (*op, rest)))
        .unwrap_or(("", text));
    let p = point(rest)?;
    let p = if matches!(op, "" | "=") { p } else { exact(p) };
    Some(match op {
        ">" => Span { lo: p.hi.checked_add(1)?, hi: u64::MAX },
        ">=" => Span { lo: p.lo, hi: u64::MAX },
        "<" => Span { lo: 0, hi: p.lo.checked_sub(1)? },
        "<=" => Span { lo: 0, hi: p.hi },
        _ => p,
    })
}

/// A number with a decimal point or comma, and the count of its decimals.
fn decimal(text: &str) -> Option<(f64, i32)> {
    let text = text.replace(',', ".");
    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit() || c == '.') {
        return None;
    }
    let decimals = text.split_once('.').map_or(0, |(_, d)| d.len() as i32);
    Some((text.parse().ok()?, decimals))
}

/// `value` in units of `unit`, as precise as it was written: `5` MB is
/// from 5 MB to just under 6, `1.5` from 1.5 to just under 1.6.
fn scaled(value: f64, decimals: i32, unit: f64) -> Option<Span> {
    let lo = (value * unit).round();
    let step = (unit / 10f64.powi(decimals)).max(1.0);
    (lo + step - 1.0 < u64::MAX as f64).then_some(Span { lo: lo as u64, hi: (lo + step - 1.0) as u64 })
}

/// A file size: bytes, or KB, MB or GB of 1024 (as Explorer counts).
fn size(text: &str) -> Option<Span> {
    let split = text.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ',')).unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let unit = match unit {
        "" | "b" | "б" => 1.0,
        "k" | "kb" | "к" | "кб" => 1024.0,
        "m" | "mb" | "м" | "мб" => 1024.0 * 1024.0,
        "g" | "gb" | "г" | "гб" => 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    let (value, decimals) = decimal(number)?;
    scaled(value, decimals, unit)
}

/// Megapixels, as precise as written.
fn megapixels(text: &str) -> Option<Span> {
    let (value, decimals) = decimal(text)?;
    scaled(value, decimals, 1e6)
}

/// A whole number of pixels.
fn whole(text: &str) -> Option<Span> {
    let v = text.parse().ok().filter(|_| text.chars().all(|c| c.is_ascii_digit()))?;
    Some(Span { lo: v, hi: v })
}

/// Stars, 0 (none) to 5.
fn stars(text: &str) -> Option<Span> {
    whole(text).filter(|s| s.lo <= 5)
}

/// A year, a month or a day as `yyyymmdd` days: `2024`, `2024-05`,
/// `2024-05-17`, or day first, `17.05.2024`, `05.2024` (`.`, `-` or `/`
/// between).
fn day(text: &str) -> Option<Span> {
    let parts: Vec<&str> = text.split(['-', '.', '/']).collect();
    if parts.iter().any(|p| p.is_empty() || p.len() > 4 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let n = |p: &str| p.parse::<u64>().ok();
    let (y, m, d) = match parts[..] {
        [y] if y.len() == 4 => (n(y)?, None, None),
        [y, m] if y.len() == 4 => (n(y)?, Some(n(m)?), None),
        [m, y] if y.len() == 4 => (n(y)?, Some(n(m)?), None),
        [y, m, d] if y.len() == 4 => (n(y)?, Some(n(m)?), Some(n(d)?)),
        [d, m, y] if y.len() == 4 => (n(y)?, Some(n(m)?), Some(n(d)?)),
        _ => return None,
    };
    if m.is_some_and(|m| !(1..=12).contains(&m)) || d.is_some_and(|d| !(1..=31).contains(&d)) {
        return None;
    }
    let lo = y * 10000 + m.unwrap_or(1) * 100 + d.unwrap_or(1);
    let hi = y * 10000 + m.unwrap_or(12) * 100 + d.unwrap_or(31);
    Some(Span { lo, hi })
}

/// What a term is about, for the gallery's filter menus: one of a kind
/// takes the place of another.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Type,
    Size,
    Modified,
    Created,
    Taken,
    Width,
    Height,
    Pixels,
    Shape,
    Rating,
}

/// The kind of the word `word` when it is a term of properties, not
/// turned round.
fn slot_of(word: &str) -> Option<Slot> {
    let t = term(word).filter(|t| !t.not)?;
    Some(match t.test {
        Test::Type(_) => Slot::Type,
        Test::Size(_) => Slot::Size,
        Test::Date(When::Modified, _) => Slot::Modified,
        Test::Date(When::Created, _) => Slot::Created,
        Test::Date(When::Taken, _) => Slot::Taken,
        Test::Width(_) => Slot::Width,
        Test::Height(_) => Slot::Height,
        Test::Pixels(_) => Slot::Pixels,
        Test::Shape(_) => Slot::Shape,
        Test::Rating(_) => Slot::Rating,
        Test::Name(_) | Test::Mask(_) => return None,
    })
}

/// The values of a `type:` word, as written.
fn type_values(word: &str) -> Vec<&str> {
    word.split_once(':').map_or(Vec::new(), |(_, v)| v.split(',').filter(|v| !v.is_empty()).collect())
}

/// Whether the filter `text` holds the ready-made term `term`: a
/// `type:png` among the values of its type term, any other as one of its
/// words.
pub fn has(text: &str, term: &str) -> bool {
    let term = term.to_lowercase();
    if let Some(ext) = term.strip_prefix("type:") {
        return text
            .split_whitespace()
            .filter(|w| slot_of(w) == Some(Slot::Type))
            .any(|w| type_values(w).iter().any(|v| v.trim_start_matches('.').eq_ignore_ascii_case(ext)));
    }
    text.split_whitespace().any(|w| w.to_lowercase() == term)
}

/// The filter `text` with the ready-made term `term` taken out when it
/// holds it (`has`), else put in: a type among the values of its type
/// term, any other in place of the terms of its kind (`>5mb` replaces
/// `size:1mb..2mb`). A space follows, for more to be typed.
pub fn toggle(text: &str, term: &str) -> String {
    let mut words: Vec<String> = text.split_whitespace().map(String::from).collect();
    let lower = term.to_lowercase();
    if let Some(ext) = lower.strip_prefix("type:") {
        match words.iter().position(|w| slot_of(w) == Some(Slot::Type)) {
            Some(i) => {
                let key = words[i].split_once(':').map_or("type", |(k, _)| k).to_string();
                let mut values: Vec<String> = type_values(&words[i]).into_iter().map(String::from).collect();
                match values.iter().position(|v| v.trim_start_matches('.').eq_ignore_ascii_case(ext)) {
                    Some(k) => {
                        values.remove(k);
                    }
                    None => values.push(ext.to_string()),
                }
                if values.is_empty() {
                    words.remove(i);
                } else {
                    words[i] = format!("{key}:{}", values.join(","));
                }
            }
            None => words.push(lower),
        }
    } else if let Some(i) = words.iter().position(|w| w.to_lowercase() == lower) {
        words.remove(i);
    } else {
        let slot = slot_of(term);
        words.retain(|w| slot.is_none() || slot_of(w) != slot);
        words.push(term.to_string());
    }
    if words.is_empty() { String::new() } else { words.join(" ") + " " }
}

/// The first term of the kind `slot` in the filter `text`, not turned
/// round, as written.
pub fn term_of(text: &str, slot: Slot) -> Option<&str> {
    text.split_whitespace().find(|w| slot_of(w) == Some(slot))
}

/// The filter `text` without its terms of the kind `slot` (those turned
/// round stay). A space follows, as after `toggle`.
pub fn clear(text: &str, slot: Slot) -> String {
    let words: Vec<&str> = text.split_whitespace().filter(|w| slot_of(w) != Some(slot)).collect();
    if words.is_empty() { String::new() } else { words.join(" ") + " " }
}

/// The filter `text` with its terms of the kind `from` written with the
/// key `key` (`taken:2024` as `date:2024`).
pub fn rekey(text: &str, from: Slot, key: &str) -> String {
    let words: Vec<String> = text
        .split_whitespace()
        .map(|w| match w.split_once(':') {
            Some((_, value)) if slot_of(w) == Some(from) => format!("{key}:{value}"),
            _ => w.to_string(),
        })
        .collect();
    if words.is_empty() { String::new() } else { words.join(" ") + " " }
}

/// The values of the filter's type term, upper case: `JPG, PNG`.
pub fn types_of(text: &str) -> Option<String> {
    let values = type_values(term_of(text, Slot::Type)?);
    Some(values.iter().map(|v| v.trim_start_matches('.').to_uppercase()).collect::<Vec<_>>().join(", "))
}

/// The local day `days` before today, as a filter writes it: `2024-05-17`.
pub fn day_ago(days: u64) -> Option<String> {
    // FILETIME counts 100 ns from 1601, Unix time seconds from 1970.
    let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).ok()?;
    let now = (unix.as_secs() + 11_644_473_600) * 10_000_000;
    let d = crate::win::local_parts(now.checked_sub(days * 86_400 * 10_000_000)?)?;
    Some(format!("{:04}-{:02}-{:02}", d.year, d.month, d.day))
}

/// A FILETIME as its local day, `yyyymmdd`.
fn local_day(filetime: u64) -> Option<u32> {
    let d = (filetime != 0).then(|| crate::win::local_parts(filetime)).flatten()?;
    Some(d.year as u32 * 10000 + d.month as u32 * 100 + d.day as u32)
}

/// What `need` asks of the image `path`; what cannot be read is known as
/// missing, so that it is not asked for again.
fn read(path: &Path, need: Need) -> Props {
    use std::os::windows::fs::MetadataExt;
    let mut props = Props::default();
    if need.stat {
        props.stat = Some(if crate::archive::inside(path) {
            // An archive keeps one date.
            let (size, modified) = crate::archive::metadata(path).unwrap_or((0, 0));
            Stat { size, modified: local_day(modified), created: local_day(modified) }
        } else {
            match std::fs::metadata(path) {
                Ok(m) => Stat { size: m.len(), modified: local_day(m.last_write_time()), created: local_day(m.creation_time()) },
                Err(_) => Stat::default(),
            }
        });
    }
    if need.dims {
        props.dims = Some(crate::header::read(path).map(|s| s.upright()));
    }
    if need.exif {
        let (taken, rating) = crate::info::taken_and_rating(path);
        let taken = taken.map(|t| t.year as u32 * 10000 + t.month as u32 * 100 + t.day as u32);
        props.exif = Some(Exif { taken, rating: rating.unwrap_or(0) });
    }
    props
}

/// The properties of some images being read on up to 8 threads (COM
/// initialised: Windows' codecs read some headers); stopped when dropped.
pub struct Reading {
    rx: mpsc::Receiver<(PathBuf, Props)>,
    done: Arc<AtomicUsize>,
    pub total: usize,
    cancel: Arc<AtomicBool>,
}

impl Reading {
    pub fn start(paths: Vec<(PathBuf, Need)>) -> Reading {
        let (tx, rx) = mpsc::channel();
        let done = Arc::new(AtomicUsize::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        let total = paths.len();
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get().min(8)).min(total).max(1);
        let (paths, next) = (Arc::new(paths), Arc::new(AtomicUsize::new(0)));
        for _ in 0..threads {
            let (tx, paths, next, done, cancel) = (tx.clone(), paths.clone(), next.clone(), done.clone(), cancel.clone());
            let spawned = std::thread::Builder::new().name("properties".into()).spawn(move || {
                let _com = crate::win::com_init();
                loop {
                    let i = next.fetch_add(1, Relaxed);
                    if i >= paths.len() || cancel.load(Relaxed) {
                        break;
                    }
                    let (path, need) = &paths[i];
                    let props = read(path, *need);
                    done.fetch_add(1, Relaxed);
                    if tx.send((path.clone(), props)).is_err() {
                        break;
                    }
                }
            });
            if let Err(e) = spawned {
                log::warn!("cannot start a thread reading properties: {e}");
            }
        }
        Reading { rx, done, total, cancel }
    }

    /// How many images have been read.
    pub fn done(&self) -> usize {
        self.done.load(Relaxed)
    }

    /// The properties read since the last call, and whether every thread
    /// has finished.
    pub fn take(&self) -> (Vec<(PathBuf, Props)>, bool) {
        let mut got = Vec::new();
        loop {
            match self.rx.try_recv() {
                Ok(read) => got.push(read),
                Err(mpsc::TryRecvError::Empty) => return (got, false),
                Err(mpsc::TryRecvError::Disconnected) => return (got, true),
            }
        }
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn props(size: u64, modified: u32, dims: (u32, u32), taken: Option<u32>, rating: u32) -> Props {
        Props {
            stat: Some(Stat { size, modified: Some(modified), created: Some(modified) }),
            dims: Some(Some(dims)),
            exif: Some(Exif { taken, rating }),
        }
    }

    fn passes(filter: &str, name: &str, p: &Props) -> bool {
        Query::parse(filter).matches(name, Path::new(name), Some(p)) == Some(true)
    }

    /// Whether `shown` passes `filter` by its words and masks alone.
    fn words(shown: &str, filter: &str) -> bool {
        Query::parse(filter).matches(shown, Path::new(shown), None) == Some(true)
    }

    #[test]
    fn filters_by_words_and_wildcards() {
        assert!(words("IMG_2024_Beach.jpg", ""));
        assert!(words("IMG_2024_Beach.jpg", "beach"));
        assert!(words("IMG_2024_Beach.jpg", "2024  BEACH"));
        assert!(!words("IMG_2024_Beach.jpg", "2024 mountains"));
        assert!(words("IMG_2024_Beach.jpg", "*.jpg"));
        assert!(!words("IMG_2024_Beach.jpg", "*.png"));
        assert!(words("IMG_2024_Beach.jpg", "img_20??_*"));
        assert!(!words("IMG_2024_Beach.jpg", "img_20?_*"));
        assert!(words("a.b.c", "*.*.c"));
        assert!(words("x", "*"));
        // A word matches the path from the folder; a wildcard, the name.
        assert!(words(r"Trip\IMG_1.jpg", "trip"));
        assert!(!words(r"Trip\IMG_1.jpg", "trip*"));
        assert!(words(r"Trip\IMG_1.jpg", "img*"));
        assert!(words("Отпуск.jpg", "ОТПУСК"));
    }

    #[test]
    fn names_and_masks_as_before() {
        let p = Props::default();
        assert!(passes("", "IMG_001.jpg", &p));
        assert!(passes("img 001", "IMG_001.jpg", &p));
        assert!(!passes("img 002", "IMG_001.jpg", &p));
        assert!(passes("*.JPG", "IMG_001.jpg", &p));
        assert!(!passes("*.png", "IMG_001.jpg", &p));
        assert!(passes("-copy", "IMG_001.jpg", &p));
        assert!(!passes("-img", "IMG_001.jpg", &p));
        // A sub-folder's name counts, a mask takes the file name alone.
        assert!(passes("trip", "trip\\a.png", &p));
        assert!(!passes("trip*", "trip\\a.png", &p));
        assert!(passes("name:portrait", "portrait.png", &p));
        let q = Query::parse("img *.jpg");
        assert!(q.names_only() && !q.needs().any());
    }

    #[test]
    fn types_take_their_groups() {
        let p = Props::default();
        assert!(passes("type:jpg", "a.jpeg", &p));
        assert!(passes("type:JPEG", "a.JFIF", &p));
        assert!(passes("type:png,heic", "a.heif", &p));
        assert!(passes("type:raw", "a.nef", &p));
        assert!(passes("type:.webp", "a.webp", &p));
        assert!(!passes("type:png", "a.jpg", &p));
        assert!(passes("-type:png", "a.jpg", &p));
        let q = Query::parse("type:png");
        assert!(!q.names_only() && !q.needs().any());
    }

    #[test]
    fn sizes() {
        let mb = 1024 * 1024;
        let p = props(5 * mb + mb / 2, 20240517, (1, 1), None, 0);
        assert!(passes(">5mb", "a.png", &p));
        assert!(!passes(">5.5mb", "a.png", &p));
        assert!(passes(">=5.5мб", "a.png", &p));
        assert!(passes("<6mb", "a.png", &p));
        assert!(passes("size:5mb", "a.png", &p));
        assert!(passes("size:5,5mb", "a.png", &p));
        assert!(!passes("size:5.4mb", "a.png", &p));
        assert!(passes("size:1mb..10mb", "a.png", &p));
        assert!(passes("size:5m..", "a.png", &p));
        assert!(!passes("size:..5000kb", "a.png", &p));
        assert!(passes("<=5767168", "a.png", &p));
        assert!(Query::parse(">5mb").needs() == Need { stat: true, ..Need::default() });
    }

    #[test]
    fn dates() {
        let p = props(1, 20240517, (1, 1), Some(20230101), 0);
        assert!(passes("date:2024", "a.png", &p));
        assert!(passes("date:2024-05", "a.png", &p));
        assert!(passes("date:17.05.2024", "a.png", &p));
        assert!(passes("date:05.2024", "a.png", &p));
        assert!(!passes("date:2024-06", "a.png", &p));
        assert!(passes("date:>2023", "a.png", &p));
        assert!(!passes("date:>2024-05", "a.png", &p));
        assert!(passes("date:>=2024-05", "a.png", &p));
        assert!(passes("date:<2024-05-18", "a.png", &p));
        assert!(passes("date:2024-05-01..2024-05-31", "a.png", &p));
        assert!(passes("created:2024", "a.png", &p));
        assert!(passes("изменён:2024", "a.png", &p));
        // Taken, else modified.
        assert!(passes("taken:2023", "a.png", &p));
        assert!(!passes("taken:2024", "a.png", &p));
        let untaken = props(1, 20240517, (1, 1), None, 0);
        assert!(passes("taken:2024", "a.png", &untaken));
        assert!(Query::parse("taken:2024").needs() == Need { stat: true, exif: true, dims: false });
        for wrong in ["date:2024-13", "date:24", "date:2024-05-32", "date:", "date:..", "date:2025..2024"] {
            assert_eq!(Query::parse(wrong).unknown, vec![wrong.to_string()], "{wrong}");
        }
    }

    #[test]
    fn dimensions_and_orientation() {
        let p = props(1, 20240517, (3000, 4000), None, 0);
        assert!(passes("portrait", "a.png", &p));
        assert!(passes("книжная", "a.png", &p));
        assert!(!passes("landscape", "a.png", &p));
        assert!(passes("-square", "a.png", &p));
        assert!(passes("orientation:portrait", "a.png", &p));
        assert!(passes("width:3000", "a.png", &p));
        assert!(passes("height:>=4000", "a.png", &p));
        assert!(!passes("height:>4000", "a.png", &p));
        assert!(passes("mp:12", "a.png", &p));
        assert!(passes("mp:>11.9", "a.png", &p));
        assert!(!passes("mp:>12", "a.png", &p));
        let square = props(1, 20240517, (1000, 1005), None, 0);
        assert!(passes("square", "a.png", &square));
        // A header that could not be read passes no such term.
        let unread = Props { dims: Some(None), ..Props::default() };
        assert!(!passes("portrait", "a.png", &unread));
    }

    #[test]
    fn ratings() {
        let p = props(1, 20240517, (1, 1), None, 4);
        assert!(passes("rating:>=3", "a.png", &p));
        assert!(passes("rating:4", "a.png", &p));
        assert!(!passes("rating:5", "a.png", &p));
        assert!(passes("-rating:0", "a.png", &p));
        assert_eq!(Query::parse("rating:6").unknown, vec!["rating:6"]);
    }

    #[test]
    fn unknown_properties_wait() {
        let q = Query::parse("img >5mb");
        assert_eq!(q.matches("img.png", Path::new("img.png"), None), None);
        // A term known to fail decides at once.
        assert_eq!(q.matches("other.png", Path::new("other.png"), None), Some(false));
        let half = Props { dims: Some(Some((10, 20))), ..Props::default() };
        assert_eq!(Query::parse("portrait >5mb").matches("a.png", Path::new("a.png"), Some(&half)), None);
        assert_eq!(Need { stat: true, dims: true, exif: false }.missing(Some(&half)), Need { stat: true, ..Need::default() });
    }

    #[test]
    fn words_not_understood_are_left_out() {
        let q = Query::parse("img colour:red > size:big");
        assert_eq!(q.unknown, vec!["colour:red", ">", "size:big"]);
        assert!(q.matches("img.png", Path::new("img.png"), None) == Some(true));
        // A drive among the favourites' paths is a name.
        assert!(Query::parse("d:").unknown.is_empty());
    }

    #[test]
    fn ready_made_terms() {
        // A type joins the type term's values, and leaves them again.
        assert_eq!(toggle("", "type:jpg"), "type:jpg ");
        assert_eq!(toggle("beach type:jpg", "type:png"), "beach type:jpg,png ");
        assert_eq!(toggle("тип:jpg,png beach", "type:jpg"), "тип:png beach ");
        assert_eq!(toggle("type:jpg ", "type:jpg"), "");
        assert!(has("a type:jpg,png", "type:png") && !has("type:jpeg", "type:jpg"));
        // A turned round type is left alone.
        assert_eq!(toggle("-type:gif", "type:png"), "-type:gif type:png ");
        // Others take the place of their kind.
        assert_eq!(toggle("beach size:1mb..2mb", ">5mb"), "beach >5mb ");
        assert_eq!(toggle("beach >5mb", ">5mb"), "beach ");
        assert_eq!(toggle("portrait", "landscape"), "landscape ");
        assert_eq!(toggle("книжная x", "square"), "x square ");
        assert_eq!(toggle("taken:2024 date:2023", "taken:2025"), "date:2023 taken:2025 ");
        assert_eq!(toggle("rating:>=3", "RATING:5"), "RATING:5 ");
        assert!(has("a Portrait", "portrait") && !has("a", "portrait"));
        let today = day_ago(0).unwrap();
        assert!(Query::parse(&format!("date:{today}")).unknown.is_empty(), "{today}");
        assert!(day_ago(0) > day_ago(1));
    }

    #[test]
    fn menus_of_kinds() {
        assert_eq!(term_of("beach -size:1mb >5mb", Slot::Size), Some(">5mb"));
        assert_eq!(term_of("beach", Slot::Size), None);
        assert_eq!(clear("beach >5mb -size:1mb portrait", Slot::Size), "beach -size:1mb portrait ");
        assert_eq!(clear(">5mb", Slot::Size), "");
        assert_eq!(rekey("a taken:2024 -taken:2023", Slot::Taken, "date"), "a date:2024 -taken:2023 ");
        assert_eq!(rekey("снят:2024", Slot::Taken, "date"), "date:2024 ");
        assert_eq!(types_of("a type:jpg,.png"), Some("JPG, PNG".into()));
        assert_eq!(types_of("a"), None);
    }

    #[test]
    fn reads_a_file() {
        let dir = std::env::temp_dir().join(format!("qview_query_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.png");
        image::RgbImage::new(30, 20).save(&path).unwrap();
        let p = read(&path, Need { stat: true, dims: true, exif: true });
        let stat = p.stat.unwrap();
        assert!(stat.size > 0 && stat.modified.is_some_and(|d| d > 20200101));
        assert_eq!(p.dims, Some(Some((30, 20))));
        assert_eq!(p.exif, Some(Exif { taken: None, rating: 0 }));
        let reading = Reading::start(vec![(path.clone(), Need { dims: true, ..Need::default() })]);
        let mut got = Vec::new();
        loop {
            let (more, finished) = reading.take();
            got.extend(more);
            if finished {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].1.dims, Some(Some((30, 20))));
        assert_eq!(reading.done(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
