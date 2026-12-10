//! The viewer: which file is current, what is on screen, and what the
//! commands do.
//!
//! `current` is the file the user is on; `shown` is what is on screen,
//! which stays the previous image until the current one is decoded, so
//! browsing never flashes an empty window. Decoded images become textures
//! in `cache`, which keeps the current file and its two neighbours; the
//! neighbours are decoded ahead ([`App::update_wanted`]), so the next image
//! usually appears at once.
//!
//! The gallery (`gallery`, opened with G, Enter or a double click) shows the
//! same folder and current file as a grid of thumbnails.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, FontId, PointerButton, Rect, Sense, TextureHandle, Vec2};

use crate::crop::Crop;
use crate::editors::Editor;
use crate::edit;
use crate::favorites::{self, Favorites};
use crate::folder::{self, Order, Scan, SortKey};
use crate::gallery::{self, Cell, Gallery, Scroll};
use crate::history::{History, Place};
use crate::i18n::LangChoice;
use crate::input::{Arrow, Cmd, Mode, Move, RightClick, Wheel};
use crate::query::{self, Query};
use crate::loader::{Decoded, Loader, Meta, Pixels};
use crate::metadata::Kinds;
use crate::selection::Selection;
use crate::texture::Texture;
use crate::view::{self, View, Zoom};
use crate::win;

/// Default background of the image area.
pub const DEFAULT_BACKGROUND: Color32 = Color32::from_rgb(0x1c, 0x1c, 0x1c);

/// Backgrounds offered in View → Background, the default first.
pub fn background_presets() -> [(Color32, &'static str); 4] {
    [
        (DEFAULT_BACKGROUND, tr!("Dark (default)", "Тёмный (по умолчанию)")),
        (Color32::BLACK, tr!("Black", "Чёрный")),
        (Color32::from_gray(0x80), tr!("Grey", "Серый")),
        (Color32::WHITE, tr!("White", "Белый")),
    ]
}

/// `#rrggbb` as kept in the settings.
pub fn background_to_hex(c: Color32) -> String {
    format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())
}

/// A colour saved by [`background_to_hex`] (any CSS hex form), opaque.
pub fn background_from_hex(s: &str) -> Option<Color32> {
    let [r, g, b, _] = Color32::from_hex(s.trim()).ok()?.to_srgba_unmultiplied();
    Some(Color32::from_rgb(r, g, b))
}

/// Colour of text and the spinner drawn on `bg`: dark on light
/// backgrounds, light on dark ones.
pub fn ink_on(bg: Color32) -> Color32 {
    let luma = 0.299 * bg.r() as f32 + 0.587 * bg.g() as f32 + 0.114 * bg.b() as f32;
    if luma > 140.0 { Color32::from_gray(70) } else { Color32::from_gray(170) }
}

/// How long a notice stays in the status bar.
const NOTICE_TIME: Duration = Duration::from_secs(4);
/// Esc or a close repeated within this gives up the marks.
const DISCARD_TIME: Duration = Duration::from_secs(4);
/// A window cloaked at start-up is shown after this at the latest.
const UNCLOAK_TIMEOUT: Duration = Duration::from_secs(1);
/// Frames the window paints, cloaked, before it is shown at start-up.
const PAINTED_TO_SHOW: u64 = 3;
/// A spinner appears when an image takes longer than this.
const SPINNER_DELAY: Duration = Duration::from_millis(250);
/// Images decoded ahead in the direction of travel: the first always, the
/// others within `CACHE_BUDGET`, so that every decoder thread works while
/// a key is held. One image behind is kept for turning back.
const AHEAD: usize = 3;
/// Pixels of the textures kept at most, the current image included: four
/// 24-megapixel photos, about half a gigabyte of texture memory.
const CACHE_BUDGET: usize = 100_000_000;
/// Opening more files than this in an editor asks first: many editors
/// open a window for each.
const EDIT_WITHOUT_ASKING: usize = 5;
/// Renames and saves Ctrl+Z can undo, the latest last.
const UNDO_STEPS: usize = 20;
/// The old contents of saved files kept for Ctrl+Z, at most; the oldest
/// are forgotten first, the latest always kept.
const UNDO_BYTES: usize = 512 << 20;
/// While the filter's properties are read, it is applied anew at most so
/// often (each time the grid may change under the pointer).
const PROPS_APPLY: Duration = Duration::from_millis(400);
/// Past so many images' properties kept, they are forgotten.
const PROPS_KEPT: usize = 200_000;

const MENU_BAR_KEY: &str = "menu_bar";
const ESC_CLOSES_KEY: &str = "esc_closes";
const CONFIRM_DELETE_KEY: &str = "confirm_delete";
const TOOLBAR_KEY: &str = "toolbar";
const STATUS_BAR_KEY: &str = "status_bar";
/// How long after qview wrote a file the watcher's report of it is not
/// taken as another program's write (see `poll_watch`).
const OWN_CHANGE_GRACE: Duration = Duration::from_secs(3);
const BACKGROUND_KEY: &str = "background";
const CHECKER_KEY: &str = "checker";
const FILTER_KEY: &str = "filter";
const LINEAR_MIPS_KEY: &str = "linear_mips";
pub const COLOUR_MODE_KEY: &str = "colour_management";
const ZOOM_KEY: &str = "zoom";
const THUMB_SIZE_KEY: &str = "thumb_size";
const MARK_PRESETS_KEY: &str = "mark_presets";
const MARK_LIST_KEY: &str = "mark_list";
const SAVE_QUALITY_KEY: &str = "save_quality";
const METADATA_REMOVE_KEY: &str = "metadata_remove";
const THUMB_COLUMNS_KEY: &str = "thumb_columns";
const TREE_WIDTH_KEY: &str = "tree_width";
const INFO_KEY: &str = "info_panel";
const FOLDERS_KEY: &str = "folders_folded";
const NAVIGATOR_KEY: &str = "navigator";
const NAVIGATOR_HIDES_KEY: &str = "navigator_hides";
const NAVIGATOR_CORNER_KEY: &str = "navigator_corner";
/// With `navigator_hides`, how long the navigator stays after the view last
/// changed, and how long it then takes to fade out.
const NAVIGATOR_HOLD: f32 = 1.5;
const NAVIGATOR_FADE: f32 = 0.3;
const PATH_FOLLOWS_KEY: &str = "path_follows_grid";
const INFO_WIDTH_KEY: &str = "info_width";
const HISTOGRAM_KEY: &str = "info_histogram";
const HISTOGRAM_CHANNELS_KEY: &str = "info_histogram_channels";
const COLOUR_KEY: &str = "info_colour";
const SLIDESHOW_SECONDS_KEY: &str = "slideshow_seconds";
const SLIDESHOW_LOOP_KEY: &str = "slideshow_loop";
/// Seconds an image of a slideshow stays by default.
pub const SLIDESHOW_SECONDS: u32 = 5;
const THUMB_FILL_KEY: &str = "thumb_fill";
const THUMB_BADGES_KEY: &str = "thumb_badges";
const THUMB_CACHE_KEY: &str = "thumb_cache";
const THUMB_CACHE_MB_KEY: &str = "thumb_cache_mb";
const THUMB_ASPECT_KEY: &str = "thumb_aspect";
/// `thumb_aspect` in the settings when it is Auto.
const AUTO: &str = "auto";
const LANGUAGE_KEY: &str = "language";
const THEME_KEY: &str = "theme";
const SORT_KEY: &str = "sort";
const SORT_DESCENDING_KEY: &str = "sort_descending";
const FAVORITES_SORT_KEY: &str = "favorites_sort";
const FAVORITES_SORT_DESCENDING_KEY: &str = "favorites_sort_descending";
const CHECK_UPDATES_KEY: &str = "check_updates";
const LAST_UPDATE_CHECK_KEY: &str = "last_update_check";
const BY_FOLDER_KEY: &str = "by_folder";
/// The editor chosen last (see `editors`): its handler's name and how it is
/// shown.
const EDITOR_KEY: &str = "editor";
/// The keys changed from their defaults (`keymap::Keymap::to_setting`).
const KEYS_KEY: &str = "keys";
const EDITOR_NAME_KEY: &str = "editor_name";
/// The window's normal rectangle (`win::normal_rect`), as "left,top,right,bottom":
/// eframe saves a maximized window with its maximized size, which it would
/// then be restored to.
const WINDOW_NORMAL_KEY: &str = "window_normal";

#[derive(Clone)]
pub struct Picture {
    pub texture: Rc<Texture>,
    pub meta: Meta,
}

impl Picture {
    /// Size in image pixels (of the file, not of a shrunk texture).
    pub fn size(&self) -> Vec2 {
        egui::vec2(self.meta.width as f32, self.meta.height as f32)
    }
}

pub enum Slot {
    Ready(Picture),
    Failed(String),
}

/// A file being renamed (F2): the name as typed, and why it could not be
/// used.
pub struct Rename {
    pub path: PathBuf,
    pub name: String,
    pub error: Option<String>,
    /// Focus the name on the next frame, and with `select` select it but
    /// the extension, as Explorer does.
    pub focus: bool,
    pub select: bool,
}

/// A folder to make: in the folder shown (`transfer` None), or beside the
/// current image, or those chosen, to move them into (Alt+N, `Some(false)`)
/// or copy them into (Shift+Alt+N, `Some(true)`); where, the name as
/// typed, and why it could not be used.
pub struct NewFolder {
    pub parent: PathBuf,
    pub name: String,
    pub transfer: Option<bool>,
    pub error: Option<String>,
    /// Focus the name on the next frame, and with `select` select it.
    pub focus: bool,
    pub select: bool,
}

/// What Ctrl+Z undoes, all of it at once.
pub enum Undo {
    /// Files renamed, `(old, new)`.
    Rename(Vec<(PathBuf, PathBuf)>),
    /// Files moved into a folder (Alt+1 to Alt+9, the Move to Folder
    /// menu), `(old, new)`; `created`: the folder made for them (Alt+N),
    /// removed again if it is empty once they are back.
    Move { pairs: Vec<(PathBuf, PathBuf)>, created: Option<PathBuf> },
    /// Copies made in a folder (Shift+Alt+1 to Shift+Alt+9, the Copy to
    /// Folder menu), where no file of the name was: undone by deleting
    /// them; `created` as for `Move`.
    Copy { copies: Vec<PathBuf>, created: Option<PathBuf> },
    /// Files saved (turned, cropped, converted): each one's contents
    /// before, None if saving made it.
    Save(Vec<(PathBuf, Option<edit::Before>)>),
    /// Files rated (Ctrl+0 to Ctrl+5): each one's rating before, in stars.
    Rating(Vec<(PathBuf, u8)>),
    /// Dates changed (Change Date Taken): each file's contents, if they
    /// changed, and its own dates before.
    Dates(Vec<crate::dates::Before>),
}

/// A file rated: the stars asked for, and the rating it had or why not.
type Rated = (PathBuf, u8, Result<u8, crate::rating::Error>);

/// Ratings being written on a thread (`App::rate`), and how each went.
struct Rating {
    rx: mpsc::Receiver<Vec<Rated>>,
    /// Ctrl+Z giving the old ratings back: no step to undo, a notice of
    /// its own.
    undo: bool,
}

/// A file whose dates were changed, how it was before, and its date taken
/// now; or why not.
type Dated = (PathBuf, Result<(crate::dates::Before, Option<crate::info::DateTime>), String>);

/// Dates being changed on a thread (Change Date Taken), one file after
/// another.
struct Dating {
    total: usize,
    rx: mpsc::Receiver<Dated>,
    done: Vec<Dated>,
}

/// Files to open in an editor once the user agrees (more than
/// `EDIT_WITHOUT_ASKING`): the editor chosen for them, if any.
pub struct EditRequest {
    pub files: Vec<PathBuf>,
    pub editor: Option<Editor>,
}

/// Files sent to the Recycle Bin, and how it went (see `App::delete`).
type Deleted = (Vec<PathBuf>, Result<(), String>);

/// What a run of `Saving` jobs makes, as the notices say it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Batch {
    /// Copies in another format (Convert To).
    Convert,
    /// Metadata removed (Remove Metadata), from copies or the files
    /// themselves.
    Metadata,
    /// Copies shrunk or converted (Save With Options for several).
    Options,
}

/// Images being saved on a thread, one after another (see `edit::save`).
struct Saving {
    jobs: Vec<edit::Job>,
    /// Copies in another format (Convert To): the originals stay current.
    convert: bool,
    /// What the copies are, for the notices.
    batch: Batch,
    done: mpsc::Receiver<Result<edit::Saved, String>>,
    /// The outcomes so far, in the order of `jobs`.
    results: Vec<Result<edit::Saved, String>>,
}

/// A PDF being made on a thread (File → Save as PDF, see `pdf`).
struct Pdfing {
    dst: PathBuf,
    total: usize,
    /// Pages written so far.
    done: usize,
    stop: Arc<std::sync::atomic::AtomicBool>,
    rx: mpsc::Receiver<crate::pdf::Progress>,
}

/// Several files being renamed at once (F2 with several images chosen in
/// the gallery): a name and the first number (see `rename::numbered`).
pub struct BatchRename {
    /// The folders chosen first (`dirs` of them), then the images.
    pub paths: Vec<PathBuf>,
    pub dirs: usize,
    /// The template of the names (`rename::templated`).
    pub base: String,
    pub start: u32,
    /// A number is added when the template does not place one.
    pub number: bool,
    /// The dates of `paths` for the template, read on a thread when the
    /// dialog opens.
    pub dates: Option<Vec<crate::rename::Dates>>,
    /// The dates as read, in the order the dialog opened with: rows may
    /// be dragged meanwhile, so they are matched by path.
    dates_rx: Option<std::sync::mpsc::Receiver<Vec<(PathBuf, crate::rename::Dates)>>>,
    pub error: Option<String>,
    /// Focus the name on the next frame.
    pub focus: bool,
}

impl BatchRename {
    /// The dialog for `paths` (the first `dirs` folders) with `base` as
    /// the template to start from; their dates are read on a thread.
    pub fn new(paths: Vec<PathBuf>, dirs: usize, base: String) -> Self {
        let (tx, rx) = std::sync::mpsc::channel();
        let read = paths.clone();
        std::thread::Builder::new()
            .name("rename dates".into())
            .spawn(move || {
                let dates = crate::rename::read_dates(&read);
                let _ = tx.send(read.into_iter().zip(dates).collect());
            })
            .ok();
        Self { paths, dirs, base, start: 1, number: true, dates: None, dates_rx: Some(rx), error: None, focus: true }
    }

    /// Move the item `from` to before the item `to` (`paths.len()`: to the
    /// end) in the order, as dragged in the dialog, its dates with it; a
    /// folder stays among the folders, a file among the files.
    pub fn move_item(&mut self, from: usize, to: usize) {
        let n = self.paths.len();
        if from >= n {
            return;
        }
        let (first, end) = if from < self.dirs { (0, self.dirs) } else { (self.dirs, n) };
        let to = to.clamp(first, end);
        let dest = if to > from { to - 1 } else { to };
        if dest == from {
            return;
        }
        let path = self.paths.remove(from);
        self.paths.insert(dest, path);
        if let Some(dates) = &mut self.dates {
            let d = dates.remove(from);
            dates.insert(dest, d);
        }
    }

    /// Take the dates once they are read, in the order of `paths` now.
    pub fn poll_dates(&mut self) {
        if let Some(rx) = &self.dates_rx
            && let Ok(read) = rx.try_recv()
        {
            let read: HashMap<PathBuf, crate::rename::Dates> = read.into_iter().collect();
            self.dates = Some(self.paths.iter().map(|p| read.get(p).copied().unwrap_or_default()).collect());
            self.dates_rx = None;
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dialog {
    About,
    /// The settings window, on `App::settings_page`.
    Settings,
}

pub struct App {
    /// The quit under way is for the update's installer, started by
    /// `on_exit` after eframe's save.
    installing_update: bool,
    loader: Loader,
    /// The OpenGL context, for the image textures (`texture::Texture`).
    gl: Arc<glow::Context>,
    /// Images of the folder of `current`, in Explorer's order.
    pub files: Vec<PathBuf>,
    /// The folder of `files`.
    pub dir: Option<PathBuf>,
    /// `files` has the images of all the sub-folders of `dir` too, folder
    /// by folder ("With sub-folders, by folder" or "..., one list" in the list above the gallery's grid; folders chosen in
    /// the tree are listed the same way).
    pub deep: bool,
    /// Where each folder's images start in `files` (each group's, while
    /// duplicates are shown).
    pub starts: Vec<usize>,
    /// The duplicates looked for or shown in the gallery (View → Find
    /// Duplicates); None for the listing as it is.
    pub dups: Option<Dups>,
    /// With `deep`, each folder's images are ordered and shown on their
    /// own, under a header in the gallery; otherwise in one order.
    pub by_folder: bool,
    /// The listing of `dir` while it runs.
    pub scan: Option<Scan>,
    /// The order of `files` (View → Sort).
    pub sort: Order,
    /// The order of the favourites, their own: by when they were marked
    /// unless chosen otherwise.
    pub favorites_sort: Order,
    /// Where `current` was in `files` before the folder was listed again:
    /// its successor takes that place if it has gone and its place in the
    /// new listing is not known (see `poll_scan`).
    place: Option<usize>,
    /// Scroll the gallery to the current image once the listing is in:
    /// it moved when the order changed.
    centre_after_scan: bool,
    /// The sub-folder whose cell gets the cursor once the listing is in:
    /// the one returned from (Back, Up, the folder above chosen in the
    /// tree), so that a long list of folders is not scrolled through again.
    refocus: Option<PathBuf>,
    /// The file the user is on.
    pub current: Option<PathBuf>,
    /// Position of `current` in `files`, once the folder is listed.
    pub index: Option<usize>,
    /// When `current` last changed, for the spinner.
    current_since: Instant,
    /// What is on screen.
    pub shown: Option<(PathBuf, Picture)>,
    pub cache: HashMap<PathBuf, Slot>,
    /// Decoded images waiting for their texture (see `poll_decoded`).
    pending: Vec<Decoded>,
    /// Pixels of the textures in `cache` that start at a mip level above 0
    /// (see `texture::Texture`), until the levels below are uploaded.
    partial: HashMap<PathBuf, Pixels>,
    pub view: View,
    /// The image area of the last frame.
    pub viewport: Rect,
    /// The navigator over an image larger than the window (N; persisted).
    pub navigator: bool,
    /// It shows only for a moment after the view changes, and under the
    /// pointer (persisted).
    pub navigator_hides: bool,
    /// The corner of the image area it is in (persisted).
    pub navigator_corner: view::Corner,
    /// The navigator dragged: from the window's centre to the pointer, so
    /// that a window grabbed off its centre does not jump.
    nav_grab: Option<Vec2>,
    /// The image's place in the last frame, and when it last changed or
    /// the navigator was under the pointer (`navigator_hides`).
    nav_place: Rect,
    nav_active: Instant,
    /// The menu bar; hidden, the context menus offer to show it (M).
    pub show_menu_bar: bool,
    pub show_toolbar: bool,
    pub show_status_bar: bool,
    /// Esc in the viewer closes the program; otherwise (the default) it
    /// opens the gallery.
    pub esc_closes: bool,
    /// Deleting files asks first (the default); off, Delete moves them
    /// to the Recycle Bin at once. Folders are always asked about.
    pub confirm_deletion: bool,
    /// "Don't ask again" ticked in the delete dialog.
    pub dont_ask_delete: bool,
    /// Background of the image area.
    pub background: Color32,
    /// A checkerboard behind the image, seen where it is transparent.
    pub checker: bool,
    /// The mip levels averaged in linear light (`loader::set_linear_mips`;
    /// read by `main` before the first image is decoded).
    pub linear_mips: bool,
    /// What the images' colours are converted to (`colour::set_mode`; read
    /// by `main` before the first image is decoded).
    pub colour_mode: crate::colour::Mode,
    /// Its texture, made when first painted.
    checker_texture: Option<TextureHandle>,
    /// How the image is filtered when not at 100% (View → Filtering).
    pub filter: view::Filter,
    /// The filters' programs, made when first needed; None if one cannot
    /// be made (a mesh then, see `paint_picture`).
    programs: HashMap<view::Filter, Option<Arc<crate::filter::Program>>>,
    /// The program of the filter chosen is made in this frame.
    program_due: bool,
    /// The files the delete confirmation asks about.
    pub confirm_delete: Option<Vec<PathBuf>>,
    /// How many of `confirm_delete` are folders: the first ones.
    pub delete_folders: usize,
    pub rename: Option<Rename>,
    pub batch_rename: Option<BatchRename>,
    /// The images chosen in the gallery (see `selection`).
    pub selection: Selection,
    /// The editor chosen last, which Ctrl+E opens (kept between runs).
    pub editor: Option<Editor>,
    /// The editors Windows offers, by extension, read once.
    editors: HashMap<String, Vec<Editor>>,
    /// Those listed in the Edit With menu this frame, which
    /// `Cmd::EditWith` counts in.
    pub menu_editors: Vec<Editor>,
    /// The folders listed in the Move to Folder menu this frame (the
    /// parent folder and the sub-folders of the image's folder), which
    /// `Cmd::MoveToListed` counts in.
    pub menu_folders: Vec<PathBuf>,
    /// The sub-folders of the image's folder read for that menu when the
    /// listing is not that folder alone: the folder and what it holds
    /// (forgotten by a new listing and by a move).
    sibling_folders: Option<(PathBuf, Vec<PathBuf>)>,
    /// A folder being named, to move or copy the images into.
    pub new_folder: Option<NewFolder>,
    /// An editor being started on a thread.
    opening: Option<mpsc::Receiver<Result<(), String>>>,
    /// Many files to open in an editor, waiting for the user's yes.
    pub confirm_edit: Option<EditRequest>,
    /// The renames and saves of this session, for Ctrl+Z.
    pub undo: Vec<Undo>,
    /// The frame of C over the current image, while it is cropped.
    pub crop: Option<Crop>,
    /// The marks of A over the current image, while it is marked.
    pub annotating: Option<crate::annotate::Annotating>,
    /// The tool and style marked with last, for the next image.
    mark_style: crate::annotate::Style,
    /// The user's presets of marks (the marking bar's Presets), kept as
    /// `mark_presets`.
    pub mark_presets: Vec<crate::annotate::Preset>,
    /// The list of the marks beside the image while marking (O), kept as
    /// `mark_list`.
    pub mark_list: bool,
    /// Save With Options' dialog, while it is open.
    pub save_options: Option<crate::ui::save_options::SaveOptions>,
    /// The quality of JPEGs encoded anew, chosen in the settings or last in
    /// Save With Options, kept as `save_quality`.
    pub save_quality: u8,
    /// Remove Metadata's dialog, while it is open.
    pub remove_metadata: Option<crate::ui::remove_metadata::RemoveMetadata>,
    /// Save With Options for the images chosen in the gallery, while open.
    pub batch_save: Option<crate::ui::batch_save::BatchSave>,
    /// Its choices, kept for the session.
    pub batch_settings: crate::ui::batch_save::BatchSettings,
    /// The kinds Remove Metadata removed last, kept as `metadata_remove`.
    pub metadata_remove: Kinds,
    saving: Option<Saving>,
    /// Save as PDF under way.
    pdf: Option<Pdfing>,
    /// The current file was saved over: when it is decoded again, the
    /// view's rotation, now in the file, is dropped.
    reloading: Option<PathBuf>,
    /// The folder shown, watched for what other programs do to it (see
    /// `poll_watch`); follows `dir` and `deep`.
    watcher: Option<crate::watch::Watcher>,
    /// Files qview itself wrote lately, with when: the watcher reports
    /// them too, and they are not decoded a second time for that.
    own_changes: Vec<(PathBuf, Instant)>,
    /// The folders shown before and after this one, for Back and Forward.
    pub history: History,
    /// The favourite images (S), listed in the gallery as `favorites::DIR`.
    pub favorites: Favorites,
    /// The folders pinned to Quick Access: under it in the tree, cells in
    /// its grid (`favorites::PINNED_DIR`), and with a key (Alt+1 to Alt+9)
    /// the folders the current image is moved or copied into.
    pub pinned: Favorites,
    /// Clearing the favourites waits for the user's yes.
    pub confirm_clear_favorites: bool,
    /// Unpinning every folder from Quick Access waits for the user's yes.
    pub confirm_unpin_all: bool,
    /// The favourites gone from their folders, looked for at start-up, so
    /// that their count is right before they are listed.
    favorites_gone: Option<mpsc::Receiver<Vec<PathBuf>>>,
    /// The pinned folders gone (deleted or renamed outside), looked for at
    /// start-up and on F5 in the gallery.
    pinned_gone: Option<mpsc::Receiver<Vec<PathBuf>>>,
    /// Files being copied to a folder by the shell.
    copying: Option<Copying>,
    /// Ratings being written (Ctrl+0 to Ctrl+5).
    rating: Option<Rating>,
    /// Change Date Taken's dialog, while it is open.
    pub change_dates: Option<crate::ui::dates::ChangeDates>,
    /// Its choices of the files' own dates (created, modified), kept for
    /// the session.
    pub file_dates: [bool; 2],
    /// Dates being changed on a thread (see dates::apply).
    dating: Option<Dating>,
    /// Files being moved to a folder on another drive by the shell.
    moving: Option<Moving>,
    /// The listing as it came, before the gallery's filter: `files` is what
    /// of it passes `name_filter`.
    listed: Vec<PathBuf>,
    /// The sub-folders of `dir` listed alone, as the gallery shows them
    /// above its images (not those of the favourites, an archive or a
    /// listing with the sub-folders); `folders` is what of them passes the
    /// filter.
    listed_folders: Vec<PathBuf>,
    /// The comic book archives of a folder listed alone (`archive::COMICS`),
    /// shown after its sub-folders, among the cells of `folders`, and
    /// opened as they are.
    listed_comics: Vec<PathBuf>,
    pub folders: Vec<PathBuf>,
    /// The gallery's section of the sub-folders is folded to its header
    /// (a click on it).
    pub folders_folded: bool,
    /// By folder, the path above the grid goes on to the folder of the
    /// section at the top of the grid (on by default).
    pub path_follows_grid: bool,
    /// That folder as the path showed it this frame: the grid, drawn after
    /// the path, repaints when its scrolling has changed it.
    pub path_folder: Option<PathBuf>,
    /// The cell of `folders[k]` has the gallery's cursor instead of the
    /// current image: Enter opens it, the file commands do nothing.
    pub folder_focus: Option<usize>,
    /// The gallery's filter (Ctrl+F, `query`); empty: none. Kept
    /// while the same folder is listed again, cleared for another.
    pub name_filter: String,
    /// What the filter's terms of properties (`query`) have read of the
    /// images: kept by path across listings, forgotten with a file's
    /// contents (`forget_files`), moved with its name (`moved`).
    pub props: HashMap<PathBuf, query::Props>,
    /// Those being read for the filter, one reading at a time.
    pub props_reading: Option<query::Reading>,
    /// Properties have come since the filter was last applied, and when
    /// it was: while they come, at most every `PROPS_APPLY`.
    props_fresh: bool,
    props_applied: Instant,
    /// Where the filter's ready-made terms were drawn, and in which frame:
    /// they stay while the pointer is over them, the field having lost the
    /// focus to a press on one.
    pub filter_chips_rect: Option<(Rect, u64)>,
    /// Its field had the focus when last drawn. egui takes the focus away
    /// on Esc before the frame begins, so by then the field no longer has
    /// it: its Esc would close the gallery.
    pub filter_focused: bool,
    /// The field is wanted in this frame (`/`, Ctrl+F, the magnifier), before
    /// it has the focus.
    pub filter_open: bool,
    /// `dir` is a ZIP archive (`archive`), listed as a folder.
    pub archive: bool,
    /// The information panel (I) is shown, and its width in points.
    pub show_info: bool,
    pub info_width: f32,
    /// The slideshow (Shift+F), while it runs.
    pub slideshow: Option<Slideshow>,
    /// The display is kept from turning off (`win::keep_display`) while
    /// the slideshow runs; what was last asked for.
    display_kept: bool,
    /// Seconds each image stays, and whether it starts over after the
    /// last one (View → Slideshow; persisted).
    pub slideshow_seconds: u32,
    pub slideshow_loop: bool,
    /// What it shows of the current image, read on a thread.
    pub info: Option<InfoSlot>,
    /// The panel's Histogram section is open (persisted): only then are
    /// histograms counted (`update_histogram`).
    pub show_histogram: bool,
    /// The channels its graph shows (persisted).
    pub histogram_channels: crate::histogram::Channels,
    /// The panel's Colour section is open (persisted): only then is the
    /// current image kept in memory (`update_colour`).
    pub show_colour: bool,
    /// The current image's pixels for the Colour section, read again from
    /// its file on a thread.
    pub colour_pixels: Option<PixelSlot>,
    /// The visible part of an enlarged drawing, drawn anew at the screen's
    /// resolution (`detail`).
    detail: crate::detail::Detail,
    /// The pixel under the pointer, found while the image area is drawn.
    pub picked: Option<Picked>,
    /// The pixel the image's context menu was opened on.
    pub menu_picked: Option<Picked>,
    /// What the panel says of the gallery's focused folder or of the
    /// images chosen, counted on a thread (`update_stats`).
    pub stats: Option<StatsSlot>,
    /// The current image's histogram counted from the file read again,
    /// when it was decoded before the section was opened.
    pub histogram: Option<HistogramSlot>,
    /// Copy Image or Paste under way on a thread (`clipboard`).
    clipboard: Option<mpsc::Receiver<Clipped>>,
    /// Set as Wallpaper, or the files for Print, under way on a thread.
    handing: Option<mpsc::Receiver<Handed>>,
    /// Made when the gallery is first opened.
    pub gallery: Option<Gallery>,
    /// The gallery is shown instead of the image.
    pub gallery_open: bool,
    /// The image area got the last click. A double click on it counts only
    /// then: the third click of a triple click on a thumbnail, which lands
    /// on the image the first two opened, is not a request to go back.
    image_clicked: bool,
    /// Size of the gallery's thumbnails, in points. While the columns are
    /// chosen (`thumb_columns`), the size the grid found for them.
    pub thumb_size: f32,
    /// The number of columns of the gallery's grid when chosen instead of
    /// the thumbnail size (the button beside the slider): the cells then
    /// fill the width whatever it becomes (`gallery::size_for_columns`).
    pub thumb_columns: Option<usize>,
    /// Width of the gallery's folder tree, in points.
    pub tree_width: f32,
    /// The gallery's thumbnails fill their cells, cropped.
    pub thumb_fill: bool,
    /// What the gallery's cells show over their thumbnails (View →
    /// Thumbnail Badges), persisted as `thumb_badges`.
    pub thumb_badges: gallery::Badges,
    /// qview's own cache of the thumbnails it decodes itself (the settings'
    /// Gallery page, `thumbcache`), persisted as `thumb_cache`.
    pub thumb_cache: bool,
    /// Its limit in megabytes, persisted as `thumb_cache_mb`.
    pub thumb_cache_mb: u32,
    /// Proportions of the gallery's cells, one of `gallery::ASPECTS`;
    /// `None`: Auto, those of most images of the folder.
    pub thumb_aspect: Option<f32>,
    /// Interface language, chosen in the settings.
    pub lang: LangChoice,
    /// The tint of the window's grounds, chosen in the settings.
    pub theme: crate::ui::theme::Theme,
    /// The update check (off unless enabled in the settings).
    pub updates: crate::update::Updates,
    /// The page the settings window shows; kept while the program runs.
    pub settings_page: crate::ui::settings::Page,
    /// The keys (`keymap`), published for `input::keys` and the labels.
    pub keys: crate::keymap::Keymap,
    /// The Keyboard shortcuts page's state.
    pub key_page: crate::ui::settings::KeyPage,
    deleting: Option<mpsc::Receiver<Deleted>>,
    /// The folders among the paths being deleted (known before they go).
    deleting_folders: Vec<PathBuf>,
    pub dialog: Option<Dialog>,
    /// `dialog` was opened this frame.
    pub dialog_fresh: bool,
    notice: Option<(String, Instant)>,
    pub wheel: Wheel,
    /// The right button's press held back until its release (`RightClick`).
    right_click: RightClick,
    /// Direction of the last move, to decode ahead in that direction first.
    forward: bool,
    title: String,
    /// The app icon of the start screen and of About, rasterised for the
    /// display (see `ui::app_icon`).
    pub start_icon: Option<TextureHandle>,
    pub about_icon: Option<TextureHandle>,
    /// The Licenses window, shown in place of About; closed, About is
    /// shown again.
    pub licenses: Option<crate::ui::licenses::LicensesView>,
    /// Icons of the file types in the associations dialog, rasterised for
    /// the display, with the pixel size they were made for.
    pub type_icons: Option<(u32, Vec<TextureHandle>)>,
    /// What the associations dialog's last button did, shown in it.
    pub assoc_message: Option<String>,
    /// Commands clicked in menus and on the toolbar, run after drawing.
    pub clicked: Vec<Cmd>,
    first_image_logged: bool,
    /// The window handle, when it is a Win32 window.
    hwnd: Option<isize>,
    /// In full screen in the last frame: the window's normal rectangle is
    /// then the screen's, and is not saved.
    fullscreen: bool,
    /// While the window is cloaked: when to show it (see `App::uncloak`).
    cloak: Option<Cloak>,
    /// The animation of the image on screen, while it plays.
    pub player: Option<crate::anim::Player>,
    /// The pages of the image on screen being turned (`.` and `,`), while
    /// one is decoded or was last.
    pager: Option<crate::pages::Pager>,
}

/// Files being copied by the shell on a thread (see `win::copy_to`).
struct Copying {
    done: mpsc::Receiver<Result<(), String>>,
    to: PathBuf,
    count: usize,
    /// The copies that would be new in `to` (Shift+Alt+1 to 9), for the
    /// notice and Ctrl+Z; None: the favourites (Copy All to Folder).
    fresh: Option<Vec<PathBuf>>,
    /// The folder made for them (Shift+Alt+N), for Ctrl+Z.
    created: Option<PathBuf>,
}

/// Files being moved by the shell on a thread (see `win::move_to`).
struct Moving {
    done: mpsc::Receiver<Result<(), String>>,
    /// Each file and where it goes.
    pairs: Vec<(PathBuf, PathBuf)>,
    /// Remember the move for Ctrl+Z (not when it is one).
    undoable: bool,
    /// The folder made for them (Alt+N), for Ctrl+Z.
    created: Option<PathBuf>,
    /// Undoing a move into a folder made for it: the folder to remove
    /// once the files are back, if it is empty then.
    remove_empty: Option<PathBuf>,
}

/// The name of a folder for a message: a drive's root has none, so its
/// path.
pub fn folder_label(path: &Path) -> String {
    match path.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => path.display().to_string(),
    }
}

/// The commands that change the files (or the favourites), refused for the
/// images of an archive. Save goes to Save As there (`edit::can_overwrite`).
fn changes_files(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Delete
            | Cmd::Rename
            | Cmd::ConvertTo(_)
            | Cmd::RemoveMetadata
            | Cmd::ChangeDates
            | Cmd::Edit
            | Cmd::EditWith(_)
            | Cmd::EditWithOther
            | Cmd::Favorite
            | Cmd::Rate(_)
            | Cmd::MoveTo(_)
            | Cmd::CopyTo(_)
            | Cmd::MoveToListed(_)
            | Cmd::CopyToListed(_)
            | Cmd::MoveToNew
            | Cmd::CopyToNew
            | Cmd::MoveToOther
            | Cmd::CopyToOther
    )
}

/// The commands of the current image or the chosen ones besides Delete
/// and F2, which do nothing while a folder's cell has the cursor or only
/// folders are chosen.
fn acts_on_files(cmd: Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Copy
            | Cmd::CopyImage
            | Cmd::ConvertTo(_)
            | Cmd::RemoveMetadata
            | Cmd::ChangeDates
            | Cmd::SaveWithOptions
            | Cmd::Edit
            | Cmd::EditWith(_)
            | Cmd::EditWithOther
            | Cmd::Favorite
            | Cmd::Rate(_)
            | Cmd::Print
            | Cmd::Wallpaper
            | Cmd::MoveTo(_)
            | Cmd::CopyTo(_)
            | Cmd::MoveToListed(_)
            | Cmd::CopyToListed(_)
            | Cmd::MoveToNew
            | Cmd::CopyToNew
            | Cmd::MoveToOther
            | Cmd::CopyToOther
    )
}

/// What a clipboard thread did.
enum Clipped {
    /// Copy Image; false when something else went on the clipboard while
    /// it was drawn, which is kept.
    Copied(Result<bool, String>),
    /// Images of an archive copied as files (`clipboard::copy_pages`): how
    /// many; false as for `Copied`.
    CopiedPages(usize, Result<bool, String>),
    /// So many of so many pages unpacked so far.
    Unpacked(usize, usize),
    /// The file to open.
    Pasted(Result<PathBuf, String>),
}

/// A slideshow under way: the next image comes `slideshow_seconds` after
/// the current one is on screen.
pub struct Slideshow {
    /// When the next image is due, once the image it was armed for is on
    /// screen; None until then.
    next_at: Option<Instant>,
    /// The image the timer runs for: another current image (browsed to by
    /// hand) starts the time over.
    armed_for: Option<PathBuf>,
    pub paused: bool,
}

/// The information panel's data of one file (`info::read`).
pub struct InfoSlot {
    pub path: PathBuf,
    /// None while it is read.
    pub info: Option<std::sync::Arc<crate::info::Info>>,
    rx: Option<mpsc::Receiver<crate::info::Info>>,
}

/// The histogram of an image decoded without it (see `App::update_histogram`).
pub struct HistogramSlot {
    pub path: PathBuf,
    /// Of a file of several images (`pages`), the one counted.
    page: usize,
    /// None while it is counted, or when the file could not be read.
    pub histogram: Option<Arc<crate::histogram::Histogram>>,
    rx: Option<mpsc::Receiver<Option<crate::histogram::Histogram>>>,
}

/// The decoded pixels of one image, upright, at full size (see
/// `App::update_colour`).
pub struct PixelSlot {
    pub path: PathBuf,
    /// Of a file of several images (`pages`), the one read.
    page: usize,
    /// None while it is read, or when it could not be.
    pub image: Option<Arc<image::DynamicImage>>,
    rx: Option<mpsc::Receiver<Option<image::DynamicImage>>>,
}

impl PixelSlot {
    pub fn reading(&self) -> bool {
        self.rx.is_some()
    }
}

/// A pixel of the image on screen: where it is on the image as shown
/// (turned and mirrored as the view is), and its colour, straight RGBA.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Picked {
    pub x: u32,
    pub y: u32,
    pub rgba: [u8; 4],
}

impl Picked {
    /// `#3A6EA5`.
    pub fn hex(&self) -> String {
        let [r, g, b, _] = self.rgba;
        format!("#{r:02X}{g:02X}{b:02X}")
    }

    /// `58, 110, 165`.
    pub fn rgb(&self) -> String {
        let [r, g, b, _] = self.rgba;
        format!("{r}, {g}, {b}")
    }
}

/// What the information panel counts in the gallery.
#[derive(Clone, Debug, PartialEq)]
pub enum StatsOf {
    /// The sub-folder with the cursor.
    Folder(PathBuf),
    /// The comic book archive with the cursor (a cell among the folders).
    Comic(PathBuf),
    /// The images chosen, more than one.
    Files(Vec<PathBuf>),
}

/// `folder::Stats` of a folder or of several images (`App::update_stats`).
/// Duplicates in the gallery: while `finder` looks for them, the listing
/// stays on screen; once found, `files` is their groups, each a section
/// with its recommended original first.
pub struct Dups {
    pub finder: Option<crate::duplicates::Finder>,
    pub groups: Vec<crate::duplicates::Group>,
}

pub struct StatsSlot {
    pub of: StatsOf,
    /// None while counted; an error when the folder cannot be read.
    pub stats: Option<Result<crate::folder::Stats, String>>,
    rx: Option<mpsc::Receiver<Result<crate::folder::Stats, String>>>,
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

impl Drop for StatsSlot {
    fn drop(&mut self) {
        self.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// What a thread handing an image to Windows did.
enum Handed {
    Wallpaper(Result<(), String>),
    /// The files to show the Print Pictures dialog for.
    Print(Result<Vec<PathBuf>, String>),
}

/// The window is cloaked at start-up until it has painted a few frames,
/// maximized when it is to be (see `App::new`), and when restored from
/// minimized with a new file until that image is on screen (see
/// `instance`).
struct Cloak {
    /// Uncloaked at this time at the latest, so that it can never stay
    /// invisible.
    until: Instant,
    /// Wait for the window to be maximized.
    maximized: bool,
    /// Wait for the current image (or its error) to be on screen.
    image: bool,
    /// Uncloaked at the start of this frame at the earliest: the frames
    /// before it have been presented.
    frame: u64,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, loader: Loader, initial: Option<PathBuf>) -> Self {
        let ctx = &cc.egui_ctx;
        // `main` started in the language of Windows.
        let lang = cc
            .storage
            .and_then(|s| s.get_string(LANGUAGE_KEY))
            .and_then(|v| LangChoice::from_name(&v))
            .unwrap_or_default();
        crate::i18n::set_lang(lang.resolve());
        log::debug!("window created at {:.0} ms", crate::since_start_ms());
        let gl = cc.gl.clone().expect("the glow renderer");
        if log::log_enabled!(log::Level::Debug) {
            use glow::HasContext;
            let (renderer, version) = unsafe { (gl.get_parameter_string(glow::RENDERER), gl.get_parameter_string(glow::VERSION)) };
            log::debug!("OpenGL: {renderer}, {version}");
        }
        loader.set_context(ctx.clone());
        // Ctrl+Plus and Ctrl+Minus zoom the image, not the interface.
        // A double click as slow as Windows allows, not egui's 300 ms.
        // A wheel notch scrolls 100 points instead of egui's 40.
        ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.input_options.max_double_click_delay = win::double_click_time();
            o.input_options.line_scroll_speed = 100.0;
        });
        let theme = cc
            .storage
            .and_then(|s| s.get_string(THEME_KEY))
            .and_then(|v| crate::ui::theme::Theme::from_name(&v))
            .unwrap_or_default();
        crate::ui::theme::set(ctx, theme);
        crate::ui::style(ctx);
        // The window is created with the Windows theme and egui turns it
        // dark only at the end of the first frame; Windows 10 would then
        // keep a white caption until the frame is repainted, and forcing
        // that repaint flickers. eframe shows the window after the first
        // frame, so making the caption dark now shows it dark from the start.
        let hwnd = {
            use raw_window_handle::{HasWindowHandle, RawWindowHandle};
            match cc.window_handle().map(|h| h.as_raw()) {
                Ok(RawWindowHandle::Win32(w)) => Some(w.hwnd.get()),
                _ => None,
            }
        };
        if let Some(hwnd) = hwnd {
            win::dark_caption(hwnd);
            win::keep_dark(hwnd);
            crate::instance::listen(ctx, hwnd);
        }
        // eframe shows the window after its first frame, but Windows shows
        // it before that frame reaches the screen: it flashed white for a
        // moment. So it is cloaked now, while still hidden, and uncloaked in
        // `ui` once it has painted `PAINTED_TO_SHOW` frames.
        // A window saved maximized is created normal (see
        // `main::MAXIMIZE_WHEN_SHOWN`). Showing and maximizing it now would
        // show it before it is painted; maximizing it after eframe shows it
        // makes it appear in two steps (the normal size, then the maximized
        // one). So it is maximized now, cloaked, painted unseen at its final
        // size, and uncloaked only once it is maximized.
        let mut cloak = None;
        if let Some(hwnd) = hwnd {
            win::cloak(hwnd, true);
            let maximized = crate::MAXIMIZE_WHEN_SHOWN.swap(false, std::sync::atomic::Ordering::Relaxed);
            if maximized {
                let normal = cc.storage.and_then(|s| s.get_string(WINDOW_NORMAL_KEY)).and_then(|v| {
                    let n: Vec<i32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                    <[i32; 4]>::try_from(n).ok()
                });
                win::show_maximized(hwnd, normal, crate::DEFAULT_SIZE);
            }
            let frame = ctx.cumulative_frame_nr() + PAINTED_TO_SHOW;
            cloak = Some(Cloak { until: Instant::now() + UNCLOAK_TIMEOUT, maximized, image: false, frame });
        }
        let flag = |key: &str| cc.storage.and_then(|s| s.get_string(key)).as_deref() != Some("false");
        let mode = cc.storage.and_then(|s| s.get_string(ZOOM_KEY)).and_then(|v| Zoom::from_name(&v)).unwrap_or(Zoom::Fit);
        let number = |key: &str| cc.storage.and_then(|s| s.get_string(key)).and_then(|v| v.parse::<f32>().ok());
        let mut app = Self {
            installing_update: false,
            loader,
            gl,
            files: Vec::new(),
            dir: None,
            deep: false,
            starts: Vec::new(),
            dups: None,
            by_folder: cc.storage.and_then(|s| s.get_string(BY_FOLDER_KEY)).as_deref() == Some("true"),
            scan: None,
            sort: Order {
                key: cc.storage.and_then(|s| s.get_string(SORT_KEY)).and_then(|v| SortKey::from_name(&v)).unwrap_or_default(),
                descending: cc.storage.and_then(|s| s.get_string(SORT_DESCENDING_KEY)).as_deref() == Some("true"),
            },
            favorites_sort: Order {
                key: cc
                    .storage
                    .and_then(|s| s.get_string(FAVORITES_SORT_KEY))
                    .and_then(|v| SortKey::from_name(&v))
                    .unwrap_or(SortKey::Added),
                descending: cc.storage.and_then(|s| s.get_string(FAVORITES_SORT_DESCENDING_KEY)).as_deref() == Some("true"),
            },
            place: None,
            centre_after_scan: false,
            refocus: None,
            current: None,
            index: None,
            current_since: Instant::now(),
            shown: None,
            cache: HashMap::new(),
            pending: Vec::new(),
            partial: HashMap::new(),
            view: View { zoom: mode, mode, ..View::default() },
            viewport: ctx.content_rect(),
            navigator: cc.storage.and_then(|s| s.get_string(NAVIGATOR_KEY)).as_deref() != Some("false"),
            navigator_hides: cc.storage.and_then(|s| s.get_string(NAVIGATOR_HIDES_KEY)).as_deref() == Some("true"),
            navigator_corner: cc
                .storage
                .and_then(|s| s.get_string(NAVIGATOR_CORNER_KEY))
                .and_then(|s| view::Corner::from_name(&s))
                .unwrap_or_default(),
            nav_grab: None,
            nav_place: Rect::NOTHING,
            nav_active: Instant::now(),
            show_menu_bar: flag(MENU_BAR_KEY),
            show_toolbar: flag(TOOLBAR_KEY),
            show_status_bar: flag(STATUS_BAR_KEY),
            esc_closes: cc.storage.and_then(|s| s.get_string(ESC_CLOSES_KEY)).as_deref() == Some("true"),
            confirm_deletion: flag(CONFIRM_DELETE_KEY),
            dont_ask_delete: false,
            background: cc
                .storage
                .and_then(|s| s.get_string(BACKGROUND_KEY))
                .and_then(|v| background_from_hex(&v))
                .unwrap_or(DEFAULT_BACKGROUND),
            checker: flag(CHECKER_KEY),
            checker_texture: None,
            linear_mips: flag(LINEAR_MIPS_KEY),
            colour_mode: crate::colour::mode(),
            filter: cc
                .storage
                .and_then(|s| s.get_string(FILTER_KEY))
                .and_then(|v| view::Filter::from_name(&v))
                .unwrap_or(view::Filter::Bilinear),
            programs: HashMap::new(),
            program_due: false,
            confirm_delete: None,
            delete_folders: 0,
            rename: None,
            batch_rename: None,
            selection: Selection::default(),
            editor: cc
                .storage
                .and_then(|s| Some(Editor { id: s.get_string(EDITOR_KEY)?, name: s.get_string(EDITOR_NAME_KEY)? }))
                .filter(|e| !e.id.is_empty()),
            editors: HashMap::new(),
            menu_editors: Vec::new(),
            menu_folders: Vec::new(),
            sibling_folders: None,
            new_folder: None,
            opening: None,
            confirm_edit: None,
            undo: Vec::new(),
            crop: None,
            annotating: None,
            mark_style: crate::annotate::default_style(),
            mark_presets: cc
                .storage
                .and_then(|s| s.get_string(MARK_PRESETS_KEY))
                .map(|text| text.lines().filter_map(crate::annotate::Preset::parse).collect())
                .unwrap_or_default(),
            mark_list: cc.storage.and_then(|s| s.get_string(MARK_LIST_KEY)).as_deref() != Some("false"),
            save_options: None,
            save_quality: cc
                .storage
                .and_then(|s| s.get_string(SAVE_QUALITY_KEY))
                .and_then(|q| q.parse::<u8>().ok())
                .filter(|q| (1..=100).contains(q))
                .unwrap_or(edit::JPEG_QUALITY),
            remove_metadata: None,
            batch_save: None,
            batch_settings: Default::default(),
            metadata_remove: cc
                .storage
                .and_then(|s| s.get_string(METADATA_REMOVE_KEY))
                .map(|text| Kinds::from_setting(&text))
                .filter(|k| !k.is_empty())
                .unwrap_or(Kinds::DEFAULT),
            saving: None,
            reloading: None,
            watcher: None,
            own_changes: Vec::new(),
            pdf: None,
            history: History::default(),
            favorites: Favorites::load(crate::settings_dir().map(|d| d.join(favorites::FILE))),
            pinned: Favorites::load_pinned(crate::settings_dir().map(|d| d.join(favorites::PINNED_FILE))),
            confirm_clear_favorites: false,
            confirm_unpin_all: false,
            favorites_gone: None,
            pinned_gone: None,
            copying: None,
            rating: None,
            change_dates: None,
            file_dates: [false; 2],
            dating: None,
            moving: None,
            listed: Vec::new(),
            name_filter: String::new(),
            props: HashMap::new(),
            props_reading: None,
            props_fresh: false,
            props_applied: Instant::now(),
            filter_chips_rect: None,
            filter_focused: false,
            filter_open: false,
            archive: false,
            clipboard: None,
            handing: None,
            listed_folders: Vec::new(),
            listed_comics: Vec::new(),
            folders: Vec::new(),
            folders_folded: cc.storage.and_then(|s| s.get_string(FOLDERS_KEY)).as_deref() == Some("true"),
            path_follows_grid: cc.storage.and_then(|s| s.get_string(PATH_FOLLOWS_KEY)).as_deref() != Some("false"),
            path_folder: None,
            folder_focus: None,
            gallery: None,
            gallery_open: false,
            image_clicked: false,
            thumb_size: number(THUMB_SIZE_KEY)
                .unwrap_or(gallery::DEFAULT_SIZE)
                .clamp(gallery::MIN_SIZE, gallery::MAX_SIZE),
            thumb_columns: number(THUMB_COLUMNS_KEY).filter(|&n| n >= 1.0).map(|n| (n as usize).max(gallery::MIN_COLUMNS)),
            tree_width: number(TREE_WIDTH_KEY).unwrap_or(240.0).clamp(140.0, 640.0),
            show_info: cc.storage.and_then(|s| s.get_string(INFO_KEY)).as_deref() == Some("true"),
            info_width: number(INFO_WIDTH_KEY).unwrap_or(280.0).clamp(200.0, 600.0),
            slideshow: None,
            display_kept: false,
            slideshow_seconds: number(SLIDESHOW_SECONDS_KEY).map_or(SLIDESHOW_SECONDS, |s| (s as u32).clamp(1, 3600)),
            slideshow_loop: cc.storage.and_then(|s| s.get_string(SLIDESHOW_LOOP_KEY)).as_deref() != Some("false"),
            info: None,
            show_histogram: cc.storage.and_then(|s| s.get_string(HISTOGRAM_KEY)).as_deref() == Some("true"),
            histogram: None,
            show_colour: cc.storage.and_then(|s| s.get_string(COLOUR_KEY)).as_deref() == Some("true"),
            colour_pixels: None,
            detail: Default::default(),
            picked: None,
            menu_picked: None,
            stats: None,
            histogram_channels: cc
                .storage
                .and_then(|s| s.get_string(HISTOGRAM_CHANNELS_KEY))
                .and_then(|name| crate::histogram::Channels::from_name(&name))
                .unwrap_or(crate::histogram::Channels::Rgb),
            thumb_fill: cc.storage.and_then(|s| s.get_string(THUMB_FILL_KEY)).as_deref() == Some("true"),
            thumb_badges: cc.storage.and_then(|s| s.get_string(THUMB_BADGES_KEY)).map_or_else(Default::default, |v| gallery::Badges::from_names(&v)),
            thumb_cache: cc.storage.and_then(|s| s.get_string(THUMB_CACHE_KEY)).as_deref() != Some("false"),
            thumb_cache_mb: cc
                .storage
                .and_then(|s| s.get_string(THUMB_CACHE_MB_KEY))
                .and_then(|v| v.parse().ok())
                .map_or(crate::thumbcache::DEFAULT_LIMIT_MB, |mb: u32| mb.clamp(*crate::thumbcache::LIMIT_RANGE_MB.start(), *crate::thumbcache::LIMIT_RANGE_MB.end())),
            thumb_aspect: match cc.storage.and_then(|s| s.get_string(THUMB_ASPECT_KEY)).as_deref() {
                Some(AUTO) => None,
                v => Some(v.and_then(|v| gallery::ASPECTS.iter().find(|(n, _)| *n == v)).map_or(1.0, |(_, a)| *a)),
            },
            lang,
            theme,
            updates: crate::update::Updates::new(
                cc.storage.and_then(|s| s.get_string(CHECK_UPDATES_KEY)).as_deref() == Some("true"),
                cc.storage.and_then(|s| s.get_string(LAST_UPDATE_CHECK_KEY)).and_then(|v| v.parse().ok()).unwrap_or(0),
            ),
            deleting: None,
            deleting_folders: Vec::new(),
            dialog: None,
            dialog_fresh: false,
            notice: None,
            wheel: Wheel::default(),
            right_click: RightClick::default(),
            forward: true,
            title: String::new(),
            start_icon: None,
            about_icon: None,
            licenses: None,
            type_icons: None,
            assoc_message: None,
            settings_page: Default::default(),
            keys: {
                let keys = crate::keymap::Keymap::from_setting(&cc.storage.and_then(|s| s.get_string(KEYS_KEY)).unwrap_or_default());
                crate::keymap::publish(&keys);
                keys
            },
            key_page: Default::default(),
            clicked: Vec::new(),
            first_image_logged: false,
            hwnd,
            fullscreen: false,
            cloak,
            player: None,
            pager: None,
        };
        if let Some(path) = initial {
            app.open(ctx, path);
        }
        app.updates.start_if_due(ctx);
        crate::thumbcache::configure(app.thumb_cache, app.thumb_cache_mb);
        crate::thumbcache::start();
        win::watch_paste(app.hwnd.unwrap_or(0));
        if app.favorites.len() > 0 {
            app.favorites_gone = Some(folder::find_gone(app.favorites.paths(), ctx.clone()));
        }
        app.check_pinned(ctx);
        app
    }

    /// Show `path`, a file, and list its folder for browsing; a folder is
    /// shown in the gallery.
    pub fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if path.is_dir() {
            self.open_folder(ctx, path, false);
            self.enter_gallery(ctx);
            return;
        }
        if self.gallery_open {
            self.leave_gallery();
        }
        // An archive: its first image, as a comic book reader opens it.
        if crate::archive::is_archive_file(&path) {
            self.open_folder(ctx, path, false);
            return;
        }
        // An image in an archive is listed with the archive's others.
        let dir = match crate::archive::split(&path) {
            Some((archive, _)) => Some(archive),
            None => path.parent().map(Path::to_path_buf),
        };
        let listed = self.scan.is_none()
            && !self.deep
            && matches!((&self.dir, &dir), (Some(a), Some(b)) if folder::same_path(a, b));
        if let Some(dir) = dir.as_deref().filter(|_| !listed) {
            self.leave_for(dir);
        }
        self.index = if listed { folder::position(&self.files, &path) } else { None };
        self.set_current(Some(path.clone()));
        if self.index.is_none()
            && let Some(dir) = dir
        {
            self.start_scan(ctx, dir, false, Some(path));
        }
    }

    /// List `dir`, with `deep` its sub-folders too; its first image becomes
    /// the current one.
    pub fn open_folder(&mut self, ctx: &egui::Context, dir: PathBuf, deep: bool) {
        if self.deep == deep && self.dir.as_deref().is_some_and(|d| folder::same_path(d, &dir)) {
            return;
        }
        self.leave_for(&dir);
        self.set_current(None);
        // The folder above chosen (in the tree): the one left has the
        // cursor there, as with Up.
        let left = self.dir.clone().filter(|d| d.parent().is_some_and(|p| folder::same_path(p, &dir)));
        self.start_scan(ctx, dir, deep, None);
        if left.is_some()
            && let Some(gallery) = &mut self.gallery
        {
            gallery.scroll = Some(Scroll::Centre);
        }
        self.refocus = left;
    }

    /// The folder on screen as Back would return to it.
    fn here(&self) -> Option<Place> {
        let dir = self.dir.clone()?;
        // The sub-folder with the cursor, if any.
        let folder = self.focused_folder().filter(|_| self.gallery_open);
        // Where the row of the cell with the cursor is on screen, once the
        // grid shows this listing.
        let below = match (&self.gallery, self.folder_focus.filter(|_| folder.is_some()), self.index) {
            (Some(g), Some(k), _) if self.scan.is_none() => Some(g.layout.folder_pos(k).y - g.top),
            (Some(g), None, Some(i)) if self.gallery_open && self.scan.is_none() => Some(g.layout.cell_pos(i).y - g.top),
            _ => None,
        };
        Some(Place { dir, deep: self.deep, current: self.current.clone(), folder, below })
    }

    /// Remember the folder on screen when `dir` is to replace it.
    fn leave_for(&mut self, dir: &Path) {
        if self.dir.as_deref().is_some_and(|d| !folder::same_path(d, dir))
            && let Some(here) = self.here()
        {
            self.history.visit(here);
        }
    }

    /// Show `place` again (Back, Forward): listed as it was, its image
    /// current and where it was on screen.
    fn return_to(&mut self, ctx: &egui::Context, place: Place) {
        let keep = place.current.filter(|p| crate::archive::is_file(p));
        self.set_current(keep.clone());
        self.start_scan(ctx, place.dir.clone(), place.deep, keep);
        self.refocus = place.folder;
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.reveal(&crate::archive::tree_folder(&place.dir));
            gallery.scroll = Some(place.below.map_or(Scroll::Centre, Scroll::Keep));
        }
    }

    /// The folder above the one on screen, if there is one.
    pub fn parent_dir(&self) -> Option<PathBuf> {
        self.dir.as_deref().filter(|d| !favorites::is_virtual(d)).and_then(Path::parent).map(Path::to_path_buf)
    }

    /// The current image's own folder can be gone to: the favourites or
    /// the sub-folders are listed.
    pub fn can_go_to_folder(&self) -> bool {
        self.mixed() && !self.archive && self.current.is_some()
    }

    /// List the current image's folder alone, as opening it would, the
    /// image staying current; Back returns.
    fn go_to_folder(&mut self, ctx: &egui::Context) {
        let Some(path) = self.current.clone().filter(|_| self.can_go_to_folder()) else { return };
        let Some(dir) = path.parent().map(Path::to_path_buf) else { return };
        self.leave_for(&dir);
        self.start_scan(ctx, dir.clone(), false, Some(path));
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.reveal(&crate::archive::tree_folder(&dir));
            gallery.scroll = Some(Scroll::Centre);
        }
    }

    /// Show the folder above (Alt+↑). With the sub-folders, the current
    /// image is among its images and stays current.
    fn go_up(&mut self, ctx: &egui::Context) {
        let Some(parent) = self.parent_dir() else { return };
        self.leave_for(&parent);
        let keep = self.current.clone().filter(|_| self.deep);
        if keep.is_none() {
            self.set_current(None);
        }
        // The folder left has the cursor there, as in Explorer.
        let left = self.dir.clone();
        self.start_scan(ctx, parent.clone(), self.deep, keep);
        self.refocus = left;
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.reveal(&parent);
            gallery.scroll = Some(Scroll::Centre);
        }
    }

    /// List `dir` again with or without its sub-folders. The current image
    /// stays if the new listing has it; otherwise the first one is current.
    pub fn set_deep(&mut self, ctx: &egui::Context, deep: bool) {
        let Some(dir) = self.dir.clone() else {
            self.deep = deep;
            return;
        };
        let keep = self.current.clone().filter(|c| deep || c.parent().is_some_and(|p| folder::same_path(p, &dir)));
        if keep.is_none() {
            self.set_current(None);
        }
        self.centre_after_scan = true;
        self.start_scan(ctx, dir, deep, keep);
    }

    /// What `files` lists, as a key for what the gallery keeps per folder
    /// (the scroll position, the Auto proportions): `dir`, and with its
    /// sub-folders `dir\*`, which no folder can be called.
    pub fn listing(&self) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| if self.deep && !favorites::is_virtual(d) { d.join("*") } else { d.clone() })
    }

    /// The favourites are listed in place of a folder.
    pub fn in_favorites(&self) -> bool {
        self.dir.as_deref().is_some_and(favorites::is_dir)
    }

    /// Quick Access, the pinned folders as cells, is shown in place of a
    /// folder.
    pub fn in_quick_access(&self) -> bool {
        self.dir.as_deref().is_some_and(favorites::is_pinned_dir)
    }

    /// `files` come from several folders: the sub-folders of `dir`, or the
    /// favourites.
    pub fn mixed(&self) -> bool {
        self.deep || self.in_favorites() || self.archive
    }

    /// The images listed are those of a ZIP archive: read-only.
    pub fn in_archive(&self) -> bool {
        self.archive
    }

    /// The name of `path` for display: with the sub-folders listed, its
    /// path from `dir`; among the favourites, its whole path.
    pub fn display_name(&self, path: &Path) -> String {
        if self.in_favorites() {
            return path.display().to_string();
        }
        match self.dir.as_deref().filter(|_| self.deep || self.archive).and_then(|d| path.strip_prefix(d).ok()) {
            Some(relative) => relative.to_string_lossy().into_owned(),
            None => file_name(path),
        }
    }

    /// What of the listing passes the gallery's filter; an image whose
    /// properties the filter needs and that are not read yet does not.
    fn filtered(&self) -> Vec<PathBuf> {
        self.passing(&self.listed)
    }

    /// What of `paths` passes the gallery's filter (`query`).
    fn passing(&self, paths: &[PathBuf]) -> Vec<PathBuf> {
        let query = Query::parse(&self.name_filter);
        if query.is_empty() {
            return paths.to_vec();
        }
        paths.iter().filter(|p| query.matches(&self.display_name(p), p, self.props.get(*p)) == Some(true)).cloned().collect()
    }

    /// The sub-folders whose names pass the gallery's filter; none when it
    /// asks for more than names (a type, a size, a date…).
    fn filtered_folders(&self) -> Vec<PathBuf> {
        let query = Query::parse(&self.name_filter);
        if !query.names_only() {
            return Vec::new();
        }
        self.listed_folders
            .iter()
            .chain(&self.listed_comics)
            .filter(|p| query.matches(&file_name(p), p, None) == Some(true))
            .cloned()
            .collect()
    }

    /// The images listed, or the groups' members while duplicates are
    /// shown: those the filter is applied to.
    fn to_filter(&self) -> Vec<&PathBuf> {
        match self.dups.as_ref().filter(|_| self.dups_shown()) {
            Some(d) => d.groups.iter().flat_map(|g| &g.members).collect(),
            None => self.listed.iter().collect(),
        }
    }

    /// Start reading what the filter needs of the images to filter (and
    /// the ratings for the thumbnails' badge) and is not known yet, unless a reading is under way (when it ends, this
    /// runs again); with no such need, a reading stops.
    fn want_props(&mut self) {
        let mut need = Query::parse(&self.name_filter).needs();
        // The ratings of the thumbnails' badge.
        need.exif |= self.gallery_open && self.thumb_badges.has(gallery::Badge::Rating);
        if !need.any() {
            self.props_reading = None;
            return;
        }
        if self.props_reading.is_some() {
            return;
        }
        if self.props.len() > PROPS_KEPT {
            self.props.clear();
        }
        let missing: Vec<(PathBuf, query::Need)> = self
            .to_filter()
            .into_iter()
            .filter_map(|p| {
                let m = need.missing(self.props.get(p));
                m.any().then(|| (p.clone(), m))
            })
            .collect();
        if !missing.is_empty() {
            self.props_reading = Some(query::Reading::start(missing));
            self.props_applied = Instant::now();
        }
    }

    /// The properties read for the filter: kept, and the filter applied
    /// anew when the reading ends, or now and then while it goes on.
    fn poll_props(&mut self, ctx: &egui::Context) {
        let Some(reading) = &self.props_reading else { return };
        let (got, finished) = reading.take();
        self.props_fresh |= !got.is_empty();
        for (path, props) in got {
            self.props.entry(path).or_default().merge(props);
        }
        if finished {
            self.props_reading = None;
        } else {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.props_fresh && (finished || self.props_applied.elapsed() >= PROPS_APPLY) {
            self.props_fresh = false;
            self.props_applied = Instant::now();
            // Read for the badges alone, they need no filtering.
            if Query::parse(&self.name_filter).needs().any() {
                self.apply_filter(false);
                return;
            }
        }
        if finished {
            self.want_props();
        }
    }

    /// How far the reading of the filter's properties has come: images
    /// read and to read.
    pub fn props_progress(&self) -> Option<(usize, usize)> {
        self.props_reading.as_ref().map(|r| (r.done(), r.total))
    }

    /// The words of the filter it does not understand (left out).
    pub fn filter_unknown(&self) -> Vec<String> {
        Query::parse(&self.name_filter).unknown
    }

    /// The folder that can be pinned to Quick Access from the menus: the
    /// one listed, a real folder.
    pub fn pinnable_dir(&self) -> Option<PathBuf> {
        self.dir.clone().filter(|d| !favorites::is_virtual(d) && !self.archive)
    }

    /// Pin `dir` to Quick Access, or unpin it if it is pinned.
    pub fn toggle_pin(&mut self, dir: PathBuf) {
        // `D:\Photos\` (a path from the command line) is `D:\Photos`.
        let dir: PathBuf = dir.components().collect();
        let name = folder_label(&dir);
        let text = match self.pinned.toggle(&dir) {
            Ok(true) => tr!(format!("Pinned to Quick Access: {name}"), format!("Закреплено на панели быстрого доступа: {name}")),
            Ok(false) => tr!(format!("Unpinned from Quick Access: {name}"), format!("Откреплено от панели быстрого доступа: {name}")),
            Err(e) => e,
        };
        self.notice(text);
        self.pinned_changed();
    }

    /// Give the pinned folder `dir` the key `key` (Alt+1 to Alt+9), taken
    /// from the folder that had it, or none.
    pub fn set_pin_key(&mut self, dir: PathBuf, key: Option<u8>) {
        let dir: PathBuf = dir.components().collect();
        let name = folder_label(&dir);
        let text = match (self.pinned.set_key(&dir, key), key) {
            (Ok(()), Some(k)) => tr!(format!("Alt+{k} moves the image to {name}"), format!("Alt+{k} перемещает изображение в {name}")),
            (Ok(()), None) => tr!(format!("No key for {name}"), format!("Клавиша для {name} снята")),
            (Err(e), _) => e,
        };
        self.notice(text);
        self.pinned_changed();
    }

    /// The pinned folders or their keys have changed: the tree and Quick
    /// Access's grid show them anew.
    fn pinned_changed(&mut self) {
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.set_pinned(&self.pinned.entries());
        }
        if self.in_quick_access() && self.scan.is_none() {
            self.listed_folders = self.pinned.paths();
            self.filter_changed();
        }
    }

    /// The sub-folder whose cell has the gallery's cursor.
    pub fn focused_folder(&self) -> Option<PathBuf> {
        self.folder_focus.and_then(|k| self.folders.get(k).cloned())
    }

    /// Open a sub-folder from its cell or its header, as the tree would;
    /// a comic book archive's cell opens it (the tree stays on its folder).
    pub fn open_subfolder(&mut self, ctx: &egui::Context, dir: PathBuf) {
        let comic = self.is_comic_cell(&dir);
        if let Some(gallery) = &mut self.gallery
            && !comic
        {
            gallery.tree.reveal(&dir);
        }
        self.open_folder(ctx, dir, self.deep);
    }

    /// Whether the cell of `path` among `folders` is a comic book archive.
    pub fn is_comic_cell(&self, path: &Path) -> bool {
        self.listed_comics.iter().any(|c| c == path)
    }

    /// The gallery's filter has changed: `files` is the listing filtered
    /// anew (not listed again); the current image stays if it passes, else
    /// the first that does is current, and with none passing it stays (the
    /// filter cleared, it is there again).
    pub fn filter_changed(&mut self) {
        self.apply_filter(true);
    }

    /// The filter applied anew: by `filter_changed` (`changed`: the folder
    /// cell's cursor dropped, the grid scrolled to the current image), or
    /// as the properties it needs come in (the grid left where it is).
    fn apply_filter(&mut self, changed: bool) {
        // The groups of duplicates, or the listing; no folder cells among
        // the groups.
        let groups = self.dups_shown();
        self.files = if groups { self.dup_files() } else { self.filtered() };
        let folders = if groups { Vec::new() } else { self.filtered_folders() };
        if changed || folders != self.folders {
            self.folder_focus = None;
        }
        self.folders = folders;
        self.update_starts();
        self.selection.retain_listed(&self.files, &self.folders);
        self.index = self.current.as_deref().and_then(|c| folder::position(&self.files, c));
        if self.index.is_none() && !self.files.is_empty() {
            self.go(0);
        }
        if let Some(gallery) = &mut self.gallery
            && changed
        {
            gallery.scroll = Some(Scroll::Visible);
        }
        self.want_props();
    }

    /// How many images the listing has, before the filter.
    pub fn listed_count(&self) -> usize {
        self.listed.len()
    }

    /// Whether `files` is groups of duplicates (found, not being looked
    /// for).
    pub fn dups_shown(&self) -> bool {
        self.dups.as_ref().is_some_and(|d| d.finder.is_none())
    }

    /// The groups' members that pass the name filter, group after group.
    fn dup_files(&self) -> Vec<PathBuf> {
        let Some(d) = &self.dups else { return Vec::new() };
        let members: Vec<PathBuf> = d.groups.iter().flat_map(|g| g.members.iter().cloned()).collect();
        self.passing(&members)
    }

    /// Where the gallery's sections start: the groups of duplicates when
    /// they are shown, else each folder's images.
    fn update_starts(&mut self) {
        self.starts = match self.dups.as_ref().filter(|d| d.finder.is_none()) {
            Some(d) => crate::duplicates::starts(&self.files, &d.groups),
            None => folder::starts(&self.files),
        };
    }

    /// Look for duplicates among the images listed (those the filter
    /// passes), in the gallery; while they are looked for or shown, the
    /// listing again.
    fn toggle_duplicates(&mut self, ctx: &egui::Context) {
        if self.dups.is_some() {
            self.leave_dups();
            return;
        }
        if self.scan.is_some() {
            self.notice(tr!("The folder is still being read".into(), "Папка ещё читается".into()));
            return;
        }
        let files = self.filtered();
        if files.len() < 2 {
            self.notice(tr!("Nothing to compare".into(), "Нечего сравнивать".into()));
            return;
        }
        if !self.gallery_open {
            self.enter_gallery(ctx);
        }
        let finder = crate::duplicates::Finder::start(files, ctx.clone());
        self.dups = Some(Dups { finder: Some(finder), groups: Vec::new() });
        ctx.request_repaint();
    }

    /// The listing instead of the groups of duplicates.
    fn leave_dups(&mut self) {
        if self.dups.take().is_some() {
            self.selection.clear();
            self.filter_changed();
        }
    }

    /// Show the groups of duplicates once found; the status bar counts
    /// meanwhile.
    fn poll_dups(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.dups else { return };
        let Some(finder) = &d.finder else { return };
        let Some(groups) = finder.poll() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        d.finder = None;
        if groups.is_empty() {
            self.notice(tr!("No duplicates found".into(), "Дубликатов не найдено".into()));
            self.dups = None;
            self.filter_changed();
            return;
        }
        d.groups = groups;
        // Without the images deleted or moved away while they were looked
        // for.
        self.retain_listed_dups();
        self.selection.clear();
        self.filter_changed();
        // The first group from its top.
        if let Some(gallery) = &mut self.gallery {
            gallery.scroll = Some(Scroll::Visible);
        }
    }

    /// Only the groups' members `keep` takes (`duplicates::Group::retain`),
    /// no group left empty.
    fn retain_dups(&mut self, mut keep: impl FnMut(&Path) -> bool) {
        if let Some(d) = &mut self.dups {
            for g in &mut d.groups {
                g.retain(&mut keep);
            }
            d.groups.retain(|g| !g.members.is_empty());
        }
    }

    /// The groups without the images no longer listed.
    fn retain_listed_dups(&mut self) {
        let listed: std::collections::HashSet<PathBuf> = self.listed.iter().cloned().collect();
        self.retain_dups(|m| listed.contains(m));
    }

    /// The copies of the originals in the groups shown, for Delete: the
    /// same pictures, not those only alike.
    pub fn dup_copies(&self) -> Vec<PathBuf> {
        let Some(d) = self.dups.as_ref().filter(|d| d.finder.is_none()) else { return Vec::new() };
        let listed: std::collections::HashSet<&PathBuf> = self.files.iter().collect();
        d.groups
            .iter()
            .flat_map(|g| g.members.iter().zip(&g.kinds))
            .filter(|(p, kind)| matches!(kind, crate::duplicates::Kind::Copy(_)) && listed.contains(p))
            .map(|(p, _)| p.clone())
            .collect()
    }

    /// Choose the copies (`dup_copies`).
    fn select_copies(&mut self) {
        let copies = self.dup_copies();
        self.selection.set(&std::collections::HashSet::new(), copies);
    }

    /// Show the gallery of the folder of the current file, out of full
    /// screen (Ctrl+Shift+F there brings it back, bars kept).
    fn enter_gallery(&mut self, ctx: &egui::Context) {
        self.stop_slideshow();
        if Self::is_fullscreen(ctx) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        let gallery = self.gallery.get_or_insert_with(|| Gallery::new(ctx));
        gallery.tree.set_pinned(&self.pinned.entries());
        if let Some(dir) = &self.dir {
            gallery.tree.reveal(&crate::archive::tree_folder(dir));
        }
        gallery.scroll = Some(Scroll::Centre);
        self.gallery_open = true;
        self.want_props();
    }

    /// Back to the image, the current one.
    pub fn leave_gallery(&mut self) {
        self.gallery_open = false;
        self.selection.clear();
        self.folder_focus = None;
        self.image_clicked = false;
        if let Some(gallery) = &mut self.gallery {
            gallery.want(Vec::new());
            gallery.hovered = None;
        }
    }

    fn start_scan(&mut self, ctx: &egui::Context, dir: PathBuf, deep: bool, keep: Option<PathBuf>) {
        let same = self.deep == deep && self.dir.as_deref().is_some_and(|d| folder::same_path(d, &dir));
        self.place = self.index.filter(|_| same);
        // Set again after this by those returning to a folder.
        self.refocus = None;
        self.sibling_folders = None;
        crate::archive::release_unless(&dir);
        if !same {
            self.selection.clear();
        }
        // Listed again (F5, another folder, a save): the listing, not the
        // groups of duplicates, which may no longer hold.
        self.dups = None;
        // Asked again for the new listing.
        self.props_reading = None;
        if !self.dir.as_deref().is_some_and(|d| folder::same_path(d, &dir)) {
            self.name_filter.clear();
        }
        self.listed.clear();
        self.files.clear();
        self.starts.clear();
        self.listed_folders.clear();
        self.listed_comics.clear();
        self.folders.clear();
        self.folder_focus = None;
        self.index = None;
        self.archive = crate::archive::is_archive_file(&dir);
        self.dir = Some(dir.clone());
        // Watched anew (F5 after the folder was deleted and made again).
        self.watcher = None;
        // An archive's folders are listed with it, by folder or not.
        self.deep = deep && !self.archive;
        self.scan = Some(self.scan_dir(dir, keep, ctx));
    }

    /// List `dir`, or the favourites, as they are to be ordered, on a thread.
    /// Quick Access has no images: its cells are the pinned folders, put
    /// in by `poll_scan`.
    fn scan_dir(&self, dir: PathBuf, keep: Option<PathBuf>, ctx: &egui::Context) -> Scan {
        if favorites::is_dir(&dir) {
            folder::scan_files(self.favorites.paths(), self.favorites_sort, self.by_folder, ctx.clone())
        } else if favorites::is_pinned_dir(&dir) {
            folder::scan_files(Vec::new(), self.favorites_sort, false, ctx.clone())
        } else if crate::archive::is_archive_file(&dir) {
            folder::scan_archive(dir, self.sort, self.by_folder, ctx.clone())
        } else {
            folder::scan(dir, self.depth(), keep, self.sort, ctx.clone())
        }
    }

    /// What the listing of `dir` holds: with the sub-folders, by folder
    /// the order applies within each folder, otherwise through all.
    fn depth(&self) -> folder::Depth {
        match (self.deep, self.by_folder) {
            (false, _) => folder::Depth::Folder,
            (true, true) => folder::Depth::ByFolder,
            (true, false) => folder::Depth::Flat,
        }
    }

    /// The order of what is listed: the folders' or the favourites'.
    pub fn order(&self) -> Order {
        if self.in_favorites() { self.favorites_sort } else { self.sort }
    }

    /// Decode the images decoded so far again (their levels or colours are
    /// to be made otherwise); the picture on screen stays until its new
    /// texture comes.
    fn decode_again(&mut self) {
        let decoded: Vec<PathBuf> = self.cache.keys().chain(self.partial.keys()).cloned().chain(self.pending.iter().map(|d| d.path.clone())).collect();
        self.forget_files(&decoded);
    }

    /// List the folder again in `order`. The old listing stays until then,
    /// so the image and the gallery stay on screen.
    fn sort_by(&mut self, ctx: &egui::Context, order: Order) {
        if order == self.order() {
            return;
        }
        if self.in_favorites() {
            self.favorites_sort = order;
        } else {
            self.sort = order;
        }
        // The sub-folders' cells show their first images in the order.
        if let Some(gallery) = &mut self.gallery {
            gallery.forget_previews();
        }
        self.relist(ctx);
    }

    /// List the folder again as it is now to be ordered (the order, or "By
    /// folder" with the sub-folders); the old listing stays until then.
    pub fn relist(&mut self, ctx: &egui::Context) {
        if let Some(dir) = self.dir.clone() {
            self.place = self.index;
            self.centre_after_scan = true;
            // The Move to Folder menu's folders, read in the old order.
            self.sibling_folders = None;
            self.scan = Some(self.scan_dir(dir, self.current.clone(), ctx));
        }
    }

    /// A modal dialog is open: keys and the wheel are its own.
    pub fn modal_open(&self) -> bool {
        self.confirm_delete.is_some()
            || self.rename.is_some()
            || self.new_folder.is_some()
            || self.batch_rename.is_some()
            || self.confirm_edit.is_some()
            || self.save_options.is_some()
            || self.remove_metadata.is_some()
            || self.change_dates.is_some()
            || self.batch_save.is_some()
            || self.dialog.is_some()
            || self.confirm_clear_favorites
            || self.confirm_unpin_all
    }

    /// Rename `path` to `name` in its folder, so that Ctrl+Z can undo it;
    /// why not, if it cannot be.
    pub fn rename_to(&mut self, ctx: &egui::Context, path: &Path, name: &str) -> Result<(), String> {
        folder::check_name(name)?;
        let new = path.with_file_name(name);
        if new == path {
            return Ok(());
        }
        self.move_file(ctx, path, &new)?;
        self.push_undo(Undo::Rename(vec![(path.to_path_buf(), new)]));
        Ok(())
    }

    /// Rename `paths` as the template `base` says, with a number from
    /// `start` (see `rename::templated`), all or none, so that Ctrl+Z can
    /// undo it; why not, if they cannot be.
    pub fn rename_batch(&mut self, ctx: &egui::Context, batch: &BatchRename) -> Result<(), String> {
        let (paths, dirs) = (&batch.paths, batch.dirs);
        if crate::rename::blank(&batch.base, batch.number || crate::rename::places_number(&batch.base)) {
            return Err(tr!("Type a name or add a number", "Введите имя или добавьте номер").into());
        }
        let news = crate::rename::templated(paths, dirs, &batch.base, batch.start, batch.number, batch.dates.as_deref().unwrap_or(&[]));
        let pairs: Vec<(PathBuf, PathBuf)> = paths.iter().cloned().zip(news).filter(|(old, new)| old != new).collect();
        if pairs.is_empty() {
            return Ok(());
        }
        crate::rename::check(&pairs)?;
        crate::rename::rename_all(&pairs)?;
        self.moved(&pairs);
        self.list_again(ctx);
        let n = pairs.len();
        self.notice(if dirs > 0 {
            tr!(format!("Renamed: {n}"), format!("Переименовано: {n}"))
        } else {
            tr!(format!("Files renamed: {n}"), format!("Переименовано файлов: {n}"))
        });
        self.push_undo(Undo::Rename(pairs));
        Ok(())
    }

    /// Remember `undo` for Ctrl+Z, forgetting the oldest beyond the limits.
    fn push_undo(&mut self, undo: Undo) {
        self.undo.push(undo);
        let bytes = |u: &Undo| match u {
            Undo::Save(files) => files.iter().filter_map(|(_, b)| b.as_ref()).map(|b| b.bytes.len()).sum(),
            Undo::Dates(files) => files.iter().filter_map(|b| b.bytes.as_ref()).map(Vec::len).sum(),
            Undo::Rename(_) | Undo::Move { .. } | Undo::Copy { .. } | Undo::Rating(_) => 0,
        };
        while self.undo.len() > UNDO_STEPS
            || (self.undo.len() > 1 && self.undo.iter().map(bytes).sum::<usize>() > UNDO_BYTES)
        {
            self.undo.remove(0);
        }
    }

    /// Undo the last rename, move, copy, save or rating (Ctrl+Z): the old
    /// name or place back, the copies deleted, the old contents (a file
    /// made by saving is deleted), or the old ratings.
    fn undo(&mut self, ctx: &egui::Context) {
        if self.saving.is_some() || self.rating.is_some() || self.dating.is_some() {
            self.notice(tr!("Saving…".into(), "Сохранение…".into()));
            return;
        }
        if self.moving.is_some() || self.copying.is_some() {
            self.notice(tr!("Still moving or copying…".into(), "Перемещение или копирование ещё идёт…".into()));
            return;
        }
        match self.undo.pop() {
            None => {}
            Some(Undo::Rating(files)) => self.write_ratings(ctx, files, true),
            Some(Undo::Dates(files)) => self.restore_dates(ctx, &files),
            Some(Undo::Move { pairs, created }) => {
                let back: Vec<(PathBuf, PathBuf)> = pairs.iter().map(|(old, new)| (new.clone(), old.clone())).collect();
                self.move_pairs(ctx, back, false, None);
                // The folder made for them goes once they are out of it:
                // now, or when the shell has moved them (`poll_move`).
                if let Some(moving) = &mut self.moving {
                    moving.remove_empty = created;
                } else if let Some(dir) = created {
                    self.remove_if_empty(ctx, &dir);
                }
            }
            Some(Undo::Copy { copies, created }) => {
                let (mut removed, mut error) = (Vec::new(), None);
                for path in &copies {
                    match std::fs::remove_file(path) {
                        Ok(()) => removed.push(path.clone()),
                        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                        Err(e) => {
                            error.get_or_insert(format!("{}: {e}", file_name(path)));
                        }
                    }
                }
                self.forget_files(&removed);
                for path in &removed {
                    self.unlist(path);
                }
                if self.scan.is_some() {
                    self.list_again(ctx);
                }
                let text = match error {
                    None => tr!("Copy undone".into(), "Копирование отменено".into()),
                    Some(e) => tr!(format!("Cannot undo the copy of {e}"), format!("Не удалось отменить копирование {e}")),
                };
                self.notice(text);
                if let Some(dir) = created {
                    self.remove_if_empty(ctx, &dir);
                }
            }
            Some(Undo::Rename(pairs)) => {
                let back: Vec<(PathBuf, PathBuf)> = pairs.iter().map(|(old, new)| (new.clone(), old.clone())).collect();
                let text = match crate::rename::check(&back).and_then(|()| crate::rename::rename_all(&back)) {
                    Ok(()) => {
                        self.moved(&back);
                        self.list_again(ctx);
                        tr!("Rename undone", "Переименование отменено").into()
                    }
                    Err(e) => tr!(format!("Cannot rename back: {e}"), format!("Не удалось вернуть имена: {e}")),
                };
                self.notice(text);
            }
            Some(Undo::Save(files)) => {
                let (mut restored, mut removed, mut error) = (Vec::new(), Vec::new(), None);
                for (path, before) in &files {
                    let result = match before {
                        Some(before) => edit::restore(path, before).map(|()| restored.push(path.clone())),
                        None => std::fs::remove_file(path).map(|()| removed.push(path.clone())).map_err(|e| e.to_string()),
                    };
                    if let Err(e) = result {
                        error.get_or_insert(format!("{}: {e}", file_name(path)));
                    }
                }
                self.written(ctx, &restored);
                self.forget_files(&removed);
                for path in &removed {
                    self.unlist(path);
                }
                let text = match error {
                    None if files.len() == 1 => {
                        let name = file_name(&files[0].0);
                        tr!(format!("Save undone: {name}"), format!("Сохранение отменено: {name}"))
                    }
                    None => tr!("Saves undone".into(), "Сохранения отменены".into()),
                    Some(e) => tr!(format!("Cannot undo the save of {e}"), format!("Не удалось отменить сохранение {e}")),
                };
                self.notice(text);
            }
        }
    }

    /// What Ctrl+Z would undo, for the menu.
    pub fn undo_label(&self) -> &'static str {
        match self.undo.last() {
            Some(Undo::Save(_)) => tr!("Undo Save", "Отменить сохранение"),
            Some(Undo::Move { .. }) => tr!("Undo Move", "Отменить перемещение"),
            Some(Undo::Copy { .. }) => tr!("Undo Copy", "Отменить копирование"),
            Some(Undo::Rating(_)) => tr!("Undo Rating", "Отменить изменение рейтинга"),
            Some(Undo::Dates(_)) => tr!("Undo Date Change", "Отменить изменение дат"),
            _ => tr!("Undo Rename", "Отменить переименование"),
        }
    }

    /// Drop what was decoded of `paths`, the images and their thumbnails;
    /// the picture on screen stays until it is decoded again.
    fn forget_files(&mut self, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        for path in paths {
            self.cache.remove(path);
            self.partial.remove(path);
            self.props.remove(path);
        }
        self.pending.retain(|d| !paths.contains(&d.path));
        self.loader.forget(paths);
        if let Some(gallery) = &mut self.gallery {
            gallery.forget(paths);
        }
        if self.info.as_ref().is_some_and(|i| paths.contains(&i.path)) {
            self.info = None;
        }
        if self.histogram.as_ref().is_some_and(|h| paths.contains(&h.path)) {
            self.histogram = None;
        }
        if self.colour_pixels.as_ref().is_some_and(|c| paths.contains(&c.path)) {
            self.colour_pixels = None;
        }
        self.detail.forget(paths);
    }

    /// Read the current image's information for the panel, on a thread,
    /// when it is shown; take it once read.
    fn update_info(&mut self, ctx: &egui::Context) {
        if !self.show_info {
            return;
        }
        let Some(path) = self.current.clone() else {
            self.info = None;
            return;
        };
        // One reading at a time: while browsing fast, the images passed
        // over are not read (each would take a thread, COM and a codec).
        let reading = self.info.as_ref().is_some_and(|i| i.rx.is_some());
        if !reading && self.info.as_ref().is_none_or(|i| i.path != path) {
            let (tx, rx) = mpsc::channel();
            let (ctx, file) = (ctx.clone(), path.clone());
            std::thread::spawn(move || {
                // The header may be read by Windows' codecs.
                let _com = win::com_init();
                if tx.send(crate::info::read(&file)).is_ok() {
                    ctx.request_repaint();
                }
            });
            self.info = Some(InfoSlot { path, info: None, rx: Some(rx) });
        }
        if let Some(slot) = &mut self.info
            && let Some(Ok(info)) = slot.rx.as_ref().map(mpsc::Receiver::try_recv)
        {
            slot.info = Some(std::sync::Arc::new(info));
            slot.rx = None;
        }
    }

    /// Histograms are counted while the panel shows its Histogram section
    /// (`shown`): the decoder threads count one for every image they
    /// decode from then on (`Meta::histogram`); the current image, when it
    /// was decoded before, is read again and counted on a thread, one at a
    /// time as `update_info` reads. Nothing is counted or kept otherwise.
    pub(crate) fn update_histogram(&mut self, ctx: &egui::Context, shown: bool) {
        let wanted = shown && self.show_histogram;
        self.loader.set_histograms(wanted);
        let Some(path) = self.current.clone().filter(|_| wanted) else {
            self.histogram = None;
            return;
        };
        if let Some(slot) = &mut self.histogram
            && let Some(Ok(histogram)) = slot.rx.as_ref().map(mpsc::Receiver::try_recv)
        {
            slot.histogram = histogram.map(Arc::new);
            slot.rx = None;
        }
        let counting = self.histogram.as_ref().is_some_and(|h| h.rx.is_some());
        let (without, page) = match self.cache.get(&path) {
            Some(Slot::Ready(p)) => (p.meta.histogram.is_none(), p.meta.page),
            _ => (false, 0),
        };
        if !counting && without && self.histogram.as_ref().is_none_or(|h| h.path != path || h.page != page) {
            let (tx, rx) = mpsc::channel();
            let (ctx, file) = (ctx.clone(), path.clone());
            std::thread::spawn(move || {
                let _com = win::com_init();
                let start = Instant::now();
                let histogram = crate::loader::read(&file, page).ok().map(|(img, ..)| crate::histogram::Histogram::of_image(&img));
                log::debug!("histogram of {} read again in {:.1} ms", file.display(), start.elapsed().as_secs_f64() * 1e3);
                if tx.send(histogram).is_ok() {
                    ctx.request_repaint();
                }
            });
            self.histogram = Some(HistogramSlot { path, page, histogram: None, rx: Some(rx) });
        }
    }

    /// While the panel shows its Colour section (`shown`), the current
    /// image is read again on a thread and kept decoded at full size, so
    /// that the pixel under the pointer is found at once; one reading at a
    /// time, as `update_info` reads. Nothing is read or kept otherwise.
    pub(crate) fn update_colour(&mut self, ctx: &egui::Context, shown: bool) {
        let Some(path) = self.current.clone().filter(|_| shown && self.show_colour) else {
            self.colour_pixels = None;
            self.picked = None;
            return;
        };
        if self.gallery_open {
            // No image area: no pointer over the image.
            self.picked = None;
        }
        if let Some(slot) = &mut self.colour_pixels
            && let Some(Ok(image)) = slot.rx.as_ref().map(mpsc::Receiver::try_recv)
        {
            slot.image = image.map(Arc::new);
            slot.rx = None;
        }
        let reading = self.colour_pixels.as_ref().is_some_and(|c| c.rx.is_some());
        let page = match self.cache.get(&path) {
            Some(Slot::Ready(p)) => p.meta.page,
            _ => 0,
        };
        if !reading && self.colour_pixels.as_ref().is_none_or(|c| c.path != path || c.page != page) {
            // The previous image goes now, not after the next is read.
            self.colour_pixels = None;
            let (tx, rx) = mpsc::channel();
            let (ctx, file) = (ctx.clone(), path.clone());
            std::thread::spawn(move || {
                let _com = win::com_init();
                let start = Instant::now();
                let image = crate::loader::read(&file, page).ok().map(|(img, ..)| img);
                log::debug!("pixels of {} read again in {:.1} ms", file.display(), start.elapsed().as_secs_f64() * 1e3);
                if tx.send(image).is_ok() {
                    ctx.request_repaint();
                }
            });
            self.colour_pixels = Some(PixelSlot { path, page, image: None, rx: Some(rx) });
        }
    }

    /// What the panel is about in the gallery besides the current image:
    /// the folder cell with the cursor, or more than one image chosen.
    pub(crate) fn stats_of(&self) -> Option<StatsOf> {
        if !self.gallery_open {
            return None;
        }
        if let Some(k) = self.folder_focus {
            let path = self.folders.get(k).cloned()?;
            return Some(if self.is_comic_cell(&path) { StatsOf::Comic(path) } else { StatsOf::Folder(path) });
        }
        (self.selection.len() > 1).then(|| StatsOf::Files(self.targets()))
    }

    /// Count the focused folder's images or the chosen ones on a thread
    /// while the panel is `shown`. One count at a time: when what is wanted
    /// changes (a frame dragged over the grid changes it every frame), the
    /// count under way is cancelled and the next starts once it has
    /// stopped.
    pub(crate) fn update_stats(&mut self, ctx: &egui::Context, shown: bool) {
        let Some(of) = self.stats_of().filter(|_| shown) else {
            self.stats = None;
            return;
        };
        if let Some(slot) = &mut self.stats
            && let Some(Ok(stats)) = slot.rx.as_ref().map(mpsc::Receiver::try_recv)
        {
            slot.stats = Some(stats);
            slot.rx = None;
        }
        if let Some(slot) = &self.stats {
            if slot.of == of {
                return;
            }
            if slot.rx.is_some() {
                slot.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                return;
            }
        }
        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (ctx, what, stop) = (ctx.clone(), of.clone(), cancel.clone());
        std::thread::spawn(move || {
            // The dates taken may be read by libheif or the `image` crate.
            let _com = win::com_init();
            let start = Instant::now();
            let stats = match &what {
                StatsOf::Folder(dir) => crate::folder::folder_stats(dir, &stop).map_err(|e| e.to_string()),
                StatsOf::Comic(archive) => crate::folder::archive_stats(archive).map_err(|e| e.to_string()),
                StatsOf::Files(paths) => Ok(crate::folder::files_stats(paths, &stop)),
            };
            log::debug!("counted {:?} in {:.1} ms", stats.as_ref().map(|s| s.images), start.elapsed().as_secs_f64() * 1e3);
            if tx.send(stats).is_ok() {
                ctx.request_repaint();
            }
        });
        self.stats = Some(StatsSlot { of, stats: None, rx: Some(rx), cancel });
    }

    /// The pixel of the image on screen under `pointer`, the picture shown
    /// at `place`; None without kept pixels of it, or off the image.
    fn pick(&self, pointer: Option<egui::Pos2>, place: Rect, picture_path: &Path, size: Vec2) -> Option<Picked> {
        let slot = self.colour_pixels.as_ref().filter(|c| c.path == picture_path)?;
        let image = slot.image.as_ref()?;
        let (uv, s) = view::image_point(pointer?, place, self.view.turns, self.view.flip)?;
        let (w, h) = (image.width(), image.height());
        let at = |v: f32, n: u32| ((v * n as f32) as u32).min(n.saturating_sub(1));
        use image::GenericImageView;
        let rgba = image.get_pixel(at(uv.x, w), at(uv.y, h)).0;
        let shown = self.view.rotated(size);
        Some(Picked { x: at(s.x, shown.x as u32), y: at(s.y, shown.y as u32), rgba })
    }

    /// The current image's histogram for the panel: None when there is
    /// none (no image, not decodable), Some(None) while it is counted.
    pub(crate) fn current_histogram(&self) -> Option<Option<Arc<crate::histogram::Histogram>>> {
        let path = self.current.as_ref()?;
        match self.cache.get(path) {
            Some(Slot::Ready(p)) if p.meta.histogram.is_some() => return Some(p.meta.histogram.clone()),
            Some(Slot::Failed(_)) => return None,
            _ => {}
        }
        match &self.histogram {
            Some(h) if h.path == *path && h.rx.is_none() => h.histogram.clone().map(Some),
            _ => Some(None),
        }
    }

    /// `paths` were written: they are decoded again, the current image
    /// without the view's rotation (it is in the file now), and the folder
    /// listed again, since their dates and sizes changed or they are new
    /// there.
    fn written(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        self.changed_here(paths.iter().cloned());
        self.changed_on_disk(ctx, paths, true);
    }

    /// qview itself made, wrote, renamed, moved or deleted `paths` just
    /// now and has dealt with it: the watcher's report of them is not
    /// taken as another program's doing (see `poll_watch`).
    fn changed_here(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let now = Instant::now();
        self.own_changes.extend(paths.into_iter().map(|p| (p, now)));
    }

    /// The files `paths` have new contents (saved by qview, `own`, or
    /// written by another program): decoded again, the current one keeping
    /// the old picture until then, and the folder listed again when they
    /// are in it. Only qview's own save puts the view's rotation into the
    /// file, so only then is it dropped (`reloading`) when the new picture
    /// shows.
    fn changed_on_disk(&mut self, ctx: &egui::Context, paths: &[PathBuf], own: bool) {
        self.forget_files(paths);
        if own && let Some(current) = self.current.as_ref().filter(|c| paths.contains(c)) {
            self.reloading = Some(current.clone());
        }
        let shown_here = |path: &PathBuf| {
            let in_dir = path.parent().zip(self.dir.as_deref()).is_some_and(|(p, d)| folder::same_path(p, d));
            in_dir || folder::position(&self.files, path).is_some()
        };
        if paths.iter().any(shown_here) {
            self.list_again(ctx);
        }
    }

    /// List the folder again, the current image staying current.
    fn list_again(&mut self, ctx: &egui::Context) {
        if let Some(dir) = self.dir.clone() {
            self.place = self.index;
            self.scan = Some(self.scan_dir(dir, self.current.clone(), ctx));
        }
    }

    /// Watch the folder shown, when it is a real one (not the favourites,
    /// Quick Access or an archive), with its sub-folders when they are
    /// listed; stop watching one no longer shown. A folder that cannot be
    /// watched is not tried again until it is listed anew (`start_scan`).
    fn sync_watch(&mut self, ctx: &egui::Context) {
        let dir = self.dir.as_deref().filter(|d| !favorites::is_virtual(d) && !self.archive);
        match dir {
            None => self.watcher = None,
            Some(dir) => {
                if self.watcher.as_ref().is_none_or(|w| !w.watches(dir, self.deep)) {
                    self.watcher = Some(crate::watch::Watcher::new(dir, self.deep, ctx.clone()));
                }
            }
        }
    }

    /// Take what the watcher saw other programs do to the folder: files
    /// added, removed or renamed list it again; files written are decoded
    /// again, and so are listed files another one was renamed onto (an
    /// editor's save through a temporary file); a sub-folder written gets
    /// its cell's preview made again. Only images, visible folders and
    /// what is listed count, so a program's temporary files beside the
    /// images and the churn of hidden folders do nothing; what qview did
    /// itself just now (`own_changes`) is done already.
    fn poll_watch(&mut self, ctx: &egui::Context) {
        self.sync_watch(ctx);
        let Some(changes) = self.watcher.as_ref().and_then(crate::watch::Watcher::poll) else { return };
        let Some(dir) = self.dir.clone() else { return };
        let now = Instant::now();
        self.own_changes.retain(|(_, at)| now.duration_since(*at) < OWN_CHANGE_GRACE);
        let own = |p: &Path| self.own_changes.iter().any(|(w, _)| folder::same_path(w, p));
        let key = |p: &Path| p.to_string_lossy().to_lowercase();
        let listed: HashSet<String> =
            self.listed.iter().chain(&self.listed_folders).chain(&self.listed_comics).map(|p| key(p)).collect();
        // Not in a hidden folder under `dir`, nor a hidden folder itself:
        // the listing skips those (asked once a folder for each report).
        let mut hidden: HashMap<PathBuf, bool> = HashMap::new();
        let mut is_hidden = |p: &Path| {
            *hidden.entry(p.to_path_buf()).or_insert_with(|| {
                use std::os::windows::fs::MetadataExt;
                std::fs::metadata(p).is_ok_and(|m| m.is_dir() && !crate::win::is_visible_folder(m.file_attributes()))
            })
        };
        let mut visible = |p: &Path| {
            !is_hidden(p) && p.ancestors().skip(1).take_while(|a| a.starts_with(&dir) && *a != dir).all(|a| !is_hidden(a))
        };
        let mut relist = changes.all;
        let mut written = Vec::new();
        for p in &changes.names {
            if own(p) {
                continue;
            }
            if listed.contains(&key(p)) {
                relist = true;
                // Still there: another file took its name.
                if p.is_file() {
                    written.push(p.clone());
                }
            } else if (folder::is_image(p) || crate::archive::is_comic(p) || p.is_dir()) && visible(p) {
                relist = true;
            } else if self.deep && !p.exists() && self.listed.iter().any(|f| f.starts_with(p)) {
                // A sub-folder with listed images gone.
                relist = true;
            }
        }
        let mut folders = Vec::new();
        for p in changes.written {
            if p.is_dir() {
                folders.push(p);
            } else if listed.contains(&key(&p)) {
                if !own(&p) && !written.contains(&p) {
                    written.push(p);
                }
            } else if (folder::is_image(&p) || crate::archive::is_comic(&p)) && visible(&p) {
                // Not listed yet: it came since the listing.
                relist = true;
            }
        }
        if !folders.is_empty()
            && let Some(gallery) = &mut self.gallery
        {
            gallery.forget_previews_of(&folders);
        }
        if !written.is_empty() {
            // Lists the folder again too: a new size or date may order
            // the file elsewhere.
            self.changed_on_disk(ctx, &written, false);
        } else if relist {
            self.list_again(ctx);
        }
    }

    /// Rename `path` to `new`, unless another file has that name.
    fn move_file(&mut self, ctx: &egui::Context, path: &Path, new: &Path) -> Result<(), String> {
        // A change of case only is a rename too.
        if !folder::same_path(new, path) && new.exists() {
            return Err(tr!("A file or folder with this name already exists", "Файл или папка с таким именем уже существует").into());
        }
        std::fs::rename(path, new).map_err(|e| tr!(format!("Cannot rename: {e}"), format!("Не удалось переименовать: {e}")))?;
        self.moved(&[(path.to_path_buf(), new.to_path_buf())]);
        // Its place in the order may have changed.
        self.list_again(ctx);
        Ok(())
    }

    /// Each `old` is now its `new`: what was decoded for it, its thumbnail,
    /// its place among the favourites and the chosen images go with it.
    /// Every old name is taken out before any new one goes in, since in a
    /// batch (01 to 02, 02 to 03) a new name may be another pair's old one.
    fn moved(&mut self, pairs: &[(PathBuf, PathBuf)]) {
        self.changed_here(pairs.iter().flat_map(|(old, new)| [old.clone(), new.clone()]));
        // A folder renamed: everything known in it goes with it.
        let folders: Vec<(PathBuf, PathBuf)> = pairs.iter().filter(|(_, new)| new.is_dir()).cloned().collect();
        let expanded;
        let pairs = if folders.is_empty() {
            pairs
        } else {
            expanded = self.within_folders(pairs, &folders);
            &expanded[..]
        };
        self.selection.renamed(pairs);
        let places: Vec<(usize, &PathBuf)> =
            pairs.iter().filter_map(|(old, new)| folder::position(&self.files, old).map(|i| (i, new))).collect();
        for (i, new) in places {
            self.files[i] = new.clone();
        }
        for (old, new) in pairs {
            if let Some(i) = folder::position(&self.listed, old) {
                self.listed[i] = new.clone();
            }
            for g in self.dups.iter_mut().flat_map(|d| &mut d.groups) {
                if let Some(m) = g.members.iter_mut().find(|m| *m == old) {
                    *m = new.clone();
                }
            }
            // A comic book archive's cell renamed.
            for list in [&mut self.listed_comics, &mut self.folders] {
                if let Some(i) = list.iter().position(|p| p == old) {
                    list[i] = new.clone();
                }
            }
        }
        for path in [self.current.as_mut(), self.shown.as_mut().map(|(p, _)| p), self.reloading.as_mut()].into_iter().flatten() {
            if let Some((_, new)) = pairs.iter().find(|(old, _)| old == path) {
                *path = new.clone();
            }
        }
        fn rekey<T>(map: &mut HashMap<PathBuf, T>, pairs: &[(PathBuf, PathBuf)]) {
            let taken: Vec<(PathBuf, T)> =
                pairs.iter().filter_map(|(old, new)| map.remove(old).map(|v| (new.clone(), v))).collect();
            map.extend(taken);
        }
        rekey(&mut self.cache, pairs);
        rekey(&mut self.partial, pairs);
        rekey(&mut self.props, pairs);
        // Drawn again: a new name may be another drawing's old one.
        let both: Vec<PathBuf> = pairs.iter().flat_map(|(old, new)| [old.clone(), new.clone()]).collect();
        self.detail.forget(&both);
        if let Some(gallery) = &mut self.gallery {
            rekey(&mut gallery.cache, pairs);
        }
        if let Err(e) = self.favorites.renamed(pairs) {
            self.notice(e);
        }
        if !folders.is_empty() {
            self.folders_moved(&folders);
        }
    }

    /// `pairs` with each path known (listed, decoded, a favourite) under
    /// one of the folders `folders` (old, new) paired with its new path.
    fn within_folders(&self, pairs: &[(PathBuf, PathBuf)], folders: &[(PathBuf, PathBuf)]) -> Vec<(PathBuf, PathBuf)> {
        let to = |p: &Path| folders.iter().find_map(|(old, new)| folder::rebase(p, old, new));
        let favorites = self.favorites.paths();
        let mut known: Vec<&PathBuf> = self.files.iter().chain(&self.listed).chain(&favorites).collect();
        known.extend([self.current.as_ref(), self.shown.as_ref().map(|(p, _)| p), self.reloading.as_ref()].into_iter().flatten());
        known.extend(self.cache.keys().chain(self.partial.keys()));
        if let Some(gallery) = &self.gallery {
            known.extend(gallery.cache.keys());
        }
        let mut out = pairs.to_vec();
        let mut seen: std::collections::HashSet<PathBuf> = pairs.iter().map(|(old, _)| old.clone()).collect();
        for path in known {
            if seen.insert(path.clone())
                && let Some(new) = to(path)
            {
                out.push((path.clone(), new));
            }
        }
        out
    }

    /// The folders `folders` (old, new) are renamed: the folder shown, its
    /// sub-folders, the history and the pinned folders follow; the tree is
    /// read again.
    fn folders_moved(&mut self, folders: &[(PathBuf, PathBuf)]) {
        let to = |p: &Path| folders.iter().find_map(|(old, new)| folder::rebase(p, old, new));
        let dir = self.dir.as_deref().and_then(to);
        if let Some(dir) = &dir {
            self.dir = Some(dir.clone());
        }
        for list in [&mut self.listed_folders, &mut self.folders] {
            for path in list.iter_mut() {
                if let Some(new) = to(path) {
                    *path = new;
                }
            }
        }
        self.history.rebase(to);
        let pinned: Vec<(PathBuf, PathBuf)> = self.pinned.paths().into_iter().filter_map(|p| to(&p).map(|n| (p, n))).collect();
        if !pinned.is_empty() {
            if let Err(e) = self.pinned.renamed(&pinned) {
                self.notice(e);
            }
            self.pinned_changed();
        }
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.refresh();
            if let Some(dir) = &dir {
                gallery.tree.reveal(dir);
            }
        }
    }

    fn set_current(&mut self, path: Option<PathBuf>) {
        self.current = path;
        self.current_since = Instant::now();
    }

    /// Go to `files[i]`.
    pub fn go(&mut self, i: usize) {
        if self.index == Some(i) {
            return;
        }
        if let Some(path) = self.files.get(i).cloned() {
            self.forward = self.index.is_none_or(|old| i > old);
            self.index = Some(i);
            self.set_current(Some(path));
        }
    }

    /// Move `delta` images along the folder, stopping at its ends.
    fn step(&mut self, delta: isize) {
        if let Some(i) = self.index {
            let target = i as isize + delta;
            if target >= 0 && (target as usize) < self.files.len() {
                self.go(target as usize);
            }
        }
    }

    pub fn notice(&mut self, text: String) {
        self.notice = Some((text, Instant::now()));
    }

    /// The notice to show now, if any.
    pub fn current_notice(&self) -> Option<&str> {
        self.notice.as_ref().filter(|(_, at)| at.elapsed() < NOTICE_TIME).map(|(t, _)| t.as_str())
    }

    fn poll_scan(&mut self, ctx: &egui::Context) {
        let Some(result) = self.scan.as_ref().and_then(Scan::poll) else { return };
        // Favourites whose folder no longer has them are no longer
        // favourites; those of a drive that is not there stay.
        let scan = self.scan.take();
        // The folder itself is gone: the nearest one above it instead.
        if result.is_err()
            && let Some(up) = scan.as_ref().and_then(Scan::take_up)
        {
            self.folder_gone(ctx, up);
            return;
        }
        let gone = scan.as_ref().map(Scan::take_gone).unwrap_or_default();
        self.listed_folders = scan.as_ref().map(Scan::take_folders).unwrap_or_default();
        self.listed_comics = scan.as_ref().map(Scan::take_comics).unwrap_or_default();
        // Quick Access: the pinned folders.
        if self.in_quick_access() {
            self.listed_folders = self.pinned.paths();
        }
        drop(scan);
        self.forget_gone_favorites(&gone);
        match result {
            Ok(files) => {
                self.listed = files;
                // The tree learns what the folder holds now: a sub-folder
                // deleted, renamed or made outside.
                if let (Some(dir), Some(gallery)) = (self.dir.as_deref(), self.gallery.as_mut())
                    && !self.deep
                    && !self.archive
                    && !favorites::is_virtual(dir)
                {
                    let names: Vec<String> = self.listed_folders.iter().map(|p| file_name(p)).collect();
                    gallery.tree.sync(dir, &names);
                }
            }
            Err(e) => {
                self.notice(tr!(format!("Cannot list the folder: {e}"), format!("Не удалось прочитать папку: {e}")));
                self.listed = self.current.iter().cloned().collect();
            }
        }
        // Listed again with the duplicates shown (a new order, a rename, a
        // save): the groups stay, without what is no longer listed.
        let groups = self.dups_shown();
        if groups {
            self.retain_listed_dups();
        }
        self.files = if groups { self.dup_files() } else { self.filtered() };
        // The folder with the cursor keeps it in a new order; one gone
        // leaves it on the cell that took its place.
        let focused = self.focused_folder();
        self.folders = if groups { Vec::new() } else { self.filtered_folders() };
        self.want_props();
        self.folder_focus = focused
            .and_then(|f| self.folders.iter().position(|g| folder::same_path(g, &f)))
            .or(self.folder_focus.filter(|&k| k < self.folders.len()));
        // Back in a folder from one of its sub-folders: that one's cell.
        if let Some(left) = self.refocus.take().filter(|_| !self.folders_folded) {
            self.folder_focus = self.folders.iter().position(|f| folder::same_path(f, &left)).or(self.folder_focus);
        }
        // Nothing listed (the last favourites cleared or gone): nothing is
        // current, and the status bar is empty.
        // Opened, an archive shows its first image: none to show.
        if self.archive && self.listed.is_empty() && !self.gallery_open {
            self.notice(tr!("No images in this archive".into(), "В этом архиве нет изображений".into()));
        }
        if self.listed.is_empty()
            && let Some(current) = self.current.take()
        {
            // A file opened that is not there, in a folder with no images.
            if !self.in_favorites() && !self.archive && !crate::archive::is_file(&current) {
                let name = file_name(&current);
                self.notice(tr!(format!("File not found: {name}"), format!("Файл не найден: {name}")));
            }
            self.set_current(None);
        }
        self.update_starts();
        self.selection.retain_listed(&self.files, &self.folders);
        self.index = self.current.as_deref().and_then(|c| folder::position(&self.files, c));
        if std::mem::take(&mut self.centre_after_scan)
            && let Some(gallery) = &mut self.gallery
        {
            gallery.scroll = Some(Scroll::Centre);
        }
        // Only sub-folders: the cursor on the first, for Enter.
        if self.files.is_empty() && !self.folders.is_empty() && !self.folders_folded && self.folder_focus.is_none() {
            self.folder_focus = Some(0);
        }
        if self.index.is_some() || self.files.is_empty() {
            return;
        }
        // Listed, but not passing the filter: the first that does.
        if self.current.as_deref().is_some_and(|c| folder::position(&self.listed, c).is_some()) {
            self.go(0);
            return;
        }
        match self.current.clone() {
            None => {
                self.go(0);
                // A folder opened: from its top, its sub-folders first,
                // not scrolled down to its first image; returned to, the
                // sub-folder left keeps the scroll asked for.
                if !self.folders.is_empty()
                    && self.folder_focus.is_none()
                    && let Some(gallery) = &mut self.gallery
                {
                    gallery.scroll = None;
                    gallery.scrolled_to = self.current.clone();
                }
            }
            // The file is gone (deleted or renamed, or it never existed):
            // without a place in the folder nothing could be browsed. The
            // next image takes its place, as after a deletion.
            Some(missing) => {
                // Not known among the sub-folders: the names are in
                // order only within a folder.
                let at = if self.mixed() { None } else { folder::insertion_point(&self.files, &missing, self.sort) };
                let at = at.or(self.place);
                let i = at.unwrap_or(0).min(self.files.len() - 1);
                let name = file_name(&missing);
                self.notice(tr!(format!("File not found: {name}"), format!("Файл не найден: {name}")));
                self.go(i);
            }
        }
    }

    /// The current file and its neighbours, most wanted first: these are
    /// decoded ahead and kept. The current file, the next one in the
    /// direction of travel and the previous one are always wanted; more
    /// ahead (`AHEAD`) within `CACHE_BUDGET`, every image counted as large
    /// as the current one, so that the set does not change while the
    /// neighbours are decoded.
    fn wanted(&self) -> Vec<PathBuf> {
        let mut paths: Vec<PathBuf> = self.current.iter().cloned().collect();
        if self.gallery_open {
            // The selected image, and the one under the pointer, which is
            // likely to be clicked; the thumbnails need the threads more.
            if let Some((path, since)) = self.gallery.as_ref().and_then(|g| g.hovered.as_ref())
                && since.elapsed() >= gallery::HOVER_DELAY
                && !paths.contains(path)
            {
                paths.push(path.clone());
            }
            return paths;
        }
        let Some(i) = self.index else { return paths };
        let dir: isize = if self.forward { 1 } else { -1 };
        let at = |offset: isize| usize::try_from(i as isize + offset).ok().and_then(|j| self.files.get(j)).cloned();
        paths.extend(at(dir));
        paths.extend(at(-dir));
        let guess = match self.current.as_ref().and_then(|c| self.cache.get(c)) {
            Some(Slot::Ready(pic)) => pic.meta.width as usize * pic.meta.height as usize,
            _ => 0,
        };
        for k in 2..=AHEAD as isize {
            if (paths.len() + 1) * guess > CACHE_BUDGET {
                break;
            }
            let Some(p) = at(k * dir) else { break };
            paths.push(p);
        }
        paths
    }

    /// Take the decoded images and make the texture of one of them:
    /// uploading a large texture stalls the frame, so one per frame, the
    /// current image first; the others wait in `pending`. A texture starts
    /// at the mip level the image is shown at; a frame with nothing new to
    /// upload completes one of them (`partial`), the current image first.
    fn poll_decoded(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let wanted = self.wanted();
        let max_side = ctx.input(|i| i.max_texture_side);
        self.pending.extend(std::iter::from_fn(|| self.loader.poll()));
        // Dropped: what the user has moved past, and an image decoded
        // before the GPU's limit was known (decoded again).
        self.pending.retain(|d| {
            wanted.contains(&d.path)
                && !matches!(&d.result, Ok((p, _)) if p.width as usize > max_side || p.height as usize > max_side)
        });
        let is_current = |p: &PathBuf| Some(p) == self.current.as_ref();
        if self.pending.is_empty() {
            if let Some(path) = self.partial.keys().find(|p| is_current(p)).or(self.partial.keys().next()).cloned() {
                self.complete(&path);
            }
        } else {
            let first = self.pending.iter().position(|d| is_current(&d.path)).unwrap_or(0);
            let d = self.pending.remove(first);
            let slot = match d.result {
                Ok((pixels, meta)) => {
                    let level = self.start_level(&d.path, &pixels, &meta, ctx);
                    match Texture::new(self.gl.clone(), &pixels, level, |t| frame.register_native_glow_texture(t)) {
                        Ok(texture) => {
                            if texture.base_level() > 0 {
                                self.partial.insert(d.path.clone(), pixels);
                            }
                            Slot::Ready(Picture { texture: Rc::new(texture), meta })
                        }
                        Err(e) => {
                            log::warn!("cannot show {}: {e}", d.path.display());
                            Slot::Failed(e)
                        }
                    }
                }
                Err(e) => {
                    log::warn!("cannot open {}: {e}", d.path.display());
                    Slot::Failed(e)
                }
            };
            self.cache.insert(d.path, slot);
        }
        if !self.pending.is_empty() || !self.partial.is_empty() {
            ctx.request_repaint();
        }
    }

    /// The mip level the texture of `path` can start at: the one for the
    /// scale the image is (or, for a neighbour, will be) shown at.
    fn start_level(&self, path: &Path, pixels: &Pixels, meta: &Meta, ctx: &egui::Context) -> u32 {
        let mut view = self.view;
        if self.current.as_deref() != Some(path) {
            view.next_image();
        }
        let size = egui::vec2(meta.width as f32, meta.height as f32);
        view::mip_level(texel_scale(view.scale(size, self.viewport, ctx.pixels_per_point()), meta.width, pixels.width))
    }

    /// Upload the levels the texture of `path` lacks.
    fn complete(&mut self, path: &Path) {
        if let Some(pixels) = self.partial.remove(path)
            && let Some(Slot::Ready(picture)) = self.cache.get(path)
        {
            picture.texture.complete(&pixels);
        }
    }

    /// The current image is completed at once when the view needs a level
    /// its texture lacks (zoomed in), before the frame is painted.
    fn complete_current_if_needed(&mut self, ctx: &egui::Context) {
        let Some(path) = self.current.clone() else { return };
        let Some(Slot::Ready(picture)) = self.cache.get(&path) else { return };
        let base = picture.texture.base_level();
        let scale = self.view.scale(picture.size(), self.viewport, ctx.pixels_per_point());
        if base > 0 && view::mip_level(texel_scale(scale, picture.meta.width, picture.texture.size().0)) < base {
            self.complete(&path);
        }
    }

    /// Ask for the wanted files that are not decoded yet and forget the
    /// rest.
    fn update_wanted(&mut self) {
        let wanted = self.wanted();
        self.cache.retain(|p, _| wanted.contains(p));
        self.partial.retain(|p, _| wanted.contains(p));
        self.pending.retain(|d| wanted.contains(&d.path));
        let have = |p: &PathBuf| self.cache.contains_key(p) || self.pending.iter().any(|d| d.path == *p);
        self.loader.want(wanted.into_iter().filter(|p| !have(p)));
    }

    /// Play the image on screen if it is animated: its frames replace the
    /// contents of its texture when their time comes (see `anim`). Only
    /// the current image in the viewer plays; it starts again from the
    /// first frame when it comes back.
    /// Start a slideshow in full screen, or stop the one running (Shift+F).
    fn toggle_slideshow(&mut self, ctx: &egui::Context) {
        if self.slideshow.is_some() {
            self.stop_slideshow();
            self.notice(tr!("Slideshow stopped".into(), "Слайд-шоу остановлено".into()));
            return;
        }
        if self.current.is_none() {
            return;
        }
        if self.gallery_open {
            self.leave_gallery();
        }
        if !Self::is_fullscreen(ctx) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        self.slideshow = Some(Slideshow { next_at: None, armed_for: None, paused: false });
        let s = self.slideshow_seconds;
        self.notice(tr!(
            format!("Slideshow: {s} s per image; Space pauses, Esc stops"),
            format!("Слайд-шоу: {s} с на изображение; Space — пауза, Esc — стоп")
        ));
    }

    fn stop_slideshow(&mut self) {
        self.slideshow = None;
    }

    /// Show the next image of a slideshow when the time is up, counted
    /// from when the current one came on screen (a slow file is not
    /// skipped); after the last one, start over or stop.
    fn slideshow_tick(&mut self, ctx: &egui::Context) {
        // The screen stays on while a slideshow runs, paused or not.
        let keep = self.slideshow.is_some();
        if keep != self.display_kept {
            win::keep_display(keep);
            self.display_kept = keep;
        }
        let (on_screen, gallery_open, current) = (self.current_on_screen(), self.gallery_open, self.current.clone());
        let editing = self.editing_image();
        let Some(show) = &mut self.slideshow else { return };
        // A crop or marks would be lost with the image: the time starts
        // over when they end.
        if editing {
            show.armed_for = None;
        }
        if show.paused || gallery_open || !on_screen || editing {
            return;
        }
        let interval = Duration::from_secs(self.slideshow_seconds as u64);
        if show.armed_for != current {
            show.armed_for = current;
            show.next_at = Some(Instant::now() + interval);
        }
        let due = show.next_at.unwrap_or_else(Instant::now);
        let now = Instant::now();
        if now < due {
            ctx.request_repaint_after(due - now);
            return;
        }
        let last = self.index.is_some_and(|i| i + 1 >= self.files.len());
        if !last {
            self.step(1);
        } else if self.slideshow_loop && self.files.len() > 1 {
            self.go(0);
        } else if self.slideshow_loop {
            // One image: shown on.
            if let Some(show) = &mut self.slideshow {
                show.next_at = Some(now + interval);
            }
        } else {
            self.stop_slideshow();
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
            self.notice(tr!("Slideshow finished".into(), "Слайд-шоу закончено".into()));
        }
    }

    fn animate(&mut self, ctx: &egui::Context) {
        let playing = self
            .shown
            .as_ref()
            .filter(|(p, pic)| pic.meta.animated && !self.gallery_open && self.current.as_ref() == Some(p))
            .map(|(p, _)| p.clone());
        let Some(path) = playing else {
            self.player = None;
            return;
        };
        if self.player.as_ref().is_none_or(|p| p.path != path) {
            // Every frame fills every level: nothing left to complete.
            self.partial.remove(&path);
            let max_side = ctx.input(|i| i.max_texture_side);
            self.player = Some(crate::anim::Player::start(path.clone(), max_side, ctx.clone()));
        }
        let Some(player) = &mut self.player else { return };
        let (frame, wait) = player.poll(Instant::now());
        if let Some(pixels) = frame
            && let Some(Slot::Ready(picture)) = self.cache.get(&path)
        {
            picture.texture.replace(&pixels);
        }
        if let Some(wait) = wait {
            ctx.request_repaint_after(wait);
        }
    }

    /// The image on screen when it is one of a file of several images
    /// (`pages`), in the viewer: its path, the page shown and how many.
    pub fn paged(&self) -> Option<(PathBuf, usize, usize)> {
        let (path, picture) = self.shown.as_ref()?;
        (picture.meta.pages > 1 && !self.gallery_open && self.current.as_ref() == Some(path) && !self.editing_image())
            .then(|| (path.clone(), picture.meta.page, picture.meta.pages))
    }

    /// What the toolbar shows of `paged`: the page from 1 (the one asked
    /// for while it is decoded, so a click shows at once), how many, and
    /// whether they are a TIFF's pages rather than images of a file.
    pub fn page_state(&self) -> Option<(usize, usize, bool)> {
        let (path, shown, pages) = self.paged()?;
        let page = self.pager.as_ref().filter(|p| p.path == path && p.busy()).map_or(shown, |p| p.wanted) + 1;
        let tiff = self.shown.as_ref().is_some_and(|(_, p)| p.meta.format == "TIFF");
        Some((page, pages, tiff))
    }
    /// Show the next page of the image on screen, or the previous one (the
    /// last before the first): decoded on a thread (`pages::Pager`), it
    /// takes the place of the page shown when it is ready. Pressed again
    /// meanwhile, it goes on from the page asked for.
    fn turn_page(&mut self, ctx: &egui::Context, forward: bool) {
        let Some((path, shown, pages)) = self.paged() else { return };
        let from = self.pager.as_ref().filter(|p| p.path == path && p.busy()).map_or(shown, |p| p.wanted);
        let to = if forward { (from + 1) % pages } else { (from + pages - 1) % pages };
        if self.pager.as_ref().is_none_or(|p| p.path != path) {
            self.pager = Some(crate::pages::Pager::new(path, shown, ctx.clone()));
        }
        let (max_side, count) = (ctx.input(|i| i.max_texture_side), self.loader.histograms());
        if let Some(pager) = &mut self.pager {
            if to == shown && pager.busy() {
                // Back where it was: what is being decoded is dropped.
                pager.wanted = to;
            } else if to != shown || pager.busy() {
                pager.want(to, max_side, count);
            }
        }
    }

    /// Put the page decoded (`turn_page`) in the place of the picture of
    /// its file, which then goes on screen (`sync_shown`); one wanted
    /// meanwhile is asked for next. The pager goes with the image.
    fn poll_page(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        let Some(pager) = &mut self.pager else { return };
        let path = pager.path.clone();
        let shown = match self.cache.get(&path) {
            Some(Slot::Ready(picture)) if self.current.as_ref() == Some(&path) => picture.meta.page,
            _ => {
                self.pager = None;
                return;
            }
        };
        let Some((page, result)) = pager.poll() else { return };
        if page != pager.wanted {
            if pager.wanted != shown {
                let (max_side, count) = (ctx.input(|i| i.max_texture_side), self.loader.histograms());
                let wanted = pager.wanted;
                pager.want(wanted, max_side, count);
            }
            return;
        }
        match result {
            Ok((pixels, meta)) => {
                let level = self.start_level(&path, &pixels, &meta, ctx);
                match Texture::new(self.gl.clone(), &pixels, level, |t| frame.register_native_glow_texture(t)) {
                    Ok(texture) => {
                        // The levels waiting were the other page's.
                        self.partial.remove(&path);
                        if texture.base_level() > 0 {
                            self.partial.insert(path.clone(), pixels);
                        }
                        self.cache.insert(path, Slot::Ready(Picture { texture: Rc::new(texture), meta }));
                    }
                    Err(e) => self.notice(e),
                }
            }
            Err(e) => {
                let n = page + 1;
                self.notice(tr!(format!("Page {n} cannot be shown: {e}"), format!("Страницу {n} не удалось показать: {e}")));
            }
        }
    }

    /// Put the current image on screen once it is decoded.
    fn sync_shown(&mut self) {
        // Waited for only while it is current (it blocks saving).
        if self.reloading.is_some() && self.reloading != self.current {
            self.reloading = None;
        }
        let Some(current) = &self.current else {
            self.shown = None;
            return;
        };
        match self.cache.get(current) {
            Some(Slot::Ready(picture)) => {
                let (same_path, same_texture) = match &self.shown {
                    Some((p, s)) => (p == current, s.texture.id() == picture.texture.id()),
                    None => (false, false),
                };
                if !same_texture {
                    let same_page = self.shown.as_ref().is_some_and(|(_, s)| s.meta.page == picture.meta.page);
                    if !same_path {
                        self.view.next_image();
                    } else if self.reloading.as_ref() == Some(current) {
                        self.view.turns = 0;
                        self.view.flip = false;
                        self.view.offset = Vec2::ZERO;
                    } else if !same_page {
                        // Another page, perhaps of another size: from its middle.
                        self.view.offset = Vec2::ZERO;
                    }
                    if self.reloading.as_ref() == Some(current) {
                        self.reloading = None;
                    }
                    self.shown = Some((current.clone(), picture.clone()));
                    if !self.first_image_logged {
                        self.first_image_logged = true;
                        log::info!("first image on screen at {:.0} ms", crate::since_start_ms());
                    }
                }
            }
            Some(Slot::Failed(_)) => {
                self.shown = None;
                self.reloading = None;
            }
            None => {}
        }
    }

    /// Unmark `gone`, favourites no longer in their folders, with a notice.
    fn forget_gone_favorites(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() {
            return;
        }
        match self.favorites.remove_if(|p| gone.iter().any(|g| folder::same_path(g, p))) {
            Ok(0) => {}
            Ok(n) => self.notice(tr!(
                format!("Not found, removed from the favorites: {n}"),
                format!("Не найдено и убрано из избранного: {n}")
            )),
            Err(e) => self.notice(e),
        }
    }

    /// The folder listed (`dir`) is gone, deleted or renamed outside:
    /// show `up`, the nearest folder above it that is there, in the
    /// gallery, the tree read again; a pinned folder is unpinned.
    fn folder_gone(&mut self, ctx: &egui::Context, up: PathBuf) {
        let name = self.dir.as_deref().map(folder_label).unwrap_or_default();
        let pinned = self.dir.as_deref().is_some_and(|d| self.pinned.contains(d));
        if let Some(gone) = self.dir.clone() {
            self.unpin_gone(&[gone]);
        }
        let shown = up.display();
        self.notice(if pinned {
            tr!(
                format!("Folder not found, unpinned: {name}; showing {shown}"),
                format!("Папка не найдена и откреплена: {name}; показана {shown}")
            )
        } else {
            tr!(format!("Folder not found: {name}; showing {shown}"), format!("Папка не найдена: {name}; показана {shown}"))
        });
        self.set_current(None);
        self.start_scan(ctx, up.clone(), self.deep, None);
        // Nothing is left to view: the folder above, in the gallery.
        if !self.gallery_open {
            self.enter_gallery(ctx);
        }
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.refresh();
            gallery.tree.reveal(&up);
            gallery.scroll = Some(Scroll::Centre);
        }
    }

    /// Look for the pinned folders gone, on a thread (see `poll_pinned_gone`).
    fn check_pinned(&mut self, ctx: &egui::Context) {
        if self.pinned.len() > 0 && self.pinned_gone.is_none() {
            self.pinned_gone = Some(folder::find_gone(self.pinned.paths(), ctx.clone()));
        }
    }

    fn poll_pinned_gone(&mut self) {
        let Some(Ok(gone)) = self.pinned_gone.as_ref().map(mpsc::Receiver::try_recv) else { return };
        self.pinned_gone = None;
        // One may have come back meanwhile.
        let gone: Vec<PathBuf> = gone.into_iter().filter(|p| !p.exists()).collect();
        self.unpin_gone(&gone);
    }

    /// Unpin those of `gone` that are pinned, with a notice; a folder on a
    /// drive that is not there is never passed here (see `folder::is_gone`).
    fn unpin_gone(&mut self, gone: &[PathBuf]) {
        if gone.is_empty() || !gone.iter().any(|g| self.pinned.contains(g)) {
            return;
        }
        match self.pinned.remove_if(|p| gone.iter().any(|g| folder::same_path(g, p))) {
            Ok(0) => {}
            Ok(n) => self.notice(tr!(
                format!("Not found, unpinned from Quick Access: {n}"),
                format!("Не найдено и откреплено от панели быстрого доступа: {n}")
            )),
            Err(e) => self.notice(e),
        }
        self.pinned_changed();
    }

    /// The favourites found gone at start-up.
    fn poll_favorites_gone(&mut self) {
        let Some(Ok(gone)) = self.favorites_gone.as_ref().map(mpsc::Receiver::try_recv) else { return };
        self.favorites_gone = None;
        // One may have come back (or been marked again) meanwhile.
        let gone: Vec<PathBuf> = gone.into_iter().filter(|p| !p.exists()).collect();
        self.forget_gone_favorites(&gone);
    }

    fn poll_delete(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.deleting else { return };
        let Ok((paths, result)) = rx.try_recv() else { return };
        self.deleting = None;
        // The shell may have deleted some and not others.
        let gone: Vec<PathBuf> = paths.into_iter().filter(|p| !p.exists()).collect();
        self.changed_here(gone.iter().cloned());
        if let Err(e) = result
            && e != "cancelled"
        {
            self.notice(tr!(format!("Cannot delete: {e}"), format!("Не удалось удалить: {e}")));
        }
        let folders: Vec<PathBuf> =
            std::mem::take(&mut self.deleting_folders).into_iter().filter(|f| gone.iter().any(|g| folder::same_path(g, f))).collect();
        // The files deleted with the folders (chosen together) first.
        let gone: Vec<PathBuf> = gone.into_iter().filter(|g| !folders.iter().any(|f| folder::same_path(g, f))).collect();
        for path in &gone {
            self.cache.remove(path);
        }
        // Not asked about: say what went.
        if !self.confirm_deletion && folders.is_empty() {
            match gone.as_slice() {
                [] => {}
                [one] => {
                    let name = file_name(one);
                    self.notice(tr!(format!("\"{name}\" moved to the Recycle Bin"), format!("«{name}» перемещён в корзину")));
                }
                many => {
                    let n = many.len();
                    self.notice(tr!(format!("{n} files moved to the Recycle Bin"), format!("Файлы ({n}) перемещены в корзину")));
                }
            }
        }
        if !gone.is_empty()
            && let Err(e) = self.favorites.remove_if(|p| gone.iter().any(|g| folder::same_path(p, g)))
        {
            self.notice(e);
        }
        for path in &gone {
            self.unlist(path);
        }
        // The folder is listed again, or another shown.
        if !folders.is_empty() {
            self.folders_deleted(ctx, &folders);
            return;
        }
        if gone.is_empty() {
            return;
        }
        // A listing begun before would bring them back; a comic book
        // archive's cell goes with the listing.
        if self.scan.is_some() || gone.iter().any(|g| self.is_comic_cell(g)) {
            self.list_again(ctx);
        }
    }

    /// `folders` have gone to the Recycle Bin: the favourites and pinned
    /// folders in them are forgotten, the folder shown, if it was one of
    /// them or in one, gives way to the nearest folder above, otherwise it
    /// is listed again (its folder cells); the tree is read again.
    fn folders_deleted(&mut self, ctx: &egui::Context, folders: &[PathBuf]) {
        let within = |p: &Path| folders.iter().any(|f| folder::is_within(p, f));
        if let Err(e) = self.favorites.remove_if(within) {
            self.notice(e);
        }
        match self.pinned.remove_if(within) {
            Ok(0) => {}
            Ok(_) => self.pinned_changed(),
            Err(e) => self.notice(e),
        }
        let name = folder_label(&folders[0]);
        self.notice(match folders.len() {
            1 => tr!(format!("Folder moved to the Recycle Bin: {name}"), format!("Папка перемещена в корзину: {name}")),
            n => tr!(format!("Folders moved to the Recycle Bin: {n}"), format!("Папок перемещено в корзину: {n}")),
        });
        let up = self.dir.as_deref().filter(|d| within(d)).and_then(folder::nearest_folder);
        if let Some(up) = up {
            self.set_current(None);
            self.start_scan(ctx, up.clone(), self.deep, None);
            if let Some(gallery) = &mut self.gallery {
                gallery.tree.reveal(&up);
                gallery.scroll = Some(Scroll::Centre);
            }
        } else {
            self.list_again(ctx);
        }
        if let Some(gallery) = &mut self.gallery {
            gallery.tree.refresh();
        }
    }

    /// Ask to move the folder `dir` to the Recycle Bin (its context menu,
    /// Delete on its cell), or the comic book archive of a cell.
    pub fn ask_delete_folder(&mut self, dir: PathBuf) {
        if self.deleting.is_none() && dir.exists() {
            self.delete_folders = usize::from(dir.is_dir());
            self.confirm_delete = Some(vec![dir]);
        }
    }

    /// Ask to move the folders chosen in the gallery, and the images chosen
    /// with them, to the Recycle Bin (Delete).
    fn ask_delete_chosen(&mut self) {
        if self.deleting.is_some() {
            return;
        }
        let items: Vec<PathBuf> = self.chosen_items().into_iter().filter(|p| p.exists()).collect();
        let folders = items.iter().take_while(|p| p.is_dir()).count();
        if !items.is_empty() {
            self.confirm_delete = Some(items);
            self.delete_folders = folders;
        }
    }

    /// Ask for the new names of the folders chosen in the gallery and the
    /// images chosen with them (F2): one folder alone as with its menu,
    /// several as several images are (`BatchRename`).
    fn ask_rename_chosen(&mut self) {
        let items: Vec<PathBuf> = self.chosen_items().into_iter().filter(|p| p.exists()).collect();
        let dirs = items.iter().take_while(|p| p.is_dir()).count();
        match &items[..] {
            [] => {}
            [one] if dirs == 1 => self.ask_rename_folder(one.clone()),
            [one] => {
                let name = file_name(one);
                self.rename = Some(Rename { path: one.clone(), name, error: None, focus: true, select: true });
            }
            _ => {
                // The name of the folder shown, as a start.
                let base = items[0].parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                self.batch_rename = Some(BatchRename::new(items, dirs, base));
            }
        }
    }

    /// Ask for a new name of the folder `dir` (its context menu, F2 on its
    /// cell), or of the comic book archive of a cell (its name selected up
    /// to the extension, as a file's).
    pub fn ask_rename_folder(&mut self, dir: PathBuf) {
        if dir.exists() && dir.parent().is_some() {
            let name = file_name(&dir);
            self.rename = Some(Rename { path: dir, name, error: None, focus: true, select: true });
        }
    }

    /// Take `path` out of `files` (deleted, or no longer a favourite among
    /// the favourites); if it was current, the next image takes its place,
    /// after the last one the one before.
    fn unlist(&mut self, path: &Path) {
        self.selection.remove(path);
        if let Some(pos) = folder::position(&self.listed, path) {
            self.listed.remove(pos);
        }
        let was_current = self.current.as_deref().is_some_and(|c| folder::same_path(c, path));
        self.retain_dups(|m| !folder::same_path(m, path));
        match folder::position(&self.files, path) {
            Some(pos) => {
                self.files.remove(pos);
                self.update_starts();
                if was_current {
                    self.index = None;
                    if self.files.is_empty() {
                        self.set_current(None);
                    } else {
                        self.go(pos.min(self.files.len() - 1));
                    }
                } else if let Some(i) = self.index
                    && i > pos
                {
                    self.index = Some(i - 1);
                }
            }
            None if was_current => self.set_current(None),
            None => {}
        }
    }

    /// Move `paths` to the Recycle Bin on a thread; the shell may ask
    /// questions of its own (a file that cannot be recycled).
    pub fn delete(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let owner = self.hwnd;
        self.deleting_folders = paths.iter().filter(|p| p.is_dir()).cloned().collect();
        std::thread::spawn(move || {
            let result = win::recycle(&paths, owner);
            let _ = tx.send((paths, result));
            ctx.request_repaint();
        });
        self.deleting = Some(rx);
    }

    fn handle_drop(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_path_buf()));
        if let Some(path) = dropped {
            self.open(ctx, path);
        }
    }

    fn is_fullscreen(ctx: &egui::Context) -> bool {
        ctx.input(|i| i.viewport().fullscreen.unwrap_or(false))
    }

    /// Carry out `cmd`.
    fn run(&mut self, ctx: &egui::Context, frame: &eframe::Frame, cmd: Cmd) {
        if self.crop.is_some() && self.run_in_crop(ctx, frame, cmd) {
            return;
        }
        if self.annotating.is_some() && self.run_in_annotate(ctx, frame, cmd) {
            return;
        }
        if self.gallery_open && self.run_in_gallery(ctx, cmd) {
            return;
        }
        if self.archive && changes_files(cmd) {
            self.notice(tr!("Images in an archive cannot be changed; Save As makes a copy".into(), "Изображения в архиве не изменяются; копию можно сделать через «Сохранить как»".into()));
            return;
        }
        let ppp = ctx.pixels_per_point();
        let viewport = self.viewport;
        let size = self.shown.as_ref().map(|(_, p)| p.size());
        match cmd {
            Cmd::Next | Cmd::PageDown => self.step(1),
            Cmd::Prev | Cmd::PageUp => self.step(-1),
            Cmd::Gallery => self.enter_gallery(ctx),
            // Only with a folder cell under the cursor (`run_in_gallery`).
            Cmd::OpenFolder => {}
            Cmd::First => self.go(0),
            Cmd::Last => self.go(self.files.len().saturating_sub(1)),
            Cmd::Arrow(arrow) => {
                let can = size.map_or([false; 2], |s| self.view.pannable(s, viewport, ppp));
                // An eighth of the window per press.
                let d = viewport.size() / 8.0;
                match (arrow, size) {
                    (Arrow::Left, Some(s)) if can[0] => self.view.pan(egui::vec2(d.x, 0.0), s, viewport, ppp),
                    (Arrow::Right, Some(s)) if can[0] => self.view.pan(egui::vec2(-d.x, 0.0), s, viewport, ppp),
                    (Arrow::Up, Some(s)) if can[1] => self.view.pan(egui::vec2(0.0, d.y), s, viewport, ppp),
                    (Arrow::Down, Some(s)) if can[1] => self.view.pan(egui::vec2(0.0, -d.y), s, viewport, ppp),
                    (Arrow::Left | Arrow::Up, _) => self.step(-1),
                    (Arrow::Right | Arrow::Down, _) => self.step(1),
                }
            }
            Cmd::ZoomIn | Cmd::ZoomOut => {
                if let Some(s) = size {
                    self.view.zoom_step(cmd == Cmd::ZoomIn, s, viewport, ppp, viewport.center());
                }
            }
            Cmd::Actual => self.view.choose(Zoom::Actual, size, viewport, ppp),
            Cmd::Fit => self.view.choose(Zoom::Fit, size, viewport, ppp),
            Cmd::Fill => self.view.choose(Zoom::Fill, size, viewport, ppp),
            Cmd::Cover => self.view.choose(Zoom::Cover, size, viewport, ppp),
            Cmd::RotateLeft => self.view.turns = (self.view.turns + 3) % 4,
            Cmd::RotateRight => self.view.turns = (self.view.turns + 1) % 4,
            Cmd::CopyImage => self.copy_image(ctx),
            Cmd::Wallpaper => self.set_wallpaper(ctx),
            Cmd::Print => self.print(ctx),
            Cmd::Find => {
                if !self.gallery_open {
                    self.enter_gallery(ctx);
                }
                ctx.memory_mut(|m| m.request_focus(egui::Id::new(crate::ui::gallery::FILTER_ID)));
                self.filter_open = true;
                // The text of the key that asked for it (`/`) would be
                // typed into the field, which has the focus in this very
                // frame.
                ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
            }
            Cmd::Paste => self.paste(ctx),
            Cmd::Duplicates => self.toggle_duplicates(ctx),
            Cmd::SelectCopies => self.select_copies(),
            Cmd::ThumbBadge(b) => {
                self.thumb_badges.toggle(b);
                self.want_props();
            }
            Cmd::ThumbBadgesAll(on) => {
                self.thumb_badges.set_all(on);
                self.want_props();
            }
            Cmd::ThumbCache => {
                self.thumb_cache = !self.thumb_cache;
                crate::thumbcache::set_enabled(self.thumb_cache);
            }
            Cmd::ClearThumbCache => {
                crate::thumbcache::clear();
                self.notice(tr!("Thumbnail cache cleared", "Кэш миниатюр очищен").into());
            }
            Cmd::FlipHorizontal => self.view.mirror(true),
            Cmd::FlipVertical => self.view.mirror(false),
            // A slideshow's pause first; an animation's otherwise.
            Cmd::Pause if self.slideshow.is_some() => {
                let paused = self.slideshow.as_mut().map(|show| {
                    show.paused = !show.paused;
                    // Resumed: the current image gets its full time again.
                    show.armed_for = None;
                    show.paused
                });
                self.notice(if paused == Some(true) {
                    tr!("Slideshow paused".into(), "Слайд-шоу приостановлено".into())
                } else {
                    tr!("Slideshow resumed".into(), "Слайд-шоу продолжается".into())
                });
            }
            Cmd::Pause => {
                if let Some(player) = &mut self.player {
                    player.toggle_pause(Instant::now());
                }
            }
            Cmd::Slideshow => self.toggle_slideshow(ctx),
            Cmd::SlideshowInterval(seconds) => {
                self.slideshow_seconds = seconds.clamp(1, 3600);
                if let Some(show) = &mut self.slideshow {
                    show.armed_for = None;
                }
            }
            Cmd::NextFrame | Cmd::PrevFrame => {
                if let Some(player) = &mut self.player {
                    player.step(cmd == Cmd::NextFrame);
                } else {
                    self.turn_page(ctx, cmd == Cmd::NextFrame);
                }
            }
            Cmd::FullScreen | Cmd::WindowFullScreen => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!Self::is_fullscreen(ctx))),
            Cmd::Escape if self.slideshow.is_some() => {
                self.stop_slideshow();
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
                self.notice(tr!("Slideshow stopped".into(), "Слайд-шоу остановлено".into()));
            }
            Cmd::Escape if Self::is_fullscreen(ctx) => ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false)),
            // Closes, when chosen; otherwise back to the gallery, as with
            // G, where Esc closes.
            Cmd::Escape if self.esc_closes => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Escape => self.enter_gallery(ctx),
            Cmd::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Delete => {
                let files: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
                if self.deleting.is_none() && !files.is_empty() {
                    if self.confirm_deletion {
                        self.confirm_delete = Some(files);
                        self.delete_folders = 0;
                    } else {
                        self.delete(ctx, files);
                    }
                }
            }
            Cmd::Undo => self.undo(ctx),
            Cmd::Crop => self.start_crop(),
            Cmd::Annotate => self.start_annotate(ctx),
            // Only while marking (`run_in_annotate`).
            Cmd::MarkTool(_) | Cmd::MarkColour(_) | Cmd::MarkSizeStep(_) | Cmd::MarkList => {}
            Cmd::Save => self.save(ctx, frame, false),
            Cmd::SaveAs => self.save(ctx, frame, true),
            Cmd::SaveWithOptions => self.ask_save_options(),
            Cmd::RemoveMetadata => self.ask_remove_metadata(ctx),
            Cmd::ChangeDates => self.ask_change_dates(ctx),
            Cmd::ConvertTo(format) => self.convert(ctx, format),
            Cmd::SavePdf => self.save_pdf(ctx, frame, false),
            Cmd::SavePdfOfTargets => self.save_pdf(ctx, frame, true),
            Cmd::StopPdf => self.stop_pdf(),
            Cmd::Edit => self.open_in_editor(ctx, None),
            Cmd::EditWith(k) => {
                if let Some(editor) = self.menu_editors.get(k).cloned() {
                    self.open_in_editor(ctx, Some(editor));
                }
            }
            Cmd::EditWithOther | Cmd::ChooseEditor => {
                let picked = rfd::FileDialog::new()
                    .set_title(tr!("Choose an editor", "Выбор редактора"))
                    .add_filter(tr!("Programs", "Программы"), &["exe"])
                    .set_parent(frame)
                    .pick_file();
                if let Some(program) = picked {
                    let editor = Editor::program(&program);
                    if cmd == Cmd::ChooseEditor {
                        self.editor = Some(editor);
                    } else {
                        self.open_in_editor(ctx, Some(editor));
                    }
                }
            }
            Cmd::Rename => {
                let paths: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
                if paths.len() > 1 {
                    // The folder's name, as a start.
                    // (A drive's root has none.)
                    let base = paths[0].parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    self.batch_rename = Some(BatchRename::new(paths, 0, base));
                } else if let Some(path) = paths.into_iter().next() {
                    let name = file_name(&path);
                    self.rename = Some(Rename { path, name, error: None, focus: true, select: true });
                }
            }
            Cmd::Copy if self.targets().iter().any(|f| crate::archive::inside(f)) => self.copy_pages(ctx),
            Cmd::Copy => {
                let files = self.targets();
                let n = files.len();
                let result = match &files[..] {
                    [] => return,
                    [one] => win::copy_file(one),
                    _ => win::copy_files(&files),
                };
                let text = match result {
                    Ok(()) if n == 1 => tr!("Copied to the clipboard".into(), "Скопировано в буфер обмена".into()),
                    Ok(()) => tr!(format!("Files copied to the clipboard: {n}"), format!("Скопировано в буфер обмена файлов: {n}")),
                    Err(e) => tr!(format!("Cannot copy: {e}"), format!("Не удалось скопировать: {e}")),
                };
                self.notice(text);
            }
            Cmd::Open => self.pick_file(ctx, frame),
            Cmd::ShowInExplorer => {
                if let Some(path) = &self.current {
                    // An image in an archive: the archive.
                    let path = crate::archive::split(path).map_or_else(|| path.clone(), |(archive, _)| archive);
                    win::show_in_explorer(&path);
                }
            }
            Cmd::Refresh => {
                // The filter's properties read again.
                self.props.clear();
                if let Some(path) = &self.current {
                    // Decoded again; the old picture stays until then.
                    self.cache.remove(path);
                    self.detail.forget(std::slice::from_ref(path));
                }
                let dir = match &self.current {
                    Some(path) if !self.mixed() => path.parent().map(Path::to_path_buf),
                    _ => self.dir.clone(),
                };
                if let Some(dir) = dir {
                    self.start_scan(ctx, dir, self.deep, self.current.clone());
                }
            }
            Cmd::ToggleMenuBar => self.show_menu_bar = !self.show_menu_bar,
            Cmd::ToggleToolbar => self.show_toolbar = !self.show_toolbar,
            Cmd::ToggleStatusBar => self.show_status_bar = !self.show_status_bar,
            Cmd::Info => self.show_info = !self.show_info,
            Cmd::SortBy(key) => self.sort_by(ctx, Order { key, ..self.order() }),
            Cmd::SortDescending => self.sort_by(ctx, Order { descending: !self.order().descending, ..self.order() }),
            Cmd::LinearMips => {
                self.linear_mips = !self.linear_mips;
                crate::loader::set_linear_mips(self.linear_mips);
                self.decode_again();
                self.notice(if self.linear_mips {
                    tr!("Reduced in linear light".into(), "Уменьшение в линейном свете".into())
                } else {
                    tr!("Reduced from the stored values".into(), "Уменьшение по хранимым значениям".into())
                });
            }
            Cmd::ColourMode(mode) => {
                self.colour_mode = mode;
                crate::colour::set_mode(mode);
                // Chosen again: the user may have given the monitor another
                // profile in Windows meanwhile.
                crate::colour::reread_monitor();
                self.decode_again();
                if let Some(gallery) = &mut self.gallery {
                    gallery.forget(&self.files);
                }
            }
            Cmd::Navigator => {
                self.navigator = !self.navigator;
                self.nav_active = Instant::now();
            }
            Cmd::NavigatorHides => {
                self.navigator_hides = !self.navigator_hides;
                self.nav_active = Instant::now();
            }
            Cmd::NavigatorCorner(corner) => {
                self.navigator_corner = corner;
                self.nav_active = Instant::now();
            }
            Cmd::KeepZoom => {
                self.view.keep = !self.view.keep;
                self.notice(if self.view.keep {
                    tr!("The next images keep the zoom and position".into(), "Следующие изображения сохранят масштаб и положение".into())
                } else {
                    tr!("The next images open in the zoom mode".into(), "Следующие изображения откроются в режиме масштаба".into())
                });
            }
            // The gallery's folders and choice.
            Cmd::Back | Cmd::Forward | Cmd::Up | Cmd::SelectTo(_) | Cmd::SelectAll => {}
            Cmd::Favorite => self.toggle_favorite(ctx),
            Cmd::Rate(stars) => self.rate(ctx, stars),
            Cmd::Favorites => {
                self.open_folder(ctx, PathBuf::from(favorites::DIR), self.deep);
                if !self.gallery_open {
                    self.enter_gallery(ctx);
                }
            }
            Cmd::QuickAccess => {
                self.open_folder(ctx, PathBuf::from(favorites::PINNED_DIR), self.deep);
                if !self.gallery_open {
                    self.enter_gallery(ctx);
                }
            }
            Cmd::MoveTo(n) => self.transfer(ctx, n, false),
            Cmd::CopyTo(n) => self.transfer(ctx, n, true),
            Cmd::MoveToListed(k) | Cmd::CopyToListed(k) => {
                if let Some(to) = self.menu_folders.get(k).cloned() {
                    self.transfer_to(ctx, to, cmd == Cmd::CopyToListed(k), None);
                }
            }
            Cmd::MoveToNew | Cmd::CopyToNew => self.ask_new_folder(Some(cmd == Cmd::CopyToNew)),
            Cmd::NewFolder => self.ask_new_folder(None),
            Cmd::MoveToOther | Cmd::CopyToOther => self.transfer_to_picked(ctx, frame, cmd == Cmd::CopyToOther),
            Cmd::CopyFavorites => {
                let files = self.favorite_files();
                let n = files.len();
                let text = match win::copy_files(&files) {
                    _ if n == 0 => tr!("No favorites".into(), "Избранное пусто".into()),
                    Ok(()) => tr!(format!("Files copied to the clipboard: {n}"), format!("Скопировано в буфер обмена файлов: {n}")),
                    Err(e) => tr!(format!("Cannot copy: {e}"), format!("Не удалось скопировать: {e}")),
                };
                self.notice(text);
            }
            Cmd::CopyFavoritesTo => self.copy_favorites_to(ctx, frame),
            Cmd::ClearFavorites => self.confirm_clear_favorites = self.favorites.len() > 0,
            Cmd::UnpinAll => self.confirm_unpin_all = self.pinned.len() > 0,
            Cmd::GoToFolder => self.go_to_folder(ctx),
            Cmd::About => {
                self.dialog = Some(Dialog::About);
                self.dialog_fresh = true;
            }
            Cmd::Settings | Cmd::Shortcuts => {
                if cmd == Cmd::Shortcuts {
                    self.settings_page = crate::ui::settings::Page::Keys;
                }
                self.dialog = Some(Dialog::Settings);
                self.dialog_fresh = true;
                self.assoc_message = None;
            }
        }
    }

    /// Carry out `cmd` the gallery's way; false for the commands that work
    /// as in the viewer.
    fn run_in_gallery(&mut self, ctx: &egui::Context, cmd: Cmd) -> bool {
        if self.gallery.is_none() {
            return false;
        }
        // Folders chosen: Delete and F2 act on them and the images chosen
        // with them, Esc chooses nothing; with no image chosen, the other
        // commands of the files have none.
        if self.selection.has_folders() {
            match cmd {
                Cmd::Delete => {
                    self.ask_delete_chosen();
                    return true;
                }
                Cmd::Rename => {
                    self.ask_rename_chosen();
                    return true;
                }
                Cmd::Escape => {
                    self.selection.clear();
                    return true;
                }
                _ if self.selection.is_empty() && acts_on_files(cmd) => return true,
                _ => {}
            }
        }
        // A sub-folder's cell has the cursor: Enter opens it, Esc returns
        // to the current image, and the commands of the files have no file.
        if let Some(dir) = self.focused_folder() {
            match cmd {
                Cmd::OpenFolder => {
                    self.open_subfolder(ctx, dir);
                    return true;
                }
                // Along the cells, as the arrows go.
                Cmd::Next | Cmd::Prev => {
                    if let Some(layout) = self.gallery.as_ref().map(|g| &g.layout)
                        && let Some(k) = self.folder_focus
                    {
                        let target = layout.step(Cell::Folder(k), cmd == Cmd::Next);
                        self.move_to(target);
                    }
                    return true;
                }
                Cmd::Escape => {
                    self.folder_focus = None;
                    if let Some(gallery) = &mut self.gallery {
                        gallery.scroll = Some(Scroll::Visible);
                    }
                    return true;
                }
                Cmd::ShowInExplorer => {
                    win::show_in_explorer(&dir);
                    return true;
                }
                Cmd::Delete => {
                    self.ask_delete_folder(dir);
                    return true;
                }
                Cmd::Rename => {
                    self.ask_rename_folder(dir);
                    return true;
                }
                Cmd::SelectTo(_) => return true,
                _ if acts_on_files(cmd) => return true,
                Cmd::FullScreen | Cmd::SelectAll => self.folder_focus = None,
                _ => {}
            }
        }
        // Moving alone chooses nothing; with Shift, the images on the way.
        let to = match cmd {
            Cmd::Arrow(arrow) => Some(Move::Arrow(arrow)),
            Cmd::PageUp => Some(Move::PageUp),
            Cmd::PageDown => Some(Move::PageDown),
            Cmd::First => Some(Move::First),
            Cmd::Last => Some(Move::Last),
            _ => None,
        };
        if let Some(to) = to {
            if let Some(target) = self.grid_target(to) {
                self.selection.clear();
                self.move_to(target);
            }
            return true;
        }
        match cmd {
            // Among the images only.
            Cmd::SelectTo(to) => {
                if let Some(Cell::Image(i)) = self.grid_target(to) {
                    self.select_to(i);
                }
            }
            Cmd::SelectAll => self.select_all(),
            // First what is chosen, then the duplicates (or their search),
            // then the program.
            Cmd::Escape if !self.selection.is_empty() => self.selection.clear(),
            Cmd::Escape if self.dups.is_some() => self.leave_dups(),
            Cmd::Back => {
                let here = self.here();
                if let Some(place) = self.history.back(here) {
                    self.return_to(ctx, place);
                }
            }
            Cmd::Forward => {
                let here = self.here();
                if let Some(place) = self.history.forward(here) {
                    self.return_to(ctx, place);
                }
            }
            Cmd::Up => self.go_up(ctx),
            Cmd::ZoomIn | Cmd::ZoomOut => {
                self.step_thumb_size(cmd == Cmd::ZoomIn, None);
                if let Some(gallery) = &mut self.gallery {
                    gallery.scroll = Some(Scroll::Visible);
                }
            }
            // Nothing to zoom, turn or save.
            Cmd::Actual
            | Cmd::Fit
            | Cmd::Fill
            | Cmd::Cover
            | Cmd::RotateLeft
            | Cmd::RotateRight
            | Cmd::FlipHorizontal
            | Cmd::FlipVertical
            | Cmd::Crop
            | Cmd::Save
            | Cmd::SaveAs => {}
            Cmd::SaveWithOptions => self.ask_batch_save(),
            Cmd::Gallery => self.leave_gallery(),
            // F shows the image in full screen; Ctrl+Shift+F
            // (`WindowFullScreen`) turns the gallery's window, as in the viewer.
            Cmd::FullScreen => {
                if self.current.is_some() {
                    self.leave_gallery();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
                }
            }
            Cmd::Escape if !Self::is_fullscreen(ctx) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            Cmd::Refresh => {
                // The thumbnails and the tree too; the folder is read again
                // as in the viewer.
                if let Some(gallery) = &mut self.gallery {
                    gallery.forget(&self.files);
                    gallery.tree.refresh();
                }
                self.check_pinned(ctx);
                return false;
            }
            _ => return false,
        }
        true
    }

    /// The cell `to` leads to from the one with the cursor (a sub-folder's
    /// or the current image's) in the gallery's grid, as it was drawn.
    fn grid_target(&self, to: Move) -> Option<Cell> {
        let layout = &self.gallery.as_ref()?.layout;
        let page = self.gallery.as_ref()?.page_rows as isize;
        let here = self.folder_focus.map(Cell::Folder).or(self.index.map(Cell::Image));
        match (to, here) {
            (Move::First, _) => layout.first(),
            (Move::Last, _) => layout.last(),
            (_, None) => layout.first(),
            (Move::Arrow(Arrow::Left), Some(c)) => Some(layout.step(c, false)),
            (Move::Arrow(Arrow::Right), Some(c)) => Some(layout.step(c, true)),
            (Move::Arrow(Arrow::Up), Some(c)) => Some(layout.move_rows(c, -1)),
            (Move::Arrow(Arrow::Down), Some(c)) => Some(layout.move_rows(c, 1)),
            (Move::PageUp, Some(c)) => Some(layout.move_rows(c, -page)),
            (Move::PageDown, Some(c)) => Some(layout.move_rows(c, page)),
        }
    }

    /// Put the gallery's cursor on `c`: a sub-folder's cell, or an image,
    /// which becomes current; the grid follows it.
    fn move_to(&mut self, c: Cell) {
        match c {
            // Not while they are folded: the layout of the last frame may
            // still have them.
            Cell::Folder(k) if k < self.folders.len() && !self.folders_folded => self.folder_focus = Some(k),
            Cell::Folder(_) => return,
            Cell::Image(i) => {
                self.folder_focus = None;
                self.go(i);
            }
        }
        if let Some(gallery) = &mut self.gallery {
            gallery.scroll = Some(Scroll::Visible);
        }
    }

    /// Mark the current image as a favourite, or unmark it; among the
    /// favourites it then leaves the list, the next one taking its place.
    /// Several chosen in the gallery are all marked, or all unmarked when
    /// they all are.
    fn toggle_favorite(&mut self, ctx: &egui::Context) {
        let targets = self.targets();
        if targets.len() > 1 {
            self.toggle_favorites(ctx, &targets);
            return;
        }
        let Some(path) = targets.into_iter().next() else { return };
        let text = match self.favorites.toggle(&path) {
            Ok(true) => tr!("Added to the favorites".into(), "Добавлено в избранное".into()),
            Ok(false) => {
                if self.in_favorites() {
                    if self.scan.is_some() {
                        // The listing under way has it still.
                        self.relist(ctx);
                    }
                    self.unlist(&path);
                }
                tr!("Removed from the favorites".into(), "Убрано из избранного".into())
            }
            Err(e) => e,
        };
        self.notice(text);
    }

    /// Give the current image, or those chosen, a rating of `stars` (0:
    /// none), written on a thread (`rating::write`).
    fn rate(&mut self, ctx: &egui::Context, stars: u8) {
        let jobs: Vec<(PathBuf, u8)> = self.targets().into_iter().filter(|p| p.is_file()).map(|p| (p, stars)).collect();
        self.write_ratings(ctx, jobs, false);
    }

    /// Write each file's rating of `jobs` on a thread, one after another;
    /// `undo`: they are the ratings before, given back by Ctrl+Z.
    fn write_ratings(&mut self, ctx: &egui::Context, jobs: Vec<(PathBuf, u8)>, undo: bool) {
        if jobs.is_empty() {
            return;
        }
        if self.rating.is_some() || self.saving.is_some() || self.dating.is_some() {
            self.notice(tr!("Still writing…".into(), "Запись ещё идёт…".into()));
            return;
        }
        // The watcher would take the writes for another program's.
        self.changed_here(jobs.iter().map(|(p, _)| p.clone()));
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("rating".into()).spawn(move || {
            let _com = win::com_init();
            let done = jobs
                .into_iter()
                .map(|(path, stars)| {
                    let result = crate::rating::write(&path, stars);
                    (path, stars, result)
                })
                .collect();
            let _ = tx.send(done);
            ctx.request_repaint();
        });
        if spawned.is_ok() {
            self.rating = Some(Rating { rx, undo });
        }
    }

    /// The rating of `path` in stars, if it has been read: for the
    /// thumbnails' badge, the filter, or the information panel.
    pub fn known_rating(&self, path: &Path) -> Option<u8> {
        if let Some(exif) = self.props.get(path).and_then(|p| p.exif) {
            return Some(exif.rating.min(5) as u8);
        }
        let info = self.info.as_ref().filter(|i| i.path == path)?.info.as_ref()?;
        Some(info.exif.rating.unwrap_or(0).min(5) as u8)
    }

    /// The rating the current image has, or all those chosen share, for
    /// the menus to tick.
    pub fn shared_rating(&self) -> Option<u8> {
        let ratings: Option<Vec<u8>> = self.targets().iter().map(|p| self.known_rating(p)).collect();
        let ratings = ratings?;
        let first = *ratings.first()?;
        ratings.iter().all(|&r| r == first).then_some(first)
    }

    /// The ratings written: what is known of them brought up to date, a
    /// step for Ctrl+Z, and a notice.
    fn poll_rating(&mut self) {
        let Some(rating) = &self.rating else { return };
        let done = match rating.rx.try_recv() {
            Ok(done) => done,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Vec::new(),
        };
        let undo = rating.undo;
        self.rating = None;
        if done.is_empty() {
            return;
        }
        let rated: Vec<PathBuf> = done.iter().filter(|(_, _, r)| r.is_ok()).map(|(p, ..)| p.clone()).collect();
        self.changed_here(rated.iter().cloned());
        folder::forget_taken(&rated);
        for (path, stars, _) in done.iter().filter(|(_, _, r)| r.is_ok()) {
            if let Some(props) = self.props.get_mut(path) {
                if let Some(exif) = &mut props.exif {
                    exif.rating = *stars as u32;
                }
                // The file's size may have changed.
                props.stat = None;
            }
            if let Some(slot) = self.info.as_mut().filter(|i| i.path == *path)
                && let Some(info) = &mut slot.info
            {
                Arc::make_mut(info).exif.rating = Some(*stars as u32);
            }
        }
        if !rated.is_empty() && Query::parse(&self.name_filter).needs().exif {
            self.apply_filter(false);
        } else {
            self.want_props();
        }
        if !undo {
            let before: Vec<(PathBuf, u8)> =
                done.iter().filter_map(|(p, _, r)| r.as_ref().ok().map(|&old| (p.clone(), old))).collect();
            if !before.is_empty() {
                self.push_undo(Undo::Rating(before));
            }
        }
        let n = rated.len();
        let stars = done.first().map_or(0, |(_, s, _)| *s);
        let failed = done.iter().find_map(|(p, _, r)| r.as_ref().err().map(|e| (p, e)));
        let text = if let Some((path, error)) = failed {
            let why = match error {
                crate::rating::Error::Refused => {
                    let ext = path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
                    tr!(format!("{ext} files cannot keep a rating"), format!("Файлы {ext} не хранят рейтинг"))
                }
                crate::rating::Error::Failed(e) => {
                    let name = file_name(path);
                    tr!(format!("Cannot rate {name}: {e}"), format!("Не удалось поставить рейтинг {name}: {e}"))
                }
            };
            if n > 0 { tr!(format!("Rated: {n}. {why}"), format!("Рейтинг поставлен файлам: {n}. {why}")) } else { why }
        } else if undo {
            tr!("Rating undone".into(), "Изменение рейтинга отменено".into())
        } else if n == 1 && stars == 0 {
            tr!(format!("Rating removed: {}", file_name(&rated[0])), format!("Рейтинг снят: {}", file_name(&rated[0])))
        } else if n == 1 {
            let s = crate::format::stars(stars as u32);
            tr!(format!("Rating {s}: {}", file_name(&rated[0])), format!("Рейтинг {s}: {}", file_name(&rated[0])))
        } else if stars == 0 {
            tr!(format!("Ratings removed: {n}"), format!("Рейтинг снят у файлов: {n}"))
        } else {
            let s = crate::format::stars(stars as u32);
            tr!(format!("Rated {s}: {n}"), format!("Рейтинг {s} у файлов: {n}"))
        };
        self.notice(text);
    }

    fn toggle_favorites(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        let n = paths.len();
        let text = if paths.iter().all(|p| self.favorites.contains(p)) {
            match self.favorites.remove_if(|p| paths.iter().any(|t| folder::same_path(p, t))) {
                Ok(_) => {
                    if self.in_favorites() {
                        if self.scan.is_some() {
                            self.relist(ctx);
                        }
                        for path in paths {
                            self.unlist(path);
                        }
                    }
                    tr!(format!("Removed from the favorites: {n}"), format!("Убрано из избранного: {n}"))
                }
                Err(e) => e,
            }
        } else {
            match self.favorites.add_all(paths) {
                Ok(added) => tr!(format!("Added to the favorites: {added}"), format!("Добавлено в избранное: {added}")),
                Err(e) => e,
            }
        };
        self.notice(text);
    }

    /// The favourites that are there: as listed while they are, otherwise
    /// in the order they were marked.
    fn favorite_files(&self) -> Vec<PathBuf> {
        if self.in_favorites() && self.scan.is_none() {
            return self.files.clone();
        }
        self.favorites.paths().into_iter().filter(|p| p.is_file()).collect()
    }

    /// Copy the favourites to a folder the user picks; the shell shows the
    /// progress and asks about files of the same name.
    fn copy_favorites_to(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.copying.is_some() {
            return;
        }
        let files = self.favorite_files();
        if files.is_empty() {
            self.notice(tr!("No favorites".into(), "Избранное пусто".into()));
            return;
        }
        let picked = rfd::FileDialog::new()
            .set_title(tr!("Copy the favorites to", "Копировать избранное в папку"))
            .set_parent(frame)
            .pick_folder();
        let Some(to) = picked else { return };
        self.copy_files_to(ctx, files, to, None, None);
    }

    /// Copy `files` into `to` by the shell on a thread; `fresh`: the
    /// copies that would be new there, for Ctrl+Z (None for the
    /// favourites). `poll_copy` takes the outcome.
    fn copy_files_to(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, to: PathBuf, fresh: Option<Vec<PathBuf>>, created: Option<PathBuf>) {
        let (tx, done) = mpsc::channel();
        let (ctx, owner, dest, count) = (ctx.clone(), self.hwnd, to.clone(), files.len());
        std::thread::spawn(move || {
            let _ = tx.send(win::copy_to(&files, &dest, owner));
            ctx.request_repaint();
        });
        self.copying = Some(Copying { done, to, count, fresh, created });
    }

    /// Move the current image, or those chosen, into the pinned folder with
    /// the key `n` (Alt+n), or with `copy` copy them there (Shift+Alt+n).
    fn transfer(&mut self, ctx: &egui::Context, n: u8, copy: bool) {
        let Some(to) = self.pinned.with_key(n) else {
            self.notice(tr!(
                format!("No folder has Alt+{n}: give a pinned folder the key in its context menu"),
                format!("Клавиша Alt+{n} не назначена: назначьте её закреплённой папке в её контекстном меню")
            ));
            return;
        };
        self.transfer_to(ctx, to, copy, None);
    }

    /// Move the current image, or those chosen, into the folder `to`, or
    /// with `copy` copy them there; `created`: the folder was made for
    /// them, and Ctrl+Z removes it again if it is empty then. The next
    /// image takes the place of one moved. False when nothing is done.
    fn transfer_to(&mut self, ctx: &egui::Context, to: PathBuf, copy: bool, created: Option<PathBuf>) -> bool {
        let name = folder_label(&to);
        if !to.is_dir() {
            self.notice(tr!(format!("Folder not found: {name}"), format!("Папка не найдена: {name}")));
            return false;
        }
        if self.moving.is_some() || self.copying.is_some() {
            self.notice(tr!("Still moving or copying…".into(), "Перемещение или копирование ещё идёт…".into()));
            return false;
        }
        if self.still_saving() {
            return false;
        }
        let files: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
        if files.is_empty() {
            return false;
        }
        // Already there: nothing to do.
        if files.iter().all(|f| f.parent().is_some_and(|p| folder::same_path(p, &to))) {
            self.notice(tr!(format!("Already in {name}"), format!("Уже в папке {name}")));
            return false;
        }
        let files: Vec<PathBuf> = files.into_iter().filter(|f| f.parent().is_none_or(|p| !folder::same_path(p, &to))).collect();
        let pairs = crate::rename::into_folder(&files, &to);
        if copy {
            // The shell asks about the names taken; the copies that are
            // new can be undone.
            let fresh: Vec<PathBuf> = pairs.iter().filter(|(_, new)| !new.exists()).map(|(_, new)| new.clone()).collect();
            self.copy_files_to(ctx, files, to, Some(fresh), created);
        } else {
            if let Err(e) = crate::rename::check(&pairs) {
                self.notice(tr!(format!("Cannot move: {e}"), format!("Не удалось переместить: {e}")));
                return false;
            }
            self.move_pairs(ctx, pairs, true, created);
        }
        true
    }

    /// The folder of the current image, or of the first chosen (none in
    /// an archive): where a new folder is made, what the Move to Folder
    /// menu lists around.
    fn transfer_base(&self) -> Option<PathBuf> {
        if self.in_archive() {
            return None;
        }
        self.targets().first().and_then(|f| f.parent()).map(Path::to_path_buf)
    }

    /// The Move to Folder menu offers folders around the image's folder
    /// and a new folder there: not among the favourites, whose images come
    /// from anywhere, so that their folders say nothing of where they go.
    pub fn transfer_nearby(&self) -> bool {
        !self.in_favorites()
    }

    /// The folders the Move to Folder menu offers besides the pinned ones:
    /// the parent of the image's folder, if any, and its sub-folders (those
    /// listed, or read now and kept until the next listing); none among the
    /// favourites.
    pub fn transfer_folders(&mut self) -> (Option<PathBuf>, Vec<PathBuf>) {
        if !self.transfer_nearby() {
            return (None, Vec::new());
        }
        let Some(base) = self.transfer_base() else { return (None, Vec::new()) };
        let parent = base.parent().map(Path::to_path_buf);
        let listed = !self.deep && !self.archive && self.dir.as_deref().is_some_and(|d| folder::same_path(d, &base));
        if listed {
            return (parent, self.listed_folders.clone());
        }
        if !self.sibling_folders.as_ref().is_some_and(|(dir, _)| folder::same_path(dir, &base)) {
            let subfolders = folder::subfolders(&base, self.order());
            self.sibling_folders = Some((base, subfolders));
        }
        (parent, self.sibling_folders.as_ref().map(|(_, f)| f.clone()).unwrap_or_default())
    }

    /// Ask for the name of a folder to make: in the folder shown (`transfer`
    /// None; not the favourites, Quick Access or an archive), or beside the
    /// current image, or the chosen ones, to move them into (Alt+N,
    /// `Some(false)`) or copy them into (Shift+Alt+N, `Some(true)`; not
    /// among the favourites): "New folder", numbered past one there.
    pub fn ask_new_folder(&mut self, transfer: Option<bool>) {
        let parent = match transfer {
            Some(_) if !self.transfer_nearby() => None,
            Some(_) => self.transfer_base(),
            None => self.dir.clone().filter(|d| !favorites::is_virtual(d) && !self.archive),
        };
        let Some(parent) = parent else { return };
        if transfer.is_some() && (self.moving.is_some() || self.copying.is_some()) {
            self.notice(tr!("Still moving or copying…".into(), "Перемещение или копирование ещё идёт…".into()));
            return;
        }
        let base = tr!("New folder", "Новая папка");
        let mut name = base.to_string();
        let mut n = 2;
        while parent.join(&name).exists() {
            name = format!("{base} ({n})");
            n += 1;
        }
        self.new_folder = Some(NewFolder { parent, name, transfer, error: None, focus: true, select: true });
    }

    /// Make the folder `name` in `parent`, and with `transfer` move the
    /// current image, or those chosen, into it (`Some(false)`) or copy them
    /// (`Some(true)`); made alone in the folder shown, its cell gets the
    /// cursor. Why not, if it cannot be made.
    pub fn make_folder(&mut self, ctx: &egui::Context, parent: &Path, name: &str, transfer: Option<bool>) -> Result<(), String> {
        folder::check_name(name).map_err(str::to_string)?;
        let dir = parent.join(name);
        if dir.exists() {
            return Err(tr!("A file or folder with this name already exists", "Файл или папка с таким именем уже существует").into());
        }
        std::fs::create_dir(&dir).map_err(|e| e.to_string())?;
        self.changed_here([dir.clone()]);
        self.sibling_folders = None;
        match transfer {
            Some(copy) => {
                if !self.transfer_to(ctx, dir.clone(), copy, Some(dir.clone())) {
                    // Refused (a name taken among the files): no folder for nothing.
                    let _ = std::fs::remove_dir(&dir);
                }
            }
            None => {
                self.notice(tr!(format!("Folder made: {name}"), format!("Папка создана: {name}")));
                if self.lists_folder(parent) {
                    self.list_again(ctx);
                    // Its cell has the cursor once listed.
                    if folder::same_path(parent, self.dir.as_deref().unwrap_or(parent)) {
                        self.refocus = Some(dir);
                    }
                }
            }
        }
        Ok(())
    }

    /// Move the current image, or those chosen, into a folder picked in a
    /// dialog, or with `copy` copy them there.
    fn transfer_to_picked(&mut self, ctx: &egui::Context, frame: &eframe::Frame, copy: bool) {
        let Some(base) = self.transfer_base() else { return };
        let title = if copy { tr!("Copy to folder", "Копировать в папку") } else { tr!("Move to folder", "Переместить в папку") };
        let picked = rfd::FileDialog::new().set_title(title).set_directory(&base).set_parent(frame).pick_folder();
        if let Some(to) = picked {
            self.transfer_to(ctx, to, copy, None);
        }
    }

    /// Remove the folder `dir` if it holds nothing (made for a move or a
    /// copy that is undone), and list the folder again, since its cell is
    /// gone.
    fn remove_if_empty(&mut self, ctx: &egui::Context, dir: &Path) {
        let empty = std::fs::read_dir(dir).is_ok_and(|mut entries| entries.next().is_none());
        if empty && std::fs::remove_dir(dir).is_ok() {
            self.sibling_folders = None;
            if let Some(parent) = dir.parent()
                && self.lists_folder(parent)
            {
                self.list_again(ctx);
            }
        }
    }

    /// Move each file of `pairs` to its new path: at once by renaming, so
    /// that the next image takes its place now, or by the shell on a
    /// thread when the folder is on another drive (`poll_move` then);
    /// `undoable`: remembered for Ctrl+Z, with `created`, the folder made
    /// for them.
    fn move_pairs(&mut self, ctx: &egui::Context, pairs: Vec<(PathBuf, PathBuf)>, undoable: bool, created: Option<PathBuf>) {
        match crate::rename::move_all(&pairs) {
            Ok(()) => self.files_moved(ctx, pairs, undoable, created),
            Err(crate::rename::MoveError::OtherDrive) => {
                let files: Vec<PathBuf> = pairs.iter().map(|(old, _)| old.clone()).collect();
                let Some(to) = pairs.first().and_then(|(_, new)| new.parent()).map(Path::to_path_buf) else { return };
                let (tx, done) = mpsc::channel();
                let (ctx, owner) = (ctx.clone(), self.hwnd);
                std::thread::spawn(move || {
                    let _ = tx.send(win::move_to(&files, &to, owner));
                    ctx.request_repaint();
                });
                self.moving = Some(Moving { done, pairs, undoable, created, remove_empty: None });
            }
            Err(crate::rename::MoveError::Other(e)) => self.notice(e),
        }
    }

    /// The files of `pairs` are now at their new paths: what the listing
    /// still holds stays, with its texture and thumbnail, the rest leave
    /// it (the next image taking the current one's place).
    fn files_moved(&mut self, ctx: &egui::Context, pairs: Vec<(PathBuf, PathBuf)>, undoable: bool, created: Option<PathBuf>) {
        self.moved(&pairs);
        let mut stays = false;
        for (_, new) in &pairs {
            if self.lists(new) {
                stays = true;
            } else {
                self.unlist(new);
            }
        }
        // The cells of the folders they left and entered show other
        // images now; a folder made for them gets a cell.
        self.sibling_folders = None;
        if let Some(gallery) = &mut self.gallery {
            let dirs: Vec<PathBuf> =
                pairs.iter().flat_map(|(old, new)| [old.parent(), new.parent()]).flatten().map(Path::to_path_buf).collect();
            gallery.forget_previews_of(&dirs);
        }
        let made = created.as_deref().and_then(Path::parent).is_some_and(|p| self.lists_folder(p));
        // Still listed: their place in the order may have changed. A
        // listing begun before the move would bring the others back.
        if stays || made || self.scan.is_some() {
            self.list_again(ctx);
        }
        let n = pairs.len();
        let text = match pairs.first().and_then(|(_, new)| new.parent()).map(folder_label) {
            Some(to) if undoable && n == 1 => tr!(format!("Moved to {to}: {}", file_name(&pairs[0].1)), format!("Перемещено в {to}: {}", file_name(&pairs[0].1))),
            Some(to) if undoable => tr!(format!("Moved to {to}: {n}"), format!("Перемещено в {to}: {n}")),
            _ => tr!("Move undone".into(), "Перемещение отменено".into()),
        };
        self.notice(text);
        if undoable {
            self.push_undo(Undo::Move { pairs, created });
        }
    }

    /// Whether the listing on screen holds `path`, were it there: in its
    /// folder, under it with the sub-folders, or among the favourites.
    fn lists(&self, path: &Path) -> bool {
        if self.in_favorites() {
            return self.favorites.contains(path);
        }
        path.parent().is_some_and(|p| self.lists_folder(p))
    }

    /// Whether the images of `folder` are in the listing on screen: it is
    /// `dir`, or under it with the sub-folders.
    fn lists_folder(&self, folder: &Path) -> bool {
        let Some(dir) = self.dir.as_deref() else { return false };
        if favorites::is_virtual(dir) || self.archive {
            return false;
        }
        folder::same_path(folder, dir) || (self.deep && folder.ancestors().skip(1).any(|a| folder::same_path(a, dir)))
    }

    /// The shell has moved the files (see `move_pairs`).
    fn poll_move(&mut self, ctx: &egui::Context) {
        let Some(moving) = &self.moving else { return };
        let Ok(result) = moving.done.try_recv() else { return };
        let Some(Moving { pairs, undoable, created, remove_empty, .. }) = self.moving.take() else { return };
        // The shell may have moved some and not others.
        let (done, left): (Vec<_>, Vec<_>) = pairs.into_iter().partition(|(old, new)| !old.exists() && new.exists());
        match result {
            Err(e) if e == "cancelled" => self.notice(tr!("Moving cancelled".into(), "Перемещение отменено".into())),
            Err(e) => self.notice(tr!(format!("Cannot move: {e}"), format!("Не удалось переместить: {e}"))),
            Ok(()) if !left.is_empty() => {
                let n = left.len();
                self.notice(tr!(format!("Not moved: {n}"), format!("Не перемещено: {n}")));
            }
            Ok(()) => {}
        }
        if !done.is_empty() {
            self.files_moved(ctx, done, undoable, created);
        }
        if let Some(dir) = remove_empty {
            self.remove_if_empty(ctx, &dir);
        }
    }

    /// What `path` is rendered as for the clipboard, the wallpaper and
    /// printing: the image on screen as it is shown, turned and mirrored in
    /// the viewer, cropped while cropping; any other as it is.
    fn as_shown(&self, path: PathBuf) -> edit::Job {
        // The view's turn counts only for the image it shows.
        let shown = self.editable().filter(|(p, _)| *p == path);
        let (turns, flip) = if shown.is_some() { (self.view.turns, self.view.flip) } else { (0, false) };
        let (size, crop) = match (&shown, &self.crop) {
            (Some((_, picture)), Some(c)) => {
                let turned = self.view.rotated(picture.size());
                let crop = (!crate::crop::is_whole(c.rect, turned)).then(|| crate::crop::pixels(c.rect, turned));
                ([picture.meta.width, picture.meta.height], crop)
            }
            (Some((_, picture)), None) => ([picture.meta.width, picture.meta.height], None),
            _ => ([0, 0], None),
        };
        let marks = match (&shown, &self.annotating) {
            (Some(_), Some(a)) => a.marks.clone(),
            _ => Vec::new(),
        };
        let page = shown.as_ref().map_or(0, |(_, picture)| picture.meta.page);
        edit::Job { src: path, page, dst: PathBuf::new(), size, turns, flip, crop, marks, resize: None, quality: None, remove: crate::metadata::Kinds::NONE }
    }

    /// Put the images of an archive to copy (`targets`) on the clipboard as
    /// files, unpacked on a thread (a solid RAR's page may take a while),
    /// the count in the notice. Another copy meanwhile (Ctrl+C of a file,
    /// or in another program) stops it.
    fn copy_pages(&mut self, ctx: &egui::Context) {
        if self.clipboard.is_some() {
            self.notice(tr!("Still copying…".into(), "Копирование ещё идёт…".into()));
            return;
        }
        let files = self.targets();
        self.notice(tr!("Copying…".into(), "Копирование…".into()));
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let n = files.len();
            let progress = |i| {
                let _ = tx.send(Clipped::Unpacked(i, n));
                ctx.request_repaint();
            };
            let done = crate::clipboard::copy_pages(&files, progress);
            let _ = tx.send(Clipped::CopiedPages(n, done));
            ctx.request_repaint();
        });
        self.clipboard = Some(rx);
    }

    /// Put the current image on the clipboard as it is shown (`as_shown`),
    /// decoded from its file at full size, on a thread.
    fn copy_image(&mut self, ctx: &egui::Context) {
        if self.clipboard.is_some() {
            self.notice(tr!("Still copying…".into(), "Копирование ещё идёт…".into()));
            return;
        }
        // The clipboard holds one picture; several go as files (Ctrl+C).
        if self.targets().len() > 1 {
            self.notice(tr!(
                "One image at a time can be copied as a picture; Ctrl+C copies the files".into(),
                "Картинкой копируется только одно изображение; файлы копирует Ctrl+C".into()
            ));
            return;
        }
        // The file may be the old one or the new one: the view's turns
        // cannot be composed with it until it is on screen again.
        if self.still_saving() {
            return;
        }
        let Some(path) = self.current.clone().filter(|p| crate::archive::is_file(p)) else { return };
        let job = self.as_shown(path);
        self.notice(tr!("Copying the image…".into(), "Копирование изображения…".into()));
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Windows' codecs may decode it.
            let _com = win::com_init();
            let _ = tx.send(Clipped::Copied(crate::clipboard::copy_image(&job)));
            ctx.request_repaint();
        });
        self.clipboard = Some(rx);
    }

    /// Make the current image as it is shown (`as_shown`) the desktop
    /// background, on a thread.
    fn set_wallpaper(&mut self, ctx: &egui::Context) {
        if self.handing.is_some() {
            self.notice(tr!("Still busy with the last one…".into(), "Предыдущее действие ещё выполняется…".into()));
            return;
        }
        if self.still_saving() {
            return;
        }
        let Some(path) = self.current.clone().filter(|p| crate::archive::is_file(p)) else { return };
        let job = self.as_shown(path);
        self.notice(tr!("Setting the desktop background…".into(), "Установка фона рабочего стола…".into()));
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _com = win::com_init();
            let _ = tx.send(Handed::Wallpaper(crate::wallpaper::set(&job)));
            ctx.request_repaint();
        });
        self.handing = Some(rx);
    }

    /// Print the current image, or those chosen, through Windows' Print
    /// Pictures dialog; those it cannot take as they are, or the image as
    /// it is shown (`as_shown`), are rendered on a thread first.
    fn print(&mut self, ctx: &egui::Context) {
        if self.handing.is_some() {
            self.notice(tr!("Still busy with the last one…".into(), "Предыдущее действие ещё выполняется…".into()));
            return;
        }
        if self.still_saving() {
            return;
        }
        let jobs: Vec<edit::Job> =
            self.targets().into_iter().filter(|p| crate::archive::is_file(p)).map(|p| self.as_shown(p)).collect();
        if jobs.is_empty() {
            return;
        }
        if !jobs.iter().all(crate::print::plain) {
            self.notice(tr!("Preparing to print…".into(), "Подготовка к печати…".into()));
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _com = win::com_init();
            let _ = tx.send(Handed::Print(crate::print::prepare(&jobs)));
            ctx.request_repaint();
        });
        self.handing = Some(rx);
    }

    fn poll_handed(&mut self) {
        let Some(Ok(done)) = self.handing.as_ref().map(mpsc::Receiver::try_recv) else { return };
        self.handing = None;
        let error = match done {
            Handed::Wallpaper(Ok(())) => {
                self.notice(tr!("Set as the desktop background".into(), "Установлено фоном рабочего стола".into()));
                return;
            }
            Handed::Wallpaper(Err(e)) => tr!(format!("Cannot set the desktop background: {e}"), format!("Не удалось установить фон: {e}")),
            Handed::Print(Ok(files)) => {
                // The notice of the preparation is over.
                self.notice = None;
                match crate::print::show(&files) {
                    Ok(()) => return,
                    Err(e) => tr!(format!("Cannot print: {e}"), format!("Не удалось напечатать: {e}")),
                }
            }
            Handed::Print(Err(e)) => tr!(format!("Cannot print: {e}"), format!("Не удалось напечатать: {e}")),
        };
        self.notice(error);
    }

    /// Open what the clipboard holds (see `clipboard::paste`), read on a
    /// thread: a large image is saved as a PNG first.
    fn paste(&mut self, ctx: &egui::Context) {
        if self.clipboard.is_some() {
            self.notice(tr!("Still copying…".into(), "Копирование ещё идёт…".into()));
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(Clipped::Pasted(crate::clipboard::paste()));
            ctx.request_repaint();
        });
        self.clipboard = Some(rx);
    }

    fn poll_clipboard(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.clipboard else { return };
        // The pages' count as it goes, then the outcome.
        let mut unpacked = None;
        let done = loop {
            match rx.try_recv() {
                Ok(Clipped::Unpacked(i, n)) => unpacked = Some((i, n)),
                Ok(done) => break Some(done),
                Err(mpsc::TryRecvError::Empty) => break None,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.clipboard = None;
                    return;
                }
            }
        };
        if let Some((i, n)) = unpacked.filter(|_| done.is_none()) {
            self.notice(tr!(format!("Copying… {i} of {n}"), format!("Копирование… {i} из {n}")));
        }
        let Some(done) = done else { return };
        self.clipboard = None;
        let overtaken = || {
            tr!(
                "Not copied: something else was put on the clipboard meanwhile".into(),
                "Не скопировано: тем временем в буфер обмена попало другое".into()
            )
        };
        match done {
            Clipped::Unpacked(..) => {}
            Clipped::Copied(Ok(true)) => {
                self.notice(tr!("Image copied to the clipboard".into(), "Изображение скопировано в буфер обмена".into()))
            }
            Clipped::Copied(Ok(false)) | Clipped::CopiedPages(_, Ok(false)) => self.notice(overtaken()),
            Clipped::Copied(Err(e)) => {
                self.notice(tr!(format!("Cannot copy the image: {e}"), format!("Не удалось скопировать изображение: {e}")))
            }
            Clipped::CopiedPages(1, Ok(true)) => self.notice(tr!("Copied to the clipboard".into(), "Скопировано в буфер обмена".into())),
            Clipped::CopiedPages(n, Ok(true)) => {
                self.notice(tr!(format!("Files copied to the clipboard: {n}"), format!("Скопировано в буфер обмена файлов: {n}")))
            }
            Clipped::CopiedPages(_, Err(e)) => self.notice(tr!(format!("Cannot copy: {e}"), format!("Не удалось скопировать: {e}"))),
            Clipped::Pasted(Ok(path)) => self.open(ctx, path),
            Clipped::Pasted(Err(e)) => self.notice(e),
        }
    }

    fn poll_copy(&mut self, ctx: &egui::Context) {
        let Some(copying) = &self.copying else { return };
        let Ok(result) = copying.done.try_recv() else { return };
        let Some(Copying { to, count: n, fresh, created, .. }) = self.copying.take() else { return };
        let Some(fresh) = fresh else {
            let to = to.display().to_string();
            self.notice(match result {
                Ok(()) => tr!(format!("Favorites copied to {to}: {n}"), format!("Избранное скопировано в {to}: {n}")),
                Err(e) if e == "cancelled" => tr!("Copying cancelled".into(), "Копирование отменено".into()),
                Err(e) => tr!(format!("Cannot copy the favorites: {e}"), format!("Не удалось скопировать избранное: {e}")),
            });
            return;
        };
        // Into a pinned folder: the copies made that were new there can be
        // undone; copied into the folder shown, they are listed.
        let made: Vec<PathBuf> = fresh.into_iter().filter(|p| p.exists()).collect();
        self.changed_here(made.iter().cloned().chain(created.clone()));
        let name = folder_label(&to);
        self.notice(match result {
            Ok(()) if n == 1 => tr!(format!("Copied to {name}"), format!("Скопировано в {name}")),
            Ok(()) => tr!(format!("Copied to {name}: {n}"), format!("Скопировано в {name}: {n}")),
            Err(e) if e == "cancelled" => tr!("Copying cancelled".into(), "Копирование отменено".into()),
            Err(e) => tr!(format!("Cannot copy: {e}"), format!("Не удалось скопировать: {e}")),
        });
        // The cell of the folder shows other images now; a folder made
        // for them gets a cell.
        self.sibling_folders = None;
        if let Some(gallery) = &mut self.gallery {
            gallery.forget_previews_of(std::slice::from_ref(&to));
        }
        let made_folder = created.as_deref().and_then(Path::parent).is_some_and(|p| self.lists_folder(p));
        if self.lists_folder(&to) || made_folder {
            self.list_again(ctx);
        }
        if !made.is_empty() {
            self.push_undo(Undo::Copy { copies: made, created });
        }
    }

    /// Unmark every favourite (after the user's yes).
    pub fn clear_favorites(&mut self, ctx: &egui::Context) {
        if let Err(e) = self.favorites.remove_if(|_| true) {
            self.notice(e);
        }
        if self.in_favorites() {
            self.relist(ctx);
        }
    }

    /// Unpin every folder from Quick Access (after the user's yes).
    pub fn unpin_all(&mut self) {
        match self.pinned.remove_if(|_| true) {
            Ok(n) => self.notice(tr!(format!("Unpinned from Quick Access: {n}"), format!("Откреплено от панели быстрого доступа: {n}"))),
            Err(e) => self.notice(e),
        }
        self.pinned_changed();
    }

    fn pick_file(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let image_extensions: Vec<&str> =
            folder::EXTENSIONS
                .iter()
                .copied()
                .chain(crate::wic::extensions().iter().map(String::as_str))
                .chain(crate::archive::EXTENSIONS.iter().copied())
                .collect();
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr!("Open image", "Открыть изображение"))
            .add_filter(tr!("Images and comic books", "Изображения и комиксы"), &image_extensions)
            .add_filter(tr!("All files", "Все файлы"), &["*"])
            .set_parent(frame);
        let dir = match &self.dir {
            Some(d) if favorites::is_dir(d) => self.current.as_deref().and_then(Path::parent),
            d => d.as_deref(),
        };
        if let Some(dir) = dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open(ctx, path);
        }
    }

    /// Where the keys go now.
    fn key_mode(&self) -> Mode {
        if self.gallery_open {
            if self.focused_folder().is_some() { Mode::GalleryFolder } else { Mode::Gallery }
        } else if self.crop.is_some() {
            Mode::Crop
        } else if self.annotating.is_some() {
            Mode::Annotate
        } else if self.slideshow.is_some() {
            Mode::Slideshow
        } else {
            Mode::Viewer
        }
    }

    /// The image on screen if it can be turned, cropped and saved: the
    /// current one, decoded, in the viewer, not animated.
    pub fn editable(&self) -> Option<(PathBuf, Picture)> {
        let (path, picture) = self.shown.as_ref()?;
        (!self.gallery_open && self.current.as_ref() == Some(path) && !picture.meta.animated)
            .then(|| (path.clone(), picture.clone()))
    }

    /// Start cropping the image on screen (C): the frame in its middle,
    /// the image as large as the window allows.
    fn start_crop(&mut self) {
        // Not yet decoded, the image on screen is another: nothing to crop.
        if self.shown.as_ref().is_some_and(|(p, pic)| self.current.as_ref() == Some(p) && pic.meta.animated) {
            self.notice(tr!("Animated images cannot be edited".into(), "Анимированные изображения не редактируются".into()));
            return;
        }
        // Until the image saved is on screen again the view is turned as
        // before it was saved.
        if self.still_saving() {
            return;
        }
        let Some((path, picture)) = self.editable() else { return };
        let size = self.view.rotated(picture.size());
        self.crop = Some(Crop::new(path, size, self.view.zoom, self.view.offset));
        self.view.zoom = Zoom::Fill;
        self.view.offset = Vec2::ZERO;
    }

    /// Stop cropping; the zoom and panning are as they were before.
    pub fn end_crop(&mut self) {
        if let Some(crop) = self.crop.take() {
            self.view.zoom = crop.zoom;
            self.view.offset = crop.offset;
        }
    }

    /// Cropping ends when its image is no longer on screen (another file
    /// opened from Explorer, the gallery).
    fn check_crop(&mut self) {
        let Some(crop) = &self.crop else { return };
        if self.editable().is_some_and(|(p, _)| p == crop.path) {
            return;
        }
        let same = self.current.as_ref() == Some(&crop.path);
        self.end_crop();
        if !same {
            // Another image: the cropped one's zoom and panning restored
            // are reset as for any next image.
            self.view.next_image();
        }
    }

    /// Start marking the image on screen (A): the bar above it, the image
    /// as large as the window allows, and the image read again on a thread
    /// for the pixelated areas' blocks.
    fn start_annotate(&mut self, ctx: &egui::Context) {
        if self.shown.as_ref().is_some_and(|(p, pic)| self.current.as_ref() == Some(p) && pic.meta.animated) {
            self.notice(tr!("Animated images cannot be edited".into(), "Анимированные изображения не редактируются".into()));
            return;
        }
        // Until the image saved is on screen again the view is turned as
        // before it was saved.
        if self.still_saving() {
            return;
        }
        let Some((path, picture)) = self.editable() else { return };
        self.end_crop();
        let size = self.view.rotated(picture.size());
        let mut a = crate::annotate::Annotating::new(path.clone(), size, self.view.zoom, self.view.offset);
        a.set_style(self.mark_style.clone());
        let (job, blocks) = (self.as_shown(path), a.blocks.clone());
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            // Windows' codecs may decode it.
            let _com = win::com_init();
            let _ = tx.send(crate::annotate::read_mosaics(&job, &blocks));
            ctx.request_repaint();
        });
        a.mosaics_rx = Some(rx);
        self.annotating = Some(a);
        self.view.zoom = Zoom::Fill;
        self.view.offset = Vec2::ZERO;
    }

    /// Stop marking, the marks dropped; the zoom and panning are as they
    /// were before.
    pub fn end_annotate(&mut self) {
        if let Some(a) = self.annotating.take() {
            self.view.zoom = a.zoom;
            self.view.offset = a.offset;
            self.mark_style = a.style();
        }
    }

    /// Marking ends when its image is no longer on screen.
    fn check_annotate(&mut self) {
        let Some(a) = &self.annotating else { return };
        if self.editable().is_some_and(|(p, _)| p == a.path) {
            return;
        }
        let same = self.current.as_ref() == Some(&a.path);
        self.end_annotate();
        if !same {
            self.view.next_image();
        }
    }

    /// The image is being cropped or marked: browsing and the file
    /// commands wait.
    pub fn editing_image(&self) -> bool {
        self.crop.is_some() || self.annotating.is_some()
    }

    /// Closing the window (Ctrl+W, its button) with marks asks first, as
    /// Esc does: a second close within `DISCARD_TIME` discards them.
    fn hold_close(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let Some(a) = &mut self.annotating else { return };
        let n = a.marks.len();
        if n == 0 || a.discard_asked.is_some_and(|t| t.elapsed() < DISCARD_TIME) {
            return;
        }
        a.discard_asked = Some(Instant::now());
        ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
        self.notice(tr!(
            format!("Marks: {n}. Close again to discard them"),
            format!("Пометок: {n}. Закройте ещё раз, чтобы удалить их")
        ));
    }

    /// Carry out `cmd` while marking: the tools, colours and sizes, Ctrl+Z
    /// and Delete of marks, Save; Esc (or Cancel) twice gives up the marks.
    /// Browsing, turning and the file commands wait. False for the
    /// commands that work as in the viewer.
    fn run_in_annotate(&mut self, ctx: &egui::Context, frame: &eframe::Frame, cmd: Cmd) -> bool {
        let saving = self.saving.is_some();
        let Some(a) = &mut self.annotating else { return false };
        // The marks wait while they are saved.
        if saving && matches!(cmd, Cmd::Undo | Cmd::Delete | Cmd::MarkColour(_) | Cmd::MarkSizeStep(_)) {
            return true;
        }
        match cmd {
            Cmd::Escape | Cmd::Annotate => {
                a.typing = None;
                let n = a.marks.len();
                if n == 0 || a.discard_asked.is_some_and(|t| t.elapsed() < DISCARD_TIME) {
                    self.end_annotate();
                } else {
                    a.discard_asked = Some(Instant::now());
                    self.notice(tr!(
                        format!("Marks: {n}. Press Esc or Cancel again to discard them"),
                        format!("Пометок: {n}. Нажмите Esc или «Отмена» ещё раз, чтобы удалить их")
                    ));
                }
            }
            Cmd::Save => self.save(ctx, frame, false),
            Cmd::SaveAs => self.save(ctx, frame, true),
            Cmd::SaveWithOptions => self.ask_save_options(),
            Cmd::Undo => {
                a.undo();
            }
            Cmd::Delete => {
                a.delete_selected();
            }
            Cmd::MarkTool(tool) => {
                a.finish_typing();
                a.tool = tool;
            }
            Cmd::MarkColour(i) => {
                if let Some(&colour) = crate::annotate::COLOURS.get(usize::from(i)) {
                    a.end_run();
                    a.set_colour(colour);
                }
            }
            Cmd::MarkSizeStep(up) => a.step_size(up),
            Cmd::MarkList => self.mark_list = !self.mark_list,
            // Panning, never browsing.
            Cmd::Arrow(arrow) => {
                let ppp = ctx.pixels_per_point();
                let can = self.shown.as_ref().map_or([false; 2], |(_, p)| self.view.pannable(p.size(), self.viewport, ppp));
                return !can[usize::from(matches!(arrow, Arrow::Up | Arrow::Down))];
            }
            Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::Actual
            | Cmd::Fit
            | Cmd::Fill
            | Cmd::Cover
            | Cmd::FullScreen
            | Cmd::WindowFullScreen
            | Cmd::ToggleMenuBar
            | Cmd::ToggleToolbar
            | Cmd::ToggleStatusBar
            | Cmd::Navigator
            | Cmd::NavigatorHides
            | Cmd::NavigatorCorner(_)
            | Cmd::Info
            | Cmd::Shortcuts
            | Cmd::Settings
            | Cmd::ChooseEditor
            | Cmd::About
            | Cmd::CopyImage
            | Cmd::Wallpaper
            | Cmd::Print
            | Cmd::StopPdf
            | Cmd::Close => return false,
            _ => {}
        }
        true
    }

    /// Carry out `cmd` while cropping: browsing and the file commands wait
    /// until the frame is saved or given up. False for the commands that
    /// work as in the viewer.
    fn run_in_crop(&mut self, ctx: &egui::Context, frame: &eframe::Frame, cmd: Cmd) -> bool {
        match cmd {
            Cmd::Escape | Cmd::Crop => self.end_crop(),
            // Marking takes the place of the crop.
            Cmd::Annotate => return false,
            Cmd::Save => self.save(ctx, frame, false),
            Cmd::SaveAs => self.save(ctx, frame, true),
            Cmd::SaveWithOptions => self.ask_save_options(),
            Cmd::RotateLeft | Cmd::RotateRight => {
                // The frame turns with the image; the view turns it.
                if let (Some(crop), Some((_, picture))) = (&mut self.crop, &self.shown) {
                    crop.turn(self.view.rotated(picture.size()), cmd == Cmd::RotateRight);
                }
                return false;
            }
            Cmd::FlipHorizontal | Cmd::FlipVertical => {
                if let (Some(crop), Some((_, picture))) = (&mut self.crop, &self.shown) {
                    crop.mirror(self.view.rotated(picture.size()), cmd == Cmd::FlipHorizontal);
                }
                return false;
            }
            // Panning, never browsing.
            Cmd::Arrow(arrow) => {
                let ppp = ctx.pixels_per_point();
                let can = self.shown.as_ref().map_or([false; 2], |(_, p)| self.view.pannable(p.size(), self.viewport, ppp));
                return !can[usize::from(matches!(arrow, Arrow::Up | Arrow::Down))];
            }
            Cmd::ZoomIn
            | Cmd::ZoomOut
            | Cmd::Actual
            | Cmd::Fit
            | Cmd::Fill
            | Cmd::Cover
            | Cmd::FullScreen
            | Cmd::WindowFullScreen
            | Cmd::Slideshow
            | Cmd::SlideshowInterval(_)
            | Cmd::ToggleMenuBar
            | Cmd::ToggleToolbar
            | Cmd::ToggleStatusBar
            | Cmd::Navigator
            | Cmd::NavigatorHides
            | Cmd::NavigatorCorner(_)
            | Cmd::Info
            | Cmd::Shortcuts
            | Cmd::Settings
            | Cmd::ChooseEditor
            | Cmd::About
            | Cmd::CopyImage
            | Cmd::Wallpaper
            | Cmd::Print
            | Cmd::StopPdf
            | Cmd::Close => return false,
            _ => {}
        }
        true
    }

    /// Save the image on screen turned, and cropped while cropping: over
    /// its file, or with `as_new` (or in a format that cannot be saved
    /// over) into a file the user picks. On a thread; `poll_save` takes the
    /// outcome.
    fn save(&mut self, ctx: &egui::Context, frame: &eframe::Frame, as_new: bool) {
        self.save_with(ctx, frame, as_new, None);
    }

    /// The image on screen can be saved: nothing being saved, not an
    /// animation (said in a notice); it and its picture.
    fn saveable(&mut self) -> Option<(PathBuf, Picture)> {
        if self.still_saving() {
            return None;
        }
        if self.shown.as_ref().is_some_and(|(_, p)| p.meta.animated) {
            self.notice(tr!("Animated images cannot be edited".into(), "Анимированные изображения не редактируются".into()));
            return None;
        }
        self.editable()
    }

    /// The crop saving takes, in pixels of the image turned to `turned`:
    /// none for the whole image.
    fn save_crop(&self, turned: Vec2) -> Option<[u32; 4]> {
        self.crop.as_ref().filter(|c| !crate::crop::is_whole(c.rect, turned)).map(|c| crate::crop::pixels(c.rect, turned))
    }

    /// Open Save With Options' dialog for the image on screen as it would
    /// be saved.
    fn ask_save_options(&mut self) {
        let Some((path, picture)) = self.saveable() else { return };
        let turned = self.view.rotated(picture.size());
        let full = self.save_crop(turned).map_or([turned.x as u32, turned.y as u32], |[_, _, w, h]| [w, h]);
        let format = Self::save_format(&path);
        self.save_options = Some(crate::ui::save_options::SaveOptions::new(path, full, format, self.save_quality));
    }

    /// Save as `save` does; with `options` (Save With Options) into a new
    /// file, shrunk, in their format first in Save As's list, a JPEG at
    /// their quality, without the metadata when so chosen.
    pub(crate) fn save_with(&mut self, ctx: &egui::Context, frame: &eframe::Frame, as_new: bool, options: Option<crate::ui::save_options::SaveOptions>) {
        let remove = options.as_ref().map_or(Kinds::NONE, |o| o.remove);
        let Some((path, picture)) = self.saveable() else { return };
        let turned = self.view.rotated(picture.size());
        let crop = self.save_crop(turned);
        let full = crop.map_or([turned.x as u32, turned.y as u32], |[_, _, w, h]| [w, h]);
        // Options asked for another image, or for it otherwise turned or cropped.
        if options.as_ref().is_some_and(|o| o.path != path || o.full != full.map(|v| v.max(1))) {
            self.notice(tr!("The image has changed; choose the options again".into(), "Изображение изменилось; задайте параметры заново".into()));
            return;
        }
        let resize = options.as_ref().and_then(|o| o.resize()).filter(|s| s[0] <= full[0] && s[1] <= full[1]).map(edit::Resize::To);
        // Text being typed is a mark.
        if let Some(a) = &mut self.annotating {
            a.finish_typing();
        }
        let marks = self.annotating.as_ref().filter(|a| a.path == path).map(|a| a.marks.clone()).unwrap_or_default();
        let dst = if !as_new && options.is_none() && edit::can_overwrite(&path) {
            if !self.view.changed() && crop.is_none() && marks.is_empty() {
                self.notice(tr!(
                    "Nothing to save: the image is neither turned, mirrored nor cropped".into(),
                    "Нечего сохранять: изображение не повёрнуто, не отражено и не обрезано".into()
                ));
                return;
            }
            path.clone()
        } else {
            let suffix = if !marks.is_empty() {
                "_marked"
            } else if crop.is_some() {
                "_crop"
            } else if resize.is_some() {
                "_resized"
            } else if !remove.is_empty() {
                remove.suffix()
            } else if self.view.turns != 0 {
                "_rotate"
            } else if self.view.flip {
                "_flip"
            } else {
                ""
            };
            let Some(dst) = Self::pick_save_path(frame, &path, suffix, options.as_ref().map(|o| o.format)) else { return };
            dst
        };
        // As the file chosen ends: another format may have been picked there.
        let quality = options.filter(|_| edit::Format::of(&dst) == Some(edit::Format::Jpeg)).map(|o| o.quality);
        let size = [picture.meta.width, picture.meta.height];
        let job =
            edit::Job { src: path, page: picture.meta.page, dst, size, turns: self.view.turns, flip: self.view.flip, crop, marks, resize, quality, remove };
        self.start_save(ctx, vec![job], false);
    }

    /// A save is under way, or the image saved is not yet on screen again
    /// (until it is, the view's turns are those already saved, and a second
    /// Ctrl+S would turn the file twice): said in a notice.
    fn still_saving(&mut self) -> bool {
        let busy = self.saving.is_some() || self.reloading.is_some();
        if busy {
            self.notice(tr!("Saving…".into(), "Сохранение…".into()));
        }
        busy
    }

    /// The current image, or those chosen in the gallery, can be converted
    /// (File → Convert To), decoded or not.
    pub fn can_convert(&self) -> bool {
        self.current.is_some() && !self.editing_image() && self.saving.is_none() && !self.archive
    }

    /// Open Remove Metadata's dialog for the current image, or those chosen
    /// in the gallery, with the kinds removed last.
    fn ask_remove_metadata(&mut self, ctx: &egui::Context) {
        if !self.can_convert() || self.still_saving() {
            return;
        }
        let targets: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
        let one = targets.len() == 1;
        if one && self.editable().is_none() && self.shown.as_ref().is_some_and(|(p, pic)| self.current.as_ref() == Some(p) && pic.meta.animated) {
            self.notice(tr!("Animated images cannot be edited".into(), "Анимированные изображения не редактируются".into()));
            return;
        }
        if targets.is_empty() {
            return;
        }
        // The view's turn counts only for the image it shows.
        let (turns, flip) = if one && self.editable().is_some() { (self.view.turns, self.view.flip) } else { (0, false) };
        self.remove_metadata = Some(crate::ui::remove_metadata::RemoveMetadata::new(ctx, targets, self.metadata_remove, turns, flip));
    }

    /// Remove the kinds `dialog` chose (`edit::Job::remove`) from its
    /// files: from the files themselves when so chosen and qview can save
    /// over them, otherwise into copies beside them (`_nogps`, `_nometa`)
    /// in their own format (JPEG for what only Windows' codecs or libheif
    /// decode and for a lossy WebP, PNG for a drawing), the originals
    /// staying current. The image on screen is turned as it is shown, as
    /// Save turns it.
    pub(crate) fn remove_metadata_from(&mut self, ctx: &egui::Context, mut dialog: crate::ui::remove_metadata::RemoveMetadata) {
        if !self.can_convert() || self.still_saving() {
            return;
        }
        let (remove, in_place, turns, flip) = (dialog.remove, dialog.in_place, dialog.turns, dialog.flip);
        let mut planned = std::collections::HashSet::new();
        let jobs: Vec<edit::Job> = std::mem::take(&mut dialog.paths)
            .into_iter()
            .filter(|p| p.is_file())
            .map(|src| {
                let dst = if in_place && edit::can_overwrite(&src) {
                    src.clone()
                } else {
                    let format = Self::save_format(&src);
                    let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
                    let name = edit::suggested_name(&src, format.extensions()[0], remove.suffix(), |n| {
                        let dst = dir.join(n);
                        dst.exists() || planned.contains(&dst.to_string_lossy().to_lowercase())
                    });
                    dir.join(name)
                };
                planned.insert(dst.to_string_lossy().to_lowercase());
                edit::Job { src, page: 0, dst, size: [0, 0], turns, flip, crop: None, marks: Vec::new(), resize: None, quality: None, remove }
            })
            .collect();
        let n = jobs.len();
        if n > 1 {
            self.notice(tr!(format!("Removing metadata: 0 of {n}…"), format!("Удаление метаданных: 0 из {n}…")));
        }
        self.start_save(ctx, jobs, true);
        if let Some(saving) = &mut self.saving {
            saving.batch = Batch::Metadata;
        }
    }

    /// Open Change Date Taken's dialog for the current image, or those
    /// chosen in the gallery.
    fn ask_change_dates(&mut self, ctx: &egui::Context) {
        if !self.can_convert() || self.still_saving() || self.dating.is_some() {
            return;
        }
        let targets: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
        if !targets.is_empty() {
            self.change_dates = Some(crate::ui::dates::ChangeDates::new(ctx, targets, self.file_dates));
        }
    }

    /// Change the files' dates as `jobs` say (see `dates::apply`), one
    /// after another on a thread; `poll_dates` takes the outcomes.
    pub(crate) fn change_dates_of(&mut self, ctx: &egui::Context, jobs: Vec<(PathBuf, crate::dates::Change)>) {
        if jobs.is_empty() || self.still_saving() || self.dating.is_some() {
            return;
        }
        // The watcher would take the writes for another program's.
        self.changed_here(jobs.iter().map(|(p, _)| p.clone()));
        let total = jobs.len();
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        let spawned = std::thread::Builder::new().name("dates".into()).spawn(move || {
            // Windows' codecs may read a header for the date taken.
            let _com = win::com_init();
            for (path, change) in jobs {
                let result = crate::dates::apply(&path, change);
                if tx.send((path, result)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        if spawned.is_ok() {
            if total > 1 {
                self.notice(dates_progress(0, total));
            }
            self.dating = Some(Dating { total, rx, done: Vec::new() });
        }
    }

    /// The dates changed: counted as they come, then what was read of the
    /// files read again, one Ctrl+Z for them all, and a notice.
    fn poll_dates(&mut self, ctx: &egui::Context) {
        let Some(dating) = &mut self.dating else { return };
        let before = dating.done.len();
        let ended = loop {
            match dating.rx.try_recv() {
                Ok(d) => dating.done.push(d),
                Err(mpsc::TryRecvError::Empty) => break false,
                Err(mpsc::TryRecvError::Disconnected) => break true,
            }
        };
        let (done, total) = (dating.done.len(), dating.total);
        if done < total && !ended {
            if done > before && total > 1 {
                self.notice(dates_progress(done, total));
            }
            return;
        }
        let Dating { done, total, .. } = self.dating.take().expect("checked above");
        let (mut befores, mut failed) = (Vec::new(), Vec::new());
        for (path, result) in done {
            match result {
                Ok((before, _)) => befores.push(before),
                Err(e) => failed.push(format!("{}: {e}", file_name(&path))),
            }
        }
        let paths: Vec<PathBuf> = befores.iter().map(|b| b.path.clone()).collect();
        self.dates_written(ctx, &paths);
        let n = paths.len();
        let text = match (failed.first(), n) {
            (None, 1) => {
                let name = file_name(&paths[0]);
                tr!(format!("Dates changed: {name}"), format!("Даты изменены: {name}"))
            }
            (None, _) => tr!(format!("Dates changed: {n} files"), format!("Даты изменены, файлов: {n}")),
            (Some(e), 0) if total == 1 => tr!(format!("Cannot change the dates of {e}"), format!("Не удалось изменить даты {e}")),
            (Some(e), _) => tr!(format!("Dates changed in {n} of {total}; {e}"), format!("Даты изменены в {n} из {total}; {e}")),
        };
        if !befores.is_empty() {
            self.push_undo(Undo::Dates(befores));
        }
        self.notice(text);
    }

    /// Ctrl+Z after Change Date Taken: the files' contents and dates back.
    fn restore_dates(&mut self, ctx: &egui::Context, files: &[crate::dates::Before]) {
        let (mut restored, mut error) = (Vec::new(), None);
        for before in files {
            match crate::dates::restore(before) {
                Ok(()) => restored.push(before.path.clone()),
                Err(e) => {
                    error.get_or_insert(format!("{}: {e}", file_name(&before.path)));
                }
            }
        }
        self.dates_written(ctx, &restored);
        self.notice(match error {
            None => tr!("Date change undone".into(), "Изменение дат отменено".into()),
            Some(e) => tr!(format!("Cannot undo the date change of {e}"), format!("Не удалось отменить изменение дат {e}")),
        });
    }

    /// The dates of `paths` changed, their pixels not: what was read of
    /// their metadata is read again, and a folder they are in listed again
    /// (sorted by date, its order may change).
    fn dates_written(&mut self, ctx: &egui::Context, paths: &[PathBuf]) {
        if paths.is_empty() {
            return;
        }
        self.changed_here(paths.iter().cloned());
        folder::forget_taken(paths);
        for path in paths {
            self.props.remove(path);
        }
        if self.info.as_ref().is_some_and(|i| paths.contains(&i.path)) {
            self.info = None;
        }
        let shown_here = |path: &PathBuf| {
            let in_dir = path.parent().zip(self.dir.as_deref()).is_some_and(|(p, d)| folder::same_path(p, d));
            in_dir || folder::position(&self.files, path).is_some()
        };
        if paths.iter().any(shown_here) {
            self.list_again(ctx);
        } else {
            self.want_props();
        }
    }

    /// Save With Options can be opened in the gallery: unlike Convert To,
    /// in an archive too (the copies go beside it).
    pub fn can_batch_save(&self) -> bool {
        self.current.is_some() && !self.editing_image() && self.saving.is_none()
    }

    /// Open Save With Options for the images chosen in the gallery, or the
    /// current one, with the choices made last.
    fn ask_batch_save(&mut self) {
        if !self.can_batch_save() || self.still_saving() {
            return;
        }
        let paths: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file() || crate::archive::inside(p)).collect();
        if paths.is_empty() {
            return;
        }
        let settings = self.batch_settings.clone();
        self.batch_save = Some(crate::ui::batch_save::BatchSave { paths, settings, quality: self.save_quality });
    }

    /// Save `dialog`'s images as it chose, one after another: shrunk, in
    /// their format or its, beside them with `_resized` (or the metadata's
    /// suffix) or into its folder under their own names, numbered past
    /// those taken; the originals stay as they are, and current. A JPEG
    /// neither shrunk nor converted is copied without recompression.
    pub(crate) fn save_batch(&mut self, ctx: &egui::Context, dialog: crate::ui::batch_save::BatchSave) {
        let crate::ui::batch_save::BatchSave { paths, settings, quality } = dialog;
        self.batch_settings = settings.clone();
        self.save_quality = quality;
        if self.still_saving() {
            return;
        }
        if let Some(folder) = &settings.folder
            && let Err(e) = std::fs::create_dir_all(folder)
        {
            self.notice(tr!(format!("Cannot save into {}: {e}", folder.display()), format!("Не удалось сохранить в {}: {e}", folder.display())));
            return;
        }
        let (resize, remove) = (settings.resize(), settings.remove);
        let mut planned = std::collections::HashSet::new();
        let jobs: Vec<edit::Job> = paths
            .into_iter()
            .filter(|p| p.is_file() || crate::archive::inside(p))
            .map(|src| {
                let dst = settings.destination(&src, &planned);
                planned.insert(dst.to_string_lossy().to_lowercase());
                edit::Job { src, page: 0, dst, size: [0, 0], turns: 0, flip: false, crop: None, marks: Vec::new(), resize, quality: None, remove }
            })
            .collect();
        let n = jobs.len();
        if n > 1 {
            self.notice(batch_progress(Batch::Options, 0, n));
        }
        self.start_save(ctx, jobs, true);
        if let Some(saving) = &mut self.saving {
            saving.batch = Batch::Options;
        }
    }

    /// Save the current image in `format` beside its file, under its name
    /// with that format's extension (numbered if taken), turned as it is
    /// shown in the viewer; the file itself stays as it is, and current.
    /// Several chosen in the gallery are converted one after another.
    fn convert(&mut self, ctx: &egui::Context, format: edit::Format) {
        if self.still_saving() {
            return;
        }
        let targets = self.targets();
        if targets.len() > 1 {
            self.convert_all(ctx, format, targets);
            return;
        }
        if self.editable().is_none() && self.shown.as_ref().is_some_and(|(p, pic)| self.current.as_ref() == Some(p) && pic.meta.animated) {
            self.notice(tr!("Animated images cannot be edited".into(), "Анимированные изображения не редактируются".into()));
            return;
        }
        let Some(path) = self.current.clone().filter(|p| p.is_file()) else { return };
        // The view's turn counts only for the image it shows.
        let (turns, flip) = if self.editable().is_some() { (self.view.turns, self.view.flip) } else { (0, false) };
        let dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let name = edit::suggested_name(&path, format.extensions()[0], "", |n| dir.join(n).exists());
        let job = edit::Job { src: path, page: 0, dst: dir.join(name), size: [0, 0], turns, flip, crop: None, marks: Vec::new(), resize: None, quality: None, remove: crate::metadata::Kinds::NONE };
        self.start_save(ctx, vec![job], true);
    }

    /// Convert `paths` to `format`, each beside itself; two of the same name
    /// (`a.png` and `a.heic` into JPEG) do not take the same new name.
    fn convert_all(&mut self, ctx: &egui::Context, format: edit::Format, paths: Vec<PathBuf>) {
        let mut planned = std::collections::HashSet::new();
        let jobs: Vec<edit::Job> = paths
            .into_iter()
            .filter(|p| p.is_file())
            .map(|src| {
                let dir = src.parent().map(Path::to_path_buf).unwrap_or_default();
                let name = edit::suggested_name(&src, format.extensions()[0], "", |n| {
                    let dst = dir.join(n);
                    dst.exists() || planned.contains(&dst.to_string_lossy().to_lowercase())
                });
                let dst = dir.join(name);
                planned.insert(dst.to_string_lossy().to_lowercase());
                edit::Job { src, page: 0, dst, size: [0, 0], turns: 0, flip: false, crop: None, marks: Vec::new(), resize: None, quality: None, remove: crate::metadata::Kinds::NONE }
            })
            .collect();
        let n = jobs.len();
        self.notice(tr!(format!("Converting 0 of {n}…"), format!("Конвертирование: 0 из {n}…")));
        self.start_save(ctx, jobs, true);
    }

    /// Carry out `jobs` one after another on a thread; `poll_save` takes
    /// the outcomes.
    fn start_save(&mut self, ctx: &egui::Context, jobs: Vec<edit::Job>, convert: bool) {
        if jobs.is_empty() {
            return;
        }
        edit::set_quality(self.save_quality);
        let (tx, done) = mpsc::channel();
        let (ctx, work) = (ctx.clone(), jobs.clone());
        std::thread::spawn(move || {
            // Windows' codecs may decode the originals.
            let _com = win::com_init();
            for job in &work {
                if tx.send(edit::save(job)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        self.saving = Some(Saving { jobs, convert, batch: Batch::Convert, done, results: Vec::new() });
    }

    /// The format `path` is saved in by default: its own if it can be saved
    /// in it, otherwise JPEG, PNG for a drawing or a Photoshop document
    /// (kept without loss, often with transparency).
    pub(crate) fn save_format(path: &Path) -> edit::Format {
        let png = crate::svg::takes(path) || crate::psd::takes(path);
        Self::own_format(path).unwrap_or(if png { edit::Format::Png } else { edit::Format::Jpeg })
    }

    /// `path`'s own format, if it can be saved in it: an image in an archive
    /// keeps its format, which is only not saved over.
    fn own_format(path: &Path) -> Option<edit::Format> {
        edit::Format::of(path).filter(|_| edit::can_overwrite(path) || crate::archive::inside(path))
    }

    /// The file to save `path` as, from the Save As dialog: `format` first,
    /// or by default `save_format`; the name suggested has `suffix` and is
    /// not taken (see `edit::suggested_name`).
    fn pick_save_path(frame: &eframe::Frame, path: &Path, suffix: &str, format: Option<edit::Format>) -> Option<PathBuf> {
        let first = format.unwrap_or_else(|| Self::save_format(path));
        // Its own extension as it is spelt ("jpeg"), in its own format.
        let ext = match Self::own_format(path) {
            Some(own) if own == first => path.extension().unwrap_or_default().to_string_lossy().into_owned(),
            _ => first.extensions()[0].to_string(),
        };
        // Of an image in an archive, beside the archive.
        let dir = crate::archive::folder_of(path).unwrap_or_default();
        let name = edit::suggested_name(path, &ext, suffix, |name| dir.join(name).exists());
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr!("Save As", "Сохранить как"))
            .set_file_name(name)
            .set_parent(frame);
        for format in std::iter::once(first).chain(edit::Format::ALL.into_iter().filter(|&f| f != first)) {
            dialog = dialog.add_filter(format.name(), format.extensions());
        }
        if !dir.as_os_str().is_empty() {
            dialog = dialog.set_directory(&dir);
        }
        dialog.save_file()
    }

    /// The outcome of `save` and `convert`: a file saved over is decoded
    /// again, one saved as a new file opened, a converted one listed; Ctrl+Z
    /// can undo it. Several converted are counted as they come.
    fn poll_save(&mut self, ctx: &egui::Context) {
        let Some(saving) = &mut self.saving else { return };
        let before = saving.results.len();
        saving.results.extend(saving.done.try_iter());
        let (done, total, batch) = (saving.results.len(), saving.jobs.len(), saving.batch);
        if done < total {
            if done > before && total > 1 {
                self.notice(batch_progress(batch, done, total));
            }
            return;
        }
        let Saving { jobs, convert, batch, results, .. } = self.saving.take().expect("checked above");
        if jobs.len() > 1 {
            self.converted_all(ctx, &jobs, results, batch);
            return;
        }
        let (Some(job), Some(result)) = (jobs.into_iter().next(), results.into_iter().next()) else { return };
        let name = file_name(&job.dst);
        match result {
            Ok(saved) => {
                self.push_undo(Undo::Save(vec![(job.dst.clone(), saved.before)]));
                if self.crop.as_ref().is_some_and(|c| c.path == job.src) {
                    self.end_crop();
                }
                if self.annotating.as_ref().is_some_and(|a| a.path == job.src) {
                    self.end_annotate();
                }
                self.written(ctx, std::slice::from_ref(&job.dst));
                if batch == Batch::Metadata {
                    self.notice(if folder::same_path(&job.src, &job.dst) {
                        tr!(format!("Metadata removed: {name}"), format!("Метаданные удалены: {name}"))
                    } else {
                        tr!(format!("Saved without metadata: {name}"), format!("Сохранено без метаданных: {name}"))
                    });
                    return;
                }
                if convert {
                    self.notice(if batch == Batch::Options {
                        tr!(format!("Saved: {name}"), format!("Сохранено: {name}"))
                    } else {
                        tr!(format!("Converted: {name}"), format!("Сконвертировано: {name}"))
                    });
                    return;
                }
                if !folder::same_path(&job.src, &job.dst) {
                    self.open(ctx, job.dst.clone());
                }
                self.notice(if saved.lossless {
                    tr!(format!("Saved without recompression: {name}"), format!("Сохранено без пересжатия: {name}"))
                } else {
                    tr!(format!("Saved: {name}"), format!("Сохранено: {name}"))
                });
            }
            Err(e) => self.notice(tr!(format!("Cannot save {name}: {e}"), format!("Не удалось сохранить {name}: {e}"))),
        }
    }

    /// The outcome of converting several (or removing their metadata, or
    /// saving them with options, `batch`): the copies listed, one Ctrl+Z
    /// for them all, and how many failed.
    fn converted_all(&mut self, ctx: &egui::Context, jobs: &[edit::Job], results: Vec<Result<edit::Saved, String>>, batch: Batch) {
        let total = jobs.len();
        let (mut saved, mut failed) = (Vec::new(), Vec::new());
        for (job, result) in jobs.iter().zip(results) {
            match result {
                Ok(s) => saved.push((job.dst.clone(), s.before)),
                Err(e) => failed.push(format!("{}: {e}", file_name(&job.src))),
            }
        }
        let paths: Vec<PathBuf> = saved.iter().map(|(p, _)| p.clone()).collect();
        let n = saved.len();
        if !saved.is_empty() {
            self.push_undo(Undo::Save(saved));
        }
        self.written(ctx, &paths);
        self.notice(match (failed.first(), batch) {
            (None, Batch::Convert) => tr!(format!("Converted: {n} files"), format!("Сконвертировано файлов: {n}")),
            (None, Batch::Metadata) => tr!(format!("Metadata removed: {n} files"), format!("Метаданные удалены, файлов: {n}")),
            (None, Batch::Options) => tr!(format!("Saved: {n} files"), format!("Сохранено файлов: {n}")),
            (Some(e), Batch::Convert) => tr!(
                format!("Converted {n} of {total}; {e}"),
                format!("Сконвертировано {n} из {total}; {e}")
            ),
            (Some(e), Batch::Metadata) => tr!(
                format!("Metadata removed from {n} of {total}; {e}"),
                format!("Метаданные удалены у {n} из {total}; {e}")
            ),
            (Some(e), Batch::Options) => tr!(format!("Saved {n} of {total}; {e}"), format!("Сохранено {n} из {total}; {e}")),
        });
    }

    /// The editors to choose from for the current image: those Windows
    /// offers for its type, and the one chosen last if it is not among
    /// them, first.
    pub fn editor_choices(&mut self) -> Vec<Editor> {
        let ext = self
            .targets()
            .first()
            .and_then(|f| f.extension())
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let mut choices = self.editors_for(&ext);
        if let Some(editor) = &self.editor
            && !choices.iter().any(|e| e.id.eq_ignore_ascii_case(&editor.id))
        {
            choices.insert(0, editor.clone());
        }
        choices
    }

    /// The editors Windows offers for `ext` (".jpg"), read once.
    pub fn editors_for(&mut self, ext: &str) -> Vec<Editor> {
        self.editors.entry(ext.to_owned()).or_insert_with(|| crate::editors::for_extension(ext)).clone()
    }

    /// Open the current image, or those chosen in the gallery, in `editor`,
    /// which is kept as the editor; with none, in the one kept, or with
    /// Windows' "edit" verb. More than `EDIT_WITHOUT_ASKING` files wait for
    /// the user's yes (`confirm_edit`).
    fn open_in_editor(&mut self, ctx: &egui::Context, editor: Option<Editor>) {
        let files: Vec<PathBuf> = self.targets().into_iter().filter(|p| p.is_file()).collect();
        if files.len() > EDIT_WITHOUT_ASKING {
            self.confirm_edit = Some(EditRequest { files, editor });
        } else {
            self.edit_files(ctx, files, editor);
        }
    }

    /// The name of the editor `files` would open in (see `open_in_editor`).
    pub fn editor_name(&self, editor: Option<&Editor>) -> Option<String> {
        editor.or(self.editor.as_ref()).map(|e| e.name.clone())
    }

    /// Open `files` in `editor` (kept as the editor), or in the one kept.
    /// On a thread: a program may take a while to start.
    pub fn edit_files(&mut self, ctx: &egui::Context, files: Vec<PathBuf>, editor: Option<Editor>) {
        if files.is_empty() {
            return;
        }
        if editor.is_some() {
            self.editor = editor;
        }
        let (tx, rx) = mpsc::channel();
        let (ctx, editor) = (ctx.clone(), self.editor.clone());
        std::thread::spawn(move || {
            let _ = tx.send(crate::editors::open(editor.as_ref(), &files));
            ctx.request_repaint();
        });
        self.opening = Some(rx);
    }

    /// A failure to start the editor, shown.
    fn poll_opening(&mut self) {
        let Some(rx) = &self.opening else { return };
        let Ok(result) = rx.try_recv() else { return };
        self.opening = None;
        if let Err(e) = result {
            self.notice(tr!(format!("Cannot open the editor: {e}"), format!("Не удалось открыть редактор: {e}")));
        }
    }

    /// How many images Save as PDF would put in (`pdf_pages`).
    pub fn pdf_count(&self, of_targets: bool) -> usize {
        match self.targets().len() {
            n if n > 1 || of_targets => n,
            _ => self.files.len(),
        }
    }

    /// The images of Save as PDF: those chosen in the gallery when more
    /// than one is, else every image listed, in the order shown; with
    /// `of_targets` (a context menu's) those chosen or the image itself.
    fn pdf_pages(&self, of_targets: bool) -> Vec<PathBuf> {
        let chosen = self.targets();
        if chosen.len() > 1 || of_targets { chosen } else { self.files.clone() }
    }

    /// A PDF is being made.
    pub fn making_pdf(&self) -> bool {
        self.pdf.is_some()
    }

    /// Save `pdf_pages` as one PDF, a page each, into a file the user
    /// picks (named after the folder, the archive or the favourites, one
    /// image after itself); on a thread, `poll_pdf` counting the pages in a
    /// notice.
    fn save_pdf(&mut self, ctx: &egui::Context, frame: &eframe::Frame, of_targets: bool) {
        if let Some(p) = &self.pdf {
            let (done, total) = (p.done, p.total);
            self.notice(tr!(format!("Making the PDF: {done} of {total} pages…"), format!("Создание PDF: {done} из {total} страниц…")));
            return;
        }
        let pages = self.pdf_pages(of_targets);
        let Some(first) = pages.first() else { return };
        // Where the images are: an archive's folder, a favourite's folder.
        let (dir, title) = match self.dir.as_deref() {
            Some(d) if self.archive => (crate::archive::folder_of(d), d.file_stem()),
            Some(d) if !favorites::is_virtual(d) => (Some(d.to_path_buf()), d.file_name()),
            _ => (crate::archive::folder_of(first), None),
        };
        let title = if pages.len() == 1 { first.file_stem() } else { title };
        let dir = dir.unwrap_or_default();
        // English whatever the language, as file names go; a drive's root
        // has no name.
        let title = match title {
            Some(t) => t.to_string_lossy().into_owned(),
            None if self.in_favorites() => "Favorites".into(),
            None => "Images".into(),
        };
        let name = edit::suggested_name(Path::new(&format!("{title}.pdf")), "pdf", "", |n| dir.join(n).exists());
        let mut dialog = rfd::FileDialog::new()
            .set_title(tr!("Save as PDF", "Сохранить в PDF"))
            .set_file_name(name)
            .add_filter("PDF", &["pdf"])
            .set_parent(frame);
        if !dir.as_os_str().is_empty() {
            dialog = dialog.set_directory(&dir);
        }
        let Some(mut dst) = dialog.save_file() else { return };
        if !dst.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
            dst.as_mut_os_string().push(".pdf");
        }
        let total = pages.len();
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let job = crate::pdf::Job { pages, dst: dst.clone(), title };
        let (ctx, stop_flag) = (ctx.clone(), stop.clone());
        std::thread::spawn(move || {
            // Windows' codecs may decode the images.
            let _com = win::com_init();
            let result = crate::pdf::make(&job, &stop_flag, |n| {
                let _ = tx.send(crate::pdf::Progress::Pages(n));
                ctx.request_repaint();
            });
            let _ = tx.send(crate::pdf::Progress::Done(result));
            ctx.request_repaint();
        });
        self.notice(tr!(format!("Making the PDF: 0 of {total} pages…"), format!("Создание PDF: 0 из {total} страниц…")));
        self.pdf = Some(Pdfing { dst, total, done: 0, stop, rx });
    }

    /// Give up the PDF being made (File → Stop Making PDF); its file is not
    /// left behind.
    fn stop_pdf(&mut self) {
        if let Some(p) = &self.pdf {
            p.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The pages of the PDF being made counted in the notice, and the
    /// outcome.
    fn poll_pdf(&mut self) {
        let Some(p) = &mut self.pdf else { return };
        let before = p.done;
        let mut finished = None;
        for progress in p.rx.try_iter() {
            match progress {
                crate::pdf::Progress::Pages(n) => p.done = n,
                crate::pdf::Progress::Done(result) => finished = Some(result),
            }
        }
        let (done, total) = (p.done, p.total);
        let Some(result) = finished else {
            if done != before {
                self.notice(tr!(format!("Making the PDF: {done} of {total} pages…"), format!("Создание PDF: {done} из {total} страниц…")));
            }
            return;
        };
        let Pdfing { dst, total, .. } = self.pdf.take().expect("checked above");
        let name = file_name(&dst);
        self.notice(match result {
            Ok(size) => {
                let size = crate::format::file_size(size);
                match total {
                    1 => tr!(format!("Saved as PDF: {name}, 1 page, {size}"), format!("Сохранено в PDF: {name}, 1 страница, {size}")),
                    _ => tr!(format!("Saved as PDF: {name}, {total} pages, {size}"), format!("Сохранено в PDF: {name}, страниц: {total}, {size}")),
                }
            }
            Err(e) if e.is_empty() => tr!("Making the PDF stopped".into(), "Создание PDF остановлено".into()),
            Err(e) => tr!(format!("Cannot save the PDF: {e}"), format!("Не удалось сохранить PDF: {e}")),
        });
    }

    /// The PDF being made given up at exit, its temporary file deleted by
    /// its thread (it stops between pages; at most a few seconds), or here
    /// when it is still in a page (deleted once the process ends, which
    /// closes the file).
    fn end_pdf(&mut self) {
        let Some(p) = self.pdf.take() else { return };
        p.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        let until = Instant::now() + Duration::from_secs(5);
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match p.rx.recv_timeout(left) {
                Ok(crate::pdf::Progress::Pages(_)) => {}
                Ok(crate::pdf::Progress::Done(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
                Err(mpsc::RecvTimeoutError::Timeout) => break,
            }
        }
        if let Some(tmp) = crate::pdf::temp_path(&p.dst) {
            let _ = std::fs::remove_file(tmp);
        }
    }

    /// An image is being saved.
    pub fn saving(&self) -> bool {
        self.saving.is_some()
    }

    /// The checkerboard under an image placed at `place`, if chosen.
    fn paint_checker(&mut self, painter: &egui::Painter, place: Rect, ppp: f32) {
        if self.checker {
            let texture = self.checker_texture.get_or_insert_with(|| view::checker_texture(painter.ctx()));
            view::paint_checker(painter, texture.id(), place, ppp);
        }
    }

    /// Paint `picture` at `place`, filtered as chosen.
    fn paint_picture(&mut self, painter: &egui::Painter, picture: &Picture, place: Rect, area: Rect, ppp: f32) {
        use view::Filter;
        let texture = &picture.texture;
        // The zoom shown (2.0 is 200%).
        let zoom = self.view.scale(picture.size(), area, ppp);
        // Of the texture: a drawing's is larger than the file.
        let texels = texel_scale(zoom, picture.meta.width, texture.size().0);
        // A drawing has no pixels to show as squares.
        let pixelated = texels > 1.0 && !picture.meta.is_drawing();
        let trace = log::log_enabled!(log::Level::Debug);
        // Bilinear is the texture's own, through a program only to be
        // timed; bicubic at 100% gives the pixels as they are, as the mesh
        // does for a sixteenth of the work; pixelated only enlarged.
        let wanted = match self.filter {
            Filter::Bilinear => trace,
            Filter::Bicubic => texels != 1.0,
            Filter::Pixels => pixelated,
        };
        let program = match self.programs.get(&self.filter) {
            _ if !wanted => None,
            Some(program) => program.clone(),
            // Made in the frame after the one that wants it (8-85 ms, the
            // first one the longest): the image on screen first, as a mesh.
            None if self.program_due => {
                self.program_due = false;
                let program = crate::filter::Program::new(&self.gl, self.filter);
                self.programs.insert(self.filter, program.clone());
                program
            }
            None => {
                self.program_due = true;
                painter.ctx().request_repaint();
                None
            }
        };
        if trace {
            // Every program polled, not only up to the first with some pending.
            let pending = self.programs.values().flatten().filter(|p| p.poll_timings(&self.gl)).count() > 0;
            if pending {
                painter.ctx().request_repaint_after(Duration::from_millis(50));
            }
        }
        let (turns, flip) = (self.view.turns, self.view.flip);
        // GL_NEAREST only where the pixelated program cannot be made.
        let failed = matches!(self.programs.get(&Filter::Pixels), Some(None));
        texture.set_smooth(!(self.filter == Filter::Pixels && pixelated && failed));
        match program {
            Some(program) => {
                let uv = std::array::from_fn(|i| view::corner_uv(i, turns, flip));
                crate::filter::paint(painter, &program, texture.native(), texture.levels(), place, uv, area, zoom);
            }
            None => view::paint(painter, texture.id(), place, turns, flip),
        }
    }

    /// The image area: the picture, panning, the wheel and the context
    /// menu.
    fn image_area(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        self.viewport = rect;
        let ppp = ctx.pixels_per_point();
        // Not focusable: Space and Enter must not "click" it.
        let response = ui.allocate_rect(rect, Sense::CLICK | Sense::DRAG);
        let painter = ui.painter_at(rect);

        // The navigator, if shown: the wheel zooms about the centre over it,
        // and a right click there opens the image's menu.
        let mut nav_at = None;
        let mut nav_response = None;
        // Still decoding the current image.
        let waiting = self.current.as_ref().is_some_and(|c| {
            !self.cache.contains_key(c) && self.shown.as_ref().is_none_or(|(p, _)| p != c)
        }) || (self.current.is_none() && self.scan.is_some());
        if let Some((texture, size)) = self.placeholder().filter(|_| waiting) {
            // Its thumbnail, where the image will be, rather than the
            // previous image.
            let mut view = self.view;
            view.next_image();
            let place = view.place(size, rect, ppp);
            self.paint_checker(&painter, place, ppp);
            view::paint(&painter, texture, place, 0, false);
        } else if let Some((shown_path, picture)) = self.shown.clone() {
            let size = picture.size();
            let editing = self.crop.is_some() || self.annotating.is_some();
            if response.dragged_by(PointerButton::Primary) && !editing {
                self.view.pan(response.drag_delta(), size, rect, ppp);
            }
            let mut place = self.view.place(size, rect, ppp);
            // The navigator over an image larger than the window.
            let navigator = self.navigator
                && !editing
                && self.view.pannable(size, rect, ppp).contains(&true);
            let nav = navigator.then(|| view::navigator_rect(place.size(), rect, self.navigator_corner, ppp));
            let mut nav_alpha = 0.0;
            if let Some(nav) = nav {
                let (moved, nav_clicks) = self.navigate(&ctx, ui, nav, place, size, rect, ppp);
                place = moved;
                nav_alpha = self.navigator_alpha(&ctx, place);
                nav_at = Some(nav);
                nav_response = Some(nav_clicks);
            }
            // A drawing enlarged past its texture: the part on screen drawn
            // anew, over the image, or instead of it when it covers the
            // area at this zoom.
            let (turns, flip) = (self.view.turns, self.view.flip);
            let detail = picture
                .meta
                .is_drawing()
                .then(|| crate::detail::wanted(&shown_path, picture.texture.size(), place, rect, ppp, turns, flip))
                .flatten();
            let covered = detail.as_ref().is_some_and(|(w, visible)| self.detail.covered(w, *visible));
            let enlarged = detail.is_some();
            self.detail.want(&ctx, detail);
            self.paint_checker(&painter, place, ppp);
            if !covered {
                self.paint_picture(&painter, &picture, place, rect, ppp);
            }
            if let Some(part) = self.detail.part(&shown_path).filter(|_| enlarged) {
                view::paint(&painter, part.texture.id(), part.drawn.rect(place, turns, flip), turns, flip);
            }
            if let Some(nav) = nav.filter(|_| nav_alpha > 0.0) {
                self.paint_navigator(&painter, &picture, nav, place, rect, nav_alpha);
            }
            if let Some((path, _)) = &self.shown {
                let picked = self.pick(response.hover_pos(), place, path, size);
                if picked != self.picked {
                    // The panel, drawn before the image area, shows it in
                    // the next frame.
                    self.picked = picked;
                    ctx.request_repaint();
                }
            }
            if let Some(crop) = &mut self.crop {
                crate::ui::crop::frame(crop, &response, &painter, place, self.view.rotated(size));
            } else if let Some(a) = &mut self.annotating {
                crate::ui::annotate::overlay(a, &response, &painter, place, self.view.rotated(size), self.saving.is_some());
            } else if self.view.pannable(size, rect, ppp).contains(&true) && response.hovered() {
                ctx.set_cursor_icon(if response.dragged() {
                    egui::CursorIcon::Grabbing
                } else {
                    egui::CursorIcon::Grab
                });
            }
        } else if self.current.is_none() && self.scan.is_none() && self.dir.is_none() {
            self.start_screen(ui, rect);
        } else {
            let text = match (&self.current, self.current.as_ref().and_then(|c| self.cache.get(c))) {
                (Some(_), Some(Slot::Failed(e))) => Some(tr!(format!("Cannot open the image\n\n{e}"), format!("Не удалось открыть изображение\n\n{e}"))),
                (None, _) if self.scan.is_none() => Some(tr!("No images in this folder".into(), "В этой папке нет изображений".into())),
                _ => None,
            };
            if let Some(text) = text {
                painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), ink_on(self.background));
            }
        }

        if waiting {
            let late = self.current_since.elapsed() > SPINNER_DELAY;
            if late {
                let r = Rect::from_center_size(rect.right_bottom() - egui::vec2(28.0, 28.0), egui::vec2(24.0, 24.0));
                egui::Spinner::new().color(ink_on(self.background)).paint_at(ui, r);
            } else {
                ctx.request_repaint_after(SPINNER_DELAY);
            }
        }

        let cropping = self.crop.is_some() || self.annotating.is_some();
        if crate::input::double_clicked(&response) && self.image_clicked && !cropping {
            self.clicked.push(Cmd::Gallery);
        }
        if response.clicked() {
            self.image_clicked = true;
        }
        if response.middle_clicked() {
            self.clicked.push(Cmd::FullScreen);
        }
        // Windows sends the wheel to the window under the pointer, so it
        // browses from anywhere in the window, but not under a menu or a
        // dialog.
        let modal_open = self.modal_open();
        if !modal_open && !egui::Popup::is_any_open(&ctx) {
            let (browse, zoom) = self.wheel.read(&ctx);
            // Wheel up: the previous image; not while cropping.
            let browse = if cropping { 0 } else { browse };
            for _ in 0..browse.unsigned_abs() {
                self.clicked.push(if browse > 0 { Cmd::Prev } else { Cmd::Next });
            }
            if zoom != 0
                && let Some((_, picture)) = &self.shown
            {
                let anchor = ctx
                    .pointer_latest_pos()
                    .filter(|p| rect.contains(*p) && !nav_at.is_some_and(|n: Rect| n.contains(*p)))
                    .unwrap_or(rect.center());
                for _ in 0..zoom.unsigned_abs() {
                    self.view.zoom_step(zoom > 0, picture.size(), rect, ppp, anchor);
                }
            }
        }
        let menu = match nav_response {
            Some(nav) => response.union(nav),
            None => response,
        };
        if menu.secondary_clicked() {
            self.menu_picked = self.picked;
        }
        if !cropping {
            crate::ui::context_menu(&menu, |ui| self.context_menu(ui));
        }
    }

    /// The navigator at `nav` pressed or dragged: the point under the
    /// pointer goes to the centre of the window (a window grabbed keeps
    /// where it was grabbed). Returns the image's place after it.
    #[allow(clippy::too_many_arguments)]
    fn navigate(
        &mut self,
        ctx: &egui::Context,
        ui: &egui::Ui,
        nav: Rect,
        place: Rect,
        size: Vec2,
        area: Rect,
        ppp: f32,
    ) -> (Rect, egui::Response) {
        let response = ui.interact(nav.expand(2.0), ui.id().with("navigator"), Sense::CLICK | Sense::DRAG);
        let window = view::navigator_window(place, area, nav);
        let pressed = response.is_pointer_button_down_on() && ctx.input(|i| i.pointer.primary_down());
        let mut place = place;
        match response.interact_pointer_pos().filter(|_| pressed) {
            Some(p) => {
                let grab = *self.nav_grab.get_or_insert_with(|| if window.contains(p) { p - window.center() } else { Vec2::ZERO });
                self.view.centre_on(view::navigator_fraction(p - grab, nav), size, area, ppp);
                place = self.view.place(size, area, ppp);
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            None => {
                self.nav_grab = None;
                if let Some(p) = response.hover_pos() {
                    let over = if window.contains(p) { egui::CursorIcon::Grab } else { egui::CursorIcon::PointingHand };
                    ctx.set_cursor_icon(over);
                }
            }
        }
        if response.hovered() || self.nav_grab.is_some() {
            self.nav_active = Instant::now();
        }
        (place, response)
    }

    /// How opaque the navigator is: always whole, unless it hides when
    /// idle (`navigator_hides`): then for a moment after the image moves or
    /// is zoomed, or while it is under the pointer, fading out after.
    fn navigator_alpha(&mut self, ctx: &egui::Context, place: Rect) -> f32 {
        if place != self.nav_place {
            self.nav_place = place;
            self.nav_active = Instant::now();
        }
        if !self.navigator_hides {
            return 1.0;
        }
        let t = self.nav_active.elapsed().as_secs_f32();
        if t < NAVIGATOR_HOLD {
            ctx.request_repaint_after(Duration::from_secs_f32(NAVIGATOR_HOLD - t));
            1.0
        } else if t < NAVIGATOR_HOLD + NAVIGATOR_FADE {
            ctx.request_repaint();
            1.0 - (t - NAVIGATOR_HOLD) / NAVIGATOR_FADE
        } else {
            0.0
        }
    }

    /// The navigator: the whole image (the same texture, at one of its
    /// small mip levels) on a dark ground, the part outside the window
    /// darkened and the window outlined.
    fn paint_navigator(&self, painter: &egui::Painter, picture: &Picture, nav: Rect, place: Rect, area: Rect, alpha: f32) {
        let fade = |c: Color32| c.gamma_multiply(alpha);
        painter.rect_filled(nav.expand(2.0), 3.0, fade(Color32::from_black_alpha(170)));
        view::paint_tinted(painter, picture.texture.id(), nav, self.view.turns, self.view.flip, fade(Color32::WHITE));
        let window = view::navigator_window(place, area, nav).intersect(nav);
        let shade = fade(Color32::from_black_alpha(120));
        let x = window.x_range();
        for r in [
            Rect::from_x_y_ranges(nav.x_range(), nav.top()..=window.top()),
            Rect::from_x_y_ranges(nav.x_range(), window.bottom()..=nav.bottom()),
            Rect::from_x_y_ranges(nav.left()..=x.min, window.y_range()),
            Rect::from_x_y_ranges(x.max..=nav.right(), window.y_range()),
        ] {
            if r.is_positive() {
                painter.rect_filled(r, 0.0, shade);
            }
        }
        // White inside, dark outside: seen on any image.
        let stroke = |w: f32, c: Color32| egui::Stroke::new(w, fade(c));
        painter.rect_stroke(window.expand(1.0), 0.0, stroke(1.0, Color32::from_black_alpha(180)), egui::StrokeKind::Inside);
        painter.rect_stroke(window, 0.0, stroke(1.0, Color32::WHITE), egui::StrokeKind::Inside);
    }

    /// The gallery's thumbnail of the current image and the image's size,
    /// to show while the image is decoded.
    fn placeholder(&self) -> Option<(egui::TextureId, Vec2)> {
        let thumb = self.gallery.as_ref()?.cache.get(self.current.as_ref()?)?;
        let texture = thumb.texture.as_ref()?;
        let size = if thumb.width > 0 && thumb.height > 0 {
            egui::vec2(thumb.width as f32, thumb.height as f32)
        } else {
            egui::vec2(thumb.px[0] as f32, thumb.px[1] as f32)
        };
        Some((texture.id(), size))
    }

    /// Show the cloaked window (see `Cloak`) once a frame of what it waits
    /// for has been presented: called before anything changes in this
    /// frame, so what is true now was painted in the previous one.
    fn uncloak(&mut self, ctx: &egui::Context) {
        let Some(cloak) = &self.cloak else { return };
        let ready = ctx.cumulative_frame_nr() >= cloak.frame
            && (!cloak.maximized || ctx.input(|i| i.viewport().maximized == Some(true)))
            && (!cloak.image || self.current_on_screen());
        if ready || Instant::now() >= cloak.until {
            if let Some(hwnd) = self.hwnd {
                win::cloak(hwnd, false);
            }
            self.cloak = None;
            log::debug!("window uncloaked at {:.0} ms", crate::since_start_ms());
        } else {
            ctx.request_repaint();
        }
    }

    /// The current image, or its error, is what is on screen; with no
    /// current image, the folder being opened has been listed.
    fn current_on_screen(&self) -> bool {
        if self.gallery_open {
            return self.scan.is_none();
        }
        match &self.current {
            None => self.scan.is_none(),
            Some(c) => {
                self.shown.as_ref().is_some_and(|(p, _)| p == c) || matches!(self.cache.get(c), Some(Slot::Failed(_)))
            }
        }
    }

    /// Nothing opened yet: the icon, the name, the version and what to do.
    fn start_screen(&mut self, ui: &mut egui::Ui, rect: Rect) {
        const ICON: f32 = 112.0;
        let icon = crate::ui::app_icon(ui.ctx(), ICON, &mut self.start_icon);
        let ink = ink_on(self.background);
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::top_down(egui::Align::Center)));
        ui.add_space((rect.height() * 0.5 - ICON).max(0.0));
        ui.image((icon.id(), egui::vec2(ICON, ICON)));
        ui.add_space(14.0);
        ui.label(egui::RichText::new("qview").size(30.0).strong().color(ink));
        ui.label(
            egui::RichText::new(tr!(format!("Version {}", crate::VERSION), format!("Версия {}", crate::VERSION)))
                .color(ink.gamma_multiply(0.8)),
        );
        ui.add_space(18.0);
        let (open, gallery) = (crate::keymap::shortcut(Cmd::Open), crate::keymap::shortcut(Cmd::Gallery));
        let hint = match (open.is_empty(), gallery.is_empty()) {
            (false, false) => tr!(
                format!("Open an image with {open} or drop a file here; {gallery} opens the gallery"),
                format!("Откройте изображение: {open} или перетащите файл сюда; {gallery} — галерея")
            ),
            _ => tr!("Open an image or drop a file here", "Откройте изображение или перетащите файл сюда").into(),
        };
        ui.label(egui::RichText::new(hint).color(ink));
    }

    fn update_title(&mut self, ctx: &egui::Context) {
        let title = match (&self.current, &self.dir) {
            (_, Some(_)) if self.gallery_open && self.in_favorites() => format!("{} - qview", tr!("Favorites", "Избранное")),
            (_, Some(dir)) if self.gallery_open => format!("{} - qview", file_name(dir)),
            (Some(p), _) => format!("{} - qview", file_name(p)),
            _ => "qview".into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }
}

/// Screen pixels per texel of a texture `texture_width` wide of an image
/// `width` wide shown at `scale` (screen pixels per pixel of the file):
/// larger when the texture is shrunk, smaller when it is drawn larger than
/// the file (a drawing).
fn texel_scale(scale: f32, width: u32, texture_width: u32) -> f32 {
    scale * width as f32 / texture_width.max(1) as f32
}

/// The notice of `done` of `total` saved so far.
fn batch_progress(batch: Batch, done: usize, total: usize) -> String {
    match batch {
        Batch::Convert => tr!(format!("Converting {done} of {total}…"), format!("Конвертирование: {done} из {total}…")),
        Batch::Metadata => tr!(format!("Removing metadata: {done} of {total}…"), format!("Удаление метаданных: {done} из {total}…")),
        Batch::Options => tr!(format!("Saving {done} of {total}…"), format!("Сохранение: {done} из {total}…")),
    }
}

/// The notice of `done` of `total` files whose dates are changed so far.
fn dates_progress(done: usize, total: usize) -> String {
    tr!(format!("Changing dates: {done} of {total}…"), format!("Изменение дат: {done} из {total}…"))
}

/// The file name of `path` for display.
pub fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        self.right_click.hook(&mut raw_input.events);
    }

    fn ui(&mut self, root_ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = root_ui.ctx().clone();
        let frame_nr = ctx.cumulative_frame_nr();
        if frame_nr == 0 {
            self.loader.set_max_side(ctx.input(|i| i.max_texture_side));
            // The image area of this frame, near enough for the mip level
            // the first texture starts at (`start_level`): the window less
            // the bars; `image_area` then keeps it exact.
            let mut area = ctx.content_rect();
            if !Self::is_fullscreen(&ctx) {
                area.min.y += if self.show_menu_bar { 24.0 } else { 0.0 } + if self.show_toolbar { 32.0 } else { 0.0 };
                area.max.y -= if self.show_status_bar { 24.0 } else { 0.0 };
                area.max.x -= if self.show_info { self.info_width } else { 0.0 };
            }
            self.viewport = area;
        }
        if frame_nr < 8 {
            log::debug!("frame {frame_nr} at {:.0} ms", crate::since_start_ms());
        }
        self.uncloak(&ctx);
        self.hold_close(&ctx);
        // The previous frame, which may have drawn them, is painted.
        crate::texture::delete_dropped();
        // Moved to a monitor of another profile: its colours.
        if let Some(hwnd) = self.hwnd
            && crate::colour::set_monitor(crate::colour::monitor_of(hwnd))
        {
            self.decode_again();
        }

        // A file opened while qview is running (see `instance`).
        let received = crate::instance::take();
        if let Some(path) = received.path {
            self.confirm_delete = None;
            self.open(&ctx, path);
        }
        if received.cloaked {
            self.cloak = Some(Cloak { until: Instant::now() + UNCLOAK_TIMEOUT, maximized: false, image: true, frame: frame_nr + 1 });
            ctx.request_repaint();
        }
        self.poll_watch(&ctx);
        self.poll_scan(&ctx);
        self.poll_props(&ctx);
        self.poll_dups(&ctx);
        self.poll_favorites_gone();
        self.poll_pinned_gone();
        self.poll_decoded(&ctx, frame);
        self.poll_page(&ctx, frame);
        self.detail.poll(&ctx, &self.gl, frame);
        if let Some(gallery) = &mut self.gallery {
            gallery.poll(&self.gl, frame, &ctx);
        }
        self.poll_delete(&ctx);
        self.poll_copy(&ctx);
        self.poll_move(&ctx);
        self.poll_rating();
        self.poll_dates(&ctx);
        self.poll_clipboard(&ctx);
        self.poll_handed();
        self.poll_save(&ctx);
        self.poll_pdf();
        self.poll_opening();
        self.updates.poll();
        // The installer downloaded: the window closes for it, not while an
        // image is cropped or marked (the request waits till then).
        if !self.installing_update && !self.editing_image() && self.updates.take_install_request() {
            self.installing_update = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.handle_drop(&ctx);
        self.sync_shown();

        let modal_open = self.modal_open();
        // Taken in every frame; a dialog's text field pastes for itself.
        let paste = win::take_paste();
        if !modal_open && !egui::Popup::is_any_open(&ctx) {
            // Keys are the viewer's: no widget keeps the focus to take
            // Space or Enter as a click.
            // But the gallery's filter, while it is typed in: the keys are
            // its own then.
            let typing = std::mem::take(&mut self.filter_focused)
                || ctx.memory(|m| m.has_focus(egui::Id::new(crate::ui::gallery::FILTER_ID)))
                || self.annotating.as_ref().is_some_and(|a| a.typing.is_some());
            if let Some(id) = ctx.memory(|m| m.focused()).filter(|_| !typing) {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            if paste && !typing {
                self.run(&ctx, frame, Cmd::Paste);
            }
            let cmds = if typing { Vec::new() } else { crate::input::keys(&ctx, self.key_mode()) };
            for cmd in cmds {
                self.run(&ctx, frame, cmd);
            }
            self.sync_shown();
        }
        self.check_crop();
        self.check_annotate();
        self.complete_current_if_needed(&ctx);
        self.animate(&ctx);
        self.slideshow_tick(&ctx);

        // The gallery keeps its bars in the frames before full screen is
        // left (`enter_gallery`).
        self.fullscreen = Self::is_fullscreen(&ctx);
        let fullscreen = self.fullscreen && !self.gallery_open;
        self.update_histogram(&ctx, self.show_info && !fullscreen);
        self.update_colour(&ctx, self.show_info && !fullscreen);
        self.update_stats(&ctx, self.show_info && !fullscreen);
        if !fullscreen {
            if self.show_menu_bar {
                self.menu_bar(root_ui);
            }
            if self.show_toolbar {
                self.toolbar(root_ui);
            }
            if self.show_status_bar {
                self.status_bar(root_ui);
            }
            if self.show_info {
                self.update_info(&ctx);
                self.info_panel(root_ui);
            }
        }
        // In full screen too: it has the frame's size and buttons.
        if self.crop.is_some() {
            self.crop_bar(root_ui);
        }
        if self.annotating.is_some() {
            self.annotate_bar(root_ui);
            if self.mark_list {
                self.marks_panel(root_ui);
            }
        }
        if self.gallery_open {
            self.gallery_ui(root_ui);
        } else {
            egui::CentralPanel::no_frame().show(root_ui, |ui| self.image_area(ui));
        }
        self.dialogs(&ctx, frame);

        let clicked = std::mem::take(&mut self.clicked);
        if !clicked.is_empty() {
            for cmd in clicked {
                self.run(&ctx, frame, cmd);
            }
            self.sync_shown();
            ctx.request_repaint();
        }
        self.update_wanted();
        self.update_title(&ctx);
        if let Some((_, at)) = &self.notice
            && at.elapsed() < NOTICE_TIME
        {
            ctx.request_repaint_after(NOTICE_TIME - at.elapsed());
        }
    }

    /// The textures are deleted now, while the GL context still lives.
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.end_pdf();
        if self.display_kept {
            win::keep_display(false);
        }
        self.watcher = None;
        self.player = None;
        self.shown = None;
        self.detail = Default::default();
        self.cache.clear();
        self.pending.clear();
        self.partial.clear();
        if let Some(gallery) = &mut self.gallery {
            gallery.clear();
        }
        crate::texture::delete_dropped();
        for program in self.programs.drain().filter_map(|(_, p)| p) {
            program.delete(&self.gl);
        }
        // After eframe's save: the installer starts qview again
        // (`/relaunch=1`, tools/setup.iss).
        if self.installing_update
            && let Err(e) = self.updates.launch_installer()
        {
            log::warn!("{e}");
            win::error_box("qview", &tr!(format!("The update could not be installed.

{e}"), format!("Не удалось установить обновление.

{e}")));
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        storage.set_string(MENU_BAR_KEY, self.show_menu_bar.to_string());
        storage.set_string(TOOLBAR_KEY, self.show_toolbar.to_string());
        storage.set_string(STATUS_BAR_KEY, self.show_status_bar.to_string());
        storage.set_string(ESC_CLOSES_KEY, self.esc_closes.to_string());
        storage.set_string(CONFIRM_DELETE_KEY, self.confirm_deletion.to_string());
        storage.set_string(BACKGROUND_KEY, background_to_hex(self.background));
        storage.set_string(CHECKER_KEY, self.checker.to_string());
        storage.set_string(LINEAR_MIPS_KEY, self.linear_mips.to_string());
        storage.set_string(COLOUR_MODE_KEY, self.colour_mode.name().to_string());
        storage.set_string(FILTER_KEY, self.filter.name().to_string());
        storage.set_string(ZOOM_KEY, self.view.mode.name().unwrap_or("fit").to_string());
        storage.set_string(THUMB_SIZE_KEY, self.thumb_size.round().to_string());
        let presets: Vec<String> = self.mark_presets.iter().map(crate::annotate::Preset::to_line).collect();
        storage.set_string(MARK_PRESETS_KEY, presets.join("\n"));
        storage.set_string(MARK_LIST_KEY, self.mark_list.to_string());
        storage.set_string(SAVE_QUALITY_KEY, self.save_quality.to_string());
        storage.set_string(METADATA_REMOVE_KEY, self.metadata_remove.to_setting());
        storage.set_string(THUMB_COLUMNS_KEY, self.thumb_columns.unwrap_or(0).to_string());
        storage.set_string(TREE_WIDTH_KEY, self.tree_width.round().to_string());
        storage.set_string(INFO_KEY, self.show_info.to_string());
        storage.set_string(FOLDERS_KEY, self.folders_folded.to_string());
        storage.set_string(NAVIGATOR_KEY, self.navigator.to_string());
        storage.set_string(NAVIGATOR_HIDES_KEY, self.navigator_hides.to_string());
        storage.set_string(NAVIGATOR_CORNER_KEY, self.navigator_corner.name().to_string());
        storage.set_string(PATH_FOLLOWS_KEY, self.path_follows_grid.to_string());
        storage.set_string(INFO_WIDTH_KEY, self.info_width.round().to_string());
        storage.set_string(HISTOGRAM_KEY, self.show_histogram.to_string());
        storage.set_string(COLOUR_KEY, self.show_colour.to_string());
        storage.set_string(HISTOGRAM_CHANNELS_KEY, self.histogram_channels.name().to_string());
        storage.set_string(SLIDESHOW_SECONDS_KEY, self.slideshow_seconds.to_string());
        storage.set_string(SLIDESHOW_LOOP_KEY, self.slideshow_loop.to_string());
        storage.set_string(THUMB_FILL_KEY, self.thumb_fill.to_string());
        storage.set_string(THUMB_BADGES_KEY, self.thumb_badges.to_names());
        storage.set_string(THUMB_CACHE_KEY, self.thumb_cache.to_string());
        storage.set_string(THUMB_CACHE_MB_KEY, self.thumb_cache_mb.to_string());
        let aspect = self.thumb_aspect.map_or(AUTO, gallery::aspect_name);
        storage.set_string(THUMB_ASPECT_KEY, aspect.to_string());
        storage.set_string(LANGUAGE_KEY, self.lang.name().to_string());
        storage.set_string(THEME_KEY, self.theme.name().to_string());
        storage.set_string(KEYS_KEY, self.keys.to_setting());
        storage.set_string(SORT_KEY, self.sort.key.name().to_string());
        storage.set_string(SORT_DESCENDING_KEY, self.sort.descending.to_string());
        storage.set_string(FAVORITES_SORT_KEY, self.favorites_sort.key.name().to_string());
        storage.set_string(FAVORITES_SORT_DESCENDING_KEY, self.favorites_sort.descending.to_string());
        storage.set_string(BY_FOLDER_KEY, self.by_folder.to_string());
        let editor = self.editor.clone().unwrap_or(Editor { id: String::new(), name: String::new() });
        storage.set_string(EDITOR_KEY, editor.id);
        storage.set_string(EDITOR_NAME_KEY, editor.name);
        storage.set_string(CHECK_UPDATES_KEY, self.updates.enabled.to_string());
        storage.set_string(LAST_UPDATE_CHECK_KEY, self.updates.last_check.to_string());
        if let Some(r) = self.hwnd.filter(|_| !self.fullscreen).and_then(win::normal_rect) {
            storage.set_string(WINDOW_NORMAL_KEY, format!("{},{},{},{}", r[0], r[1], r[2], r[3]));
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        // The image area has no frame: this is its background. In the
        // gallery, the grid's: it shows through between the panels.
        let color = if self.gallery_open { crate::ui::gallery::GRID_BG.get() } else { self.background };
        color.to_normalized_gamma_f32()
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn background_round_trip() {
        for (c, _) in background_presets() {
            assert_eq!(background_from_hex(&background_to_hex(c)), Some(c));
        }
        assert_eq!(background_to_hex(DEFAULT_BACKGROUND), "#1c1c1c");
        assert_eq!(background_from_hex(" #fff "), Some(Color32::WHITE));
        assert_eq!(background_from_hex("bogus"), None);
    }

    #[test]
    fn ink_contrasts_with_the_background() {
        assert_eq!(ink_on(DEFAULT_BACKGROUND), Color32::from_gray(170));
        assert_eq!(ink_on(Color32::WHITE), Color32::from_gray(70));
    }
}
