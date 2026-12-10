//! The settings window (Ctrl+, or File → Settings…), in the look of
//! MetalMPV's: one surface without inner frames, the categories in a darker
//! column on the left with Reset and Close under them, the page of the
//! chosen category on the right in cards of rows (the name and a hint on
//! the left, the control on the right). It holds what is chosen once and
//! left (the language, the theme, Esc, the deletion's question, the thumbnail cache,
//! the editor, the file types, the keys, the update check); what is
//! switched while viewing stays in the menus.

use egui::{Align, Align2, Color32, CornerRadius, FontId, Layout, Margin, Rect, Response, RichText, Sense, Stroke, Ui, pos2, vec2};

use crate::app::App;
use crate::editors::Editor;
use crate::i18n::LangChoice;
use crate::input::Cmd;
use crate::keymap::{self, Action, Chord, Group, Keymap};

use super::theme::Theme;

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
const SIDEBAR_BG: super::Shade = super::Shade(0x24);
/// A card's ground, lighter than the window's.
pub(super) const CARD_BG: super::Shade = super::Shade(0x35);
/// Lines between the rows of a card.
const LINE: super::Shade = super::Shade(0x42);
/// A switch's track while off.
const TRACK: super::Shade = super::Shade(0x55);
/// A key's ground on the Keyboard shortcuts page, and under the pointer.
const KEY_BG: super::Shade = super::Shade(0x48);
const KEY_HOVER: super::Shade = super::Shade(0x58);
/// A message about the keys that may not have been meant.
const KEY_NOTE: Color32 = Color32::from_rgb(0xf2, 0xc0, 0x3c);
/// The width of the keys of a row, at least.
const KEYS_WIDTH: f32 = 300.0;
/// The height of a key.
const KEY_HEIGHT: f32 = 24.0;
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
                "The language, the theme, what Esc does and whether deleting asks first. The zoom, the filtering, the background and the panels are switched in the View menu.",
                "Язык, тема, действие Esc и вопрос перед удалением. Масштаб, фильтрация, фон и панели переключаются в меню «Вид»."
            ),
            Page::Viewing => tr!(
                "The colours of images with a profile, how reduced images are averaged; the slideshow.",
                "Цвета изображений с профилем, усреднение уменьшенных изображений; слайд-шоу."
            ),
            Page::Gallery => tr!(
                "The thumbnails qview makes itself, kept on disk.",
                "Миниатюры, которые qview делает сам и хранит на диске."
            ),
            Page::Editing => tr!(
                "The JPEG quality of saving and the program Open in Editor opens images in.",
                "Качество JPEG при сохранении и программа, в которой изображения открывает «Открыть в редакторе»."
            ),
            Page::Files => tr!("Registering qview with Windows for image files.", "Регистрация qview в Windows для файлов изображений."),
            Page::Keys => tr!("The keys of qview and what they do.", "Клавиши qview и что они делают."),
            Page::Updates => tr!("Asking GitHub whether a newer version is out.", "Проверка выхода новой версии на GitHub."),
        }
    }
}

/// The Keyboard shortcuts page's state, kept while the window is closed.
#[derive(Default)]
pub struct KeyPage {
    /// A key being chosen: the action, and which of its keys it replaces
    /// (`None`: one more).
    capture: Option<(Action, Option<usize>)>,
    /// The press that gave the choice up: its click must not start it
    /// again, nor close the window.
    gave_up: Option<(Action, Option<usize>)>,
    /// What the last change did that may not have been meant (a key taken
    /// from another action, an action's own keys reset) with the keys
    /// before, for Undo; or why a key was refused, with nothing to undo.
    note: Option<(String, Option<Keymap>)>,
    /// What the page shows: actions whose name or keys have it.
    filter: String,
}

impl App {
    /// The settings window; true when closed.
    pub(super) fn settings_window(&mut self, ctx: &egui::Context, fresh: bool) -> bool {
        if self.settings_page != Page::Keys {
            self.key_page.capture = None;
        }
        self.capture_key(ctx);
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
                    self.reset_settings(ctx);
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
                            Page::Keys => self.keys_page(ui),
                            Page::Updates => updates_page(ui, &mut self.updates),
                        }
                    });
                });
            });
        // A click that gave up waiting for a key (on the backdrop too) does
        // not close the window.
        let closed = close || (!fresh && self.key_page.gave_up.is_none() && modal.should_close());
        if closed {
            self.key_page.capture = None;
            self.key_page.note = None;
        }
        if !ctx.input(|i| i.pointer.any_down()) {
            self.key_page.gave_up = None;
        }
        closed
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
            ui.painter().rect_filled(bar, 1.5, super::accent());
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
            divider(ui);
            row(
                ui,
                tr!("Theme", "Тема"),
                Some(tr!(
                    "The tint of the bars, the panels, the gallery and the windows, and the accent colour of the switches and of chosen images. The image's background stays as chosen in the View menu.",
                    "Оттенок панелей, галереи и окон и акцентный цвет переключателей и выбранных изображений. Фон под изображением остаётся тем, что выбран в меню «Вид»."
                )),
                CHOICE_WIDTH,
                |ui| {
                    if let Some(theme) = themes(ui, self.theme) {
                        self.theme = theme;
                        super::theme::set(ui.ctx(), theme);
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
            use crate::colour::Mode;
            let label = |mode: Mode| match mode {
                Mode::Off => tr!("Off", "Выключено"),
                Mode::Srgb => tr!("To sRGB", "В sRGB"),
                Mode::Monitor => tr!("To the monitor's profile", "В профиль монитора"),
            };
            let hint = tr!(
                "Photos with a colour profile (a phone's Display P3, a camera's Adobe RGB) are shown in their colours, not oversaturated or faded. To sRGB converts only them; to the monitor's profile converts every image to the profile Windows gives the monitor, taking those without one as sRGB.",
                "Фотографии с цветовым профилем (Display P3 телефона, Adobe RGB камеры) показываются в своих цветах, без перенасыщенности или блёклости. «В sRGB» преобразует только их; «В профиль монитора» преобразует все изображения в профиль, назначенный монитору в Windows, а изображения без профиля считает sRGB."
            );
            row(ui, tr!("Colour management", "Управление цветом"), Some(hint), CHOICE_WIDTH, |ui| {
                let mut chosen = self.colour_mode;
                egui::ComboBox::from_id_salt("settings_colour").selected_text(label(chosen)).width(CHOICE_WIDTH - 10.0).show_ui(ui, |ui| {
                    for mode in Mode::ALL {
                        ui.selectable_value(&mut chosen, mode, label(mode));
                    }
                });
                if chosen != self.colour_mode {
                    self.clicked.push(Cmd::ColourMode(chosen));
                }
            });
            if self.colour_mode == Mode::Monitor {
                divider(ui);
                // What was found, not a choice: the profile of the window's
                // monitor as a value, what follows from it as the hint.
                let (name, used) = crate::colour::monitor_profile();
                let hint = match (&name, used) {
                    (Some(_), true) => tr!("Every image is converted to it.", "Все изображения преобразуются в него."),
                    (Some(_), false) => tr!(
                        "It is sRGB: only photos with another profile are converted.",
                        "Это sRGB: преобразуются только фотографии с другим профилем."
                    ),
                    (None, _) => tr!(
                        "Windows gives the monitor none, so it is taken as sRGB: only photos with another profile are converted.",
                        "Windows не назначила монитору профиль, поэтому он считается sRGB: преобразуются только фотографии с другим профилем."
                    ),
                };
                let again = row(ui, tr!("Profile of the window's monitor", "Профиль монитора окна"), Some(hint), CHOICE_WIDTH + 140.0, |ui| {
                    let again = ui
                        .button(tr!("Read again", "Прочитать снова"))
                        .on_hover_text(tr!(
                            "After another profile was chosen for the monitor in Windows",
                            "После того как монитору назначили другой профиль в Windows"
                        ))
                        .clicked();
                    // The file's name without .icm or .icc, in a field of
                    // its own.
                    let shown = match &name {
                        Some(n) => std::path::Path::new(n).file_stem().map_or_else(|| n.clone(), |s| s.to_string_lossy().into_owned()),
                        None => tr!("None", "Нет").to_owned(),
                    };
                    let field = egui::Frame::new()
                        .fill(ui.visuals().extreme_bg_color)
                        .corner_radius(4.0)
                        .inner_margin(vec2(8.0, 4.0))
                        .show(ui, |ui| {
                            ui.set_max_width(CHOICE_WIDTH - 16.0);
                            ui.add(egui::Label::new(RichText::new(shown).size(14.0).color(super::TEXT)).truncate());
                        });
                    if let Some(n) = &name {
                        field.response.on_hover_text(n);
                    }
                    again
                });
                if again {
                    self.clicked.push(Cmd::ColourMode(Mode::Monitor));
                }
            }
            divider(ui);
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
        note(
            ui,
            tr!(
                "View → Slideshow starts it in full screen; the keys are on the Keyboard shortcuts page.",
                "«Вид → Слайд-шоу» запускает его на полном экране; клавиши — на странице «Сочетания клавиш»."
            ),
        );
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
                &keymap::with_key(tr!("Open in editor", "Открыть в редакторе"), Cmd::Edit),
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

    /// Put the settings of this window back to their defaults, the keys
    /// too; what has to be done besides goes through `clicked`.
    fn reset_settings(&mut self, ctx: &egui::Context) {
        if self.theme != Theme::default() {
            self.theme = Theme::default();
            super::theme::set(ctx, self.theme);
        }
        if self.lang != LangChoice::System {
            self.lang = LangChoice::System;
            crate::i18n::set_lang(LangChoice::System.resolve());
        }
        self.esc_closes = false;
        self.confirm_deletion = true;
        if !self.linear_mips {
            self.clicked.push(Cmd::LinearMips);
        }
        if self.colour_mode != crate::colour::Mode::Monitor {
            self.clicked.push(Cmd::ColourMode(crate::colour::Mode::Monitor));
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
        self.keys = Keymap::default();
        keymap::publish(&self.keys);
        self.key_page.capture = None;
        self.key_page.note = None;
    }
}

impl App {
    /// The next press while a key is being chosen: a key with its
    /// modifiers, or a side button of the mouse; Esc or another click gives
    /// up. The keys pressed meanwhile reach no widget and do not close the
    /// window.
    fn capture_key(&mut self, ctx: &egui::Context) {
        let Some((action, slot)) = self.key_page.capture else { return };
        let (events, modifiers) = ctx.input(|i| (i.events.clone(), i.modifiers));
        for event in &events {
            match event {
                egui::Event::Key { key: egui::Key::Escape, pressed: true, .. } => {
                    self.key_page.capture = None;
                    break;
                }
                egui::Event::PointerButton { button, pressed: true, .. } if Chord::of_button(*button, egui::Modifiers::NONE).is_none() => {
                    self.key_page.gave_up = self.key_page.capture.take();
                    break;
                }
                _ => {}
            }
            if let Some((chord, false)) = Chord::of_event(event, modifiers) {
                self.key_page.capture = None;
                if let Some(reason) = keymap::fixed_reason(chord, action.scope()) {
                    let text = tr!(format!("{} cannot be chosen: {reason}", chord.label()), format!("{} выбрать нельзя: {reason}", chord.label()));
                    self.key_page.note = Some((text, None));
                    break;
                }
                let before = self.keys.clone();
                self.key_page.note = self.keys.assign(action, slot, chord).map(|other| (lost_keys(&[(chord, other)]), Some(before)));
                keymap::publish(&self.keys);
                break;
            }
        }
        ctx.input_mut(|i| {
            i.events.retain(|e| {
                !matches!(e, egui::Event::Key { .. } | egui::Event::Text(_) | egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_))
            });
        });
    }

    /// The keys page: every action with its keys, a card a group; a click
    /// on a key waits for the one to take its place, `+` for one more, the
    /// cross removes it, the round arrow gives the action its own keys
    /// back.
    fn keys_page(&mut self, ui: &mut Ui) {
        section(ui, tr!("Choosing keys", "Выбор клавиш"), |ui| {
            row(
                ui,
                tr!("Default keys", "Клавиши по умолчанию"),
                Some(tr!(
                    "A click on a key waits for another to take its place, + for one more; Esc gives up. A key another action of the same place had is taken from it.",
                    "Щелчок по клавише ждёт нажатия новой на её место, «+» — ещё одной; Esc — отмена. Клавиша другого действия в том же месте переходит к этому."
                )),
                150.0,
                |ui| {
                    if ui.add_enabled(!self.keys.is_default(), egui::Button::new(tr!("Reset the keys", "Сбросить клавиши"))).clicked() {
                        self.keys = Keymap::default();
                        keymap::publish(&self.keys);
                        self.key_page.capture = None;
                        self.key_page.note = None;
                    }
                },
            );
        });
        let mut undo = None;
        if let Some((what, before)) = &self.key_page.note {
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(what).size(12.5).color(KEY_NOTE));
                if let Some(before) = before
                    && ui.small_button(tr!("Undo", "Отменить")).clicked()
                {
                    undo = Some(before.clone());
                }
            });
        }
        if let Some(before) = undo {
            self.keys = before;
            keymap::publish(&self.keys);
            self.key_page.note = None;
        }
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let field = ui.add(egui::TextEdit::singleline(&mut self.key_page.filter).hint_text(tr!("Find an action or a key", "Найти действие или клавишу")).desired_width(260.0));
            // Esc clears the field first, as in the Licenses window; the
            // window closes on the next Esc.
            let escape = (field.has_focus() || field.lost_focus()) && ui.input(|i| i.key_pressed(egui::Key::Escape));
            if escape && !self.key_page.filter.is_empty() {
                ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                self.key_page.filter.clear();
                field.surrender_focus();
            }
            if !self.key_page.filter.is_empty() && ui.small_button("×").clicked() {
                self.key_page.filter.clear();
            }
        });
        let filter = self.key_page.filter.trim().to_lowercase();
        let shown: Vec<Action> = Action::ALL
            .iter()
            .copied()
            .filter(|&action| {
                filter.is_empty()
                    || action.name().to_lowercase().contains(&filter)
                    || self.keys.chords(action).iter().any(|c| c.label().to_lowercase().contains(&filter))
            })
            .collect();
        let mut any = false;
        for group in Group::ALL {
            let actions: Vec<Action> = shown.iter().copied().filter(|a| a.group() == group).collect();
            if actions.is_empty() {
                continue;
            }
            any = true;
            section(ui, group.title(), |ui| {
                for (i, &action) in actions.iter().enumerate() {
                    if i > 0 {
                        divider(ui);
                    }
                    // Many or long keys take more room from the name.
                    let width = self.chips_width(ui, action).clamp(KEYS_WIDTH, (ui.available_width() - 120.0).max(KEYS_WIDTH));
                    row(ui, action.name(), None, width, |ui| self.key_chips(ui, action));
                }
            });
            if let Some(text) = group.note() {
                note(ui, text);
            }
        }
        if !any {
            note(ui, tr!("Nothing found.", "Ничего не найдено."));
        }
        note(
            ui,
            tr!(
                "The wheel browses, with Ctrl it zooms; a double click opens the gallery or the image, the middle button switches full screen, numpad * fits the image. Fixed: Ctrl+V and Shift+Insert paste; Alt+1…9 and Shift+Alt+1…9 move and copy into the pinned folders; 1–6 choose the marks' colours; Shift with the arrows, Page Up/Down, Home and End chooses images in the gallery.",
                "Колесо листает, с Ctrl — масштабирует; двойной щелчок открывает галерею или изображение, средняя кнопка переключает полный экран, * на цифровом блоке вписывает изображение. Не меняются: Ctrl+V и Shift+Insert вставляют; Alt+1…9 и Shift+Alt+1…9 перемещают и копируют в закреплённые папки; 1–6 выбирают цвета пометок; Shift со стрелками, Page Up/Down, Home и End выбирает изображения в галерее."
            ),
        );
    }

    /// The width the keys of `action` take, as [`key_chip`] draws them.
    fn chips_width(&self, ui: &Ui, action: Action) -> f32 {
        const GAP: f32 = 6.0;
        let chip = |label: String, waiting: bool| {
            let text = ui.painter().layout_no_wrap(label, FontId::proportional(13.0), TEXT_BRIGHT);
            text.size().x + 18.0 + if waiting { 0.0 } else { 18.0 } + GAP
        };
        // `+` and the round arrow back.
        let mut width = 2.0 * (26.0 + GAP);
        let capture = self.key_page.capture;
        if capture == Some((action, None)) {
            width += chip(waiting(), true);
        }
        for (slot, chord) in self.keys.chords(action).iter().enumerate() {
            width += if capture == Some((action, Some(slot))) { chip(waiting(), true) } else { chip(chord.label(), false) };
        }
        width
    }

    /// The keys of `action` in a right-to-left layout: the round arrow,
    /// `+`, then the keys from the last.
    fn key_chips(&mut self, ui: &mut Ui, action: Action) {
        ui.spacing_mut().item_spacing.x = 6.0;
        let defaults: Vec<String> = action.defaults().iter().map(|c| c.label()).collect();
        let tip = if defaults.is_empty() {
            tr!("Back to the default: no key", "Вернуть по умолчанию: без клавиши").to_owned()
        } else {
            tr!(format!("Back to the default: {}", defaults.join(", ")), format!("Вернуть по умолчанию: {}", defaults.join(", ")))
        };
        let changed = !self.keys.is_default_for(action);
        let back = ui.add_enabled_ui(changed, |ui| super::icon_button(ui, super::icons::Icon::Reset, false, &tip)).inner;
        if back.clicked() {
            let before = self.keys.clone();
            let taken = self.keys.reset(action);
            self.key_page.capture = None;
            let what = if taken.is_empty() {
                tr!(format!("“{}” has its default keys again.", action.name()), format!("У «{}» снова клавиши по умолчанию.", action.name()))
            } else {
                lost_keys(&taken)
            };
            self.key_page.note = Some((what, Some(before)));
            keymap::publish(&self.keys);
        }
        let add = ui.add(egui::Button::new("+").min_size(vec2(26.0, KEY_HEIGHT))).on_hover_text(tr!("Add a key", "Добавить клавишу"));
        if add.clicked() && self.key_page.gave_up != Some((action, None)) {
            self.key_page.capture = Some((action, None));
            self.key_page.note = None;
        }
        if self.key_page.capture == Some((action, None)) {
            key_chip(ui, (action, usize::MAX), &waiting(), true);
        }
        let chords = self.keys.chords(action).to_vec();
        for (slot, chord) in chords.iter().enumerate().rev() {
            let capturing = self.key_page.capture == Some((action, Some(slot)));
            let label = if capturing { waiting() } else { chord.label() };
            match key_chip(ui, (action, slot), &label, capturing) {
                Some(Chip::Change) if self.key_page.gave_up != Some((action, Some(slot))) => {
                    self.key_page.capture = Some((action, Some(slot)));
                    self.key_page.note = None;
                }
                Some(Chip::Remove) => {
                    self.keys.remove(action, slot);
                    self.key_page.capture = None;
                    self.key_page.note = None;
                    keymap::publish(&self.keys);
                }
                _ => {}
            }
        }
    }
}

/// What a key on the keys page was clicked for.
enum Chip {
    Change,
    Remove,
}

/// The label of a key waiting for a press.
fn waiting() -> String {
    tr!("Press a key…", "Нажмите клавишу…").to_owned()
}

/// What the actions that lost their keys no longer do, a sentence each.
fn lost_keys(taken: &[(Chord, Action)]) -> String {
    taken
        .iter()
        .map(|(chord, other)| {
            tr!(format!("{} no longer does “{}”.", chord.label(), other.name()), format!("{} больше не делает «{}».", chord.label(), other.name()))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A key on a keycap ground with a cross that removes it; while it waits
/// for a press, in the accent colour without the cross.
fn key_chip(ui: &mut Ui, id: (Action, usize), label: &str, waiting: bool) -> Option<Chip> {
    const CROSS: f32 = 18.0;
    let text = ui.painter().layout_no_wrap(label.to_owned(), FontId::proportional(13.0), TEXT_BRIGHT);
    let cross_width = if waiting { 0.0 } else { CROSS };
    let size = vec2(text.size().x + 18.0 + cross_width, KEY_HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let key_rect = Rect::from_min_max(rect.min, pos2(rect.right() - cross_width, rect.bottom()));
    let id = ui.id().with(("key_chip", id));
    let key = ui.interact(key_rect, id, Sense::CLICK).on_hover_text(if waiting {
        tr!("Esc or a click gives up", "Esc или щелчок — отмена")
    } else {
        tr!("Choose another key", "Выбрать другую клавишу")
    });
    let cross = (!waiting).then(|| {
        let r = Rect::from_min_max(pos2(key_rect.right(), rect.top()), rect.max);
        ui.interact(r, id.with("remove"), Sense::CLICK).on_hover_text(tr!("Remove the key", "Убрать клавишу"))
    });
    let hovered = key.hovered() || cross.as_ref().is_some_and(Response::hovered);
    let fill = if waiting {
        super::accent()
    } else if hovered {
        KEY_HOVER.get()
    } else {
        KEY_BG.get()
    };
    let painter = ui.painter();
    painter.rect_filled(rect, 5.0, fill);
    painter.galley(pos2(rect.left() + 9.0, rect.center().y - text.size().y / 2.0), text, TEXT_BRIGHT);
    if let Some(cross) = &cross {
        let c = if cross.hovered() { TEXT_BRIGHT } else { super::TEXT_WEAK };
        let o = pos2(cross.rect.center().x - 2.0, cross.rect.center().y);
        let d = 3.5;
        let stroke = Stroke::new(1.4, c);
        painter.line_segment([o + vec2(-d, -d), o + vec2(d, d)], stroke);
        painter.line_segment([o + vec2(-d, d), o + vec2(d, -d)], stroke);
    }
    if cross.is_some_and(|c| c.clicked()) {
        Some(Chip::Remove)
    } else if key.clicked() {
        Some(Chip::Change)
    } else {
        None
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

/// The list of themes, each with a sample; the one chosen when it changes.
fn themes(ui: &mut Ui, theme: Theme) -> Option<Theme> {
    let mut chosen = None;
    egui::ComboBox::from_id_salt("settings_theme").selected_text(theme.label()).width(CHOICE_WIDTH - 10.0).show_ui(ui, |ui| {
        for t in Theme::ALL {
            let id = ui.id().with(("theme_sample", t));
            let sample = egui::Atom::custom(id, vec2(26.0, 14.0));
            let label = if t == Theme::default() {
                format!("{} {}", t.label(), tr!("(default)", "(по умолчанию)"))
            } else {
                t.label().to_owned()
            };
            let shown = egui::Button::selectable(theme == t, (sample, label)).atom_ui(ui);
            if let Some(rect) = shown.rect(id) {
                theme_sample(ui, rect, t);
            }
            if shown.response.clicked() && t != theme {
                chosen = Some(t);
            }
        }
    });
    chosen
}

/// Three stripes of a theme's grounds (the menu bar, the toolbar and the
/// gallery's grid) with a dot of its accent.
fn theme_sample(ui: &Ui, rect: Rect, theme: Theme) {
    let painter = ui.painter();
    let third = rect.height() / 3.0;
    let stripes = [super::MENU_BG, super::TOOLBAR_BG, super::gallery::GRID_BG];
    for (k, shade) in stripes.into_iter().enumerate() {
        let corners = match k {
            0 => CornerRadius { nw: 3, ne: 3, sw: 0, se: 0 },
            2 => CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 },
            _ => CornerRadius::ZERO,
        };
        let stripe = Rect::from_min_size(rect.min + vec2(0.0, third * k as f32), vec2(rect.width(), third));
        painter.rect_filled(stripe, corners, theme.shade(shade.0));
    }
    painter.rect_stroke(rect, 3.0, Stroke::new(1.0, Color32::from_white_alpha(30)), egui::StrokeKind::Inside);
    painter.circle_filled(pos2(rect.right() - 7.0, rect.center().y), 3.5, theme.accent());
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
            if hovered { super::accent().gamma_multiply(1.15) } else { super::accent() }
        } else {
            TRACK.get()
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
pub(super) fn round_widgets(ui: &mut Ui) {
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
    egui::Frame::new().fill(CARD_BG.get()).corner_radius(8.0).inner_margin(Margin::symmetric(16, 4)).show(ui, |ui| {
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
    row_steady(ui, title, hint, &[], control_width, control)
}

/// A `row` whose hint is one of several (`others` the ones not shown),
/// as tall as the tallest of them: a dialog keeps its height when another
/// choice changes the hint.
pub(super) fn row_steady<R>(
    ui: &mut Ui,
    title: &str,
    hint: Option<&str>,
    others: &[&str],
    control_width: f32,
    control: impl FnOnce(&mut Ui) -> R,
) -> R {
    const PAD: f32 = 8.0;
    /// Less room for the text than this puts the control under it.
    const MIN_TEXT: f32 = 160.0;
    let width = ui.available_width();
    let beside = width - control_width - 24.0 >= MIN_TEXT;
    let text_width = if beside { width - control_width - 24.0 } else { width };
    let title = ui.painter().layout(title.to_owned(), FontId::proportional(14.0), super::TEXT, text_width);
    let layout = |h: &str| ui.painter().layout(h.to_owned(), FontId::proportional(12.5), super::TEXT_WEAK, text_width);
    let hint = hint.map(layout);
    // The title stays where it is: a shorter hint leaves room under it.
    let hint_height = hint.as_ref().map(|h| h.size().y).into_iter().chain(others.iter().map(|h| layout(h).size().y)).reduce(f32::max);
    let text_height = title.size().y + hint_height.map_or(0.0, |h| 2.0 + h);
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
