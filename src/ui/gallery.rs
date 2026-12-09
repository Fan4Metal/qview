//! The gallery on screen: the folder tree, the bar with the folder and the
//! cell size slider, and the grid of thumbnails (the state is in
//! `gallery`).

use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Align2, Color32, FontId, Layout, Margin, Painter, PointerButton, Pos2, Rect, Response, RichText, Sense, Ui, pos2, vec2};

use super::{ACCENT, TEXT, TEXT_WEAK, panel_frame};
use crate::app::{App, file_name};
use crate::gallery::{self, ASPECTS, Badge, Cell, HEADER, HOVER_DELAY, LABEL, MAX_COLUMNS_SIZE, MAX_SIZE, MIN_COLUMNS, MIN_SIZE, PAD, Scroll};
use crate::input::Cmd;
use crate::query::{self, Slot};
use crate::thumbs::Request;
use crate::tree::Action;

const TREE_BG: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
pub const GRID_BG: Color32 = Color32::from_rgb(0x22, 0x22, 0x22);
const CELL_HOVER: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
const CELL_SELECTED: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
/// The outline of the current image while images are chosen.
const CELL_FOCUS: Color32 = Color32::WHITE;
/// A chosen cell: the accent at 30% over the grid.
const CELL_CHOSEN: Color32 = Color32::from_rgb(0x2e, 0x42, 0x5d);
/// How fast the grid scrolls while the frame is dragged past its edge: a
/// part of the distance, in points per frame.
const BAND_SCROLL: f32 = 0.3;
/// The frame of a thumbnail still being made.
const CELL_EMPTY: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);
/// A sub-folder's cell: a dim amber ground (lighter under the pointer and
/// with the cursor), and the places of its pictures with none to show.
const FOLDER_CELL: Color32 = Color32::from_rgb(0x3a, 0x32, 0x20);
const FOLDER_HOVER: Color32 = Color32::from_rgb(0x48, 0x3e, 0x27);
const FOLDER_SELECTED: Color32 = Color32::from_rgb(0x62, 0x53, 0x2e);
const FOLDER_SLOT: Color32 = Color32::from_rgb(0x2c, 0x27, 0x1b);
/// The outline of a folder with no images.
const FOLDER_LINE: Color32 = Color32::from_rgb(0x8a, 0x76, 0x48);
/// The bar above the grid: darker than the toolbar above it, with a line
/// between them.
const BAR_BG: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
const BAR_LINE: Color32 = Color32::from_rgb(0x1e, 0x1e, 0x1e);
/// The bar of the duplicates' mode: the bars' grey tinted with the accent.
const DUPS_BG: Color32 = Color32::from_rgb(0x24, 0x34, 0x48);
const SLIDER_ICON: Color32 = Color32::from_rgb(0xb0, 0xb0, 0xb0);
/// The slider's rail, darker than the bar, and its part left of the handle.
const SLIDER_RAIL: Color32 = Color32::from_rgb(0x26, 0x26, 0x26);
const SLIDER_FILL: Color32 = Color32::from_rgb(0x80, 0x80, 0x80);
/// The line between groups of controls in the bar.
const BAR_SEPARATOR: Color32 = Color32::from_rgb(0x50, 0x50, 0x50);
/// The line of a folder's header in the grid.
const HEADER_LINE: Color32 = Color32::from_rgb(0x48, 0x48, 0x48);

/// The filter's text field (Ctrl+F); while it has the focus, the keys are
/// its own (`App::ui`).
pub const FILTER_ID: &str = "gallery_filter";
/// Its width.
const FILTER_WIDTH: f32 = 170.0;
/// The filter's text with words it does not understand, and those words
/// under it.
const FILTER_UNKNOWN: Color32 = Color32::from_rgb(0xff, 0x8a, 0x80);
/// Width of the list of what is listed.
const LISTING_WIDTH: f32 = 190.0;

/// One folder of the path above the grid.
struct Crumb {
    path: std::path::PathBuf,
    /// A click opens it (not the folder shown, nor a folder in an archive).
    open: bool,
    /// Below the folder shown: the folder of the section at the top of the
    /// grid, brighter.
    scrolled: bool,
}

/// The path's text.
const CRUMB_FONT: f32 = 12.5;

/// What the grid lists, as the list above it offers it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Listing {
    /// The folder alone.
    Alone,
    /// With its sub-folders, all in one order.
    Deep,
    /// With its sub-folders, folder by folder under headers.
    DeepByFolder,
    /// The favourites or an archive, from several folders already: in one
    /// order, or folder by folder.
    Flat,
    ByFolder,
}

impl Listing {
    fn offered(from_folders: bool) -> &'static [Listing] {
        if from_folders { &[Listing::Flat, Listing::ByFolder] } else { &[Listing::Alone, Listing::DeepByFolder, Listing::Deep] }
    }

    fn current(from_folders: bool, deep: bool, by_folder: bool) -> Listing {
        match (from_folders, deep, by_folder) {
            (true, _, false) => Listing::Flat,
            (true, _, true) => Listing::ByFolder,
            (false, false, _) => Listing::Alone,
            (false, true, false) => Listing::Deep,
            (false, true, true) => Listing::DeepByFolder,
        }
    }

    /// `(deep, by_folder)` for this choice: the folder alone keeps the
    /// grouping for the favourites and the next sub-folders.
    fn apply(self, deep: bool, by_folder: bool) -> (bool, bool) {
        match self {
            Listing::Alone => (false, by_folder),
            Listing::Deep => (true, false),
            Listing::DeepByFolder => (true, true),
            Listing::Flat => (deep, false),
            Listing::ByFolder => (deep, true),
        }
    }

    fn name(self) -> &'static str {
        match self {
            Listing::Alone => tr!("This folder only", "Только эта папка"),
            Listing::Deep => tr!("With sub-folders, one list", "С вложенными, общим списком"),
            Listing::DeepByFolder => tr!("With sub-folders, by folder", "С вложенными, по папкам"),
            Listing::Flat => tr!("One list", "Общим списком"),
            Listing::ByFolder => tr!("By folder", "По папкам"),
        }
    }
}

impl App {
    /// The gallery in place of the image area.
    pub(crate) fn gallery_ui(&mut self, root_ui: &mut Ui) {
        let ctx = root_ui.ctx().clone();
        let favorites = self.favorites.len();
        let Some(gallery) = self.gallery.as_mut() else { return };
        let selected = self.dir.clone();
        let tree = egui::Panel::left("gallery_tree")
            .resizable(true)
            .default_size(self.tree_width)
            .size_range(140.0..=640.0)
            .frame(panel_frame(TREE_BG, Margin::symmetric(0, 4)))
            .show(root_ui, |ui| gallery.tree.show(ui, selected.as_deref(), favorites));
        self.tree_width = tree.response.rect.width().round();
        // In the mode chosen above the grid.
        if let Some(dir) = tree.inner {
            self.open_folder(&ctx, dir, self.deep);
        }
        match self.gallery.as_mut().and_then(|g| g.tree.take_action()) {
            Some(Action::Pin(dir) | Action::Unpin(dir)) => self.toggle_pin(dir),
            Some(Action::SetKey(dir, key)) => self.set_pin_key(dir, key),
            // Opened where it is, the tree taken down to it.
            Some(Action::ShowInTree(dir)) => {
                self.open_folder(&ctx, dir.clone(), self.deep);
                if let Some(gallery) = &mut self.gallery {
                    gallery.tree.reveal(&dir);
                }
            }
            Some(Action::ShowInExplorer(dir)) => crate::win::show_in_explorer(&dir),
            Some(Action::Rename(dir)) => self.ask_rename_folder(dir),
            Some(Action::Delete(dir)) => self.ask_delete_folder(dir),
            None => {}
        }
        self.gallery_bar(root_ui);
        self.filter_bar(root_ui);
        self.dups_bar(root_ui);
        let mut open = None;
        egui::CentralPanel::no_frame().show(root_ui, |ui| open = self.grid(ui));
        // Double click: the image.
        if let Some(i) = open {
            self.go(i);
            self.leave_gallery();
        }
    }

    /// While duplicates are looked for or shown, a bar of their own under
    /// the gallery's, in the accent's tint: what is shown (or how far the
    /// search is), Select Copies and Close (Stop while searching), which
    /// shows the listing again, as Esc does.
    fn dups_bar(&mut self, root_ui: &mut Ui) {
        let Some(d) = &self.dups else { return };
        let (searching, groups) = (d.finder.as_ref().map(|f| f.progress()), d.groups.len());
        let copies = if searching.is_some() { 0 } else { self.dup_copies().len() };
        let (title, detail) = match searching {
            Some((n, all)) => {
                (tr!("Looking for duplicates", "Поиск дубликатов"), tr!(format!("{n} of {all} images"), format!("изображений: {n} из {all}")))
            }
            None => (tr!("Duplicates", "Дубликаты"), tr!(format!("{groups} groups, {copies} copies"), format!("групп: {groups}, копий: {copies}"))),
        };
        let searching = searching.is_some();
        egui::Panel::top("dups_bar")
            .frame(panel_frame(DUPS_BG, Margin::symmetric(8, 4)))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    // The mark of the mode: a stripe in the accent.
                    let (stripe, _) = ui.allocate_exact_size(vec2(3.0, 16.0), Sense::hover());
                    ui.painter().rect_filled(stripe, 1.0, ACCENT);
                    ui.label(RichText::new(title).strong().color(TEXT));
                    ui.label(RichText::new(detail).color(TEXT_WEAK));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let close = if searching { tr!("Stop", "Остановить") } else { tr!("Close", "Закрыть") };
                        let tip = tr!("All the images again (Esc)", "Снова все изображения (Esc)");
                        if ui.button(close).on_hover_text(tip).clicked() {
                            self.clicked.push(Cmd::Duplicates);
                        }
                        if !searching {
                            let tip = tr!(
                                "Choose every copy, marked \"Copy\", to delete them with Delete",
                                "Выбрать все копии, отмеченные «Копия», чтобы удалить их клавишей Delete"
                            );
                            if ui.add_enabled(copies > 0, egui::Button::new(tr!("Select Copies", "Выбрать копии"))).on_hover_text(tip).clicked() {
                                self.clicked.push(Cmd::SelectCopies);
                            }
                        }
                    });
                });
            });
    }

    /// The folder, the filter, what is listed and how the cells look,
    /// above the grid.
    fn gallery_bar(&mut self, root_ui: &mut Ui) {
        let before = (self.thumb_size, self.thumb_aspect);
        let filter_before = self.name_filter.clone();
        let (mut deep, mut by_folder) = (self.deep, self.by_folder);
        let (in_favorites, mixed) = (self.in_favorites(), self.mixed());
        // The favourites and an archive come from several folders already.
        let from_folders = in_favorites || self.in_archive();
        // Quick Access has no images to list one way or another.
        let quick_access = self.in_quick_access();
        let shown = self.gallery.as_ref().map_or(1.0, |g| g.shown_aspect);
        // The path, going on to the folder at the top of the grid.
        let scrolled = self.scrolled_folder();
        self.path_folder = scrolled.clone();
        let crumbs = self.crumbs(scrolled.as_deref());
        let sections = mixed && by_folder;
        let mut open = None;
        egui::Panel::top("gallery_bar")
            .frame(panel_frame(BAR_BG, Margin::symmetric(8, 3)))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                let top = ui.max_rect().top() - 3.0;
                let x = ui.max_rect().x_range().expand(8.0);
                ui.painter().hline(x, top + 0.5, egui::Stroke::new(1.0, BAR_LINE));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().slider_width = 150.0;
                    let visuals = ui.visuals_mut();
                    visuals.widgets.inactive.bg_fill = SLIDER_RAIL;
                    visuals.selection.bg_fill = SLIDER_FILL;
                    let tip = match self.thumb_columns {
                        Some(n) => tr!(
                            format!("{n} columns (+ and -, Ctrl+Wheel over the grid): the cells fill the width"),
                            format!("Столбцов: {n} (+ и -, Ctrl+колесо над сеткой); ячейки заполняют ширину")
                        ),
                        None => tr!(
                            "Thumbnail size (+ and -); Ctrl+Wheel over the grid steps between the sizes at which the cells fill the width exactly",
                            "Размер миниатюр (+ и -); Ctrl+колесо над сеткой ходит по размерам, при которых ячейки заполняют ширину точно"
                        )
                        .to_string(),
                    };
                    // Whole columns: the slider chooses how many, and the
                    // cells fill the width whatever it becomes.
                    let columns_tip = tr!(
                        "Whole columns: the slider chooses their number and the cells always fill the width; off, it sets the thumbnail size",
                        "Целые столбцы: ползунок выбирает их число, и ячейки всегда заполняют ширину; без этого он задаёт размер миниатюр"
                    );
                    if columns_button(ui, self.thumb_columns.is_some()).on_hover_text(columns_tip).clicked() {
                        self.thumb_columns = match self.thumb_columns {
                            // The cells as they are, grown to fill the width.
                            None => Some(self.gallery.as_ref().map_or(MIN_COLUMNS, |g| g.layout.columns.max(MIN_COLUMNS))),
                            // The size they have now stays, within the slider.
                            Some(_) => {
                                self.thumb_size = self.thumb_size.min(MAX_SIZE);
                                None
                            }
                        };
                    }
                    size_icon(ui, 12.0);
                    // The columns chosen: the slider's end is the fewest
                    // columns, whose cells may be twice the usual size.
                    let largest = match (self.thumb_columns, self.grid_width_aspect()) {
                        (Some(_), Some((width, aspect))) => gallery::size_for_columns(width, aspect, MIN_COLUMNS),
                        (Some(_), None) => MAX_COLUMNS_SIZE,
                        (None, _) => MAX_SIZE,
                    };
                    let slider = egui::Slider::new(&mut self.thumb_size, MIN_SIZE..=largest)
                        .show_value(false)
                        .trailing_fill(true)
                        .handle_shape(egui::style::HandleShape::Circle);
                    ui.add(slider).on_hover_text(tip);
                    size_icon(ui, 7.0);
                    ui.add_space(12.0);
                    ui.checkbox(&mut self.thumb_fill, tr!("Fill cells", "Заполнять ячейки")).on_hover_text(tr!(
                        "Thumbnails fill their cells, the edges cropped",
                        "Миниатюры заполняют ячейки, края обрезаются"
                    ));
                    ui.add_space(12.0);
                    let name = match self.thumb_aspect {
                        Some(a) => gallery::aspect_name(a).to_string(),
                        None => {
                            let shown = gallery::aspect_name(shown);
                            tr!(format!("Auto ({shown})"), format!("Авто ({shown})"))
                        }
                    };
                    egui::ComboBox::from_id_salt("cell_aspect")
                        .selected_text(name)
                        .width(96.0)
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.thumb_aspect, None, tr!("Auto", "Авто"));
                            for (name, aspect) in ASPECTS {
                                ui.selectable_value(&mut self.thumb_aspect, Some(aspect), name);
                            }
                        })
                        .response
                        .on_hover_text(tr!(
                            "Proportions of the cells; Auto: those of most images of the folder",
                            "Пропорции ячеек; «Авто» — как у большинства изображений папки"
                        ));
                    // What is listed, set apart from how the cells look.
                    ui.add_space(10.0);
                    bar_separator(ui);
                    ui.add_space(10.0);
                    // What is listed, as one list of whole choices, so that
                    // it reads what includes what. The choice stays for the
                    // folders chosen next.
                    let choice = Listing::current(from_folders, deep, by_folder);
                    let tip = if from_folders {
                        tr!(
                            "The images in one order, or folder by folder under headers",
                            "Изображения общим списком или по папкам под заголовками"
                        )
                    } else {
                        tr!(
                            "This folder's images, or those of all its sub-folders too: in one order, or folder by folder under headers",
                            "Изображения этой папки или также всех вложенных: общим списком или по папкам под заголовками"
                        )
                    };
                    ui.add_enabled_ui(!quick_access, |ui| {
                        egui::ComboBox::from_id_salt("listing")
                            .selected_text(choice.name())
                            .width(LISTING_WIDTH)
                            .show_ui(ui, |ui| {
                                let mut chosen = choice;
                                for c in Listing::offered(from_folders) {
                                    ui.selectable_value(&mut chosen, *c, c.name());
                                }
                                if chosen != choice {
                                    (deep, by_folder) = chosen.apply(deep, by_folder);
                                }
                            })
                            .response
                            .on_hover_text(tip);
                    });
                    ui.add_space(12.0);
                    self.filter_field(ui);
                    ui.add_space(8.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if in_favorites {
                            let n = self.favorites.len();
                            ui.label(RichText::new(tr!("Favorites", "Избранное")).size(CRUMB_FONT).color(TEXT));
                            ui.label(RichText::new(n.to_string()).size(CRUMB_FONT).color(TEXT_WEAK));
                            if !crumbs.is_empty() {
                                ui.label(RichText::new("›").size(CRUMB_FONT).color(TEXT_WEAK));
                            }
                        } else if quick_access {
                            let n = self.pinned.len();
                            ui.label(RichText::new(tr!("Quick Access", "Быстрый доступ")).size(CRUMB_FONT).color(TEXT));
                            ui.label(RichText::new(n.to_string()).size(CRUMB_FONT).color(TEXT_WEAK));
                        }
                        let (clicked, responses) = breadcrumbs(ui, &crumbs);
                        open = clicked;
                        if sections {
                            for response in responses {
                                crate::ui::context_menu(&response, |ui| self.follow_item(ui));
                            }
                        }
                    });
                });
            });
        if (self.thumb_size, self.thumb_aspect) != before {
            // The slider dragged while the columns are chosen: the count
            // whose cells are nearest; the grid then snaps the size to it.
            if self.thumb_columns.is_some()
                && self.thumb_size != before.0
                && let Some((width, aspect)) = self.grid_width_aspect()
            {
                self.thumb_columns = Some(gallery::columns_near(width, aspect, self.thumb_size));
            }
            self.thumb_size_changed();
        }
        if self.name_filter != filter_before {
            self.filter_changed();
        }
        if deep != self.deep {
            // The grouping goes with the new listing.
            self.by_folder = by_folder;
            self.set_deep(root_ui.ctx(), deep);
        } else if by_folder != self.by_folder {
            self.by_folder = by_folder;
            self.thumb_size_changed();
            if mixed {
                // In the order of each folder, or in one through all.
                self.relist(root_ui.ctx());
            }
        }
        // As if chosen in the tree, with its sub-folders still.
        if let Some(dir) = open {
            self.open_subfolder(root_ui.ctx(), dir);
        }
    }

    /// By folder (`path_follows_grid`), the folder of the section at the
    /// top of the grid as it was last drawn, which the path above it shows.
    fn scrolled_folder(&self) -> Option<std::path::PathBuf> {
        // The groups of duplicates are no folders.
        if !self.path_follows_grid || !(self.mixed() && self.by_folder) || self.scan.is_some() || self.dups_shown() {
            return None;
        }
        let gallery = self.gallery.as_ref()?;
        let sections = &gallery.layout.sections;
        let k = sections.partition_point(|s| s.y <= gallery.top + 0.5).checked_sub(1)?;
        Some(self.files.get(sections[k].first)?.parent()?.to_path_buf())
    }

    /// The folders of the path above the grid, from the drive: those of the
    /// folder shown, then those down to `scrolled` below it; among the
    /// favourites, those of `scrolled` alone.
    fn crumbs(&self, scrolled: Option<&std::path::Path>) -> Vec<Crumb> {
        let Some(dir) = self.dir.as_deref() else { return Vec::new() };
        let down_to = |path: &std::path::Path, open: bool, scrolled: bool| {
            let mut crumbs: Vec<Crumb> = path.ancestors().map(|p| Crumb { path: p.to_path_buf(), open, scrolled }).collect();
            crumbs.reverse();
            crumbs
        };
        if crate::favorites::is_virtual(dir) {
            return scrolled.map(|s| down_to(s, true, true)).unwrap_or_default();
        }
        let mut crumbs = down_to(dir, true, false);
        if let Some(last) = crumbs.last_mut() {
            last.open = false;
        }
        if let Some(relative) = scrolled.and_then(|s| s.strip_prefix(dir).ok()) {
            let mut path = dir.to_path_buf();
            for part in relative {
                path.push(part);
                // An archive's folders are not opened on their own.
                crumbs.push(Crumb { path: path.clone(), open: !self.archive, scrolled: true });
            }
        }
        crumbs
    }

    /// Whether the path above the grid follows it (the path's and the
    /// grid's context menus, by folder).
    fn follow_item(&mut self, ui: &mut Ui) {
        let text = tr!("Path Follows the Scrolling", "Путь следует за прокруткой");
        let response = ui.add(egui::Button::new(text).selected(self.path_follows_grid)).on_hover_text(tr!(
            "The path above the grid goes on to the folder at the top of the grid",
            "Путь над сеткой продолжается до папки, которая вверху сетки"
        ));
        if response.clicked() {
            self.path_follows_grid = !self.path_follows_grid;
            ui.close();
        }
    }

    /// The filter: a magnifier until it is wanted (`/`, Ctrl+F, a click on
    /// it), then a field with an ⓘ for its syntax and a cross to clear it
    /// on its right (the bar is laid out from the right), and the bar of
    /// its menus under the gallery's (`filter_bar`). The field stays while
    /// it has the focus or a filter, so that a filter in effect is always
    /// in sight, and while the pointer is over its bar or a menu of it is
    /// open (a press there takes the focus from the field before the
    /// click); otherwise, empty and left, it is a magnifier again. Esc
    /// clears it, Enter gives the keys back to the grid.
    fn filter_field(&mut self, ui: &mut Ui) {
        let id = egui::Id::new(FILTER_ID);
        let open = std::mem::take(&mut self.filter_open);
        let ctx = ui.ctx().clone();
        let frame = ctx.cumulative_frame_nr();
        let bar_kept = self.filter_bar_rect.is_some_and(|(r, drawn)| {
            drawn + 1 >= frame && (egui::Popup::is_any_open(&ctx) || ui.input(|i| i.pointer.latest_pos().is_some_and(|p| r.contains(p))))
        });
        if self.name_filter.is_empty() && !open && !bar_kept && !ui.memory(|m| m.has_focus(id)) {
            let tip = tr!("Filter the images by name and properties ( / )", "Фильтр изображений по имени и свойствам ( / )");
            if magnifier(ui).on_hover_text(tip).clicked() {
                ui.memory_mut(|m| m.request_focus(id));
                self.filter_open = true;
            }
            return;
        }
        self.filter_bar_wanted = true;
        let unknown = self.filter_unknown();
        let (rect, info) = ui.allocate_exact_size(vec2(18.0, 20.0), Sense::hover());
        let colour = if !unknown.is_empty() {
            FILTER_UNKNOWN
        } else if info.hovered() {
            TEXT
        } else {
            SLIDER_ICON
        };
        crate::ui::icons::paint(ui.painter(), crate::ui::icons::Icon::Info, rect.center(), 13.0, colour, BAR_BG);
        info.on_hover_ui(|ui| filter_syntax(ui, &unknown));
        if !self.name_filter.is_empty() {
            let clear = ui.add(egui::Button::new(RichText::new("×").color(TEXT_WEAK)).frame(false));
            if clear.on_hover_text(tr!("Clear the filter", "Очистить фильтр")).clicked() {
                self.name_filter.clear();
            }
        }
        let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
        let hint = RichText::new(tr!("Filter", "Фильтр")).color(TEXT_WEAK);
        let mut edit = egui::TextEdit::singleline(&mut self.name_filter).id(id).hint_text(hint).desired_width(FILTER_WIDTH);
        if !unknown.is_empty() {
            edit = edit.text_color(FILTER_UNKNOWN);
        }
        let response = ui.add(edit);
        let response = if response.has_focus() {
            response
        } else {
            response.on_hover_text(tr!(
                "Words of the names, masks with * and ?, and properties: type:png, >5mb, taken:2024, portrait, rating:>=3 (ⓘ). Esc clears it",
                "Слова имён, маски с * и ?, свойства: type:png, >5mb, taken:2024, portrait, rating:>=3 (ⓘ). Esc очищает"
            ))
        };
        // egui takes the focus away on Esc (before the frame: see
        // `App::filter_focused`).
        if response.lost_focus() && escape {
            self.name_filter.clear();
        }
        self.filter_focused = response.has_focus();
    }

    /// Under the gallery's bar while the filter's field is shown: a menu
    /// for each kind of term (type, size, orientation, pixels, date,
    /// rating), whose choice takes the place of the filter's term of that
    /// kind and whose button names the choice in effect (accented); then
    /// the words not understood.
    fn filter_bar(&mut self, root_ui: &mut Ui) {
        if !std::mem::take(&mut self.filter_bar_wanted) {
            self.filter_bar_rect = None;
            return;
        }
        let unknown = self.filter_unknown();
        let frame = root_ui.ctx().cumulative_frame_nr();
        let mut text = self.name_filter.clone();
        let shown = egui::Panel::top("filter_bar")
            .frame(panel_frame(BAR_BG, Margin::symmetric(8, 3)))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    type_menu(ui, &mut text);
                    let menus = [
                        (
                            tr!("Size", "Размер"),
                            Slot::Size,
                            vec![
                                (tr!("< 100 KB", "< 100 КБ"), "<100kb"),
                                (tr!("< 500 KB", "< 500 КБ"), "<500kb"),
                                (tr!("> 1 MB", "> 1 МБ"), ">1mb"),
                                (tr!("> 5 MB", "> 5 МБ"), ">5mb"),
                                (tr!("> 20 MB", "> 20 МБ"), ">20mb"),
                            ],
                        ),
                        (
                            tr!("Orientation", "Ориентация"),
                            Slot::Shape,
                            vec![
                                (tr!("Portrait", "Книжная"), "portrait"),
                                (tr!("Landscape", "Альбомная"), "landscape"),
                                (tr!("Square", "Квадрат"), "square"),
                            ],
                        ),
                        (
                            tr!("Pixels", "Пиксели"),
                            Slot::Pixels,
                            vec![
                                (tr!("< 1 MP", "< 1 Мп"), "mp:<1"),
                                (tr!("≥ 2 MP", "≥ 2 Мп"), "mp:>=2"),
                                (tr!("≥ 8 MP", "≥ 8 Мп"), "mp:>=8"),
                                (tr!("≥ 12 MP", "≥ 12 Мп"), "mp:>=12"),
                                (tr!("≥ 24 MP", "≥ 24 Мп"), "mp:>=24"),
                            ],
                        ),
                    ];
                    for (title, slot, presets) in menus {
                        let presets: Vec<(String, String)> = presets.into_iter().map(|(l, t)| (l.to_string(), t.to_string())).collect();
                        choice_menu(ui, title, slot, &presets, &mut text);
                    }
                    self.date_menu(ui, &mut text);
                    let stars: Vec<(String, String)> = (1..=5u32)
                        .map(|n| match n {
                            5 => ("★★★★★".to_string(), "rating:5".to_string()),
                            n => (tr!(format!("{n}★ or more"), format!("От {n}★")), format!("rating:>={n}")),
                        })
                        .chain([(tr!("No rating", "Без оценки").to_string(), "rating:0".to_string())])
                        .collect();
                    choice_menu(ui, tr!("Rating", "Оценка"), Slot::Rating, &stars, &mut text);
                    if !unknown.is_empty() {
                        let words = unknown.join("  ");
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(tr!(format!("Not understood, left out: {words}"), format!("Не понято, пропущено: {words}")))
                                    .color(FILTER_UNKNOWN),
                            );
                        });
                    }
                });
            });
        self.filter_bar_rect = Some((shown.response.rect, frame));
        if text != self.name_filter {
            self.name_filter = text;
            self.filter_changed();
        }
    }

    /// The date's menu: which date (taken or modified; the one in the
    /// filter, else the one chosen last, `App::filter_date_taken`), then
    /// days and months counted back from today.
    fn date_menu(&mut self, ui: &mut Ui, text: &mut String) {
        let taken = if query::term_of(text, Slot::Taken).is_some() {
            true
        } else if query::term_of(text, Slot::Modified).is_some() {
            false
        } else {
            self.filter_date_taken
        };
        let (slot, key) = if taken { (Slot::Taken, "taken") } else { (Slot::Modified, "date") };
        let days = |n| query::day_ago(n).unwrap_or_default();
        let (today, week, month) = (days(0), days(6), days(29));
        let year = today.get(..4).unwrap_or_default().to_string();
        let this_month = today.get(..7).unwrap_or_default().to_string();
        let last_year = year.parse::<u32>().map_or(String::new(), |y| (y - 1).to_string());
        let presets: Vec<(String, String)> = [
            (tr!("Today", "Сегодня"), today),
            (tr!("Last 7 days", "За 7 дней"), format!(">={week}")),
            (tr!("Last 30 days", "За 30 дней"), format!(">={month}")),
            (tr!("This month", "В этом месяце"), this_month),
            (tr!("This year", "В этом году"), year),
            (tr!("Last year", "В прошлом году"), last_year),
        ]
        .into_iter()
        .map(|(label, value)| (label.to_string(), format!("{key}:{value}")))
        .collect();
        let current = query::term_of(text, slot).map(str::to_string);
        let chosen = presets.iter().find(|(_, t)| query::has(text, t)).map(|(l, _)| l.clone());
        let title = match (&current, taken) {
            (None, _) => tr!("Date", "Дата"),
            (Some(_), true) => tr!("Taken", "Снято"),
            (Some(_), false) => tr!("Modified", "Изменено"),
        };
        let response = menu_button(ui, title, chosen.or(current.clone()).as_deref());
        egui::Popup::menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
            ui.horizontal(|ui| {
                for (kind, label) in [(true, tr!("Taken", "Съёмки")), (false, tr!("Modified", "Изменения"))] {
                    if ui.selectable_label(taken == kind, label).clicked() && taken != kind {
                        self.filter_date_taken = kind;
                        *text = query::rekey(text, slot, if kind { "taken" } else { "date" });
                    }
                }
            })
            .response
            .on_hover_text(tr!(
                "The date taken (a photo without one counts by its date modified), or the date modified",
                "Дата съёмки (снимок без неё считается по дате изменения) или дата изменения"
            ));
            ui.separator();
            if ui.selectable_label(current.is_none(), tr!("Any", "Не важно")).clicked() {
                *text = query::clear(text, slot);
                ui.close();
            }
            for (label, term) in &presets {
                let on = query::has(text, term);
                if ui.selectable_label(on, label).on_hover_text(term.as_str()).clicked() {
                    if !on {
                        *text = query::toggle(text, term);
                    }
                    ui.close();
                }
            }
        });
    }

    /// The cells of the visible rows, and the thumbnails to make: those of
    /// the visible cells first, then a screen ahead and half a screen
    /// back. A click selects a cell; returns the cell double-clicked.
    fn grid(&mut self, ui: &mut Ui) -> Option<usize> {
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let rect = ui.max_rect();
        ui.painter().rect_filled(rect, 0.0, GRID_BG);
        // Ctrl+Wheel sizes the cells, one column more or fewer each notch,
        // the cells filling the width (`gallery::fit_sizes`); the wheel
        // alone scrolls.
        let modal_open = self.modal_open();
        if !modal_open && !egui::Popup::is_any_open(&ctx) {
            let (_, zoom) = self.wheel.read(&ctx);
            if zoom != 0 {
                let aspect = self.thumb_aspect.or_else(|| self.gallery.as_ref().map(|g| g.shown_aspect)).unwrap_or(1.0);
                let fits = gallery::fit_sizes(rect.width(), aspect);
                for _ in 0..zoom.unsigned_abs() {
                    self.step_thumb_size(zoom > 0, Some(&fits));
                }
                self.thumb_size_changed();
            }
        }
        let n = self.files.len();
        let listing = self.listing();
        let order = self.order();
        let (in_favorites, mixed) = (self.in_favorites(), self.mixed());
        // Which of the folders' cells are comic book archives, and what
        // their section's header calls them.
        let comic_cells: Vec<bool> = self.folders.iter().map(|p| self.is_comic_cell(p)).collect();
        let comics = comic_cells.iter().filter(|&&c| c).count();
        let folders_title = match (comics, self.folders.len() - comics) {
            (0, _) => tr!("Folders", "Папки"),
            (_, 0) => tr!("Comic Books", "Комиксы"),
            _ => tr!("Folders and Comic Books", "Папки и комиксы"),
        };
        let gallery = self.gallery.as_mut()?;
        if n == 0 && self.folders.is_empty() {
            gallery.want(Vec::new());
            let text = if let Some(scan) = &self.scan {
                // The sub-folders of a large folder take a while.
                self.deep.then(|| {
                    ctx.request_repaint_after(std::time::Duration::from_millis(100));
                    let found = scan.found();
                    tr!(
                        format!("Looking through the sub-folders… {found} images"),
                        format!("Просмотр вложенных папок… изображений: {found}")
                    )
                })
            } else if self.dir.is_none() {
                Some(tr!("Choose a folder on the left", "Выберите папку слева").to_string())
            } else if let Some((done, total)) = self.props_progress() {
                Some(tr!(
                    format!("Reading the images' properties for the filter… {done} of {total}"),
                    format!("Чтение свойств изображений для фильтра… {done} из {total}")
                ))
            } else if !self.name_filter.trim().is_empty() && self.listed_count() > 0 {
                Some(tr!("No images match the filter", "Нет изображений, подходящих под фильтр").into())
            } else if self.in_archive() {
                Some(tr!("No images in this archive", "В этом архиве нет изображений").into())
            } else if in_favorites {
                Some(tr!(
                    "No favorites yet: S marks the selected image",
                    "Избранного пока нет: клавиша S отмечает выбранное изображение"
                )
                .into())
            } else if self.in_quick_access() {
                Some(tr!(
                    "No pinned folders yet: Pin to Quick Access is in the context menu of a folder",
                    "Закреплённых папок пока нет: пункт «Закрепить на панели быстрого доступа» есть в контекстном меню папки"
                )
                .into())
            } else if self.deep {
                Some(tr!("No images in this folder and its sub-folders", "В этой папке и вложенных папках нет изображений").into())
            } else {
                Some(tr!("No images in this folder", "В этой папке нет изображений").into())
            };
            if let Some(text) = text {
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(16.0), TEXT_WEAK);
            }
            return None;
        }
        // Auto: the folder's proportions once found, the last ones until
        // then.
        // No images (sub-folders only): nothing to find out, and 1:1
        // must not be remembered for the folder.
        let aspect = match (self.thumb_aspect, &listing) {
            (Some(a), _) => a,
            (None, Some(listing)) if self.scan.is_none() && n > 0 => {
                gallery.auto_aspect(listing, &self.files).unwrap_or(gallery.shown_aspect)
            }
            (None, _) => gallery.shown_aspect,
        };
        if aspect != gallery.shown_aspect {
            // The current image stays where it was on screen.
            if let Some(i) = self.index
                && !gallery.layout.sections.is_empty()
            {
                gallery.scroll = Some(Scroll::Keep(gallery.layout.cell_pos(i).y - gallery.top));
            }
            gallery.shown_aspect = aspect;
        }
        // The columns chosen: the size that fills this frame's width.
        if let Some(columns) = self.thumb_columns {
            self.thumb_size = gallery::size_for_columns(rect.width(), aspect, columns);
        }
        let frame = gallery::frame_size(self.thumb_size, aspect);
        // By folder: a section for each, under a header; not while the
        // listing in one order is still on screen.
        // Duplicates: a section for each group.
        let groups = self.dups.as_ref().is_some_and(|d| d.finder.is_none());
        let sections = (mixed && self.by_folder && self.scan.is_none()) || groups;
        // The sub-folders' section under its header, folded to the header
        // alone; the images then have a header of their own.
        let folded = self.folders_folded;
        let folders_header = if self.folders.is_empty() { 0.0 } else { HEADER };
        let folders_shown = if folded { 0 } else { self.folders.len() };
        let (starts, header) = if sections { (&self.starts[..], HEADER) } else { (&[][..], folders_header) };
        let layout = gallery::Layout::new(rect.width(), frame, folders_shown, n, starts, header, folders_header);
        let cell = layout.cell;
        gallery.page_rows = ((rect.height() / cell.y).floor() as usize).max(1);

        // Follow the current image when it changes (keys, a deletion).
        if self.index.is_some() && self.current != gallery.scrolled_to {
            gallery.scroll.get_or_insert(Scroll::Visible);
        }
        let mut offset = None;
        // The cell with the cursor: a sub-folder's, or the current image's.
        let target = self.folder_focus.filter(|&k| k < self.folders.len() && !folded).map(Cell::Folder).or(self.index.map(Cell::Image));
        if let (Some(scroll), Some(c)) = (gallery.scroll, target) {
            let y = layout.pos(c).y;
            // The header above the first row of a folder comes into view
            // with it.
            let above = match c {
                Cell::Image(i) if layout.sections.iter().any(|s| s.first + layout.columns > i && s.first <= i) => layout.header,
                _ => 0.0,
            };
            let (top, height) = (gallery.top, rect.height());
            let cell_height = match c {
                Cell::Folder(_) => layout.folder_cell.y,
                Cell::Image(_) => cell.y,
            };
            // A cell taller than the grid is shown from its top: brought
            // in by its bottom, it would be scrolled back to its top the
            // next time, and so on.
            let tall = cell_height > height;
            offset = match scroll {
                Scroll::Centre => Some((y - (height - cell_height) / 2.0).max(0.0)),
                Scroll::Visible if y - above < top => Some(y - above),
                Scroll::Visible if tall && y >= top + height => Some(y - above),
                Scroll::Visible if !tall && y + cell_height > top + height => Some(y + cell_height - height),
                Scroll::Visible => None,
                Scroll::Keep(below) => Some((y - below.clamp(0.0, (height - cell_height).max(0.0))).max(0.0)),
            };
            gallery.scroll = None;
            gallery.scrolled_to = self.current.clone();
        }
        // A frame dragged past the top or bottom edge scrolls the grid.
        if self.selection.band.is_some()
            && let Some(p) = ctx.pointer_latest_pos()
        {
            let beyond = if p.y < rect.top() { p.y - rect.top() } else { (p.y - rect.bottom()).max(0.0) };
            if beyond != 0.0 {
                let bottom = (layout.height - rect.height()).max(0.0);
                offset = Some((offset.unwrap_or(gallery.top) + beyond * BAND_SCROLL).clamp(0.0, bottom));
                ctx.request_repaint();
            }
        }
        // The empty space between and after the cells: its right click
        // offers the order. Made before the cells, which are on top of it;
        // drags anywhere on the grid are its own, for the frame that
        // chooses images (the cells take only clicks).
        let background = ui.interact(rect, ui.id().with("grid_background"), Sense::CLICK | Sense::DRAG);
        // Each folder keeps its own scroll position. Dragging chooses
        // images, it does not scroll, even on a touch screen.
        let source = egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() };
        let mut area = egui::ScrollArea::vertical()
            .id_salt(("grid", &listing))
            .auto_shrink([false, false])
            .scroll_source(source);
        if let Some(y) = offset {
            area = area.vertical_scroll_offset(y);
        }

        let fill = self.thumb_fill;
        let frame_px = frame * ppp;
        let mut requests = Vec::new();
        // Each visible cell, and while images are chosen the centre of its
        // circle, which a click alone ticks or unticks.
        let mut cells: Vec<(usize, Response, Option<Pos2>)> = Vec::new();
        let mut folder_cells: Vec<(usize, Response, Option<Pos2>)> = Vec::new();
        // Sub-folders to list for their cells.
        let mut unlisted = Vec::new();
        let mut hovered = None;
        let files = &self.files;
        let folders = &self.folders;
        let folder_focus = self.folder_focus;
        // With a sub-folder's cell under the cursor, the current image is
        // not marked.
        let index = self.index.filter(|_| folder_focus.is_none());
        let (dir, deep) = (self.dir.as_deref(), self.deep);
        // An archive's folders are not opened on their own.
        let archive = self.archive;
        let favorites = &self.favorites;
        let pinned = &self.pinned;
        let selection = &self.selection;
        let badges = self.thumb_badges;
        // The duplicates' marks: the original of each set of the same
        // picture and its copies; the images only alike have none.
        // With what told an original from its copies.
        let marks: std::collections::HashMap<&std::path::Path, (crate::duplicates::Kind, crate::duplicates::Criteria)> = self
            .dups
            .iter()
            .filter(|_| groups)
            .flat_map(|d| &d.groups)
            .flat_map(|g| g.members.iter().zip(&g.kinds).zip(&g.why))
            .filter(|((_, kind), _)| **kind != crate::duplicates::Kind::Alike)
            .map(|((p, kind), why)| (p.as_path(), (*kind, *why)))
            .collect();
        let band = selection.band.as_ref().map(|b| b.start).zip(ctx.pointer_latest_pos());
        // A folder whose header was double-clicked.
        let mut folder = None;
        // The folders' header was clicked: folded, or unfolded.
        let mut fold_clicked = false;
        let out = area.show_viewport(ui, |ui, viewport| {
            ui.set_height(layout.height);
            let origin = ui.max_rect().min;
            let painter = ui.painter().clone();
            if layout.folders_header > 0.0 && viewport.min.y < layout.folders_header {
                let rect = Rect::from_min_size(origin, vec2(ui.max_rect().width(), layout.folders_header));
                folder_header(&painter, rect, folders_title, folders.len(), Some(folded));
                let tip = if folded { tr!("Show the folders", "Показать папки") } else { tr!("Hide the folders", "Скрыть папки") };
                if ui.interact(rect, ui.id().with("folders_header"), Sense::CLICK).on_hover_text(tip).clicked() {
                    fold_clicked = true;
                }
            }
            if layout.header > 0.0 {
                let first = layout.sections.partition_point(|s| s.y + layout.header <= viewport.min.y);
                for (k, s) in layout.sections.iter().enumerate().skip(first) {
                    if s.y >= viewport.max.y {
                        break;
                    }
                    let rect = Rect::from_min_size(origin + vec2(0.0, s.y), vec2(ui.max_rect().width(), layout.header));
                    let name = match files[s.first].parent() {
                        _ if groups => tr!(format!("Group {}", k + 1), format!("Группа {}", k + 1)),
                        // The images after the folders' section.
                        _ if !sections => tr!("Images", "Изображения").to_string(),
                        // From anywhere: the whole path.
                        Some(parent) if in_favorites => parent.display().to_string(),
                        _ => folder_name(dir, &files[s.first]),
                    };
                    folder_header(&painter, rect, &name, layout.len(k), None);
                    // A sub-folder's header opens it; the folder shown has
                    // nothing to open.
                    let parent = files[s.first].parent().filter(|_| sections && !groups);
                    if let Some(parent) = parent.filter(|p| !archive && dir.is_none_or(|d| !crate::folder::same_path(p, d))) {
                        let response = ui
                            .interact(rect, ui.id().with(("header", k)), Sense::CLICK)
                            .on_hover_text(tr!("Double click: open the folder", "Двойной щелчок: открыть папку"));
                        if crate::input::double_clicked(&response) {
                            folder = Some(parent.to_path_buf());
                        }
                    }
                }
            }
            let folder_frame = gallery::folder_frame(frame);
            for k in layout.visible_folders(viewport.min.y, viewport.max.y) {
                let cell = Rect::from_min_size(origin + layout.folder_pos(k), layout.folder_cell);
                let response = ui.interact(cell, ui.id().with(("folder", k)), Sense::CLICK);
                let ground = if folder_focus == Some(k) {
                    FOLDER_SELECTED
                } else if response.hovered() {
                    FOLDER_HOVER
                } else {
                    FOLDER_CELL
                };
                let path = &folders[k];
                // A chosen folder keeps its amber ground, outlined in the
                // accent.
                let chosen = selection.contains_folder(path);
                let outline = if chosen { egui::Stroke::new(2.0, ACCENT) } else { egui::Stroke::NONE };
                painter.rect(cell.shrink(1.0), 3.0, ground, outline, egui::StrokeKind::Inside);
                let square = Rect::from_min_size(pos2(cell.center().x - folder_frame.x / 2.0, cell.top() + PAD), folder_frame);
                // While anything is chosen, its circle in the corner.
                let circle = selection.choosing().then(|| square.left_top() + vec2(TICK_INSET, TICK_INSET));
                let preview = gallery.preview(path).cloned();
                if preview.is_none() {
                    unlisted.push(path.clone());
                }
                // A comic book archive: its cover (the first page) whole,
                // its type in the corner, the name without the extension
                // and the number of pages.
                if comic_cells.get(k).copied().unwrap_or(false) {
                    let mut badge_frame = square;
                    match preview.as_ref().and_then(|p| p.images.first()) {
                        Some(cover) => {
                            let side = gallery::side_needed(square.size() * ppp, false, None);
                            if gallery.needs(cover, side) {
                                requests.push(Request { path: cover.clone(), side });
                            }
                            if let Some(t) = gallery.thumb(cover)
                                && let Some(texture) = &t.texture
                            {
                                let px = vec2(t.px[0] as f32, t.px[1] as f32);
                                let (rect, uv) = gallery::place_thumb(square, px, ppp, false, t.shrunk());
                                painter.image(texture.id(), rect, uv, Color32::WHITE);
                                badge_frame = rect;
                            } else {
                                painter.rect_filled(square.shrink(square.size().min_elem() * 0.08), 2.0, FOLDER_SLOT);
                            }
                        }
                        None if preview.is_some() => folder_outline(&painter, square),
                        None => {
                            painter.rect_filled(square.shrink(square.size().min_elem() * 0.08), 2.0, FOLDER_SLOT);
                        }
                    }
                    type_badge(&painter, badge_frame, path);
                    let name = path.file_stem().map_or_else(|| file_name(path), |s| s.to_string_lossy().into_owned());
                    let name = match &preview {
                        Some(p) if p.count > 0 => format!("{name} · {}", p.count),
                        _ => name,
                    };
                    label(&painter, &name, cell, square.bottom() + 2.0);
                    if let Some(c) = circle {
                        tick(&painter, c, chosen);
                        if response.hover_pos().is_some_and(|p| p.distance(c) <= TICK_REACH) {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    }
                    let response = response.on_hover_text(file_name(path));
                    folder_cells.push((k, response, circle));
                    continue;
                }
                // No images: a folder's outline instead of empty places.
                if preview.as_ref().is_some_and(|p| p.count == 0) {
                    folder_outline(&painter, square);
                    let name = file_name(path);
                    label(&painter, &name, cell, square.bottom() + 2.0);
                    key_badge(&painter, cell, pinned.key(path));
                    if let Some(c) = circle {
                        tick(&painter, c, chosen);
                        if response.hover_pos().is_some_and(|p| p.distance(c) <= TICK_REACH) {
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                    }
                    folder_cells.push((k, response, circle));
                    continue;
                }
                let slots = mosaic(&painter, square, ppp);
                // Its first images, cropped to their places.
                let side = gallery::side_needed(slots[0].size() * ppp, true, None);
                for (slot, image) in slots.iter().zip(preview.iter().flat_map(|p| &p.images)) {
                    if gallery.needs(image, side) {
                        requests.push(Request { path: image.clone(), side });
                    }
                    if let Some(t) = gallery.thumb(image)
                        && let Some(texture) = &t.texture
                    {
                        let px = vec2(t.px[0] as f32, t.px[1] as f32);
                        let (rect, uv) = gallery::place_thumb(*slot, px, ppp, true, true);
                        painter.image(texture.id(), rect, uv, Color32::WHITE);
                    }
                }
                let name = file_name(path);
                let name = match &preview {
                    Some(p) if p.count > 0 => format!("{name} · {}", p.count),
                    _ => name,
                };
                label(&painter, &name, cell, square.bottom() + 2.0);
                key_badge(&painter, cell, pinned.key(path));
                if let Some(c) = circle {
                    tick(&painter, c, chosen);
                    if response.hover_pos().is_some_and(|p| p.distance(c) <= TICK_REACH) {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
                folder_cells.push((k, response, circle));
            }
            let visible = layout.visible(viewport.min.y, viewport.max.y);
            for i in visible.clone() {
                let cell = Rect::from_min_size(origin + layout.cell_pos(i), cell);
                let response = ui.interact(cell, ui.id().with(("cell", i)), Sense::CLICK);
                let path = &files[i];
                // Which sub-folder it is in; for a favourite, where it is.
                let response = match dir.filter(|_| deep).and_then(|d| path.strip_prefix(d).ok()) {
                    _ if in_favorites => response.on_hover_text(path.display().to_string()),
                    Some(relative) => response.on_hover_text(relative.to_string_lossy()),
                    None => response,
                };
                // Chosen images in the accent; with none chosen, the current
                // image in grey, as it always was.
                let choosing = selection.choosing();
                let chosen = selection.contains(path);
                if chosen {
                    let outline = egui::Stroke::new(2.0, ACCENT);
                    painter.rect(cell.shrink(1.0), 3.0, CELL_CHOSEN, outline, egui::StrokeKind::Inside);
                } else if !choosing && index == Some(i) {
                    painter.rect_filled(cell.shrink(1.0), 3.0, CELL_SELECTED);
                } else if response.hovered() {
                    painter.rect_filled(cell.shrink(1.0), 3.0, CELL_HOVER);
                }
                // Where Shift goes from: inside the accent when chosen.
                if choosing && index == Some(i) {
                    let inset = if chosen { 3.5 } else { 1.0 };
                    painter.rect_stroke(cell.shrink(inset), 2.0, egui::Stroke::new(1.0, CELL_FOCUS), egui::StrokeKind::Inside);
                }
                if response.hovered() {
                    hovered = Some(path.clone());
                }
                let square = Rect::from_min_size(pos2(cell.center().x - frame.x / 2.0, cell.top() + PAD), frame);
                let ratio = gallery.cache.get(path).and_then(|t| t.ratio());
                let side = gallery::side_needed(frame_px, fill, ratio);
                if gallery.needs(path, side) {
                    requests.push(Request { path: path.clone(), side });
                }
                // The image's corners: the star of a favourite goes in the
                // right one, the tick of a chosen image in the left.
                let mut corner = square.right_top();
                let mut left = square.left_top();
                let mut bottom = square.left_bottom();
                // The thumbnail on screen, the image's size and the file's.
                let mut shown = None;
                match gallery.thumb(path) {
                    Some(t) => match &t.texture {
                        Some(texture) => {
                            let px = vec2(t.px[0] as f32, t.px[1] as f32);
                            let (rect, uv) = gallery::place_thumb(square, px, ppp, fill, t.shrunk());
                            painter.image(texture.id(), rect, uv, Color32::WHITE);
                            corner = rect.right_top();
                            left = rect.left_top();
                            bottom = rect.left_bottom();
                            shown = Some((rect, t.width, t.height, t.file_size, t.modified, t.created));
                        }
                        None => {
                            let ext = path.extension().map(|e| e.to_string_lossy().to_uppercase()).unwrap_or_default();
                            painter.text(square.center(), Align2::CENTER_CENTER, ext, FontId::proportional(13.0), TEXT_WEAK);
                        }
                    },
                    None => {
                        painter.rect_filled(square.shrink(frame.min_elem() * 0.08), 2.0, CELL_EMPTY);
                    }
                }
                if favorites.contains(path) {
                    star(&painter, corner);
                }
                // Along the bottom of a thumbnail large enough: the type on
                // the right, the dimensions and the size on the left, a
                // duplicate's mark above them.
                let large = shown.is_some_and(|(rect, ..)| rect.width() >= BADGES_MIN.x && rect.height() >= BADGES_MIN.y);
                let mark = marks.get(path.as_path()).copied();
                // Among duplicates, what told the original from its copies
                // is shown even when its badge is not, green on the
                // original, red on the copy.
                let why = mark.map_or_else(Default::default, |(_, why)| why);
                if let Some((rect, w, h, size, modified, created)) = shown.filter(|_| large && (badges.any() || why != Default::default())) {
                    use crate::duplicates::{Criterion, Kind};
                    let original = matches!(mark, Some((Kind::Original(_), _)));
                    let tone = |c: Criterion| match why.has(c) {
                        true if original => BETTER,
                        true => WORSE,
                        false => TEXT,
                    };
                    let shows = |b: Badge, c: Criterion| badges.has(b) || why.has(c);
                    let kind = if badges.has(Badge::Type) { type_badge(&painter, rect, path) } else { vec2(0.0, 0.0) };
                    // The lines from the bottom up.
                    let mut lines: Vec<Vec<(String, Color32)>> = vec![Vec::new()];
                    if shows(Badge::Dimensions, Criterion::Pixels) && w > 0 && h > 0 {
                        lines[0].push((format!("{w}×{h}"), tone(Criterion::Pixels)));
                    }
                    if shows(Badge::FileSize, Criterion::FileSize) && size > 0 {
                        lines[0].push((crate::format::file_size(size), tone(Criterion::FileSize)));
                    }
                    let date = |prefix: &str, filetime: u64| crate::win::local_date(filetime).map(|d| format!("{prefix} {d}"));
                    if shows(Badge::DateModified, Criterion::Modified)
                        && let Some(d) = date(tr!("mod.", "изм."), modified)
                    {
                        lines.push(vec![(d, tone(Criterion::Modified))]);
                    }
                    if shows(Badge::DateCreated, Criterion::Created)
                        && let Some(d) = date(tr!("cr.", "созд."), created)
                    {
                        lines.push(vec![(d, tone(Criterion::Created))]);
                    }
                    let info = info_lines(&painter, rect, &lines, kind.x);
                    // The mark goes above the badges.
                    let row = info.max(kind.y);
                    if row > 0.0 {
                        bottom.y -= row + 2.0;
                    }
                }
                // A thumbnail too small for a badge (a stripe, an icon):
                // the mark under it, in the corner of its frame.
                if shown.is_some() && !large {
                    bottom = square.left_bottom();
                }
                if let Some((kind, _)) = mark {
                    duplicate_badge(&painter, bottom, kind);
                }
                let circle = choosing.then(|| left + vec2(TICK_INSET, TICK_INSET));
                if let Some(c) = circle {
                    tick(&painter, c, chosen);
                    if response.hover_pos().is_some_and(|p| p.distance(c) <= TICK_REACH) {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                }
                label(&painter, &file_name(path), cell, square.bottom() + 2.0);
                cells.push((i, response, circle));
            }
            if let Some((start, pointer)) = band {
                let r = Rect::from_two_pos(origin + start.to_vec2(), pointer);
                painter.rect(r, 0.0, ACCENT.gamma_multiply(0.15), egui::Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
            }
            visible
        });
        gallery.top = out.state.offset.y;
        gallery.want_previews(unlisted, order);
        let columns = layout.columns;
        gallery.layout = layout;

        // A screen ahead, then half a screen back, as many as the budget
        // keeps besides the visible ones.
        let visible = out.inner;
        let page = visible.len().max(1);
        let room = gallery::cells_in_budget(gallery::side_needed(frame_px, fill, None)).saturating_sub(cells.len());
        let ahead = visible.end..(visible.end + page).min(n);
        let back = visible.start.saturating_sub(page / 2 + columns)..visible.start;
        for i in ahead.chain(back.rev()).take(room) {
            let ratio = gallery.cache.get(&self.files[i]).and_then(|t| t.ratio());
            let side = gallery::side_needed(frame_px, fill, ratio);
            if gallery.needs(&self.files[i], side) {
                requests.push(Request { path: self.files[i].clone(), side });
            }
        }
        gallery.want(requests);

        // The image under the pointer is decoded ahead (see `App::wanted`).
        match hovered {
            Some(p) if gallery.hovered.as_ref().is_none_or(|(h, _)| *h != p) => {
                gallery.hovered = Some((p, std::time::Instant::now()));
                ctx.request_repaint_after(HOVER_DELAY);
            }
            Some(_) => {}
            None => gallery.hovered = None,
        }

        let mut opened = None;
        let modifiers = ctx.input(|i| i.modifiers);
        // A click puts the cursor on a sub-folder (with Ctrl or Shift, or on
        // its circle, chooses it as images are), a double click opens it.
        for (k, response, circle) in folder_cells {
            let on_circle = circle.zip(response.interact_pointer_pos()).is_some_and(|(c, p)| p.distance(c) <= TICK_REACH);
            if response.clicked() {
                self.click_folder(k, if on_circle { egui::Modifiers::CTRL } else { modifiers });
            }
            if response.secondary_clicked() {
                self.right_click_folder(k);
            }
            if crate::input::double_clicked(&response) && !modifiers.ctrl && !modifiers.shift && !on_circle {
                folder = self.folders.get(k).cloned();
            }
            crate::ui::context_menu(&response, |ui| self.folder_menu(ui));
        }
        for (i, response, circle) in cells {
            if response.clicked() || response.secondary_clicked() {
                self.folder_focus = None;
            }
            // The circle of a cell ticks or unticks it, as Ctrl+click does
            // anywhere on the cell.
            let on_circle = circle.zip(response.interact_pointer_pos()).is_some_and(|(c, p)| p.distance(c) <= TICK_REACH);
            if response.clicked() {
                self.click_cell(i, if on_circle { egui::Modifiers::CTRL } else { modifiers });
            }
            if response.secondary_clicked() {
                self.right_click_cell(i);
            }
            // Ctrl and Shift choose, as does the circle; a double click with
            // them opens nothing.
            if crate::input::double_clicked(&response) && !modifiers.ctrl && !modifiers.shift && !on_circle {
                opened = Some(i);
            }
            crate::ui::context_menu(&response, |ui| self.cell_menu(ui));
        }
        // A click on the empty space chooses nothing.
        if background.clicked() && !modifiers.ctrl {
            self.selection.clear();
        }
        self.drag_band(&ctx, &background, rect);
        if fold_clicked {
            self.folders_folded = !self.folders_folded;
            self.folder_focus = None;
            if let Some(gallery) = &mut self.gallery {
                gallery.scroll = Some(Scroll::Visible);
            }
        }
        let sections = mixed && self.by_folder && !self.dups_shown();
        crate::ui::context_menu(&background, |ui| {
            self.show_menu_bar_item(ui);
            ui.menu_button(tr!("Sort", "Сортировка"), |ui| self.sort_menu(ui));
            self.duplicates_items(ui);
            self.badges_menu(ui);
            if sections {
                self.follow_item(ui);
            }
            self.new_folder_item(ui);
            if !self.files.is_empty() {
                self.pdf_item(ui, false);
            }
            if let Some(dir) = self.pinnable_dir() {
                ui.separator();
                self.pin_item(ui, dir, true);
            }
            if self.in_favorites() {
                ui.separator();
                self.favorites_items(ui);
                ui.separator();
                self.clear_favorites_item(ui);
            }
            if self.in_quick_access() {
                ui.separator();
                self.unpin_all_item(ui);
            }
        });
        // As if chosen in the tree, with its sub-folders still.
        if let Some(dir) = folder {
            self.open_subfolder(&ctx, dir);
        }
        // The path, drawn before the grid, shows the folder at its top.
        if self.scrolled_folder() != self.path_folder {
            ctx.request_repaint();
        }
        opened
    }

    /// Right click on a sub-folder's cell, which then has the cursor.
    fn folder_menu(&mut self, ui: &mut Ui) {
        self.show_menu_bar_item(ui);
        self.item(ui, tr!("Open", "Открыть").into(), Cmd::OpenFolder, true);
        self.item(ui, tr!("Show in Explorer", "Показать в Проводнике").into(), Cmd::ShowInExplorer, true);
        ui.separator();
        self.rename_item(ui, true);
        self.delete_item(ui, true);
        ui.separator();
        ui.menu_button(tr!("Sort", "Сортировка"), |ui| self.sort_menu(ui));
        self.new_folder_item(ui);
        // A comic book archive's cell is not pinned.
        if let Some(dir) = self.focused_folder().filter(|d| !self.is_comic_cell(d)) {
            ui.separator();
            self.pin_item(ui, dir.clone(), false);
            // A pinned folder's key (Alt+1 to Alt+9).
            if self.pinned.contains(&dir)
                && let Some(key) = crate::tree::key_menu(ui, &self.pinned.entries(), &dir, self.pinned.key(&dir))
            {
                self.set_pin_key(dir, key);
            }
        }
    }

    /// Make a folder in the folder shown (not the favourites, Quick Access
    /// or an archive).
    fn new_folder_item(&mut self, ui: &mut Ui) {
        let enabled = self.dir.as_deref().is_some_and(|d| !crate::favorites::is_virtual(d)) && !self.archive;
        self.item(ui, tr!("New Folder…", "Новая папка…").into(), Cmd::NewFolder, enabled);
    }

    /// The frame dragged over the grid (from anywhere on it): the images it
    /// touches are chosen, with Ctrl besides those chosen before.
    fn drag_band(&mut self, ctx: &egui::Context, background: &Response, rect: Rect) {
        let Some(top) = self.gallery.as_ref().map(|g| g.top) else { return };
        let to_grid = |p: Pos2| pos2(p.x - rect.min.x, p.y - rect.min.y + top);
        if background.drag_started_by(PointerButton::Primary)
            && let Some(origin) = ctx.input(|i| i.pointer.press_origin())
        {
            let ctrl = ctx.input(|i| i.modifiers.ctrl);
            let before = if ctrl { self.chosen_or_current() } else { Default::default() };
            let before_folders = if ctrl { self.selection.chosen_folders() } else { Default::default() };
            self.selection.band = Some(crate::selection::Band { start: to_grid(origin), before, before_folders });
            // The images chosen are the file commands' again.
            self.folder_focus = None;
        }
        let Some(band) = &self.selection.band else { return };
        if !background.dragged() {
            self.selection.band = None;
            return;
        }
        let Some(p) = background.interact_pointer_pos() else { return };
        let Some(gallery) = &self.gallery else { return };
        let area = Rect::from_two_pos(band.start, to_grid(p));
        let cells = gallery.layout.cells_in(area);
        let folder_cells = gallery.layout.folders_in(area);
        let (before, before_folders) = (band.before.clone(), band.before_folders.clone());
        let chosen: Vec<_> = cells.into_iter().filter_map(|i| self.files.get(i).cloned()).collect();
        self.selection.set(&before, chosen);
        let chosen: Vec<_> = folder_cells.into_iter().filter_map(|k| self.folders.get(k).cloned()).collect();
        self.selection.set_folders(&before_folders, chosen);
    }

    /// Keep the current image in view when the cells change size.
    fn thumb_size_changed(&mut self) {
        if let Some(g) = &mut self.gallery {
            g.scroll = Some(Scroll::Visible);
        }
    }

    /// The width of the grid and the proportions of its cells in the last
    /// frame, for the number of columns.
    fn grid_width_aspect(&self) -> Option<(f32, f32)> {
        let g = self.gallery.as_ref()?;
        (g.layout.columns > 0).then_some((g.layout.columns as f32 * g.layout.cell.x, g.shown_aspect))
    }

    /// Larger (`up`) or smaller cells by a step: one column fewer or more
    /// while the columns are chosen, else the next of `fits` (Ctrl+Wheel,
    /// the sizes that fill the width) or of the fixed steps (+ and -).
    pub(crate) fn step_thumb_size(&mut self, up: bool, fits: Option<&[f32]>) {
        if let Some(columns) = self.thumb_columns
            && let Some((width, aspect)) = self.grid_width_aspect()
        {
            self.thumb_columns = Some(gallery::step_columns(width, aspect, columns, up));
        } else if let Some(fits) = fits {
            self.thumb_size = gallery::step_fit(self.thumb_size, fits, up);
        } else {
            self.thumb_size = gallery::step_size(self.thumb_size, up);
        }
    }

    /// Right click on a cell, which is then the current image.
    fn cell_menu(&mut self, ui: &mut Ui) {
        self.show_menu_bar_item(ui);
        self.item(ui, tr!("Open", "Открыть").into(), Cmd::Gallery, true);
        ui.separator();
        self.favorite_item(ui, true);
        if self.can_go_to_folder() {
            self.go_to_folder_item(ui);
        }
        if self.in_favorites() {
            self.favorites_items(ui);
        }
        ui.separator();
        self.file_items(ui, true);
        ui.separator();
        ui.menu_button(tr!("Sort", "Сортировка"), |ui| self.sort_menu(ui));
        ui.separator();
        self.delete_item(ui, true);
    }
}

/// The path above the grid as folders separated by arrows, those that open
/// underlined under the pointer, the full path in each one's tooltip; the
/// first ones give way to "…" when it is too long. Returns the folder
/// clicked, and the responses of all of them for their context menu.
fn breadcrumbs(ui: &mut Ui, crumbs: &[Crumb]) -> (Option<std::path::PathBuf>, Vec<Response>) {
    let font = FontId::proportional(CRUMB_FONT);
    // A drive is named without its backslash.
    let name = |p: &std::path::Path| match p.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => p.display().to_string().trim_end_matches('\\').to_string(),
    };
    let names: Vec<String> = crumbs.iter().map(|c| name(&c.path)).collect();
    let space = ui.spacing().item_spacing.x;
    let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), TEXT).size().x + space;
    let arrow_width = width("›");
    let widths: Vec<f32> = names.iter().map(|n| width(n) + arrow_width).collect();
    let available = ui.available_width();
    let mut first = 0;
    let mut total: f32 = widths.iter().sum();
    while first + 1 < crumbs.len() && total > available {
        if first == 0 {
            total += width("…") + arrow_width;
        }
        total -= widths[first];
        first += 1;
    }
    let arrow = |ui: &mut Ui| ui.add(egui::Label::new(RichText::new("›").size(CRUMB_FONT).color(TEXT_WEAK)).selectable(false));
    let mut responses = Vec::new();
    let mut clicked = None;
    if first > 0 {
        let tip = crumbs[first - 1].path.display().to_string();
        let more = egui::Label::new(RichText::new("…").size(CRUMB_FONT).color(TEXT_WEAK)).selectable(false);
        responses.push(ui.add(more.sense(Sense::click())).on_hover_text(tip));
        arrow(ui);
    }
    for (k, crumb) in crumbs.iter().enumerate().skip(first) {
        if k > first {
            arrow(ui);
        }
        let colour = if crumb.scrolled { TEXT } else { TEXT_WEAK };
        let label = egui::Label::new(RichText::new(&names[k]).size(CRUMB_FONT).color(colour)).selectable(false).truncate();
        let response = ui.add(label.sense(Sense::click()));
        if crumb.open && response.hovered() {
            let r = response.rect;
            ui.painter().hline(r.x_range(), r.bottom() - 1.0, egui::Stroke::new(1.0, colour));
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if crumb.open && response.clicked() {
            clicked = Some(crumb.path.clone());
        }
        responses.push(response.on_hover_text(crumb.path.display().to_string()));
    }
    (clicked, responses)
}

/// The folder of `file` as its header shows it: its path from `dir`, the
/// folder shown, or the name of `dir` itself.
fn folder_name(dir: Option<&std::path::Path>, file: &std::path::Path) -> String {
    let parent = file.parent().unwrap_or(file);
    match dir.and_then(|d| parent.strip_prefix(d).ok()) {
        Some(relative) if !relative.as_os_str().is_empty() => relative.to_string_lossy().into_owned(),
        _ => file_name(dir.unwrap_or(parent)),
    }
}

/// The header of a folder's images in the grid: its name, how many images
/// it has, and a line to the right edge.
/// A header over a section of the grid: its name, its count and a line;
/// with `fold`, a triangle for the folders' section, pointing right while
/// it is folded.
fn folder_header(painter: &Painter, rect: Rect, name: &str, count: usize, fold: Option<bool>) {
    let y = rect.center().y + 2.0;
    let mut left = rect.left() + PAD + 4.0;
    if let Some(folded) = fold {
        let (c, r) = (pos2(left + 4.0, y), 4.0);
        let points = if folded {
            vec![c + vec2(-r * 0.6, -r), c + vec2(r * 0.8, 0.0), c + vec2(-r * 0.6, r)]
        } else {
            vec![c + vec2(-r, -r * 0.6), c + vec2(r, -r * 0.6), c + vec2(0.0, r * 0.8)]
        };
        painter.add(egui::Shape::convex_polygon(points, TEXT_WEAK, egui::Stroke::NONE));
        left += 16.0;
    }
    let mut job = LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(13.0), TEXT);
    job.wrap = TextWrapping::truncate_at_width(rect.width() * 0.7);
    let name = painter.layout_job(job);
    let count = painter.layout_no_wrap(count.to_string(), FontId::proportional(12.0), TEXT_WEAK);
    painter.galley(pos2(left, y - name.size().y / 2.0), name.clone(), TEXT);
    let x = left + name.size().x + 8.0;
    painter.galley(pos2(x, y - count.size().y / 2.0), count.clone(), TEXT_WEAK);
    let x = x + count.size().x + 10.0;
    let right = rect.right() - PAD - 4.0;
    if x < right {
        painter.hline(x..=right, y, egui::Stroke::new(1.0, HEADER_LINE));
    }
}

/// The star of a favourite in the top right corner of its thumbnail, on a
/// dark disc so that it shows on any image.
/// A folder's outline in the middle of `frame`, small.
fn folder_outline(painter: &Painter, frame: Rect) {
    let side = (frame.size().min_elem() * 0.35).clamp(16.0, 64.0);
    let stroke = egui::Stroke::new((side / 24.0).max(1.0), FOLDER_LINE);
    let body = Rect::from_center_size(frame.center() + vec2(0.0, side * 0.06), vec2(side, side * 0.72));
    let tab = [
        body.left_top(),
        body.left_top() + vec2(0.0, -side * 0.12),
        body.left_top() + vec2(side * 0.36, -side * 0.12),
        body.left_top() + vec2(side * 0.44, 0.0),
    ];
    painter.add(egui::Shape::line(tab.to_vec(), stroke));
    painter.rect_stroke(body, side * 0.06, stroke, egui::StrokeKind::Middle);
}

/// The places of four pictures in two rows filling `frame`, the frame of
/// an image's thumbnail, drawn empty and returned (on whole pixels).
fn mosaic(painter: &Painter, frame: Rect, ppp: f32) -> [Rect; gallery::PREVIEW_IMAGES] {
    let snap = |v: f32| (v * ppp).round() / ppp;
    let gap = snap(2.0);
    let inner = Rect::from_min_max(pos2(snap(frame.min.x), snap(frame.min.y)), pos2(snap(frame.max.x), snap(frame.max.y)));
    let (w, h) = (snap((inner.width() - gap) / 2.0), snap((inner.height() - gap) / 2.0));
    let slot = |col: f32, row: f32| Rect::from_min_size(inner.min + vec2(col * (w + gap), row * (h + gap)), vec2(w, h));
    let slots = [slot(0.0, 0.0), slot(1.0, 0.0), slot(0.0, 1.0), slot(1.0, 1.0)];
    for s in &slots {
        painter.rect_filled(*s, 1.5, FOLDER_SLOT);
    }
    slots
}

fn star(painter: &Painter, corner: egui::Pos2) {
    let c = corner + vec2(-10.0, 10.0);
    painter.circle_filled(c, 9.0, Color32::from_black_alpha(150));
    super::paint_star(painter, c, 6.5, Some(super::STAR), super::STAR);
}

/// The circle's centre from the image's top left corner, and how near it a
/// click ticks it (a little beyond the circle, as it is small).
const TICK_INSET: f32 = 10.0;
const TICK_REACH: f32 = 11.0;

/// The mark of choosing at `c`, in the top left corner of a thumbnail: a
/// tick on the accent when chosen, otherwise an empty circle; a click on
/// either ticks or unticks the image.
fn tick(painter: &Painter, c: Pos2, chosen: bool) {
    if chosen {
        painter.circle(c, 8.0, ACCENT, egui::Stroke::new(1.5, Color32::WHITE));
        let points = vec![c + vec2(-3.6, 0.2), c + vec2(-1.0, 2.8), c + vec2(3.8, -2.6)];
        painter.add(egui::Shape::line(points, egui::Stroke::new(1.8, Color32::WHITE)));
    } else {
        painter.circle(c, 8.0, Color32::from_black_alpha(90), egui::Stroke::new(1.5, Color32::from_white_alpha(200)));
    }
}

/// The file type of `path` ("JPG", "CBZ") in the bottom right corner of
/// `frame` (its thumbnail, a comic book's cover), in the colours of its
/// file type icon; its size, zero for none.
fn type_badge(painter: &Painter, frame: Rect, path: &std::path::Path) -> egui::Vec2 {
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    let rgb = |c: [u8; 3]| Color32::from_rgb(c[0], c[1], c[2]);
    // A type qview registers, in its icon's colours; any other (a codec's,
    // a file of another extension) by its extension in grey.
    let (label, ink, band) = match crate::filetypes::FILE_TYPES.iter().find(|t| t.extensions.contains(&ext.as_str())) {
        Some(t) => (t.label.to_owned(), rgb(t.ink), rgb(t.band)),
        None if !ext.is_empty() => (ext.to_uppercase(), Color32::WHITE, COPY_BADGE),
        None => return vec2(0.0, 0.0),
    };
    let galley = painter.layout_no_wrap(label, FontId::proportional(11.0), ink);
    let size = galley.size() + vec2(8.0, 2.0);
    let badge = Rect::from_min_size(frame.right_bottom() - size - vec2(3.0, 3.0), size);
    painter.rect(badge, 3.0, band, egui::Stroke::new(1.0, Color32::from_black_alpha(140)), egui::StrokeKind::Inside);
    painter.galley(badge.min + vec2(4.0, 1.0), galley, ink);
    size
}

/// `lines` of coloured parts (the dimensions and the file size, the
/// dates) in the bottom left corner of the thumbnail `frame`, the first
/// not empty at the bottom beside `reserved` points on the right, each
/// above the one
/// before; a line too wide keeps its first part, or is left out, and lines
/// stop below the top corners. The height taken, 0 for none.
fn info_lines(painter: &Painter, frame: Rect, lines: &[Vec<(String, Color32)>], reserved: f32) -> f32 {
    let font = FontId::proportional(11.0);
    let layout = |parts: &[(String, Color32)]| {
        let mut job = LayoutJob::default();
        for (k, (text, colour)) in parts.iter().enumerate() {
            if k > 0 {
                job.append(" · ", 0.0, egui::TextFormat::simple(font.clone(), TEXT));
            }
            job.append(text, 0.0, egui::TextFormat::simple(font.clone(), *colour));
        }
        painter.layout_job(job)
    };
    let bottom = frame.bottom() - 3.0;
    let mut y = bottom;
    for parts in lines.iter().filter(|p| !p.is_empty()) {
        // The line at the bottom, whichever it is, leaves the type its room.
        let room = frame.width() - 6.0 - if y == bottom && reserved > 0.0 { reserved + 4.0 } else { 0.0 };
        let fits = |g: &std::sync::Arc<egui::Galley>| g.size().x + 8.0 <= room;
        let galley = Some(layout(parts)).filter(fits).or_else(|| Some(layout(&parts[..1])).filter(fits));
        let Some(galley) = galley else { continue };
        let size = galley.size() + vec2(8.0, 2.0);
        // Not into the corners at the top (the tick, the star).
        if y - size.y < frame.top() + 24.0 {
            break;
        }
        let badge = Rect::from_min_size(pos2(frame.left() + 3.0, y - size.y), size);
        painter.rect_filled(badge, 3.0, Color32::from_rgba_unmultiplied(0x10, 0x10, 0x10, 0xc0));
        painter.galley(badge.min + vec2(4.0, 1.0), galley, TEXT);
        y -= size.y + 2.0;
    }
    if y < bottom { bottom - y - 2.0 } else { 0.0 }
}

/// The file name under a thumbnail, cut short with an ellipsis.
fn label(painter: &Painter, name: &str, cell: Rect, top: f32) {
    let mut job = LayoutJob::simple_singleline(name.to_owned(), FontId::proportional(12.0), TEXT);
    job.wrap = TextWrapping::truncate_at_width(cell.width() - 2.0 * PAD);
    let galley = painter.layout_job(job);
    let pos = pos2(cell.center().x - galley.size().x / 2.0, top + (LABEL - galley.size().y) / 2.0);
    painter.galley(pos, galley, TEXT);
}

/// "Original" (in the accent) or "Copy" (grey) in the bottom left corner
/// of the thumbnail at `corner`: in a group of duplicates, the image
/// recommended to keep and the copies of it, which Select Copies chooses;
/// numbered when the group holds several pictures ("Original 2", "Copy 2").
fn duplicate_badge(painter: &Painter, corner: Pos2, kind: crate::duplicates::Kind) {
    use crate::duplicates::Kind;
    let (text, n, fill) = match kind {
        Kind::Original(n) => (tr!("Original", "Оригинал"), n, ACCENT),
        Kind::Copy(n) => (tr!("Copy", "Копия"), n, COPY_BADGE),
        Kind::Alike => return,
    };
    let text = if n > 0 { format!("{text} {n}") } else { text.to_owned() };
    let galley = painter.layout_no_wrap(text, FontId::proportional(11.0), Color32::WHITE);
    let size = galley.size() + vec2(8.0, 2.0);
    let badge = Rect::from_min_size(corner + vec2(3.0, -size.y - 3.0), size);
    painter.rect(badge, 3.0, fill, egui::Stroke::new(1.0, Color32::from_black_alpha(140)), egui::StrokeKind::Inside);
    painter.galley(badge.min + vec2(4.0, 1.0), galley, Color32::WHITE);
}

/// The smallest thumbnail on screen that gets the badges (View → Thumbnail
/// Badges), in points: smaller ones would be covered by them.
const BADGES_MIN: egui::Vec2 = vec2(64.0, 40.0);

/// What made an original the original: green on it, red on its copy.
const BETTER: Color32 = Color32::from_rgb(0x6c, 0xd4, 0x78);
const WORSE: Color32 = Color32::from_rgb(0xff, 0x7a, 0x7a);

/// The ground of a copy's badge.
const COPY_BADGE: Color32 = Color32::from_rgb(0x5a, 0x5a, 0x5a);

/// A pinned folder's key ("Alt+3") in the top left corner of its cell, if
/// it has one.
fn key_badge(painter: &Painter, cell: Rect, key: Option<u8>) {
    let Some(k) = key else { return };
    let galley = painter.layout_no_wrap(format!("Alt+{k}"), FontId::proportional(11.0), TEXT);
    let size = galley.size() + vec2(8.0, 4.0);
    let badge = Rect::from_min_size(cell.min + vec2(PAD + 1.0, PAD + 1.0), size);
    painter.rect_filled(badge, 3.0, Color32::from_rgba_unmultiplied(0x10, 0x10, 0x10, 0xc0));
    painter.galley(badge.min + vec2(4.0, 2.0), galley, TEXT);
}

/// A vertical line between groups of controls in the bar.
fn bar_separator(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(1.0, 18.0), Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), egui::Stroke::new(1.0, BAR_SEPARATOR));
}
/// A button of the filter's bar: the kind of term, the choice in effect
/// after a colon (accented then), and a triangle for its menu.
fn menu_button(ui: &mut Ui, title: &str, value: Option<&str>) -> Response {
    let text = match value {
        Some(v) => format!("{title}: {v}"),
        None => title.to_string(),
    };
    let active = value.is_some();
    let response = ui.add(egui::Button::new(RichText::new(format!("{text}    ")).size(12.5)).selected(active).corner_radius(4.0));
    let colour = ui.style().interact_selectable(&response, active).text_color();
    let c = pos2(response.rect.right() - 10.0, response.rect.center().y);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![c + vec2(-3.5, -1.8), c + vec2(3.5, -1.8), c + vec2(0.0, 2.2)],
        colour,
        egui::Stroke::NONE,
    ));
    response
}

/// A menu of one kind of term: Any (the filter without one) and
/// `presets` (label, term), one of which takes the place of the filter's
/// term of that kind (`query::toggle`); a term written by hand is named
/// on the button as it is.
fn choice_menu(ui: &mut Ui, title: &str, slot: Slot, presets: &[(String, String)], text: &mut String) {
    let current = query::term_of(text, slot).map(str::to_string);
    let chosen = presets.iter().find(|(_, t)| query::has(text, t)).map(|(l, _)| l.clone());
    let response = menu_button(ui, title, chosen.or(current.clone()).as_deref());
    egui::Popup::menu(&response).show(|ui| {
        if ui.selectable_label(current.is_none(), tr!("Any", "Не важно")).clicked() {
            *text = query::clear(text, slot);
        }
        for (label, term) in presets {
            let on = query::has(text, term);
            if ui.selectable_label(on, label).on_hover_text(term.as_str()).clicked() && !on {
                *text = query::toggle(text, term);
            }
        }
    });
}

/// The types' menu: several may be ticked (`type:jpg,png`), so it stays
/// open until a click outside it.
fn type_menu(ui: &mut Ui, text: &mut String) {
    const TYPES: [(&str, &str); 11] = [
        ("JPEG", "jpg"),
        ("PNG", "png"),
        ("HEIC", "heic"),
        ("AVIF", "avif"),
        ("WebP", "webp"),
        ("GIF", "gif"),
        ("TIFF", "tif"),
        ("BMP", "bmp"),
        ("RAW", "raw"),
        ("JPEG XL", "jxl"),
        ("SVG", "svg"),
    ];
    let value = query::types_of(text);
    let response = menu_button(ui, tr!("Type", "Тип"), value.as_deref());
    egui::Popup::menu(&response).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
        if ui.selectable_label(value.is_none(), tr!("Any", "Не важно")).clicked() {
            *text = query::clear(text, Slot::Type);
            ui.close();
        }
        ui.separator();
        for (label, ext) in TYPES {
            let term = format!("type:{ext}");
            let mut on = query::has(text, &term);
            if ui.checkbox(&mut on, label).changed() {
                *text = query::toggle(text, &term);
            }
        }
    });
}

/// The filter's syntax, for the ⓘ beside its field, with the words it
/// does not understand first.
fn filter_syntax(ui: &mut Ui, unknown: &[String]) {
    let rows: [(&str, String); 9] = [
        ("beach *.png", tr!("the name holds the words; a mask with * and ?", "в имени есть слова; маска с * и ?").into()),
        ("-copy  -type:gif", tr!("not: before any term", "не: перед любым условием").into()),
        ("type:jpg,png  type:raw", tr!("file type", "тип файла").into()),
        (">5mb  <200kb  size:1mb..5mb", tr!("file size", "размер файла").into()),
        ("date:2024-05  date:>=17.05.2024", tr!("date modified", "дата изменения").into()),
        ("taken:2023  created:2024..", tr!("date taken (else modified), created", "дата съёмки (иначе изменения), создания").into()),
        ("portrait  landscape  square", tr!("orientation", "ориентация").into()),
        ("width:>=1920  height:<1000  mp:>12", tr!("width, height, megapixels", "ширина, высота, мегапиксели").into()),
        ("rating:>=3", tr!("Windows' rating in stars", "оценка Windows в звёздах").into()),
    ];
    ui.spacing_mut().item_spacing.y = 4.0;
    if !unknown.is_empty() {
        let words = unknown.join("  ");
        ui.label(RichText::new(tr!(format!("Not understood, left out: {words}"), format!("Не понято, пропущено: {words}"))).color(FILTER_UNKNOWN));
        ui.separator();
    }
    let grid = egui::Grid::new("gallery_filter_syntax").num_columns(2).spacing(vec2(14.0, 4.0)).show(ui, |ui| {
        for (example, meaning) in &rows {
            ui.label(RichText::new(*example).monospace().color(TEXT));
            ui.label(RichText::new(meaning).color(TEXT_WEAK));
            ui.end_row();
        }
    });
    ui.add_space(2.0);
    ui.set_max_width(grid.response.rect.width());
    ui.add(
        egui::Label::new(
            RichText::new(tr!(
                "Every term must hold. Dates: 2024, 2024-05, 2024-05-17 or 17.05.2024; >, >=, <, <= and a..b. The menus under the bar put the common terms in.",
                "Должны выполняться все условия. Даты: 2024, 2024-05, 2024-05-17 или 17.05.2024; >, >=, <, <= и a..b. Ключи можно писать и по-русски: тип:, размер:, дата:, снят:, создан:, ширина:, высота:, мп:, рейтинг:. Частые условия вставляют меню под панелью."
            ))
            .small()
            .color(TEXT_WEAK),
        )
        .wrap(),
    );
}


/// A square `side` points wide beside the slider: small thumbnails on its
/// left, large on its right.
/// The filter's button: a magnifying glass, drawn like the bar's other
/// icons.
fn magnifier(ui: &mut Ui) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::CLICK);
    let colour = if response.hovered() { TEXT } else { SLIDER_ICON };
    let stroke = egui::Stroke::new(1.4, colour);
    let centre = rect.center() + vec2(-1.5, -1.5);
    ui.painter().circle_stroke(centre, 4.5, stroke);
    let from = centre + vec2(3.2, 3.2);
    ui.painter().line_segment([from, from + vec2(3.5, 3.5)], egui::Stroke::new(1.8, colour));
    response
}

fn size_icon(ui: &mut Ui, side: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    let square = Rect::from_center_size(rect.center(), vec2(side, side));
    ui.painter().rect_stroke(square, 1.0, egui::Stroke::new(1.2, SLIDER_ICON), egui::StrokeKind::Inside);
}

/// The button beside the slider that makes it choose whole columns: three
/// columns spanning a frame, in the accent colour while `on`.
fn columns_button(ui: &mut Ui, on: bool) -> Response {
    // CLICK without FOCUSABLE: Space and Enter belong to the grid.
    let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::CLICK);
    let colour = if on {
        ACCENT
    } else if response.hovered() {
        TEXT
    } else {
        SLIDER_ICON
    };
    let painter = ui.painter();
    let frame = Rect::from_center_size(rect.center(), vec2(14.0, 12.0));
    painter.rect_stroke(frame, 1.0, egui::Stroke::new(1.2, colour), egui::StrokeKind::Inside);
    // Two dividers: three columns reaching both edges.
    for k in 1..3 {
        let x = frame.left() + frame.width() * k as f32 / 3.0;
        painter.vline(x.round() + 0.5, frame.y_range().shrink(1.2), egui::Stroke::new(1.2, colour));
    }
    response
}
