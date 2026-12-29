//! Classic-styled modal/floating dialogs for the timeline GUI.
//!
//! Self-contained: depends only on crates already in the app
//! manifest (`eframe::egui` 0.34, `egui-phosphor`, `rfd`, `serde`). The parent
//! module wires it in with `mod gui_dialogs;` (or a `#[path]` attribute)
//! and owns the state structs below, e.g.
//!
//! ```ignore
//! let mut open = true;
//! let mut state = gui_dialogs::RenderAsState::default();
//! if let Some(gui_dialogs::RenderAction::Save) =
//!     gui_dialogs::show_render_as(ctx, &mut state, &mut open)
//! {
//!     // render to state.file_name_with_extension()
//! }
//! ```
//!
//! Every `show_*` function takes `&mut open`: it draws nothing while
//! `*open` is false, and sets `*open = false` itself when the user
//! confirms, cancels, or closes the window. Edits are written straight
//! into the state struct as the user types/drags, so a caller that wants
//! a true "Cancel restores previous values" behaviour should snapshot
//! the state before opening and restore it on the cancel action.
//!
//! Styling follows the app theme via `super::gui_theme`: light is the
//! classic reference look (dialog grey `#F0F0F0`, white input fields,
//! square corners, 1px grey borders); dark mirrors it with dark greys
//! and identical layout. See [`dialog_frame`], [`field_frame`] and
//! [`dialog_visuals`].

use std::path::{Path, PathBuf};

use eframe::egui;
use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui};
use serde::{Deserialize, Serialize};

use super::gui_theme::{is_dark, palette, remap};

/// Dialog / panel background grey.
pub const DIALOG_GREY: Color32 = Color32::from_rgb(0xF0, 0xF0, 0xF0);
/// Input-field background.
pub const FIELD_WHITE: Color32 = Color32::WHITE;
/// 1px border grey used around windows, fields and groups.
pub const BORDER_GREY: Color32 = Color32::from_gray(160);
/// Selection / active-tab light blue.
pub const SELECTION_BLUE: Color32 = Color32::from_rgb(180, 210, 234);
/// Primary text colour on the classic light background.
pub const TEXT_BLACK: Color32 = Color32::BLACK;

// The constants above are the light-theme reference values. Chrome
// code uses these themed accessors instead, so every dialog renders
// dark in dark mode with identical layout (light values unchanged).

/// Dialog / panel face (`#F0F0F0` light).
fn face() -> Color32 {
    palette().face
}

/// Input-field / list background (white light).
fn field() -> Color32 {
    palette().field_bg
}

/// 1px chrome border (grey 160 light, grey 80 dark).
fn border() -> Color32 {
    remap(BORDER_GREY)
}

/// Primary text colour (black light).
fn text() -> Color32 {
    palette().text
}

/// Selection / active highlight (light blue light).
fn selection() -> Color32 {
    palette().selection_soft
}

/// Button face on hover: classic buttons do not whiten on hover in
/// light mode (only the border darkens); dark mode lightens slightly.
fn button_hover() -> Color32 {
    if is_dark() {
        palette().hover
    } else {
        face()
    }
}

/// Error / recording label red, brightened for dark backgrounds.
fn error_text() -> Color32 {
    if is_dark() {
        Color32::from_rgb(255, 110, 110)
    } else {
        Color32::from_rgb(180, 30, 30)
    }
}

/// Frame for a whole dialog window: grey fill, square corners, thin
/// grey border, no shadow.
pub fn dialog_frame() -> Frame {
    Frame::new()
        .fill(face())
        .stroke(Stroke::new(1.0_f32, border()))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::symmetric(10, 7))
}

/// Frame for an inset field / list area inside a dialog.
pub fn field_frame() -> Frame {
    Frame::new()
        .fill(field())
        .stroke(Stroke::new(1.0_f32, border()))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::symmetric(4, 3))
}

/// Frame for a labelled group box on the dialog grey.
pub fn group_frame() -> Frame {
    Frame::new()
        .fill(face())
        .stroke(Stroke::new(1.0_f32, border()))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::symmetric(8, 7))
}

/// Sunken (inset) frame: dark top/left edge, light bottom/right
/// edge over the 1px grey border, as on the reference list boxes,
/// tab pages and description fields. `fill` is the field colour
/// for fields and the dialog face for tab pages / group boxes.
fn sunken<R>(
    ui: &mut Ui,
    fill: Color32,
    margin: Margin,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    let resp = Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0_f32, border()))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(margin)
        .show(ui, add_contents);
    let r = resp.response.rect;
    let painter = ui.painter();
    let dark = Stroke::new(
        1.0_f32,
        if is_dark() {
            palette().border_dark
        } else {
            Color32::from_gray(128)
        },
    );
    let light = Stroke::new(1.0_f32, palette().border_light);
    painter.line_segment([r.left_top(), r.right_top()], dark);
    painter.line_segment([r.left_top(), r.left_bottom()], dark);
    painter.line_segment(
        [
            egui::pos2(r.left(), r.bottom() - 1.0),
            egui::pos2(r.right(), r.bottom() - 1.0),
        ],
        light,
    );
    painter.line_segment(
        [
            egui::pos2(r.right() - 1.0, r.top()),
            egui::pos2(r.right() - 1.0, r.bottom()),
        ],
        light,
    );
    resp
}

/// Sunken list/field area in the field colour (see [`sunken`]).
fn sunken_field<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    sunken(ui, field(), Margin::symmetric(4, 3), add_contents)
}

/// Sunken tab-page / group area in the face colour (see [`sunken`]).
fn sunken_group<R>(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui) -> R) -> egui::InnerResponse<R> {
    sunken(ui, face(), Margin::symmetric(8, 7), add_contents)
}

/// The [`egui::Visuals`] used inside every dialog here: classic
/// square widgets on the dialog face, white fields and black text in
/// light mode; the dark mirror (dark face/fields, light text) in
/// dark mode. Layout is identical either way.
pub fn dialog_visuals() -> egui::Visuals {
    let p = palette();
    // Start from the matching egui base so fields not overridden here
    // (scrollbars, hyperlinks, text cursor) suit the theme too.
    let mut v = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = p.face;
    v.window_fill = p.face;
    v.extreme_bg_color = p.field_bg;
    v.faint_bg_color = p.faint;
    v.code_bg_color = p.field_bg;
    v.override_text_color = Some(p.text);
    v.weak_text_color = Some(remap(Color32::from_gray(128)));
    v.selection.bg_fill = selection();
    v.selection.stroke = Stroke::new(1.0_f32, p.text);
    v.window_stroke = Stroke::new(1.0_f32, border());
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.window_shadow = egui::Shadow::NONE;
    v.popup_shadow = egui::Shadow::NONE;
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = CornerRadius::ZERO;
        w.expansion = 0.0;
        w.fg_stroke = Stroke::new(1.0_f32, p.text);
    }
    v.widgets.noninteractive.bg_fill = p.face;
    v.widgets.noninteractive.weak_bg_fill = p.face;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, p.separator);
    v.widgets.inactive.bg_fill = p.face;
    v.widgets.inactive.weak_bg_fill = p.face;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, border());
    // Classic buttons do not whiten on hover; only the border darkens
    // (lightens, in dark mode).
    v.widgets.hovered.bg_fill = button_hover();
    v.widgets.hovered.weak_bg_fill = button_hover();
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, p.weak_text);
    v.widgets.active.bg_fill = remap(Color32::from_rgb(228, 228, 228));
    v.widgets.active.weak_bg_fill = remap(Color32::from_rgb(228, 228, 228));
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, p.weak_text);
    v.widgets.open.bg_fill = p.field_bg;
    v.widgets.open.weak_bg_fill = p.field_bg;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, border());
    v
}

/// Back-compat alias for [`dialog_visuals`] (now theme-aware).
pub fn classic_light_visuals() -> egui::Visuals {
    dialog_visuals()
}

/// Apply the classic dialog styling (themed visuals + tight spacing) to a
/// dialog's `Ui`. Called at the top of every dialog body here; also
/// handy for caller-supplied sub-UIs such as the preferences keyboard
/// section.
pub fn style_dialog_ui(ui: &mut Ui) {
    let style = ui.style_mut();
    style.visuals = dialog_visuals();
    // Reference dialogs are Tahoma/MS Sans Serif 8pt: 11px text,
    // ~17px checkbox/radio row pitch, 21px fields and combos.
    for (id, size) in [
        (egui::TextStyle::Small, 11.0),
        (egui::TextStyle::Body, 11.0),
        (egui::TextStyle::Button, 11.0),
        (egui::TextStyle::Monospace, 11.0),
        (egui::TextStyle::Heading, 14.0),
    ] {
        let mono = id == egui::TextStyle::Monospace;
        style.text_styles.insert(
            id,
            egui::FontId::new(
                size,
                if mono {
                    egui::FontFamily::Monospace
                } else {
                    egui::FontFamily::Proportional
                },
            ),
        );
    }
    style.spacing.item_spacing = egui::vec2(4.0, 3.0);
    style.spacing.button_padding = egui::vec2(4.0, 2.0);
    style.spacing.interact_size = egui::vec2(20.0, 21.0);
    style.spacing.combo_width = 180.0;
    style.spacing.slider_width = 120.0;
    style.spacing.slider_rail_height = 4.0;
    style.spacing.indent = 14.0;
    style.spacing.icon_width = 13.0;
    style.spacing.icon_spacing = 4.0;
}

/// A classic push-button, minimum 75x23 like the reference dialogs
/// (OK/Cancel/Apply/Browse.../Default All are all 75x23 there).
pub(crate) fn dialog_button(ui: &mut Ui, label: &str) -> egui::Response {
    dialog_button_enabled(ui, true, label)
}

/// [`dialog_button`] with an enabled flag (disabled buttons keep the
/// grey face and grey text, e.g. Apply / Start in the captures).
pub(crate) fn dialog_button_enabled(ui: &mut Ui, enabled: bool, label: &str) -> egui::Response {
    // Allocate the exact 75x23 (or wider for long labels) rect and
    // centre the text in it; a plain Button left-aligns its text
    // inside vertical layouts, unlike the reference buttons.
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), text())
        .size()
        .x;
    let size = egui::vec2((text_w + 16.0).max(75.0), 23.0);
    ui.allocate_ui_with_layout(
        size,
        egui::Layout::centered_and_justified(egui::Direction::LeftToRight),
        |ui| {
            ui.add_enabled(
                enabled,
                egui::Button::new(egui::RichText::new(label).size(11.0))
                    .fill(face())
                    .stroke(Stroke::new(1.0_f32, border()))
                    .corner_radius(CornerRadius::ZERO)
                    .min_size(size),
            )
        },
    )
    .inner
}

/// Classic tab strip: 20px tabs sharing 1px borders, the selected
/// tab 22px, tab-active coloured, and merging into the sunken page
/// below it.
/// Returns the index clicked this frame, if any.
pub(crate) fn dialog_tab_bar(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let mut clicked = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, label) in labels.iter().enumerate() {
            let active = i == selected;
            let text_w = ui
                .painter()
                .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), text())
                .size()
                .x;
            let size = egui::vec2(text_w + 14.0, if active { 22.0 } else { 20.0 });
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            // Inactive tabs sit 2px lower so the active tab stands proud.
            let rect = if active {
                rect
            } else {
                rect.translate(egui::vec2(0.0, 2.0))
            };
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                CornerRadius::ZERO,
                if active {
                    palette().tab_active
                } else {
                    palette().tab_inactive
                },
            );
            let border = Stroke::new(1.0_f32, border());
            painter.line_segment([rect.left_top(), rect.right_top()], border);
            painter.line_segment([rect.left_top(), rect.left_bottom()], border);
            painter.line_segment([rect.right_top(), rect.right_bottom()], border);
            if !active {
                painter.line_segment([rect.left_bottom(), rect.right_bottom()], border);
            }
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(11.0),
                text(),
            );
            if resp.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// Bottom-right OK/Cancel(/Apply) row: buttons are laid out
/// right-to-left, so pass labels in visual left-to-right order and
/// the returned flags follow the same order.
fn bottom_right_buttons<const N: usize>(ui: &mut Ui, labels: [&str; N]) -> [bool; N] {
    let mut clicked = [false; N];
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        for i in (0..N).rev() {
            if dialog_button(ui, labels[i]).clicked() {
                clicked[i] = true;
            }
        }
    });
    clicked
}

/// Single-line text field of the given width, in the field colour.
fn text_field(ui: &mut Ui, text: &mut String, width: f32) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .min_size(egui::vec2(width, 21.0))
            .background_color(field()),
    )
}

/// Combo box editing a `String`, choosing from fixed `(value, label)`
/// pairs. Returns true when the value changed this frame.
fn combo_str(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    options: &[(&str, &str)],
    width: f32,
) -> bool {
    let selected = options
        .iter()
        .find(|(v, _)| *v == value.as_str())
        .map(|(_, label)| *label)
        .unwrap_or(value.as_str())
        .to_string();
    let mut changed = false;
    ui.style_mut().visuals.widgets.inactive.bg_fill = field();
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = field();
    ui.style_mut().visuals.widgets.hovered.bg_fill = field();
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = field();
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .width(width)
        .show_ui(ui, |ui| {
            for (v, label) in options {
                if ui.selectable_value(value, v.to_string(), *label).changed() {
                    changed = true;
                }
            }
        });
    ui.style_mut().visuals.widgets.inactive.bg_fill = face();
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = face();
    ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = button_hover();
    changed
}

/// Combo box editing an `i32` from fixed values, field-faced like
/// [`combo_str`]. Returns true when the value changed.
fn combo_i32(ui: &mut Ui, id: &str, value: &mut i32, options: &[i32], width: f32) -> bool {
    let mut text = value.to_string();
    let pairs: Vec<(String, String)> = options
        .iter()
        .map(|o| (o.to_string(), o.to_string()))
        .collect();
    let refs: Vec<(&str, &str)> = pairs
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    if combo_str(ui, id, &mut text, &refs, width) {
        if let Ok(v) = text.parse() {
            *value = v;
            return true;
        }
    }
    false
}

/// Combo box editing a `String` where value and label are the same.
fn combo_plain(ui: &mut Ui, id: &str, value: &mut String, options: &[&str], width: f32) -> bool {
    let pairs: Vec<(&str, &str)> = options.iter().map(|o| (*o, *o)).collect();
    combo_str(ui, id, value, &pairs, width)
}

/// Start a dialog window with the classic frame. `modal` dialogs are
/// centred and not movable; floating ones (event properties) can be
/// dragged and keep their position.
fn dialog_window<'a>(
    title: &'a str,
    open: &'a mut bool,
    width: f32,
    modal: bool,
) -> egui::Window<'a> {
    let mut window = egui::Window::new(title)
        .open(open)
        .collapsible(false)
        .resizable(false)
        .default_width(width)
        .min_width(width)
        .max_width(width)
        .frame(dialog_frame());
    if modal {
        window = window
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .movable(false)
            .order(egui::Order::Foreground);
    }
    window
}

/// Esc pressed this frame (modal dialogs own it: Cancel).
pub fn esc_pressed(ctx: &egui::Context) -> bool {
    ctx.input(|i| i.key_pressed(egui::Key::Escape))
}
/// Enter pressed while not typing in a text field (default button).
pub fn enter_pressed(ctx: &egui::Context) -> bool {
    !ctx.egui_wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Enter))
}
/// Request focus once per dialog opening (tracked by `id` + open edge).
fn focus_once(ctx: &egui::Context, id: &str, resp: &egui::Response) {
    let key = egui::Id::new(("dialog-focus", id));
    let done = ctx.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    if !done {
        resp.request_focus();
        ctx.data_mut(|d| d.insert_temp(key, true));
    }
}
fn clear_focus_once(ctx: &egui::Context, id: &str) {
    let key = egui::Id::new(("dialog-focus", id));
    ctx.data_mut(|d| d.insert_temp(key, false));
}

/// Note-name labels for a key root of 0..=11 (C = 0).
pub const KEY_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

/// Display name for a key root, wrapping out-of-range values.
pub fn key_name(key_root: i32) -> &'static str {
    KEY_NAMES[key_root.rem_euclid(12) as usize]
}

// ---------------------------------------------------------------------
// Event properties
// ---------------------------------------------------------------------

/// State for the floating Event Properties window (double-click on an
/// event). `start`/`length`/`beats` are in beats; `start` is the
/// event's timeline position, `length` its painted length, and `beats`
/// the source media's beat count.
#[derive(Clone, Debug, PartialEq)]
pub struct EventPropsState {
    pub track_name: String,
    pub event_index: usize,
    /// Event start position on the timeline, in beats.
    pub start: f64,
    /// Event length, in beats.
    pub length: f64,
    /// Start offset into the source media, in samples.
    pub source_start_samples: i64,
    pub pitch_semitones: f32,
    /// Quick-fade the event edges to prevent clicks.
    pub quick_fade: bool,
    pub gain_db: f32,
    /// Track kind: "loop", "oneshot", "beatmapped", "midi" or "bus".
    pub track_kind: String,
    /// Root note name of the source media, e.g. "A" or "None".
    pub root_note: String,
    /// Source media tempo, in BPM (0 = unknown).
    pub tempo_bpm: f32,
    /// Source media length in beats (loop length for loop tracks).
    pub beats: f32,
}

impl Default for EventPropsState {
    fn default() -> Self {
        Self {
            track_name: String::new(),
            event_index: 0,
            start: 0.0,
            length: 4.0,
            source_start_samples: 0,
            pitch_semitones: 0.0,
            quick_fade: true,
            gain_db: 0.0,
            track_kind: "loop".to_string(),
            root_note: "None".to_string(),
            tempo_bpm: 0.0,
            beats: 4.0,
        }
    }
}

/// Show the Event Properties window. Returns true if any field changed
/// this frame, so the caller can push the edit into the project (and
/// the undo history) immediately, matching the live-editing reference
/// behaviour. The window stays open until closed via its title-bar
/// button or the Close button.
pub fn show_event_properties(
    ctx: &egui::Context,
    state: &mut EventPropsState,
    open: &mut bool,
) -> bool {
    if !*open {
        return false;
    }
    let mut changed = false;
    // Reference 22: a small floating window (~230x182) with just the
    // track name, Start offset, Pitch shift and the quick-fade
    // checkbox; no separator and no Close button (title-bar X only).
    // The remaining fields are superset wiring, folded away by
    // default under "More".
    dialog_window("Event Properties", open, 264.0, false).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.add(
            egui::Label::new(
                egui::RichText::new(if state.track_name.is_empty() {
                    "(unnamed track)"
                } else {
                    state.track_name.as_str()
                })
                .size(13.0)
                .strong(),
            )
            .truncate(),
        );
        ui.add_space(10.0);
        egui::Grid::new("event-props-grid")
            .num_columns(2)
            .spacing([8.0, 12.0])
            .show(ui, |ui| {
                ui.label("Start offset (samples):");
                changed |= ui
                    .add_sized(
                        [85.0, 21.0],
                        egui::DragValue::new(&mut state.source_start_samples)
                            .range(0..=i64::MAX)
                            .speed(16.0),
                    )
                    .changed();
                ui.end_row();

                ui.label("Pitch shift (semitones):");
                changed |= ui
                    .add_sized(
                        [85.0, 21.0],
                        egui::DragValue::new(&mut state.pitch_semitones)
                            .range(-24.0..=24.0)
                            .speed(0.01)
                            .fixed_decimals(3),
                    )
                    .changed();
                ui.end_row();
            });
        ui.add_space(12.0);
        changed |= ui
            .checkbox(&mut state.quick_fade, "Quick fade edges to prevent clicks")
            .changed();
        egui::CollapsingHeader::new("More")
            .default_open(false)
            .show(ui, |ui| {
                egui::Grid::new("event-props-more-grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Track type:");
                        changed |= combo_str(
                            ui,
                            "event-track-kind",
                            &mut state.track_kind,
                            &[
                                ("loop", "Loop"),
                                ("oneshot", "One-shot"),
                                ("beatmapped", "Tempo-mapped"),
                                ("midi", "MIDI"),
                                ("bus", "Bus"),
                            ],
                            120.0,
                        );
                        ui.end_row();
                        ui.label("Start (beats):");
                        changed |= ui
                            .add_sized(
                                [85.0, 21.0],
                                egui::DragValue::new(&mut state.start)
                                    .range(0.0..=1_000_000.0)
                                    .speed(0.25)
                                    .fixed_decimals(3),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Length (beats):");
                        changed |= ui
                            .add_sized(
                                [85.0, 21.0],
                                egui::DragValue::new(&mut state.length)
                                    .range(0.001..=1_000_000.0)
                                    .speed(0.25)
                                    .fixed_decimals(3),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Gain (dB):");
                        changed |= ui
                            .add_sized(
                                [85.0, 21.0],
                                egui::DragValue::new(&mut state.gain_db)
                                    .range(-60.0..=12.0)
                                    .speed(0.1)
                                    .fixed_decimals(1),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Root note:");
                        changed |= combo_plain(
                            ui,
                            "event-root-note",
                            &mut state.root_note,
                            &[
                                "None", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#",
                                "B",
                            ],
                            120.0,
                        );
                        ui.end_row();
                        ui.label("Media tempo (BPM):");
                        changed |= ui
                            .add_sized(
                                [85.0, 21.0],
                                egui::DragValue::new(&mut state.tempo_bpm)
                                    .range(0.0..=400.0)
                                    .speed(0.1)
                                    .fixed_decimals(3),
                            )
                            .changed();
                        ui.end_row();
                        ui.label("Media beats:");
                        changed |= ui
                            .add_sized(
                                [85.0, 21.0],
                                egui::DragValue::new(&mut state.beats)
                                    .range(0.0..=1024.0)
                                    .speed(0.25)
                                    .fixed_decimals(2),
                            )
                            .changed();
                        ui.end_row();
                    });
            });
    });
    changed
}

// ---------------------------------------------------------------------
// Preferences
// ---------------------------------------------------------------------

/// The eight preferences tabs, in reference order. The Video tab is
/// present for layout fidelity but video is out of scope for this app,
/// so it only shows a note.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PrefsTab {
    #[default]
    General,
    Audio,
    Midi,
    Instruments,
    Video,
    Editing,
    Sync,
    Other,
}

impl PrefsTab {
    pub const ALL: [PrefsTab; 8] = [
        PrefsTab::General,
        PrefsTab::Audio,
        PrefsTab::Midi,
        PrefsTab::Instruments,
        PrefsTab::Video,
        PrefsTab::Editing,
        PrefsTab::Sync,
        PrefsTab::Other,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PrefsTab::General => "General",
            PrefsTab::Audio => "Audio",
            PrefsTab::Midi => "MIDI",
            PrefsTab::Instruments => "VST Instruments",
            PrefsTab::Video => "Video",
            PrefsTab::Editing => "Editing",
            PrefsTab::Sync => "Sync",
            PrefsTab::Other => "Other",
        }
    }
}

/// What the user did in the preferences dialog this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrefsAction {
    /// Nothing to apply (still editing, or cancelled/closed).
    #[default]
    None,
    /// OK or Apply was pressed: persist/apply `PrefsState` now. OK
    /// also closes the dialog; Apply leaves it open.
    Applied,
    /// Refresh on the Instruments tab: rescan `plugin_paths()` and
    /// pass the result back in via [`PrefsLists::instruments`] next
    /// frame. The dialog stays open.
    RescanPlugins,
}

/// One instrument row for the Instruments tab, supplied by the
/// caller's plug-in scan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct InstrumentInfo {
    pub name: String,
    pub vendor: String,
    pub location: String,
}

/// Live device/instrument lists the caller passes to
/// [`show_preferences_with`]. Audio names come from the engine's
/// device enumeration (`list_output_devices` / `list_input_devices`,
/// mapping `DeviceInfo::name`); MIDI names from the caller's MIDI
/// port enumeration. Empty slices are fine: every device combo then
/// offers only "(None)" / "System default" plus the currently stored
/// value, so a saved device is never silently dropped.
#[derive(Clone, Copy, Default)]
pub struct PrefsLists<'a> {
    pub audio_outputs: &'a [String],
    pub audio_inputs: &'a [String],
    pub midi_inputs: &'a [String],
    pub midi_outputs: &'a [String],
    pub instruments: &'a [InstrumentInfo],
}

/// How an imported audio file is classified by length (Audio tab
/// "open files as loops if between" range).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportKind {
    Loop,
    OneShot,
    Beatmapped,
}

impl ImportKind {
    /// Track-kind string used by the timeline (`"loop"`, ...).
    pub fn kind_str(self) -> &'static str {
        match self {
            ImportKind::Loop => "loop",
            ImportKind::OneShot => "oneshot",
            ImportKind::Beatmapped => "beatmapped",
        }
    }
}

/// Explorer preview plan derived from the Other tab (see
/// [`PrefsState::preview_plan`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewPlan {
    /// How many times to play the media (loops repeat; others once).
    pub repeats: u32,
    /// Hard cap on total preview time, in seconds.
    pub max_seconds: f64,
}

/// Sync settings derived from the Sync tab. A device of `None` means
/// that sync role is off.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SyncEffects {
    pub generate_timecode_device: Option<String>,
    pub generate_frame_rate: f32,
    pub generate_clock_device: Option<String>,
    pub trigger_device: Option<String>,
    pub trigger_frame_rate: f32,
}

/// Plain-data snapshot of everything a preference affects, produced
/// by [`PrefsState::effects`]. The coordinator copies the fields it
/// owns into live app state on [`PrefsAction::Applied`] (and once at
/// startup after loading), instead of re-deriving sentinels such as
/// `"(None)"`, `0 = unlimited` or the grid label in several places.
#[derive(Clone, Debug, PartialEq)]
pub struct PrefsEffects {
    // General
    pub autosave_interval: Option<std::time::Duration>,
    /// Theme choice: `"light"`, `"dark"` or `"auto"` (follow system).
    pub theme_mode: String,
    /// `theme_mode` resolved to light? For `"auto"` this is the last
    /// resolved value; the coordinator resolves `"auto"` against the
    /// OS theme and writes the result back to `theme_light`.
    pub theme_light: bool,
    pub open_last_project: bool,
    pub show_splash: bool,
    pub draw_event_contents: bool,
    pub undo_for_fx_params: bool,
    /// `None` = unlimited undo history.
    pub undo_limit: Option<usize>,
    pub confirm_media_delete: bool,
    pub close_media_when_inactive: bool,
    pub close_ports_when_inactive: bool,
    pub multimedia_keyboard: bool,
    pub prompt_region_marker_names: bool,
    pub large_render_64bit: bool,
    /// `None` = recent-project list disabled.
    pub recent_limit: Option<usize>,
    pub temp_dir: PathBuf,
    pub snap_enabled: bool,
    pub snap_grid_only: bool,
    /// Snap grid in beats (quarter note = 1) for a 4-beat measure;
    /// call [`PrefsState::grid_beats`] for other time signatures.
    pub grid_beats: f32,
    pub ripple_edits: bool,
    pub lock_envelopes_to_events: bool,
    // Audio (`None` device = system default / unassigned)
    pub playback_device: Option<String>,
    pub rear_device: Option<String>,
    pub center_lfe_device: Option<String>,
    pub record_device: Option<String>,
    pub buffer_seconds: f32,
    pub buffer_frames: u32,
    pub sample_rate: u32,
    pub record_bit_depth: u32,
    pub auto_latency_offset: bool,
    /// Manual recording latency offset; 0 while auto-detect is on.
    pub latency_offset_ms: f32,
    pub loop_min_seconds: f32,
    pub loop_max_seconds: f32,
    /// Quick-fade length in samples at `sample_rate`; `None` = off.
    pub quick_fade_samples: Option<usize>,
    // MIDI (`None` port = unassigned)
    pub midi_in: Option<String>,
    pub midi_out: Option<String>,
    pub midi_thru: bool,
    pub generate_midi_clock: bool,
    pub enable_realtime_midi: bool,
    /// 0-based input channel filter; `None` = omni.
    pub midi_input_channel: Option<u8>,
    // Instruments
    pub plugin_paths: Vec<PathBuf>,
    pub plugin_scan_on_startup: bool,
    pub disabled_instruments: Vec<String>,
    // Editing
    pub tempo_min_bpm: f32,
    pub tempo_max_bpm: f32,
    /// `(display name, program path)` for each configured editor.
    pub editing_apps: Vec<(String, String)>,
    pub detect_external_editors: bool,
    pub default_track_kind: String,
    pub default_fade_curve: String,
    // Sync
    pub sync: SyncEffects,
    // Other
    pub browser_multi_preview: bool,
    pub preview_loop_repeats: u32,
    pub preview_oneshot_seconds: u32,
    pub preview_tempo_mapped_measures: u32,
}

/// Stored device/port sentinel meaning "none / system default".
pub const NO_DEVICE: &str = "(None)";

/// Map a stored device/port name to `None` for the
/// `"(None)"`/empty sentinel, else the trimmed name.
pub fn device_option(name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || name == NO_DEVICE {
        None
    } else {
        Some(name.to_string())
    }
}

/// All preferences-dialog fields, grouped by tab. Defaults follow the
/// reference captures (autosave on, 0.35 s playback buffering, quick
/// fade 10 ms, tempo range 70-200 BPM, preview counts 1/5/4, ...).
///
/// The whole struct is serde-persisted: embed it in the app settings
/// file (`prefs: PrefsState` with `#[serde(default)]`) or use
/// [`PrefsState::save_to_path`] / [`PrefsState::load_from_path`].
/// Missing fields in older files fall back to the defaults, and
/// loading runs [`PrefsState::normalize`]. The active tab is UI
/// state and is not persisted.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PrefsState {
    #[serde(skip)]
    pub tab: PrefsTab,

    // General
    /// Enable autosave / crash-recovery snapshots.
    pub autosave: bool,
    pub autosave_minutes: u32,
    /// Classic light theme (true) vs dark theme. Kept in sync with
    /// `theme_mode`; for `"auto"` it holds the last resolved value.
    pub theme_light: bool,
    /// Theme choice: `"light"`, `"dark"` or `"auto"` (follow system).
    /// Missing in older settings files: derived from `theme_light`
    /// by [`PrefsState::reconcile_theme`] during `normalize`.
    #[serde(default)]
    pub theme_mode: String,
    pub open_last_project: bool,
    pub show_splash: bool,
    pub draw_event_contents: bool,
    /// Create undo points for effect parameter changes.
    pub undo_for_fx_params: bool,
    /// Undo history depth; 0 = unlimited.
    pub undo_depth: u32,
    pub confirm_media_delete: bool,
    /// Close media files while the app is not active.
    pub close_media_when_inactive: bool,
    /// Close audio/MIDI ports while the app is not active.
    pub close_ports_when_inactive: bool,
    pub multimedia_keyboard: bool,
    /// Prompt for a name when inserting a region/marker.
    pub prompt_region_marker_names: bool,
    /// Render very large Wave files in 64-bit float format.
    pub large_render_64bit: bool,
    pub recent_enabled: bool,
    pub recent_projects: u32,
    pub temp_folder: String,
    /// Snapping enabled on the timeline.
    pub snap: bool,
    /// Snap to grid only (not to events/markers).
    pub snap_grid_only: bool,
    /// Grid spacing label, e.g. "Ruler Marks", "Quarter Notes".
    pub grid: String,
    pub ripple_edits: bool,
    pub lock_envelopes_to_events: bool,

    // Audio
    /// Default stereo/front playback device name.
    #[serde(default = "default_audio_device_type")]
    pub audio_device_type: String,
    pub playback_device: String,
    pub rear_device: String,
    pub center_lfe_device: String,
    /// Default recording (input) device name.
    pub record_device: String,
    /// Playback buffering in seconds (reference slider); sizes the
    /// streaming ring via [`PrefsState::streaming_ring_frames`].
    pub buffer_seconds: f32,
    /// Audio buffer size in frames.
    pub buffer_frames: u32,
    pub sample_rate: u32,
    /// Recording bit depth: 16, 24 or 32 (float).
    pub record_bit_depth: u32,
    pub auto_latency_offset: bool,
    pub latency_offset_ms: f32,
    /// Open files as loops if between these lengths, in seconds.
    pub loop_min_seconds: f32,
    pub loop_max_seconds: f32,
    pub quick_fade_edges: bool,
    pub quick_fade_ms: u32,

    // MIDI
    pub midi_in: String,
    pub midi_out: String,
    pub midi_thru: bool,
    /// Generate MIDI clock for track playback devices.
    pub generate_midi_clock: bool,
    pub enable_realtime_midi: bool,
    /// Live-input channel filter: -1 = omni, else 0..=15.
    pub midi_input_channel: i32,

    // Instruments (plug-in search folders)
    pub plugin_path: String,
    pub plugin_path_alt1: String,
    pub plugin_path_alt2: String,
    pub plugin_scan_on_startup: bool,
    /// Names of scanned instruments the user unchecked (hidden from
    /// the soft-synth chooser).
    pub disabled_instruments: Vec<String>,

    // Editing
    pub tempo_min_bpm: f32,
    pub tempo_max_bpm: f32,
    /// External editing application paths (3 slots).
    pub editing_apps: [String; 3],
    pub editing_app_names: [String; 3],
    /// Detect installed external editors on startup.
    pub detect_external_editors: bool,
    /// Default kind for newly added tracks: "loop", "oneshot", ...
    pub default_track_kind: String,
    /// Default envelope fade curve: "smooth", "linear", "fast", ...
    pub default_fade_curve: String,

    // Sync (a "(None)" device disables that role)
    pub sync_generate_device: String,
    /// Timecode frame rate label: "24", "25", "29.97" or "30".
    pub sync_generate_frame_rate: String,
    pub sync_clock_device: String,
    pub sync_trigger_device: String,
    pub sync_trigger_frame_rate: String,

    // Other
    /// Envelope colour being edited: "Volume", "Pan" or "Bus send".
    pub envelope_color_target: String,
    /// Per-target custom colours, indexed like
    /// [`ENVELOPE_TARGETS`].
    pub envelope_colors: [[u8; 3]; 3],
    /// Per-target "use custom colour" flags.
    pub envelope_color_custom: [bool; 3],
    /// Enable multiple-selection preview in the media browser.
    pub browser_multi_preview: bool,
    pub preview_loop_repeats: u32,
    pub preview_oneshot_seconds: u32,
    pub preview_tempo_mapped_measures: u32,
}

/// Envelope colour targets, in Other-tab order.
pub const ENVELOPE_TARGETS: [&str; 3] = ["Volume", "Pan", "Bus send"];

/// Built-in envelope colours used when a target is not customised.
pub const ENVELOPE_DEFAULT_COLORS: [[u8; 3]; 3] = [[127, 127, 255], [255, 69, 63], [120, 220, 140]];

fn default_audio_device_type() -> String {
    "System default".to_string()
}

impl Default for PrefsState {
    fn default() -> Self {
        Self {
            tab: PrefsTab::General,
            autosave: true,
            autosave_minutes: 5,
            theme_light: true,
            theme_mode: "light".to_string(),
            open_last_project: true,
            show_splash: true,
            draw_event_contents: true,
            undo_for_fx_params: true,
            undo_depth: 0,
            confirm_media_delete: true,
            close_media_when_inactive: true,
            close_ports_when_inactive: true,
            multimedia_keyboard: true,
            prompt_region_marker_names: false,
            large_render_64bit: false,
            recent_enabled: true,
            recent_projects: 6,
            temp_folder: String::new(),
            snap: true,
            snap_grid_only: false,
            grid: "Ruler Marks".to_string(),
            ripple_edits: false,
            lock_envelopes_to_events: false,

            audio_device_type: default_audio_device_type(),
            playback_device: NO_DEVICE.to_string(),
            rear_device: NO_DEVICE.to_string(),
            center_lfe_device: NO_DEVICE.to_string(),
            record_device: NO_DEVICE.to_string(),
            buffer_seconds: 0.35,
            buffer_frames: 512,
            sample_rate: 44_100,
            record_bit_depth: 16,
            auto_latency_offset: true,
            latency_offset_ms: 0.0,
            loop_min_seconds: 0.5,
            loop_max_seconds: 30.0,
            quick_fade_edges: true,
            quick_fade_ms: 10,

            midi_in: NO_DEVICE.to_string(),
            midi_out: NO_DEVICE.to_string(),
            midi_thru: false,
            generate_midi_clock: false,
            enable_realtime_midi: true,
            midi_input_channel: -1,

            plugin_path: String::new(),
            plugin_path_alt1: String::new(),
            plugin_path_alt2: String::new(),
            plugin_scan_on_startup: false,
            disabled_instruments: Vec::new(),

            tempo_min_bpm: 70.0,
            tempo_max_bpm: 200.0,
            editing_apps: [String::new(), String::new(), String::new()],
            editing_app_names: [String::new(), String::new(), String::new()],
            detect_external_editors: true,
            default_track_kind: "loop".to_string(),
            default_fade_curve: "smooth".to_string(),

            sync_generate_device: NO_DEVICE.to_string(),
            sync_generate_frame_rate: "25".to_string(),
            sync_clock_device: NO_DEVICE.to_string(),
            sync_trigger_device: NO_DEVICE.to_string(),
            sync_trigger_frame_rate: "25".to_string(),

            envelope_color_target: "Volume".to_string(),
            envelope_colors: ENVELOPE_DEFAULT_COLORS,
            envelope_color_custom: [false; 3],
            browser_multi_preview: true,
            preview_loop_repeats: 1,
            preview_oneshot_seconds: 5,
            preview_tempo_mapped_measures: 4,
        }
    }
}

impl PrefsState {
    /// Clamp every field into its valid range and repair inverted
    /// ranges. Called on load and before applying, so hand-edited or
    /// older settings files cannot put the app in a bad state.
    pub fn normalize(&mut self) {
        self.reconcile_theme();
        self.autosave_minutes = self.autosave_minutes.clamp(1, 120);
        self.undo_depth = self.undo_depth.min(10_000);
        self.recent_projects = self.recent_projects.min(32);
        if !GRID_SPACINGS.contains(&self.grid.as_str()) {
            self.grid = "Ruler Marks".to_string();
        }
        self.buffer_seconds = self.buffer_seconds.clamp(0.05, 2.0);
        self.buffer_frames = self.buffer_frames.clamp(16, 16_384);
        if ![22_050, 44_100, 48_000, 88_200, 96_000, 192_000].contains(&self.sample_rate) {
            self.sample_rate = 44_100;
        }
        if ![16, 24, 32].contains(&self.record_bit_depth) {
            self.record_bit_depth = 16;
        }
        self.latency_offset_ms = self.latency_offset_ms.clamp(-1000.0, 1000.0);
        self.loop_min_seconds = self.loop_min_seconds.clamp(0.0, 3600.0);
        self.loop_max_seconds = self.loop_max_seconds.clamp(0.0, 3600.0);
        if self.loop_max_seconds < self.loop_min_seconds {
            std::mem::swap(&mut self.loop_min_seconds, &mut self.loop_max_seconds);
        }
        self.quick_fade_ms = self.quick_fade_ms.min(1000);
        self.midi_input_channel = self.midi_input_channel.clamp(-1, 15);
        self.tempo_min_bpm = self.tempo_min_bpm.clamp(40.0, 300.0);
        self.tempo_max_bpm = self.tempo_max_bpm.clamp(40.0, 300.0);
        if self.tempo_max_bpm < self.tempo_min_bpm {
            std::mem::swap(&mut self.tempo_min_bpm, &mut self.tempo_max_bpm);
        }
        if !["loop", "oneshot", "beatmapped", "midi"].contains(&self.default_track_kind.as_str()) {
            self.default_track_kind = "loop".to_string();
        }
        if !["smooth", "linear", "fast", "slow", "sharp", "hold"]
            .contains(&self.default_fade_curve.as_str())
        {
            self.default_fade_curve = "smooth".to_string();
        }
        for rate in [
            &mut self.sync_generate_frame_rate,
            &mut self.sync_trigger_frame_rate,
        ] {
            if !["24", "25", "29.97", "30"].contains(&rate.as_str()) {
                *rate = "25".to_string();
            }
        }
        if !ENVELOPE_TARGETS.contains(&self.envelope_color_target.as_str()) {
            self.envelope_color_target = "Volume".to_string();
        }
        self.preview_loop_repeats = self.preview_loop_repeats.clamp(1, 64);
        self.preview_oneshot_seconds = self.preview_oneshot_seconds.clamp(1, 600);
        self.preview_tempo_mapped_measures = self.preview_tempo_mapped_measures.clamp(1, 256);
        self.disabled_instruments.sort();
        self.disabled_instruments.dedup();
    }

    /// Serialise to pretty JSON (the persisted form).
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Parse persisted JSON; unknown/missing fields fall back to
    /// defaults and the result is normalised.
    pub fn from_json(text: &str) -> Result<Self, String> {
        let mut prefs: Self = serde_json::from_str(text).map_err(|e| e.to_string())?;
        prefs.normalize();
        Ok(prefs)
    }

    /// Default standalone preferences file:
    /// `$HOME/.config/alkali/preferences.json`. (If the coordinator
    /// embeds `PrefsState` in the existing settings file instead,
    /// this is unused.)
    pub fn default_prefs_path() -> PathBuf {
        std::env::var_os("HOME")
            .map(|h| PathBuf::from(h).join(".config/alkali/preferences.json"))
            .unwrap_or_else(|| PathBuf::from("alkali-preferences.json"))
    }

    /// Write the persisted form to `path`, creating parent folders.
    pub fn save_to_path(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, self.to_json())
    }

    /// Load from `path`; a missing file yields the defaults (first
    /// run), a corrupt file is an error the caller can surface.
    pub fn load_from_path(path: &Path) -> std::io::Result<Self> {
        match std::fs::read_to_string(path) {
            Ok(text) => Self::from_json(&text)
                .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// The non-empty plug-in search folders, in order.
    pub fn plugin_paths(&self) -> Vec<&str> {
        [
            self.plugin_path.as_str(),
            self.plugin_path_alt1.as_str(),
            self.plugin_path_alt2.as_str(),
        ]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect()
    }

    /// Whether a scanned instrument is enabled in the chooser.
    pub fn instrument_enabled(&self, name: &str) -> bool {
        !self.disabled_instruments.iter().any(|n| n == name)
    }

    pub fn set_instrument_enabled(&mut self, name: &str, enabled: bool) {
        self.disabled_instruments.retain(|n| n != name);
        if !enabled {
            self.disabled_instruments.push(name.to_string());
            self.disabled_instruments.sort();
        }
    }

    /// Configured external editors as `(display name, path)`; the
    /// name falls back to the program's file stem.
    pub fn editing_app_list(&self) -> Vec<(String, String)> {
        self.editing_apps
            .iter()
            .zip(&self.editing_app_names)
            .filter(|(path, _)| !path.trim().is_empty())
            .map(|(path, name)| {
                let name = if name.trim().is_empty() {
                    Path::new(path.trim())
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.trim().to_string())
                } else {
                    name.trim().to_string()
                };
                (name, path.trim().to_string())
            })
            .collect()
    }

    /// Clamp a project tempo into the Editing-tab range.
    pub fn clamp_tempo(&self, bpm: f32) -> f32 {
        bpm.clamp(self.tempo_min_bpm, self.tempo_max_bpm)
    }

    /// Classify imported audio by length: shorter than the loop
    /// range is a one-shot, inside it a loop, longer tempo-mapped.
    pub fn classify_import(&self, seconds: f32) -> ImportKind {
        if seconds < self.loop_min_seconds {
            ImportKind::OneShot
        } else if seconds <= self.loop_max_seconds {
            ImportKind::Loop
        } else {
            ImportKind::Beatmapped
        }
    }

    /// Snap-grid spacing in beats (quarter note = 1) for the chosen
    /// label. "Ruler Marks" follows the visible ruler, approximated
    /// here as one beat; "Measures" uses `beats_per_measure`.
    pub fn grid_beats(&self, beats_per_measure: f32) -> f32 {
        match self.grid.as_str() {
            "Measures" => beats_per_measure.max(1.0),
            "Half Notes" => 2.0,
            "Quarter Note Triplets" => 2.0 / 3.0,
            "8th Notes" => 0.5,
            "8th Note Triplets" => 1.0 / 3.0,
            "16th Notes" => 0.25,
            "16th Note Triplets" => 1.0 / 6.0,
            "32nd Notes" => 0.125,
            "32nd Note Triplets" => 1.0 / 12.0,
            "64th Notes" => 0.0625,
            "64th Note Triplets" => 1.0 / 24.0,
            _ => 1.0, // Ruler Marks, Quarter Notes
        }
    }

    /// Effective colour for an envelope target (`"Volume"`, `"Pan"`,
    /// `"Bus send"`): the custom colour when enabled for that
    /// target, else the built-in colour.
    pub fn envelope_color(&self, target: &str) -> Color32 {
        let idx = ENVELOPE_TARGETS
            .iter()
            .position(|t| *t == target)
            .unwrap_or(0);
        let rgb = if self.envelope_color_custom[idx] {
            self.envelope_colors[idx]
        } else {
            ENVELOPE_DEFAULT_COLORS[idx]
        };
        Color32::from_rgb(rgb[0], rgb[1], rgb[2])
    }

    /// Explorer preview plan for one file of `media_seconds` at the
    /// project tempo. `kind` is a track-kind string.
    pub fn preview_plan(
        &self,
        kind: &str,
        media_seconds: f64,
        bpm: f64,
        beats_per_measure: f64,
    ) -> PreviewPlan {
        match kind {
            "loop" => PreviewPlan {
                repeats: self.preview_loop_repeats,
                max_seconds: media_seconds * self.preview_loop_repeats as f64,
            },
            "beatmapped" => {
                let measures_seconds = if bpm > 0.0 {
                    self.preview_tempo_mapped_measures as f64 * beats_per_measure * 60.0 / bpm
                } else {
                    media_seconds
                };
                PreviewPlan {
                    repeats: 1,
                    max_seconds: measures_seconds.min(media_seconds),
                }
            }
            _ => PreviewPlan {
                repeats: 1,
                max_seconds: (self.preview_oneshot_seconds as f64).min(media_seconds),
            },
        }
    }

    /// Folder for temporary/autosave files: the configured folder,
    /// or the system temp folder when blank.
    pub fn temp_dir(&self) -> PathBuf {
        if self.temp_folder.trim().is_empty() {
            std::env::temp_dir()
        } else {
            PathBuf::from(self.temp_folder.trim())
        }
    }

    pub fn temp_file(&self, name: &str) -> PathBuf {
        self.temp_dir().join(name)
    }

    /// Streaming ring size in frames from the buffering slider.
    pub fn streaming_ring_frames(&self) -> usize {
        (self.buffer_seconds * self.sample_rate as f32).round() as usize
    }

    /// Make `theme_mode` and `theme_light` agree. A missing/invalid
    /// mode (older settings file) or a mode that disagrees with
    /// `theme_light` (the coordinator syncing the live theme into
    /// the dialog on open) is derived from `theme_light`; `"auto"`
    /// is left alone, with `theme_light` as its last resolved value.
    pub fn reconcile_theme(&mut self) {
        match self.theme_mode.as_str() {
            "auto" => {}
            "light" if self.theme_light => {}
            "dark" if !self.theme_light => {}
            _ => {
                self.theme_mode = if self.theme_light {
                    "light".to_string()
                } else {
                    "dark".to_string()
                };
            }
        }
    }

    /// Set the theme choice (`"light"` / `"dark"` / `"auto"`),
    /// keeping `theme_light` in sync (`"auto"` resolves against the
    /// currently active theme until the coordinator re-resolves it).
    pub fn set_theme_mode(&mut self, mode: &str) {
        match mode {
            "dark" => {
                self.theme_mode = "dark".to_string();
                self.theme_light = false;
            }
            "auto" => {
                self.theme_mode = "auto".to_string();
                self.theme_light = !is_dark();
            }
            _ => {
                self.theme_mode = "light".to_string();
                self.theme_light = true;
            }
        }
    }

    /// Snapshot of every behavioural effect; see [`PrefsEffects`].
    pub fn effects(&self) -> PrefsEffects {
        PrefsEffects {
            autosave_interval: self
                .autosave
                .then(|| std::time::Duration::from_secs(self.autosave_minutes as u64 * 60)),
            // Report a mode consistent with theme_light even if
            // normalize() has not run since an external sync.
            theme_mode: match self.theme_mode.as_str() {
                "auto" => "auto",
                "light" if self.theme_light => "light",
                "dark" if !self.theme_light => "dark",
                _ if self.theme_light => "light",
                _ => "dark",
            }
            .to_string(),
            theme_light: self.theme_light,
            open_last_project: self.open_last_project,
            show_splash: self.show_splash,
            draw_event_contents: self.draw_event_contents,
            undo_for_fx_params: self.undo_for_fx_params,
            undo_limit: (self.undo_depth > 0).then_some(self.undo_depth as usize),
            confirm_media_delete: self.confirm_media_delete,
            close_media_when_inactive: self.close_media_when_inactive,
            close_ports_when_inactive: self.close_ports_when_inactive,
            multimedia_keyboard: self.multimedia_keyboard,
            prompt_region_marker_names: self.prompt_region_marker_names,
            large_render_64bit: self.large_render_64bit,
            recent_limit: self.recent_enabled.then_some(self.recent_projects as usize),
            temp_dir: self.temp_dir(),
            snap_enabled: self.snap,
            snap_grid_only: self.snap_grid_only,
            grid_beats: self.grid_beats(4.0),
            ripple_edits: self.ripple_edits,
            lock_envelopes_to_events: self.lock_envelopes_to_events,
            playback_device: device_option(&self.playback_device),
            rear_device: device_option(&self.rear_device),
            center_lfe_device: device_option(&self.center_lfe_device),
            record_device: device_option(&self.record_device),
            buffer_seconds: self.buffer_seconds,
            buffer_frames: self.buffer_frames,
            sample_rate: self.sample_rate,
            record_bit_depth: self.record_bit_depth,
            auto_latency_offset: self.auto_latency_offset,
            latency_offset_ms: if self.auto_latency_offset {
                0.0
            } else {
                self.latency_offset_ms
            },
            loop_min_seconds: self.loop_min_seconds,
            loop_max_seconds: self.loop_max_seconds,
            quick_fade_samples: self
                .quick_fade_edges
                .then(|| (self.quick_fade_ms as usize * self.sample_rate as usize) / 1000),
            midi_in: device_option(&self.midi_in),
            midi_out: device_option(&self.midi_out),
            midi_thru: self.midi_thru,
            generate_midi_clock: self.generate_midi_clock,
            enable_realtime_midi: self.enable_realtime_midi,
            midi_input_channel: (self.midi_input_channel >= 0)
                .then_some(self.midi_input_channel as u8),
            plugin_paths: self.plugin_paths().into_iter().map(PathBuf::from).collect(),
            plugin_scan_on_startup: self.plugin_scan_on_startup,
            disabled_instruments: self.disabled_instruments.clone(),
            tempo_min_bpm: self.tempo_min_bpm,
            tempo_max_bpm: self.tempo_max_bpm,
            editing_apps: self.editing_app_list(),
            detect_external_editors: self.detect_external_editors,
            default_track_kind: self.default_track_kind.clone(),
            default_fade_curve: self.default_fade_curve.clone(),
            sync: SyncEffects {
                generate_timecode_device: device_option(&self.sync_generate_device),
                generate_frame_rate: self.sync_generate_frame_rate.parse().unwrap_or(25.0),
                generate_clock_device: device_option(&self.sync_clock_device),
                trigger_device: device_option(&self.sync_trigger_device),
                trigger_frame_rate: self.sync_trigger_frame_rate.parse().unwrap_or(25.0),
            },
            browser_multi_preview: self.browser_multi_preview,
            preview_loop_repeats: self.preview_loop_repeats,
            preview_oneshot_seconds: self.preview_oneshot_seconds,
            preview_tempo_mapped_measures: self.preview_tempo_mapped_measures,
        }
    }
}

/// Grid-spacing choices, reference order.
pub const GRID_SPACINGS: [&str; 13] = [
    "Ruler Marks",
    "Measures",
    "Half Notes",
    "Quarter Notes",
    "Quarter Note Triplets",
    "8th Notes",
    "8th Note Triplets",
    "16th Notes",
    "16th Note Triplets",
    "32nd Notes",
    "32nd Note Triplets",
    "64th Notes",
    "64th Note Triplets",
];

/// Device/port combo: `"(None)"` first (labelled `none_label`), then
/// the caller's list, plus the stored value if it is not listed (so
/// an unplugged device stays visible instead of vanishing).
fn combo_device(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    options: &[String],
    none_label: &str,
    width: f32,
) {
    let selected = if device_option(value).is_none() {
        none_label.to_string()
    } else {
        value.clone()
    };
    ui.style_mut().visuals.widgets.inactive.bg_fill = field();
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = field();
    ui.style_mut().visuals.widgets.hovered.bg_fill = field();
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = field();
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .width(width)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, NO_DEVICE.to_string(), none_label);
            for name in options {
                ui.selectable_value(value, name.clone(), name.as_str());
            }
            if device_option(value).is_some() && !options.iter().any(|o| o == value) {
                let current = value.clone();
                ui.selectable_value(value, current.clone(), format!("{current} (not present)"));
            }
        });
    ui.style_mut().visuals.widgets.inactive.bg_fill = face();
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = face();
    ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = button_hover();
}

/// Folder text field with a Browse button (native folder picker).
fn folder_field(ui: &mut Ui, value: &mut String, width: f32) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        text_field(ui, value, width);
        if dialog_button(ui, "Browse...").clicked() {
            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                *value = dir.to_string_lossy().into_owned();
            }
        }
    });
}

/// Show the tabbed Preferences dialog with live device/instrument
/// lists. `keyboard_ui` is rendered at the bottom of the General tab
/// (in a folded "Keyboard" section, since the captured page has no
/// key-binding editor) so the caller can embed its existing
/// key-binding editor without this module knowing about bindings.
///
/// On [`PrefsAction::Applied`] the caller should `normalize()`,
/// persist the state, and copy [`PrefsState::effects`] into live
/// app state. On [`PrefsAction::RescanPlugins`] rescan the plug-in
/// folders and pass fresh [`PrefsLists::instruments`].
pub fn show_preferences_with(
    ctx: &egui::Context,
    state: &mut PrefsState,
    open: &mut bool,
    lists: &PrefsLists<'_>,
    mut keyboard_ui: impl FnMut(&mut Ui),
) -> PrefsAction {
    if !*open {
        return PrefsAction::None;
    }
    let mut action = PrefsAction::None;
    let mut close = false;
    // Reference 50: ~434x442 dialog, classic tab strip over a
    // sunken page, Default All inside the page at bottom-right,
    // OK/Cancel/Apply below it at bottom-right (all 75x23).
    dialog_window("Preferences", open, 444.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        let labels: Vec<&str> = PrefsTab::ALL.iter().map(|t| t.label()).collect();
        let selected = PrefsTab::ALL
            .iter()
            .position(|t| *t == state.tab)
            .unwrap_or(0);
        if let Some(i) = dialog_tab_bar(ui, &labels, selected) {
            state.tab = PrefsTab::ALL[i];
        }
        sunken_group(ui, |ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(404.0, 292.0),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(292.0)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_min_width(404.0);
                            ui.set_min_height(292.0);
                            match state.tab {
                                PrefsTab::General => prefs_general(ui, state, &mut keyboard_ui),
                                PrefsTab::Audio => prefs_audio(ui, state, lists),
                                PrefsTab::Midi => prefs_midi(ui, state, lists),
                                PrefsTab::Instruments => {
                                    if prefs_instruments(ui, state, lists) {
                                        action = PrefsAction::RescanPlugins;
                                    }
                                }
                                PrefsTab::Video => prefs_video(ui),
                                PrefsTab::Editing => prefs_editing(ui, state),
                                PrefsTab::Sync => prefs_sync(ui, state, lists),
                                PrefsTab::Other => prefs_other(ui, state),
                            }
                        });
                },
            );
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dialog_button(ui, "Default All").clicked() {
                    let tab = state.tab;
                    *state = PrefsState::default();
                    state.tab = tab;
                }
            });
        });
        ui.add_space(6.0);
        let [ok, cancel, apply] = bottom_right_buttons(ui, ["OK", "Cancel", "Apply"]);
        if ok {
            action = PrefsAction::Applied;
            close = true;
        }
        if cancel {
            close = true;
        }
        if apply {
            action = PrefsAction::Applied;
        }
    });
    if esc_pressed(ctx) {
        close = true;
    } else if enter_pressed(ctx) {
        action = PrefsAction::Applied;
        close = true;
    }
    if close {
        *open = false;
    }
    action
}

/// [`show_preferences_with`] with no device/instrument lists (device
/// combos offer only the sentinel plus the stored value).
pub fn show_preferences(
    ctx: &egui::Context,
    state: &mut PrefsState,
    open: &mut bool,
    keyboard_ui: impl FnMut(&mut Ui),
) -> PrefsAction {
    show_preferences_with(ctx, state, open, &PrefsLists::default(), keyboard_ui)
}

/// Video tab as captured (50-preferences-video): the two combos and
/// the Details box are present but disabled, since video is out of
/// scope for this application.
fn prefs_video(ui: &mut Ui) {
    ui.label("Video is out of scope in Alkali; these settings have no effect.");
    let mut frame_numbers = "Frame numbers".to_string();
    let mut monitor = "(None)".to_string();
    egui::Grid::new("prefs-video-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Show source frame numbers on video thumbnails as:");
            ui.add_enabled_ui(false, |ui| {
                combo_plain(
                    ui,
                    "prefs-video-frames",
                    &mut frame_numbers,
                    &["Frame numbers", "Timecode"],
                    170.0,
                );
            });
            ui.end_row();
            ui.label("External monitor device:");
            ui.add_enabled_ui(false, |ui| {
                combo_plain(ui, "prefs-video-monitor", &mut monitor, &["(None)"], 170.0);
            });
            ui.end_row();
        });
    ui.add_space(4.0);
    ui.label("Details:");
    sunken(ui, face(), Margin::symmetric(4, 3), |ui| {
        ui.allocate_exact_size(egui::vec2(388.0, 64.0), egui::Sense::hover());
    });
}

fn prefs_general(ui: &mut Ui, s: &mut PrefsState, keyboard_ui: &mut impl FnMut(&mut Ui)) {
    ui.label("General preferences:");
    // Sunken white list box, ~185px tall in the capture, scrolling
    // for the options below the fold (autosave among them).
    sunken_field(ui, |ui| {
        egui::ScrollArea::vertical()
            .max_height(178.0)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_min_width(388.0);
                ui.spacing_mut().item_spacing.y = 1.0;
                ui.checkbox(
                    &mut s.open_last_project,
                    "Automatically open last project on startup",
                );
                ui.checkbox(&mut s.show_splash, "Show logo splash screen on startup");
                ui.checkbox(&mut s.draw_event_contents, "Draw contents of events");
                ui.checkbox(
                    &mut s.undo_for_fx_params,
                    "Create undos for FX parameter changes",
                );
                ui.checkbox(
                    &mut s.confirm_media_delete,
                    "Confirm media file deletion when still in use",
                );
                ui.checkbox(
                    &mut s.close_media_when_inactive,
                    "Close media files when this is not the active application",
                );
                ui.checkbox(
                    &mut s.close_ports_when_inactive,
                    "Close audio and MIDI ports when this is not the active application",
                );
                ui.checkbox(
                    &mut s.multimedia_keyboard,
                    "Enable multimedia keyboard support",
                );
                ui.checkbox(
                    &mut s.large_render_64bit,
                    "Automatically render large Wave files in 64-bit float format",
                );
                ui.checkbox(
                    &mut s.prompt_region_marker_names,
                    "Prompt for region and marker names if not playing",
                );
                ui.checkbox(&mut s.autosave, "Enable autosave (crash recovery)");
                ui.horizontal(|ui| {
                    ui.add_space(17.0);
                    ui.label("Autosave every (minutes):");
                    ui.add_enabled(
                        s.autosave,
                        egui::DragValue::new(&mut s.autosave_minutes).range(1..=120),
                    );
                });
            });
    });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.checkbox(&mut s.recent_enabled, "Recently used project list:");
        ui.add_enabled(
            s.recent_enabled,
            egui::DragValue::new(&mut s.recent_projects).range(0..=32),
        );
    });
    ui.add_space(4.0);
    ui.label("Temporary files folder:");
    folder_field(ui, &mut s.temp_folder, 313.0);
    // Superset wiring not in the capture, folded away by default.
    egui::CollapsingHeader::new("More options")
        .default_open(false)
        .show(ui, |ui| {
            s.reconcile_theme();
            ui.horizontal(|ui| {
                ui.label("Theme:");
                if combo_str(
                    ui,
                    "prefs-theme-mode",
                    &mut s.theme_mode,
                    &[
                        ("light", "Light"),
                        ("dark", "Dark"),
                        ("auto", "Auto (system)"),
                    ],
                    140.0,
                ) {
                    let mode = s.theme_mode.clone();
                    s.set_theme_mode(&mode);
                }
            });
            ui.horizontal(|ui| {
                ui.label("Undo history depth (0 = unlimited):");
                ui.add(egui::DragValue::new(&mut s.undo_depth).range(0..=10_000));
            });
            ui.horizontal(|ui| {
                ui.label("Grid spacing:");
                combo_plain(ui, "prefs-grid", &mut s.grid, &GRID_SPACINGS, 200.0);
            });
            ui.checkbox(&mut s.snap, "Enable snapping");
            ui.add_enabled_ui(s.snap, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(17.0);
                    ui.checkbox(&mut s.snap_grid_only, "Snap to grid only");
                });
            });
            ui.checkbox(&mut s.ripple_edits, "Ripple edits");
            ui.checkbox(&mut s.lock_envelopes_to_events, "Lock envelopes to events");
        });
    egui::CollapsingHeader::new("Keyboard")
        .default_open(false)
        .show(ui, |ui| keyboard_ui(ui));
}

fn prefs_audio(ui: &mut Ui, s: &mut PrefsState, lists: &PrefsLists<'_>) {
    egui::Grid::new("prefs-audio-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Audio device type:");
            combo_plain(
                ui,
                "prefs-audio-device-type",
                &mut s.audio_device_type,
                &["System default", "ALSA", "JACK", "PulseAudio / PipeWire"],
                190.0,
            );
            ui.end_row();
            for (label, id, value) in [
                (
                    "Default Stereo and Front playback device:",
                    "prefs-playback-device",
                    &mut s.playback_device,
                ),
                (
                    "Default Rear playback device:",
                    "prefs-rear-device",
                    &mut s.rear_device,
                ),
                (
                    "Default Center and LFE playback device:",
                    "prefs-center-device",
                    &mut s.center_lfe_device,
                ),
            ] {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    ui.label(label);
                });
                combo_device(ui, id, value, lists.audio_outputs, "System default", 190.0);
                ui.end_row();
            }
        });
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label("Playback buffering (seconds):");
        ui.add(egui::Slider::new(&mut s.buffer_seconds, 0.05..=2.0).fixed_decimals(2));
    });
    ui.add_space(4.0);
    ui.checkbox(
        &mut s.auto_latency_offset,
        "Automatically detect and offset for hardware recording latency",
    );
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.add_enabled_ui(!s.auto_latency_offset, |ui| {
            ui.label("User recording latency offset (ms):");
            ui.add_sized(
                [60.0, 21.0],
                egui::DragValue::new(&mut s.latency_offset_ms)
                    .range(-1000.0..=1000.0)
                    .speed(0.5)
                    .fixed_decimals(1),
            );
        });
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Open files as loops if between (seconds):");
        ui.add_sized(
            [55.0, 21.0],
            egui::DragValue::new(&mut s.loop_min_seconds)
                .range(0.0..=600.0)
                .speed(0.1)
                .fixed_decimals(1),
        );
        ui.label("and");
        ui.add_sized(
            [55.0, 21.0],
            egui::DragValue::new(&mut s.loop_max_seconds)
                .range(0.0..=3600.0)
                .speed(0.5)
                .fixed_decimals(1),
        );
    });
    ui.add_space(6.0);
    ui.checkbox(
        &mut s.quick_fade_edges,
        "Quick fade edit edges of audio events",
    );
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label("Quick fade time (ms):");
        ui.add_enabled(
            s.quick_fade_edges,
            egui::DragValue::new(&mut s.quick_fade_ms).range(0..=1000),
        );
    });
    // The capture's "Advanced..." button, as a folded section: the
    // record/format wiring that has no place on the captured page.
    egui::CollapsingHeader::new("Advanced...")
        .default_open(false)
        .show(ui, |ui| {
            egui::Grid::new("prefs-audio-advanced-grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Default record device:");
                    combo_device(
                        ui,
                        "prefs-record-device",
                        &mut s.record_device,
                        lists.audio_inputs,
                        "System default",
                        190.0,
                    );
                    ui.end_row();
                    ui.label("Sample rate (Hz):");
                    let mut rate = s.sample_rate as i32;
                    if combo_i32(
                        ui,
                        "prefs-sample-rate",
                        &mut rate,
                        &[22_050, 44_100, 48_000, 88_200, 96_000, 192_000],
                        120.0,
                    ) {
                        s.sample_rate = rate as u32;
                    }
                    ui.end_row();
                    ui.label("Record bit depth:");
                    let mut bits = s.record_bit_depth as i32;
                    if combo_i32(ui, "prefs-bit-depth", &mut bits, &[16, 24, 32], 120.0) {
                        s.record_bit_depth = bits as u32;
                    }
                    ui.end_row();
                    ui.label("Buffer size (frames):");
                    let mut frames = s.buffer_frames as i32;
                    if combo_i32(
                        ui,
                        "prefs-buffer-frames",
                        &mut frames,
                        &[64, 128, 256, 512, 1024, 2048, 4096],
                        120.0,
                    ) {
                        s.buffer_frames = frames as u32;
                    }
                    ui.end_row();
                });
            ui.weak(format!(
                "Playback ring: {} frames",
                s.streaming_ring_frames()
            ));
        });
}

fn prefs_midi(ui: &mut Ui, s: &mut PrefsState, lists: &PrefsLists<'_>) {
    // Reference: two sunken white list boxes with Port / MIDI Thru
    // column headers, ~110px and ~95px tall.
    ui.label("Make these devices available for MIDI track playback and Generate MIDI Clock:");
    sunken_field(ui, |ui| {
        ui.set_min_width(388.0);
        ui.set_min_height(102.0);
        ui.horizontal(|ui| {
            ui.label("Port");
            ui.add_space(196.0);
            ui.label("MIDI Thru From");
        });
        ui.separator();
        ui.horizontal(|ui| {
            combo_device(
                ui,
                "prefs-midi-out",
                &mut s.midi_out,
                lists.midi_outputs,
                NO_DEVICE,
                220.0,
            );
            ui.label(if s.midi_thru {
                device_option(&s.midi_in).unwrap_or_else(|| "(Not Enabled)".to_string())
            } else {
                "(Not Enabled)".to_string()
            });
        });
    });
    ui.add_space(8.0);
    ui.label("Make these devices available for MIDI input:");
    sunken_field(ui, |ui| {
        ui.set_min_width(388.0);
        ui.set_min_height(86.0);
        ui.horizontal(|ui| {
            ui.label("Port");
            ui.add_space(196.0);
            ui.label("MIDI Thru To");
        });
        ui.separator();
        ui.horizontal(|ui| {
            combo_device(
                ui,
                "prefs-midi-in",
                &mut s.midi_in,
                lists.midi_inputs,
                NO_DEVICE,
                220.0,
            );
            ui.label(if s.midi_thru {
                device_option(&s.midi_out).unwrap_or_else(|| "(Not Enabled)".to_string())
            } else {
                "(Not Enabled)".to_string()
            });
        });
    });
    egui::CollapsingHeader::new("More options")
        .default_open(false)
        .show(ui, |ui| {
            ui.checkbox(&mut s.midi_thru, "Enable MIDI thru");
            ui.checkbox(
                &mut s.generate_midi_clock,
                "Generate MIDI clock on playback devices",
            );
            ui.checkbox(&mut s.enable_realtime_midi, "Enable real-time MIDI");
            ui.horizontal(|ui| {
                ui.label("Live input channel:");
                let mut channel = s.midi_input_channel + 1;
                if combo_i32(
                    ui,
                    "prefs-midi-channel",
                    &mut channel,
                    &[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16],
                    80.0,
                ) {
                    s.midi_input_channel = channel - 1;
                }
                ui.weak("(0 = Omni)");
            });
        });
}

/// Returns true when Refresh was pressed (caller rescans).
fn prefs_instruments(ui: &mut Ui, s: &mut PrefsState, lists: &PrefsLists<'_>) -> bool {
    egui::Grid::new("prefs-instruments-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.label("Default instrument search folder:");
            folder_field(ui, &mut s.plugin_path, 150.0);
            ui.end_row();
            ui.label("Alternate search folder 1:");
            folder_field(ui, &mut s.plugin_path_alt1, 150.0);
            ui.end_row();
            ui.label("Alternate search folder 2:");
            folder_field(ui, &mut s.plugin_path_alt2, 150.0);
            ui.end_row();
        });
    ui.add_space(6.0);
    ui.label("Select instruments to be available as soft synths:");
    sunken_field(ui, |ui| {
        ui.set_min_width(388.0);
        ui.set_min_height(142.0);
        egui::Grid::new("prefs-instruments-list")
            .num_columns(4)
            .spacing([8.0, 2.0])
            .show(ui, |ui| {
                ui.label("");
                ui.label("Name");
                ui.label("Vendor");
                ui.label("Location");
                ui.end_row();
                if lists.instruments.is_empty() {
                    ui.label("");
                    ui.weak("(none found)");
                    ui.label("");
                    ui.label("");
                    ui.end_row();
                }
                for inst in lists.instruments {
                    let mut enabled = s.instrument_enabled(&inst.name);
                    if ui.checkbox(&mut enabled, "").changed() {
                        s.set_instrument_enabled(&inst.name, enabled);
                    }
                    ui.label(&inst.name);
                    ui.label(&inst.vendor);
                    ui.weak(&inst.location);
                    ui.end_row();
                }
            });
    });
    ui.checkbox(
        &mut s.plugin_scan_on_startup,
        "Scan for instruments on startup",
    );
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        dialog_button(ui, "Refresh").clicked()
    })
    .inner
}

fn prefs_editing(ui: &mut Ui, s: &mut PrefsState) {
    ui.horizontal(|ui| {
        ui.label("Project tempo range (40 to 300 BPM):");
        ui.add_sized(
            [55.0, 21.0],
            egui::DragValue::new(&mut s.tempo_min_bpm)
                .range(40.0..=300.0)
                .speed(1.0)
                .fixed_decimals(0),
        );
        ui.label("to");
        ui.add_sized(
            [55.0, 21.0],
            egui::DragValue::new(&mut s.tempo_max_bpm)
                .range(40.0..=300.0)
                .speed(1.0)
                .fixed_decimals(0),
        );
    });
    for i in 0..3 {
        ui.add_space(8.0);
        ui.label(format!("Editing application {}:", i + 1));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            text_field(ui, &mut s.editing_apps[i], 313.0);
            if dialog_button(ui, "Browse...").clicked() {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    s.editing_apps[i] = path.to_string_lossy().into_owned();
                    if s.editing_app_names[i].trim().is_empty() {
                        if let Some(stem) = path.file_stem() {
                            s.editing_app_names[i] = stem.to_string_lossy().into_owned();
                        }
                    }
                }
            }
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.add_space(84.0);
            ui.label("Name:");
            text_field(ui, &mut s.editing_app_names[i], 190.0);
            let has_app =
                !s.editing_apps[i].trim().is_empty() || !s.editing_app_names[i].trim().is_empty();
            if dialog_button_enabled(ui, has_app, "Clear").clicked() {
                s.editing_apps[i].clear();
                s.editing_app_names[i].clear();
            }
        });
    }
    ui.add_space(8.0);
    ui.checkbox(
        &mut s.detect_external_editors,
        "Check for installed external editors",
    );
    egui::CollapsingHeader::new("More options")
        .default_open(false)
        .show(ui, |ui| {
            egui::Grid::new("prefs-editing-grid")
                .num_columns(2)
                .spacing([8.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Default track type:");
                    combo_str(
                        ui,
                        "prefs-default-track-kind",
                        &mut s.default_track_kind,
                        &[
                            ("loop", "Loop"),
                            ("oneshot", "One-shot"),
                            ("beatmapped", "Tempo-mapped"),
                            ("midi", "MIDI"),
                        ],
                        160.0,
                    );
                    ui.end_row();
                    ui.label("Default envelope fade curve:");
                    combo_plain(
                        ui,
                        "prefs-default-fade-curve",
                        &mut s.default_fade_curve,
                        &["smooth", "linear", "fast", "slow", "sharp", "hold"],
                        160.0,
                    );
                    ui.end_row();
                });
        });
}

fn prefs_sync(ui: &mut Ui, s: &mut PrefsState, lists: &PrefsLists<'_>) {
    ui.label(
        "The MIDI Timecode generate device can't be shared with MIDI playback \
         devices. If no devices are displayed in the field below, check the MIDI page and \
         deselect the device you want to use for Timecode generation.",
    );
    ui.add_space(8.0);
    ui.label("Generate MIDI Timecode settings:");
    egui::Grid::new("prefs-sync-gen-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label("Output device:");
            });
            combo_device(
                ui,
                "prefs-sync-generate-device",
                &mut s.sync_generate_device,
                lists.midi_outputs,
                NO_DEVICE,
                220.0,
            );
            ui.end_row();
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled_ui(device_option(&s.sync_generate_device).is_some(), |ui| {
                    ui.label("Frame rate:");
                });
            });
            ui.add_enabled_ui(device_option(&s.sync_generate_device).is_some(), |ui| {
                combo_plain(
                    ui,
                    "prefs-sync-generate-rate",
                    &mut s.sync_generate_frame_rate,
                    &["24", "25", "29.97", "30"],
                    220.0,
                );
            });
            ui.end_row();
        });
    ui.add_space(8.0);
    ui.label("Generate MIDI Clock settings:");
    ui.horizontal(|ui| {
        ui.add_space(14.0);
        ui.label("Output device:");
        combo_device(
            ui,
            "prefs-sync-clock-device",
            &mut s.sync_clock_device,
            lists.midi_outputs,
            NO_DEVICE,
            220.0,
        );
    });
    ui.add_space(8.0);
    ui.label("Trigger from MIDI Timecode settings:");
    egui::Grid::new("prefs-sync-trigger-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label("Input device:");
            });
            combo_device(
                ui,
                "prefs-sync-trigger-device",
                &mut s.sync_trigger_device,
                lists.midi_inputs,
                NO_DEVICE,
                220.0,
            );
            ui.end_row();
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.add_enabled_ui(device_option(&s.sync_trigger_device).is_some(), |ui| {
                    ui.label("Frame rate:");
                });
            });
            ui.add_enabled_ui(device_option(&s.sync_trigger_device).is_some(), |ui| {
                combo_plain(
                    ui,
                    "prefs-sync-trigger-rate",
                    &mut s.sync_trigger_frame_rate,
                    &["24", "25", "29.97", "30"],
                    220.0,
                );
            });
            ui.end_row();
        });
}

fn prefs_other(ui: &mut Ui, s: &mut PrefsState) {
    ui.horizontal(|ui| {
        ui.label("Envelope color preference for:");
        combo_plain(
            ui,
            "prefs-envelope-target",
            &mut s.envelope_color_target,
            &ENVELOPE_TARGETS,
            190.0,
        );
    });
    let idx = ENVELOPE_TARGETS
        .iter()
        .position(|t| *t == s.envelope_color_target)
        .unwrap_or(0);
    ui.add_space(6.0);
    // Capture layout: Default/Custom radios and the colour swatch
    // on the left, Red/Green/Blue sliders on the right.
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.radio_value(&mut s.envelope_color_custom[idx], false, "Default");
            ui.radio_value(&mut s.envelope_color_custom[idx], true, "Custom:");
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(17.0);
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(90.0, 28.0), egui::Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    CornerRadius::ZERO,
                    s.envelope_color(ENVELOPE_TARGETS[idx]),
                );
                ui.painter().rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, border()),
                    egui::StrokeKind::Inside,
                );
            });
        });
        ui.add_space(24.0);
        ui.vertical(|ui| {
            ui.add_enabled_ui(s.envelope_color_custom[idx], |ui| {
                for (i, name) in ["Red:", "Green:", "Blue:"].iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.add_sized([38.0, 21.0], egui::Label::new(*name));
                        ui.add(egui::Slider::new(&mut s.envelope_colors[idx][i], 0..=255));
                    });
                }
            });
        });
    });
    ui.add_space(10.0);
    ui.separator();
    ui.add_space(6.0);
    ui.checkbox(
        &mut s.browser_multi_preview,
        "Enable multiple-selection preview in Explorer window",
    );
    egui::Grid::new("prefs-other-grid")
        .num_columns(2)
        .spacing([8.0, 6.0])
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label("Number of times to repeat each Loop:");
            });
            ui.add_sized(
                [55.0, 21.0],
                egui::DragValue::new(&mut s.preview_loop_repeats).range(1..=64),
            );
            ui.end_row();
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label("Seconds of each One-Shot to play:");
            });
            ui.add_sized(
                [55.0, 21.0],
                egui::DragValue::new(&mut s.preview_oneshot_seconds).range(1..=600),
            );
            ui.end_row();
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                ui.label("Number of Beatmapped measures to play:");
            });
            ui.add_sized(
                [55.0, 21.0],
                egui::DragValue::new(&mut s.preview_tempo_mapped_measures).range(1..=256),
            );
            ui.end_row();
        });
}

// ---------------------------------------------------------------------
// Render As
// ---------------------------------------------------------------------

/// Render formats offered by the dialog: `(value, label)`. `value` is
/// the file extension without the dot.
pub const RENDER_FORMATS: [(&str, &str); 6] = [
    ("wav", "Wave (*.wav)"),
    ("flac", "FLAC (*.flac)"),
    ("mp3", "MP3 Audio (*.mp3)"),
    ("ogg", "Ogg Opus (*.opus)"),
    ("aiff", "AIFF (*.aif)"),
    ("opus", "Opus (*.opus)"),
];

/// Default description text for a render format value.
pub fn render_format_description(format: &str) -> &'static str {
    match format {
        "flac" => "Render lossless FLAC audio.",
        "mp3" => "Render MP3 audio.",
        "ogg" => "Render Ogg Opus audio (.opus).",
        "aiff" => "Render AIFF audio.",
        "opus" => "Render Opus audio.",
        _ => "Render 44,100 Hz, 16 Bit, Stereo PCM wave file.",
    }
}

/// State for the Render As dialog.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderAsState {
    /// File name without extension (the extension follows `format`).
    pub filename: String,
    /// One of the [`RENDER_FORMATS`] values: wav/flac/mp3/ogg/aiff/opus.
    pub format: String,
    pub template: String,
    pub description: String,
    /// Render loop region only.
    pub loop_only: bool,
    /// Save project markers with the media file.
    pub markers: bool,
    /// Save each track as a separate file.
    pub separate_tracks: bool,
    /// Folder the render is saved into ("" = current folder).
    pub folder: String,
    /// Video options from the reference dialog; audio renders leave
    /// them disabled (video is out of scope for this DAW).
    pub stretch_video: bool,
    pub fast_video_resize: bool,
    /// About... toggles the format description readout.
    pub about_shown: bool,
}

impl Default for RenderAsState {
    fn default() -> Self {
        Self {
            filename: "Untitled".to_string(),
            format: "wav".to_string(),
            template: "Default Template".to_string(),
            description: render_format_description("wav").to_string(),
            loop_only: false,
            markers: true,
            separate_tracks: false,
            folder: String::new(),
            stretch_video: false,
            fast_video_resize: false,
            about_shown: false,
        }
    }
}

impl RenderAsState {
    /// File extension for the chosen format (AIFF renders as `.aif`).
    pub fn extension(&self) -> &'static str {
        match self.format.as_str() {
            "flac" => "flac",
            "mp3" => "mp3",
            // Opus bytes must not be named .ogg (players expect Vorbis).
            "ogg" => "opus",
            "aiff" => "aif",
            "opus" => "opus",
            _ => "wav",
        }
    }

    /// `filename` with the format's extension appended (an existing
    /// matching extension is not duplicated).
    pub fn file_name_with_extension(&self) -> String {
        let ext = self.extension();
        let name = self.filename.trim();
        let stem = match name.rsplit_once('.') {
            Some((stem, e))
                if ["wav", "flac", "mp3", "ogg", "opus", "aif", "aiff"]
                    .iter()
                    .any(|k| e.eq_ignore_ascii_case(k)) =>
            {
                stem
            }
            _ => name,
        };
        format!("{stem}.{ext}")
    }
}

/// What the user did in the Render As dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderAction {
    Save,
    Cancel,
}

/// Show the Render As dialog. Returns `Some(action)` on the frame the
/// user presses Save or Cancel (both close the dialog), else `None`.
/// Save is disabled while the file name is blank. Changing the format
/// refreshes the description to that format's default text.
pub fn show_render_as(
    ctx: &egui::Context,
    state: &mut RenderAsState,
    open: &mut bool,
) -> Option<RenderAction> {
    if !*open {
        return None;
    }
    let mut action = None;
    // Reference 51: ~422px wide save dialog; Save/Cancel/Custom.../
    // About... form a 75x23 column at the right, aligned with the
    // File name / Save as type / Template / Description rows.
    dialog_window("Render As", open, 430.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.label("Save in:");
            folder_field(ui, &mut state.folder, 252.0);
        });
        ui.add_space(6.0);
        // File list for the save folder, as in the reference dialog.
        let dir = if state.folder.trim().is_empty() {
            std::path::PathBuf::from(".")
        } else {
            std::path::PathBuf::from(state.folder.trim())
        };
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        sunken_field(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(104.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(402.0);
                    ui.set_min_height(104.0);
                    ui.horizontal(|ui| {
                        ui.label("Name");
                        ui.add_space(226.0);
                        ui.label("Date modified");
                    });
                    if names.len() > 50 {
                        ui.weak(format!("(showing 50 of {} entries)", names.len()));
                    }
                    for name in names.iter().take(50) {
                        let is_dir = dir.join(name).is_dir();
                        let modified = std::fs::metadata(dir.join(name))
                            .and_then(|m| m.modified())
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| format_modified_date(d.as_secs()))
                            .unwrap_or_default();
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    !is_dir,
                                    egui::Button::selectable(state.filename == *name, name)
                                        .min_size(egui::vec2(252.0, 15.0)),
                                )
                                .clicked()
                            {
                                state.filename = name
                                    .rsplit_once('.')
                                    .map(|(stem, _)| stem.to_string())
                                    .unwrap_or_else(|| name.clone());
                            }
                            ui.label(modified);
                        });
                    }
                });
        });
        ui.add_space(8.0);
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                egui::Grid::new("render-as-grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("File name:");
                        let resp = text_field(ui, &mut state.filename, 235.0);
                        focus_once(ui.ctx(), "render-as", &resp);
                        ui.end_row();

                        ui.label("Save as type:");
                        if combo_str(
                            ui,
                            "render-format",
                            &mut state.format,
                            &RENDER_FORMATS,
                            235.0,
                        ) {
                            state.description =
                                render_format_description(&state.format).to_string();
                        }
                        ui.end_row();

                        ui.label("Template:");
                        combo_plain(
                            ui,
                            "render-template",
                            &mut state.template,
                            &[
                                "Default Template",
                                "44,100 Hz, 16 Bit, Stereo",
                                "48,000 Hz, 16 Bit, Stereo",
                                "44,100 Hz, 24 Bit, Stereo",
                                "48,000 Hz, 24 Bit, Stereo",
                                "96,000 Hz, 24 Bit, Stereo",
                            ],
                            235.0,
                        );
                        ui.end_row();

                        ui.label("Description:");
                        ui.add(
                            egui::TextEdit::multiline(&mut state.description)
                                .desired_width(235.0)
                                .desired_rows(2)
                                .background_color(field()),
                        );
                        ui.end_row();
                    });
                ui.add_space(6.0);
                ui.checkbox(&mut state.loop_only, "Render loop region only");
                ui.checkbox(&mut state.markers, "Save project markers with media file");
                ui.checkbox(
                    &mut state.separate_tracks,
                    "Save each track as a separate file",
                );
                ui.add_enabled(
                    false,
                    egui::Checkbox::new(
                        &mut state.stretch_video,
                        "Stretch video to fill output frame (do not letterbox)",
                    ),
                );
                ui.add_enabled(
                    false,
                    egui::Checkbox::new(&mut state.fast_video_resize, "Fast video resizing"),
                );
            });
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let can_save = !state.filename.trim().is_empty();
                if dialog_button_enabled(ui, can_save, "Save").clicked() {
                    action = Some(RenderAction::Save);
                }
                if dialog_button(ui, "Cancel").clicked() {
                    action = Some(RenderAction::Cancel);
                }
                ui.add_space(21.0);
                if dialog_button(ui, "Custom...").clicked() {
                    // Cycle template presets; the description follows.
                    let presets = [
                        "Default Template",
                        "44,100 Hz, 16 Bit, Stereo",
                        "48,000 Hz, 16 Bit, Stereo",
                        "44,100 Hz, 24 Bit, Stereo",
                        "48,000 Hz, 24 Bit, Stereo",
                        "96,000 Hz, 24 Bit, Stereo",
                    ];
                    let idx = presets
                        .iter()
                        .position(|p| *p == state.template)
                        .unwrap_or(0);
                    state.template = presets[(idx + 1) % presets.len()].to_string();
                    state.description = format!("Render {}", state.template);
                }
                if dialog_button(ui, "About...").clicked() {
                    state.about_shown = !state.about_shown;
                    state.description = render_format_description(&state.format).to_string();
                }
            });
        });
    });
    if action.is_none() && esc_pressed(ctx) {
        action = Some(RenderAction::Cancel);
    } else if action.is_none() && enter_pressed(ctx) && !state.filename.trim().is_empty() {
        action = Some(RenderAction::Save);
    }
    if action.is_some() {
        *open = false;
        clear_focus_once(ctx, "render-as");
    }
    action
}

/// `M/D/YYYY` for a Unix timestamp, for the Render As file list's
/// Date modified column (no date crate in the manifest).
fn format_modified_date(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    // Civil-from-days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{m}/{d}/{y}")
}

// ---------------------------------------------------------------------
// Record
// ---------------------------------------------------------------------

/// State for the Record dialog. The reference dialog has no count-in
/// or punch controls; both are included here (defaulting to off, so
/// the default behaviour matches the reference: recording starts
/// immediately from the project start or the given position).
#[derive(Clone, Debug, PartialEq)]
pub struct RecordState {
    /// Record type: false = Audio, true = MIDI.
    pub midi: bool,
    /// Take file name (no folder). Kept in sync with
    /// [`RecordState::take_file_name`] when Start is pressed.
    pub filename: String,
    pub folder: String,
    /// Take naming template; `{track}`, `{project}` and `{n}`
    /// (take number) are substituted. Empty = use `filename` as-is.
    pub take_template: String,
    pub take_number: u32,
    /// Name of the track being recorded onto (for `{track}`).
    pub track_name: String,
    /// Record from start of project (true) or from `position`.
    pub from_start: bool,
    /// Start position as a measure.beat.tick string, e.g. "5.1.000".
    pub position: String,
    /// Count-in length in bars before recording starts (0 = none).
    pub count_in_bars: u32,
    /// Punch recording: only `punch_in_beat..punch_out_beat` (in
    /// timeline beats) is kept from the take.
    pub punch_enabled: bool,
    pub punch_in_beat: f64,
    pub punch_out_beat: f64,
    /// Make the new track follow project tempo (tempo-mapped track).
    pub beatmapped: bool,
    pub monitor: bool,
    /// Record device name; "(None)" = system default / unselected.
    /// For MIDI recording this holds the MIDI input port name.
    pub device: String,
    /// Input channel selection: "stereo", "left", "right" or "mono"
    /// (mix). Ignored for MIDI.
    pub input_channel: String,
    pub sample_rate: u32,
    pub bit_depth: u32,
    /// Free-space readout for `folder`, filled in by the caller.
    pub free_space: String,
    /// Elapsed recording time readout, filled in by the caller.
    pub time_recorded: String,
    /// True between Start and Stop (set by the dialog; the caller
    /// may also clear it when the take ends on its own, e.g. at the
    /// punch-out point).
    pub recording: bool,
    /// Input levels 0.0..=1.0 for the L/R meter. Updated by
    /// [`show_record_full`] from the passed-in levels each frame.
    pub level: f32,
    pub level_r: f32,
    /// Peak-hold levels for the meter, decayed by the dialog.
    pub peak_l: f32,
    pub peak_r: f32,
}

impl Default for RecordState {
    fn default() -> Self {
        Self {
            midi: false,
            filename: "Record Take 1".to_string(),
            folder: String::new(),
            take_template: "Record Take {n}".to_string(),
            take_number: 1,
            track_name: "Record".to_string(),
            from_start: false,
            position: "1.1.000".to_string(),
            count_in_bars: 0,
            punch_enabled: false,
            punch_in_beat: 0.0,
            punch_out_beat: 8.0,
            beatmapped: true,
            monitor: true,
            device: NO_DEVICE.to_string(),
            input_channel: "stereo".to_string(),
            sample_rate: 44_100,
            bit_depth: 16,
            free_space: String::new(),
            time_recorded: "00:00:00".to_string(),
            recording: false,
            level: 0.0,
            level_r: 0.0,
            peak_l: 0.0,
            peak_r: 0.0,
        }
    }
}

/// Live lists/levels the caller passes to [`show_record_full`].
/// `input_devices` comes from the engine's input enumeration
/// (`list_input_devices`, mapping `DeviceInfo::name`),
/// `midi_inputs` from the caller's MIDI port enumeration, and
/// `level_l`/`level_r` from the recorder's meter (0.0..=1.0).
#[derive(Clone, Copy)]
pub struct RecordLists<'a> {
    pub input_devices: &'a [String],
    pub midi_inputs: &'a [String],
    pub level_l: f32,
    pub level_r: f32,
    pub project_name: &'a str,
    /// Beats per measure, for position parsing and count-in length.
    pub beats_per_measure: f64,
}

impl Default for RecordLists<'_> {
    fn default() -> Self {
        Self {
            input_devices: &[],
            midi_inputs: &[],
            level_l: 0.0,
            level_r: 0.0,
            project_name: "",
            beats_per_measure: 4.0,
        }
    }
}

/// What the user did in the Record dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordAction {
    /// Start pressed: begin recording per [`RecordState::plan`].
    /// The dialog stays open (Stop/Cancel remain available) unless
    /// the caller closes it.
    Start,
    /// Stop pressed: finish and keep the take; dialog closes.
    Stop,
    /// Cancel pressed: discard (stopping first if recording);
    /// dialog closes.
    Cancel,
}

/// Validated recording setup derived from [`RecordState`] by
/// [`RecordState::plan`]; everything the caller needs to start the
/// recorder without re-parsing dialog fields.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordPlan {
    pub midi: bool,
    /// `None` = system default input / unselected MIDI port.
    pub device: Option<String>,
    pub input_channel: String,
    pub sample_rate: u32,
    pub bit_depth: u32,
    /// Timeline beat recording starts at (0 = project start).
    pub start_beat: f64,
    /// Count-in length in beats before `start_beat` (play the
    /// metronome/project for this long first; may start before 0,
    /// in which case the caller pads with metronome-only bars).
    pub count_in_beats: f64,
    /// Kept region in timeline beats when punch is enabled.
    pub punch: Option<(f64, f64)>,
    pub beatmapped: bool,
    pub monitor: bool,
    /// Take file name (template expanded, no folder/extension
    /// munging beyond what the template contains).
    pub file_name: String,
    /// Full output path: `folder` joined with `file_name`
    /// (just `file_name` when no folder is set).
    pub output_path: PathBuf,
}

/// Expand a take naming template: `{track}`, `{project}` and `{n}`
/// are substituted; unknown placeholders are left as-is.
pub fn expand_take_template(template: &str, track: &str, project: &str, n: u32) -> String {
    template
        .replace("{track}", track)
        .replace("{project}", project)
        .replace("{n}", &n.to_string())
}

/// Parse a measure.beat.tick position ("5.1.000", ticks are
/// thousandths of a beat) into timeline beats. Measure and beat are
/// 1-based. A bare number is taken as a beat count.
pub fn parse_position_beats(position: &str, beats_per_measure: f64) -> Result<f64, String> {
    let text = position.trim();
    if text.is_empty() {
        return Err("position is empty".to_string());
    }
    let parts: Vec<&str> = text.split('.').collect();
    match parts.len() {
        // Bare beat count, integer or decimal ("12", "12.5").
        1 | 2 => text
            .parse::<f64>()
            .map_err(|_| format!("invalid position {position:?}")),
        3 => {
            let measure: f64 = parts[0]
                .parse()
                .map_err(|_| format!("invalid measure in {position:?}"))?;
            let beat: f64 = parts[1]
                .parse()
                .map_err(|_| format!("invalid beat in {position:?}"))?;
            let ticks: f64 = parts[2]
                .parse()
                .map_err(|_| format!("invalid ticks in {position:?}"))?;
            if measure < 1.0 || beat < 1.0 || !(0.0..1000.0).contains(&ticks) {
                return Err(format!("position {position:?} is out of range"));
            }
            Ok((measure - 1.0) * beats_per_measure.max(1.0) + (beat - 1.0) + ticks / 1000.0)
        }
        _ => Err(format!(
            "position {position:?} should look like measure.beat.tick"
        )),
    }
}

/// Format timeline beats as a measure.beat.tick position string.
pub fn format_position_beats(beats: f64, beats_per_measure: f64) -> String {
    let bpm = beats_per_measure.max(1.0);
    let beats = beats.max(0.0);
    let measure = (beats / bpm).floor();
    let within = beats - measure * bpm;
    let beat = within.floor();
    let ticks = ((within - beat) * 1000.0).round() as i64;
    if ticks >= 1000 {
        return format_position_beats(beats + 0.001, beats_per_measure);
    }
    format!("{}.{}.{:03}", measure as i64 + 1, beat as i64 + 1, ticks)
}

impl RecordState {
    /// Take file name from the template (or `filename` when the
    /// template is blank).
    pub fn take_file_name(&self, project_name: &str) -> String {
        if self.take_template.trim().is_empty() {
            self.filename.trim().to_string()
        } else {
            expand_take_template(
                self.take_template.trim(),
                if self.track_name.trim().is_empty() {
                    "Record"
                } else {
                    self.track_name.trim()
                },
                project_name,
                self.take_number,
            )
        }
    }

    /// Validate the dialog fields into a [`RecordPlan`].
    pub fn plan(&self, beats_per_measure: f64, project_name: &str) -> Result<RecordPlan, String> {
        let file_name = self.take_file_name(project_name);
        if file_name.is_empty() {
            return Err("take file name is empty".to_string());
        }
        if file_name.contains(['/', '\\']) {
            return Err("take file name must not contain a path separator".to_string());
        }
        let start_beat = if self.from_start {
            0.0
        } else {
            parse_position_beats(&self.position, beats_per_measure)?
        };
        let punch = if self.punch_enabled {
            if self.punch_out_beat <= self.punch_in_beat {
                return Err("punch-out beat must be after punch-in beat".to_string());
            }
            if self.punch_in_beat < 0.0 {
                return Err("punch-in beat must not be negative".to_string());
            }
            Some((self.punch_in_beat, self.punch_out_beat))
        } else {
            None
        };
        let output_path = if self.folder.trim().is_empty() {
            PathBuf::from(&file_name)
        } else {
            PathBuf::from(self.folder.trim()).join(&file_name)
        };
        Ok(RecordPlan {
            midi: self.midi,
            device: device_option(&self.device),
            input_channel: self.input_channel.clone(),
            sample_rate: self.sample_rate,
            bit_depth: self.bit_depth,
            start_beat,
            count_in_beats: self.count_in_bars as f64 * beats_per_measure.max(1.0),
            punch,
            beatmapped: self.beatmapped,
            monitor: self.monitor,
            file_name,
            output_path,
        })
    }
}

/// Stereo L/R meter with dB scale and peak-hold ticks, classic
/// green/yellow/red segments on dark.
fn record_meter(ui: &mut Ui, level_l: f32, level_r: f32, peak_l: f32, peak_r: f32) {
    // Reference 52: two narrow bars with the dB scale (-Inf. at the
    // top, then 3/9/.../57) printed between them.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(58.0, 252.0), egui::Sense::hover());
    let painter = ui.painter();
    let bar_w = 9.0;
    let bars = [
        (rect.left() + 2.0, level_l, peak_l),
        (rect.right() - 2.0 - bar_w, level_r, peak_r),
    ];
    for (x, level, peak) in bars {
        let bar = egui::Rect::from_min_size(
            egui::pos2(x, rect.top() + 14.0),
            egui::vec2(bar_w, rect.height() - 28.0),
        );
        painter.rect_filled(
            bar,
            CornerRadius::ZERO,
            if is_dark() {
                palette().meter_unlit
            } else {
                Color32::from_gray(96)
            },
        );
        let level = level.clamp(0.0, 1.0);
        let segments = 28;
        for seg in 0..segments {
            let frac = (seg + 1) as f32 / segments as f32;
            if frac > level {
                break;
            }
            let seg_h = bar.height() / segments as f32;
            let y = bar.bottom() - (seg + 1) as f32 * seg_h;
            let colour = if frac > 0.92 {
                Color32::from_rgb(220, 40, 40)
            } else if frac > 0.75 {
                Color32::from_rgb(230, 200, 40)
            } else {
                Color32::from_rgb(0, 200, 85)
            };
            painter.rect_filled(
                egui::Rect::from_min_size(
                    egui::pos2(x + 1.0, y + 1.0),
                    egui::vec2(bar_w - 2.0, seg_h - 2.0),
                ),
                CornerRadius::ZERO,
                colour,
            );
        }
        let peak = peak.clamp(0.0, 1.0);
        if peak > 0.0 {
            let y = bar.bottom() - bar.height() * peak;
            painter.line_segment(
                [egui::pos2(x, y), egui::pos2(x + bar_w, y)],
                Stroke::new(2.0_f32, Color32::WHITE),
            );
        }
        painter.rect_stroke(
            bar,
            CornerRadius::ZERO,
            Stroke::new(1.0_f32, border()),
            egui::StrokeKind::Inside,
        );
    }
    let font = egui::FontId::proportional(9.0);
    let cx = rect.center().x;
    painter.text(
        egui::pos2(cx, rect.top() + 5.0),
        egui::Align2::CENTER_CENTER,
        "-Inf.",
        font.clone(),
        text(),
    );
    for (i, label) in ["3", "9", "15", "21", "27", "33", "39", "45", "51", "57"]
        .iter()
        .enumerate()
    {
        let y = rect.top() + 26.0 + i as f32 * 22.5;
        painter.text(
            egui::pos2(cx, y),
            egui::Align2::CENTER_CENTER,
            label,
            font.clone(),
            text(),
        );
    }
}

/// Show the full Record dialog with device lists and live meter
/// levels passed in. Returns `Some(action)` on the frame the user
/// presses Start, Stop or Cancel. Start leaves the dialog open with
/// `state.recording == true` (the caller starts the recorder from
/// [`RecordState::plan`] and keeps feeding levels); Stop and Cancel
/// close it. While recording, the setup fields are disabled.
pub fn show_record_full(
    ctx: &egui::Context,
    state: &mut RecordState,
    open: &mut bool,
    lists: &RecordLists<'_>,
) -> Option<RecordAction> {
    if !*open {
        return None;
    }
    state.level = lists.level_l.clamp(0.0, 1.0);
    state.level_r = lists.level_r.clamp(0.0, 1.0);
    state.peak_l = (state.peak_l * 0.98).max(state.level);
    state.peak_r = (state.peak_r * 0.98).max(state.level_r);
    let mut action = None;
    let mut close = false;
    // Reference 52: ~540x340, meter at the left, Start/Cancel as a
    // 75x23 column at the top-right, Monitor/Attributes/Change...
    // along the bottom.
    dialog_window("Record", open, 524.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal_top(|ui| {
            record_meter(ui, state.level, state.level_r, state.peak_l, state.peak_r);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_min_width(362.0);
                ui.add_enabled_ui(!state.recording, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Record type:");
                        ui.add_space(18.0);
                        ui.radio_value(&mut state.midi, false, "Audio");
                        ui.add_space(18.0);
                        ui.radio_value(&mut state.midi, true, "MIDI");
                    });
                    ui.add_space(4.0);
                    egui::Grid::new("record-grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("File name:");
                            let name_resp = text_field(ui, &mut state.filename, 272.0);
                            focus_once(ui.ctx(), "record", &name_resp);
                            if name_resp.changed() {
                                // An edited name wins over the take template.
                                state.take_template.clear();
                            }
                            ui.end_row();
                            ui.label("Record folder:");
                            folder_field(ui, &mut state.folder, 191.0);
                            ui.end_row();
                            ui.label("Free space:");
                            ui.label(if state.free_space.is_empty() {
                                "—"
                            } else {
                                state.free_space.as_str()
                            });
                            ui.end_row();
                            ui.label("Time recorded:");
                            ui.label(state.time_recorded.as_str());
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.label("Record from:");
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.radio_value(&mut state.from_start, true, "Start of project");
                    });
                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.radio_value(&mut state.from_start, false, "Position:");
                        ui.add_enabled(
                            !state.from_start,
                            egui::TextEdit::singleline(&mut state.position)
                                .desired_width(75.0)
                                .min_size(egui::vec2(75.0, 21.0))
                                .background_color(field()),
                        );
                    });
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut state.beatmapped,
                        "Make new track follow project tempo (tempo-mapped track)",
                    );
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label("Record device:");
                        if state.midi {
                            combo_device(
                                ui,
                                "record-midi-device",
                                &mut state.device,
                                lists.midi_inputs,
                                NO_DEVICE,
                                272.0,
                            );
                        } else {
                            combo_device(
                                ui,
                                "record-audio-device",
                                &mut state.device,
                                lists.input_devices,
                                NO_DEVICE,
                                272.0,
                            );
                        }
                    });
                });
                let no_device = if state.midi {
                    lists.midi_inputs.is_empty()
                } else {
                    lists.input_devices.is_empty()
                } && state.device == NO_DEVICE;
                if no_device {
                    ui.colored_label(
                        error_text(),
                        if state.midi {
                            "No MIDI input device found — connect one, then reopen Record."
                        } else {
                            "No input device found — connect a microphone/interface, then reopen Record."
                        },
                    );
                }
                if let Err(err) = state.plan(lists.beats_per_measure, lists.project_name) {
                    ui.colored_label(error_text(), err);
                }
                if state.recording {
                    ui.colored_label(error_text(), "Recording...");
                }
            });
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let no_device = if state.midi {
                    lists.midi_inputs.is_empty()
                } else {
                    lists.input_devices.is_empty()
                } && state.device == NO_DEVICE;
                let valid = !no_device
                    && state
                        .plan(lists.beats_per_measure, lists.project_name)
                        .is_ok();
                if state.recording {
                    if dialog_button(ui, "Stop").clicked() {
                        state.recording = false;
                        action = Some(RecordAction::Stop);
                        close = true;
                    }
                } else if dialog_button_enabled(ui, valid, "Start").clicked() {
                    state.filename = state.take_file_name(lists.project_name);
                    state.recording = true;
                    state.peak_l = 0.0;
                    state.peak_r = 0.0;
                    action = Some(RecordAction::Start);
                }
                if dialog_button(ui, "Cancel").clicked() {
                    state.recording = false;
                    action = Some(RecordAction::Cancel);
                    close = true;
                }
            });
        });
        ui.add_space(4.0);
        // Bottom row as captured: Monitor at the left, Attributes,
        // and the Change... button at the bottom-right. Change...
        // toggles the format/input/take section below the row.
        let change_id = egui::Id::new("record-change-open");
        let mut change_open = ui
            .ctx()
            .data(|d| d.get_temp::<bool>(change_id).unwrap_or(false));
        ui.horizontal(|ui| {
            ui.add_enabled_ui(!state.recording, |ui| {
                ui.checkbox(&mut state.monitor, "Monitor");
            });
            ui.add_space(18.0);
            ui.label("Attributes:");
            ui.add_space(18.0);
            ui.label(format!(
                "{}, {} Bit",
                group_thousands(state.sample_rate),
                state.bit_depth
            ));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dialog_button(ui, "Change...").clicked() {
                    change_open = !change_open;
                }
            });
        });
        ui.ctx().data_mut(|d| d.insert_temp(change_id, change_open));
        if change_open {
            ui.add_enabled_ui(!state.recording, |ui| {
                egui::Grid::new("record-change-grid")
                    .num_columns(2)
                    .spacing([8.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Sample rate:");
                        let mut rate = state.sample_rate as i32;
                        if combo_i32(
                            ui,
                            "record-sample-rate",
                            &mut rate,
                            &[22_050, 44_100, 48_000, 88_200, 96_000, 192_000],
                            110.0,
                        ) {
                            state.sample_rate = rate as u32;
                        }
                        ui.end_row();
                        ui.label("Bit depth:");
                        let mut bits = state.bit_depth as i32;
                        if combo_i32(ui, "record-bit-depth", &mut bits, &[16, 24, 32], 110.0) {
                            state.bit_depth = bits as u32;
                        }
                        ui.end_row();
                        if !state.midi {
                            ui.label("Input:");
                            combo_str(
                                ui,
                                "record-input-channel",
                                &mut state.input_channel,
                                &[
                                    ("stereo", "Stereo"),
                                    ("left", "Left"),
                                    ("right", "Right"),
                                    ("mono", "Mono mix"),
                                ],
                                110.0,
                            );
                            ui.end_row();
                        }
                        ui.label("Take number:");
                        ui.add(egui::DragValue::new(&mut state.take_number).range(1..=999));
                        ui.end_row();
                        ui.label("Count-in (bars):");
                        ui.add(egui::DragValue::new(&mut state.count_in_bars).range(0..=16));
                        ui.end_row();
                        ui.label("Punch record:");
                        ui.checkbox(&mut state.punch_enabled, "Keep only punch region");
                        ui.end_row();
                        ui.label("Punch in (beat):");
                        ui.add_enabled(
                            state.punch_enabled,
                            egui::DragValue::new(&mut state.punch_in_beat).range(0.0..=100_000.0),
                        );
                        ui.end_row();
                        ui.label("Punch out (beat):");
                        ui.add_enabled(
                            state.punch_enabled,
                            egui::DragValue::new(&mut state.punch_out_beat).range(0.0..=100_000.0),
                        );
                        ui.end_row();
                    });
            });
        }
    });
    if action.is_none() && esc_pressed(ctx) {
        state.recording = false;
        action = Some(RecordAction::Cancel);
        close = true;
    } else if action.is_none() && enter_pressed(ctx) {
        let no_device = if state.midi {
            lists.midi_inputs.is_empty()
        } else {
            lists.input_devices.is_empty()
        } && state.device == NO_DEVICE;
        if state.recording {
            state.recording = false;
            action = Some(RecordAction::Stop);
            close = true;
        } else if !no_device
            && state
                .plan(lists.beats_per_measure, lists.project_name)
                .is_ok()
        {
            state.filename = state.take_file_name(lists.project_name);
            state.recording = true;
            action = Some(RecordAction::Start);
        }
    }
    if close {
        *open = false;
        clear_focus_once(ctx, "record");
    }
    action
}

/// Thousands-grouped integer, e.g. `44,100` for the Attributes line.
fn group_thousands(n: u32) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Legacy Record dialog without device lists/levels: same dialog,
/// but Start also closes it (the original behaviour). Prefer
/// [`show_record_full`] so the user can stop the take here.
pub fn show_record(
    ctx: &egui::Context,
    state: &mut RecordState,
    open: &mut bool,
) -> Option<RecordAction> {
    let lists = RecordLists {
        level_l: state.level,
        level_r: state.level_r,
        ..RecordLists::default()
    };
    let action = show_record_full(ctx, state, open, &lists);
    if action == Some(RecordAction::Start) {
        *open = false;
    }
    action
}

// ---------------------------------------------------------------------
// Tempo / key / time-signature change
// ---------------------------------------------------------------------

/// State for the Tempo/Key/Time Signature Change dialog. Each change
/// has its own enable checkbox, as in the reference.
#[derive(Clone, Debug, PartialEq)]
pub struct TempoKeyState {
    pub change_key: bool,
    /// Key root 0..=11 (C = 0); see [`key_name`].
    pub key_root: i32,
    pub change_tempo: bool,
    pub tempo_bpm: f32,
    pub change_sig: bool,
    /// Beats per measure.
    pub num: i32,
    /// Beat value (denominator): 1, 2, 4, 8, 16 or 32.
    pub den: i32,
}

impl Default for TempoKeyState {
    fn default() -> Self {
        Self {
            change_key: true,
            key_root: 9, // A
            change_tempo: true,
            tempo_bpm: 120.0,
            change_sig: false,
            num: 4,
            den: 4,
        }
    }
}

/// Show the Tempo/Key/Time Signature Change dialog. Returns `Some(())`
/// on the frame the user presses OK; Cancel (or closing) returns
/// `None`. Both close the dialog.
pub fn show_tempo_key(
    ctx: &egui::Context,
    state: &mut TempoKeyState,
    open: &mut bool,
) -> Option<()> {
    if !*open {
        return None;
    }
    let mut confirmed = false;
    let mut close = false;
    // Reference 54: ~331x175, 80px fields, OK/Cancel as a 75x23
    // column at the top-right (no separator, no bottom row).
    dialog_window("Tempo/Key/Time Signature Change", open, 324.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal_top(|ui| {
            egui::Grid::new("tempo-key-grid")
                .num_columns(2)
                .spacing([8.0, 8.0])
                .show(ui, |ui| {
                    ui.checkbox(&mut state.change_key, "Key change:");
                    ui.add_enabled_ui(state.change_key, |ui| {
                        let mut root = state.key_root;
                        let pairs: Vec<(String, String)> = KEY_NAMES
                            .iter()
                            .enumerate()
                            .map(|(i, n)| (i.to_string(), n.to_string()))
                            .collect();
                        let refs: Vec<(&str, &str)> = pairs
                            .iter()
                            .map(|(a, b)| (a.as_str(), b.as_str()))
                            .collect();
                        let mut text = root.to_string();
                        if combo_str(ui, "tempo-key-root", &mut text, &refs, 80.0) {
                            root = text.parse().unwrap_or(root);
                            state.key_root = root;
                        }
                    });
                    ui.end_row();

                    ui.checkbox(&mut state.change_tempo, "Tempo change (BPM):");
                    ui.add_enabled(
                        state.change_tempo,
                        egui::DragValue::new(&mut state.tempo_bpm)
                            .range(40.0..=300.0)
                            .speed(0.1)
                            .fixed_decimals(3),
                    );
                    ui.end_row();

                    ui.checkbox(&mut state.change_sig, "Time Signature change");
                    ui.label("");
                    ui.end_row();

                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.add_enabled_ui(state.change_sig, |ui| {
                            ui.label("Beats per measure:");
                        });
                    });
                    ui.add_enabled(
                        state.change_sig,
                        egui::DragValue::new(&mut state.num).range(1..=32),
                    );
                    ui.end_row();

                    ui.horizontal(|ui| {
                        ui.add_space(14.0);
                        ui.add_enabled_ui(state.change_sig, |ui| {
                            ui.label("Beat value:");
                        });
                    });
                    ui.add_enabled_ui(state.change_sig, |ui| {
                        combo_i32(
                            ui,
                            "tempo-key-den",
                            &mut state.den,
                            &[1, 2, 4, 8, 16, 32],
                            80.0,
                        );
                    });
                    ui.end_row();
                });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if dialog_button(ui, "OK").clicked() {
                    confirmed = true;
                    close = true;
                }
                if dialog_button(ui, "Cancel").clicked() {
                    close = true;
                }
            });
        });
    });
    if !close && esc_pressed(ctx) {
        close = true;
    } else if !close && enter_pressed(ctx) {
        confirmed = true;
        close = true;
    }
    if close {
        *open = false;
    }
    confirmed.then_some(())
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ogg_format_is_named_opus_not_ogg() {
        let mut r = RenderAsState {
            filename: "mix.ogg".into(),
            format: "ogg".into(),
            ..Default::default()
        };
        assert_eq!(r.extension(), "opus");
        assert_eq!(r.file_name_with_extension(), "mix.opus");
        r.filename = "mix".into();
        assert_eq!(r.file_name_with_extension(), "mix.opus");
        r.format = "wav".into();
        r.filename = "mix.opus".into();
        assert_eq!(r.file_name_with_extension(), "mix.wav");
    }

    fn mutated_prefs() -> PrefsState {
        let mut p = PrefsState {
            tab: PrefsTab::Audio,
            autosave: false,
            autosave_minutes: 17,
            theme_light: false,
            theme_mode: "dark".to_string(),
            open_last_project: false,
            show_splash: false,
            draw_event_contents: false,
            undo_for_fx_params: false,
            undo_depth: 42,
            confirm_media_delete: false,
            close_media_when_inactive: false,
            close_ports_when_inactive: false,
            multimedia_keyboard: false,
            prompt_region_marker_names: true,
            large_render_64bit: true,
            recent_enabled: false,
            recent_projects: 9,
            temp_folder: "/tmp/alkali-temp".to_string(),
            snap: false,
            snap_grid_only: true,
            grid: "8th Note Triplets".to_string(),
            ripple_edits: true,
            lock_envelopes_to_events: true,
            playback_device: "USB Interface".to_string(),
            rear_device: "Rear Out".to_string(),
            center_lfe_device: "Center Out".to_string(),
            record_device: "Mic In".to_string(),
            buffer_seconds: 0.5,
            buffer_frames: 256,
            sample_rate: 48_000,
            record_bit_depth: 24,
            auto_latency_offset: false,
            latency_offset_ms: -12.5,
            loop_min_seconds: 1.0,
            loop_max_seconds: 20.0,
            quick_fade_edges: false,
            quick_fade_ms: 25,
            midi_in: "Keys In".to_string(),
            midi_out: "Synth Out".to_string(),
            midi_thru: true,
            generate_midi_clock: true,
            enable_realtime_midi: false,
            midi_input_channel: 3,
            plugin_path: "/plugins".to_string(),
            plugin_path_alt1: "/more-plugins".to_string(),
            plugin_scan_on_startup: true,
            tempo_min_bpm: 60.0,
            tempo_max_bpm: 180.0,
            detect_external_editors: false,
            default_track_kind: "oneshot".to_string(),
            default_fade_curve: "linear".to_string(),
            sync_generate_device: "Sync Out".to_string(),
            sync_generate_frame_rate: "29.97".to_string(),
            sync_clock_device: "Clock Out".to_string(),
            sync_trigger_device: "Sync In".to_string(),
            sync_trigger_frame_rate: "24".to_string(),
            envelope_color_target: "Pan".to_string(),
            browser_multi_preview: false,
            preview_loop_repeats: 3,
            preview_oneshot_seconds: 9,
            preview_tempo_mapped_measures: 8,
            ..PrefsState::default()
        };
        p.editing_apps[0] = "/usr/bin/editor".to_string();
        p.editing_app_names[0] = "Editor".to_string();
        p.editing_apps[1] = "/opt/wave-edit".to_string();
        p.envelope_colors[1] = [1, 2, 3];
        p.envelope_color_custom[1] = true;
        p.set_instrument_enabled("Hidden Synth", false);
        p
    }

    #[test]
    fn prefs_json_round_trip() {
        let p = mutated_prefs();
        let json = p.to_json();
        // Tab is UI state and must not be persisted.
        assert!(!json.contains("\"tab\""));
        let back = PrefsState::from_json(&json).unwrap();
        let mut expected = p.clone();
        expected.tab = PrefsTab::General;
        assert_eq!(back, expected);
    }

    #[test]
    fn prefs_partial_json_uses_defaults() {
        let p = PrefsState::from_json(r#"{"snap": false, "future_field": 1}"#).unwrap();
        assert!(!p.snap);
        assert_eq!(p.autosave_minutes, 5);
        assert_eq!(p.grid, "Ruler Marks");
        assert_eq!(p.playback_device, NO_DEVICE);
    }

    #[test]
    fn prefs_theme_mode_sync_and_migration() {
        // Older settings: no theme_mode, theme_light carries the choice.
        let p = PrefsState::from_json(r#"{"theme_light": false}"#).unwrap();
        assert_eq!(p.theme_mode, "dark");
        assert!(!p.theme_light);
        assert_eq!(p.effects().theme_mode, "dark");
        assert!(!p.effects().theme_light);
        // External sync of theme_light wins over a stale mode.
        let mut p = PrefsState {
            theme_light: false,
            ..PrefsState::default()
        };
        p.normalize();
        assert_eq!(p.theme_mode, "dark");
        // Choosing a mode keeps theme_light synced; auto is sticky.
        p.set_theme_mode("light");
        assert!(p.theme_light);
        p.set_theme_mode("auto");
        p.normalize();
        assert_eq!(p.theme_mode, "auto");
        assert_eq!(p.effects().theme_mode, "auto");
        p.set_theme_mode("dark");
        assert_eq!((p.theme_mode.as_str(), p.theme_light), ("dark", false));
        // Round-trip persists the mode.
        let p = PrefsState::from_json(&p.to_json()).unwrap();
        assert_eq!(p.theme_mode, "dark");
    }

    #[test]
    fn prefs_normalize_clamps_and_repairs() {
        let mut p = PrefsState {
            autosave_minutes: 0,
            buffer_seconds: 99.0,
            sample_rate: 12_345,
            record_bit_depth: 12,
            loop_min_seconds: 30.0,
            loop_max_seconds: 0.5,
            tempo_min_bpm: 250.0,
            tempo_max_bpm: 50.0,
            grid: "bogus".to_string(),
            default_track_kind: "bogus".to_string(),
            midi_input_channel: 99,
            preview_loop_repeats: 0,
            ..PrefsState::default()
        };
        p.normalize();
        assert_eq!(p.autosave_minutes, 1);
        assert_eq!(p.buffer_seconds, 2.0);
        assert_eq!(p.sample_rate, 44_100);
        assert_eq!(p.record_bit_depth, 16);
        assert_eq!((p.loop_min_seconds, p.loop_max_seconds), (0.5, 30.0));
        assert_eq!((p.tempo_min_bpm, p.tempo_max_bpm), (50.0, 250.0));
        assert_eq!(p.grid, "Ruler Marks");
        assert_eq!(p.default_track_kind, "loop");
        assert_eq!(p.midi_input_channel, 15);
        assert_eq!(p.preview_loop_repeats, 1);
    }

    #[test]
    fn prefs_effects_mapping() {
        let fx = mutated_prefs().effects();
        assert_eq!(fx.autosave_interval, None);
        assert_eq!(fx.undo_limit, Some(42));
        assert_eq!(fx.recent_limit, None);
        assert_eq!(fx.temp_dir, PathBuf::from("/tmp/alkali-temp"));
        assert!((fx.grid_beats - 1.0 / 3.0).abs() < 1e-6);
        assert_eq!(fx.playback_device.as_deref(), Some("USB Interface"));
        assert_eq!(fx.record_device.as_deref(), Some("Mic In"));
        assert_eq!(fx.latency_offset_ms, -12.5);
        assert_eq!(fx.quick_fade_samples, None);
        assert_eq!(fx.midi_input_channel, Some(3));
        assert_eq!(
            fx.plugin_paths,
            vec![PathBuf::from("/plugins"), PathBuf::from("/more-plugins")]
        );
        assert_eq!(fx.disabled_instruments, vec!["Hidden Synth".to_string()]);
        assert_eq!(
            fx.editing_apps,
            vec![
                ("Editor".to_string(), "/usr/bin/editor".to_string()),
                ("wave-edit".to_string(), "/opt/wave-edit".to_string()),
            ]
        );
        assert_eq!(
            fx.sync.generate_timecode_device.as_deref(),
            Some("Sync Out")
        );
        assert!((fx.sync.generate_frame_rate - 29.97).abs() < 1e-4);
        assert_eq!(fx.sync.trigger_device.as_deref(), Some("Sync In"));
        assert_eq!(fx.preview_loop_repeats, 3);

        let d = PrefsState::default().effects();
        assert_eq!(
            d.autosave_interval,
            Some(std::time::Duration::from_secs(300))
        );
        assert_eq!(d.undo_limit, None);
        assert_eq!(d.recent_limit, Some(6));
        assert_eq!(d.playback_device, None);
        assert_eq!(d.latency_offset_ms, 0.0);
        assert_eq!(d.quick_fade_samples, Some(441));
        assert_eq!(d.midi_input_channel, None);
        assert_eq!(d.sync.generate_timecode_device, None);
    }

    #[test]
    fn prefs_behaviour_helpers() {
        let p = mutated_prefs();
        assert_eq!(p.classify_import(0.5), ImportKind::OneShot);
        assert_eq!(p.classify_import(1.0), ImportKind::Loop);
        assert_eq!(p.classify_import(20.0), ImportKind::Loop);
        assert_eq!(p.classify_import(21.0), ImportKind::Beatmapped);
        assert_eq!(p.classify_import(21.0).kind_str(), "beatmapped");
        assert_eq!(p.clamp_tempo(10.0), 60.0);
        assert_eq!(p.clamp_tempo(999.0), 180.0);
        assert_eq!(p.grid_beats(3.0), 1.0 / 3.0);
        let mut measures = p.clone();
        measures.grid = "Measures".to_string();
        assert_eq!(measures.grid_beats(3.0), 3.0);
        assert_eq!(p.envelope_color("Pan"), Color32::from_rgb(1, 2, 3));
        assert_eq!(p.envelope_color("Volume"), Color32::from_rgb(127, 127, 255));
        assert!(!p.instrument_enabled("Hidden Synth"));
        assert!(p.instrument_enabled("Other Synth"));
        assert_eq!(p.streaming_ring_frames(), 24_000);
        assert_eq!(device_option("(None)"), None);
        assert_eq!(device_option("  "), None);
        assert_eq!(device_option(" Mic ").as_deref(), Some("Mic"));
    }

    #[test]
    fn prefs_preview_plans() {
        let p = mutated_prefs(); // repeats 3, one-shot 9 s, mapped 8 measures
        assert_eq!(
            p.preview_plan("loop", 2.0, 120.0, 4.0),
            PreviewPlan {
                repeats: 3,
                max_seconds: 6.0
            }
        );
        assert_eq!(p.preview_plan("oneshot", 30.0, 120.0, 4.0).max_seconds, 9.0);
        // 8 measures of 4 beats at 120 BPM = 16 s, capped by media.
        assert_eq!(
            p.preview_plan("beatmapped", 60.0, 120.0, 4.0).max_seconds,
            16.0
        );
        assert_eq!(
            p.preview_plan("beatmapped", 10.0, 120.0, 4.0).max_seconds,
            10.0
        );
    }

    #[test]
    fn prefs_save_load_file_round_trip() {
        let dir = std::env::temp_dir().join(format!(
            "alkali-prefs-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("nested/preferences.json");
        // Missing file = defaults.
        assert_eq!(
            PrefsState::load_from_path(&path).unwrap(),
            PrefsState::default()
        );
        let p = mutated_prefs();
        p.save_to_path(&path).unwrap();
        let back = PrefsState::load_from_path(&path).unwrap();
        let mut expected = p;
        expected.tab = PrefsTab::General;
        assert_eq!(back, expected);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn record_template_and_position() {
        assert_eq!(
            expand_take_template("{project} - {track} Take {n}", "Vox", "Song", 3),
            "Song - Vox Take 3"
        );
        assert_eq!(
            expand_take_template("{unknown} {n}", "t", "p", 1),
            "{unknown} 1"
        );
        assert_eq!(parse_position_beats("1.1.000", 4.0).unwrap(), 0.0);
        assert_eq!(parse_position_beats("5.1.000", 4.0).unwrap(), 16.0);
        assert_eq!(parse_position_beats("2.3.500", 4.0).unwrap(), 6.5);
        assert_eq!(parse_position_beats("12.5", 4.0).unwrap(), 12.5);
        assert!(parse_position_beats("0.1.000", 4.0).is_err());
        assert!(parse_position_beats("1.1.1000", 4.0).is_err());
        assert!(parse_position_beats("nonsense", 4.0).is_err());
        assert_eq!(format_position_beats(16.0, 4.0), "5.1.000");
        assert_eq!(format_position_beats(6.5, 4.0), "2.3.500");
    }

    #[test]
    fn record_plan_mapping_and_validation() {
        let state = RecordState {
            take_template: "{track} Take {n}".to_string(),
            track_name: "Vox".to_string(),
            take_number: 2,
            folder: "/takes".to_string(),
            position: "5.1.000".to_string(),
            count_in_bars: 2,
            punch_enabled: true,
            punch_in_beat: 16.0,
            punch_out_beat: 24.0,
            device: "Mic In".to_string(),
            input_channel: "left".to_string(),
            ..RecordState::default()
        };
        let plan = state.plan(4.0, "Song").unwrap();
        assert_eq!(plan.file_name, "Vox Take 2");
        assert_eq!(plan.output_path, PathBuf::from("/takes/Vox Take 2"));
        assert_eq!(plan.start_beat, 16.0);
        assert_eq!(plan.count_in_beats, 8.0);
        assert_eq!(plan.punch, Some((16.0, 24.0)));
        assert_eq!(plan.device.as_deref(), Some("Mic In"));
        assert_eq!(plan.input_channel, "left");

        let mut bad = state.clone();
        bad.punch_out_beat = 16.0;
        assert!(bad.plan(4.0, "Song").is_err());
        let mut bad = state.clone();
        bad.take_template = "a/b {n}".to_string();
        assert!(bad.plan(4.0, "Song").is_err());
        let mut bad = state;
        bad.position = "bogus".to_string();
        assert!(bad.plan(4.0, "Song").is_err());

        // Blank template falls back to the explicit file name, and
        // "(None)" device means system default.
        let plain = RecordState {
            take_template: String::new(),
            filename: "Take A".to_string(),
            from_start: true,
            ..RecordState::default()
        };
        let plan = plain.plan(4.0, "Song").unwrap();
        assert_eq!(plan.file_name, "Take A");
        assert_eq!(plan.start_beat, 0.0);
        assert_eq!(plan.device, None);
        assert_eq!(plan.count_in_beats, 0.0);
        assert_eq!(plan.punch, None);
    }
}
