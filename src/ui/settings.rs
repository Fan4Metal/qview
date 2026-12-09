//! The settings window (Ctrl+, or File → Settings…), in the look of
//! MetalMPV's: one surface without inner frames, the categories in a darker
//! column on the left with Reset and Close under them, the page of the
//! chosen category on the right in cards of rows (the name and a hint on
//! the left, the control on the right). It holds what is chosen once and
//! left (the language, Esc, the deletion's question, the thumbnail cache,
//! the editor, the file types, the keys, the update check); what is
//! switched while viewing stays in the menus.

use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Rect, Response, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::editors::Editor;
use crate::i18n::LangChoice;
use crate::input::Cmd;

/// The size of the window's content in points, less in a smaller window.
const SIZE: egui::Vec2 = vec2(820.0, 580.0);
/// The width of the category column.
const SIDEBAR_WIDTH: f32 = 190.0;
/// The corner radius of the window.
const RADIUS: u8 = 10;
/// The width of a list or a slider at a row's right.
const CHOICE_WIDTH: f32 = 230.0;
/// The width of a switch's column.
const SWITCH_WIDTH: f32 = 50.0;

/// The category column's ground, darker than the window's
/// (`visuals.window_fill`).
const SIDEBAR_BG: Color32 = Color32::from_rgb(0x24, 0x24, 0x24);
/// A card's ground, lighter than the window's.
const CARD_BG: Color32 = Color32::from_rgb(0x35, 0x35, 0x35);
/// Lines between the rows of a card.
const LINE: Color32 = Color32::from_rgb(0x42, 0x42, 0x42);
/// A switch's track while off.
const TRACK: Color32 = Color32::from_rgb(0x55, 0x55, 0x55);
pub(super) const TEXT_BRIGHT: Color32 = Color32::WHITE;

/// A category of the list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Page {
    #[default]
    General,
    Viewing,
    Gallery,
    Editing,
    Files,
    Keys,
    Updates,
}

impl Page {
    const ALL: [Page; 7] = [Page::General, Page::Viewing, Page::Gallery, Page::Editing, Page::Files, Page::Keys, Page::Updates];

    fn title(self) -> &'static str {
        match self {
            Page::General => tr!("General", "Общие"),
            Page::Viewing => tr!("Viewing", "Просмотр"),
            Page::Gallery => tr!("Gallery", "Галерея"),
            Page::Editing => tr!("Editing", "Правка"),
            Page::Files => tr!("File types", "Типы файлов"),
            Page::Keys => tr!("Keyboard shortcuts", "Сочетания клавиш"),
            Page::Updates => tr!("Updates", "Обновления"),
        }
    }

    /// The line under the page's title.
    fn summary(self) -> &'static str {
        match self {
            Page::General => tr!(
                "The language, what Esc does and whether deleting asks first. The zoom, the filtering, the background and the panels are switched in the View menu.",
                "Язык, действие Esc и вопрос перед удалением. Масштаб, фильтрация, фон и панели переключаются в меню «Вид»."
            ),
            Page::Viewing => tr!(
                "How reduced images are averaged; the slideshow.",
                "Как усредняются уменьшенные изображения; слайд-шоу."
            ),
            Page::Gallery => tr!(
                "The thumbnails qview makes itself, kept on disk.",
                "Миниатюры, которые qview делает сам и хранит на диске."
            ),
            Page::Editing => tr!(
                "The JPEG quality of saving and the program Ctrl+E opens images in.",
                "Качество JPEG при сохранении и программа, в которой Ctrl+E открывает изображения."
            ),
            Page::Files => tr!("Registering qview with Windows for image files.", "Регистрация qview в Windows для файлов изображений."),
            Page::Keys => tr!("The keys of qview and what they do.", "Клавиши qview и что они делают."),
            Page::Updates => tr!("Asking GitHub whether a newer version is out.", "Проверка выхода новой версии на GitHub."),
        }
    }
}

impl App {
    /// The settings window; true when closed.
    pub(super) fn settings_window(&mut self, ctx: &egui::Context, fresh: bool) -> bool {
        let mut close = false;
        let modal = egui::Modal::new(egui::Id::new("settings"))
            .frame(egui::Frame::popup(&ctx.style_of(egui::Theme::Dark)).corner_radius(RADIUS).inner_margin(Margin::ZERO))
            .show(ctx, |ui| {
                round_widgets(ui);
                // Every part gets a rectangle of its own with a top-down
                // layout: nested horizontal layouts would lay the groups out
                // side by side and widen the window past the screen. Smaller
                // in a small window, so Close and the cross stay on the
                // screen.
                let size = modal_size(ctx, SIZE, 12.0);
                let (rect, _) = ui.allocate_exact_size(size, Sense::hover());

                // The category column, flush with the window's left edge.
                let sidebar = Rect::from_min_size(rect.min, vec2(SIDEBAR_WIDTH, rect.height()));
                let inner = RADIUS - 1;
                ui.painter().rect_filled(sidebar, CornerRadius { nw: inner, sw: inner, ne: 0, se: 0 }, SIDEBAR_BG);
                ui.painter().text(
                    sidebar.left_top() + vec2(20.0, 20.0),
                    Align2::LEFT_TOP,
                    tr!("Settings", "Настройки"),
                    FontId::proportional(18.0),
                    TEXT_BRIGHT,
                );
                let list = Rect::from_min_max(sidebar.left_top() + vec2(10.0, 62.0), sidebar.right_bottom() - vec2(10.0, 100.0));
                self.categories(ui, list);

                const BUTTON: f32 = 30.0;
                let close_rect =
                    Rect::from_min_size(pos2(sidebar.left() + 12.0, sidebar.bottom() - 14.0 - BUTTON), vec2(SIDEBAR_WIDTH - 24.0, BUTTON));
                let reset_rect = close_rect.translate(vec2(0.0, -BUTTON - 8.0));
                if child(ui, reset_rect)
                    .add_sized(reset_rect.size(), egui::Button::new(tr!("Reset", "Сбросить")))
                    .on_hover_text(tr!(
                        "Put the settings of this window back to their defaults; the file types' registration stays",
                        "Вернуть настройкам этого окна значения по умолчанию; регистрация типов файлов остаётся"
                    ))
                    .clicked()
                {
                    self.reset_settings();
                }
                close |= child(ui, close_rect).add_sized(close_rect.size(), egui::Button::new(tr!("Close", "Закрыть"))).clicked();

                // The page.
                let page = Rect::from_min_max(pos2(sidebar.right(), rect.top()), rect.max);
                let cross = Rect::from_min_size(pos2(page.right() - 14.0 - 24.0, page.top() + 14.0), vec2(24.0, 24.0));
                close |= super::dialogs::close_cross(&mut child(ui, cross));
                // The scroll bar takes the right margin, next to the cards.
                let content = Rect::from_min_max(page.left_top() + vec2(28.0, 18.0), page.right_bottom() - vec2(10.0, 0.0));
                let mut ui = child(ui, content);
                ui.label(RichText::new(self.settings_page.title()).size(20.0).strong().color(TEXT_BRIGHT));
                ui.add_space(2.0);
                // Short of the cross.
                ui.scope(|ui| {
                    ui.set_max_width(ui.available_width() - 30.0);
                    ui.label(RichText::new(self.settings_page.summary()).color(super::TEXT_WEAK));
                });
                ui.add_space(4.0);
                // Across too: the Types grid of the file types needs ~500
                // points.
                egui::ScrollArea::both().id_salt(("settings_page", self.settings_page)).auto_shrink([false, false]).show(&mut ui, |ui| {
                    egui::Frame::new().inner_margin(Margin { left: 0, right: 18, top: 0, bottom: 18 }).show(ui, |ui| {
                        match self.settings_page {
                            Page::General => self.general_page(ui),
                            Page::Viewing => self.viewing_page(ui),
                            Page::Gallery => self.gallery_page(ui),
                            Page::Editing => self.editing_page(ui),
                            Page::Files => self.file_types_page(ui),
                            Page::Keys => keys_page(ui, self.esc_closes),
                            Page::Updates => updates_page(ui, &mut self.updates),
                        }
                    });
                });
            });
        close || (!fresh && modal.should_close())
    }

    /// The list of categories in `rect`; it scrolls when the window is too
    /// low for it.
    fn categories(&mut self, ui: &mut Ui, rect: Rect) {
        let mut list = child(ui, rect);
        egui::ScrollArea::vertical().id_salt("settings_pages").auto_shrink([false, false]).show(&mut list, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for page in Page::ALL {
                self.category(ui, page);
            }
        });
    }

    /// One row of the categories.
    fn category(&mut self, ui: &mut Ui, page: Page) {
        let (row, response) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::CLICK);
        let selected = self.settings_page == page;
        let fill = if selected {
            Color32::from_white_alpha(14)
        } else if response.hovered() {
            Color32::from_white_alpha(7)
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(row, 6.0, fill);
        if selected {
            // A short accent bar at the left edge marks the page.
            let bar = Rect::from_center_size(pos2(row.left() + 3.0, row.center().y), vec2(3.0, 16.0));
            ui.painter().rect_filled(bar, 1.5, super::ACCENT);
        }
        let color = if selected { TEXT_BRIGHT } else { super::TEXT };
        ui.painter().text(pos2(row.left() + 16.0, row.center().y), Align2::LEFT_CENTER, page.title(), FontId::proportional(14.0), color);
        if response.clicked() {
            self.settings_page = page;
        }
    }

    fn general_page(&mut self, ui: &mut Ui) {
        section(ui, tr!("Interface", "Интерфейс"), |ui| {
            row(
                ui,
                tr!("Language", "Язык"),
                Some(tr!("\"As in Windows\" follows the language of Windows.", "«Как в Windows» следует языку Windows.")),
                CHOICE_WIDTH,
                |ui| {
                    let mut choice = self.lang;
                    egui::ComboBox::from_id_salt("settings_language").selected_text(choice.label()).width(CHOICE_WIDTH - 10.0).show_ui(
                        ui,
                        |ui| {
                            for c in LangChoice::ALL {
                                ui.selectable_value(&mut choice, c, c.label());
                            }
                        },
                    );
                    if choice != self.lang {
                        self.lang = choice;
                        crate::i18n::set_lang(choice.resolve());
                    }
                },
            );
        });
        section(ui, tr!("Behaviour", "Поведение"), |ui| {
            row(
                ui,
                tr!("Esc closes qview", "Esc закрывает программу"),
                Some(tr!(
                    "In the viewer, instead of opening the gallery. Esc still stops a slideshow, leaves full screen and cancels cropping first, and in the gallery always closes.",
                    "В режиме просмотра, вместо перехода в галерею. Esc по-прежнему сначала останавливает слайд-шоу, выходит из полного экрана и отменяет обрезку, а в галерее всегда закрывает программу."
                )),
                SWITCH_WIDTH,
                |ui| switch(ui, &mut self.esc_closes),
            );
            divider(ui);
            row(
                ui,
                tr!("Confirm deletion", "Подтверждать удаление"),
                Some(tr!(
                    "Files go to the Recycle Bin after a question. Off, they go at once, with a notice naming them; folders are always asked about.",
                    "Файлы отправляются в корзину после вопроса. Если выключено — сразу, с сообщением, что удалено; о папках вопрос задаётся всегда."
                )),
                SWITCH_WIDTH,
                |ui| switch(ui, &mut self.confirm_deletion),
            );
        });
    }

    fn viewing_page(&mut self, ui: &mut Ui) {
        section(ui, tr!("Image", "Изображение"), |ui| {
            row(
                ui,
                tr!("Reduce in linear light", "Уменьшать в линейном свете"),
                Some(tr!(
                    "Reduced images keep their light: fine bright detail, such as leaves against a dark crown, does not darken. Off, the stored values are averaged, as most viewers do. A change decodes the open images again.",
                    "Уменьшенные изображения сохраняют свет: мелкие светлые детали, например листья на фоне тёмной кроны, не темнеют. Если выключено — усредняются хранимые значения, как в большинстве просмотрщиков. При смене открытые изображения декодируются заново."
                )),
                SWITCH_WIDTH,
                |ui| {
                    let mut on = self.linear_mips;
                    if switch(ui, &mut on).changed() {
                        self.clicked.push(Cmd::LinearMips);
                    }
                },
            );
        });
        section(ui, tr!("Slideshow", "Слайд-шоу"), |ui| {
            row(
                ui,
                tr!("Interval", "Интервал"),
                Some(tr!(
                    "How long each image stays. A slow file is shown in full before its time starts.",
                    "Сколько показывается каждое изображение. Медленный файл сначала показывается целиком, и только потом начинается его время."
                )),
                CHOICE_WIDTH,
                |ui| {
                    let mut seconds = self.slideshow_seconds;
                    let drag = egui::DragValue::new(&mut seconds).range(1..=3600).speed(0.2).suffix(tr!(" s", " с"));
                    if ui.add(drag).changed() {
                        self.clicked.push(Cmd::SlideshowInterval(seconds));
                    }
                },
            );
            divider(ui);
            row(
                ui,
                tr!("Loop", "По кругу"),
                Some(tr!(
                    "After the last image the slideshow starts over; off, it stops and leaves full screen.",
                    "После последнего изображения слайд-шоу начинается заново; если выключено — останавливается и выходит из полного экрана."
                )),
                SWITCH_WIDTH,
                |ui| switch(ui, &mut self.slideshow_loop),
            );
        });
        note(ui, tr!("Shift+F starts a slideshow in full screen; Space pauses it.", "Shift+F запускает слайд-шоу на полном экране; пробел приостанавливает его."));
    }

    fn gallery_page(&mut self, ui: &mut Ui) {
        use crate::thumbcache;
        section(ui, tr!("Thumbnail cache", "Кэш миниатюр"), |ui| {
            row(
                ui,
                tr!("Keep the thumbnails qview makes", "Хранить миниатюры, сделанные qview"),
                Some(tr!(
                    "For what Windows has no thumbnails of: images in archives, SVG, QOI, TGA, HEIC and AVIF without Windows' extensions. The next listing of the folder takes them from the disk.",
                    "Для того, чего нет в кэше Windows: изображения в архивах, SVG, QOI, TGA, HEIC и AVIF без расширений Windows. При следующем показе папки они берутся с диска."
                )),
                SWITCH_WIDTH,
                |ui| {
                    let mut on = self.thumb_cache;
                    if switch(ui, &mut on).changed() {
                        self.clicked.push(Cmd::ThumbCache);
                    }
                },
            );
            divider(ui);
            thumbcache::measure();
            let used = thumbcache::total();
            let limit = (self.thumb_cache_mb as u64) << 20;
            let text = match used {
                Some(u) => tr!(
                    format!("{} of {} MB", thumbcache::megabytes(u), self.thumb_cache_mb),
                    format!("{} из {} МБ", thumbcache::megabytes(u), self.thumb_cache_mb)
                ),
                None => tr!("Counting…", "Подсчёт…").into(),
            };
            let place = thumbcache::dir().map(|d| d.display().to_string());
            let clear = row(ui, tr!("Used", "Занято"), place.as_deref(), CHOICE_WIDTH + 90.0, |ui| {
                let clear = ui.add_enabled(used.is_some_and(|u| u > 0), egui::Button::new(tr!("Clear", "Очистить"))).clicked();
                let bar = egui::ProgressBar::new(used.map_or(0.0, |u| u as f32 / limit as f32)).text(text).desired_width(CHOICE_WIDTH - 10.0);
                ui.add(bar);
                clear
            });
            if clear {
                self.clicked.push(Cmd::ClearThumbCache);
            }
            divider(ui);
            row(
                ui,
                tr!("Limit", "Предел"),
                Some(tr!(
                    "Past it, the thumbnails used least recently are removed.",
                    "Сверх него удаляются миниатюры, которые давно не показывались."
                )),
                CHOICE_WIDTH + 60.0,
                |ui| {
                    let slider = egui::Slider::new(&mut self.thumb_cache_mb, thumbcache::LIMIT_RANGE_MB).logarithmic(true).suffix(tr!(" MB", " МБ"));
                    if ui.add(slider).changed() {
                        thumbcache::set_limit(self.thumb_cache_mb);
                    }
                },
            );
        });
        note(
            ui,
            tr!(
                "Windows keeps the thumbnails of the other images in its own cache. The cells' size, proportions and badges are chosen above the grid and in its context menu.",
                "Миниатюры остальных изображений Windows хранит в своём кэше. Размер, пропорции ячеек и значки выбираются над сеткой и в её контекстном меню."
            ),
        );
    }

    fn editing_page(&mut self, ui: &mut Ui) {
        section(ui, tr!("Saving", "Сохранение"), |ui| {
            row(
                ui,
                tr!("JPEG quality", "Качество JPEG"),
                Some(tr!(
                    "Of a JPEG saved anew: cropped, marked, converted, made smaller. One only turned or flipped keeps its pixels as they are. Save With Options… changes it too.",
                    "Для JPEG, который кодируется заново: обрезанного, с пометками, сконвертированного, уменьшенного. Только повёрнутый или отражённый сохраняет пиксели как есть. «Сохранить с параметрами…» тоже меняет его."
                )),
                CHOICE_WIDTH + 60.0,
                |ui| {
                    ui.add(egui::Slider::new(&mut self.save_quality, 1..=100));
                },
            );
        });
        section(ui, tr!("Editor", "Редактор"), |ui| {
            let windows = tr!("Windows' Edit command", "Команда Windows «Изменить»");
            let current = self.editor.as_ref().map_or_else(|| windows.to_owned(), |e| e.name.clone());
            let choices = self.editors_for(".jpg");
            let mut picked: Option<Option<Editor>> = None;
            let other = row(
                ui,
                tr!("Open in editor (Ctrl+E)", "Открыть в редакторе (Ctrl+E)"),
                Some(tr!(
                    "The programs Windows offers for JPEG images; Edit With in the File menu picks one for any type and keeps it.",
                    "Программы, которые Windows предлагает для JPEG; «Редактировать в» в меню «Файл» выбирает программу для любого типа и запоминает её."
                )),
                CHOICE_WIDTH + 90.0,
                |ui| {
                    let other = ui.button(tr!("Other…", "Другая…")).on_hover_text(tr!("Choose a program file", "Выбрать файл программы")).clicked();
                    egui::ComboBox::from_id_salt("settings_editor").selected_text(current).width(CHOICE_WIDTH - 10.0).truncate().show_ui(ui, |ui| {
                        if ui.selectable_label(self.editor.is_none(), windows).clicked() {
                            picked = Some(None);
                        }
                        for editor in &choices {
                            let on = self.editor.as_ref().is_some_and(|e| e.id.eq_ignore_ascii_case(&editor.id));
                            if ui.selectable_label(on, &editor.name).clicked() {
                                picked = Some(Some(editor.clone()));
                            }
                        }
                    });
                    other
                },
            );
            if let Some(editor) = picked {
                self.editor = editor;
            }
            if other {
                self.clicked.push(Cmd::ChooseEditor);
            }
        });
    }

    /// Put the settings of this window back to their defaults (the keys,
    /// once they can be changed, too); what has to be done besides goes
    /// through `clicked`.
    fn reset_settings(&mut self) {
        if self.lang != LangChoice::System {
            self.lang = LangChoice::System;
            crate::i18n::set_lang(LangChoice::System.resolve());
        }
        self.esc_closes = false;
        self.confirm_deletion = true;
        if !self.linear_mips {
            self.clicked.push(Cmd::LinearMips);
        }
        self.clicked.push(Cmd::SlideshowInterval(crate::app::SLIDESHOW_SECONDS));
        self.slideshow_loop = true;
        if !self.thumb_cache {
            self.clicked.push(Cmd::ThumbCache);
        }
        self.thumb_cache_mb = crate::thumbcache::DEFAULT_LIMIT_MB;
        crate::thumbcache::set_limit(self.thumb_cache_mb);
        self.save_quality = crate::edit::JPEG_QUALITY;
        self.editor = None;
        self.updates.enabled = false;
    }
}

/// The key bindings as the Keyboard shortcuts page lists them, in sections.
fn shortcuts(esc_closes: bool) -> Vec<(&'static str, Vec<(&'static str, &'static str)>)> {
    vec![
        (
            tr!("Browsing", "Просмотр"),
            vec![
                ("→  Page Down  Space  Ctrl+→", tr!("Next image", "Следующее изображение")),
                ("←  Page Up  Backspace  Ctrl+←", tr!("Previous image", "Предыдущее изображение")),
                (tr!("Wheel", "Колесо мыши"), tr!("Previous / next image", "Предыдущее / следующее")),
                ("Home  End", tr!("First / last image", "Первое / последнее")),
                (tr!("G  Enter  Double click", "G  Enter  Двойной щелчок"), tr!("Open the gallery", "Открыть галерею")),
            ],
        ),
        (
            tr!("Zoom", "Масштаб"),
            vec![
                ("+  =  -", tr!("Zoom in / out", "Увеличить / уменьшить")),
                (tr!("Ctrl+Wheel", "Ctrl+колесо"), tr!("Zoom at the pointer", "Масштаб у курсора")),
                ("1  Num /", tr!("Actual size (100%)", "Реальный размер (100%)")),
                ("2  Num *", tr!("Fit image to window", "Вписать в окно")),
                ("3", tr!("Fill the window (enlarge too)", "Заполнить окно (и с увеличением)")),
                ("4", tr!("Fill the entire window (crops)", "Заполнить окно целиком (с обрезкой)")),
                ("L", tr!("Keep zoom and position for the next images", "Сохранять масштаб и положение для следующих")),
                (
                    "N",
                    tr!(
                        "The navigator over a zoomed image: where the window is on it; a click or a drag moves there",
                        "Навигатор над увеличенным изображением: где на нём окно; щелчок или перетаскивание переходит туда"
                    ),
                ),
                (tr!("←  →  ↑  ↓  Drag", "←  →  ↑  ↓  Перетаскивание"), tr!("Scroll a zoomed image", "Прокрутка увеличенного изображения")),
            ],
        ),
        (
            tr!("Rotating and cropping", "Поворот и обрезка"),
            vec![
                (
                    "[  ]  Ctrl+Alt+←  Ctrl+Alt+→",
                    tr!("Rotate left / right (the file changes on saving)", "Повернуть влево / вправо (файл меняется при сохранении)"),
                ),
                ("H  V", tr!("Flip horizontally / vertically", "Отразить по горизонтали / по вертикали")),
                ("C", tr!("Crop: drag the frame, its edges or corners", "Обрезка: перетаскивайте рамку, её края или углы")),
                ("Enter  Esc", tr!("While cropping: save / cancel", "При обрезке: сохранить / отменить")),
                ("Ctrl+S", tr!("Save the turned, flipped or cropped image", "Сохранить повёрнутое, отражённое или обрезанное")),
                ("Ctrl+Shift+S", tr!("Save as another file or format", "Сохранить в другой файл или формат")),
                (
                    "Ctrl+Alt+S",
                    tr!("Save as another file, smaller or at another JPEG quality", "Сохранить в другой файл, уменьшив или с другим качеством JPEG"),
                ),
                ("Ctrl+E", tr!("Open in the editor chosen last", "Открыть в последнем выбранном редакторе")),
            ],
        ),
        (
            tr!("Marks", "Пометки"),
            vec![
                (
                    "A",
                    tr!(
                        "Mark up the image: frames, lines, arrows, drawing, pixelation, text",
                        "Пометки на изображении: рамки, линии, стрелки, рисование, пикселизация, текст"
                    ),
                ),
                (
                    "D  L  A  R  E  P  T",
                    tr!("Pen / line / arrow / frame / ellipse / pixelate / text", "Карандаш / линия / стрелка / рамка / овал / пикселизация / текст"),
                ),
                ("1 – 6", tr!("Colour (any one from the picker in the bar)", "Цвет (любой — пикером на панели)")),
                (
                    "[  ]",
                    tr!("Smaller / larger: line, text or blocks (or the slider in the bar)", "Меньше / больше: линия, текст или блоки (или ползунок на панели)"),
                ),
                ("Shift", tr!("While drawing: a square, a circle, a line at 45°", "При рисовании: квадрат, круг, линия под 45°")),
                (
                    "Delete  Ctrl+Z",
                    tr!("Delete the chosen mark / undo the last change", "Удалить выбранную пометку / отменить последнее изменение"),
                ),
                ("O", tr!("The list of the marks beside the image", "Список пометок рядом с изображением")),
                ("Enter  Esc", tr!("Save / cancel (twice when there are marks)", "Сохранить / отменить (дважды, если есть пометки)")),
            ],
        ),
        (
            tr!("Animation", "Анимация"),
            vec![
                ("P", tr!("Pause / play", "Приостановить / продолжить")),
                (",  .", tr!("Previous / next frame", "Предыдущий / следующий кадр")),
            ],
        ),
        (
            tr!("Gallery", "Галерея"),
            vec![
                (tr!("Click  arrows  Page Up/Down  Home  End", "Щелчок  стрелки  Page Up/Down  Home  End"), tr!("Select an image", "Выбрать изображение")),
                (tr!("G  Enter  Double click", "G  Enter  Двойной щелчок"), tr!("Show the selected image", "Показать выбранное изображение")),
                ("F", tr!("Show the selected image in full screen", "Показать выбранное на полном экране")),
                (
                    tr!("Ctrl+click  Shift+click  Drag", "Ctrl+щелчок  Shift+щелчок  Перетаскивание"),
                    tr!("Choose several images", "Выбрать несколько изображений"),
                ),
                (
                    tr!("Shift+arrows/Page Up/Page Down/Home/End  Ctrl+A  Esc", "Shift+стрелки/Page Up/Page Down/Home/End  Ctrl+A  Esc"),
                    tr!("Choose on the way / all / none", "Выбрать по пути / все / снять выбор"),
                ),
                (tr!("+  -  Ctrl+Wheel", "+  -  Ctrl+колесо"), tr!("Thumbnail size", "Размер миниатюр")),
                (
                    tr!("Alt+←  Backspace  Alt+→  Mouse side buttons", "Alt+←  Backspace  Alt+→  Боковые кнопки мыши"),
                    tr!("Previous / next folder", "Предыдущая / следующая папка"),
                ),
                ("Alt+↑", tr!("Folder above", "Папка уровнем выше")),
                (tr!("Enter  Double click", "Enter  Двойной щелчок"), tr!("On a folder's cell: open the folder", "На ячейке папки: открыть папку")),
                (
                    "/  Ctrl+F  Esc",
                    tr!("Filter the images by name (*.png and the like too) / clear", "Фильтр изображений по имени (и маски вида *.png) / очистить"),
                ),
                ("Ctrl+Shift+F", tr!("Full screen for the gallery (with the bars)", "Галерея на полном экране (с панелями)")),
            ],
        ),
        (
            tr!("Files", "Файлы"),
            vec![
                ("S", tr!("Add to / remove from the favorites", "Добавить в избранное / убрать из него")),
                ("Delete", tr!("Move to the Recycle Bin", "Переместить в корзину")),
                ("F2", tr!("Rename the file", "Переименовать файл")),
                ("Alt+1 … Alt+9", tr!("Move the file into the pinned folder with that key", "Переместить файл в закреплённую папку с этой клавишей")),
                ("Shift+Alt+1 … 9", tr!("Copy it into that folder", "Копировать файл в эту папку")),
                ("Alt+N", tr!("Move the file into a new folder", "Переместить файл в новую папку")),
                ("Shift+Alt+N", tr!("Copy it into a new folder", "Копировать файл в новую папку")),
                ("Ctrl+Shift+N", tr!("Make a folder in the folder shown (gallery)", "Создать папку в показанной папке (галерея)")),
                ("Ctrl+Z", tr!("Undo the last rename, move, copy or save", "Отменить последнее переименование, перемещение, копирование или сохранение")),
                ("Ctrl+C", tr!("Copy the file", "Копировать файл")),
                ("Ctrl+Shift+C", tr!("Copy the image as shown", "Копировать картинку, как она показана")),
                ("Ctrl+V  Shift+Insert", tr!("Open the clipboard's image, file or path", "Открыть изображение, файл или путь из буфера обмена")),
                ("Ctrl+P", tr!("Print the image as shown, or those chosen", "Печать изображения, как оно показано, или выбранных")),
                (
                    "Ctrl+Shift+P",
                    tr!("Save the images listed, or those chosen, as one PDF", "Сохранить показанные или выбранные изображения в один PDF"),
                ),
                ("Ctrl+O", tr!("Open a file", "Открыть файл")),
                (
                    "F5",
                    tr!("Reload the image and the folder; in the gallery, the folder tree too", "Перечитать изображение и папку; в галерее и дерево папок"),
                ),
            ],
        ),
        (
            tr!("Window", "Окно"),
            vec![
                (tr!("F  Ctrl+Shift+F  Middle click", "F  Ctrl+Shift+F  Средняя кнопка"), tr!("Full screen", "Полный экран")),
                ("Shift+F", tr!("Slideshow in full screen: start / stop", "Слайд-шоу на полном экране: начать / остановить")),
                ("Space  Esc", tr!("In a slideshow: pause / stop", "В слайд-шоу: пауза / стоп")),
                ("M  T  B", tr!("Show or hide the menu bar / toolbar / status bar", "Строка меню / панель инструментов / строка состояния")),
                ("I", tr!("Show or hide the information panel (EXIF)", "Панель сведений (EXIF)")),
                ("Ctrl+,", tr!("Settings", "Настройки")),
                ("K", tr!("This list", "Этот список")),
                ("F1", tr!("About the program", "О программе")),
                (
                    "Esc",
                    if esc_closes {
                        tr!("Leave full screen; then close", "Выйти из полного экрана; затем закрыть")
                    } else {
                        tr!("Leave full screen; then the gallery, from it close", "Выйти из полного экрана; затем галерея, из неё закрыть")
                    },
                ),
                ("Ctrl+W  Alt+F4", tr!("Close", "Закрыть")),
            ],
        ),
    ]
}

/// The keys, a card a section: what is done on the left, the keys on the
/// right.
fn keys_page(ui: &mut Ui, esc_closes: bool) {
    for (title, keys) in shortcuts(esc_closes) {
        section(ui, title, |ui| {
            for (i, (keys, action)) in keys.into_iter().enumerate() {
                if i > 0 {
                    divider(ui);
                }
                row(ui, action, None, 260.0, |ui| {
                    ui.label(RichText::new(keys).monospace().color(TEXT_BRIGHT));
                });
            }
        });
    }
}

/// The update check.
fn updates_page(ui: &mut Ui, updates: &mut crate::update::Updates) {
    use crate::update::Status;
    section(ui, tr!("Update check", "Проверка обновлений"), |ui| {
        let enabled = row(ui, tr!("Check at start-up", "Проверять при запуске"), Some(tr!("Once a day.", "Раз в сутки.")), SWITCH_WIDTH, |ui| {
            switch(ui, &mut updates.enabled)
        });
        if enabled.changed() && updates.enabled {
            updates.start_if_due(ui.ctx());
        }
        divider(ui);
        let installed = tr!(format!("Installed version: {}", crate::VERSION), format!("Установленная версия: {}", crate::VERSION));
        let checking = updates.status == Status::Checking;
        let check = row(ui, &installed, None, 160.0, |ui| ui.add_enabled(!checking, egui::Button::new(tr!("Check now", "Проверить сейчас"))).clicked());
        if check {
            updates.start(ui.ctx());
        }
        if updates.status != Status::Unknown {
            ui.add_space(2.0);
            update_status(ui, updates);
            ui.add_space(8.0);
        }
        if let Some(date) = check_date(updates.last_check) {
            ui.weak(tr!(format!("Last checked: {date}"), format!("Последняя проверка: {date}")));
            ui.add_space(8.0);
        }
    });
    section(ui, tr!("Privacy", "Конфиденциальность"), |ui| {
        ui.add_space(8.0);
        ui.label(
            RichText::new(tr!(
                "Only api.github.com is asked, with the program's version in the request; nothing is downloaded until an update is installed. A newer version shows a button at the toolbar's right end; its menu installs it or opens its release page.",
                "Запрос уходит только к api.github.com и содержит лишь версию программы; ничего не скачивается, пока не выбрана установка обновления. О новой версии сообщает кнопка в правом конце панели инструментов; её меню устанавливает её или открывает страницу выпуска."
            ))
            .color(super::TEXT_WEAK),
        );
        ui.add_space(8.0);
    });
}

/// When updates were last checked for, as the user reads dates; none
/// before the first check, and for a time past what Windows can hold.
fn check_date(unix_seconds: u64) -> Option<String> {
    /// Seconds from 1601, FILETIME's start, to 1970.
    const UNIX_START: u64 = 11_644_473_600;
    if unix_seconds == 0 {
        return None;
    }
    let ticks = unix_seconds.checked_add(UNIX_START)?.checked_mul(10_000_000)?;
    crate::win::local_date_time(ticks)
}

/// The outcome of the last check, if any.
fn update_status(ui: &mut Ui, updates: &mut crate::update::Updates) {
    use crate::update::{Status, release_url, version_of};
    match &updates.status {
        Status::Unknown => {}
        Status::Checking => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new());
                ui.weak(tr!("Checking…", "Проверка…"));
            });
        }
        Status::UpToDate => {
            ui.weak(tr!("This is the latest version", "Установлена последняя версия"));
        }
        Status::Newer(release) => {
            let version = version_of(&release.tag).to_owned();
            let url = release_url(&release.tag);
            if ui
                .link(tr!(format!("Version {version} is available"), format!("Доступна версия {version}")))
                .on_hover_text(url.as_str())
                .clicked()
                && !crate::win::shell_open(&url)
            {
                log::warn!("could not open {url}");
            }
            super::update_actions(ui, updates, &version);
        }
        Status::Failed(e) => {
            ui.weak(tr!("Could not check for updates", "Не удалось проверить обновления")).on_hover_text(e);
        }
    }
}

/// An on/off switch, in the accent colour while on.
pub(super) fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let size = vec2(40.0, 20.0);
    let (rect, mut response) = ui.allocate_exact_size(size, Sense::click());
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, ui.is_enabled(), *on, ""));
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool(response.id, *on);
        let hovered = response.hovered();
        let radius = rect.height() / 2.0;
        let painter = ui.painter();
        let track = if *on {
            if hovered { super::ACCENT.gamma_multiply(1.15) } else { super::ACCENT }
        } else {
            TRACK
        };
        painter.rect_filled(rect, radius, track);
        let knob = if *on || hovered { TEXT_BRIGHT } else { super::TEXT_WEAK };
        let x = egui::lerp(rect.left() + radius..=rect.right() - radius, t);
        painter.circle_filled(pos2(x, rect.center().y), radius - 4.0 + t, knob);
    }
    response
}

/// A modal's content size: `wanted`, or less in a window too small for
/// it, leaving `margin` points free around it, so its cross stays on the
/// screen.
fn modal_size(ctx: &egui::Context, wanted: egui::Vec2, margin: f32) -> egui::Vec2 {
    let room = ctx.content_rect().size() - vec2(2.0 * margin, 2.0 * margin);
    wanted.min(room).max(vec2(200.0, 160.0))
}

/// Rounder buttons in the window.
fn round_widgets(ui: &mut Ui) {
    let w = &mut ui.style_mut().visuals.widgets;
    for v in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
        v.corner_radius = CornerRadius::same(5);
    }
    ui.spacing_mut().button_padding = vec2(10.0, 4.0);
}

/// A part of the window in `rect`, laid out from the top.
fn child(ui: &mut Ui, rect: Rect) -> Ui {
    ui.new_child(egui::UiBuilder::new().max_rect(rect).layout(Layout::top_down(Align::Min)))
}

/// A titled group: the title over a card, a lighter rounded ground
/// without a frame.
pub(super) fn section(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui)) {
    ui.add_space(16.0);
    ui.label(RichText::new(title).strong().color(TEXT_BRIGHT));
    ui.add_space(4.0);
    egui::Frame::new().fill(CARD_BG).corner_radius(8.0).inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// A remark under a card.
pub(super) fn note(ui: &mut Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).size(12.5).color(super::TEXT_WEAK));
}

/// A line between the rows of a card.
pub(super) fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0, LINE));
}

/// A row of a card: the name with an optional hint under it on the left,
/// what `control` adds right-aligned in `control_width` points on the
/// right, centred vertically; in a narrow window, under the text.
pub(super) fn row<R>(ui: &mut Ui, title: &str, hint: Option<&str>, control_width: f32, control: impl FnOnce(&mut Ui) -> R) -> R {
    const PAD: f32 = 8.0;
    /// Less room for the text than this puts the control under it.
    const MIN_TEXT: f32 = 160.0;
    let width = ui.available_width();
    let beside = width - control_width - 24.0 >= MIN_TEXT;
    let text_width = if beside { width - control_width - 24.0 } else { width };
    let title = ui.painter().layout(title.to_owned(), FontId::proportional(14.0), super::TEXT, text_width);
    let hint = hint.map(|h| ui.painter().layout(h.to_owned(), FontId::proportional(12.5), super::TEXT_WEAK, text_width));
    let text_height = title.size().y + hint.as_ref().map_or(0.0, |h| 2.0 + h.size().y);
    let control_height = ui.spacing().interact_size.y;
    let height = if beside { text_height.max(control_height) } else { text_height + PAD + control_height } + 2.0 * PAD;
    let (rect, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let mut y = if beside { rect.center().y - text_height / 2.0 } else { rect.top() + PAD };
    let title_height = title.size().y;
    ui.painter().galley(pos2(rect.left(), y), title, super::TEXT);
    y += title_height + 2.0;
    if let Some(hint) = hint {
        ui.painter().galley(pos2(rect.left(), y), hint, super::TEXT_WEAK);
    }
    let control_rect = if beside {
        Rect::from_min_max(pos2(rect.right() - control_width, rect.top()), rect.max)
    } else {
        Rect::from_min_max(pos2(rect.left(), rect.bottom() - PAD - control_height), pos2(rect.right(), rect.bottom() - PAD))
    };
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(control_rect).layout(Layout::right_to_left(Align::Center)));
    control(&mut ui)
}
