//! The status bar:
//! `3/16 | name.jpg | 337.3 KB | 800x532x24b JPEG | Modified Date: … | Decoded in 80 ms | 100%`.

use egui::{RichText, Stroke, Ui};

use super::{STATUS_BG, TEXT, TEXT_WEAK, panel_frame};
use crate::app::{App, Slot};
use crate::format;

const SEPARATOR: egui::Color32 = egui::Color32::from_rgb(0x4a, 0x4a, 0x4a);

impl App {
    /// The status bar's fields, left to right.
    fn status_fields(&self, ppp: f32) -> Vec<String> {
        let mut fields = Vec::new();
        // The cursor on a sub-folder's cell in the gallery.
        if self.gallery_open
            && let Some(dir) = self.focused_folder()
        {
            let name = crate::app::file_name(&dir);
            fields.push(tr!(format!("Folder: {name}, Enter opens it"), format!("Папка: {name}, Enter — открыть")));
            return fields;
        }
        fields.push(match self.index {
            Some(i) if self.scan.is_none() => format!("{}/{}", i + 1, self.files.len()),
            _ if self.current.is_none() && self.scan.is_none() => return fields,
            _ => "?/?".into(),
        });
        if !self.name_filter.trim().is_empty() {
            let (n, all) = (self.files.len(), self.listed_count());
            let f = self.name_filter.trim();
            fields.push(tr!(format!("Filter \"{f}\": {n} of {all}"), format!("Фильтр «{f}»: {n} из {all}")));
            if let Some((done, total)) = self.props_progress() {
                fields.push(tr!(format!("Reading properties: {done} of {total}"), format!("Чтение свойств: {done} из {total}")));
            }
        }
        if let Some(d) = &self.dups {
            fields.push(match &d.finder {
                Some(f) => {
                    let (n, all) = f.progress();
                    tr!(format!("Looking for duplicates: {n} of {all}"), format!("Поиск дубликатов: {n} из {all}"))
                }
                None => {
                    let (groups, copies) = (d.groups.len(), self.dup_copies().len());
                    tr!(format!("Duplicates: {groups} groups, {copies} copies"), format!("Дубликаты: групп {groups}, копий {copies}"))
                }
            });
        }
        let chosen = self.selection.len() + self.selection.folders_len();
        if self.gallery_open && chosen > 1 {
            fields.push(tr!(format!("Selected: {chosen}"), format!("Выбрано: {chosen}")));
        }
        let Some(current) = &self.current else { return fields };
        if let Some(show) = &self.slideshow {
            let s = self.slideshow_seconds;
            fields.push(if show.paused {
                tr!("Slideshow paused".into(), "Слайд-шоу: пауза".into())
            } else {
                tr!(format!("Slideshow: {s} s"), format!("Слайд-шоу: {s} с"))
            });
        }
        fields.push(self.display_name(current));
        if self.favorites.contains(current) {
            fields.push(tr!("★ Favorite", "★ Избранное").into());
        }
        let modified = |fields: &mut Vec<String>, modified: u64| {
            if let Some(date) = crate::win::local_date_time(modified).filter(|_| modified != 0) {
                fields.push(tr!(format!("Modified Date: {date}"), format!("Дата изменения: {date}")));
            }
        };
        // In the gallery, what the thumbnail found out until the image is
        // decoded.
        let thumb = self.gallery.as_ref().filter(|_| self.gallery_open).and_then(|g| g.cache.get(current));
        match (&self.shown, self.cache.get(current), thumb) {
            (Some((path, picture)), _, _) if path == current => {
                let m = &picture.meta;
                fields.push(format::file_size(m.file_size));
                let animated = match self.player.as_ref().filter(|p| p.paused() && p.path == *path) {
                    Some(p) => {
                        let frame = p.index + 1;
                        match p.count {
                            Some(n) => tr!(format!(", paused on frame {frame} of {n}"), format!(", пауза на кадре {frame} из {n}")),
                            None => tr!(format!(", paused on frame {frame}"), format!(", пауза на кадре {frame}")),
                        }
                    }
                    None if m.animated => tr!(", animated", ", анимация").into(),
                    None if m.pages > 1 => page_of(m),
                    None => String::new(),
                };
                if m.is_drawing() {
                    fields.push(format!("{}x{} {}", m.width, m.height, m.format));
                } else {
                    fields.push(format!("{}x{}x{}b {}{animated}", m.width, m.height, m.bits, m.format));
                }
                modified(&mut fields, m.modified);
                // The worker's time, whether the image was decoded ahead or
                // waited for.
                if m.decode_ms > 0.0 {
                    let ms = m.decode_ms.round().max(1.0);
                    fields.push(tr!(format!("Decoded in {ms} ms"), format!("Декодировано за {ms} мс")));
                }
                if !self.gallery_open {
                    let zoom = format::zoom(self.view.scale(picture.size(), self.viewport, ppp));
                    fields.push(if self.view.keep {
                        tr!(format!("{zoom} (kept)"), format!("{zoom} (сохраняется)"))
                    } else {
                        zoom
                    });
                    // A turn is the view's until it is saved.
                    if self.view.changed() && self.crop.is_none() && !m.animated {
                        fields.push(turned(self.view.turns, self.view.flip));
                    }
                }
            }
            // One line: the error and what Windows needs (see `wic::needs`)
            // are paragraphs in the image area.
            (_, Some(Slot::Failed(e)), _) => {
                fields.push(e.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" — "))
            }
            (_, _, Some(t)) if t.file_size > 0 => {
                fields.push(format::file_size(t.file_size));
                if t.width > 0 {
                    fields.push(format!("{}x{}", t.width, t.height));
                }
                modified(&mut fields, t.modified);
            }
            _ if self.gallery_open => {}
            _ => fields.push(tr!("Loading…", "Загрузка…").into()),
        }
        fields
    }

    pub(crate) fn status_bar(&mut self, root_ui: &mut Ui) {
        let ppp = root_ui.ctx().pixels_per_point();
        let fields = self.status_fields(ppp);
        let notice = self.current_notice().map(str::to_owned);
        egui::Panel::bottom("status")
            .frame(panel_frame(STATUS_BG, egui::Margin::symmetric(6, 3)))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 7.0;
                    for field in &fields {
                        ui.label(RichText::new(field).size(12.5).color(TEXT));
                        separator(ui);
                    }
                    if let Some(text) = notice {
                        ui.label(RichText::new(text).size(12.5).color(TEXT_WEAK));
                    }
                    // Keeps the bar's height when it is empty.
                    ui.label(RichText::new(" ").size(12.5));
                });
            });
    }
}

fn separator(ui: &mut Ui) {
    let height = ui.text_style_height(&egui::TextStyle::Body);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(1.0, height), egui::Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, SEPARATOR));
}

/// Which of a file's images is shown (`pages`): a TIFF's page, an icon's
/// or a HEIF file's image.
pub(super) fn page_of(m: &crate::loader::Meta) -> String {
    let (i, n) = (m.page + 1, m.pages);
    if m.format == "TIFF" {
        tr!(format!(", page {i} of {n}"), format!(", страница {i} из {n}"))
    } else {
        tr!(format!(", image {i} of {n}"), format!(", изображение {i} из {n}"))
    }
}

/// How the view turns and mirrors the image, and the key that saves it.
fn turned(turns: u8, flip: bool) -> String {
    let degrees = turns as u32 * 90;
    let state = match (turns, flip) {
        (0, true) => tr!("Mirrored left to right", "Отражено слева направо").into(),
        (2, true) => tr!("Mirrored top to bottom", "Отражено сверху вниз").into(),
        (_, true) => tr!(format!("Mirrored, turned {degrees}°"), format!("Отражено и повёрнуто на {degrees}°")),
        _ => tr!(format!("Turned {degrees}°"), format!("Повёрнуто на {degrees}°")),
    };
    match crate::keymap::shortcut(crate::input::Cmd::Save) {
        key if key.is_empty() => state,
        key => tr!(format!("{state}, {key} saves"), format!("{state}, {key} — сохранить")),
    }
}
