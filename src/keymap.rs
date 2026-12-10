//! The keys as the user set them, after MetalMPV's: the actions a key can
//! do, the keys (`Chord`s) each has by default, the user's changes kept in
//! the settings (`keys`), and the labels the menus and tooltips show.
//!
//! An action belongs to a `Scope`: `Everywhere` (the viewer's keys, which
//! the gallery, cropping, marking and a slideshow fall back to), or one of
//! those, whose own keys come first there (Enter saves while cropping, Space
//! pauses a slideshow, Page Up is a page of the gallery). A chord is unique
//! within a scope; the same chord in another scope overrides it there.
//!
//! Only the changes are kept (`Keymap::to_setting`): an action not named
//! there has its default keys, so a new action of a later version gets its
//! keys even where others were changed. A few keys are fixed
//! (`fixed_reason`): Ctrl+V and Shift+Insert paste, Alt+1…9 and
//! Shift+Alt+1…9 move and copy into the pinned folders, 1–6 choose the
//! marks' colours, Shift with the moving keys chooses in the gallery.

use std::sync::{LazyLock, RwLock};

use egui::{Key, Modifiers, PointerButton};

use crate::annotate::Tool;
use crate::input::{Arrow, Cmd};

/// What a chord presses: a key, or a side button of the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Press {
    Key(Key),
    /// The mouse's back button (egui's `Extra1`).
    MouseBack,
    /// The mouse's forward button (egui's `Extra2`).
    MouseForward,
}

/// A key or a side button with the modifiers held.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Chord {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub press: Press,
}

impl Chord {
    const fn key(key: Key) -> Self {
        Self::of(Press::Key(key), false, false, false)
    }

    const fn ctrl(key: Key) -> Self {
        Self::of(Press::Key(key), true, false, false)
    }

    const fn shift(key: Key) -> Self {
        Self::of(Press::Key(key), false, false, true)
    }

    const fn alt(key: Key) -> Self {
        Self::of(Press::Key(key), false, true, false)
    }

    const fn ctrl_shift(key: Key) -> Self {
        Self::of(Press::Key(key), true, false, true)
    }

    const fn ctrl_alt(key: Key) -> Self {
        Self::of(Press::Key(key), true, true, false)
    }

    const fn of(press: Press, ctrl: bool, alt: bool, shift: bool) -> Self {
        Self { ctrl, alt, shift, press }
    }

    pub fn new(press: Press, m: Modifiers) -> Self {
        Self::of(press, m.command || m.ctrl, m.alt, m.shift)
    }

    /// The chord of a key press, unless the key is a modifier itself
    /// (egui-winit passes the physical Shift, Ctrl and Alt as keys).
    pub fn of_key(key: Key, m: Modifiers) -> Option<Self> {
        let modifier = matches!(
            key,
            Key::ShiftLeft | Key::ShiftRight | Key::ControlLeft | Key::ControlRight | Key::AltLeft | Key::AltRight | Key::SuperLeft | Key::SuperRight
        );
        (!modifier).then(|| Self::new(Press::Key(key), m))
    }

    /// The chord of a press of the mouse's side button.
    pub fn of_button(button: PointerButton, m: Modifiers) -> Option<Self> {
        let press = match button {
            PointerButton::Extra1 => Press::MouseBack,
            PointerButton::Extra2 => Press::MouseForward,
            _ => return None,
        };
        Some(Self::new(press, m))
    }

    /// The chord of a press in `event`, `modifiers` held, and whether it is
    /// a held key's repeat. egui-winit turns `Ctrl+C` (with any other
    /// modifiers) and `Ctrl+Insert` into `Copy`, and `Ctrl+X` and
    /// `Shift+Delete` into `Cut`, with no key event: the modifiers held tell
    /// them apart, but for `Ctrl+Insert`, taken for `Ctrl+C`. `Ctrl+V` and
    /// `Shift+Insert` paste (`win::watch_paste`), so they are no keys here.
    pub fn of_event(event: &egui::Event, modifiers: Modifiers) -> Option<(Self, bool)> {
        use egui::Event;
        let with_ctrl = Modifiers { ctrl: true, ..modifiers };
        match event {
            Event::Key { key, pressed: true, repeat, modifiers, .. } => Some((Self::of_key(*key, *modifiers)?, *repeat)),
            Event::PointerButton { button, pressed: true, modifiers, .. } => Some((Self::of_button(*button, *modifiers)?, false)),
            Event::Copy => Some((Self::new(Press::Key(Key::C), with_ctrl), false)),
            // Shift+Delete, or Ctrl+X.
            Event::Cut if modifiers.shift && !modifiers.ctrl => Some((Self::new(Press::Key(Key::Delete), modifiers), false)),
            Event::Cut => Some((Self::new(Press::Key(Key::X), with_ctrl), false)),
            _ => None,
        }
    }

    /// As kept in the settings: `Ctrl+Shift+Left`, `Alt+MouseBack`.
    pub fn name(&self) -> String {
        let press = match self.press {
            Press::Key(key) => key.name(),
            Press::MouseBack => "MouseBack",
            Press::MouseForward => "MouseForward",
        };
        self.with_modifiers(press)
    }

    pub fn from_name(name: &str) -> Option<Self> {
        let mut chord = Self::key(Key::Space);
        let mut press = None;
        for part in name.split('+') {
            match part {
                "Ctrl" => chord.ctrl = true,
                "Alt" => chord.alt = true,
                "Shift" => chord.shift = true,
                "MouseBack" => press = Some(Press::MouseBack),
                "MouseForward" => press = Some(Press::MouseForward),
                other => press = Some(Press::Key(Key::from_name(other)?)),
            }
        }
        chord.press = press?;
        Some(chord)
    }

    /// As shown to the user: `Ctrl+←`, `Пробел`.
    pub fn label(&self) -> String {
        let press = match self.press {
            Press::Key(key) => key_label(key),
            Press::MouseBack => tr!("Mouse back", "Мышь назад"),
            Press::MouseForward => tr!("Mouse forward", "Мышь вперёд"),
        };
        self.with_modifiers(press)
    }

    fn with_modifiers(&self, press: &str) -> String {
        let mut s = String::new();
        for (on, name) in [(self.ctrl, "Ctrl+"), (self.shift, "Shift+"), (self.alt, "Alt+")] {
            if on {
                s.push_str(name);
            }
        }
        s.push_str(press);
        s
    }

    /// The chord without Shift: Shift is part of typing `+` and other
    /// symbols, so a symbol key's chord with Shift also finds the one
    /// without (`Keymap::action_in`).
    fn without_shift(self) -> Option<Self> {
        let symbol = matches!(self.press, Press::Key(Key::Plus | Key::Minus | Key::Equals | Key::Slash));
        (self.shift && symbol).then_some(Self { shift: false, ..self })
    }
}

/// A key's name on a keycap.
fn key_label(key: Key) -> &'static str {
    match key {
        Key::ArrowLeft => "←",
        Key::ArrowRight => "→",
        Key::ArrowUp => "↑",
        Key::ArrowDown => "↓",
        Key::Space => tr!("Space", "Пробел"),
        Key::Escape => "Esc",
        Key::PageUp => "Page Up",
        Key::PageDown => "Page Down",
        Key::Minus => "-",
        Key::Backtick => "`",
        Key::OpenBracket => "[",
        Key::CloseBracket => "]",
        _ => key.symbol_or_name(),
    }
}

/// Where an action's keys work.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// The viewer; the other scopes fall back to it.
    Everywhere,
    Gallery,
    Crop,
    Marks,
    Slideshow,
}

/// The parts of the key list.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    Browsing,
    Zoom,
    Image,
    Files,
    Window,
    Gallery,
    Crop,
    Marks,
    Slideshow,
}

impl Group {
    pub const ALL: [Group; 9] =
        [Group::Browsing, Group::Zoom, Group::Image, Group::Files, Group::Window, Group::Gallery, Group::Crop, Group::Marks, Group::Slideshow];

    pub fn title(self) -> &'static str {
        match self {
            Group::Browsing => tr!("Browsing", "Просмотр"),
            Group::Zoom => tr!("Zoom", "Масштаб"),
            Group::Image => tr!("Image", "Изображение"),
            Group::Files => tr!("Files", "Файлы"),
            Group::Window => tr!("Window", "Окно"),
            Group::Gallery => tr!("In the gallery", "В галерее"),
            Group::Crop => tr!("While cropping", "При обрезке"),
            Group::Marks => tr!("While marking", "При пометках"),
            Group::Slideshow => tr!("In a slideshow", "В слайд-шоу"),
        }
    }

    /// A word under the title of the groups whose keys come first in their
    /// place.
    pub fn note(self) -> Option<&'static str> {
        match self {
            Group::Gallery | Group::Crop | Group::Marks | Group::Slideshow => Some(tr!(
                "These come first there; the other keys work as everywhere, as far as they can.",
                "Здесь они важнее остальных; прочие клавиши работают как везде, насколько это возможно."
            )),
            _ => None,
        }
    }

    pub fn scope(self) -> Scope {
        match self {
            Group::Gallery => Scope::Gallery,
            Group::Crop => Scope::Crop,
            Group::Marks => Scope::Marks,
            Group::Slideshow => Scope::Slideshow,
            _ => Scope::Everywhere,
        }
    }
}

macro_rules! actions {
    ($($action:ident $id:literal $group:ident $cmd:expr, [$($chord:expr),*];)*) => {
        /// What a key can do.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum Action {
            $($action,)*
        }

        impl Action {
            pub const ALL: &'static [Action] = &[$(Action::$action,)*];

            /// The name in the settings.
            pub fn id(self) -> &'static str {
                match self {
                    $(Action::$action => $id,)*
                }
            }

            pub fn group(self) -> Group {
                match self {
                    $(Action::$action => Group::$group,)*
                }
            }

            pub fn cmd(self) -> Cmd {
                match self {
                    $(Action::$action => $cmd,)*
                }
            }

            pub fn defaults(self) -> &'static [Chord] {
                match self {
                    $(Action::$action => const { &[$($chord),*] },)*
                }
            }
        }
    };
}

const MOUSE_BACK: Chord = Chord::of(Press::MouseBack, false, false, false);
const MOUSE_FORWARD: Chord = Chord::of(Press::MouseForward, false, false, false);

// The actions of `Everywhere` come first: `shortcut` takes the first
// action of a command for the menus' labels.
actions! {
    Next "next" Browsing Cmd::Next, [Chord::key(Key::PageDown), Chord::key(Key::Space), Chord::ctrl(Key::ArrowRight)];
    Prev "previous" Browsing Cmd::Prev, [Chord::key(Key::PageUp), Chord::key(Key::Backspace), Chord::ctrl(Key::ArrowLeft)];
    First "first" Browsing Cmd::First, [Chord::key(Key::Home)];
    Last "last" Browsing Cmd::Last, [Chord::key(Key::End)];
    Right "right" Browsing Cmd::Arrow(Arrow::Right), [Chord::key(Key::ArrowRight)];
    Left "left" Browsing Cmd::Arrow(Arrow::Left), [Chord::key(Key::ArrowLeft)];
    Up "up" Browsing Cmd::Arrow(Arrow::Up), [Chord::key(Key::ArrowUp)];
    Down "down" Browsing Cmd::Arrow(Arrow::Down), [Chord::key(Key::ArrowDown)];
    Gallery "gallery" Browsing Cmd::Gallery, [Chord::key(Key::G), Chord::key(Key::Enter)];
    ZoomIn "zoom_in" Zoom Cmd::ZoomIn, [Chord::key(Key::Plus), Chord::key(Key::Equals), Chord::ctrl(Key::Plus), Chord::ctrl(Key::Equals)];
    ZoomOut "zoom_out" Zoom Cmd::ZoomOut, [Chord::key(Key::Minus), Chord::ctrl(Key::Minus)];
    Actual "actual_size" Zoom Cmd::Actual, [Chord::key(Key::Num1), Chord::key(Key::Slash)];
    Fit "fit" Zoom Cmd::Fit, [Chord::key(Key::Num2)];
    Fill "fill" Zoom Cmd::Fill, [Chord::key(Key::Num3)];
    Cover "cover" Zoom Cmd::Cover, [Chord::key(Key::Num4)];
    KeepZoom "keep_zoom" Zoom Cmd::KeepZoom, [Chord::key(Key::L)];
    Navigator "navigator" Zoom Cmd::Navigator, [Chord::key(Key::N)];
    RotateLeft "rotate_left" Image Cmd::RotateLeft, [Chord::key(Key::OpenBracket), Chord::ctrl_alt(Key::ArrowLeft)];
    RotateRight "rotate_right" Image Cmd::RotateRight, [Chord::key(Key::CloseBracket), Chord::ctrl_alt(Key::ArrowRight)];
    FlipHorizontal "flip_horizontal" Image Cmd::FlipHorizontal, [Chord::key(Key::H)];
    FlipVertical "flip_vertical" Image Cmd::FlipVertical, [Chord::key(Key::V)];
    Crop "crop" Image Cmd::Crop, [Chord::key(Key::C)];
    Annotate "mark_up" Image Cmd::Annotate, [Chord::key(Key::A)];
    Save "save" Image Cmd::Save, [Chord::ctrl(Key::S)];
    SaveAs "save_as" Image Cmd::SaveAs, [Chord::ctrl_shift(Key::S)];
    SaveWithOptions "save_with_options" Image Cmd::SaveWithOptions, [Chord::ctrl_alt(Key::S)];
    Pause "pause" Image Cmd::Pause, [Chord::key(Key::P)];
    NextFrame "next_frame" Image Cmd::NextFrame, [Chord::key(Key::Period)];
    PrevFrame "previous_frame" Image Cmd::PrevFrame, [Chord::key(Key::Comma)];
    CopyImage "copy_image" Image Cmd::CopyImage, [Chord::ctrl_shift(Key::C)];
    Edit "edit" Image Cmd::Edit, [Chord::ctrl(Key::E)];
    Favorite "favorite" Files Cmd::Favorite, [Chord::key(Key::S)];
    Rate0 "rating_0" Files Cmd::Rate(0), [Chord::ctrl(Key::Num0)];
    Rate1 "rating_1" Files Cmd::Rate(1), [Chord::ctrl(Key::Num1)];
    Rate2 "rating_2" Files Cmd::Rate(2), [Chord::ctrl(Key::Num2)];
    Rate3 "rating_3" Files Cmd::Rate(3), [Chord::ctrl(Key::Num3)];
    Rate4 "rating_4" Files Cmd::Rate(4), [Chord::ctrl(Key::Num4)];
    Rate5 "rating_5" Files Cmd::Rate(5), [Chord::ctrl(Key::Num5)];
    Delete "delete" Files Cmd::Delete, [Chord::key(Key::Delete)];
    Rename "rename" Files Cmd::Rename, [Chord::key(Key::F2)];
    Undo "undo" Files Cmd::Undo, [Chord::ctrl(Key::Z)];
    Copy "copy" Files Cmd::Copy, [Chord::ctrl(Key::C)];
    MoveToNew "move_to_new" Files Cmd::MoveToNew, [Chord::alt(Key::N)];
    CopyToNew "copy_to_new" Files Cmd::CopyToNew, [Chord::of(Press::Key(Key::N), false, true, true)];
    Print "print" Files Cmd::Print, [Chord::ctrl(Key::P)];
    SavePdf "save_pdf" Files Cmd::SavePdf, [Chord::ctrl_shift(Key::P)];
    Open "open" Files Cmd::Open, [Chord::ctrl(Key::O)];
    Find "find" Files Cmd::Find, [Chord::ctrl(Key::F)];
    Refresh "refresh" Files Cmd::Refresh, [Chord::key(Key::F5)];
    FullScreen "full_screen" Window Cmd::FullScreen, [Chord::key(Key::F), Chord::ctrl_shift(Key::F)];
    Slideshow "slideshow" Window Cmd::Slideshow, [Chord::shift(Key::F)];
    MenuBar "menu_bar" Window Cmd::ToggleMenuBar, [Chord::key(Key::M)];
    Toolbar "toolbar" Window Cmd::ToggleToolbar, [Chord::key(Key::T)];
    StatusBar "status_bar" Window Cmd::ToggleStatusBar, [Chord::key(Key::B)];
    Info "information" Window Cmd::Info, [Chord::key(Key::I)];
    Settings "settings" Window Cmd::Settings, [Chord::ctrl(Key::Comma)];
    Shortcuts "shortcuts" Window Cmd::Shortcuts, [Chord::key(Key::K)];
    About "about" Window Cmd::About, [Chord::key(Key::F1)];
    Escape "escape" Window Cmd::Escape, [Chord::key(Key::Escape)];
    Close "close" Window Cmd::Close, [Chord::ctrl(Key::W)];
    GalleryPageUp "gallery_page_up" Gallery Cmd::PageUp, [Chord::key(Key::PageUp)];
    GalleryPageDown "gallery_page_down" Gallery Cmd::PageDown, [Chord::key(Key::PageDown)];
    Back "back" Gallery Cmd::Back, [Chord::alt(Key::ArrowLeft), Chord::key(Key::Backspace), MOUSE_BACK];
    Forward "forward" Gallery Cmd::Forward, [Chord::alt(Key::ArrowRight), MOUSE_FORWARD];
    FolderUp "folder_up" Gallery Cmd::Up, [Chord::alt(Key::ArrowUp)];
    SelectAll "select_all" Gallery Cmd::SelectAll, [Chord::ctrl(Key::A)];
    GalleryFind "gallery_find" Gallery Cmd::Find, [Chord::key(Key::Slash)];
    NewFolder "new_folder" Gallery Cmd::NewFolder, [Chord::ctrl_shift(Key::N)];
    WindowFullScreen "gallery_full_screen" Gallery Cmd::WindowFullScreen, [Chord::ctrl_shift(Key::F)];
    CropSave "crop_save" Crop Cmd::Save, [Chord::key(Key::Enter)];
    MarkRect "mark_frame" Marks Cmd::MarkTool(Tool::Rect), [Chord::key(Key::R)];
    MarkEllipse "mark_ellipse" Marks Cmd::MarkTool(Tool::Ellipse), [Chord::key(Key::E)];
    MarkLine "mark_line" Marks Cmd::MarkTool(Tool::Line), [Chord::key(Key::L)];
    MarkArrow "mark_arrow" Marks Cmd::MarkTool(Tool::Arrow), [Chord::key(Key::A)];
    MarkPen "mark_pen" Marks Cmd::MarkTool(Tool::Pen), [Chord::key(Key::D)];
    MarkPixelate "mark_pixelate" Marks Cmd::MarkTool(Tool::Pixelate), [Chord::key(Key::P)];
    MarkText "mark_text" Marks Cmd::MarkTool(Tool::Text), [Chord::key(Key::T)];
    MarkSmaller "mark_smaller" Marks Cmd::MarkSizeStep(false), [Chord::key(Key::OpenBracket)];
    MarkLarger "mark_larger" Marks Cmd::MarkSizeStep(true), [Chord::key(Key::CloseBracket)];
    MarkList "mark_list" Marks Cmd::MarkList, [Chord::key(Key::O)];
    MarkSave "mark_save" Marks Cmd::Save, [Chord::key(Key::Enter)];
    SlideshowPause "slideshow_pause" Slideshow Cmd::Pause, [Chord::key(Key::Space)];
}

impl Action {
    pub fn scope(self) -> Scope {
        self.group().scope()
    }

    pub fn name(self) -> &'static str {
        match self {
            Action::Next => tr!("Next image", "Следующее изображение"),
            Action::Prev => tr!("Previous image", "Предыдущее изображение"),
            Action::First => tr!("First image", "Первое изображение"),
            Action::Last => tr!("Last image", "Последнее изображение"),
            Action::Right => tr!("Scroll right, or the next image", "Прокрутка вправо или следующее изображение"),
            Action::Left => tr!("Scroll left, or the previous image", "Прокрутка влево или предыдущее изображение"),
            Action::Up => tr!("Scroll up; in the gallery a row up", "Прокрутка вверх; в галерее на ряд выше"),
            Action::Down => tr!("Scroll down; in the gallery a row down", "Прокрутка вниз; в галерее на ряд ниже"),
            Action::Gallery => tr!("Gallery, or the image chosen in it", "Галерея или выбранное в ней изображение"),
            Action::ZoomIn => tr!("Zoom in; in the gallery larger thumbnails", "Увеличить; в галерее крупнее миниатюры"),
            Action::ZoomOut => tr!("Zoom out; in the gallery smaller thumbnails", "Уменьшить; в галерее мельче миниатюры"),
            Action::Actual => tr!("Actual size (100%)", "Реальный размер (100%)"),
            Action::Fit => tr!("Fit image to window", "Вписать в окно"),
            Action::Fill => tr!("Fill the window, enlarging too", "Заполнить окно, с увеличением"),
            Action::Cover => tr!("Fill the entire window, cropping", "Заполнить окно целиком, с обрезкой"),
            Action::KeepZoom => tr!("Keep zoom and position for the next images", "Сохранять масштаб и положение для следующих"),
            Action::Navigator => tr!("Navigator over a zoomed image", "Навигатор над увеличенным изображением"),
            Action::RotateLeft => tr!("Rotate left", "Повернуть влево"),
            Action::RotateRight => tr!("Rotate right", "Повернуть вправо"),
            Action::FlipHorizontal => tr!("Flip horizontally", "Отразить по горизонтали"),
            Action::FlipVertical => tr!("Flip vertically", "Отразить по вертикали"),
            Action::Crop => tr!("Crop", "Обрезать"),
            Action::Annotate => tr!("Mark up", "Пометки"),
            Action::Save => tr!("Save the turned, cropped or marked image", "Сохранить повёрнутое, обрезанное или с пометками"),
            Action::SaveAs => tr!("Save as another file or format", "Сохранить в другой файл или формат"),
            Action::SaveWithOptions => tr!("Save with options: size, format, quality", "Сохранить с параметрами: размер, формат, качество"),
            Action::Pause => tr!("Pause an animation", "Приостановить анимацию"),
            Action::NextFrame => tr!("Next frame of an animation, next page of a file", "Следующий кадр анимации, следующая страница файла"),
            Action::PrevFrame => tr!("Previous frame of an animation, previous page of a file", "Предыдущий кадр анимации, предыдущая страница файла"),
            Action::CopyImage => tr!("Copy the image as shown", "Копировать картинку, как она показана"),
            Action::Edit => tr!("Open in the editor", "Открыть в редакторе"),
            Action::Favorite => tr!("Add to or remove from the favorites", "Добавить в избранное или убрать из него"),
            Action::Rate0 => tr!("Remove the rating", "Снять рейтинг"),
            Action::Rate1 => tr!("Rating: 1 star", "Рейтинг: 1 звезда"),
            Action::Rate2 => tr!("Rating: 2 stars", "Рейтинг: 2 звезды"),
            Action::Rate3 => tr!("Rating: 3 stars", "Рейтинг: 3 звезды"),
            Action::Rate4 => tr!("Rating: 4 stars", "Рейтинг: 4 звезды"),
            Action::Rate5 => tr!("Rating: 5 stars", "Рейтинг: 5 звёзд"),
            Action::Delete => tr!("Move to the Recycle Bin", "Переместить в корзину"),
            Action::Rename => tr!("Rename", "Переименовать"),
            Action::Undo => tr!("Undo the last rename, move, copy, save, rating or date change", "Отменить переименование, перемещение, копирование, сохранение, рейтинг или смену дат"),
            Action::Copy => tr!("Copy the file", "Копировать файл"),
            Action::MoveToNew => tr!("Move into a new folder", "Переместить в новую папку"),
            Action::CopyToNew => tr!("Copy into a new folder", "Копировать в новую папку"),
            Action::Print => tr!("Print", "Печать"),
            Action::SavePdf => tr!("Save the images as one PDF", "Сохранить изображения в один PDF"),
            Action::Open => tr!("Open a file", "Открыть файл"),
            Action::Find => tr!("Filter the gallery by name and properties", "Фильтр галереи по имени и свойствам"),
            Action::Refresh => tr!("Read the image and the folder again", "Перечитать изображение и папку"),
            Action::FullScreen => tr!("Full screen", "Полный экран"),
            Action::Slideshow => tr!("Start or stop a slideshow", "Начать или остановить слайд-шоу"),
            Action::MenuBar => tr!("Menu bar", "Строка меню"),
            Action::Toolbar => tr!("Toolbar", "Панель инструментов"),
            Action::StatusBar => tr!("Status bar", "Строка состояния"),
            Action::Info => tr!("Information panel", "Панель сведений"),
            Action::Settings => tr!("Settings", "Настройки"),
            Action::Shortcuts => tr!("These keys", "Эти клавиши"),
            Action::About => tr!("About qview", "О программе"),
            Action::Escape => tr!(
                "Back: a slideshow, full screen, then the viewer or qview",
                "Назад: слайд-шоу, полный экран, затем просмотр или программа"
            ),
            Action::Close => tr!("Close qview", "Закрыть программу"),
            Action::GalleryPageUp => tr!("A page up", "На страницу вверх"),
            Action::GalleryPageDown => tr!("A page down", "На страницу вниз"),
            Action::Back => tr!("Previous folder", "Предыдущая папка"),
            Action::Forward => tr!("Next folder", "Следующая папка"),
            Action::FolderUp => tr!("Folder above", "Папка уровнем выше"),
            Action::SelectAll => tr!("Choose every image", "Выбрать все изображения"),
            Action::GalleryFind => tr!("Filter by name and properties", "Фильтр по имени и свойствам"),
            Action::NewFolder => tr!("New folder", "Новая папка"),
            Action::WindowFullScreen => tr!("Full screen with the gallery", "Полный экран с галереей"),
            Action::CropSave => tr!("Save the crop", "Сохранить обрезку"),
            Action::MarkRect => tr!("Frame", "Рамка"),
            Action::MarkEllipse => tr!("Ellipse", "Овал"),
            Action::MarkLine => tr!("Line", "Линия"),
            Action::MarkArrow => tr!("Arrow", "Стрелка"),
            Action::MarkPen => tr!("Pen", "Карандаш"),
            Action::MarkPixelate => tr!("Pixelate", "Пикселизация"),
            Action::MarkText => tr!("Text", "Текст"),
            Action::MarkSmaller => tr!("Smaller: line, text or blocks", "Меньше: линия, текст или блоки"),
            Action::MarkLarger => tr!("Larger: line, text or blocks", "Больше: линия, текст или блоки"),
            Action::MarkList => tr!("List of the marks", "Список пометок"),
            Action::MarkSave => tr!("Save the marks", "Сохранить пометки"),
            Action::SlideshowPause => tr!("Pause the slideshow", "Приостановить слайд-шоу"),
        }
    }

    /// Whether a held key repeats it: browsing, panning, zoom, pages, an
    /// animation's frames.
    pub fn repeats(self) -> bool {
        matches!(
            self.cmd(),
            Cmd::Next | Cmd::Prev | Cmd::First | Cmd::Last | Cmd::Arrow(_) | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::PageUp | Cmd::PageDown | Cmd::NextFrame | Cmd::PrevFrame
        )
    }

    fn index(self) -> usize {
        Action::ALL.iter().position(|&a| a == self).expect("every action is in ALL")
    }

    fn from_id(id: &str) -> Option<Action> {
        Action::ALL.iter().copied().find(|a| a.id() == id)
    }
}

/// Why `chord` cannot be given to an action of `scope`, if it cannot: the
/// keys that are not in the list.
pub fn fixed_reason(chord: Chord, scope: Scope) -> Option<&'static str> {
    let Press::Key(key) = chord.press else { return None };
    let paste = (chord.ctrl && !chord.alt && !chord.shift && key == Key::V) || (chord.shift && !chord.ctrl && !chord.alt && key == Key::Insert);
    if paste {
        return Some(tr!("Ctrl+V and Shift+Insert paste.", "Ctrl+V и Shift+Insert вставляют."));
    }
    if chord.alt && !chord.ctrl && digit(key).is_some() {
        return Some(tr!(
            "Alt+1…9 and Shift+Alt+1…9 move and copy into the pinned folders.",
            "Alt+1…9 и Shift+Alt+1…9 перемещают и копируют в закреплённые папки."
        ));
    }
    let plain = !chord.ctrl && !chord.alt && !chord.shift;
    if scope == Scope::Marks && plain && digit(key).is_some_and(|n| usize::from(n) <= crate::annotate::COLOURS.len()) {
        return Some(tr!("1–6 choose the marks' colours.", "1–6 выбирают цвета пометок."));
    }
    if scope == Scope::Gallery && chord.shift && !chord.ctrl && !chord.alt && gallery_move(key).is_some() {
        return Some(tr!(
            "Shift with the arrows, Page Up/Down, Home and End chooses images on the way.",
            "Shift со стрелками, Page Up/Down, Home и End выбирает изображения по пути."
        ));
    }
    None
}

/// The digit of a number key, 1 to 9.
pub fn digit(key: Key) -> Option<u8> {
    Some(match key {
        Key::Num1 => 1,
        Key::Num2 => 2,
        Key::Num3 => 3,
        Key::Num4 => 4,
        Key::Num5 => 5,
        Key::Num6 => 6,
        Key::Num7 => 7,
        Key::Num8 => 8,
        Key::Num9 => 9,
        _ => return None,
    })
}

/// Where a moving key goes in the gallery's grid.
pub fn gallery_move(key: Key) -> Option<crate::input::Move> {
    use crate::input::Move;
    Some(match key {
        Key::ArrowLeft => Move::Arrow(Arrow::Left),
        Key::ArrowRight => Move::Arrow(Arrow::Right),
        Key::ArrowUp => Move::Arrow(Arrow::Up),
        Key::ArrowDown => Move::Arrow(Arrow::Down),
        Key::PageUp => Move::PageUp,
        Key::PageDown => Move::PageDown,
        Key::Home => Move::First,
        Key::End => Move::Last,
        _ => return None,
    })
}

/// The chords of every action, in the order of `Action::ALL`.
#[derive(Clone, Debug, PartialEq)]
pub struct Keymap {
    chords: Vec<Vec<Chord>>,
}

impl Default for Keymap {
    fn default() -> Self {
        Self { chords: Action::ALL.iter().map(|a| a.defaults().to_vec()).collect() }
    }
}

impl Keymap {
    pub fn chords(&self, action: Action) -> &[Chord] {
        &self.chords[action.index()]
    }

    /// The action of `scope` that `chord` is given to, if any.
    pub fn action(&self, scope: Scope, chord: Chord) -> Option<Action> {
        Action::ALL.iter().copied().find(|&a| a.scope() == scope && self.chords(a).contains(&chord))
    }

    /// The action `chord` does in `scope`: its own, else one of
    /// `Everywhere`; a symbol typed with Shift as without it.
    pub fn action_in(&self, scope: Scope, chord: Chord) -> Option<Action> {
        let find = |chord: Chord| {
            (scope != Scope::Everywhere).then(|| self.action(scope, chord)).flatten().or_else(|| self.action(Scope::Everywhere, chord))
        };
        find(chord).or_else(|| find(chord.without_shift()?))
    }

    /// Give `action` the chord, in place of its chord `slot` or as one more
    /// (`None`); the action of the same scope that had the chord loses it
    /// and is returned.
    pub fn assign(&mut self, action: Action, slot: Option<usize>, chord: Chord) -> Option<Action> {
        if self.chords(action).contains(&chord) {
            return None;
        }
        let taken = self.action(action.scope(), chord);
        if let Some(other) = taken {
            self.chords[other.index()].retain(|&c| c != chord);
        }
        let mine = &mut self.chords[action.index()];
        match slot {
            Some(i) if i < mine.len() => mine[i] = chord,
            _ => mine.push(chord),
        }
        taken
    }

    pub fn remove(&mut self, action: Action, slot: usize) {
        let mine = &mut self.chords[action.index()];
        if slot < mine.len() {
            mine.remove(slot);
        }
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The keys of `action` are its defaults.
    pub fn is_default_for(&self, action: Action) -> bool {
        self.chords(action) == action.defaults()
    }

    /// Give `action` its default keys back; each is taken from the action
    /// of the same scope that had it, and those are returned with the key
    /// they lost.
    pub fn reset(&mut self, action: Action) -> Vec<(Chord, Action)> {
        let mut taken = Vec::new();
        for &chord in action.defaults() {
            if let Some(other) = self.action(action.scope(), chord).filter(|&a| a != action) {
                self.chords[other.index()].retain(|&c| c != chord);
                taken.push((chord, other));
            }
        }
        self.chords[action.index()] = action.defaults().to_vec();
        taken
    }

    /// The actions whose keys differ from the defaults, a line each:
    /// `id<TAB>chord chord` (nothing after the tab for no keys).
    pub fn to_setting(&self) -> String {
        Action::ALL
            .iter()
            .filter(|a| self.chords(**a) != a.defaults())
            .map(|a| {
                let chords: Vec<String> = self.chords(*a).iter().map(Chord::name).collect();
                format!("{}\t{}", a.id(), chords.join(" "))
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Read what `to_setting` wrote; unknown actions and chords and fixed
    /// keys are left out, a chord given to two actions of a scope stays
    /// with the first.
    pub fn from_setting(text: &str) -> Self {
        let mut map = Self::default();
        let mut changed = Vec::new();
        for line in text.lines() {
            let Some((id, chords)) = line.split_once('\t') else { continue };
            let Some(action) = Action::from_id(id.trim()) else { continue };
            if changed.contains(&action) {
                continue;
            }
            let mut mine: Vec<Chord> = Vec::new();
            for chord in chords.split_whitespace().filter_map(Chord::from_name) {
                let taken = changed.iter().any(|a: &Action| a.scope() == action.scope() && map.chords(*a).contains(&chord));
                if !taken && !mine.contains(&chord) && fixed_reason(chord, action.scope()).is_none() {
                    mine.push(chord);
                }
            }
            map.chords[action.index()] = mine;
            changed.push(action);
        }
        // A default chord of an action not named may have been given to one
        // of its scope that is: the named one keeps it.
        for &action in Action::ALL {
            if changed.contains(&action) {
                continue;
            }
            let taken: Vec<Chord> = changed.iter().filter(|a| a.scope() == action.scope()).flat_map(|a| map.chords(*a).to_vec()).collect();
            map.chords[action.index()].retain(|c| !taken.contains(c));
        }
        map
    }
}

/// The keys in use: for the keys' commands (`input::keys`) and the labels
/// of the menus and tooltips.
static CURRENT: LazyLock<RwLock<Keymap>> = LazyLock::new(|| RwLock::new(Keymap::default()));

/// Make `map` the one in use.
pub fn publish(map: &Keymap) {
    if let Ok(mut current) = CURRENT.write() {
        current.clone_from(map);
    }
}

/// `f` with the keys in use.
pub fn with_current<R>(f: impl FnOnce(&Keymap) -> R) -> R {
    match CURRENT.read() {
        Ok(map) => f(&map),
        Err(poisoned) => f(&poisoned.into_inner()),
    }
}

/// The label of the first key of the first action that does `cmd`, or
/// nothing.
pub fn shortcut(cmd: Cmd) -> String {
    with_current(|map| Action::ALL.iter().find(|a| a.cmd() == cmd).and_then(|a| map.chords(*a).first()).map(Chord::label).unwrap_or_default())
}

/// The labels of every key of `actions`, in turn, joined with commas: the
/// tooltips of the bars of cropping and marking.
pub fn keys_label(actions: &[Action]) -> String {
    with_current(|map| actions.iter().flat_map(|a| map.chords(*a)).map(Chord::label).collect::<Vec<_>>().join(", "))
}

/// The labels of every key of the first action of `scope` that does `cmd`.
pub fn keys_of(scope: Scope, cmd: Cmd) -> String {
    match Action::ALL.iter().find(|a| a.scope() == scope && a.cmd() == cmd) {
        Some(action) => keys_label(&[*action]),
        None => String::new(),
    }
}

/// `text` with the key of `cmd` in brackets after it, if it has one.
pub fn with_key(text: &str, cmd: Cmd) -> String {
    let key = shortcut(cmd);
    if key.is_empty() { text.to_owned() } else { format!("{text} ({key})") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_and_cut_keep_their_modifiers() {
        let name = |event, m| Chord::of_event(&event, m).map(|(c, _)| c.name());
        assert_eq!(name(egui::Event::Copy, Modifiers::CTRL).as_deref(), Some("Ctrl+C"));
        assert_eq!(name(egui::Event::Copy, Modifiers::CTRL | Modifiers::SHIFT).as_deref(), Some("Ctrl+Shift+C"));
        assert_eq!(name(egui::Event::Cut, Modifiers::SHIFT).as_deref(), Some("Shift+Delete"));
    }

    #[test]
    fn ids_and_defaults_are_unique_in_a_scope() {
        let mut ids = std::collections::HashSet::new();
        let mut chords = std::collections::HashSet::new();
        for a in Action::ALL {
            assert!(ids.insert(a.id()), "{} twice", a.id());
            for c in a.defaults() {
                assert!(chords.insert((a.scope(), *c)), "{} twice", c.name());
                assert_eq!(fixed_reason(*c, a.scope()), None, "{} is fixed", c.name());
            }
        }
    }

    #[test]
    fn everywhere_comes_first() {
        let first_other = Action::ALL.iter().position(|a| a.scope() != Scope::Everywhere).unwrap();
        assert!(Action::ALL[first_other..].iter().all(|a| a.scope() != Scope::Everywhere));
    }

    #[test]
    fn names_round_trip() {
        for key in Key::ALL {
            let chord = Chord::new(Press::Key(*key), Modifiers::NONE);
            assert_eq!(Chord::from_name(&chord.name()), Some(chord), "{key:?}");
        }
        for name in ["Ctrl+Shift+Left", "Alt+MouseBack", "MouseForward", "Ctrl+Comma"] {
            assert_eq!(Chord::from_name(name).unwrap().name(), name);
        }
        assert_eq!(Chord::from_name("Ctrl+"), None);
        assert_eq!(Chord::from_name("Ctrl"), None);
        assert_eq!(Chord::from_name("Ctrl+Nothing"), None);
    }

    #[test]
    fn modifiers_alone_are_no_chord() {
        assert_eq!(Chord::of_key(Key::ShiftLeft, Modifiers::SHIFT), None);
        assert_eq!(Chord::of_key(Key::A, Modifiers::COMMAND), Some(Chord::ctrl(Key::A)));
    }

    #[test]
    fn assigning_takes_the_chord_from_the_same_scope() {
        let mut map = Keymap::default();
        let g = Chord::key(Key::G);
        assert_eq!(map.assign(Action::Info, None, g), Some(Action::Gallery));
        assert_eq!(map.action(Scope::Everywhere, g), Some(Action::Info));
        assert_eq!(map.chords(Action::Gallery), [Chord::key(Key::Enter)]);
        // Another scope's Enter stays.
        assert_eq!(map.assign(Action::Info, Some(0), Chord::key(Key::Enter)), Some(Action::Gallery));
        assert_eq!(map.action(Scope::Crop, Chord::key(Key::Enter)), Some(Action::CropSave));
        assert!(map.chords(Action::Gallery).is_empty());
        map.remove(Action::Info, 0);
        assert_eq!(map.chords(Action::Info), [g]);
    }

    #[test]
    fn a_scope_falls_back_to_everywhere() {
        let map = Keymap::default();
        let enter = Chord::key(Key::Enter);
        assert_eq!(map.action_in(Scope::Crop, enter), Some(Action::CropSave));
        assert_eq!(map.action_in(Scope::Gallery, enter), Some(Action::Gallery));
        assert_eq!(map.action_in(Scope::Marks, Chord::key(Key::A)), Some(Action::MarkArrow));
        assert_eq!(map.action_in(Scope::Everywhere, Chord::key(Key::A)), Some(Action::Annotate));
        // `+` is typed with Shift.
        assert_eq!(map.action_in(Scope::Everywhere, Chord::shift(Key::Plus)), Some(Action::ZoomIn));
        assert_eq!(map.action_in(Scope::Everywhere, Chord::shift(Key::E)), None);
    }

    #[test]
    fn an_action_gets_its_keys_back() {
        let mut map = Keymap::default();
        let space = Chord::key(Key::Space);
        map.assign(Action::Info, None, space);
        assert!(!map.is_default_for(Action::Next));
        assert_eq!(map.reset(Action::Next), [(space, Action::Info)]);
        assert!(map.is_default_for(Action::Next));
        map.reset(Action::Info);
        assert!(map.is_default());
    }

    #[test]
    fn only_changes_are_kept() {
        assert_eq!(Keymap::default().to_setting(), "");
        let mut map = Keymap::default();
        map.assign(Action::Info, None, Chord::key(Key::Space));
        map.remove(Action::Gallery, 1);
        let text = map.to_setting();
        assert_eq!(text, "next\tPageDown Ctrl+Right\ngallery\tG\ninformation\tI Space");
        assert_eq!(Keymap::from_setting(&text), map);
        assert!(Keymap::from_setting("").is_default());
        assert!(Keymap::from_setting("nothing\tSpace\nnext\tPageDown Space Ctrl+Right Bad+Key").is_default());
        // Fixed keys are not taken.
        assert_eq!(Keymap::from_setting("information\tCtrl+V Alt+Num1").chords(Action::Info), []);
    }

    #[test]
    fn a_named_action_keeps_a_default_chord() {
        // Written by a version that had no Space for the next image.
        let map = Keymap::from_setting("information\tSpace");
        assert_eq!(map.action(Scope::Everywhere, Chord::key(Key::Space)), Some(Action::Info));
        assert_eq!(map.chords(Action::Next), [Chord::key(Key::PageDown), Chord::ctrl(Key::ArrowRight)]);
        // Another scope's keeps it.
        assert_eq!(map.chords(Action::SlideshowPause), [Chord::key(Key::Space)]);
    }

    #[test]
    fn shortcut_labels() {
        publish(&Keymap::default());
        assert_eq!(shortcut(Cmd::Open), "Ctrl+O");
        assert_eq!(shortcut(Cmd::Wallpaper), "");
        assert_eq!(shortcut(Cmd::Prev), "Page Up");
        assert_eq!(shortcut(Cmd::Save), "Ctrl+S");
        assert_eq!(shortcut(Cmd::Find), "Ctrl+F");
        assert_eq!(shortcut(Cmd::SaveAs), "Ctrl+Shift+S");
        assert_eq!(with_key("Settings", Cmd::Settings), "Settings (Ctrl+,)");
    }
}
