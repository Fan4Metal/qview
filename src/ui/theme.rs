//! The themes: the one dark look in a few tints, chosen in the settings.
//! A theme moves the window's greys (the grounds of the bars, panels,
//! cards, cells and egui's widgets, and the lines between them) towards a
//! hue, as MetalAmp's and MetalMPV's themes do, and has an accent of its
//! own; the text, the icons and the image area's background
//! (`app::DEFAULT_BACKGROUND`, its own choice in the View menu) stay as they
//! are, so the image is judged on the same grey whatever the theme.

use std::sync::atomic::{AtomicU8, Ordering};

use egui::Color32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Theme {
    /// Neutral greys, as qview always looked.
    #[default]
    Grey,
    Graphite,
    Midnight,
    Plum,
    Forest,
    Espresso,
}

impl Theme {
    pub const ALL: [Theme; 6] = [Theme::Grey, Theme::Graphite, Theme::Midnight, Theme::Plum, Theme::Forest, Theme::Espresso];

    pub fn label(self) -> &'static str {
        match self {
            Theme::Grey => tr!("Grey", "Серая"),
            Theme::Graphite => tr!("Graphite", "Графитовая"),
            Theme::Midnight => tr!("Midnight blue", "Тёмно-синяя"),
            Theme::Plum => tr!("Plum", "Сливовая"),
            Theme::Forest => tr!("Forest green", "Тёмно-зелёная"),
            Theme::Espresso => tr!("Espresso", "Кофейная"),
        }
    }

    /// The name in the settings.
    pub fn name(self) -> &'static str {
        match self {
            Theme::Grey => "grey",
            Theme::Graphite => "graphite",
            Theme::Midnight => "midnight",
            Theme::Plum => "plum",
            Theme::Forest => "forest",
            Theme::Espresso => "espresso",
        }
    }

    pub fn from_name(name: &str) -> Option<Theme> {
        Theme::ALL.into_iter().find(|t| t.name() == name)
    }

    /// How far a grey of `FULL` and lighter moves in red, green and blue:
    /// the tints of MetalAmp's grounds of the same names, measured against
    /// their grey.
    const fn shift(self) -> [i32; 3] {
        match self {
            Theme::Grey => [0, 0, 0],
            Theme::Graphite => [-4, -1, 6],
            Theme::Midnight => [-11, -2, 13],
            Theme::Plum => [-1, -9, 8],
            Theme::Forest => [-7, 7, 1],
            Theme::Espresso => [7, 0, -6],
        }
    }

    /// The colour of choosing: the outline and the tick of a chosen image,
    /// the frame dragged over the grid, the settings' switches and page
    /// mark. Grey keeps qview's blue; the others take the hue of MetalAmp's
    /// accents of the same names, a little deeper, so the white of a switch's
    /// knob and of a tick stays clear on it.
    pub fn accent(self) -> Color32 {
        match self {
            Theme::Grey => Color32::from_rgb(0x4a, 0x90, 0xe2),
            Theme::Graphite => Color32::from_rgb(0xd9, 0x8e, 0x1f),
            Theme::Midnight => Color32::from_rgb(0x4f, 0x9a, 0xf5),
            Theme::Plum => Color32::from_rgb(0xa5, 0x6e, 0xe8),
            Theme::Forest => Color32::from_rgb(0x2f, 0xa8, 0x74),
            Theme::Espresso => Color32::from_rgb(0xc9, 0x8a, 0x4b),
        }
    }

    /// The ground of a chosen cell of the gallery: the accent faint on the
    /// grid.
    pub fn chosen_cell(self) -> Color32 {
        match self {
            Theme::Grey => Color32::from_rgb(0x2e, 0x42, 0x5d),
            _ => mix(self.shade(0x22), self.accent(), 0.28),
        }
    }

    /// The ground of the bar over the duplicates' groups.
    pub fn duplicates_bar(self) -> Color32 {
        match self {
            Theme::Grey => Color32::from_rgb(0x24, 0x34, 0x48),
            _ => mix(self.shade(0x1c), self.accent(), 0.2),
        }
    }

    /// The grey `grey` in this theme. Darker greys move less, black not at
    /// all, as in MetalAmp's darkest grounds.
    pub fn shade(self, grey: u8) -> Color32 {
        let weight = i32::from(grey).min(FULL);
        let [r, g, b] = self.shift().map(|d| (i32::from(grey) + d * weight / FULL).clamp(0, 255) as u8);
        Color32::from_rgb(r, g, b)
    }
}

/// The grey from which a theme's whole shift applies.
const FULL: i32 = 0x30;

/// The theme in use, as its place in `Theme::ALL`.
static THEME: AtomicU8 = AtomicU8::new(0);

/// The accent of the theme in use (`Theme::accent`).
pub fn accent() -> Color32 {
    current().accent()
}

/// `a` taken `t` of the way to `b`.
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let at = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(at(a.r(), b.r()), at(a.g(), b.g()), at(a.b(), b.b()))
}

pub fn current() -> Theme {
    Theme::ALL.get(usize::from(THEME.load(Ordering::Relaxed))).copied().unwrap_or_default()
}

/// Uses `theme` from now on: the `Shade`s and egui's style follow at once.
pub fn set(ctx: &egui::Context, theme: Theme) {
    let place = Theme::ALL.iter().position(|t| *t == theme).unwrap_or(0);
    THEME.store(place as u8, Ordering::Relaxed);
    apply(ctx);
}

/// A ground or a line of the window: a grey of the Grey theme, drawn in the
/// theme in use. Given where egui takes `impl Into<Color32>`, or `get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shade(pub u8);

impl Shade {
    pub fn get(self) -> Color32 {
        current().shade(self.0)
    }
}

impl From<Shade> for Color32 {
    fn from(s: Shade) -> Color32 {
        s.get()
    }
}

/// The grounds of the menu bar (and of egui's panels), the toolbar, the
/// status bar and the windows and menus.
pub const MENU_BG: Shade = Shade(0x30);
pub const TOOLBAR_BG: Shade = Shade(0x3e);
pub const STATUS_BG: Shade = Shade(0x26);
pub const WINDOW_BG: Shade = Shade(0x2b);

/// egui's dark style in the theme in use, with qview's grounds and text.
pub fn apply(ctx: &egui::Context) {
    let theme = current();
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        let mut v = egui::Visuals::dark();
        v.panel_fill = MENU_BG.get();
        v.window_fill = WINDOW_BG.get();
        v.widgets.noninteractive.fg_stroke.color = super::TEXT;
        v.widgets.inactive.fg_stroke.color = super::TEXT;
        let tint = |c: &mut Color32| *c = tinted(theme, *c);
        tint(&mut v.extreme_bg_color);
        tint(&mut v.code_bg_color);
        tint(&mut v.window_stroke.color);
        // Selected text, list rows and the chosen of several buttons in a
        // light grey of the theme, not the accent: an accent dimmed to sit
        // under text looked muddy, and the accent stays for what acts (the
        // main buttons, switches, chosen cells).
        v.selection.bg_fill = theme.shade(0x5c);
        v.selection.stroke.color = Color32::from_gray(0xf2);
        let w = &mut v.widgets;
        for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            tint(&mut state.bg_fill);
            tint(&mut state.weak_bg_fill);
            tint(&mut state.bg_stroke.color);
        }
        s.visuals = v;
    });
}

/// `c` in `theme` when it is an opaque grey; any other colour as it is.
fn tinted(theme: Theme, c: Color32) -> Color32 {
    let [r, g, b, a] = c.to_array();
    if a == 255 && r == g && g == b { theme.shade(r) } else { c }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grey_is_as_it_was() {
        for v in [0, 0x1e, 0x30, 0x3e, 0x58, 0xff] {
            assert_eq!(Theme::Grey.shade(v), Color32::from_gray(v));
        }
    }

    #[test]
    fn themes_tint_and_keep_black() {
        for t in Theme::ALL {
            assert_eq!(t.shade(0), Color32::BLACK);
            assert_eq!(Theme::from_name(t.name()), Some(t));
        }
        // MetalAmp's graphite line, 30333a, from its grey.
        assert_eq!(Theme::Graphite.shade(0x34), Color32::from_rgb(0x30, 0x33, 0x3a));
        // Half the shift at half the grey.
        assert_eq!(Theme::Midnight.shade(0x18), Color32::from_rgb(0x18 - 5, 0x18 - 1, 0x18 + 6));
        assert_eq!(tinted(Theme::Plum, Color32::from_rgb(1, 2, 3)), Color32::from_rgb(1, 2, 3));
        assert_eq!(mix(Color32::BLACK, Color32::from_gray(200), 0.5), Color32::from_gray(100));
        assert_eq!(tinted(Theme::Plum, Color32::from_black_alpha(80)), Color32::from_black_alpha(80));
    }
}
