//! The File types page of the settings (`settings.rs`), in the look of
//! MetalMPV's settings: whether qview is registered with Windows, the
//! buttons that register, open Windows' Default apps and remove the
//! registration (`assoc.rs`), then the types with their icons, extensions
//! and whether qview opens them by default.

use egui::{Ui, vec2};

use super::settings::{divider, note, row, section};
use crate::app::App;
use crate::assoc::{self, Opener, Status};
use crate::filetypes::FILE_TYPES;
use crate::i18n::Lang;

/// The side of a type's icon in points.
const ICON: f32 = 24.0;
/// The width of the registration's buttons.
const BUTTON: f32 = 170.0;
/// The extensions listed of a type; RAW has dozens.
const SHOWN_EXTENSIONS: usize = 6;

enum Action {
    Register,
    Choose,
    Unregister,
}

impl App {
    /// The File types page of the settings: the registration with Windows
    /// and which types qview opens by default.
    pub(super) fn file_types_page(&mut self, ui: &mut Ui) {
        let exe = std::env::current_exe().ok();
        // Read on every frame: cheap, and it follows choices made in
        // Windows' Settings while the page is shown.
        let status = exe.as_deref().map_or(Status::NotRegistered, assoc::status);
        let defaults = assoc::defaults(exe.as_deref());
        let icons = self.type_icons(ui.ctx());
        let ru = crate::i18n::lang() == Lang::Ru;
        let action = self.registration(ui, &status);
        types(ui, &icons, &defaults, ru);
        match action {
            Some(Action::Register) => {
                let result = exe
                    .ok_or_else(|| tr!("the path of the program is unknown", "путь к программе неизвестен").to_string())
                    .and_then(|e| assoc::register(&e));
                self.assoc_message = Some(match result {
                    Ok(()) => tr!("qview is registered.".into(), "qview зарегистрирован.".into()),
                    Err(e) => tr!(format!("Registration failed: {e}"), format!("Не удалось зарегистрировать: {e}")),
                });
            }
            Some(Action::Choose) => {
                self.assoc_message = (!assoc::open_default_apps())
                    .then(|| tr!("Cannot open Settings.".into(), "Не удалось открыть параметры.".into()));
            }
            Some(Action::Unregister) => {
                self.assoc_message = Some(match assoc::unregister() {
                    Ok(()) => tr!("The registration is removed.".into(), "Регистрация удалена.".into()),
                    Err(e) => tr!(
                        format!("Cannot remove the registration: {e}"),
                        format!("Не удалось удалить регистрацию: {e}")
                    ),
                });
            }
            None => {}
        }
    }

    /// The Registration card and the note under it: a row per action, the
    /// buttons of one width in a column; the action clicked.
    fn registration(&self, ui: &mut Ui, status: &Status) -> Option<Action> {
        let mut action = None;
        let button = |ui: &mut Ui, enabled: bool, text: &str, disabled_tip: Option<&str>| {
            let size = vec2(BUTTON, ui.spacing().interact_size.y);
            let response = ui.add_enabled_ui(enabled, |ui| ui.add_sized(size, egui::Button::new(text))).inner;
            match disabled_tip {
                Some(tip) => response.on_disabled_hover_text(tip),
                None => response,
            }
            .clicked()
        };
        section(ui, tr!("Registration", "Регистрация"), |ui| {
            let state = match status {
                Status::NotRegistered => tr!("Not registered yet.".to_string(), "Ещё не зарегистрирован.".to_string()),
                Status::Registered => tr!(
                    "Registered for the types below.".to_string(),
                    "Зарегистрирован для типов файлов ниже.".to_string()
                ),
                Status::OtherCopy(path) => tr!(
                    format!("Another copy is registered: {path}"),
                    format!("Зарегистрирована другая копия: {path}")
                ),
            };
            let register = match status {
                Status::Registered => tr!("Update", "Обновить"),
                _ => tr!("Register", "Зарегистрировать"),
            };
            if row(ui, tr!("qview in Windows", "qview в Windows"), Some(&state), BUTTON, |ui| {
                button(ui, true, register, None)
            }) {
                action = Some(Action::Register);
            }
            divider(ui);
            if row(
                ui,
                tr!("Default program", "Программа по умолчанию"),
                Some(tr!(
                    "Opens Default apps in Windows' Settings: there, under \"Set defaults by app\", qview and the types it should open are chosen.",
                    "Открывает приложения по умолчанию в параметрах Windows: там в разделе «Задать значения по умолчанию по приложению» выбираются qview и нужные типы файлов."
                )),
                BUTTON,
                |ui| {
                    button(
                        ui,
                        *status == Status::Registered,
                        tr!("Choose…", "Выбрать…"),
                        Some(tr!("Windows offers qview once it is registered.", "Windows предложит qview после регистрации.")),
                    )
                },
            ) {
                action = Some(Action::Choose);
            }
            divider(ui);
            if row(
                ui,
                tr!("Remove the registration", "Удаление регистрации"),
                Some(tr!("Everything the registration wrote is removed.", "Удаляется всё, что записала регистрация.")),
                BUTTON,
                |ui| button(ui, *status != Status::NotRegistered, tr!("Unregister", "Удалить"), None),
            ) {
                action = Some(Action::Unregister);
            }
            if let Some(message) = &self.assoc_message {
                divider(ui);
                ui.add_space(8.0);
                ui.weak(message);
                ui.add_space(8.0);
            }
        });
        note(
            ui,
            tr!(
                "Windows lets only the user choose the default program. Windows also offers qview the next time an image is opened.",
                "Программу по умолчанию Windows разрешает выбирать только пользователю. Кроме того, Windows сама предложит qview при следующем открытии изображения."
            ),
        );
        action
    }

    /// The types' icons at the pixel size of [`ICON`] points, drawn once
    /// per size.
    fn type_icons(&mut self, ctx: &egui::Context) -> Vec<egui::TextureHandle> {
        let px = (ICON * ctx.pixels_per_point()).round() as u32;
        if self.type_icons.as_ref().is_none_or(|(n, _)| *n != px) {
            let icons = FILE_TYPES
                .iter()
                .map(|t| {
                    let image = egui::ColorImage::from_rgba_unmultiplied([px as usize, px as usize], &crate::type_icon::rgba(t, px));
                    ctx.load_texture(format!("type_icon_{}_{px}", t.id), image, egui::TextureOptions::LINEAR)
                })
                .collect();
            self.type_icons = Some((px, icons));
        }
        self.type_icons.as_ref().map(|(_, i)| i.clone()).unwrap_or_default()
    }
}

/// The Types card: icon, name, extensions and whether qview opens the type
/// by default.
fn types(ui: &mut Ui, icons: &[egui::TextureHandle], defaults: &[Opener], ru: bool) {
    section(ui, tr!("Types", "Типы"), |ui| {
        ui.add_space(6.0);
        egui::Grid::new("types").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
            ui.label("");
            ui.weak(tr!("Type", "Тип"));
            ui.weak(tr!("Extensions", "Расширения"));
            ui.weak(tr!("Default", "По умолчанию"));
            ui.end_row();
            for (i, t) in FILE_TYPES.iter().enumerate() {
                if let Some(icon) = icons.get(i) {
                    ui.image((icon.id(), vec2(ICON, ICON)));
                }
                ui.label(if ru { t.name_ru } else { t.name_en });
                let all: Vec<String> = t.extensions.iter().map(|e| format!(".{e}")).collect();
                let more = all.len().saturating_sub(SHOWN_EXTENSIONS);
                if more > 0 {
                    let text = all[..SHOWN_EXTENSIONS].join(" ");
                    ui.label(tr!(format!("{text} and {more} more"), format!("{text} и ещё {more}")))
                        .on_hover_ui(|ui| {
                            ui.set_max_width(320.0);
                            ui.label(all.join(" "));
                        });
                } else {
                    ui.label(all.join(" "));
                }
                match defaults.get(i) {
                    Some(Opener::Qview) => ui.label("✔"),
                    Some(Opener::QviewElsewhere) => ui.label("✔").on_hover_text(tr!(
                        "qview opens these files, as picked in \"Open with\". Choosing qview for this type \
                         in Settings gives the files its icon and name.",
                        "Эти файлы открывает qview, выбранный через «Открыть с помощью». Если выбрать qview \
                         для этого типа в параметрах Windows, файлы получат его значок и название."
                    )),
                    _ => ui.weak("—"),
                };
                ui.end_row();
            }
        });
        ui.add_space(6.0);
    });
}
