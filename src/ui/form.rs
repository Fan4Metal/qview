//! What the dialogs are built of, in the settings window's look: the
//! title with a line under it, cards of rows (`settings::row`), choices
//! side by side, and the row of buttons whose first, the one Enter
//! clicks, is filled with the accent (red for what deletes or clears).

use egui::{Color32, RichText, Ui, vec2};

use super::settings::{CARD_BG, round_widgets};
use super::{TEXT_WEAK, accent};

/// The main button's size, and Cancel's.
const MAIN: egui::Vec2 = vec2(160.0, 34.0);
const CANCEL: egui::Vec2 = vec2(100.0, 34.0);

/// The widths of a row's control: a number, a switch, a list, a slider.
pub(super) const FIELD: f32 = 120.0;
pub(super) const SWITCH: f32 = 50.0;
pub(super) const CHOICE: f32 = 200.0;
pub(super) const SLIDER: f32 = 290.0;

/// A dialog's start: rounder widgets, as in the settings, its title and
/// what it acts on under it, weak.
pub(super) fn header(ui: &mut Ui, title: &str, what: &str) {
    round_widgets(ui);
    ui.heading(title);
    ui.add_space(2.0);
    ui.label(RichText::new(what).color(TEXT_WEAK));
    ui.add_space(12.0);
}

/// A card without a title: the settings' lighter rounded ground.
pub(super) fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    egui::Frame::new().fill(CARD_BG.get()).corner_radius(8.0).inner_margin(egui::Margin::symmetric(14, 10)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
}

/// Choices side by side, the one in effect lit, for a row's control (laid
/// out from the right): given in reading order, drawn from the last. A
/// choice with a reason is off, the reason its tooltip. True when another
/// was chosen.
pub(super) fn segmented<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, choices: &[(T, &str, Option<&str>)]) -> bool {
    ui.spacing_mut().item_spacing.x = 2.0;
    let mut changed = false;
    for &(v, label, off) in choices.iter().rev() {
        let response = ui.add_enabled(off.is_none(), egui::Button::selectable(*value == v, label));
        let response = match off {
            Some(reason) => response.on_disabled_hover_text(reason),
            None => response,
        };
        if response.clicked() && *value != v {
            *value = v;
            changed = true;
        }
    }
    changed
}

/// What the main button of a dialog does.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Main {
    /// Filled with the accent.
    Go,
    /// Filled with red: it deletes or clears.
    Danger,
}

/// A dialog's row of buttons: `main`, filled while it can be clicked
/// (`off` gives the reason it cannot, as its tooltip), then Cancel, then
/// what `after` adds. Some(true) for the main one, Some(false) for Cancel.
pub(super) fn buttons(ui: &mut Ui, main: &str, kind: Main, off: Option<&str>, after: impl FnOnce(&mut Ui)) -> Option<bool> {
    let mut decision = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 10.0;
        let text = |s: &str| RichText::new(s).size(16.0);
        let enabled = off.is_none();
        let mut button = egui::Button::new(text(main).color(if enabled { Color32::WHITE } else { TEXT_WEAK })).min_size(MAIN);
        if enabled {
            let fill = match kind {
                Main::Go => accent(),
                Main::Danger => super::DANGER,
            };
            // A fill of its own takes egui's hover away: lighter under the
            // pointer, as in the last frame.
            let hovered = ui.ctx().read_response(ui.next_auto_id()).is_some_and(|r| r.hovered());
            button = button.fill(if hovered { fill.gamma_multiply(1.15) } else { fill });
        }
        let response = ui.add_enabled(enabled, button);
        let response = match off {
            Some(reason) if !reason.is_empty() => response.on_disabled_hover_text(reason),
            _ => response,
        };
        if response.clicked() {
            decision = Some(true);
        }
        if ui.add(egui::Button::new(text(tr!("Cancel", "Отмена"))).min_size(CANCEL)).clicked() {
            decision = Some(false);
        }
        after(ui);
    });
    decision
}
