//! The toolbar: previous and next, rotate, crop, edit, zoom and delete buttons with
//! icons drawn as vector shapes, so they are crisp at any display scaling
//! and need no icon font. In the gallery: back, forward and up through the
//! folders instead, the gallery button and delete staying where they are.
//! At the right end, over the panel it opens, the information button, and
//! the settings' left of it. An image of a file of several (`pages`) adds
//! chevrons that turn its pages and the page shown, so the file is seen to have
//! more.

use std::f32::consts::{FRAC_PI_2, PI};

use egui::{Color32, Painter, Pos2, Sense, Shape, Stroke, Ui, pos2, vec2};

use super::{TOOLBAR_BG, panel_frame};
use crate::app::App;
use crate::input::Cmd;
use crate::keymap::with_key;

const ICON: Color32 = Color32::from_rgb(0xe0, 0xe0, 0xe0);
const ICON_DISABLED: Color32 = Color32::from_rgb(0x74, 0x74, 0x74);
const HOVER: Color32 = Color32::from_rgb(0x55, 0x55, 0x55);
const PRESSED: Color32 = Color32::from_rgb(0x2e, 0x2e, 0x2e);
const DIVIDER: Color32 = Color32::from_rgb(0x2a, 0x2a, 0x2a);

#[derive(Clone, Copy)]
enum Icon {
    Gallery,
    Prev,
    Next,
    /// The previous and the next page of a file of several: chevrons.
    PagePrev,
    PageNext,
    /// The folder above, in the gallery.
    Up,
    /// Mark as a favourite; filled when it is one.
    Star(bool),
    RotateLeft,
    RotateRight,
    Crop,
    /// Marks over the image (a pencil and the line it drew).
    Annotate,
    /// Open in the editor (a window and an arrow leaving it).
    Edit,
    ZoomIn,
    ZoomOut,
    Delete,
    /// The information panel (I): an "i" in a circle.
    Info,
    /// The settings window (Ctrl+,): the catalogue's gear.
    Settings,
}

impl App {
    pub(crate) fn toolbar(&mut self, root_ui: &mut Ui) {
        let gallery = self.gallery_open;
        let has_image = self.shown.is_some();
        let prev = self.index.is_some_and(|i| i > 0);
        let next = self.index.is_some_and(|i| i + 1 < self.files.len());
        // Browsing and the file waits while an image is cropped.
        let cropping = self.editing_image();
        let (marking, cropping_only) = (self.annotating.is_some(), self.crop.is_some());
        let (prev, next) = (prev && !cropping, next && !cropping);
        let file = self.current.is_some() && !cropping;
        // As the turns: while browsing fast the image on screen is often not
        // the current one yet, and the button would flicker.
        let crop = has_image;
        // Marking takes neither turns nor a crop.
        let turn = has_image && !marking;
        let edit_tip = match &self.editor {
            Some(e) => with_key(&tr!(format!("Open in {}", e.name), format!("Открыть в {}", e.name)), Cmd::Edit),
            None => with_key(tr!("Open in Editor", "Открыть в редакторе"), Cmd::Edit),
        };
        let edit = (Icon::Edit, Cmd::Edit, edit_tip, file);
        let open = (Icon::Gallery, Cmd::Gallery, with_key(tr!("Gallery", "Галерея"), Cmd::Gallery), !cropping);
        let delete = (Icon::Delete, Cmd::Delete, with_key(tr!("Delete", "Удалить"), Cmd::Delete), file);
        let favorite = self.current.as_deref().is_some_and(|c| self.favorites.contains(c));
        let star = if favorite {
            tr!("Remove from Favorites", "Убрать из избранного")
        } else {
            tr!("Add to Favorites", "Добавить в избранное")
        };
        let star = (Icon::Star(favorite), Cmd::Favorite, with_key(star, Cmd::Favorite), file);
        egui::Panel::top("toolbar")
            .frame(panel_frame(TOOLBAR_BG, egui::Margin::symmetric(2, 2)))
            .show_separator_line(false)
            .show(root_ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let buttons: Vec<Vec<(Icon, Cmd, String, bool)>> = if gallery {
                        vec![
                            vec![open],
                            vec![
                                (Icon::Prev, Cmd::Back, with_key(tr!("Back", "Назад"), Cmd::Back), self.history.can_go_back()),
                                (Icon::Next, Cmd::Forward, with_key(tr!("Forward", "Вперёд"), Cmd::Forward), self.history.can_go_forward()),
                                (Icon::Up, Cmd::Up, with_key(tr!("Up", "Вверх"), Cmd::Up), self.parent_dir().is_some()),
                            ],
                            vec![edit, star, delete],
                        ]
                    } else {
                        vec![
                            vec![open],
                            vec![
                                (Icon::Prev, Cmd::Prev, with_key(tr!("Previous", "Предыдущее"), Cmd::Prev), prev),
                                (Icon::Next, Cmd::Next, with_key(tr!("Next", "Следующее"), Cmd::Next), next),
                            ],
                            vec![
                                (Icon::RotateLeft, Cmd::RotateLeft, with_key(tr!("Rotate Left", "Повернуть влево"), Cmd::RotateLeft), turn),
                                (Icon::RotateRight, Cmd::RotateRight, with_key(tr!("Rotate Right", "Повернуть вправо"), Cmd::RotateRight), turn),
                                (Icon::Crop, Cmd::Crop, with_key(tr!("Crop", "Обрезать"), Cmd::Crop), turn),
                                (Icon::Annotate, Cmd::Annotate, with_key(tr!("Mark Up", "Пометки"), Cmd::Annotate), crop),
                                edit,
                            ],
                            vec![
                                (Icon::ZoomIn, Cmd::ZoomIn, with_key(tr!("Zoom In", "Увеличить"), Cmd::ZoomIn), has_image),
                                (Icon::ZoomOut, Cmd::ZoomOut, with_key(tr!("Zoom Out", "Уменьшить"), Cmd::ZoomOut), has_image),
                            ],
                            vec![star, delete],
                        ]
                    };
                    for (g, group) in buttons.iter().enumerate() {
                        if g > 0 {
                            divider(ui);
                        }
                        for (icon, cmd, tip, enabled) in group.iter() {
                            let on = (matches!(icon, Icon::Gallery) && gallery)
                                || (matches!(icon, Icon::Crop) && cropping_only)
                                || (matches!(icon, Icon::Annotate) && marking);
                            if icon_button(ui, *icon, tip, *enabled, on).clicked() {
                                self.clicked.push(*cmd);
                            }
                        }
                    }
                    if !gallery && let Some((page, pages, tiff)) = self.page_state() {
                        divider(ui);
                        self.page_buttons(ui, page, pages, tiff);
                    }
                    // At the right end, over the panel: the information,
                    // the settings left of it, and a newer release found by
                    // the update check left of them.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let tip = with_key(tr!("Information", "Сведения"), Cmd::Info);
                        if icon_button(ui, Icon::Info, &tip, true, self.show_info).clicked() {
                            self.clicked.push(Cmd::Info);
                        }
                        let tip = with_key(tr!("Settings", "Настройки"), Cmd::Settings);
                        if icon_button(ui, Icon::Settings, &tip, true, false).clicked() {
                            self.clicked.push(Cmd::Settings);
                        }
                        if self.updates.newer().is_some() {
                            divider(ui);
                            update_button(ui, &mut self.updates);
                        }
                    });
                });
            });
    }
}

impl App {
    /// The buttons that turn the pages of a file of several (`.` and `,`),
    /// side by side, and the page shown after them.
    fn page_buttons(&mut self, ui: &mut Ui, page: usize, pages: usize, tiff: bool) {
        let (prev, next, text) = if tiff {
            (
                tr!("Previous Page", "Предыдущая страница"),
                tr!("Next Page", "Следующая страница"),
                tr!(format!("Page {page} of {pages}"), format!("Страница {page} из {pages}")),
            )
        } else {
            (
                tr!("Previous in the File", "Предыдущее в файле"),
                tr!("Next in the File", "Следующее в файле"),
                tr!(format!("Image {page} of {pages}"), format!("Изображение {page} из {pages}")),
            )
        };
        if icon_button(ui, Icon::PagePrev, &with_key(prev, Cmd::PrevFrame), true, false).clicked() {
            self.clicked.push(Cmd::PrevFrame);
        }
        if icon_button(ui, Icon::PageNext, &with_key(next, Cmd::NextFrame), true, false).clicked() {
            self.clicked.push(Cmd::NextFrame);
        }
        ui.add_space(4.0);
        ui.label(egui::RichText::new(text).size(12.5).color(ICON));
    }
}

/// A newer release: its version with a download arrow in the link colour,
/// and the share received while its installer downloads. A click opens its
/// menu: install it (the installed copy only; `Updates::can_install`), stop
/// the download, open the release page.
fn update_button(ui: &mut Ui, updates: &mut crate::update::Updates) {
    let Some(tag) = updates.newer().map(str::to_owned) else { return };
    let version = crate::update::version_of(&tag).to_owned();
    let progress = updates.progress();
    let text = match progress {
        Some(p) => format!("{version} · {:.0}%", p * 100.0),
        None => version.clone(),
    };
    let icon = ui.id().with("update_icon");
    let resp = egui::Button::new((egui::Atom::custom(icon, vec2(12.0, 14.0)), text)).atom_ui(ui);
    let tip = if progress.is_some() {
        tr!(format!("Downloading version {version}"), format!("Загружается версия {version}"))
    } else if updates.can_install() {
        tr!(format!("Version {version} is available: install it or open its release page"), format!("Доступна версия {version}: установить или открыть страницу выпуска"))
    } else {
        tr!(format!("Version {version} is available: open its release page"), format!("Доступна версия {version}: открыть страницу выпуска"))
    };
    let response = resp.response.clone().on_hover_text(tip);
    if let Some(rect) = resp.rect(icon) {
        let stroke = Stroke::new(1.6, ui.visuals().hyperlink_color);
        let painter = ui.painter();
        let (cx, top, bottom) = (rect.center().x, rect.top() + 1.5, rect.bottom() - 1.5);
        let tip = bottom - 3.0;
        // Arrow down onto a tray.
        painter.line_segment([pos2(cx, top), pos2(cx, tip)], stroke);
        painter.line_segment([pos2(cx - 4.0, tip - 4.0), pos2(cx, tip)], stroke);
        painter.line_segment([pos2(cx + 4.0, tip - 4.0), pos2(cx, tip)], stroke);
        painter.line_segment([pos2(rect.left() + 0.5, bottom), pos2(rect.right() - 0.5, bottom)], stroke);
    }
    egui::Popup::menu(&response).show(|ui| {
        super::update_actions(ui, updates, &version);
        if ui.button(tr!("Open the release page", "Открыть страницу выпуска")).clicked() {
            let url = crate::update::release_url(&tag);
            if !crate::win::shell_open(&url) {
                log::warn!("could not open {url}");
            }
        }
    });
}

fn divider(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(9.0, 26.0), Sense::hover());
    ui.painter().vline(rect.center().x, rect.y_range(), Stroke::new(1.0, DIVIDER));
}

/// A square button with `icon`, shown pressed while `on`; disabled, it
/// senses no clicks.
fn icon_button(ui: &mut Ui, icon: Icon, tip: &str, enabled: bool, on: bool) -> egui::Response {
    // CLICK without FOCUSABLE: Space and Enter belong to the viewer.
    let sense = if enabled { Sense::CLICK } else { Sense::hover() };
    let (rect, response) = ui.allocate_exact_size(vec2(32.0, 28.0), sense);
    let painter = ui.painter();
    let fill = if enabled && (on || response.is_pointer_button_down_on()) {
        PRESSED
    } else if enabled && response.hovered() {
        HOVER
    } else {
        TOOLBAR_BG
    };
    if fill != TOOLBAR_BG {
        painter.rect_filled(rect, 3.0, fill);
    }
    paint_icon(painter, icon, rect.center(), if enabled { ICON } else { ICON_DISABLED }, fill);
    response.on_hover_text(tip)
}

/// Points of an arc around `c`: angles in radians, clockwise on screen from
/// the right.
fn arc(c: Pos2, r: f32, from: f32, to: f32) -> Vec<Pos2> {
    const STEPS: usize = 24;
    (0..=STEPS)
        .map(|i| {
            let a = from + (to - from) * i as f32 / STEPS as f32;
            c + r * vec2(a.cos(), a.sin())
        })
        .collect()
}

fn mirror(points: &mut [Pos2], x: f32) {
    for p in points {
        p.x = 2.0 * x - p.x;
    }
}

/// `fill` is the button's colour under the icon, for the parts cut out.
fn paint_icon(painter: &Painter, icon: Icon, c: Pos2, color: Color32, fill: Color32) {
    let stroke = Stroke::new(1.8, color);
    match icon {
        Icon::Gallery => {
            // Four thumbnails.
            for (dx, dy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let centre = c + vec2(dx, dy) * 4.0;
                painter.rect_filled(egui::Rect::from_center_size(centre, vec2(6.0, 6.0)), 1.0, color);
            }
        }
        Icon::Prev | Icon::Next => {
            let mut shaft = vec![pos2(c.x - 7.5, c.y), pos2(c.x + 7.0, c.y)];
            let mut head = vec![pos2(c.x + 1.5, c.y - 5.5), pos2(c.x + 7.5, c.y), pos2(c.x + 1.5, c.y + 5.5)];
            if let Icon::Prev = icon {
                mirror(&mut shaft, c.x);
                mirror(&mut head, c.x);
            }
            painter.add(Shape::line(shaft, stroke));
            painter.add(Shape::line(head, stroke));
        }
        Icon::PagePrev | Icon::PageNext => {
            let mut head = vec![pos2(c.x - 2.5, c.y - 6.0), pos2(c.x + 3.5, c.y), pos2(c.x - 2.5, c.y + 6.0)];
            if let Icon::PagePrev = icon {
                mirror(&mut head, c.x);
            }
            painter.add(Shape::line(head, stroke));
        }
        Icon::Star(on) => crate::ui::paint_star(painter, c, 8.5, on.then_some(crate::ui::STAR), if on { crate::ui::STAR } else { color }),
        Icon::Up => {
            painter.line_segment([pos2(c.x, c.y + 7.0), pos2(c.x, c.y - 7.5)], stroke);
            painter.add(Shape::line(vec![pos2(c.x - 5.5, c.y - 1.5), pos2(c.x, c.y - 7.5), pos2(c.x + 5.5, c.y - 1.5)], stroke));
        }
        Icon::RotateLeft | Icon::RotateRight => {
            // A clockwise arc ending at the top, the arrow pointing right.
            let r = 6.5;
            let end = -FRAC_PI_2 + 2.0 * PI;
            let mut line = arc(c, r, end - 1.62 * PI, end);
            let tip = c + vec2(0.0, -r);
            let mut head = vec![tip + vec2(-2.5, -4.0), tip + vec2(3.2, 0.0), tip + vec2(-2.5, 4.0)];
            if let Icon::RotateLeft = icon {
                mirror(&mut line, c.x);
                mirror(&mut head, c.x);
            }
            painter.add(Shape::line(line, stroke));
            painter.add(Shape::convex_polygon(head, color, Stroke::NONE));
        }
        Icon::Crop => {
            // Two right angles crossing, as on a cropping tool.
            let p = |x: f32, y: f32| c + vec2(x, y);
            painter.add(Shape::line(vec![p(-4.5, -8.0), p(-4.5, 4.5), p(8.0, 4.5)], stroke));
            painter.add(Shape::line(vec![p(-8.0, -4.5), p(4.5, -4.5), p(4.5, 8.0)], stroke));
        }
        Icon::Annotate => {
            // A pencil from the bottom left, its point down (along `d`, as
            // wide as `n` across), and the wavy line it has drawn.
            let (d, n) = (vec2(1.0, -1.0).normalized(), vec2(1.0, 1.0).normalized());
            let tip = c + vec2(-5.5, 3.5);
            let side = |along: f32, across: f32| tip + d * along + n * across;
            painter.add(Shape::closed_line(vec![tip, side(4.5, 2.6), side(15.5, 2.6), side(15.5, -2.6), side(4.5, -2.6)], stroke));
            // Where the point is sharpened.
            painter.line_segment([side(4.5, 2.6), side(4.5, -2.6)], Stroke::new(1.2, color));
            let wave = (0..=16).map(|k| k as f32 / 16.0).map(|t| c + vec2(-8.0 + 16.0 * t, 7.5 - 1.6 * (t * std::f32::consts::TAU * 1.5).sin())).collect();
            painter.add(Shape::line(wave, Stroke::new(1.4, color)));
        }
        Icon::Edit => {
            // Opened in another program: a window open at its top right
            // corner, an arrow leaving it there.
            let p = |x: f32, y: f32| c + vec2(x, y);
            painter.add(Shape::line(vec![p(-1.0, -7.0), p(-7.0, -7.0), p(-7.0, 7.0), p(7.0, 7.0), p(7.0, 1.0)], stroke));
            painter.line_segment([p(-1.5, 1.5), p(7.5, -7.5)], stroke);
            painter.add(Shape::line(vec![p(1.5, -7.5), p(7.5, -7.5), p(7.5, -1.5)], stroke));
        }
        Icon::ZoomIn | Icon::ZoomOut => {
            let lens = c + vec2(-1.5, -1.5);
            let r = 5.5;
            painter.circle_stroke(lens, r, stroke);
            let d = std::f32::consts::FRAC_1_SQRT_2;
            painter.line_segment([lens + vec2(d, d) * r, c + vec2(7.0, 7.0)], Stroke::new(2.6, color));
            painter.line_segment([lens - vec2(3.0, 0.0), lens + vec2(3.0, 0.0)], stroke);
            if let Icon::ZoomIn = icon {
                painter.line_segment([lens - vec2(0.0, 3.0), lens + vec2(0.0, 3.0)], stroke);
            }
        }
        Icon::Info => {
            painter.circle_stroke(c, 8.0, Stroke::new(1.6, color));
            painter.circle_filled(c + vec2(0.0, -4.0), 1.3, color);
            painter.line_segment([c + vec2(0.0, -1.0), c + vec2(0.0, 4.8)], Stroke::new(2.0, color));
        }
        // As wide as the information's circle.
        Icon::Settings => crate::ui::icons::paint(painter, crate::ui::icons::Icon::Settings, c, 17.0, color, fill),
        Icon::Delete => {
            // A bin: the handle, the lid, the body narrowing downwards and
            // two ribs.
            let p = |x: f32, y: f32| c + vec2(x, y);
            painter.add(Shape::line(vec![p(-2.5, -5.5), p(-2.5, -7.5), p(2.5, -7.5), p(2.5, -5.5)], stroke));
            painter.line_segment([p(-7.0, -5.5), p(7.0, -5.5)], stroke);
            painter.add(Shape::line(vec![p(-5.0, -3.0), p(-4.0, 7.0), p(4.0, 7.0), p(5.0, -3.0)], stroke));
            let rib = Stroke::new(1.4, color);
            painter.line_segment([p(-1.5, -0.5), p(-1.3, 4.5)], rib);
            painter.line_segment([p(1.5, -0.5), p(1.3, 4.5)], rib);
        }
    }
}
