//! Remove Metadata (File menu, both context menus): the kinds of metadata
//! (`metadata::Kind`) to take out of the current image or the ones chosen,
//! each with what the files hold of it, read on a thread; a copy beside
//! each file (`_nogps`, `_nometa`) or the file itself, which Ctrl+Z
//! restores. The kinds chosen are kept for the next time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Color32, Key, RichText};

use super::form::{self, Main, card};
use super::settings::{divider, note, row, row_steady, switch};
use super::{TEXT, TEXT_WEAK};

use crate::app::App;
use crate::metadata::{Kind, Kinds, Survey};

/// The width of what the files hold of a kind, with its switch.
const HOLDS: f32 = 280.0;

/// A ready set of kinds: what it removes, its name and its tooltip.
type Preset = (Kinds, fn() -> &'static str, fn() -> &'static str);

/// The ready sets above the check boxes.
const PRESETS: [Preset; 3] = [
    (
        Kinds::of(Kind::Location),
        || tr!("Location only", "Только место съёмки"),
        || tr!("Where it was taken; everything else stays", "Где сделан снимок; всё остальное остаётся"),
    ),
    (
        Kinds::DEFAULT,
        || tr!("All but the profile", "Всё, кроме профиля"),
        || tr!("For sharing: the colours stay as they are", "Для отправки: цвета остаются прежними"),
    ),
    (Kinds::ALL, || tr!("Everything", "Всё"), || tr!("The colour profile too", "Вместе с цветовым профилем")),
];

pub struct RemoveMetadata {
    pub paths: Vec<PathBuf>,
    /// The view's turn and mirror, for the one image on screen.
    pub turns: u8,
    pub flip: bool,
    pub remove: Kinds,
    /// The files themselves, those qview can save over; copies otherwise.
    pub in_place: bool,
    /// What each file holds, as read so far.
    surveys: Vec<Option<Survey>>,
    rx: mpsc::Receiver<(usize, Survey)>,
    stop: Arc<AtomicBool>,
}

impl Drop for RemoveMetadata {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl RemoveMetadata {
    /// The dialog for `paths`, which starts reading what they hold.
    pub fn new(ctx: &egui::Context, paths: Vec<PathBuf>, remove: Kinds, turns: u8, flip: bool) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (ctx, work, halt) = (ctx.clone(), paths.clone(), stop.clone());
        std::thread::spawn(move || {
            // Windows' codecs may read the headers.
            let _com = crate::win::com_init();
            for (i, path) in work.iter().enumerate() {
                if halt.load(Ordering::Relaxed) || tx.send((i, crate::metadata::survey(path))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        let surveys = vec![None; paths.len()];
        RemoveMetadata { paths, turns, flip, remove, in_place: false, surveys, rx, stop }
    }

    fn poll(&mut self) {
        for (i, survey) in self.rx.try_iter() {
            self.surveys[i] = Some(survey);
        }
    }

    /// What the files hold of `kind`, in words.
    fn holds(&self, kind: Kind) -> (String, bool) {
        let read: Vec<&Survey> = self.surveys.iter().flatten().collect();
        let total = self.paths.len();
        let with = read.iter().filter(|s| s.kinds.has(kind)).count();
        let reading = read.len() < total;
        if total == 1 {
            return match read.first() {
                None => ("…".into(), false),
                Some(s) if s.kinds.has(kind) => {
                    let detail = s.details[kind as usize].clone();
                    (detail.unwrap_or_else(|| tr!("present", "есть").into()), true)
                }
                Some(_) => (tr!("not in the file", "нет в файле").into(), false),
            };
        }
        if with == 0 && !reading {
            return (tr!("not in the files", "нет в файлах").into(), false);
        }
        let more = if reading { "…" } else { "" };
        (tr!(format!("in {with} of {total}{more}"), format!("в {with} из {total}{more}")), with > 0)
    }
}

impl App {
    pub(super) fn remove_metadata_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = self.remove_metadata.as_mut() else { return };
        d.poll();
        let typing = ctx.memory(|m| m.focused().is_some());
        let one = d.paths.len() == 1;
        let overwritable = d.paths.iter().filter(|p| crate::edit::can_overwrite(p)).count();
        let mut decision = None;
        let modal = egui::Modal::new(egui::Id::new("remove_metadata")).show(ctx, |ui| {
            ui.set_width(500.0);
            let what = match d.paths.as_slice() {
                [path] => crate::app::file_name(path),
                paths => tr!(format!("Images: {}", paths.len()), format!("Изображений: {}", paths.len())),
            };
            form::header(ui, tr!("Remove Metadata", "Удаление метаданных"), &what);
            // The ready sets first, as buttons, the one in effect lit.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (kinds, name, hint) in PRESETS {
                    let on = d.remove == kinds;
                    let button = egui::Button::selectable(on, RichText::new(name()).size(15.0)).min_size(egui::vec2(0.0, 30.0));
                    if ui.add(button).on_hover_text(hint()).clicked() {
                        d.remove = kinds;
                    }
                }
            });
            ui.add_space(8.0);
            // A kind a row: its name, what the files hold of it, a switch.
            card(ui, |ui| {
                for (i, kind) in Kind::ALL.into_iter().enumerate() {
                    if i > 0 {
                        divider(ui);
                    }
                    let (text, present) = d.holds(kind);
                    let mut on = d.remove.has(kind);
                    let changed = row(ui, kind.name(), None, HOLDS, |ui| {
                        let changed = switch(ui, &mut on).on_hover_text(kind.hint()).changed();
                        ui.add_space(8.0);
                        ui.add(egui::Label::new(RichText::new(text).color(if present { TEXT } else { TEXT_WEAK })).truncate());
                        changed
                    });
                    if changed {
                        d.remove = d.remove.with(kind, on);
                    }
                }
            });
            // Its line is kept, empty, without the profile: the window
            // keeps its height as kinds are switched.
            let warn = if d.remove.has(Kind::Profile) { ui.visuals().warn_fg_color } else { Color32::TRANSPARENT };
            ui.add_space(4.0);
            ui.label(RichText::new(tr!(
                "⚠ Without the profile, the colours of a wide-gamut picture change",
                "⚠ Без профиля цвета снимков широкого охвата изменятся"
            )).color(warn));
            note(ui, tr!("The picture's orientation is always kept.", "Ориентация снимка сохраняется всегда."));
            ui.add_space(8.0);
            card(ui, |ui| {
                let mut in_place = tr!("Ctrl+Z puts the metadata back.", "Ctrl+Z вернёт метаданные.").to_string();
                if overwritable < d.paths.len() {
                    let n = d.paths.len() - overwritable;
                    in_place += &tr!(
                        format!(" {n} in formats qview does not save over (HEIC, a lossy WebP…) get copies."),
                        format!(" Файлы в форматах, которые qview не перезаписывает (HEIC, WebP с потерями…), сохраняются копией: {n}.")
                    );
                }
                let copy = |suffix: &str| match (one, d.paths.first()) {
                    (true, Some(p)) => {
                        let name = crate::edit::suggested_name(p, App::save_format(p).extensions()[0], suffix, |_| false);
                        tr!(format!("Beside the file: {name}"), format!("Рядом с файлом: {name}"))
                    }
                    _ => tr!(format!("Beside the files, with {suffix} in their names"), format!("Рядом с файлами, с {suffix} в имени")),
                };
                let hint = if d.in_place { in_place.clone() } else { copy(d.remove.suffix()) };
                // As tall as the tallest it may be: the suffixes differ in length.
                let others = [in_place, copy(Kinds::of(Kind::Location).suffix()), copy(Kinds::ALL.suffix())];
                let others: Vec<&str> = others.iter().map(String::as_str).collect();
                let none = tr!("qview does not save over this format; a copy is made", "qview не перезаписывает этот формат; будет сделана копия");
                row_steady(ui, tr!("Where", "Куда"), Some(&hint), &others, 260.0, |ui| {
                    let itself = if one { tr!("The file itself", "Сам файл") } else { tr!("The files themselves", "Сами файлы") };
                    let choices = [(false, if one { tr!("A copy", "Копия") } else { tr!("Copies", "Копии") }, None), (true, itself, (overwritable == 0).then_some(none))];
                    form::segmented(ui, &mut d.in_place, &choices);
                });
            });
            ui.add_space(12.0);
            let off = d.remove.is_empty().then_some(tr!("Choose what to remove", "Выберите, что удалить"));
            decision = form::buttons(ui, tr!("Remove", "Удалить"), Main::Go, off, |_| {});
        });
        if decision.is_none() && !typing && !d.remove.is_empty() && ctx.input(|i| i.key_pressed(Key::Enter)) {
            decision = Some(true);
        }
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let dialog = self.remove_metadata.take().expect("shown");
                self.metadata_remove = dialog.remove;
                self.remove_metadata_from(ctx, dialog);
            }
            Some(false) => self.remove_metadata = None,
            None => {}
        }
    }
}
