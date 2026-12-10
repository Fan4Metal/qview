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

use egui::{Key, RichText, Ui};

use super::settings::{CARD_BG, TEXT_BRIGHT, divider, note, round_widgets, row, switch};
use super::{TEXT_WEAK, accent};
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

/// A shift in words: "+1 d 2 h 30 min".
fn shift_text(s: i64) -> String {
    let a = s.abs();
    let units = [(a / DAY, tr!("d", "дн")), (a % DAY / 3600, tr!("h", "ч")), (a % 3600 / 60, tr!("min", "мин")), (a % 60, tr!("s", "с"))];
    let parts: Vec<String> = units.iter().filter(|(n, _)| *n > 0).map(|(n, u)| format!("{n} {u}")).collect();
    format!("{}{}", if s < 0 { "−" } else { "+" }, parts.join(" "))
}

/// A card without a title: the lighter rounded ground of the settings.
fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(CARD_BG.get()).corner_radius(8.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// A small label on a tinted ground.
fn chip(ui: &mut Ui, text: &str) {
    egui::Frame::new().fill(accent().gamma_multiply(0.22)).corner_radius(10.0).inner_margin(egui::Margin::symmetric(8, 2)).show(ui, |ui| {
        ui.label(RichText::new(text).size(13.0).color(accent()));
    });
}

/// When the files were taken, large, and when they will be, in the
/// accent's colour, with the shift.
fn summary(ui: &mut Ui, first: Option<DateTime>, last: Option<DateTime>, shift: i64, total: usize, undated: usize) {
    let caption = |ui: &mut Ui, s: &str| ui.label(RichText::new(s).size(12.5).color(TEXT_WEAK));
    let range = |a: DateTime, b: DateTime| if a == b { shown(a) } else { format!("{} — {}", shown(a), shown(b)) };
    let (Some(a), Some(b)) = (first, last) else {
        ui.horizontal(|ui| {
            caption(ui, tr!("Date taken", "Дата съёмки"));
            let none = if total == 1 { tr!("not in the file", "нет в файле") } else { tr!("not in the files", "нет в файлах") };
            ui.label(RichText::new(none).size(17.0).color(TEXT_WEAK));
        });
        return;
    };
    // The new dates under the old, in the same size, the captions in a
    // column of their own; the second line always there, so that the
    // window does not jump.
    egui::Grid::new("dates_summary").num_columns(2).spacing([12.0, 2.0]).show(ui, |ui| {
        caption(ui, if total == 1 { tr!("Taken", "Снято") } else { tr!("Taken", "Сняты") });
        ui.label(RichText::new(range(a, b)).size(17.0).color(TEXT_BRIGHT));
        ui.end_row();
        let new = (shifted(a, shift), shifted(b, shift));
        let arrow = if shift != 0 && new.0.is_some() && new.1.is_some() { accent() } else { TEXT_WEAK };
        ui.label(RichText::new("→").size(17.0).color(arrow));
        ui.horizontal(|ui| {
            ui.set_min_height(24.0);
            match new {
                (Some(na), Some(nb)) if shift != 0 => {
                    ui.label(RichText::new(range(na, nb)).size(17.0).color(accent()));
                    ui.add_space(4.0);
                    chip(ui, &shift_text(shift));
                }
                (Some(_), Some(_)) => {
                    ui.label(RichText::new(tr!("not shifted yet", "пока без сдвига")).size(15.0).color(TEXT_WEAK));
                }
                _ => {
                    ui.label(RichText::new(tr!("past the year 9999", "за пределами 9999 года")).size(15.0).color(ui.visuals().warn_fg_color));
                }
            }
        });
        ui.end_row();
    });
    if total > 1 {
        let dated = total - undated;
        let mut line = tr!(format!("Photos: {dated}"), format!("Снимков: {dated}"));
        if undated > 0 {
            line += &tr!(format!(" · without a date: {undated}, they stay as they are"), format!(" · без даты: {undated}, остаются как есть"));
        }
        caption(ui, &line);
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
            ui.set_width(500.0);
            round_widgets(ui);
            ui.heading(tr!("Change Date Taken", "Изменение даты съёмки"));
            ui.add_space(2.0);
            let what = match d.paths.as_slice() {
                [path] => crate::app::file_name(path),
                paths => tr!(format!("Images: {}", paths.len()), format!("Изображений: {}", paths.len())),
            };
            ui.label(RichText::new(what).color(TEXT_WEAK));
            ui.add_space(12.0);
            if !all_read {
                card(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        let read = d.read();
                        ui.label(tr!(format!("Reading the dates: {read} of {total}…"), format!("Чтение дат: {read} из {total}…")));
                    });
                });
            } else {
                card(ui, |ui| summary(ui, earliest.map(|e| e.1), latest, d.shift, total, undated));
                ui.add_space(8.0);
                card(ui, |ui| {
                    let (name, hint) = match (earliest, total) {
                        (Some(_), 1) => (tr!("New date taken", "Новая дата съёмки"), None),
                        (Some(_), _) => (
                            tr!("New date of the earliest", "Новая дата первого снимка"),
                            Some(tr!("The others move by as much", "Остальные сдвинутся на столько же")),
                        ),
                        (None, _) => (tr!("Date taken", "Дата съёмки"), Some(tr!("Given to the JPEG files", "Добавляется в файлы JPEG"))),
                    };
                    let warn = ui.visuals().warn_fg_color;
                    row(ui, name, hint, 200.0, |ui| {
                        let hint = text_of(DateTime { year: 2024, month: 5, day: 1, hour: 12, minute: 0, second: 0 });
                        let bad = !d.text.trim().is_empty() && parse_typed(&d.text).is_none();
                        let mut edit = egui::TextEdit::singleline(&mut d.text).desired_width(190.0).hint_text(hint);
                        if bad {
                            edit = edit.text_color(warn);
                        }
                        let field = ui.add(edit);
                        let field = if bad { field.on_hover_text(tr!("Not a date", "Это не дата")) } else { field };
                        if field.changed()
                            && let (Some(new), Some((_, t))) = (parse_typed(&d.text), earliest)
                        {
                            d.set_shift(seconds(new) - seconds(t));
                        }
                        entered = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                    });
                    let Some((_, t)) = earliest else { return };
                    divider(ui);
                    let hint = tr!("A camera's clock was wrong, or set to another time zone", "Часы камеры шли неверно или стояли в другом часовом поясе");
                    let mut changed = row(ui, tr!("Shift", "Сдвиг"), None, 150.0, |ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        // Right to left: the second first.
                        let c = ui.selectable_value(&mut d.earlier, true, tr!("earlier", "раньше")).on_hover_text(hint).changed();
                        c | ui.selectable_value(&mut d.earlier, false, tr!("later", "позже")).on_hover_text(hint).changed()
                    });
                    ui.horizontal(|ui| {
                        ui.spacing_mut().interact_size.x = 58.0;
                        let units = [tr!(" d", " дн"), tr!(" h", " ч"), tr!(" min", " мин"), tr!(" s", " с")];
                        let limits = [99_999, 23, 59, 59];
                        for ((part, unit), limit) in d.parts.iter_mut().zip(units).zip(limits) {
                            changed |= ui.add(egui::DragValue::new(part).range(0..=limit).suffix(unit).speed(0.2)).changed();
                        }
                        // Steps for a time zone, from the right.
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            let mut step = None;
                            for by in [3600, -3600] {
                                let text = if by > 0 { tr!("+1 h", "+1 ч") } else { tr!("−1 h", "−1 ч") };
                                let tip = tr!("For a time zone or summer time", "Для часового пояса или летнего времени");
                                if ui.add(egui::Button::new(RichText::new(text).size(13.0)).min_size(egui::vec2(44.0, 0.0))).on_hover_text(tip).clicked() {
                                    step = Some(by);
                                }
                            }
                            if d.shift != 0
                                && ui.add(egui::Button::new(RichText::new("↺").size(13.0))).on_hover_text(tr!("No shift", "Без сдвига")).clicked()
                            {
                                step = Some(-d.shift);
                            }
                            if let Some(by) = step
                                && shifted(t, d.shift + by).is_some()
                            {
                                d.set_shift(d.shift + by);
                                d.text = text_of(shifted(t, d.shift).expect("checked"));
                            }
                        });
                    });
                    ui.add_space(6.0);
                    if changed {
                        let s = d.parts_shift();
                        d.shift = s;
                        if let Some(new) = shifted(t, s) {
                            d.text = text_of(new);
                        }
                    }
                });
                // A few of the files as they will be; shown unshifted too,
                // so that the window keeps its height.
                if earliest.is_some() && total > 1 {
                    ui.add_space(6.0);
                    let mut dated: Vec<(DateTime, &PathBuf)> =
                        d.paths.iter().zip(&d.surveys).filter_map(|(p, s)| Some((s.as_ref()?.taken?, p))).collect();
                    dated.sort();
                    for (t, path) in dated.iter().take(3) {
                        let line = match shifted(*t, d.shift) {
                            Some(_) if d.shift == 0 => format!("{}   {}", crate::app::file_name(path), shown(*t)),
                            new => format!("{}   {} → {}", crate::app::file_name(path), shown(*t), new.map_or_else(|| "?".into(), shown)),
                        };
                        ui.add(egui::Label::new(RichText::new(line).size(12.5).color(TEXT_WEAK)).truncate());
                    }
                    if dated.len() > 3 {
                        let more = dated.len() - 3;
                        note(ui, &tr!(format!("and {more} more"), format!("и ещё {more}")));
                    }
                }
                if fixed > 0 {
                    note(ui, &tr!(
                        format!("{fixed} of a type whose dates qview does not change (RAW…) keep them"),
                        format!("Файлы типов, в которых qview не меняет даты (RAW…), сохраняют их: {fixed}")
                    ));
                }
                if earliest.is_none() && others > 0 {
                    note(ui, &tr!(
                        format!("Only a JPEG can be given a date; files left as they are: {others}"),
                        format!("Дату можно добавить только в JPEG; остаются как есть: {others}")
                    ));
                }
            }
            // The file's own dates: both switches on one line.
            ui.add_space(8.0);
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let hint = tr!(
                        "Set the file's dates, as Explorer shows them, to the date taken: copying a file gives it a new date created; the date modified otherwise stays as it was",
                        "Выставить даты файла, которые показывает Проводник, по дате съёмки: при копировании файл получает новую дату создания; дата изменения иначе остаётся прежней"
                    );
                    ui.label(tr!("File dates from the date taken", "Даты файла по дате съёмки")).on_hover_text(hint);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // Right to left: the last first; a click on a name
                        // switches it too.
                        let names = [tr!("created", "создания"), tr!("modified", "изменения")];
                        for i in [1, 0] {
                            if ui.add(egui::Label::new(names[i]).sense(egui::Sense::click())).clicked() {
                                d.file_dates[i] = !d.file_dates[i];
                            }
                            switch(ui, &mut d.file_dates[i]);
                            if i == 1 {
                                ui.add_space(12.0);
                            }
                        }
                    });
                });
            });
            note(ui, tr!("The pictures stay as they are; Ctrl+Z puts the dates back.", "Изображения не меняются; Ctrl+Z вернёт прежние даты."));
            ui.add_space(12.0);
            let in_range = earliest.is_none_or(|(_, t)| shifted(t, d.shift).is_some());
            let can = all_read && in_range && (typed.is_some() || d.text.trim().is_empty() && earliest.is_some()) && !d.jobs().is_empty();
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let text = |s: &str| RichText::new(s).size(16.0);
                let mut change = egui::Button::new(text(tr!("Change", "Изменить")).color(if can { TEXT_BRIGHT } else { TEXT_WEAK }))
                    .min_size(egui::vec2(160.0, 34.0));
                if can {
                    change = change.fill(accent());
                }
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
