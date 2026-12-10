//! Save With Options for the images chosen in the gallery (Ctrl+Alt+S, the
//! File menu, the cells' menu): each shrunk to a longer side or by a
//! percent (never enlarged), in its own format or one for all, a JPEG at
//! the quality chosen, with or without its metadata, beside its file (with
//! `_resized`) or into a folder. No Save As dialog: the names are the
//! files' own, numbered past those taken. The choices are kept for the
//! session, the quality as `save_quality`.

use std::path::{Path, PathBuf};

use egui::Key;

use super::form::{self, CHOICE, Main, SLIDER, card};
use super::settings::{divider, row, row_steady};

use crate::app::App;
use crate::edit::{Format, Resize};
use crate::metadata::{Kind, Kinds};

/// How the images are sized.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SizeMode {
    Keep,
    LongSide,
    Percent,
}

/// What Save With Options for several asks for, kept for the next time.
#[derive(Clone, Debug)]
pub struct BatchSettings {
    pub size: SizeMode,
    /// Pixels, for `SizeMode::LongSide`.
    pub long_side: u32,
    /// Below 100, for `SizeMode::Percent`.
    pub percent: f64,
    /// One format for all; None: each its own (`App::save_format`).
    pub format: Option<Format>,
    pub remove: Kinds,
    /// Where the copies go; None: beside their files.
    pub folder: Option<PathBuf>,
}

impl Default for BatchSettings {
    fn default() -> Self {
        BatchSettings { size: SizeMode::LongSide, long_side: 1920, percent: 50.0, format: None, remove: Kinds::NONE, folder: None }
    }
}

impl BatchSettings {
    pub fn resize(&self) -> Option<Resize> {
        match self.size {
            SizeMode::Keep => None,
            SizeMode::LongSide => Some(Resize::LongSide(self.long_side.max(1))),
            SizeMode::Percent => (self.percent < 100.0).then_some(Resize::Percent(self.percent)),
        }
    }

    /// Added to the names of copies beside their files.
    pub fn suffix(&self) -> &'static str {
        if self.resize().is_some() {
            "_resized"
        } else if !self.remove.is_empty() {
            self.remove.suffix()
        } else {
            ""
        }
    }

    /// Copies beside their files in their own format, as they are: nothing
    /// to make.
    pub fn idle(&self) -> bool {
        self.resize().is_none() && self.format.is_none() && self.remove.is_empty() && self.folder.is_none()
    }

    /// The file `src` is saved as: its format, the folder and its name, not
    /// taken on disk nor by `planned`.
    pub fn destination(&self, src: &Path, planned: &std::collections::HashSet<String>) -> PathBuf {
        let format = self.format.unwrap_or_else(|| App::save_format(src));
        let dir = self.folder.clone().or_else(|| crate::archive::folder_of(src)).unwrap_or_default();
        let suffix = if self.folder.is_some() { "" } else { self.suffix() };
        let name = crate::edit::suggested_name(src, format.extensions()[0], suffix, |n| {
            let dst = dir.join(n);
            dst.exists() || planned.contains(&dst.to_string_lossy().to_lowercase())
        });
        dir.join(name)
    }
}

/// The dialog, while it is open.
pub struct BatchSave {
    pub paths: Vec<PathBuf>,
    pub settings: BatchSettings,
    /// Of a JPEG, 1 to 100.
    pub quality: u8,
}

/// What the Metadata list offers, as in Save With Options for one.
const REMOVE_CHOICES: [Kinds; 3] = [Kinds::NONE, Kinds::of(Kind::Location), Kinds::DEFAULT];

fn remove_label(remove: Kinds) -> &'static str {
    if remove.is_empty() {
        tr!("All kept", "Все сохраняются")
    } else if remove == Kinds::of(Kind::Location) {
        tr!("Without the location", "Без места съёмки")
    } else {
        tr!("Without metadata", "Без метаданных")
    }
}

impl App {
    pub(super) fn batch_save_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let Some(d) = self.batch_save.as_mut() else { return };
        let typing = ctx.memory(|m| m.focused().is_some());
        let mut decision = None;
        let mut pick_folder = false;
        let modal = egui::Modal::new(egui::Id::new("batch_save")).show(ctx, |ui| {
            ui.set_width(540.0);
            let what = match d.paths.as_slice() {
                [path] => crate::app::file_name(path),
                paths => tr!(format!("Images: {}", paths.len()), format!("Изображений: {}", paths.len())),
            };
            form::header(ui, tr!("Save With Options", "Сохранение с параметрами"), &what);
            let s = &mut d.settings;
            card(ui, |ui| {
                let hint = tr!("Images are never enlarged.", "Изображения не увеличиваются.");
                row(ui, tr!("Size", "Размер"), Some(hint), 300.0, |ui| {
                    let choices = [
                        (SizeMode::LongSide, tr!("Longer side", "Длинная сторона"), None),
                        (SizeMode::Percent, tr!("Scale", "Масштаб"), None),
                        (SizeMode::Keep, tr!("As it is", "Не менять"), None),
                    ];
                    form::segmented(ui, &mut s.size, &choices);
                });
                divider(ui);
                // The second row is always there, so that the window keeps
                // its height.
                match s.size {
                    SizeMode::LongSide => {
                        row(ui, tr!("Longer side", "Длинная сторона"), None, 320.0, |ui| {
                            // Right to left: the steps from the last, then the field.
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for side in [3840, 2560, 1920, 1280] {
                                if ui.selectable_label(s.long_side == side, side.to_string()).clicked() {
                                    s.long_side = side;
                                }
                            }
                            ui.add(egui::DragValue::new(&mut s.long_side).range(16..=65535).speed(8.0).suffix(" px"));
                        });
                    }
                    SizeMode::Percent => {
                        row(ui, tr!("Scale", "Масштаб"), None, 320.0, |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            for p in [75.0, 50.0, 25.0] {
                                if ui.selectable_label(s.percent == p, format!("{p} %")).clicked() {
                                    s.percent = p;
                                }
                            }
                            ui.add(egui::DragValue::new(&mut s.percent).range(1.0..=99.0).speed(0.5).max_decimals(1).suffix(" %"));
                        });
                    }
                    SizeMode::Keep => {
                        row(ui, tr!("Each keeps its size", "Каждое сохраняет свой размер"), None, 0.0, |_| {});
                    }
                }
            });
            ui.add_space(8.0);
            card(ui, |ui| {
                let name = |f: Option<Format>| f.map_or(tr!("Each its own", "Как у исходных"), Format::name);
                let hint = tr!(
                    "Each its own: JPEG for HEIC, AVIF, JPEG XL, RAW and a lossy WebP, PNG for a drawing and a Photoshop document.",
                    "Как у исходных: JPEG для HEIC, AVIF, JPEG XL, RAW и WebP с потерями, PNG для рисунка и документа Photoshop."
                );
                row(ui, tr!("Format", "Формат"), Some(hint), CHOICE, |ui| {
                    egui::ComboBox::from_id_salt("batch_save_format").selected_text(name(s.format)).width(CHOICE - 10.0).show_ui(ui, |ui| {
                        for f in std::iter::once(None).chain(Format::ALL.map(Some)) {
                            ui.selectable_value(&mut s.format, f, name(f));
                        }
                    });
                });
                // Off rather than gone for the other formats: the window
                // keeps its height.
                divider(ui);
                let jpeg = s.format.is_none() || s.format == Some(Format::Jpeg);
                let hint = if jpeg {
                    tr!("Lower: a smaller file, more visible loss; 92 is the usual", "Ниже — файл меньше, потери заметнее; обычно 92")
                } else {
                    tr!("Of JPEG only; the others lose nothing", "Только для JPEG; остальные форматы без потерь")
                };
                row(ui, tr!("JPEG quality", "Качество JPEG"), Some(hint), SLIDER, |ui| ui.add_enabled(jpeg, egui::Slider::new(&mut d.quality, 1..=100)));
                divider(ui);
                row(ui, tr!("Metadata", "Метаданные"), None, CHOICE, |ui| {
                    egui::ComboBox::from_id_salt("batch_save_metadata").selected_text(remove_label(s.remove)).width(CHOICE - 10.0).show_ui(ui, |ui| {
                        for choice in REMOVE_CHOICES {
                            ui.selectable_value(&mut s.remove, choice, remove_label(choice));
                        }
                    });
                });
            });
            ui.add_space(8.0);
            card(ui, |ui| {
                // Where they go: an example name beside the files, or the
                // folder chosen.
                let beside = match d.paths.first() {
                    Some(p) => {
                        let ext = s.format.unwrap_or_else(|| App::save_format(p)).extensions()[0];
                        let name = crate::edit::suggested_name(p, ext, s.suffix(), |_| false);
                        tr!(format!("Beside the files: {name}"), format!("Рядом с файлами: {name}"))
                    }
                    None => String::new(),
                };
                let folder = s.folder.as_ref().map(|f| f.display().to_string());
                let hint = folder.clone().unwrap_or_else(|| beside.clone());
                // As tall as either, so that choosing does not move the buttons.
                let others: Vec<&str> = [Some(beside.as_str()), folder.as_deref()].into_iter().flatten().collect();
                row_steady(ui, tr!("Save to", "Куда"), Some(&hint), &others, 300.0, |ui| {
                    let mut into = s.folder.is_some();
                    let choices = [(false, tr!("Beside the files", "Рядом с файлами"), None), (true, tr!("Into a folder", "В папку"), None)];
                    if form::segmented(ui, &mut into, &choices) {
                        if into {
                            pick_folder = true;
                        } else {
                            s.folder = None;
                        }
                    }
                    if s.folder.is_some() {
                        ui.add_space(6.0);
                        pick_folder |= ui.button(tr!("Choose…", "Выбрать…")).clicked();
                    }
                });
            });
            ui.add_space(12.0);
            let off = d.settings.idle().then_some(tr!(
                "Nothing to change: choose a size, a format, the metadata or a folder",
                "Нечего менять: выберите размер, формат, метаданные или папку"
            ));
            decision = form::buttons(ui, tr!("Save", "Сохранить"), Main::Go, off, |_| {});
        });
        if pick_folder {
            let start = d.settings.folder.clone().or_else(|| d.paths.first().and_then(|p| crate::archive::folder_of(p)));
            let mut dialog = rfd::FileDialog::new().set_title(tr!("Save Into", "Сохранить в папку")).set_parent(frame);
            if let Some(start) = start {
                dialog = dialog.set_directory(start);
            }
            if let Some(folder) = dialog.pick_folder() {
                d.settings.folder = Some(folder);
            }
        }
        if decision.is_none() && !typing && !d.settings.idle() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            decision = Some(true);
        }
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let dialog = self.batch_save.take().expect("shown");
                self.save_batch(ctx, dialog);
            }
            Some(false) => {
                if let Some(d) = self.batch_save.take() {
                    self.batch_settings = d.settings;
                }
            }
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_names() {
        assert_eq!(Resize::LongSide(1920).of(6000, 4000), [1920, 1280]);
        assert_eq!(Resize::LongSide(1920).of(3000, 4000), [1440, 1920]);
        // Never enlarged.
        assert_eq!(Resize::LongSide(1920).of(800, 600), [800, 600]);
        assert_eq!(Resize::Percent(50.0).of(801, 3), [401, 2]);
        assert_eq!(Resize::Percent(0.0).of(10, 10), [1, 1]);
        assert_eq!(Resize::To([90, 60]).of(60, 40), [60, 40]);
        let mut s = BatchSettings { size: SizeMode::Keep, ..BatchSettings::default() };
        assert!(s.idle());
        assert_eq!(s.suffix(), "");
        s.remove = Kinds::of(Kind::Location);
        assert_eq!(s.suffix(), "_nogps");
        s.size = SizeMode::Percent;
        assert_eq!(s.suffix(), "_resized");
        s.percent = 100.0;
        assert_eq!(s.resize(), None);
        let dst = BatchSettings { folder: Some(PathBuf::from("C:/out")), ..s }.destination(Path::new("C:/in/a.png"), &Default::default());
        assert_eq!(dst, Path::new("C:/out").join("a.png"));
    }
}
