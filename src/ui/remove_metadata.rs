//! Remove Metadata (File menu, both context menus): the kinds of metadata
//! (`metadata::Kind`) to take out of the current image or the ones chosen,
//! each with what the files hold of it, read on a thread; a copy beside
//! each file (`_nogps`, `_nometa`) or the file itself, which Ctrl+Z
//! restores. The kinds chosen are kept for the next time.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Key, RichText};

use crate::app::App;
use crate::metadata::{Kind, Kinds, Survey};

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
            ui.set_width(460.0);
            ui.heading(tr!("Remove Metadata", "Удаление метаданных"));
            ui.add_space(4.0);
            let what = match d.paths.as_slice() {
                [path] => crate::app::file_name(path),
                paths => tr!(format!("Images: {}", paths.len()), format!("Изображений: {}", paths.len())),
            };
            ui.label(RichText::new(what).weak());
            ui.add_space(10.0);
            // The ready sets first, as buttons, the one in effect lit.
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                for (kinds, name, hint) in PRESETS {
                    let on = d.remove == kinds;
                    let text = RichText::new(name()).size(15.0);
                    let button = egui::Button::new(if on { text.strong() } else { text }).selected(on).min_size(egui::vec2(0.0, 30.0));
                    if ui.add(button).on_hover_text(hint()).clicked() {
                        d.remove = kinds;
                    }
                }
            });
            ui.add_space(10.0);
            egui::Grid::new("remove_metadata_grid").num_columns(2).spacing([16.0, 6.0]).show(ui, |ui| {
                for kind in Kind::ALL {
                    let mut on = d.remove.has(kind);
                    if ui.checkbox(&mut on, kind.name()).on_hover_text(kind.hint()).changed() {
                        d.remove = d.remove.with(kind, on);
                    }
                    let (text, present) = d.holds(kind);
                    let text = RichText::new(text);
                    ui.add(egui::Label::new(if present { text } else { text.weak() }).truncate());
                    ui.end_row();
                }
            });
            if d.remove.has(Kind::Profile) {
                ui.add_space(4.0);
                ui.label(RichText::new(tr!(
                    "⚠ Without the profile, the colours of a wide-gamut picture change",
                    "⚠ Без профиля цвета снимков широкого охвата изменятся"
                )).color(ui.visuals().warn_fg_color));
            }
            ui.add_space(6.0);
            ui.label(RichText::new(tr!(
                "The picture's orientation is always kept.",
                "Ориентация снимка сохраняется всегда."
            )).weak());
            ui.add_space(10.0);
            let example = d.paths.first().map(|p| {
                let ext = App::save_format(p).extensions()[0];
                crate::edit::suggested_name(p, ext, d.remove.suffix(), |_| false)
            });
            let copy = match (one, example) {
                (true, Some(name)) => tr!(format!("A copy beside the file: {name}"), format!("Копия рядом с файлом: {name}")),
                _ => tr!(
                    format!("Copies beside the files, named {}", d.remove.suffix()),
                    format!("Копии рядом с файлами, с {} в имени", d.remove.suffix())
                ),
            };
            ui.radio_value(&mut d.in_place, false, copy);
            let place = if one { tr!("The file itself", "Изменить сам файл") } else { tr!("The files themselves", "Изменить сами файлы") };
            ui.add_enabled_ui(overwritable > 0, |ui| {
                ui.radio_value(&mut d.in_place, true, place)
                    .on_hover_text(tr!("Ctrl+Z puts the metadata back", "Ctrl+Z вернёт метаданные"))
                    .on_disabled_hover_text(tr!(
                        "qview does not save over this format; a copy is made",
                        "qview не перезаписывает этот формат; будет сделана копия"
                    ));
            });
            if d.in_place && overwritable < d.paths.len() {
                let n = d.paths.len() - overwritable;
                ui.label(RichText::new(tr!(
                    format!("{n} in formats qview does not save over (HEIC, a lossy WebP…) get copies"),
                    format!("Файлы в форматах, которые qview не перезаписывает (HEIC, WebP с потерями…), сохраняются копией: {n}")
                )).weak());
            }
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let remove = egui::Button::new(text(tr!("Remove", "Удалить"))).min_size(egui::vec2(160.0, 34.0));
                if ui.add_enabled(!d.remove.is_empty(), remove).clicked() {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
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
