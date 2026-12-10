//! Modal dialogs: the delete confirmation, renaming, About (with the
//! Licenses window, `licenses`) and the settings (`settings`).

use egui::{Align, Key, Layout, RichText, Ui};

use crate::app::{App, Dialog, file_name};

/// About's width in points: the description fits on one line in both
/// languages.
const ABOUT_WIDTH: f32 = 380.0;
/// The space between About's groups and the lines that part them.
const ABOUT_GAP: f32 = 8.0;
/// Between the links of About's row.
const DOT: &str = "·";
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
const LICENSE: &str = env!("CARGO_PKG_LICENSE");
/// Cargo joins several authors with `:`.
const AUTHORS: &str = env!("CARGO_PKG_AUTHORS");

/// The line between two groups of About, with room on either side.
fn about_part(ui: &mut Ui) {
    ui.add_space(ABOUT_GAP);
    ui.separator();
    ui.add_space(ABOUT_GAP);
}

/// A link of About's row of links.
enum AboutLink {
    Homepage,
    License,
    ThirdParty,
}

/// The homepage, the program's licence and the others' on one line,
/// centred, a dot between them; the one clicked. Not `hyperlink_to`:
/// eframe opens links only with its `links` feature, which is off.
fn about_links(ui: &mut Ui) -> Option<AboutLink> {
    let mut items = Vec::new();
    if !REPOSITORY.is_empty() {
        items.push((AboutLink::Homepage, tr!("Homepage", "Сайт проекта").to_owned()));
    }
    if !LICENSE.is_empty() {
        items.push((AboutLink::License, tr!(format!("{LICENSE} License"), format!("Лицензия {LICENSE}"))));
    }
    items.push((AboutLink::ThirdParty, tr!("Third-party licenses…", "Сторонние лицензии…").to_owned()));
    // A row is laid out from the left: it is given its own width, which
    // the centred column then centres.
    let font = egui::TextStyle::Body.resolve(ui.style());
    let width = |text: &str| ui.painter().layout_no_wrap(text.to_owned(), font.clone(), egui::Color32::WHITE).size().x;
    let space = ui.spacing().item_spacing.x;
    let texts: f32 = items.iter().map(|(_, text)| width(text)).sum();
    let dots = (items.len() - 1) as f32 * (width(DOT) + 2.0 * space);
    let size = egui::vec2(texts + dots, ui.spacing().interact_size.y);
    let mut clicked = None;
    ui.allocate_ui_with_layout(size, Layout::left_to_right(Align::Center), |ui| {
        for (i, (link, text)) in items.into_iter().enumerate() {
            if i > 0 {
                ui.weak(DOT);
            }
            let response = ui.link(text);
            let response = match link {
                AboutLink::Homepage => response.on_hover_text(REPOSITORY),
                AboutLink::ThirdParty => response.on_hover_text(tr!(
                    "libheif and libde265, dav1d, UnRAR, and the libraries and fonts compiled in",
                    "libheif и libde265, dav1d, UnRAR, встроенные библиотеки и шрифты"
                )),
                AboutLink::License => response,
            };
            if response.clicked() {
                clicked = Some(link);
            }
        }
    });
    clicked
}

impl App {
    pub(crate) fn dialogs(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        self.save_options_dialog(ctx, frame);
        self.remove_metadata_dialog(ctx);
        self.change_dates_dialog(ctx);
        self.batch_save_dialog(ctx, frame);
        self.confirm_delete_dialog(ctx);
        self.confirm_clear_favorites_dialog(ctx);
        self.confirm_unpin_all_dialog(ctx);
        self.confirm_edit_dialog(ctx);
        self.rename_dialog(ctx);
        self.new_folder_dialog(ctx);
        self.batch_rename_dialog(ctx);
        // The key that opened a dialog this frame must not close it.
        let fresh = std::mem::take(&mut self.dialog_fresh);
        let closed = match self.dialog {
            Some(Dialog::About) => self.about(ctx, fresh),
            Some(Dialog::Settings) => self.settings_window(ctx, fresh),
            None => false,
        };
        if closed {
            self.dialog = None;
        }
    }

    /// The family's About: groups parted by lines (who the program is; who
    /// made it with one row of links; where the settings are, with their
    /// key, and the shortcuts' key), one colour a role: the text plain, the
    /// notes weak, the links as links. The language and the update check
    /// are in the settings. True when closed.
    fn about(&mut self, ctx: &egui::Context, fresh: bool) -> bool {
        if let Some(view) = &mut self.licenses {
            if view.show(ctx) {
                self.licenses = None;
                // The key that closed the Licenses window must not close
                // About in the next frame.
                self.dialog_fresh = true;
            }
            return false;
        }
        const ICON: f32 = 64.0;
        let icon = super::app_icon(ctx, ICON, &mut self.about_icon);
        let mut show_licenses = None;
        let modal = egui::Modal::new(egui::Id::new("about")).show(ctx, |ui| {
            ui.set_width(ABOUT_WIDTH);
            // The cross in the top right corner, over the centred content
            // (a child Ui takes no room in the layout).
            let corner = egui::Rect::from_min_size(
                egui::pos2(ui.max_rect().right() - 24.0, ui.cursor().top()),
                egui::vec2(24.0, 24.0),
            );
            let closed = close_cross(&mut ui.new_child(egui::UiBuilder::new().max_rect(corner)));
            ui.vertical_centered(|ui| {
                ui.add_space(4.0);
                ui.image((icon.id(), egui::vec2(ICON, ICON)));
                ui.add_space(6.0);
                ui.heading("Metal qview");
                ui.weak(tr!(format!("Version {}", crate::VERSION), format!("Версия {}", crate::VERSION)));
                ui.add_space(ABOUT_GAP);
                ui.label(tr!(
                    "A fast and simple image viewer for Windows.",
                    "Быстрый и простой просмотрщик изображений для Windows."
                ));
                about_part(ui);
                if !AUTHORS.is_empty() {
                    let authors = AUTHORS.replace(':', ", ");
                    ui.label(tr!(format!("Author: {authors}"), format!("Автор: {authors}")));
                    ui.add_space(2.0);
                }
                match about_links(ui) {
                    Some(AboutLink::Homepage) => {
                        if !crate::win::shell_open(REPOSITORY) {
                            log::warn!("could not open {REPOSITORY}");
                        }
                    }
                    Some(AboutLink::License) => show_licenses = Some(super::licenses::LicensesView::default()),
                    Some(AboutLink::ThirdParty) => show_licenses = Some(super::licenses::LicensesView::third_party()),
                    None => {}
                }
                about_part(ui);
                let settings = crate::keymap::with_key(tr!("Settings", "Настройки"), crate::input::Cmd::Settings);
                let place = ui.weak(if crate::portable_dir().is_some() {
                    tr!(format!("{settings} are kept next to the program (portable)"), format!("{settings} хранятся рядом с программой (портативно)"))
                } else {
                    tr!(format!("{settings} are kept in the user profile"), format!("{settings} хранятся в профиле пользователя"))
                });
                match crate::settings_dir() {
                    Some(dir) => place.on_hover_text(dir.join(crate::SETTINGS_FILE).display().to_string()),
                    None => place.on_hover_text(tr!("Settings are not saved", "Настройки не сохраняются")),
                };
                match crate::keymap::shortcut(crate::input::Cmd::Shortcuts) {
                    key if key.is_empty() => {}
                    key => {
                        ui.weak(tr!(format!("Keyboard shortcuts: {key}"), format!("Сочетания клавиш: {key}")));
                    }
                }
                ui.add_space(4.0);
            });
            closed
        });
        if show_licenses.is_some() {
            self.licenses = show_licenses;
            return false;
        }
        if modal.inner {
            return true;
        }
        if fresh {
            return false;
        }
        key_closes(ctx, &[Key::Enter, Key::F1]) || modal.should_close()
    }

    fn confirm_delete_dialog(&mut self, ctx: &egui::Context) {
        let Some(paths) = self.confirm_delete.clone() else { return };
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("confirm_delete")).show(ctx, |ui| {
            ui.set_width(380.0);
            let n = paths.len();
            let folders = self.delete_folders.min(n);
            if folders > 1 && folders == n {
                ui.heading(tr!("Delete Folders", "Удаление папок"));
                ui.add_space(6.0);
                ui.label(tr!(
                    format!("Move {n} folders with everything in them to the Recycle Bin?"),
                    format!("Переместить папки ({n}) со всем содержимым в корзину?")
                ));
            } else if folders > 0 && folders < n {
                let files = n - folders;
                ui.heading(tr!("Delete Folders and Files", "Удаление папок и файлов"));
                ui.add_space(6.0);
                ui.label(tr!(
                    format!("Move {folders} folders with everything in them and {files} files to the Recycle Bin?"),
                    format!("Переместить в корзину папки ({folders}) со всем содержимым и файлы ({files})?")
                ));
            } else if n == 1 && paths[0].is_dir() {
                ui.heading(tr!("Delete Folder", "Удаление папки"));
                ui.add_space(6.0);
                let name = file_name(&paths[0]);
                ui.label(tr!(
                    format!("Move the folder \"{name}\" with everything in it to the Recycle Bin?"),
                    format!("Переместить папку «{name}» со всем содержимым в корзину?")
                ));
            } else if n == 1 {
                ui.heading(tr!("Delete File", "Удаление файла"));
                ui.add_space(6.0);
                let name = file_name(&paths[0]);
                ui.label(tr!(
                    format!("Move \"{name}\" to the Recycle Bin?"),
                    format!("Переместить «{name}» в корзину?")
                ));
            } else {
                ui.heading(tr!("Delete Files", "Удаление файлов"));
                ui.add_space(6.0);
                ui.label(tr!(format!("Move {n} files to the Recycle Bin?"), format!("Переместить файлы ({n}) в корзину?")));
            }
            // Files only: folders are always asked about.
            if folders == 0 {
                ui.add_space(6.0);
                let tip = tr!(
                    "Confirm deletion on the General page of the settings asks again",
                    "«Подтверждать удаление» на странице «Общие» настроек включает вопрос снова"
                );
                ui.checkbox(&mut self.dont_ask_delete, tr!("Don't ask again", "Больше не спрашивать")).on_hover_text(tip);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let delete = egui::Button::new(text(tr!("Delete", "Удалить")).color(egui::Color32::WHITE))
                    .fill(super::DANGER)
                    .min_size(egui::vec2(160.0, 34.0));
                if ui.add(delete).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                decision = Some(true);
            } else if modal.should_close() {
                decision = Some(false);
            }
        }
        match decision {
            Some(true) => {
                self.confirm_delete = None;
                if std::mem::take(&mut self.dont_ask_delete) {
                    self.confirm_deletion = false;
                }
                self.delete(ctx, paths);
            }
            Some(false) => {
                self.confirm_delete = None;
                self.dont_ask_delete = false;
            }
            None => {}
        }
    }
}

impl App {
    /// Open many files in the editor? Enter opens, Esc cancels.
    fn confirm_edit_dialog(&mut self, ctx: &egui::Context) {
        let Some(request) = &self.confirm_edit else { return };
        let n = request.files.len();
        let name = self.editor_name(request.editor.as_ref());
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("confirm_edit")).show(ctx, |ui| {
            ui.set_width(400.0);
            ui.heading(tr!("Open in Editor", "Открытие в редакторе"));
            ui.add_space(6.0);
            ui.label(match &name {
                Some(name) => tr!(format!("Open {n} files in {name}?"), format!("Открыть файлы ({n}) в {name}?")),
                None => tr!(format!("Open {n} files in the editor?"), format!("Открыть файлы ({n}) в редакторе?")),
            });
            ui.weak(tr!(
                "Programs that take one file at a time open a window for each.",
                "Программы, открывающие по одному файлу, откроют окно для каждого."
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                if ui.add(egui::Button::new(text(tr!("Open", "Открыть"))).min_size(egui::vec2(160.0, 34.0))).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                decision = Some(true);
            } else if modal.should_close() {
                decision = Some(false);
            }
        }
        if let Some(open) = decision
            && let Some(request) = self.confirm_edit.take()
            && open
        {
            self.edit_files(ctx, request.files, request.editor);
        }
    }

    /// Clear the favourites? Enter clears, Esc cancels.
    fn confirm_clear_favorites_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_clear_favorites {
            return;
        }
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("confirm_clear_favorites")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tr!("Clear Favorites", "Очистка избранного"));
            ui.add_space(6.0);
            let n = self.favorites.len();
            ui.label(tr!(
                format!("Remove all {n} images from the favorites? The files stay where they are."),
                format!("Убрать из избранного все изображения ({n})? Сами файлы останутся на месте.")
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let clear = egui::Button::new(text(tr!("Clear", "Очистить")).color(egui::Color32::WHITE))
                    .fill(super::DANGER)
                    .min_size(egui::vec2(160.0, 34.0));
                if ui.add(clear).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                decision = Some(true);
            } else if modal.should_close() {
                decision = Some(false);
            }
        }
        if let Some(clear) = decision {
            self.confirm_clear_favorites = false;
            if clear {
                self.clear_favorites(ctx);
            }
        }
    }

    /// Unpin every folder from Quick Access? Enter unpins, Esc cancels.
    fn confirm_unpin_all_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_unpin_all {
            return;
        }
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("confirm_unpin_all")).show(ctx, |ui| {
            ui.set_width(380.0);
            ui.heading(tr!("Unpin All", "Открепление всех папок"));
            ui.add_space(6.0);
            let n = self.pinned.len();
            ui.label(tr!(
                format!("Unpin all {n} folders from Quick Access, with their keys? The folders stay where they are."),
                format!("Открепить от панели быстрого доступа все папки ({n}) вместе с их клавишами? Сами папки останутся на месте.")
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let unpin = egui::Button::new(text(tr!("Unpin", "Открепить")).color(egui::Color32::WHITE))
                    .fill(super::DANGER)
                    .min_size(egui::vec2(160.0, 34.0));
                if ui.add(unpin).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() {
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter)) {
                decision = Some(true);
            } else if modal.should_close() {
                decision = Some(false);
            }
        }
        if let Some(unpin) = decision {
            self.confirm_unpin_all = false;
            if unpin {
                self.unpin_all();
            }
        }
    }

    /// The new name of a file, the old one selected but its extension, as
    /// in Explorer; Enter renames, Esc cancels.
    fn rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(rename) = self.rename.as_mut() else { return };
        let id = egui::Id::new("rename_name");
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("rename")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tr!("Rename", "Переименование"));
            ui.add_space(8.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut rename.name).id(id).desired_width(f32::INFINITY));
            if std::mem::take(&mut rename.focus) {
                edit.request_focus();
            }
            if std::mem::take(&mut rename.select) {
                // A folder's name is selected whole.
                select_stem(ctx, id, &rename.name, rename.path.is_dir());
            }
            if edit.changed() {
                rename.error = None;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                decision = Some(true);
            }
            if let Some(error) = &rename.error {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x8a, 0x80), error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                if ui.add(egui::Button::new(text(tr!("Rename", "Переименовать"))).min_size(egui::vec2(160.0, 34.0))).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let (path, name) = (rename.path.clone(), rename.name.clone());
                match self.rename_to(ctx, &path, &name) {
                    Ok(()) => self.rename = None,
                    Err(e) => {
                        if let Some(rename) = &mut self.rename {
                            rename.error = Some(e);
                            rename.focus = true;
                        }
                    }
                }
            }
            Some(false) => self.rename = None,
            None => {}
        }
    }
}

impl App {
    /// The name of a folder to make: in the folder shown, or beside the
    /// image to move it, or the chosen images, into (Alt+N), or copy them
    /// into (Shift+Alt+N); Enter does it, Esc cancels.
    fn new_folder_dialog(&mut self, ctx: &egui::Context) {
        let Some(new) = self.new_folder.as_mut() else { return };
        let id = egui::Id::new("new_folder_name");
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("new_folder")).show(ctx, |ui| {
            ui.set_width(440.0);
            ui.heading(tr!("New Folder", "Новая папка"));
            ui.add_space(4.0);
            ui.label(tr!(format!("In {}", new.parent.display()), format!("В папке {}", new.parent.display())));
            ui.add_space(8.0);
            let edit = ui.add(egui::TextEdit::singleline(&mut new.name).id(id).desired_width(f32::INFINITY));
            if std::mem::take(&mut new.focus) {
                edit.request_focus();
            }
            if std::mem::take(&mut new.select) {
                select_stem(ctx, id, &new.name, true);
            }
            if edit.changed() {
                new.error = None;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                decision = Some(true);
            }
            if let Some(error) = &new.error {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x8a, 0x80), error);
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let go = match new.transfer {
                    None => tr!("Create", "Создать"),
                    Some(false) => tr!("Move", "Переместить"),
                    Some(true) => tr!("Copy", "Копировать"),
                };
                if ui.add(egui::Button::new(text(go)).min_size(egui::vec2(160.0, 34.0))).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
        });
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let (parent, name, transfer) = (new.parent.clone(), new.name.clone(), new.transfer);
                match self.make_folder(ctx, &parent, &name, transfer) {
                    Ok(()) => self.new_folder = None,
                    Err(e) => {
                        if let Some(new) = &mut self.new_folder {
                            new.error = Some(e);
                            new.focus = true;
                        }
                    }
                }
            }
            Some(false) => self.new_folder = None,
            None => {}
        }
    }

    /// Several files renamed to a name and a number each, in the order of
    /// the grid; the first and last new names shown. Enter renames, Esc
    /// cancels.
    fn batch_rename_dialog(&mut self, ctx: &egui::Context) {
        let Some(batch) = self.batch_rename.as_mut() else { return };
        batch.poll_dates();
        if batch.dates.is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let id = egui::Id::new("batch_rename_name");
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("batch_rename")).show(ctx, |ui| {
            ui.set_width(580.0);
            ui.spacing_mut().item_spacing.y = 8.0;
            let n = batch.paths.len();
            ui.heading(match batch.dirs {
                0 => tr!(format!("Rename {n} Files"), format!("Переименование файлов ({n})")),
                d if d == n => tr!(format!("Rename {n} Folders"), format!("Переименование папок ({n})")),
                _ => tr!(format!("Rename {n} Folders and Files"), format!("Переименование папок и файлов ({n})")),
            });
            ui.add_space(8.0);
            let mut changed = false;
            // The template places the number itself: nothing to add.
            let placed = crate::rename::places_number(&batch.base);
            // Its dates are not read yet: the names are not known.
            let waiting = crate::rename::uses_dates(&batch.base) && batch.dates.is_none();
            // Nothing would be left of the names.
            let blank = crate::rename::blank(&batch.base, batch.number || placed);
            let ready = !waiting && !blank;
            egui::Grid::new("batch_rename_fields").num_columns(2).spacing([10.0, 14.0]).show(ui, |ui| {
                ui.label(tr!("Name:", "Имя:"));
                ui.horizontal(|ui| {
                    // The field, then an "i" button with the placeholders.
                    let side = ui.spacing().interact_size.y;
                    let width = ui.available_width() - side - ui.spacing().item_spacing.x;
                    let edit = ui.add(egui::TextEdit::singleline(&mut batch.base).id(id).desired_width(width));
                    if std::mem::take(&mut batch.focus) {
                        edit.request_focus();
                    }
                    if edit.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && ready {
                        decision = Some(true);
                    }
                    changed |= edit.changed();
                    let info = egui::Button::new(RichText::new("i").strong()).min_size(egui::vec2(side, side));
                    ui.add(info).on_hover_ui(template_help);
                });
                ui.end_row();
                ui.label(tr!("Start at:", "Начать с:"));
                ui.horizontal(|ui| {
                    let mut number = batch.number || placed;
                    changed |= ui.add_enabled(number, egui::DragValue::new(&mut batch.start).range(0..=999_999)).changed();
                    ui.add_space(10.0);
                    changed |= ui.add_enabled(!placed, egui::Checkbox::new(&mut number, tr!("Add a number", "Добавлять номер"))).changed();
                    if !placed {
                        batch.number = number;
                    }
                });
                ui.end_row();
            });
            if changed {
                batch.error = None;
            }
            ui.add_space(8.0);
            // The first names and the last: what the numbering looks like.
            let news = crate::rename::templated(&batch.paths, batch.dirs, &batch.base, batch.start, batch.number, batch.dates.as_deref().unwrap_or(&[]));
            // Every old and new name, the two sharing the width with the
            // arrow between, a grip at the right; a row dragged (egui's
            // drag and drop: the row follows the pointer) goes where the
            // line shows, a folder among the folders, a file among the
            // files.
            let height = ui.spacing().interact_size.y;
            let grip = height;
            let half = ((ui.available_width() - 30.0 - grip) / 2.0).max(60.0);
            let name = |ui: &mut Ui, text: RichText| {
                ui.allocate_ui_with_layout(egui::vec2(half, height), Layout::left_to_right(Align::Center), |ui| {
                    ui.set_width(half);
                    ui.add(egui::Label::new(text).truncate());
                });
            };
            let dragged = egui::DragAndDrop::payload::<usize>(ctx).map(|i| *i);
            let pointer = ctx.pointer_interact_pos();
            // The rows drawn: (index, rect), for where the drag would land.
            let mut rows_drawn: Vec<(usize, egui::Rect)> = Vec::new();
            egui::ScrollArea::vertical()
                .max_height(8.0 * (height + ui.spacing().item_spacing.y))
                .auto_shrink([false, true])
                .scroll_source(egui::scroll_area::ScrollSource { drag: egui::scroll_area::DragScroll::Never, ..Default::default() })
                .show_rows(ui, height, n, |ui, rows| {
                    for i in rows {
                        let id = egui::Id::new("batch_rename_row").with(i);
                        let row = ui.dnd_drag_source(id, i, |ui| {
                            ui.horizontal(|ui| {
                                name(ui, RichText::new(file_name(&batch.paths[i])).weak());
                                ui.weak("→");
                                name(ui, RichText::new(file_name(&news[i])));
                                // A grip of six dots (no glyph for one in egui's fonts).
                                let (rect, _) = ui.allocate_exact_size(egui::vec2(grip, height), egui::Sense::hover());
                                let colour = ui.visuals().weak_text_color();
                                let c = rect.center();
                                for dx in [-2.5, 2.5] {
                                    for dy in [-5.0, 0.0, 5.0] {
                                        ui.painter().circle_filled(c + egui::vec2(dx, dy), 1.2, colour);
                                    }
                                }
                            });
                        });
                        rows_drawn.push((i, row.response.rect));
                    }
                    // Where the dragged row would go: before the first row
                    // whose middle is below the pointer, else after the last.
                    if let (Some(from), Some(p)) = (dragged, pointer)
                        && let Some(first) = rows_drawn.first()
                        && let Some(last) = rows_drawn.last()
                        && p.y >= first.1.top() - height
                        && p.y <= last.1.bottom() + height
                    {
                        let (to, y) = rows_drawn
                            .iter()
                            .find(|(_, r)| r.center().y > p.y)
                            .map_or((last.0 + 1, last.1.bottom()), |(i, r)| (*i, r.top()));
                        let x = first.1.x_range();
                        ui.painter().hline(x, y, ui.visuals().selection.stroke);
                        if ui.input(|i| i.pointer.any_released()) {
                            egui::DragAndDrop::clear_payload(ctx);
                            batch.move_item(from, to);
                        }
                    }
                });
            if let Some(error) = &batch.error {
                ui.add_space(4.0);
                ui.colored_label(egui::Color32::from_rgb(0xff, 0x8a, 0x80), error);
            }
            ui.add_space(14.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let rename = egui::Button::new(text(tr!("Rename", "Переименовать"))).min_size(egui::vec2(160.0, 34.0));
                if ui.add_enabled(ready, rename).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
                if blank {
                    ui.weak(tr!("Type a name or add a number", "Введите имя или добавьте номер"));
                } else if waiting {
                    ui.weak(tr!("Reading the dates…", "Чтение дат…"));
                }
            });
        });
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let Some(mut batch) = self.batch_rename.take() else { return };
                match self.rename_batch(ctx, &batch) {
                    Ok(()) => {}
                    Err(e) => {
                        batch.error = Some(e);
                        batch.focus = true;
                        self.batch_rename = Some(batch);
                    }
                }
            }
            Some(false) => self.batch_rename = None,
            None => {}
        }
    }
}

/// The batch rename template's placeholders, for the "i" button: each
/// in monospace beside what it gives, then how the number is added.
fn template_help(ui: &mut Ui) {
    ui.set_max_width(460.0);
    let rows = [
        ("{n}", tr!("the number: 01, 02…", "номер: 01, 02…")),
        ("{n:4}", tr!("the number with four digits: 0001", "номер из четырёх цифр: 0001")),
        ("{name}", tr!("the old name without its extension", "старое имя без расширения")),
        ("{taken}", tr!("the date taken: 2024-05-16 10-30-15", "дата съёмки: 2024-05-16 10-30-15")),
        ("{modified}", tr!("the date modified", "дата изменения")),
        ("{taken:YYYY-MM-DD}", tr!("a date by a pattern of YYYY, MM, DD, HH, mm, ss", "дата по образцу из YYYY, MM, DD, HH, mm, ss")),
    ];
    egui::Grid::new("template_help").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
        for (code, text) in rows {
            ui.label(RichText::new(code).monospace().strong());
            ui.label(text);
            ui.end_row();
        }
    });
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(2.0);
    let notes = [
        tr!("A file without a date taken gets its date modified.", "Если даты съёмки в файле нет, берётся дата изменения."),
        tr!("Without {n} the number is added after _.", "Без {n} номер добавляется после _."),
        tr!("With \"Add a number\" off, equal names get (2), (3)…", "Со снятым флажком «Добавлять номер» совпавшие имена получают (2), (3)…"),
    ];
    for note in notes {
        ui.label(RichText::new(note).weak());
    }
}

/// Select `name` in the text field `id` up to its extension.
fn select_stem(ctx: &egui::Context, id: egui::Id, name: &str, whole: bool) {
    use egui::text::{CCursor, CCursorRange};
    if let Some(mut state) = egui::TextEdit::load_state(ctx, id) {
        let stem = name.rfind('.').filter(|&i| i > 0 && !whole).unwrap_or(name.len());
        let end = name[..stem].chars().count();
        state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
        state.store(ctx, id);
    }
}

/// A cross that closes a dialog; true when clicked.
pub(super) fn close_cross(ui: &mut Ui) -> bool {
    let (rect, response) = ui.allocate_exact_size(egui::vec2(24.0, 24.0), egui::Sense::click());
    let visuals = ui.style().interact(&response);
    if response.hovered() {
        ui.painter().rect_filled(rect, 3.0, visuals.bg_fill);
    }
    use super::icons::{self, Icon};
    icons::paint(ui.painter(), Icon::Close, rect.center(), icons::SIZE, visuals.fg_stroke.color, visuals.bg_fill);
    response.on_hover_text(tr!("Close", "Закрыть")).clicked()
}

/// A press of one of `keys` without modifiers, taken out of the frame's
/// events with its repeats: a repeat does not count, or holding the key
/// that opened a window closed it half a second later.
pub(super) fn key_closes(ctx: &egui::Context, keys: &[Key]) -> bool {
    ctx.input_mut(|i| {
        let mut pressed = false;
        i.events.retain(|e| match e {
            egui::Event::Key { key, pressed: true, repeat, modifiers, .. } if keys.contains(key) && modifiers.is_none() => {
                pressed |= !repeat;
                false
            }
            _ => true,
        });
        pressed
    })
}
