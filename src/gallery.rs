//! The gallery: the folder tree on the left and the images of the folder
//! as a grid of thumbnails. It shares the folder listing and the current
//! file with the viewer (`App::files`, `App::current`): the selected cell
//! is the current image, so the keys that act on the image (Delete,
//! Ctrl+C, ...) act on it, and leaving the gallery shows it.
//!
//! Thumbnails are made on threads (`thumbs`) for the visible cells first,
//! then a screen ahead; their textures stay within `BUDGET`, the least
//! recently seen dropped first, so going back to a folder is instant. The
//! drawing is in `ui::gallery`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::{Rect, Vec2, pos2};

use crate::texture::Texture;
use crate::thumbs::{Made, Request, Thumbs};
use crate::tree::Tree;

/// Proportions of the cells' frames (width over height) offered above the
/// grid, by name (also as kept in the settings).
pub const ASPECTS: [(&str, f32); 7] = [
    ("1:1", 1.0),
    ("4:3", 4.0 / 3.0),
    ("3:2", 3.0 / 2.0),
    ("16:9", 16.0 / 9.0),
    ("3:4", 3.0 / 4.0),
    ("2:3", 2.0 / 3.0),
    ("9:16", 9.0 / 16.0),
];
/// Images of a folder whose proportions decide the Auto cells: all of a
/// smaller folder, this many spread over a larger one.
const AUTO_SAMPLE: usize = 200;
/// Cell sizes (the long side of the thumbnail's frame, in points) of the
/// slider's range.
pub const MIN_SIZE: f32 = 64.0;
pub const MAX_SIZE: f32 = 512.0;
/// The largest cell while the columns are chosen: four columns of a wide
/// grid would otherwise be stretched past the slider's end.
pub const MAX_COLUMNS_SIZE: f32 = 2.0 * MAX_SIZE;
/// The fewest columns chosen: fewer made cells too large for a gallery.
pub const MIN_COLUMNS: usize = 4;
pub const DEFAULT_SIZE: f32 = 160.0;
/// Sizes `+` and `-` step through.
const SIZE_STEPS: [f32; 12] = [64.0, 80.0, 96.0, 128.0, 160.0, 192.0, 224.0, 256.0, 320.0, 384.0, 448.0, 512.0];
/// Pixel sizes thumbnails are made at: those Windows keeps in its
/// thumbnail cache, so that they come from it without scaling.
const SIDES: [u32; 4] = [96, 256, 768, 1280];
/// How much a thumbnail may be enlarged before a larger one is made (see
/// `side_needed`).
const ENLARGE: f32 = 1.5;
/// Pixels of the thumbnail textures kept: about 1000 thumbnails of 256
/// pixels, 250 MB of texture memory with the mip levels.
const BUDGET: usize = 48_000_000;
/// Time of a frame spent uploading thumbnails at most (at least one is
/// uploaded).
const UPLOAD_TIME: Duration = Duration::from_millis(4);
/// The image under the pointer is decoded ahead after this, so that a
/// click shows it at once.
pub const HOVER_DELAY: Duration = Duration::from_millis(150);

/// Space around a thumbnail in its cell, and the height of the name.
pub const PAD: f32 = 6.0;
pub const LABEL: f32 = 18.0;
/// Height of a folder's header when the images of the sub-folders are
/// shown by folder.
pub const HEADER: f32 = 30.0;

/// A thumbnail on the GPU, or the note that there is none.
pub struct Thumb {
    /// `None`: the file could not be read.
    pub texture: Option<Rc<Texture>>,
    /// Texture size in pixels.
    pub px: [u32; 2],
    /// The side it was made for (see `SIDES`).
    side: u32,
    /// Size of the image, 0 when unknown.
    pub width: u32,
    pub height: u32,
    pub file_size: u64,
    /// FILETIMEs, 0 when unknown.
    pub modified: u64,
    pub created: u64,
    /// Frame it was last drawn in.
    used: u64,
}

/// What a sub-folder's cell shows: the first images of the folder (in
/// the order of the listing) and how many it has.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Preview {
    pub images: Vec<PathBuf>,
    pub count: usize,
}

/// Images a sub-folder's cell shows, in two rows of two.
pub const PREVIEW_IMAGES: usize = 4;

/// The frame of a sub-folder's cell for images' frames of `frame`: as
/// wide, and 4:3 whatever the images' proportions, so that the folders
/// look alike in any folder and a portrait folder does not make them tall.
pub fn folder_frame(frame: Vec2) -> Vec2 {
    egui::vec2(frame.x, (frame.x * 0.75).round())
}

/// One of what a cell can show over its thumbnail (View → Thumbnail
/// Badges).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Badge {
    /// The file type's label in its colours, as on its icon.
    Type,
    /// The image's width x height.
    Dimensions,
    FileSize,
    DateModified,
    DateCreated,
    /// Windows' rating, as stars (read in the background, as the filter
    /// reads it).
    Rating,
}

impl Badge {
    pub const ALL: [Badge; 6] =
        [Badge::Type, Badge::Dimensions, Badge::FileSize, Badge::DateModified, Badge::DateCreated, Badge::Rating];

    /// As persisted (`thumb_badges`).
    fn name(self) -> &'static str {
        match self {
            Badge::Type => "type",
            Badge::Dimensions => "dimensions",
            Badge::FileSize => "size",
            Badge::DateModified => "modified",
            Badge::DateCreated => "created",
            Badge::Rating => "rating",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Badge::Type => tr!("File Type", "Тип файла"),
            Badge::Dimensions => tr!("Dimensions", "Разрешение"),
            Badge::FileSize => tr!("File Size", "Размер файла"),
            Badge::DateModified => tr!("Date Modified", "Дата изменения"),
            Badge::DateCreated => tr!("Date Created", "Дата создания"),
            Badge::Rating => tr!("Rating", "Рейтинг"),
        }
    }
}

/// The badges shown, none by default.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Badges(u8);

impl Badges {
    pub fn has(self, b: Badge) -> bool {
        self.0 & (1 << b as u8) != 0
    }

    pub fn toggle(&mut self, b: Badge) {
        self.0 ^= 1 << b as u8;
    }

    /// Whether every one is shown.
    pub fn all(self) -> bool {
        Badge::ALL.iter().all(|&b| self.has(b))
    }

    /// Every one, or none.
    pub fn set_all(&mut self, on: bool) {
        *self = if on { Badges(Badge::ALL.iter().fold(0, |m, &b| m | 1 << b as u8)) } else { Badges::default() };
    }

    pub fn any(self) -> bool {
        self.0 != 0
    }

    /// Their names joined by commas ("" for none), as persisted.
    pub fn to_names(self) -> String {
        Badge::ALL.iter().filter(|&&b| self.has(b)).map(|b| b.name()).collect::<Vec<_>>().join(",")
    }

    /// From `to_names`; unknown names are skipped.
    pub fn from_names(names: &str) -> Badges {
        let mut badges = Badges::default();
        for name in names.split(',').map(str::trim) {
            if let Some(&b) = Badge::ALL.iter().find(|b| b.name() == name) {
                badges.toggle(b);
            }
        }
        badges
    }
}

/// Where to scroll the grid to on the next frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scroll {
    /// The current image in the middle (on entering the gallery).
    Centre,
    /// The current image just into view (after a key).
    Visible,
    /// The current image's row this many points below the top of the
    /// grid, where it was before the cells changed shape.
    Keep(f32),
}

pub struct Gallery {
    pub tree: Tree,
    thumbs: Thumbs,
    pub cache: HashMap<PathBuf, Thumb>,
    /// Made, waiting for their textures.
    made: VecDeque<Made>,
    /// Pixels of the textures in `cache`.
    pixels: usize,
    /// The grid and its whole rows on screen in the last frame, for the
    /// keys.
    pub layout: Layout,
    pub page_rows: usize,
    pub scroll: Option<Scroll>,
    /// Scroll offset of the grid in the last frame.
    pub top: f32,
    /// The current file when the grid last scrolled to it.
    pub scrolled_to: Option<PathBuf>,
    /// The cell under the pointer, and since when.
    pub hovered: Option<(PathBuf, Instant)>,
    /// Frames polled, for `Thumb::used`.
    pub frame: u64,
    /// Proportions of the cells in the last frame: kept in Auto mode while
    /// a folder's are being found.
    pub shown_aspect: f32,
    /// The Auto proportions of the folders seen (see `auto_aspect`).
    auto: HashMap<PathBuf, f32>,
    finding: Option<Finding>,
    /// What the sub-folders' cells show (see `preview`), and those being
    /// listed on a thread.
    previews: HashMap<PathBuf, Preview>,
    previewing: HashSet<PathBuf>,
    /// Raised by `forget_previews`: what was listed before is dropped.
    preview_generation: u64,
    preview_tx: mpsc::Sender<(u64, PathBuf, Preview)>,
    preview_rx: mpsc::Receiver<(u64, PathBuf, Preview)>,
    ctx: egui::Context,
}

/// The proportions of a folder's images being found on a thread; it stops
/// when this is dropped.
struct Finding {
    dir: PathBuf,
    rx: mpsc::Receiver<Option<f32>>,
    cancel: Arc<AtomicBool>,
}

impl Drop for Finding {
    fn drop(&mut self) {
        self.cancel.store(true, Relaxed);
    }
}

impl Gallery {
    pub fn new(ctx: &egui::Context) -> Self {
        let workers = std::thread::available_parallelism().map_or(2, |n| (n.get() / 2).clamp(2, 4));
        let (preview_tx, preview_rx) = mpsc::channel();
        Self {
            tree: Tree::new(ctx.clone()),
            thumbs: Thumbs::new(workers, ctx.clone()),
            cache: HashMap::new(),
            made: VecDeque::new(),
            pixels: 0,
            layout: Layout::default(),
            page_rows: 1,
            scroll: None,
            top: 0.0,
            scrolled_to: None,
            hovered: None,
            frame: 0,
            shown_aspect: 1.0,
            auto: HashMap::new(),
            finding: None,
            previews: HashMap::new(),
            previewing: HashSet::new(),
            preview_generation: 0,
            preview_tx,
            preview_rx,
            ctx: ctx.clone(),
        }
    }

    /// What the cell of sub-folder `dir` shows, once listed.
    pub fn preview(&self, dir: &Path) -> Option<&Preview> {
        self.previews.get(dir)
    }

    /// List the folders of `dirs` not listed yet for their cells, one
    /// after another on a thread, in `order` (by name for the date taken
    /// and the rating, which would read every file).
    pub fn want_previews(&mut self, dirs: Vec<PathBuf>, order: crate::folder::Order) {
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| !self.previews.contains_key(d) && !self.previewing.contains(d)).collect();
        if dirs.is_empty() {
            return;
        }
        self.previewing.extend(dirs.iter().cloned());
        let order = match order.key {
            crate::folder::SortKey::Taken | crate::folder::SortKey::Rating | crate::folder::SortKey::Added => {
                crate::folder::Order::default()
            }
            _ => order,
        };
        let (tx, ctx, generation) = (self.preview_tx.clone(), self.ctx.clone(), self.preview_generation);
        let listed = dirs.clone();
        let spawned = std::thread::Builder::new().name("folder previews".into()).spawn(move || {
            for dir in dirs {
                // A comic book archive's pages as stored (its cover first).
                let listed = if crate::archive::is_archive_file(&dir) {
                    crate::folder::list_archive(&dir, crate::folder::Order::default(), false)
                } else {
                    crate::folder::list_with_folders(&dir, None, order, false).map(|(files, _, _)| files)
                };
                let preview = listed
                    .map(|files| Preview { count: files.len(), images: files.into_iter().take(PREVIEW_IMAGES).collect() })
                    .unwrap_or_default();
                if tx.send((generation, dir, preview)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        if let Err(e) = spawned {
            log::warn!("cannot start a thread for the folder previews: {e}");
            for dir in &listed {
                self.previewing.remove(dir);
            }
        }
    }

    /// Forget what the cells of `dirs` show (images moved in or out):
    /// listed again when drawn.
    pub fn forget_previews_of(&mut self, dirs: &[PathBuf]) {
        for dir in dirs {
            self.previews.remove(dir);
        }
    }

    /// Forget what the sub-folders' cells show (the order changed, F5):
    /// listed again when drawn; listings started before are dropped.
    pub fn forget_previews(&mut self) {
        self.previews.clear();
        self.previewing.clear();
        self.preview_generation += 1;
    }

    /// The cells' proportions in Auto mode for folder `dir` listing
    /// `files`: those most of its images have (see `common_aspect`), read
    /// from their headers on a thread. `None` until found.
    pub fn auto_aspect(&mut self, dir: &Path, files: &[PathBuf]) -> Option<f32> {
        if let Some(&aspect) = self.auto.get(dir) {
            return Some(aspect);
        }
        if let Some(finding) = self.finding.as_ref().filter(|f| f.dir == dir) {
            match finding.rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return None,
                found => {
                    // No image could be read: square cells.
                    let aspect = found.ok().flatten().unwrap_or(1.0);
                    self.auto.insert(dir.to_path_buf(), aspect);
                    self.finding = None;
                    return Some(aspect);
                }
            }
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (sample, stop, ctx) = (sample(files), cancel.clone(), self.ctx.clone());
        let spawned = std::thread::Builder::new().name("cell proportions".into()).spawn(move || {
            // Windows' codecs read some of the headers (`wic`).
            let _com = crate::win::com_init();
            let started = Instant::now();
            let mut ratios = Vec::with_capacity(sample.len());
            for path in &sample {
                if stop.load(Relaxed) {
                    return;
                }
                if let Some((w, h)) = crate::header::read(path).map(crate::header::Size::upright) {
                    ratios.push(w as f32 / h.max(1) as f32);
                }
            }
            let aspect = common_aspect(ratios);
            log::debug!(
                "cell proportions {aspect:?} from {} images in {:.0} ms",
                sample.len(),
                started.elapsed().as_secs_f64() * 1e3
            );
            if tx.send(aspect).is_ok() {
                ctx.request_repaint();
            }
        });
        if let Err(e) = spawned {
            log::warn!("cannot start a thread for the cell proportions: {e}");
            self.auto.insert(dir.to_path_buf(), 1.0);
            return Some(1.0);
        }
        self.finding = Some(Finding { dir: dir.to_path_buf(), rx, cancel });
        None
    }

    /// Upload the thumbnails made since the last frame, for `UPLOAD_TIME`
    /// at most; the rest wait for the next frames.
    pub fn poll(&mut self, gl: &Arc<glow::Context>, frame: &mut eframe::Frame, ctx: &egui::Context) {
        self.frame += 1;
        for (generation, dir, preview) in self.preview_rx.try_iter() {
            if generation != self.preview_generation {
                continue;
            }
            self.previewing.remove(&dir);
            self.previews.insert(dir, preview);
        }
        self.made.extend(std::iter::from_fn(|| self.thumbs.poll()));
        let started = Instant::now();
        let mut uploaded = 0;
        while let Some(made) = self.made.pop_front() {
            if uploaded > 0 && started.elapsed() >= UPLOAD_TIME {
                self.made.push_front(made);
                break;
            }
            // Made for smaller cells after a larger one (cells shrunk back).
            if self.cache.get(&made.request.path).is_some_and(|t| t.texture.is_some() && t.side >= made.request.side) {
                continue;
            }
            uploaded += 1;
            let thumb = match made.result {
                Ok(t) => {
                    let texture = match Texture::new(gl.clone(), &t.pixels, 0, |n| frame.register_native_glow_texture(n)) {
                        Ok(texture) => Some(Rc::new(texture)),
                        Err(e) => {
                            log::warn!("cannot show the thumbnail of {}: {e}", made.request.path.display());
                            None
                        }
                    };
                    Thumb {
                        texture,
                        px: [t.pixels.width, t.pixels.height],
                        side: made.request.side,
                        width: t.width,
                        height: t.height,
                        file_size: t.file_size,
                        modified: t.modified,
                        created: t.created,
                        used: self.frame,
                    }
                }
                Err(e) => {
                    log::debug!("no thumbnail of {}: {e}", made.request.path.display());
                    Thumb { texture: None, px: [0, 0], side: u32::MAX, width: 0, height: 0, file_size: 0, modified: 0, created: 0, used: self.frame }
                }
            };
            self.pixels += texture_pixels(&thumb);
            if let Some(old) = self.cache.insert(made.request.path, thumb) {
                self.pixels -= texture_pixels(&old);
            }
        }
        if !self.made.is_empty() {
            ctx.request_repaint();
        }
        self.evict();
    }

    /// Drop the thumbnails seen longest ago while over `BUDGET`, down to
    /// three quarters of it. Those drawn in the last frame stay: this runs
    /// in `poll`, before the grid is drawn, so they are the visible ones.
    fn evict(&mut self) {
        if self.pixels <= BUDGET {
            return;
        }
        let frame = self.frame;
        let mut by_age: Vec<(u64, PathBuf)> =
            self.cache.iter().filter(|(_, t)| t.used + 1 < frame).map(|(p, t)| (t.used, p.clone())).collect();
        by_age.sort_unstable_by_key(|(used, _)| *used);
        for (_, path) in by_age {
            if self.pixels <= BUDGET / 4 * 3 {
                break;
            }
            if let Some(t) = self.cache.remove(&path) {
                self.pixels -= texture_pixels(&t);
            }
        }
    }

    /// The thumbnail of `path`, marked as seen in this frame.
    pub fn thumb(&mut self, path: &Path) -> Option<&Thumb> {
        let frame = self.frame;
        let t = self.cache.get_mut(path)?;
        t.used = frame;
        Some(t)
    }

    /// Whether `path` has no thumbnail made for `side` pixels or more.
    pub fn needs(&self, path: &Path, side: u32) -> bool {
        self.cache.get(path).is_none_or(|t| t.side < side)
    }

    /// Make these thumbnails, most wanted first, instead of those wanted
    /// before.
    pub fn want(&self, requests: Vec<Request>) {
        self.thumbs.want(requests);
    }

    /// Forget the thumbnails of `paths` (the folder is read again), and
    /// any made or being made before now.
    pub fn forget(&mut self, paths: &[PathBuf]) {
        self.thumbs.forget();
        self.made.clear();
        // The images may have changed too.
        self.auto.clear();
        self.finding = None;
        self.forget_previews();
        for p in paths {
            if let Some(t) = self.cache.remove(p) {
                self.pixels -= texture_pixels(&t);
            }
        }
    }

    /// The textures are deleted now, while the GL context lives.
    pub fn clear(&mut self) {
        self.cache.clear();
        self.made.clear();
        self.pixels = 0;
    }
}

impl Thumb {
    /// Width over height, once there is a texture.
    pub fn ratio(&self) -> Option<f32> {
        let [w, h] = self.px.map(|v| v.max(1) as f32);
        self.texture.as_ref().map(|_| w / h)
    }

    /// The thumbnail is smaller than the image (or the image's size is
    /// not known).
    pub fn shrunk(&self) -> bool {
        self.width == 0 || self.width > self.px[0]
    }
}

/// Pixels of `t`'s texture, its mip levels included.
fn texture_pixels(t: &Thumb) -> usize {
    if t.texture.is_none() { 0 } else { t.px[0] as usize * t.px[1] as usize * 4 / 3 }
}

/// The pixel size to make thumbnails at for cells of `px` pixels.
pub fn side_for(px: f32) -> u32 {
    SIDES.iter().copied().find(|&s| s as f32 >= px).unwrap_or(SIDES[SIDES.len() - 1])
}

/// The frame of a thumbnail `size` points on its long side, with the
/// proportions `aspect` (width over height).
pub fn frame_size(size: f32, aspect: f32) -> Vec2 {
    if aspect >= 1.0 { egui::vec2(size, size / aspect) } else { egui::vec2(size * aspect, size) }
}

/// The pixel size to make thumbnails at for frames of `frame` pixels.
/// When the frames are filled (`fill`), the thumbnail has to cover the
/// frame both ways: its long side follows from its proportions `ratio`
/// (width over height; a landscape 3:2 photo's until the thumbnail shows).
/// A thumbnail may be enlarged up to `ENLARGE` times: the next size, 768,
/// is rarely in Windows' cache, and it is made anew (~30 ms) and nine
/// times the pixels of 256.
pub fn side_needed(frame: Vec2, fill: bool, ratio: Option<f32>) -> u32 {
    let long = if fill {
        let r = ratio.unwrap_or(1.5).clamp(0.25, 4.0);
        if r >= 1.0 { frame.x.max(frame.y * r) } else { frame.y.max(frame.x / r) }
    } else {
        frame.max_elem()
    };
    side_for(long / ENLARGE)
}

/// How many cells' thumbnails of `side` pixels fit into the part of
/// `BUDGET` eviction keeps, counting each as square: the grid asks for no
/// more ahead of and behind the visible ones, or what it made would be
/// evicted and made again.
pub fn cells_in_budget(side: u32) -> usize {
    BUDGET / 4 * 3 / (side as usize * side as usize * 4 / 3).max(1)
}

/// Where a thumbnail of `px` pixels goes in `frame` (points) and the part
/// of it shown there, as `(rect, uv)`: fitted whole, or, with `fill`,
/// covering the frame with what sticks out cropped. Enlarged only while
/// the thumbnail is smaller than the image (`shrunk`): a thumbnail of the
/// image itself is not, so a small image keeps its size. On whole pixels.
pub fn place_thumb(frame: Rect, px: Vec2, ppp: f32, fill: bool, shrunk: bool) -> (Rect, Rect) {
    let snap = |p: egui::Pos2| pos2((p.x * ppp).round() / ppp, (p.y * ppp).round() / ppp);
    let frame = Rect::from_min_max(snap(frame.min), snap(frame.max));
    let room = frame.size() * ppp;
    let (fit, cover) = ((room.x / px.x).min(room.y / px.y), (room.x / px.x).max(room.y / px.y));
    let scale = if fill { cover } else { fit };
    let scale = if shrunk { scale } else { scale.min(1.0) };
    let shown = px * scale / ppp;
    let image = Rect::from_min_size(snap(frame.center() - shown / 2.0), shown);
    let rect = image.intersect(frame);
    let uv = Rect::from_min_max(
        ((rect.min - image.min) / image.size()).to_pos2(),
        ((rect.max - image.min) / image.size()).to_pos2(),
    );
    (rect, uv)
}

/// The files whose proportions decide the Auto cells (see
/// `AUTO_SAMPLE`).
fn sample(files: &[PathBuf]) -> Vec<PathBuf> {
    if files.len() <= AUTO_SAMPLE {
        return files.to_vec();
    }
    (0..AUTO_SAMPLE).map(|k| files[k * files.len() / AUTO_SAMPLE].clone()).collect()
}

/// The proportions of `ASPECTS` nearest to `ratio` (width over height),
/// compared as logarithms, so that 1:2 is as far from 1:1 as 2:1.
pub fn nearest_aspect(ratio: f32) -> f32 {
    let distance = |a: f32| (a.ln() - ratio.ln()).abs();
    ASPECTS.iter().map(|(_, a)| *a).min_by(|a, b| distance(*a).total_cmp(&distance(*b))).unwrap_or(1.0)
}

/// The proportions of `ASPECTS` most of `ratios` are nearest to, the
/// earlier of equally common ones; `None` for no ratios.
pub fn common_aspect(ratios: impl IntoIterator<Item = f32>) -> Option<f32> {
    let mut votes = [0usize; ASPECTS.len()];
    for r in ratios.into_iter().filter(|r| r.is_finite() && *r > 0.0) {
        let a = nearest_aspect(r);
        if let Some(i) = ASPECTS.iter().position(|(_, x)| *x == a) {
            votes[i] += 1;
        }
    }
    let (i, &n) = votes.iter().enumerate().max_by_key(|&(i, n)| (*n, std::cmp::Reverse(i)))?;
    (n > 0).then_some(ASPECTS[i].1)
}

/// The name of `aspect`, one of `ASPECTS`.
pub fn aspect_name(aspect: f32) -> &'static str {
    ASPECTS.iter().find(|(_, a)| *a == aspect).map_or("1:1", |(n, _)| n)
}

/// The cell sizes at which the cells of a grid `width` points wide, of
/// frames of proportions `aspect`, fill the width exactly, with no more
/// than the padding between them (one more column from the next size down):
/// from the largest, within the slider's range. Ctrl+Wheel steps along
/// them.
pub fn fit_sizes(width: f32, aspect: f32) -> Vec<f32> {
    let mut sizes = Vec::new();
    for columns in 1usize.. {
        let frame_x = width / columns as f32 - 2.0 * PAD;
        if frame_x <= 0.0 {
            break;
        }
        let size = if aspect >= 1.0 { frame_x } else { frame_x / aspect };
        if size < MIN_SIZE {
            break;
        }
        if size <= MAX_SIZE {
            sizes.push(size);
        }
    }
    sizes
}

/// The next of `fits` ([`fit_sizes`], from the largest) up or down from
/// `size`; past their ends, the next of the fixed steps ([`step_size`]).
pub fn step_fit(size: f32, fits: &[f32], up: bool) -> f32 {
    let next = if up {
        fits.iter().rev().copied().find(|&m| m > size + 0.5)
    } else {
        fits.iter().copied().find(|&m| m < size - 0.5)
    };
    next.unwrap_or_else(|| step_size(size, up))
}

/// The next cell size up or down from `size`.
pub fn step_size(size: f32, up: bool) -> f32 {
    let next = if up {
        SIZE_STEPS.iter().copied().find(|&s| s > size + 0.5)
    } else {
        SIZE_STEPS.iter().rev().copied().find(|&s| s < size - 0.5)
    };
    next.unwrap_or(size).clamp(MIN_SIZE, MAX_SIZE)
}

/// The cell size at which `columns` cells of frames of proportions
/// `aspect` fill a grid `width` points wide exactly, before the slider's
/// range is applied (see [`size_for_columns`]).
fn raw_size_for_columns(width: f32, aspect: f32, columns: usize) -> f32 {
    let frame_x = width / columns.max(1) as f32 - 2.0 * PAD;
    if aspect >= 1.0 { frame_x } else { frame_x / aspect }
}

/// The cell size at which `columns` cells fill a grid `width` points wide,
/// from the slider's smallest to `MAX_COLUMNS_SIZE`: the size of the cells
/// while the number of columns is chosen instead of their size, found anew
/// every frame, so that the cells fill the width whatever it becomes.
pub fn size_for_columns(width: f32, aspect: f32, columns: usize) -> f32 {
    raw_size_for_columns(width, aspect, columns).clamp(MIN_SIZE, MAX_COLUMNS_SIZE)
}

/// The number of columns whose cells, filling `width`, are nearest to
/// `size`: what the slider dragged to `size` chooses while the columns are
/// chosen.
pub fn columns_near(width: f32, aspect: f32, size: f32) -> usize {
    let frame = frame_size(size, aspect);
    ((width / (frame.x + 2.0 * PAD)).round() as usize).max(MIN_COLUMNS)
}

/// One column fewer (`up`, larger cells; not below `MIN_COLUMNS`) or more
/// than `columns` in a grid `width` wide, as far as the cells stay within
/// the range of [`size_for_columns`]; a count outside it (the window
/// narrowed) may step towards the range.
pub fn step_columns(width: f32, aspect: f32, columns: usize, up: bool) -> usize {
    let next = if up { columns.saturating_sub(1).max(MIN_COLUMNS) } else { columns.max(MIN_COLUMNS) + 1 };
    // How far a count's cells are outside the range.
    let outside = |n: usize| {
        let size = raw_size_for_columns(width, aspect, n);
        (MIN_SIZE - size).max(0.0) + (size - MAX_COLUMNS_SIZE).max(0.0)
    };
    let (now, then) = (outside(columns), outside(next));
    if then == 0.0 || then < now { next } else { columns }
}

/// The grid of `count` cells of thumbnail frames of `frame` points in a
/// list `width` points wide: as many columns as fit, stretched to fill the
/// width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub columns: usize,
    pub rows: usize,
    pub cell: Vec2,
}

pub fn grid(width: f32, frame: Vec2, count: usize) -> Grid {
    let min = frame.x + 2.0 * PAD;
    // A frame of exactly a column's share (`fit_sizes`) counts as fitting.
    let columns = ((width / min + 1e-3).floor() as usize).max(1);
    Grid { columns, rows: count.div_ceil(columns), cell: egui::vec2(width / columns as f32, frame.y + 2.0 * PAD + LABEL) }
}

/// A cell of the grid: a sub-folder of the folder shown (above its
/// images), or an image, by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    Folder(usize),
    Image(usize),
}

/// Where the cells go: the sub-folders' cells first (`folders` of them, in
/// rows of their own), then the images in rows of the [`grid`], in
/// sections that each start a row under a header `header` points high: one
/// per folder when the images of the sub-folders are shown by folder,
/// otherwise one with no header.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Layout {
    pub columns: usize,
    pub cell: Vec2,
    /// A sub-folder's cell: as wide, 4:3 (see [`folder_frame`]).
    pub folder_cell: Vec2,
    pub header: f32,
    pub sections: Vec<Section>,
    count: usize,
    pub folders: usize,
    /// Height of the header above the sub-folders' rows (0: none).
    pub folders_header: f32,
    /// Height of the whole grid.
    pub height: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Section {
    /// Its first cell.
    pub first: usize,
    /// Rows of cells above it.
    row: usize,
    /// Top of its header.
    pub y: f32,
}

impl Layout {
    /// `folders` cells of sub-folders under a header `folders_header`
    /// points high, then `count` cells of images, in a list `width` points
    /// wide; `starts` are the first images of the sections, ascending
    /// (empty: one section).
    pub fn new(width: f32, frame: Vec2, folders: usize, count: usize, starts: &[usize], header: f32, folders_header: f32) -> Self {
        let g = grid(width, frame, count);
        let folder_cell = egui::vec2(g.cell.x, folder_frame(frame).y + 2.0 * PAD + LABEL);
        let starts = if starts.is_empty() { &[0][..] } else { starts };
        let mut sections = Vec::with_capacity(starts.len());
        let (mut row, mut y) = (0, folders_header + folders.div_ceil(g.columns) as f32 * folder_cell.y);
        for (k, &first) in starts.iter().enumerate() {
            let end = starts.get(k + 1).copied().unwrap_or(count).min(count);
            if first >= end {
                continue;
            }
            sections.push(Section { first, row, y });
            let rows = (end - first).div_ceil(g.columns);
            row += rows;
            y += header + rows as f32 * g.cell.y;
        }
        Self { columns: g.columns, cell: g.cell, folder_cell, header, sections, count, folders, folders_header, height: y }
    }

    /// Top left of the cell of sub-folder `j` from the top left of the grid.
    pub fn folder_pos(&self, j: usize) -> Vec2 {
        let columns = self.columns.max(1);
        egui::vec2((j % columns) as f32 * self.cell.x, self.folders_header + (j / columns) as f32 * self.folder_cell.y)
    }

    /// The sub-folders' cells of the rows between `top` and `bottom`.
    pub fn visible_folders(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        let row = |y: f32| ((y - self.folders_header) / self.folder_cell.y).max(0.0);
        let start = (row(top).floor() as usize * self.columns).min(self.folders);
        let end = (row(bottom).ceil() as usize * self.columns).min(self.folders);
        start..end.max(start)
    }

    /// Top left of `c` from the top left of the grid.
    pub fn pos(&self, c: Cell) -> Vec2 {
        match c {
            Cell::Folder(j) => self.folder_pos(j),
            Cell::Image(i) => self.cell_pos(i),
        }
    }

    /// Rows of sub-folders' cells.
    fn folder_rows(&self) -> usize {
        self.folders.div_ceil(self.columns.max(1))
    }

    /// Cells in section `k`.
    pub fn len(&self, k: usize) -> usize {
        self.sections.get(k + 1).map_or(self.count, |s| s.first) - self.sections[k].first
    }

    /// The section of cell `i`.
    fn section_of(&self, i: usize) -> usize {
        self.sections.partition_point(|s| s.first <= i).saturating_sub(1)
    }

    /// Top left of cell `i` from the top left of the grid.
    pub fn cell_pos(&self, i: usize) -> Vec2 {
        let Some(s) = self.sections.get(self.section_of(i)) else { return Vec2::ZERO };
        let local = i.saturating_sub(s.first);
        let (row, col) = (local / self.columns, local % self.columns);
        egui::vec2(col as f32 * self.cell.x, s.y + self.header + row as f32 * self.cell.y)
    }

    /// The cells of the rows between `top` and `bottom`, wholly or partly.
    pub fn visible(&self, top: f32, bottom: f32) -> std::ops::Range<usize> {
        self.index_at(top, false)..self.index_at(bottom, true).max(self.index_at(top, false))
    }

    /// The first cell of the row at `y`, or with `after` of the row after
    /// it (the cells above `y` end there).
    fn index_at(&self, y: f32, after: bool) -> usize {
        let k = self.sections.partition_point(|s| s.y <= y).saturating_sub(1);
        let Some(s) = self.sections.get(k) else { return 0 };
        let local = (y - s.y - self.header) / self.cell.y;
        if local <= 0.0 {
            return s.first;
        }
        let rows = if after { local.ceil() } else { local.floor() } as usize;
        (s.first + rows * self.columns).min(s.first + self.len(k))
    }

    /// Rows of images' cells.
    fn rows(&self) -> usize {
        self.sections.last().map_or(0, |s| s.row + self.len(self.sections.len() - 1).div_ceil(self.columns))
    }

    /// The row of `c` among all rows (the sub-folders' first) and its
    /// column.
    fn row_and_column(&self, c: Cell) -> (usize, usize) {
        match c {
            Cell::Folder(j) => (j / self.columns, j % self.columns),
            Cell::Image(i) => {
                let Some(s) = self.sections.get(self.section_of(i)) else { return (self.folder_rows(), 0) };
                let local = i.saturating_sub(s.first);
                (self.folder_rows() + s.row + local / self.columns, local % self.columns)
            }
        }
    }

    /// The cell `rows` rows below `c` (above for negative), in the same
    /// column, from the sub-folders into the images and back, stopping at
    /// the first and last rows; in a row too short for that column, its
    /// last cell. The headers are not rows.
    pub fn move_rows(&self, c: Cell, rows: isize) -> Cell {
        let (folder_rows, total) = (self.folder_rows(), self.folder_rows() + self.rows());
        if total == 0 || self.columns == 0 {
            return c;
        }
        let (row, column) = self.row_and_column(c);
        let row = (row as isize + rows).clamp(0, total as isize - 1) as usize;
        if row < folder_rows {
            return Cell::Folder((row * self.columns + column).min(self.folders - 1));
        }
        let row = row - folder_rows;
        let t = self.sections.partition_point(|x| x.row <= row) - 1;
        let s = &self.sections[t];
        Cell::Image((s.first + (row - s.row) * self.columns + column).min(s.first + self.len(t) - 1))
    }

    /// The cell before `c` (`forward`: after), in reading order: the
    /// sub-folders, then the images; `c` itself at either end.
    pub fn step(&self, c: Cell, forward: bool) -> Cell {
        match (c, forward) {
            (Cell::Folder(j), false) => Cell::Folder(j.saturating_sub(1)),
            (Cell::Folder(j), true) if j + 1 < self.folders => Cell::Folder(j + 1),
            (Cell::Folder(_), true) if self.count > 0 => Cell::Image(0),
            (Cell::Image(0), false) if self.folders > 0 => Cell::Folder(self.folders - 1),
            (Cell::Image(i), false) => Cell::Image(i.saturating_sub(1)),
            (Cell::Image(i), true) => Cell::Image((i + 1).min(self.count.saturating_sub(1))),
            (c, _) => c,
        }
    }

    /// The first cell, and the last.
    pub fn first(&self) -> Option<Cell> {
        if self.folders > 0 { Some(Cell::Folder(0)) } else { (self.count > 0).then_some(Cell::Image(0)) }
    }

    pub fn last(&self) -> Option<Cell> {
        if self.count > 0 { Some(Cell::Image(self.count - 1)) } else { self.folders.checked_sub(1).map(Cell::Folder) }
    }

    /// The cells `band` touches, in the grid's coordinates (a frame dragged
    /// over it).
    pub fn cells_in(&self, band: Rect) -> Vec<usize> {
        self.visible(band.top(), band.bottom())
            .filter(|&i| Rect::from_min_size(self.cell_pos(i).to_pos2(), self.cell).intersects(band))
            .collect()
    }

    /// The sub-folders' cells that `band` (in the grid's coordinates)
    /// touches.
    pub fn folders_in(&self, band: Rect) -> Vec<usize> {
        self.visible_folders(band.top(), band.bottom())
            .filter(|&j| Rect::from_min_size(self.folder_pos(j).to_pos2(), self.folder_cell).intersects(band))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn badges_round_trip() {
        let mut b = Badges::default();
        assert_eq!(b.to_names(), "");
        b.toggle(Badge::FileSize);
        b.toggle(Badge::Type);
        assert!(b.has(Badge::Type) && !b.has(Badge::Dimensions) && b.has(Badge::FileSize));
        assert_eq!(b.to_names(), "type,size");
        assert_eq!(Badges::from_names("type,size"), b);
        assert_eq!(Badges::from_names(" size , later ,type"), b);
        assert_eq!(Badges::from_names(""), Badges::default());
        b.toggle(Badge::Type);
        assert_eq!(b.to_names(), "size");
        b.set_all(true);
        assert!(b.all() && b.any());
        assert_eq!(b.to_names(), "type,dimensions,size,modified,created,rating");
        assert_eq!(Badges::from_names(&b.to_names()), b);
        b.set_all(false);
        assert!(!b.any() && b == Badges::default());
    }

    #[test]
    fn grid_fills_the_width() {
        let g = grid(1000.0, frame_size(160.0, 1.0), 69);
        // 172 points a cell at least: 5 fit, stretched to 200.
        assert_eq!((g.columns, g.rows), (5, 14));
        assert_eq!(g.cell, egui::vec2(200.0, 160.0 + 2.0 * PAD + LABEL));
        // 16:9 frames are lower; 9:16 ones narrower, so more fit.
        assert_eq!(grid(1000.0, frame_size(160.0, 16.0 / 9.0), 69).cell.y, 90.0 + 2.0 * PAD + LABEL);
        assert_eq!(grid(1000.0, frame_size(160.0, 9.0 / 16.0), 69).columns, 9);
        // Narrower than one cell: still one column.
        assert_eq!(grid(50.0, frame_size(160.0, 1.0), 3).columns, 1);
        assert_eq!(grid(1000.0, frame_size(160.0, 1.0), 0).rows, 0);
        // The sizes that fill the width: one column per size, the cells
        // just the frames and their padding, the next size up one column
        // fewer.
        for aspect in [1.0, 16.0 / 9.0, 9.0 / 16.0] {
            let sizes = fit_sizes(1000.0, aspect);
            assert!(!sizes.is_empty() && sizes.windows(2).all(|w| w[0] > w[1]), "{sizes:?}");
            for (k, &size) in sizes.iter().enumerate() {
                assert!((MIN_SIZE..=MAX_SIZE).contains(&size), "{size}");
                let frame = frame_size(size, aspect);
                let g = grid(1000.0, frame, 1);
                assert!((g.cell.x - frame.x - 2.0 * PAD).abs() < 0.01, "{aspect} {size}: {g:?}");
                if k > 0 {
                    assert_eq!(grid(1000.0, frame_size(sizes[k - 1], aspect), 1).columns + 1, g.columns);
                }
            }
        }
        // Too narrow for the smallest cell: none.
        assert!(fit_sizes(50.0, 1.0).is_empty());
        // Along the sizes that fill the width, the fixed steps past
        // their ends.
        let fits = [300.0, 200.0, 100.0];
        assert_eq!(step_fit(150.0, &fits, true), 200.0);
        assert_eq!(step_fit(200.0, &fits, true), 300.0);
        assert_eq!(step_fit(150.0, &fits, false), 100.0);
        assert_eq!(step_fit(100.2, &fits, false), step_size(100.2, false));
        assert_eq!(step_fit(300.0, &fits, true), step_size(300.0, true));
        assert_eq!(step_fit(150.0, &[], true), step_size(150.0, true));
    }

    #[test]
    fn columns_chosen_fill_the_width() {
        // The size for a count of columns is the one of `fit_sizes` that
        // gives that count, and fills the width exactly.
        for aspect in [1.0, 16.0 / 9.0, 9.0 / 16.0] {
            for (k, &size) in fit_sizes(1000.0, aspect).iter().enumerate() {
                let columns = grid(1000.0, frame_size(size, aspect), 1).columns;
                assert!((size_for_columns(1000.0, aspect, columns) - size).abs() < 0.01, "{aspect} {k}");
                if columns < MIN_COLUMNS {
                    assert_eq!(columns_near(1000.0, aspect, size), MIN_COLUMNS);
                    continue;
                }
                assert_eq!(columns_near(1000.0, aspect, size), columns);
                // The sizes between two counts go to the nearer one.
                assert_eq!(columns_near(1000.0, aspect, size + 1.0), columns);
                if columns > MIN_COLUMNS {
                    assert_eq!(columns_near(1000.0, aspect, size - 1.0), columns);
                    assert_eq!(columns_near(1000.0, aspect, (size + fit_sizes(1000.0, aspect)[k - 1]) / 2.0 + 1.0), columns - 1);
                }
            }
        }
        // Within the range: a column in a wide grid is a cell of the
        // largest size (twice the slider's), many columns one of the
        // smallest.
        assert_eq!(size_for_columns(8000.0, 1.0, 4), MAX_COLUMNS_SIZE);
        assert_eq!(size_for_columns(3000.0, 1.0, 4), 3000.0 / 4.0 - 2.0 * PAD);
        assert_eq!(size_for_columns(1000.0, 1.0, 40), MIN_SIZE);
        assert_eq!(columns_near(1000.0, 1.0, 5000.0), MIN_COLUMNS);
        // Steps: one column either way while the cells stay in the range,
        // never fewer than `MIN_COLUMNS`; none past the range; towards it
        // from outside.
        assert_eq!(step_columns(1000.0, 1.0, 5, true), 4);
        assert_eq!(step_columns(1000.0, 1.0, 5, false), 6);
        assert_eq!(step_columns(1000.0, 1.0, 4, true), 4);
        assert_eq!(step_columns(1000.0, 1.0, 1, true), 4);
        assert_eq!(step_columns(1000.0, 1.0, 1, false), 5);
        // The most columns within the range: those of the smallest size
        // that fills the width.
        let most = columns_near(1000.0, 1.0, *fit_sizes(1000.0, 1.0).last().unwrap());
        assert_eq!(most, 13);
        assert_eq!(step_columns(1000.0, 1.0, most, false), most);
        assert_eq!(step_columns(1000.0, 1.0, most + 3, false), most + 3);
        assert_eq!(step_columns(1000.0, 1.0, most + 3, true), most + 2);
        assert_eq!(step_columns(8000.0, 1.0, 6, true), 6);
        assert_eq!(step_columns(8000.0, 1.0, 4, false), 5);
        assert_eq!(step_columns(4000.0, 1.0, 4, true), 4);
        assert_eq!(step_columns(4000.0, 1.0, 5, true), 4);
    }

    #[test]
    fn a_band_takes_the_cells_it_touches() {
        // 10 cells of 100x50 in rows of 4: 0-3, 4-7, 8-9.
        let frame = egui::vec2(100.0 - 2.0 * PAD, 50.0 - 2.0 * PAD - LABEL);
        let l = Layout::new(400.0, frame, 0, 10, &[], 0.0, 0.0);
        assert_eq!((l.columns, l.cell), (4, egui::vec2(100.0, 50.0)));
        let band = |x0: f32, y0: f32, x1: f32, y1: f32| l.cells_in(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)));
        assert_eq!(band(150.0, 20.0, 250.0, 60.0), [1, 2, 5, 6]);
        // Below the last cell of a short row: nothing there.
        assert_eq!(band(250.0, 110.0, 390.0, 140.0), Vec::<usize>::new());
        assert_eq!(band(0.0, 0.0, 1.0, 1.0), [0]);
    }

    #[test]
    fn rows_keep_the_column() {
        // 10 cells in rows of 4: 0-3, 4-7, 8-9.
        let frame = egui::vec2(100.0 - 2.0 * PAD, 50.0);
        let l = Layout::new(400.0, frame, 0, 10, &[], 0.0, 0.0);
        assert_eq!(l.columns, 4);
        let move_rows = |i, rows| match l.move_rows(Cell::Image(i), rows) {
            Cell::Image(i) => i,
            c => panic!("{c:?}"),
        };
        assert_eq!(move_rows(1, 1), 5);
        assert_eq!(move_rows(5, -1), 1);
        assert_eq!(move_rows(1, -1), 1);
        // Under 6 there is no cell: the last one.
        assert_eq!(move_rows(6, 1), 9);
        assert_eq!(move_rows(9, 1), 9);
        // A page past either end stops at the first or last row.
        assert_eq!(move_rows(5, 10), 9);
        assert_eq!(move_rows(4, 10), 8);
        assert_eq!(move_rows(9, -10), 1);
        assert_eq!(Layout::default().move_rows(Cell::Image(3), 1), Cell::Image(3));
    }

    #[test]
    fn folders_come_first() {
        // 5 folders and 6 images in rows of 4, 50 points high: folders
        // 0-3, 4; images 0-3, 4-5.
        let frame = egui::vec2(100.0 - 2.0 * PAD, 50.0 - 2.0 * PAD - LABEL);
        let l = Layout::new(400.0, frame, 5, 6, &[], 0.0, 0.0);
        // The folders' cells are 4:3 whatever the images' frames: 88 x 66,
        // 96 points a row.
        let fh = l.folder_cell.y;
        assert_eq!(fh, 96.0);
        assert_eq!(l.folder_pos(4), egui::vec2(0.0, fh));
        assert_eq!(l.cell_pos(0), egui::vec2(0.0, 2.0 * fh));
        assert_eq!(l.cell_pos(5), egui::vec2(100.0, 2.0 * fh + 50.0));
        assert_eq!(l.height, 2.0 * fh + 100.0);
        assert_eq!(l.visible_folders(0.0, 40.0), 0..4);
        assert_eq!(l.visible_folders(fh + 10.0, 2.0 * fh - 10.0), 4..5);
        assert_eq!(l.visible_folders(2.0 * fh + 10.0, 300.0), 5..5);
        assert_eq!(l.visible(0.0, 2.0 * fh - 10.0), 0..0);
        assert_eq!(l.visible(fh + 10.0, 2.0 * fh + 40.0), 0..4);
        // A frame over the folders takes no images.
        assert_eq!(l.cells_in(Rect::from_min_max(pos2(0.0, 0.0), pos2(390.0, 2.0 * fh - 10.0))), Vec::<usize>::new());
        // Down from the folders into the images, keeping the column; a row
        // too short ends at its last cell.
        assert_eq!(l.move_rows(Cell::Folder(1), 1), Cell::Folder(4));
        assert_eq!(l.move_rows(Cell::Folder(1), 2), Cell::Image(1));
        assert_eq!(l.move_rows(Cell::Folder(4), 1), Cell::Image(0));
        assert_eq!(l.move_rows(Cell::Folder(0), 1), Cell::Folder(4));
        assert_eq!(l.move_rows(Cell::Image(2), -1), Cell::Folder(4));
        assert_eq!(l.move_rows(Cell::Image(5), -2), Cell::Folder(4));
        assert_eq!(l.move_rows(Cell::Image(5), -10), Cell::Folder(1));
        assert_eq!(l.move_rows(Cell::Folder(2), 10), Cell::Image(5));
        // Left and right go through them in order.
        assert_eq!(l.step(Cell::Folder(4), true), Cell::Image(0));
        assert_eq!(l.step(Cell::Image(0), false), Cell::Folder(4));
        assert_eq!(l.step(Cell::Folder(0), false), Cell::Folder(0));
        assert_eq!(l.step(Cell::Image(5), true), Cell::Image(5));
        assert_eq!((l.first(), l.last()), (Some(Cell::Folder(0)), Some(Cell::Image(5))));
        // Folders alone.
        let l = Layout::new(400.0, frame, 3, 0, &[], 0.0, 0.0);
        assert_eq!(l.move_rows(Cell::Folder(1), 1), Cell::Folder(1));
        assert_eq!(l.step(Cell::Folder(2), true), Cell::Folder(2));
        assert_eq!(l.last(), Some(Cell::Folder(2)));
        assert_eq!(l.height, fh);
        // Under a header 30 points high, the images under one of their own.
        let l = Layout::new(400.0, frame, 5, 6, &[], 30.0, 30.0);
        assert_eq!(l.folder_pos(0), egui::vec2(0.0, 30.0));
        assert_eq!(l.folder_pos(4), egui::vec2(0.0, 30.0 + fh));
        assert_eq!(l.sections[0].y, 30.0 + 2.0 * fh);
        assert_eq!(l.cell_pos(0), egui::vec2(0.0, 60.0 + 2.0 * fh));
        assert_eq!(l.height, 60.0 + 2.0 * fh + 100.0);
        assert_eq!(l.visible_folders(0.0, 40.0), 0..4);
        assert_eq!(l.visible_folders(40.0 + fh, 20.0 + 2.0 * fh), 4..5);
        assert_eq!(l.visible(40.0 + 2.0 * fh, 100.0 + 2.0 * fh), 0..4);
        assert_eq!(l.move_rows(Cell::Folder(4), 1), Cell::Image(0));
        // Folded: the header alone above the images.
        let l = Layout::new(400.0, frame, 0, 6, &[], 30.0, 30.0);
        assert_eq!(l.cell_pos(0), egui::vec2(0.0, 60.0));
        assert_eq!(l.first(), Some(Cell::Image(0)));
    }

    #[test]
    fn sections_start_rows_under_headers() {
        // Rows of 4 cells 80 points high; folders of 6, 2 and 5 cells:
        // 0-3, 4-5 | 6-7 | 8-11, 12.
        let frame = egui::vec2(100.0 - 2.0 * PAD, 80.0 - 2.0 * PAD - LABEL);
        let l = Layout::new(400.0, frame, 0, 13, &[0, 6, 8], 30.0, 0.0);
        assert_eq!(l.cell, egui::vec2(100.0, 80.0));
        assert_eq!(l.sections.iter().map(|s| s.y).collect::<Vec<_>>(), [0.0, 190.0, 300.0]);
        assert_eq!(l.height, 300.0 + 30.0 + 160.0);
        assert_eq!((l.len(0), l.len(1), l.len(2)), (6, 2, 5));
        assert_eq!(l.cell_pos(0), egui::vec2(0.0, 30.0));
        assert_eq!(l.cell_pos(5), egui::vec2(100.0, 110.0));
        assert_eq!(l.cell_pos(7), egui::vec2(100.0, 220.0));
        assert_eq!(l.cell_pos(12), egui::vec2(0.0, 410.0));
        // Down from the second column: the next folder's second cell; a
        // row too short for the column ends at its last cell.
        let move_rows = |i, rows| l.move_rows(Cell::Image(i), rows);
        assert_eq!(move_rows(1, 1), Cell::Image(5));
        assert_eq!(move_rows(5, 1), Cell::Image(7));
        assert_eq!(move_rows(3, 1), Cell::Image(5));
        assert_eq!(move_rows(7, 1), Cell::Image(9));
        assert_eq!(move_rows(11, -1), Cell::Image(7));
        assert_eq!(move_rows(9, 10), Cell::Image(12));
        assert_eq!(move_rows(12, -10), Cell::Image(0));
        // On screen: from the middle of the first row to a header.
        assert_eq!(l.visible(50.0, 200.0), 0..6);
        assert_eq!(l.visible(120.0, 230.0), 4..8);
        assert_eq!(l.visible(195.0, 215.0), 6..6);
        assert_eq!(l.visible(400.0, 1000.0), 8..13);
        // Empty sections are left out.
        assert_eq!(Layout::new(400.0, frame, 0, 5, &[0, 0, 5], 30.0, 0.0).sections.len(), 1);
    }

    #[test]
    fn thumbnails_fit_or_fill() {
        let square = Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(100.0, 100.0));
        // A 3:2 thumbnail, fitted: whole, letterboxed.
        let (rect, uv) = place_thumb(square, egui::vec2(300.0, 200.0), 1.0, false, true);
        assert_eq!(rect.min, pos2(10.0, 37.0));
        assert!((rect.size() - egui::vec2(100.0, 200.0 / 3.0)).length() < 1e-3, "{rect:?}");
        assert_eq!(uv, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
        // Filled: the square, the middle two thirds across.
        let (rect, uv) = place_thumb(square, egui::vec2(300.0, 200.0), 1.0, true, true);
        assert_eq!(rect, square);
        assert!((uv.min.x - 1.0 / 6.0).abs() < 1e-3 && (uv.max.x - 5.0 / 6.0).abs() < 1e-3, "{uv:?}");
        assert_eq!((uv.min.y, uv.max.y), (0.0, 1.0));
        // A small image is not enlarged either way, only cropped.
        let (rect, uv) = place_thumb(square, egui::vec2(150.0, 40.0), 1.0, true, false);
        assert_eq!(rect.size(), egui::vec2(100.0, 40.0));
        assert!((uv.width() - 100.0 / 150.0).abs() < 1e-3);
        let (rect, _) = place_thumb(square, egui::vec2(30.0, 40.0), 1.0, false, false);
        assert_eq!(rect.size(), egui::vec2(30.0, 40.0));
        // A thumbnail smaller than its image is enlarged to the frame.
        let (rect, _) = place_thumb(square, egui::vec2(60.0, 40.0), 1.0, false, true);
        assert!((rect.size() - egui::vec2(100.0, 200.0 / 3.0)).length() < 1e-3, "{rect:?}");
        // Filled frames need the thumbnail to cover them both ways, up to
        // 1.5 times enlarged.
        let square = egui::vec2(200.0, 200.0);
        assert_eq!(side_needed(square, false, Some(1.5)), 256);
        assert_eq!(side_needed(square, true, None), 256);
        assert_eq!(side_needed(egui::vec2(400.0, 400.0), true, None), 768);
        assert_eq!(side_needed(egui::vec2(512.0, 512.0), false, None), 768);
        // A 3:2 photo in a 16:9 frame: the width decides; in a 9:16 one,
        // the height times 1.5.
        assert_eq!(side_needed(egui::vec2(240.0, 135.0), true, Some(1.5)), 256);
        assert_eq!(side_needed(egui::vec2(135.0, 240.0), true, Some(1.5)), 256);
        assert_eq!(side_needed(egui::vec2(270.0, 480.0), true, Some(1.5)), 768);
        // A portrait photo in a portrait frame.
        assert_eq!(side_needed(egui::vec2(135.0, 240.0), true, Some(2.0 / 3.0)), 256);
        // Prefetching stays within what eviction keeps.
        assert_eq!(cells_in_budget(256), 411);
        assert_eq!(cells_in_budget(768), 45);
    }

    #[test]
    fn auto_proportions() {
        assert_eq!(nearest_aspect(1.5), 1.5);
        assert_eq!(nearest_aspect(1.0), 1.0);
        // A 2:1 panorama: 16:9 is the widest.
        assert_eq!(nearest_aspect(2.0), 16.0 / 9.0);
        assert_eq!(nearest_aspect(1080.0 / 2400.0), 9.0 / 16.0);
        assert_eq!(nearest_aspect(1.4), 4.0 / 3.0);
        // Mostly 3:2 photos, a few portrait ones.
        assert_eq!(common_aspect([1.5, 1.5, 0.667, 1.499, 1.333]), Some(1.5));
        // Phone screenshots.
        assert_eq!(common_aspect([0.45, 0.46, 0.5625, 1.78]), Some(9.0 / 16.0));
        // A tie: the earlier of ASPECTS.
        assert_eq!(common_aspect([1.5, 1.0]), Some(1.0));
        assert_eq!(common_aspect([]), None);
        assert_eq!(common_aspect([f32::NAN, 0.0]), None);
        let files: Vec<PathBuf> = (0..1000).map(|i| PathBuf::from(format!("{i}.jpg"))).collect();
        let s = sample(&files);
        assert_eq!(s.len(), AUTO_SAMPLE);
        assert_eq!((s[0].as_path(), s[199].as_path()), (Path::new("0.jpg"), Path::new("995.jpg")));
        assert_eq!(sample(&files[..3]).len(), 3);
        assert_eq!(aspect_name(16.0 / 9.0), "16:9");
    }

    #[test]
    fn sizes() {
        assert_eq!(side_for(64.0), 96);
        assert_eq!(side_for(200.0), 256);
        assert_eq!(side_for(257.0), 768);
        assert_eq!(side_for(769.0), 1280);
        assert_eq!(side_for(5000.0), 1280);
        assert_eq!(step_size(160.0, true), 192.0);
        assert_eq!(step_size(150.0, false), 128.0);
        assert_eq!(step_size(320.0, true), 384.0);
        assert_eq!(step_size(512.0, true), 512.0);
        assert_eq!(step_size(64.0, false), 64.0);
    }
}
