//! Change Date Taken (File menu, both context menus): when the current
//! image or the ones chosen were taken, set anew or moved by an amount (a
//! camera whose clock was wrong, another time zone), every date in each
//! file moved with it (see `dates`); a JPEG without one given one; and the
//! files' own dates (created, modified) set to it, which also mends the
//! dates a copy made anew. Each file's date taken is read on a thread
//! first. Ctrl+Z puts the files back.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};

use egui::{Key, RichText};

use crate::app::App;
use crate::dates::{Change, Survey, seconds, shifted};
use crate::info::DateTime;

const DAY: i64 = 86_400;

pub struct ChangeDates {
    pub paths: Vec<PathBuf>,
    /// What each file says, as read so far.
    surveys: Vec<Option<Survey>>,
    rx: mpsc::Receiver<(usize, Survey)>,
    stop: Arc<AtomicBool>,
    /// How far every file that has a date taken moves, in seconds.
    shift: i64,
    /// The new date as typed: of the earliest file, or the one a file
    /// without a date is given.
    text: String,
    /// `text` filled in from the files, once they are all read.
    filled: bool,
    /// The shift as shown: earlier or later, then days, hours, minutes and
    /// seconds.
    earlier: bool,
    parts: [i64; 4],
    /// The files' own dates set to the date taken: created, modified.
    pub file_dates: [bool; 2],
}

impl Drop for ChangeDates {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// `t` as the field shows it: in the order the language writes dates.
fn text_of(t: DateTime) -> String {
    tr!(
        format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second),
        format!("{:02}.{:02}.{:04} {:02}:{:02}:{:02}", t.day, t.month, t.year, t.hour, t.minute, t.second)
    )
}

/// A date and time as typed: year first ("2023-05-01 12:30") or day first
/// ("01.05.2023 12:30:15"), any separators, the time or its seconds left
/// out as zero.
fn parse_typed(s: &str) -> Option<DateTime> {
    let groups: Vec<&str> = s.split(|c: char| !c.is_ascii_digit()).filter(|g| !g.is_empty()).collect();
    if !(3..=6).contains(&groups.len()) {
        return None;
    }
    let n = |i: usize| groups.get(i).map_or(Some(0), |g| g.parse::<u16>().ok());
    let (year, month, day) = match (groups[0].len(), groups[2].len()) {
        (4, _) => (n(0)?, n(1)?, n(2)?),
        (_, 4) => (n(2)?, n(1)?, n(0)?),
        _ => return None,
    };
    let byte = |v: u16| u8::try_from(v).ok();
    let t = DateTime { year, month: byte(month)?, day: byte(day)?, hour: byte(n(3)?)?, minute: byte(n(4)?)?, second: byte(n(5)?)? };
    crate::dates::valid(t).then_some(t)
}

/// A date in the user's format.
fn shown(t: DateTime) -> String {
    crate::win::date_time(t).unwrap_or_else(|| text_of(t))
}

impl ChangeDates {
    /// The dialog for `paths`, which starts reading their dates taken.
    pub fn new(ctx: &egui::Context, paths: Vec<PathBuf>, file_dates: [bool; 2]) -> Self {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (ctx, work, halt) = (ctx.clone(), paths.clone(), stop.clone());
        std::thread::spawn(move || {
            // Windows' codecs may read the headers.
            let _com = crate::win::com_init();
            for (i, path) in work.iter().enumerate() {
                if halt.load(Ordering::Relaxed) || tx.send((i, crate::dates::survey(path))).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        let surveys = vec![None; paths.len()];
        ChangeDates { paths, surveys, rx, stop, shift: 0, text: String::new(), filled: false, earlier: false, parts: [0; 4], file_dates }
    }

    fn poll(&mut self) {
        for (i, survey) in self.rx.try_iter() {
            self.surveys[i] = Some(survey);
        }
        if !self.filled && self.read() == self.paths.len() {
            self.filled = true;
            if let Some((_, t)) = self.earliest() {
                self.text = text_of(t);
            }
        }
    }

    fn read(&self) -> usize {
        self.surveys.iter().flatten().count()
    }

    /// The file taken first, and when.
    fn earliest(&self) -> Option<(usize, DateTime)> {
        self.surveys.iter().enumerate().filter_map(|(i, s)| Some((i, s.as_ref()?.taken?))).min_by_key(|&(_, t)| t)
    }

    fn set_shift(&mut self, s: i64) {
        self.shift = s;
        self.earlier = s < 0;
        let a = s.abs();
        self.parts = [a / DAY, a % DAY / 3600, a % 3600 / 60, a % 60];
    }

    fn parts_shift(&self) -> i64 {
        let [d, h, m, s] = self.parts;
        let a = d * DAY + h * 3600 + m * 60 + s;
        if self.earlier { -a } else { a }
    }

    /// What is done to each file: those with a date taken moved, written
    /// in where their type allows it; when none has one, the date typed
    /// given to the JPEGs; their own dates as chosen.
    pub fn jobs(&self) -> Vec<(PathBuf, Change)> {
        let dated = self.earliest().is_some();
        let typed = parse_typed(&self.text);
        let [created, modified] = self.file_dates;
        let mut jobs = Vec::new();
        for (path, survey) in self.paths.iter().zip(&self.surveys) {
            let Some(s) = survey else { continue };
            let change = match (s.taken, &s.writable) {
                (Some(_), Ok(())) => Change { shift: self.shift, set: None, created, modified },
                (Some(_), Err(_)) => Change { shift: 0, set: None, created, modified },
                (None, Ok(())) if !dated && s.jpeg => Change { shift: 0, set: typed, created, modified },
                _ => continue,
            };
            if change.shift != 0 || change.set.is_some() || created || modified {
                jobs.push((path.clone(), change));
            }
        }
        jobs
    }
}

impl App {
    pub(super) fn change_dates_dialog(&mut self, ctx: &egui::Context) {
        let Some(d) = self.change_dates.as_mut() else { return };
        d.poll();
        let typing = ctx.memory(|m| m.focused().is_some());
        let total = d.paths.len();
        let all_read = d.read() == total;
        let earliest = d.earliest();
        let typed = parse_typed(&d.text);
        let surveys: Vec<&Survey> = d.surveys.iter().flatten().collect();
        let undated = surveys.iter().filter(|s| s.taken.is_none()).count();
        let latest = surveys.iter().filter_map(|s| s.taken).max();
        let fixed = surveys.iter().filter(|s| s.taken.is_some() && s.writable.is_err()).count();
        let others = surveys.iter().filter(|s| s.taken.is_none() && !(s.jpeg && s.writable.is_ok())).count();
        let mut decision = None;
        let mut entered = false;
        let modal = egui::Modal::new(egui::Id::new("change_dates")).show(ctx, |ui| {
            ui.set_width(480.0);
            ui.heading(tr!("Change Date Taken", "Изменение даты съёмки"));
            ui.add_space(4.0);
            let what = match d.paths.as_slice() {
                [path] => crate::app::file_name(path),
                paths => tr!(format!("Images: {}", paths.len()), format!("Изображений: {}", paths.len())),
            };
            ui.label(RichText::new(what).weak());
            ui.add_space(10.0);
            if !all_read {
                ui.horizontal(|ui| {
                    ui.spinner();
                    let read = d.read();
                    ui.label(tr!(format!("Reading the dates: {read} of {total}…"), format!("Чтение дат: {read} из {total}…")));
                });
                ui.add_space(10.0);
            } else {
                match (earliest, latest) {
                    (Some((_, first)), Some(last)) if total == 1 || first == last => {
                        ui.label(tr!(format!("Taken: {}", shown(first)), format!("Снято: {}", shown(first))));
                    }
                    (Some((_, first)), Some(last)) => {
                        ui.label(tr!(
                            format!("Taken: from {} to {}", shown(first), shown(last)),
                            format!("Сняты: с {} по {}", shown(first), shown(last))
                        ));
                    }
                    _ if total == 1 => {
                        ui.label(tr!("The file has no date taken", "В файле нет даты съёмки"));
                    }
                    _ => {
                        ui.label(tr!("The files have no date taken", "В файлах нет даты съёмки"));
                    }
                }
                if earliest.is_some() && undated > 0 {
                    ui.label(RichText::new(tr!(
                        format!("Without a date taken: {undated}; they stay as they are"),
                        format!("Без даты съёмки: {undated}; они остаются как есть")
                    )).weak());
                }
                ui.add_space(10.0);
                egui::Grid::new("change_dates_grid").num_columns(2).spacing([16.0, 8.0]).show(ui, |ui| {
                    let label = match (earliest, total) {
                        (Some(_), 1) => tr!("New date taken", "Новая дата съёмки"),
                        (Some(_), _) => tr!("New date of the earliest", "Новая дата первого снимка"),
                        (None, _) => tr!("Date taken", "Дата съёмки"),
                    };
                    ui.label(label).on_hover_text(match earliest {
                        Some(_) => tr!(
                            "Every date in the files moves by as much: those taken later keep their distance from it",
                            "Все даты в файлах сдвигаются на столько же: остальные снимки сохраняют интервалы"
                        ),
                        None => tr!("Given to the JPEG files", "Добавляется в файлы JPEG"),
                    });
                    ui.horizontal(|ui| {
                        let hint = text_of(DateTime { year: 2024, month: 5, day: 1, hour: 12, minute: 0, second: 0 });
                        let field = ui.add(egui::TextEdit::singleline(&mut d.text).desired_width(190.0).hint_text(hint));
                        if field.changed()
                            && let (Some(new), Some((_, t))) = (parse_typed(&d.text), earliest)
                        {
                            d.set_shift(seconds(new) - seconds(t));
                        }
                        entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if !d.text.trim().is_empty() && parse_typed(&d.text).is_none() {
                            ui.label(RichText::new(tr!("not a date", "не дата")).color(ui.visuals().warn_fg_color));
                        }
                    });
                    ui.end_row();
                    if let Some((_, t)) = earliest {
                        ui.label(tr!("Shift", "Сдвиг"));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let mut changed = ui.selectable_value(&mut d.earlier, false, tr!("later", "позже")).changed();
                            changed |= ui.selectable_value(&mut d.earlier, true, tr!("earlier", "раньше")).changed();
                            ui.add_space(6.0);
                            let units = [tr!(" d", " дн"), tr!(" h", " ч"), tr!(" min", " мин"), tr!(" s", " с")];
                            let limits = [99_999, 23, 59, 59];
                            for ((part, unit), limit) in d.parts.iter_mut().zip(units).zip(limits) {
                                changed |= ui.add(egui::DragValue::new(part).range(0..=limit).suffix(unit).speed(0.2)).changed();
                            }
                            if changed {
                                let s = d.parts_shift();
                                d.shift = s;
                                if let Some(new) = shifted(t, s) {
                                    d.text = text_of(new);
                                }
                            }
                        });
                        ui.end_row();
                    }
                });
                // A few of the files as they will be.
                if earliest.is_some() && d.shift != 0 && total > 1 {
                    ui.add_space(8.0);
                    let mut dated: Vec<(DateTime, &PathBuf)> =
                        d.paths.iter().zip(&d.surveys).filter_map(|(p, s)| Some((s.as_ref()?.taken?, p))).collect();
                    dated.sort();
                    for (t, path) in dated.iter().take(3) {
                        let new = shifted(*t, d.shift).map_or_else(|| "?".into(), shown);
                        let line = format!("{}: {} → {new}", crate::app::file_name(path), shown(*t));
                        ui.add(egui::Label::new(RichText::new(line).weak()).truncate());
                    }
                    if dated.len() > 3 {
                        let more = dated.len() - 3;
                        ui.label(RichText::new(tr!(format!("and {more} more"), format!("и ещё {more}"))).weak());
                    }
                }
                if fixed > 0 && d.shift != 0 {
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr!(
                        format!("{fixed} of a type whose dates qview does not change (RAW…) keep them"),
                        format!("Файлы типов, в которых qview не меняет даты (RAW…), сохраняют их: {fixed}")
                    )).weak());
                }
                if earliest.is_none() && others > 0 {
                    ui.add_space(4.0);
                    ui.label(RichText::new(tr!(
                        format!("Only a JPEG can be given a date; files left as they are: {others}"),
                        format!("Дату можно добавить только в JPEG; остаются как есть: {others}")
                    )).weak());
                }
            }
            ui.add_space(12.0);
            ui.label(tr!("Set the file's own dates to the date taken:", "Даты самого файла по дате съёмки:"))
                .on_hover_text(tr!(
                    "As Explorer shows them; copying a file gives it a new date created",
                    "Как их показывает Проводник; при копировании файл получает новую дату создания"
                ));
            ui.horizontal(|ui| {
                ui.checkbox(&mut d.file_dates[0], tr!("Date created", "Дата создания"));
                ui.checkbox(&mut d.file_dates[1], tr!("Date modified", "Дата изменения"));
            });
            ui.add_space(6.0);
            ui.label(RichText::new(tr!(
                "The pictures stay as they are; Ctrl+Z puts the dates back.",
                "Изображения не меняются; Ctrl+Z вернёт прежние даты."
            )).weak());
            ui.add_space(12.0);
            let in_range = earliest.is_none_or(|(_, t)| shifted(t, d.shift).is_some());
            let can = all_read && in_range && (typed.is_some() || d.text.trim().is_empty() && earliest.is_some()) && !d.jobs().is_empty();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let change = egui::Button::new(text(tr!("Change", "Изменить"))).min_size(egui::vec2(160.0, 34.0));
                if ui.add_enabled(can, change).clicked() || (entered && can) {
                    decision = Some(true);
                }
                if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(egui::vec2(100.0, 34.0))).clicked() {
                    decision = Some(false);
                }
            });
            if decision.is_none() && !typing && can && ui.input(|i| i.key_pressed(Key::Enter)) {
                decision = Some(true);
            }
        });
        if decision.is_none() && modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                let dialog = self.change_dates.take().expect("shown");
                self.file_dates = dialog.file_dates;
                let jobs = dialog.jobs();
                self.change_dates_of(ctx, jobs);
            }
            Some(false) => self.change_dates = None,
            None => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_dates() {
        let t = |y, mo, d, h, mi, s| Some(DateTime { year: y, month: mo, day: d, hour: h, minute: mi, second: s });
        assert_eq!(parse_typed("2023-05-01 12:30:15"), t(2023, 5, 1, 12, 30, 15));
        assert_eq!(parse_typed("01.05.2023 12:30"), t(2023, 5, 1, 12, 30, 0));
        assert_eq!(parse_typed("2023:05:01"), t(2023, 5, 1, 0, 0, 0));
        assert_eq!(parse_typed("31.02.2023"), None);
        assert_eq!(parse_typed("12:30"), None);
        assert_eq!(parse_typed(""), None);
        let back = DateTime { year: 2001, month: 2, day: 3, hour: 4, minute: 5, second: 6 };
        assert_eq!(parse_typed(&text_of(back)), Some(back));
    }
}
