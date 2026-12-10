//! Keyboard and mouse wheel as commands; the keys themselves are the
//! user's (`keymap`).
//!
//! Keys are matched by `Event::Key::key`, which egui-winit fills with the
//! logical key or, for a letter of a non-Latin layout, the physical one:
//! `F` works with the Russian layout too. Numpad `*` has no `egui::Key`
//! and arrives only as text. `Ctrl+C` arrives as `Event::Copy` (with Shift
//! held, Copy Image); `Ctrl+V` is watched for by `win::watch_paste`.

use std::sync::atomic::{AtomicBool, Ordering};

use egui::{Event, MouseWheelUnit, PointerButton};

use crate::keymap::{self, Chord, Keymap, Press, Scope};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Arrow {
    Left,
    Right,
    Up,
    Down,
}

/// Where a key moves in the gallery's grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Move {
    Arrow(Arrow),
    PageUp,
    PageDown,
    First,
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Next,
    Prev,
    First,
    Last,
    /// Pans an image larger than the window, otherwise browses.
    Arrow(Arrow),
    ZoomIn,
    ZoomOut,
    Fit,
    /// Fit the window, enlarging a small image too.
    Fill,
    /// Fill the whole window, cropping the edges.
    Cover,
    Actual,
    RotateLeft,
    RotateRight,
    /// Mirror the image as shown left to right (H), or top to bottom (V).
    FlipHorizontal,
    FlipVertical,
    /// Put the image as shown on the clipboard (Ctrl+Shift+C).
    CopyImage,
    /// Make the image as shown the desktop background.
    Wallpaper,
    /// Open Windows' Print Pictures dialog for the image, or those chosen
    /// (Ctrl+P).
    Print,
    /// Type a filter for the gallery's images (Ctrl+F).
    Find,
    /// Open what the clipboard holds: files, a path, an image (Ctrl+V,
    /// Shift+Insert; see `win::watch_paste`).
    Paste,
    /// Pause an animation, or play it on (P).
    Pause,
    /// Show the next frame of an animation (`.`) or the previous one
    /// (`,`), paused.
    NextFrame,
    PrevFrame,
    FullScreen,
    /// Full screen without leaving the gallery (Ctrl+Shift+F there; F
    /// shows the image in full screen).
    WindowFullScreen,
    /// Start a slideshow in full screen, or stop it (Shift+F).
    Slideshow,
    /// Seconds each image of a slideshow stays (the settings).
    SlideshowInterval(u32),
    /// Leaves full screen, or closes the viewer.
    Escape,
    Close,
    Delete,
    /// Rename the current file (F2).
    Rename,
    /// Undo the last rename or save (Ctrl+Z).
    Undo,
    /// Crop the image (C), or stop cropping.
    Crop,
    /// Draw marks over the image (A): frames, arrows, pixelated areas,
    /// text; or stop (asking first when there are marks).
    Annotate,
    /// While marking: what a drag draws (R, E, L, A, D, P, T).
    MarkTool(crate::annotate::Tool),
    /// While marking: the colour of `annotate::COLOURS` (1 to 6).
    MarkColour(u8),
    /// While marking: a step of the size up (]) or down ([).
    MarkSizeStep(bool),
    /// While marking: show or hide the list of the marks (O).
    MarkList,
    /// Save the image turned and cropped over its file (Ctrl+S), and while
    /// cropping with Enter.
    Save,
    /// Save it into a file the user picks (Ctrl+Shift+S).
    SaveAs,
    /// Save As shrunk, in a format, a JPEG at a quality (Ctrl+Alt+S).
    SaveWithOptions,
    /// Remove Metadata's dialog (File menu, the context menus).
    RemoveMetadata,
    /// Change Date Taken's dialog (File menu, the context menus).
    ChangeDates,
    /// Save the images listed, or those chosen in the gallery, as one PDF
    /// (Ctrl+Shift+P).
    SavePdf,
    /// Save as PDF from a context menu: the image clicked, or those
    /// chosen.
    SavePdfOfTargets,
    /// Give up the PDF being made.
    StopPdf,
    /// Open the current image, or those chosen, in the editor chosen last
    /// (Ctrl+E); with none chosen, with Windows' "edit" verb.
    Edit,
    /// Open them in this one of `App::menu_editors` and keep it as the
    /// editor (File → Edit With).
    EditWith(usize),
    /// Pick a program to open them in, kept as the editor.
    EditWithOther,
    /// Pick a program as the editor, opening nothing (the settings).
    ChooseEditor,
    /// Move in the gallery choosing the images on the way (Shift with the
    /// arrows, Page Up/Down, Home and End).
    SelectTo(Move),
    /// Choose every image of the gallery (Ctrl+A).
    SelectAll,
    /// Show the groups of duplicates among the images listed, or the
    /// listing again (View → Find Duplicates).
    Duplicates,
    /// Choose the copies of the originals in the groups of duplicates.
    SelectCopies,
    /// Show or hide this over the gallery's thumbnails (View → Thumbnail
    /// Badges).
    ThumbBadge(crate::gallery::Badge),
    /// Show every badge over the thumbnails, or none.
    ThumbBadgesAll(bool),
    /// Keep the thumbnails qview decodes itself on disk, or no longer
    /// (the settings).
    ThumbCache,
    /// Remove every thumbnail from that cache.
    ClearThumbCache,
    /// Save it in this format beside its file, which stays current (File →
    /// Convert To).
    ConvertTo(crate::edit::Format),
    Copy,
    Open,
    ShowInExplorer,
    Refresh,
    /// Show or hide the menu bar (M).
    ToggleMenuBar,
    ToggleToolbar,
    ToggleStatusBar,
    /// Show or hide the information panel (I).
    Info,
    /// The next images keep the zoom and the panning, or no longer do.
    KeepZoom,
    /// Show the navigator over a zoomed image, or not (N).
    Navigator,
    /// The navigator shows only while the view changes, or always.
    NavigatorHides,
    /// The navigator goes into this corner of the image area.
    NavigatorCorner(crate::view::Corner),
    /// Average the mip levels in linear light, or as stored (the
    /// settings); the decoded images are decoded again.
    LinearMips,
    /// Convert the images' colours so (the settings); the decoded images
    /// and the thumbnails are made again.
    ColourMode(crate::colour::Mode),
    /// Sort the folder by this (View → Sort), in the same direction.
    SortBy(crate::folder::SortKey),
    /// Reverse the order of the folder.
    SortDescending,
    /// The settings window on its Keyboard shortcuts page (K).
    Shortcuts,
    /// The settings window (Ctrl+,).
    Settings,
    About,
    /// Opens the gallery, or leaves it for the selected image.
    Gallery,
    /// Open the sub-folder whose cell has the gallery's cursor (Enter and
    /// G there; the Open item of its menu).
    OpenFolder,
    /// A page of the gallery up or down (Page Up / Page Down there).
    PageUp,
    PageDown,
    /// The gallery's previous or next folder in its history (Alt+← and
    /// Alt+→ there, the mouse's side buttons), and the folder above.
    Back,
    Forward,
    Up,
    /// Mark the current image as a favourite, or unmark it (S).
    Favorite,
    /// Give the current image, or those chosen, a rating of so many stars
    /// (Ctrl+0 to Ctrl+5; 0 takes it away).
    Rate(u8),
    /// List the favourites in the gallery.
    Favorites,
    /// The favourites to the clipboard, as files.
    CopyFavorites,
    /// The favourites to a folder the user picks.
    CopyFavoritesTo,
    /// Forget them all, once the user says so.
    ClearFavorites,
    /// Unpin every folder from Quick Access, once the user says so.
    UnpinAll,
    /// List the folder of the current image alone, from the favourites or
    /// the sub-folders, the image staying current.
    GoToFolder,
    /// Show Quick Access, the pinned folders, in the gallery.
    QuickAccess,
    /// Move the current image, or those chosen, into the pinned folder
    /// with this key (Alt+1 to Alt+9), or copy them there (Shift+Alt).
    MoveTo(u8),
    CopyTo(u8),
    /// Move them, or copy them, into a folder of the Move to Folder menu's
    /// list (the parent folder and the sub-folders of the image's folder,
    /// `App::menu_folders`), by its index there.
    MoveToListed(usize),
    CopyToListed(usize),
    /// Move them, or copy them, into a new folder, named in a dialog
    /// (Alt+N, Shift+Alt+N).
    MoveToNew,
    CopyToNew,
    /// Move them, or copy them, into a folder picked in a dialog.
    MoveToOther,
    CopyToOther,
    /// Make a folder in the folder shown, named in a dialog (Ctrl+Shift+N
    /// in the gallery, as in Explorer).
    NewFolder,
}

/// Where the keys go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Viewer,
    Gallery,
    /// The gallery with a sub-folder's cell under the cursor: Enter and G
    /// open it, not the image.
    GalleryFolder,
    Crop,
    /// Marks being drawn (`annotate`).
    Annotate,
    /// A slideshow: Space pauses it instead of browsing.
    Slideshow,
}

impl Mode {
    /// The keys' scope whose actions come first in this mode.
    fn scope(self) -> Scope {
        match self {
            Mode::Viewer => Scope::Everywhere,
            Mode::Gallery | Mode::GalleryFolder => Scope::Gallery,
            Mode::Crop => Scope::Crop,
            Mode::Annotate => Scope::Marks,
            Mode::Slideshow => Scope::Slideshow,
        }
    }
}

/// The command of `chord` in `mode` with the keys of `map`; `repeat` is
/// set for the presses of a held key, which only browse, pan, zoom and
/// step. The fixed keys (`keymap::fixed_reason`) come first: Alt+1…9 into
/// the pinned folders (with Shift copying; not Ctrl+Alt, which is AltGr in
/// some layouts), 1–6 the marks' colours, Shift with the moving keys in the
/// gallery.
pub fn command(map: &Keymap, mode: Mode, chord: Chord, repeat: bool) -> Option<Cmd> {
    let gallery = matches!(mode, Mode::Gallery | Mode::GalleryFolder);
    if let Press::Key(key) = chord.press {
        if chord.alt && !chord.ctrl && !repeat
            && let Some(n) = keymap::digit(key)
        {
            return Some(if chord.shift { Cmd::CopyTo(n) } else { Cmd::MoveTo(n) });
        }
        let plain = !chord.ctrl && !chord.alt && !chord.shift;
        if mode == Mode::Annotate && plain && !repeat
            && let Some(n) = keymap::digit(key).filter(|&n| usize::from(n) <= crate::annotate::COLOURS.len())
        {
            return Some(Cmd::MarkColour(n - 1));
        }
        if gallery && chord.shift && !chord.ctrl && !chord.alt
            && let Some(to) = keymap::gallery_move(key)
        {
            return Some(Cmd::SelectTo(to));
        }
    }
    let action = map.action_in(mode.scope(), chord)?;
    if repeat && !action.repeats() {
        return None;
    }
    Some(match action.cmd() {
        Cmd::Gallery if mode == Mode::GalleryFolder => Cmd::OpenFolder,
        cmd => cmd,
    })
}

/// Commands of this frame's key presses in `mode`, by the keys in use
/// (`keymap::publish`).
pub fn keys(ctx: &egui::Context, mode: Mode) -> Vec<Cmd> {
    keymap::with_current(|map| {
        ctx.input(|i| {
            i.events
                .iter()
                .filter_map(|e| match e {
                    // Numpad `*` has no key of its own.
                    Event::Text(t) if t == "*" => Some(Cmd::Fit),
                    _ => {
                        let (chord, repeat) = Chord::of_event(e, i.modifiers)?;
                        command(map, mode, chord, repeat)
                    }
                })
                .collect()
        })
    })
}

/// A double click on `response`. egui counts a click soon after a double
/// click as a triple click, which is not a double click: a click that
/// selects a thumbnail followed at once by a double click on it would be
/// lost. Any click of a series after the first counts here, except a left
/// click right after a right one ([`RightClick`]): egui counts the clicks
/// of every button together, so closing a cell's context menu with a click
/// on the cell opened the image.
pub fn double_clicked(response: &egui::Response) -> bool {
    (response.double_clicked() || response.triple_clicked()) && !AFTER_RIGHT.load(Ordering::Relaxed)
}

/// The left click of this frame came right after a right click.
static AFTER_RIGHT: AtomicBool = AtomicBool::new(false);

/// The right button's press, held back until it is let go (`App`'s
/// `raw_input_hook`). egui counts a press and a release as a click only
/// within 6 points and 0.8 s, so a right click with the mouse on the move,
/// or held a moment, opened no context menu. As Windows does
/// (WM_CONTEXTMENU on the button's release), egui gets the press together
/// with the release, where the button is let go: always a click there.
/// Nothing in qview drags with the right button.
#[derive(Default)]
pub struct RightClick {
    held: bool,
    /// The last click was the right button's (for [`double_clicked`]).
    right_last: bool,
}

impl RightClick {
    pub fn hook(&mut self, events: &mut Vec<Event>) {
        let wanted = |e: &Event| {
            matches!(
                e,
                Event::PointerButton { button: PointerButton::Primary | PointerButton::Secondary, .. }
                    | Event::PointerGone
                    | Event::WindowFocused(false)
            )
        };
        if !events.iter().any(wanted) {
            return;
        }
        let mut out = Vec::with_capacity(events.len() + 1);
        for e in events.drain(..) {
            match e {
                Event::PointerButton { button: PointerButton::Secondary, pressed: true, .. } => self.held = true,
                // The release may go to another window (Alt+Tab with the
                // button held); a later one alone is no click.
                Event::PointerGone | Event::WindowFocused(false) => {
                    self.held = false;
                    out.push(e);
                }
                Event::PointerButton { pos, button: PointerButton::Secondary, pressed: false, modifiers } if self.held => {
                    self.held = false;
                    self.right_last = true;
                    out.push(Event::PointerButton { pos, button: PointerButton::Secondary, pressed: true, modifiers });
                    out.push(e);
                }
                Event::PointerButton { button: PointerButton::Primary, pressed: false, .. } => {
                    AFTER_RIGHT.store(std::mem::take(&mut self.right_last), Ordering::Relaxed);
                    out.push(e);
                }
                e => out.push(e),
            }
        }
        *events = out;
    }
}

/// Mouse wheel notches, counted whole across frames: a precise wheel or a
/// touchpad sends fractions.
#[derive(Default)]
pub struct Wheel {
    browse: f32,
    zoom: f32,
}

/// Points of touchpad scrolling that count as one notch.
const POINTS_PER_NOTCH: f32 = 50.0;

impl Wheel {
    /// Whole notches of this frame: `(browse, zoom)`, positive away from
    /// the user (up). Ctrl turns browsing into zooming.
    pub fn read(&mut self, ctx: &egui::Context) -> (i32, i32) {
        ctx.input(|i| {
            for e in &i.events {
                if let Event::MouseWheel { unit, delta, modifiers, .. } = e {
                    let notches = match unit {
                        MouseWheelUnit::Point => delta.y / POINTS_PER_NOTCH,
                        MouseWheelUnit::Line | MouseWheelUnit::Page => delta.y,
                    };
                    let acc = if modifiers.ctrl { &mut self.zoom } else { &mut self.browse };
                    // Turning the other way starts afresh.
                    if *acc * notches < 0.0 {
                        *acc = 0.0;
                    }
                    *acc += notches;
                }
            }
        });
        let take = |acc: &mut f32| {
            let whole = acc.trunc();
            *acc -= whole;
            whole as i32
        };
        (take(&mut self.browse), take(&mut self.zoom))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use egui::{Key, Modifiers};

    const NONE: Modifiers = Modifiers::NONE;
    const CTRL: Modifiers = Modifiers::CTRL;
    const SHIFT: Modifiers = Modifiers::SHIFT;
    const ALT: Modifiers = Modifiers::ALT;

    /// The command of a key press in `mode` with the default keys.
    fn viewer(mode: Mode, key: Key, m: Modifiers, repeat: bool) -> Option<Cmd> {
        command(&Keymap::default(), mode, Chord::of_key(key, m)?, repeat)
    }

    #[test]
    fn right_press_waits_for_release() {
        let button = |x: f32, pressed: bool| Event::PointerButton {
            pos: egui::pos2(x, 0.0),
            button: PointerButton::Secondary,
            pressed,
            modifiers: NONE,
        };
        let moved = |x: f32| Event::PointerMoved(egui::pos2(x, 0.0));
        let mut right = RightClick::default();
        let mut events = vec![moved(10.0), button(10.0, true)];
        right.hook(&mut events);
        assert_eq!(events, vec![moved(10.0)]);
        let mut events = vec![moved(40.0)];
        right.hook(&mut events);
        assert_eq!(events, vec![moved(40.0)]);
        // Pressed and let go where the button is released.
        let mut events = vec![moved(50.0), button(50.0, false)];
        right.hook(&mut events);
        assert_eq!(events, vec![moved(50.0), button(50.0, true), button(50.0, false)]);
        // A release with no press seen is passed on as it is.
        let mut events = vec![button(50.0, false)];
        right.hook(&mut events);
        assert_eq!(events, vec![button(50.0, false)]);
        // Other buttons are untouched.
        let mut events = vec![Event::PointerButton {
            pos: egui::pos2(0.0, 0.0),
            button: PointerButton::Primary,
            pressed: true,
            modifiers: NONE,
        }];
        let before = events.clone();
        right.hook(&mut events);
        assert_eq!(events, before);
        // A press whose release went to another window is forgotten.
        let mut events = vec![button(60.0, true), Event::WindowFocused(false)];
        right.hook(&mut events);
        let mut events = vec![button(60.0, false)];
        right.hook(&mut events);
        assert_eq!(events, vec![button(60.0, false)]);
    }

    /// A left click right after a right click is no double click; the
    /// next left click of the series is.
    #[test]
    fn left_after_right_is_no_double_click() {
        let click = |button: PointerButton| {
            [true, false].map(|pressed| Event::PointerButton { pos: egui::pos2(5.0, 5.0), button, pressed, modifiers: NONE })
        };
        let mut right = RightClick::default();
        let mut after = Vec::new();
        for button in [PointerButton::Secondary, PointerButton::Primary, PointerButton::Primary] {
            let mut events = click(button).to_vec();
            right.hook(&mut events);
            after.push(AFTER_RIGHT.load(Ordering::Relaxed));
        }
        assert_eq!(after, [false, true, false]);
    }

    #[test]
    fn key_bindings() {
        let command = |key, m, repeat| viewer(Mode::Viewer, key, m, repeat);
        let gallery_command = |key, m, repeat| viewer(Mode::Gallery, key, m, repeat);
        let slideshow_command = |key, m, repeat| viewer(Mode::Slideshow, key, m, repeat);
        let annotate_command = |key, m, repeat| viewer(Mode::Annotate, key, m, repeat);
        let crop_command = |key, m, repeat| viewer(Mode::Crop, key, m, repeat);
        assert_eq!(command(Key::Space, NONE, false), Some(Cmd::Next));
        assert_eq!(command(Key::Backspace, NONE, false), Some(Cmd::Prev));
        assert_eq!(command(Key::ArrowRight, CTRL, false), Some(Cmd::Next));
        assert_eq!(command(Key::ArrowRight, CTRL | ALT, false), Some(Cmd::RotateRight));
        assert_eq!(command(Key::ArrowLeft, NONE, false), Some(Cmd::Arrow(Arrow::Left)));
        // `+` is typed with Shift on the main keyboard.
        assert_eq!(command(Key::Plus, SHIFT, false), Some(Cmd::ZoomIn));
        assert_eq!(command(Key::Slash, NONE, false), Some(Cmd::Actual));
        assert_eq!(command(Key::Num1, NONE, false), Some(Cmd::Actual));
        assert_eq!(command(Key::Num2, NONE, false), Some(Cmd::Fit));
        assert_eq!(command(Key::Num3, NONE, false), Some(Cmd::Fill));
        assert_eq!(command(Key::Num4, NONE, false), Some(Cmd::Cover));
        // Ctrl with a digit rates, 0 taking the rating away.
        assert_eq!(command(Key::Num1, CTRL, false), Some(Cmd::Rate(1)));
        assert_eq!(command(Key::Num0, CTRL, false), Some(Cmd::Rate(0)));
        assert_eq!(command(Key::Num6, CTRL, false), None);
        // Into the pinned folders, in the gallery too; not when held.
        assert_eq!(command(Key::Num1, ALT, false), Some(Cmd::MoveTo(1)));
        assert_eq!(command(Key::Num9, ALT | SHIFT, false), Some(Cmd::CopyTo(9)));
        assert_eq!(gallery_command(Key::Num5, ALT, false), Some(Cmd::MoveTo(5)));
        assert_eq!(command(Key::Num1, ALT, true), None);
        assert_eq!(command(Key::Num1, CTRL | ALT, false), None);
        assert_eq!(command(Key::Num0, ALT, false), None);
        assert_eq!(command(Key::N, ALT, false), Some(Cmd::MoveToNew));
        assert_eq!(command(Key::N, ALT | SHIFT, false), Some(Cmd::CopyToNew));
        assert_eq!(gallery_command(Key::N, ALT, false), Some(Cmd::MoveToNew));
        assert_eq!(command(Key::N, ALT, true), None);
        assert_eq!(command(Key::N, CTRL | ALT, false), None);
        assert_eq!(gallery_command(Key::N, CTRL | SHIFT, false), Some(Cmd::NewFolder));
        assert_eq!(gallery_command(Key::N, CTRL | SHIFT, true), None);
        assert_eq!(command(Key::N, CTRL | SHIFT, false), None);
        assert_eq!(command(Key::OpenBracket, NONE, false), Some(Cmd::RotateLeft));
        assert_eq!(command(Key::H, NONE, false), Some(Cmd::FlipHorizontal));
        assert_eq!(command(Key::V, NONE, false), Some(Cmd::FlipVertical));
        assert_eq!(command(Key::V, CTRL, false), None);
        assert_eq!(command(Key::P, NONE, false), Some(Cmd::Pause));
        assert_eq!(command(Key::P, CTRL, false), Some(Cmd::Print));
        assert_eq!(command(Key::P, CTRL | SHIFT, false), Some(Cmd::SavePdf));
        assert_eq!(gallery_command(Key::P, CTRL | SHIFT, false), Some(Cmd::SavePdf));
        assert_eq!(command(Key::I, NONE, false), Some(Cmd::Info));
        assert_eq!(command(Key::N, NONE, false), Some(Cmd::Navigator));
        assert_eq!(command(Key::N, NONE, true), None);
        assert_eq!(command(Key::M, NONE, false), Some(Cmd::ToggleMenuBar));
        assert_eq!(command(Key::M, NONE, true), None);
        assert_eq!(command(Key::F, SHIFT, false), Some(Cmd::Slideshow));
        assert_eq!(slideshow_command(Key::Space, NONE, false), Some(Cmd::Pause));
        assert_eq!(slideshow_command(Key::Space, NONE, true), None);
        assert_eq!(slideshow_command(Key::PageDown, NONE, false), Some(Cmd::Next));
        assert_eq!(command(Key::Slash, NONE, false), Some(Cmd::Actual));
        assert_eq!(gallery_command(Key::Slash, NONE, false), Some(Cmd::Find));
        assert_eq!(command(Key::F, CTRL, false), Some(Cmd::Find));
        assert_eq!(command(Key::Period, NONE, true), Some(Cmd::NextFrame));
        assert_eq!(command(Key::Comma, NONE, true), Some(Cmd::PrevFrame));
        assert_eq!(command(Key::F, NONE, false), Some(Cmd::FullScreen));
        assert_eq!(command(Key::F, CTRL | SHIFT, false), Some(Cmd::FullScreen));
        assert_eq!(command(Key::F, SHIFT, false), Some(Cmd::Slideshow));
        assert_eq!(command(Key::E, SHIFT, false), None);
        assert_eq!(command(Key::Delete, SHIFT, false), None);
        assert_eq!(command(Key::G, NONE, false), Some(Cmd::Gallery));
        assert_eq!(command(Key::Enter, NONE, false), Some(Cmd::Gallery));
        assert_eq!(command(Key::Enter, NONE, true), None);
        assert_eq!(command(Key::L, NONE, false), Some(Cmd::KeepZoom));
        assert_eq!(command(Key::L, NONE, true), None);
        assert_eq!(command(Key::S, NONE, false), Some(Cmd::Favorite));
        assert_eq!(command(Key::S, NONE, true), None);
        assert_eq!(command(Key::S, CTRL, false), Some(Cmd::Save));
        assert_eq!(command(Key::S, CTRL | SHIFT, false), Some(Cmd::SaveAs));
        assert_eq!(command(Key::S, CTRL | ALT, false), Some(Cmd::SaveWithOptions));
        assert_eq!(command(Key::S, CTRL, true), None);
        assert_eq!(command(Key::C, NONE, false), Some(Cmd::Crop));
        assert_eq!(command(Key::A, NONE, false), Some(Cmd::Annotate));
        assert_eq!(command(Key::A, NONE, true), None);
        use crate::annotate::Tool;
        assert_eq!(annotate_command(Key::A, NONE, false), Some(Cmd::MarkTool(Tool::Arrow)));
        assert_eq!(annotate_command(Key::P, NONE, false), Some(Cmd::MarkTool(Tool::Pixelate)));
        assert_eq!(annotate_command(Key::L, NONE, false), Some(Cmd::MarkTool(Tool::Line)));
        assert_eq!(annotate_command(Key::D, NONE, false), Some(Cmd::MarkTool(Tool::Pen)));
        assert_eq!(annotate_command(Key::Num1, NONE, false), Some(Cmd::MarkColour(0)));
        assert_eq!(annotate_command(Key::Num6, NONE, false), Some(Cmd::MarkColour(5)));
        assert_eq!(annotate_command(Key::Num7, NONE, false), command(Key::Num7, NONE, false));
        assert_eq!(annotate_command(Key::CloseBracket, NONE, false), Some(Cmd::MarkSizeStep(true)));
        assert_eq!(annotate_command(Key::O, NONE, false), Some(Cmd::MarkList));
        assert_eq!(annotate_command(Key::Enter, NONE, false), Some(Cmd::Save));
        assert_eq!(annotate_command(Key::Z, CTRL, false), Some(Cmd::Undo));
        assert_eq!(annotate_command(Key::S, CTRL, false), Some(Cmd::Save));
        assert_eq!(command(Key::E, CTRL, false), Some(Cmd::Edit));
        assert_eq!(command(Key::C, SHIFT, false), None);
        assert_eq!(crop_command(Key::Enter, NONE, false), Some(Cmd::Save));
        assert_eq!(crop_command(Key::Enter, NONE, true), None);
        assert_eq!(crop_command(Key::Escape, NONE, false), Some(Cmd::Escape));
    }

    #[test]
    fn gallery_keys() {
        let command = |key, m, repeat| viewer(Mode::Viewer, key, m, repeat);
        let gallery_command = |key, m, repeat| viewer(Mode::Gallery, key, m, repeat);
        assert_eq!(gallery_command(Key::PageDown, NONE, true), Some(Cmd::PageDown));
        assert_eq!(gallery_command(Key::PageUp, NONE, false), Some(Cmd::PageUp));
        assert_eq!(gallery_command(Key::ArrowDown, NONE, false), Some(Cmd::Arrow(Arrow::Down)));
        assert_eq!(gallery_command(Key::Enter, NONE, false), Some(Cmd::Gallery));
        assert_eq!(gallery_command(Key::F, NONE, false), Some(Cmd::FullScreen));
        assert_eq!(gallery_command(Key::F, CTRL | SHIFT, false), Some(Cmd::WindowFullScreen));
        assert_eq!(command(Key::PageDown, NONE, false), Some(Cmd::Next));
        assert_eq!(gallery_command(Key::ArrowLeft, ALT, false), Some(Cmd::Back));
        assert_eq!(gallery_command(Key::ArrowRight, ALT, false), Some(Cmd::Forward));
        assert_eq!(gallery_command(Key::ArrowUp, ALT, false), Some(Cmd::Up));
        assert_eq!(gallery_command(Key::ArrowLeft, ALT, true), None);
        assert_eq!(gallery_command(Key::Backspace, NONE, false), Some(Cmd::Back));
        assert_eq!(gallery_command(Key::Backspace, NONE, true), None);
        assert_eq!(gallery_command(Key::ArrowLeft, CTRL | ALT, false), Some(Cmd::RotateLeft));
        assert_eq!(command(Key::ArrowLeft, ALT, false), None);
        assert_eq!(gallery_command(Key::ArrowDown, SHIFT, true), Some(Cmd::SelectTo(Move::Arrow(Arrow::Down))));
        assert_eq!(gallery_command(Key::End, SHIFT, false), Some(Cmd::SelectTo(Move::Last)));
        assert_eq!(gallery_command(Key::A, CTRL, false), Some(Cmd::SelectAll));
        assert_eq!(command(Key::A, CTRL, false), None);
    }

    #[test]
    fn held_keys_repeat_only_browsing_and_zoom() {
        let command = |key, m, repeat| viewer(Mode::Viewer, key, m, repeat);
        assert_eq!(command(Key::PageDown, NONE, true), Some(Cmd::Next));
        assert_eq!(command(Key::Minus, NONE, true), Some(Cmd::ZoomOut));
        assert_eq!(command(Key::F, NONE, true), None);
        assert_eq!(command(Key::Delete, NONE, true), None);
        assert_eq!(command(Key::F1, NONE, false), Some(Cmd::About));
        assert_eq!(command(Key::K, NONE, false), Some(Cmd::Shortcuts));
        assert_eq!(command(Key::K, NONE, true), None);
        assert_eq!(command(Key::F2, NONE, false), Some(Cmd::Rename));
        assert_eq!(command(Key::F2, NONE, true), None);
        assert_eq!(command(Key::Z, Modifiers::CTRL, false), Some(Cmd::Undo));
        assert_eq!(command(Key::Z, NONE, false), None);
        assert_eq!(command(Key::Escape, NONE, true), None);
        assert_eq!(command(Key::Comma, CTRL, false), Some(Cmd::Settings));
    }

    #[test]
    fn folder_cells_and_side_buttons() {
        let map = Keymap::default();
        let enter = Chord::new(Press::Key(Key::Enter), NONE);
        assert_eq!(command(&map, Mode::GalleryFolder, enter, false), Some(Cmd::OpenFolder));
        let back = Chord::of_button(PointerButton::Extra1, NONE).unwrap();
        assert_eq!(command(&map, Mode::Gallery, back, false), Some(Cmd::Back));
        assert_eq!(command(&map, Mode::Viewer, back, false), None);
    }

    #[test]
    fn changed_keys_are_used() {
        let mut map = Keymap::default();
        let j = Chord::new(Press::Key(Key::J), NONE);
        map.assign(keymap::Action::Next, None, j);
        assert_eq!(command(&map, Mode::Viewer, j, false), Some(Cmd::Next));
        assert_eq!(command(&map, Mode::Gallery, j, true), Some(Cmd::Next));
    }
}
