//! The window around the image: menu bar, toolbar, status bar and dialogs,
//! all as `impl App` methods, in a dark look.

pub mod annotate;
mod assoc;
pub mod crop;
pub mod dates;
mod dialogs;
mod form;
pub mod gallery;
pub mod icons;
mod info;
pub mod licenses;
mod menu;
pub mod batch_save;
pub mod remove_metadata;
pub mod save_options;
pub mod settings;
mod status;
pub mod theme;
mod toolbar;

use egui::{Color32, Frame, Margin, TextureHandle, TextureOptions};

pub use theme::{MENU_BG, STATUS_BG, Shade, TOOLBAR_BG, accent};
pub const TEXT: Color32 = Color32::from_rgb(0xd8, 0xd8, 0xd8);
pub const TEXT_WEAK: Color32 = Color32::from_rgb(0x9a, 0x9a, 0x9a);
/// Fill of the buttons of destructive actions.
pub const DANGER: Color32 = Color32::from_rgb(200, 40, 40);
/// The star of a favourite image.
pub const STAR: Color32 = Color32::from_rgb(0xf2, 0xc0, 0x3c);

/// `response.context_menu`, as Windows' menus behave: it opens on the right
/// button's release wherever the pointer went (`input::RightClick`), and a
/// press anywhere off the menus closes it, whatever the pointer does next
/// (egui closes a menu on a click only: a press followed by a drag, such
/// as panning, left it open). A right click on the widget while its menu
/// is shown opens it anew at the pointer in the next frame: egui closes a
/// menu shown in the last frame on any click, so it would only close.
pub fn context_menu(response: &egui::Response, add: impl FnOnce(&mut egui::Ui)) -> Option<egui::InnerResponse<()>> {
    use egui::{Popup, SetOpenCommand};
    let ctx = &response.ctx;
    let menu = Popup::default_response_id(response);
    let reopen = menu.with("reopen");
    let (pressed, pos) = ctx.input(|i| (i.pointer.any_pressed(), i.pointer.interact_pos()));
    let on_menus = pos
        .and_then(|p| ctx.layer_id_at(p))
        .is_some_and(|layer| layer.order == egui::Order::Foreground);
    if pressed && !on_menus && Popup::is_id_open(ctx, menu) {
        Popup::close_id(ctx, menu);
    }
    // Asked for in the frame before, not by a widget not drawn since (a tree
    // row scrolled away), whose menu would open when it came back.
    let frame = ctx.cumulative_frame_nr();
    let mut open = ctx.data_mut(|d| d.remove_temp::<u64>(reopen)).is_some_and(|asked| asked + 2 >= frame);
    if response.secondary_clicked() {
        if ctx.read_response(menu).is_some() {
            ctx.data_mut(|d| d.insert_temp(reopen, frame));
            ctx.request_repaint();
        } else {
            open = true;
        }
    }
    // Placed at the pointer: with the pointer gone (it left the window in
    // the frame of a reopening), egui keeps the menu open without a place
    // and never shows it, while it holds the keys and the wheel.
    let open = open && ctx.input(|i| i.pointer.hover_pos()).is_some();
    let command = if open {
        Some(SetOpenCommand::Bool(true))
    } else if response.clicked() {
        Some(SetOpenCommand::Bool(false))
    } else {
        None
    };
    Popup::menu(response).open_memory(command).at_pointer_fixed().show(add)
}

/// A five-pointed star of radius `r` around `c`, point up: filled with
/// `fill`, outlined with `outline`. egui fills only convex shapes, so the
/// fill is the inner pentagon and a triangle for each point.
pub fn paint_star(painter: &egui::Painter, c: egui::Pos2, r: f32, fill: Option<Color32>, outline: Color32) {
    use std::f32::consts::{FRAC_PI_2, PI};
    let point = |k: usize, radius: f32| {
        let a = -FRAC_PI_2 + k as f32 * PI / 5.0;
        c + radius * egui::vec2(a.cos(), a.sin())
    };
    // The inner corners of a regular star.
    let inner = r * 0.382;
    let points: Vec<egui::Pos2> = (0..10).map(|k| point(k, if k % 2 == 0 { r } else { inner })).collect();
    if let Some(fill) = fill {
        let pentagon: Vec<egui::Pos2> = (0..5).map(|k| points[2 * k + 1]).collect();
        painter.add(egui::Shape::convex_polygon(pentagon, fill, egui::Stroke::NONE));
        for k in 0..5 {
            let tip = vec![points[(2 * k + 9) % 10], points[2 * k], points[2 * k + 1]];
            painter.add(egui::Shape::convex_polygon(tip, fill, egui::Stroke::NONE));
        }
    }
    painter.add(egui::Shape::closed_line(points, egui::Stroke::new(1.3, outline)));
}

/// The fonts of Windows 10 and 11 for the CJK scripts, by name, file and
/// face: Microsoft YaHei UI (Chinese, also kana) and Malgun Gothic (Hangul,
/// which YaHei lacks).
const CJK_FONTS: [(&str, &str, u32); 2] = [("Microsoft YaHei UI", "msyh.ttc", 1), ("Malgun Gothic", "malgun.ttf", 0)];

/// The dark style of the whole window, in the theme in use.
pub fn style(ctx: &egui::Context) {
    // The proportional font and its emoji fallbacks have no arrows (← → ↑
    // in the tooltips); the monospace one, loaded anyway, has them.
    let mut fonts = egui::FontDefinitions::default();
    if let Some(mono) = fonts.families.get(&egui::FontFamily::Monospace).and_then(|f| f.first()).cloned()
        && let Some(proportional) = fonts.families.get_mut(&egui::FontFamily::Proportional)
    {
        proportional.push(mono);
    }
    // egui's fonts have no Chinese, Japanese or Korean: Windows' are added
    // after them, for the Chinese interface and for names of files and
    // folders in these scripts. Mapped, not read (`win::windows_font`).
    for (name, file, index) in CJK_FONTS {
        let started = std::time::Instant::now();
        let Some(bytes) = crate::win::windows_font(file) else {
            log::debug!("font {file} not found");
            continue;
        };
        let mut data = egui::FontData::from_static(bytes);
        data.index = index;
        fonts.font_data.insert(name.into(), std::sync::Arc::new(data));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().push(name.into());
        }
        log::debug!("font {file} mapped in {:.2} ms", started.elapsed().as_secs_f64() * 1000.0);
    }
    ctx.set_fonts(fonts);
    ctx.set_theme(egui::Theme::Dark);
    theme::apply(ctx);
}

/// The app icon as a texture drawn `points` wide: the smallest of the
/// sizes rasterised at build time (`main::embedded_icon`) that is not
/// smaller than that on this display, minified with mipmaps. Kept in
/// `cache`, made again when the display's scale changes (the window moved
/// to a monitor with another scale).
pub fn app_icon(ctx: &egui::Context, points: f32, cache: &mut Option<TextureHandle>) -> TextureHandle {
    let px = (points * ctx.pixels_per_point()).round() as u32;
    let size = [64u32, 128, 256].into_iter().find(|&s| s >= px).unwrap_or(256);
    let n = size as usize;
    if cache.as_ref().is_none_or(|t| t.size() != [n, n]) {
        let image = egui::ColorImage::from_rgba_unmultiplied([n, n], &crate::embedded_icon(size));
        let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
        *cache = Some(ctx.load_texture(format!("app_icon_{size}"), image, options));
    }
    cache.clone().expect("set above")
}

/// A small button with the family's `icon` (`icons::SIZE` points) in the
/// button's text colour; `selected` gives it the look of a toggle that is
/// on.
pub fn icon_button(ui: &mut egui::Ui, icon: icons::Icon, selected: bool, tip: &str) -> egui::Response {
    let id = ui.id().with(("icon", icon));
    let resp = egui::Button::new(egui::Atom::custom(id, egui::Vec2::splat(icons::SIZE)))
        .selected(selected)
        .atom_ui(ui);
    let response = resp.response.clone().on_hover_text(tip);
    if let Some(rect) = resp.rect(id) {
        let visuals = ui.style().interact_selectable(&response, selected);
        icons::paint(ui.painter(), icon, rect.center(), icons::SIZE, visuals.text_color(), visuals.weak_bg_fill);
    }
    response
}

/// Frame of a panel filled with `fill`.
fn panel_frame(fill: impl Into<Color32>, margin: Margin) -> Frame {
    Frame::NONE.fill(fill.into()).inner_margin(margin)
}

/// Installing the newer release `version`, for the update button's menu
/// and About: install, the download's progress and its cancel, a failed
/// download and its retry. Nothing unless `Updates::can_install`.
pub fn update_actions(ui: &mut egui::Ui, updates: &mut crate::update::Updates, version: &str) {
    if !updates.can_install() {
        return;
    }
    let ctx = ui.ctx().clone();
    if let Some(p) = updates.progress() {
        ui.add(egui::ProgressBar::new(p).desired_width(220.0).show_percentage());
        if ui.button(tr!("Cancel the download")).clicked() {
            updates.cancel_download();
        }
        return;
    }
    let label = if updates.ready() {
        tr!("Install version {version} now")
    } else if updates.download_error().is_some() {
        tr!("Try installing version {version} again")
    } else {
        tr!("Install version {version}")
    };
    let install = ui.button(label).on_hover_text(tr!("Downloads the installer, closes qview, installs the update and starts qview again"));
    if install.clicked() {
        updates.start_download(&ctx);
    }
    if let Some(e) = updates.download_error() {
        ui.colored_label(ui.visuals().error_fg_color, tr!("The download failed")).on_hover_text(e);
    }
}
