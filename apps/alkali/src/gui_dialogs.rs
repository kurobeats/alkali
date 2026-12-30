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
use egui_phosphor::regular as ph;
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
pub(crate) fn sunken_field<R>(
    ui: &mut Ui,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
    sunken(ui, field(), Margin::symmetric(4, 3), add_contents)
}

/// Sunken tab-page / group area in the face colour (see [`sunken`]).
pub(crate) fn sunken_group<R>(
    ui: &mut Ui,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> egui::InnerResponse<R> {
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
    // Held-down widgets indent in dialogs too.
    super::gui_theme::apply_pressed_visuals(&mut v);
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
    style.spacing.item_spacing = egui::vec2(4.0, 1.0);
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
    dialog_button_sized(ui, enabled, label, 75.0)
}

/// [`dialog_button_enabled`] with a caller-chosen minimum width,
/// so button rows can shrink instead of overflowing a tiny window.
fn dialog_button_sized(ui: &mut Ui, enabled: bool, label: &str, min_w: f32) -> egui::Response {
    // Classic push-button, custom-painted: raised bevel normally,
    // sunken bevel + label shifted 1px while the mouse is down,
    // flat grey and never indented when disabled.
    let text_w = ui
        .painter()
        .layout_no_wrap(label.to_string(), egui::FontId::proportional(11.0), text())
        .size()
        .x;
    let min_w = if min_w.is_finite() {
        min_w.clamp(24.0, 75.0)
    } else {
        75.0
    };
    let size = egui::vec2(
        if min_w >= 75.0 {
            (text_w + 16.0).max(min_w)
        } else {
            min_w
        },
        23.0,
    );
    let (rect, resp) = ui.allocate_exact_size(
        size,
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let indented = super::gui_theme::is_indented(&resp, enabled, false);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::ZERO,
        super::gui_theme::button_face(enabled, resp.hovered(), indented),
    );
    super::gui_theme::paint_bevel(&painter, rect, indented);
    let offset = super::gui_theme::pressed_offset(enabled, resp.is_pointer_button_down_on(), false);
    painter.text(
        rect.center() + offset,
        egui::Align2::CENTER_CENTER,
        label,
        egui::FontId::proportional(11.0),
        if enabled {
            text()
        } else {
            palette().disabled_text
        },
    );
    resp
}

/// Classic tab strip: 20px tabs sharing 1px borders, the selected
/// tab 22px, tab-active coloured, and merging into the sunken page
/// below it.
/// Returns the index clicked this frame, if any.
pub(crate) fn dialog_tab_bar(ui: &mut Ui, labels: &[&str], selected: usize) -> Option<usize> {
    let mut clicked = None;
    // Shrink padding, then font, when the strip would overflow a
    // narrow window: the last tabs must stay reachable instead of
    // running off the right edge (8 prefs tabs in a 320px window).
    let avail = ui.available_width();
    let measure = |ui: &Ui, size: f32| -> Vec<f32> {
        labels
            .iter()
            .map(|label| {
                ui.painter()
                    .layout_no_wrap(label.to_string(), egui::FontId::proportional(size), text())
                    .size()
                    .x
            })
            .collect()
    };
    let mut font_size = 11.0f32;
    let mut pad = 14.0f32;
    let mut widths = measure(ui, font_size);
    let total = |widths: &[f32], pad: f32| widths.iter().sum::<f32>() + pad * widths.len() as f32;
    if avail.is_finite() && total(&widths, pad) > avail && !labels.is_empty() {
        pad = 4.0;
        if total(&widths, pad) > avail {
            let scale =
                ((avail - pad * labels.len() as f32) / widths.iter().sum::<f32>()).clamp(0.55, 1.0);
            font_size = (11.0 * scale).max(7.0);
            widths = measure(ui, font_size);
        }
    }
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, label) in labels.iter().enumerate() {
            let active = i == selected;
            let text_w = widths[i];
            let size = egui::vec2(text_w + pad, if active { 22.0 } else { 20.0 });
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            // Inactive tabs sit 2px lower so the active tab stands proud.
            let rect = if active {
                rect
            } else {
                rect.translate(egui::vec2(0.0, 2.0))
            };
            let indented = super::gui_theme::is_indented(&resp, true, false);
            let painter = ui.painter();
            painter.rect_filled(
                rect,
                CornerRadius::ZERO,
                if indented {
                    palette().pressed
                } else if active {
                    palette().tab_active
                } else {
                    palette().tab_inactive
                },
            );
            if indented {
                super::gui_theme::paint_bevel(painter, rect, true);
            }
            let border = Stroke::new(1.0_f32, border());
            painter.line_segment([rect.left_top(), rect.right_top()], border);
            painter.line_segment([rect.left_top(), rect.left_bottom()], border);
            painter.line_segment([rect.right_top(), rect.right_bottom()], border);
            if !active {
                painter.line_segment([rect.left_bottom(), rect.right_bottom()], border);
            }
            painter.text(
                rect.center()
                    + super::gui_theme::pressed_offset(
                        true,
                        resp.is_pointer_button_down_on(),
                        false,
                    ),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(font_size),
                text(),
            );
            if resp.clicked() {
                clicked = Some(i);
            }
        }
    });
    clicked
}

/// What the custom dialog title bar reported this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DialogTitleAction {
    /// The `?` help button (only drawn where the reference shows one).
    Help,
    /// The `×` close button.
    Close,
}

/// Left-aligned dialog title bar, as in the reference captures: title
/// at the left edge, an optional `?` help button and a `×` close
/// button at the right. Use inside an `egui::Window` with
/// `.title_bar(false)` (egui's own title is centred and carries a
/// collapse triangle the reference does not have). The bar itself
/// takes no drag sense, so the window still drags by it through the
/// underlying area.
pub(crate) fn dialog_title_bar(
    ui: &mut Ui,
    title: &str,
    show_help: bool,
) -> Option<DialogTitleAction> {
    let mut action = None;
    let width = if ui.available_width().is_finite() {
        ui.available_width().max(0.0)
    } else {
        0.0
    };
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width, 20.0), egui::Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::ZERO, palette().face_raised);
    painter.text(
        egui::pos2(rect.left() + 2.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::proportional(11.0),
        text(),
    );
    // Right-aligned square buttons: [?] [×].
    let mut right = rect.right();
    for (label, act, hover) in [
        ("\u{00d7}", DialogTitleAction::Close, "Close"),
        ("?", DialogTitleAction::Help, "Help"),
    ] {
        if act == DialogTitleAction::Help && (!show_help || width < 64.0) {
            // In a tiny window the close button wins the space.
            continue;
        }
        let btn = egui::Rect::from_min_size(
            egui::pos2((right - 20.0).max(rect.left()), rect.top() + 1.0),
            egui::vec2(18.0_f32.min(width), 18.0),
        );
        right -= 22.0;
        let resp = ui
            .interact(
                btn,
                ui.id().with(("title-btn", label)),
                egui::Sense::click(),
            )
            .on_hover_text(hover);
        let indented = super::gui_theme::is_indented(&resp, true, false);
        painter.rect_filled(
            btn,
            CornerRadius::ZERO,
            super::gui_theme::button_face(true, resp.hovered(), indented),
        );
        super::gui_theme::paint_bevel(&painter, btn, indented);
        painter.text(
            btn.center()
                + super::gui_theme::pressed_offset(true, resp.is_pointer_button_down_on(), false),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::proportional(11.0),
            text(),
        );
        if resp.clicked() {
            action = Some(act);
        }
    }
    ui.add_space(2.0);
    action
}

/// Tab strip over a sunken page, as in the reference property dialogs:
/// the selected tab merges into the page below it. Returns the tab
/// clicked this frame (if any) and the page closure's value.
pub(crate) fn tabbed_page<R>(
    ui: &mut Ui,
    labels: &[&str],
    selected: usize,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> (Option<usize>, R) {
    let clicked = dialog_tab_bar(ui, labels, selected);
    // Pull the page up under the tab strip so they share a border.
    ui.add_space(-3.0);
    let page_w = ui.available_width();
    let inner = sunken_group(ui, |ui| {
        ui.set_min_width(
            (page_w - 18.0)
                .clamp(40.0, 120.0)
                .max((page_w - 18.0).min(120.0)),
        );
        add_contents(ui)
    })
    .inner;
    (clicked, inner)
}

/// Closed-by-default "More" section for superset controls that the
/// reference dialog does not show: the wiring stays, the clutter
/// folds away. `id_salt` must be unique per dialog/section.
pub(crate) fn more_section<R>(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    add_contents: impl FnOnce(&mut Ui) -> R,
) -> Option<R> {
    egui::CollapsingHeader::new(egui::RichText::new(label).size(11.0))
        .id_salt(id_salt)
        .default_open(false)
        .show(ui, add_contents)
        .body_returned
}

/// Small square toolbar button (reference dock/dialog toolbars are
/// rows of ~20px icon buttons). `glyph` is a Phosphor icon or text.
pub(crate) fn tool_square(ui: &mut Ui, glyph: &str, hover: &str, enabled: bool) -> egui::Response {
    tool_square_selected(ui, glyph, hover, enabled, false)
}

/// [`tool_square`] for toggles: stays indented while `selected`.
pub(crate) fn tool_square_selected(
    ui: &mut Ui,
    glyph: &str,
    hover: &str,
    enabled: bool,
    selected: bool,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(22.0, 21.0),
        if enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    let indented = super::gui_theme::is_indented(&resp, enabled, selected);
    let painter = ui.painter_at(rect);
    painter.rect_filled(
        rect,
        CornerRadius::ZERO,
        super::gui_theme::button_face(enabled, resp.hovered(), indented),
    );
    super::gui_theme::paint_bevel(&painter, rect, indented);
    let offset =
        super::gui_theme::pressed_offset(enabled, resp.is_pointer_button_down_on(), selected);
    painter.text(
        rect.center() + offset,
        egui::Align2::CENTER_CENTER,
        glyph,
        egui::FontId::proportional(12.0),
        if enabled {
            text()
        } else {
            palette().disabled_text
        },
    );
    resp.on_hover_text(hover)
}

/// Slider with a visible classic groove: the dialog visuals paint
/// inactive widget faces in the dialog colour, which would hide an
/// egui slider rail, so swap in the palette groove for the call.
pub(crate) fn classic_slider(ui: &mut Ui, slider: egui::Slider<'_>) -> egui::Response {
    let groove = palette().groove;
    ui.style_mut().visuals.widgets.inactive.bg_fill = groove;
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = groove;
    ui.style_mut().visuals.widgets.hovered.bg_fill = groove;
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = groove;
    let resp = ui.add(slider);
    ui.style_mut().visuals.widgets.inactive.bg_fill = face();
    ui.style_mut().visuals.widgets.inactive.weak_bg_fill = face();
    ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
    ui.style_mut().visuals.widgets.hovered.weak_bg_fill = button_hover();
    resp
}

/// Bottom-right OK/Cancel(/Apply) row: buttons are laid out
/// right-to-left, so pass labels in visual left-to-right order and
/// the returned flags follow the same order.
pub(crate) fn bottom_right_buttons<const N: usize>(ui: &mut Ui, labels: [&str; N]) -> [bool; N] {
    bottom_right_buttons_enabled(ui, labels, [true; N])
}

/// [`bottom_right_buttons`] with per-button enabled flags (disabled
/// buttons are greyed, e.g. Apply with no changes).
fn bottom_right_buttons_enabled<const N: usize>(
    ui: &mut Ui,
    labels: [&str; N],
    enabled: [bool; N],
) -> [bool; N] {
    let mut clicked = [false; N];
    let avail = ui.available_width();
    let min_w = if avail.is_finite() && N > 0 {
        ((avail - 6.0 * (N - 1) as f32) / N as f32).clamp(24.0, 75.0)
    } else {
        75.0
    };
    // Fixed-height row: a bare right-to-left centred layout would
    // centre the buttons in *all* remaining height, which in a
    // resizable dialog feeds back and grows the window each frame.
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), 23.0),
        egui::Layout::right_to_left(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            for i in (0..N).rev() {
                if dialog_button_sized(ui, enabled[i], labels[i], min_w).clicked() {
                    clicked[i] = true;
                }
            }
        },
    );
    clicked
}

/// Single-line text field of the given width, in the field colour.
pub(crate) fn text_field(ui: &mut Ui, text: &mut String, width: f32) -> egui::Response {
    // Bound width and pasted length: a multi-megabyte paste into a
    // filename/folder field otherwise stalls layout every frame.
    let width = if width.is_finite() {
        width.clamp(40.0, 2000.0)
    } else {
        120.0
    };
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .min_size(egui::vec2(width, 21.0))
            .char_limit(4096)
            .background_color(field()),
    )
}

/// Display-truncate a stored value for a combo's selected text, so
/// a corrupt multi-kilobyte device name does not lay out in full.
fn combo_display(value: &str) -> String {
    const MAX: usize = 200;
    if value.chars().count() <= MAX {
        value.to_string()
    } else {
        let mut out: String = value.chars().take(MAX).collect();
        out.push('\u{2026}');
        out
    }
}

/// Combo box editing a `String`, choosing from fixed `(value, label)`
/// pairs. Returns true when the value changed this frame.
pub(crate) fn combo_str(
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
        .map(combo_display)
        .unwrap_or_else(|| combo_display(value));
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
pub(crate) fn combo_plain(
    ui: &mut Ui,
    id: &str,
    value: &mut String,
    options: &[&str],
    width: f32,
) -> bool {
    let pairs: Vec<(&str, &str)> = options.iter().map(|o| (*o, *o)).collect();
    combo_str(ui, id, value, &pairs, width)
}

/// Start a dialog window with the classic frame. `modal` dialogs are
/// centred and not movable; floating ones (event properties) can be
/// dragged and keep their position.
/// Classic Win32-style dialog shell: grey frame, left-aligned title bar
/// with optional `?` help and `×` close buttons, and the caller's body
/// below. Every dialog uses this so floating dialogs look like one
/// consistent family of windows rather than mixed egui panels.
pub(crate) struct DialogWindow<'a> {
    title: &'a str,
    id: Option<egui::Id>,
    open: Option<&'a mut bool>,
    default_pos: Option<[f32; 2]>,
    default_size: Option<[f32; 2]>,
    min_size: Option<[f32; 2]>,
    max_size: Option<[f32; 2]>,
    width: Option<f32>,
    resizable: bool,
    modal: bool,
    show_help: bool,
}

impl<'a> DialogWindow<'a> {
    pub(crate) fn new(title: &'a str) -> Self {
        Self {
            title,
            id: None,
            open: None,
            default_pos: None,
            default_size: None,
            min_size: None,
            max_size: None,
            width: None,
            resizable: false,
            modal: false,
            show_help: false,
        }
    }
    /// Explicit egui id, for dialogs whose titles collide (the
    /// error box and the splash are both titled "Alkali").
    pub(crate) fn id(mut self, id: impl std::hash::Hash) -> Self {
        self.id = Some(egui::Id::new(id));
        self
    }
    pub(crate) fn min_size(mut self, size: [f32; 2]) -> Self {
        self.min_size = Some(size);
        self
    }
    pub(crate) fn max_size(mut self, size: [f32; 2]) -> Self {
        self.max_size = Some(size);
        self
    }
    pub(crate) fn open(mut self, open: &'a mut bool) -> Self {
        self.open = Some(open);
        self
    }
    pub(crate) fn default_pos(mut self, pos: [f32; 2]) -> Self {
        self.default_pos = Some(pos);
        self
    }
    pub(crate) fn default_size(mut self, size: [f32; 2]) -> Self {
        self.default_size = Some(size);
        self
    }
    pub(crate) fn default_width(mut self, width: f32) -> Self {
        self.width = Some(width);
        self
    }
    pub(crate) fn resizable(mut self, resizable: bool) -> Self {
        self.resizable = resizable;
        self
    }
    pub(crate) fn modal(mut self, modal: bool) -> Self {
        self.modal = modal;
        self
    }
    pub(crate) fn help(mut self, show_help: bool) -> Self {
        self.show_help = show_help;
        self
    }
    pub(crate) fn show<R>(
        self,
        ctx: &egui::Context,
        add_contents: impl FnOnce(&mut Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>> {
        let DialogWindow {
            title,
            id,
            open,
            default_pos,
            default_size,
            min_size,
            max_size,
            width,
            resizable,
            modal,
            show_help,
        } = self;
        // Capture popup/keyboard state *before* the body renders:
        // Esc/Enter checks after the body cannot otherwise tell
        // "Esc closed the combo popup / cancelled the field edit"
        // from "Esc cancels the dialog" (the popup and the field
        // have already surrendered by then). See esc_pressed.
        capture_input_guard(ctx);
        // Cap every dialog to the visible screen. A fixed 444px
        // modal centred in a 320x240 window otherwise puts its
        // title bar, close button and OK/Cancel row off-screen,
        // leaving Esc as the only way out.
        let screen = ctx.content_rect();
        let cap_w = if screen.width().is_finite() && screen.width() > 0.0 {
            (screen.width() - 8.0).clamp(24.0, 100_000.0)
        } else {
            100_000.0
        };
        let cap_h = if screen.height().is_finite() && screen.height() > 0.0 {
            (screen.height() - 8.0).clamp(24.0, 100_000.0)
        } else {
            100_000.0
        };
        let cap_size = |size: [f32; 2]| -> [f32; 2] {
            [
                if size[0].is_finite() {
                    size[0].clamp(24.0_f32.min(cap_w), cap_w)
                } else {
                    cap_w.min(444.0)
                },
                if size[1].is_finite() {
                    size[1].clamp(24.0_f32.min(cap_h), cap_h)
                } else {
                    cap_h.min(442.0)
                },
            ]
        };
        if modal && screen.is_finite() && screen.width() > 0.0 && screen.height() > 0.0 {
            // Invisible backdrop: modal dialogs must block pointer
            // input to everything underneath (menus, toolbar,
            // timeline, and any dialog below a stacked confirm),
            // not just own the keyboard. Shown before the window
            // so the window and its popups stay on top.
            let backdrop_id = id
                .unwrap_or_else(|| egui::Id::new(title))
                .with("modal-backdrop");
            egui::Area::new(backdrop_id)
                .order(egui::Order::Foreground)
                .fixed_pos(screen.min)
                .interactable(true)
                .show(ctx, |ui| {
                    ui.allocate_exact_size(screen.size(), egui::Sense::click_and_drag());
                });
        }
        let mut close_clicked = false;
        let mut window = egui::Window::new(title)
            .title_bar(false)
            .collapsible(false)
            .resizable(resizable)
            .frame(dialog_frame());
        if let Some(pos) = default_pos {
            let pos = if pos[0].is_finite() && pos[1].is_finite() && screen.is_finite() {
                [
                    pos[0].clamp(screen.left(), (screen.right() - 80.0).max(screen.left())),
                    pos[1].clamp(screen.top(), (screen.bottom() - 40.0).max(screen.top())),
                ]
            } else {
                pos
            };
            window = window.default_pos(pos);
        }
        if let Some(size) = default_size {
            window = window.default_size(cap_size(size));
        }
        if let Some(width) = width {
            let width = if width.is_finite() {
                width.clamp(24.0_f32.min(cap_w), cap_w)
            } else {
                cap_w.min(444.0)
            };
            window = window
                .default_width(width)
                .min_width(width)
                .max_width(width);
        }
        // Explicit id/min/max win over the fixed-width defaults,
        // still capped to the screen.
        if let Some(id) = id {
            window = window.id(id);
        }
        if let Some(size) = min_size {
            window = window.min_size(cap_size(size));
        }
        if let Some(size) = max_size {
            let mut size = cap_size(size);
            if let Some(min) = min_size {
                let min = cap_size(min);
                size[0] = size[0].max(min[0]);
                size[1] = size[1].max(min[1]);
            }
            window = window.max_size(size);
        }
        if max_size.is_none() {
            // Even auto-sized dialogs may not grow past the
            // screen; content scrolls or clips inside.
            window = window.max_size([cap_w, cap_h]);
        }
        if modal {
            window = window
                .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
                .movable(false)
                .order(egui::Order::Foreground);
        }
        let window_id = id.unwrap_or_else(|| egui::Id::new(title));
        let resp = window.show(ctx, |ui| {
            style_dialog_ui(ui);
            // Content must not force the window wider than its
            // capped size (long labels/grids in a tiny window
            // otherwise push the close/buttons off-screen).
            if ui.available_width().is_finite() {
                ui.set_max_width(ui.available_width().max(0.0));
            }
            if let Some(DialogTitleAction::Close) = dialog_title_bar(ui, title, show_help) {
                close_clicked = true;
            }
            add_contents(ui)
        });
        if modal && !egui::Popup::is_any_open(ctx) {
            // Clicking the backdrop moves its layer to the top of
            // the foreground order; without this the dialog itself
            // becomes unclickable after one outside click. A
            // stacked confirm still wins: it is shown (and moved
            // to the top) after the dialog below it. Skipped while
            // a combo popup is open so the popup stays on top.
            ctx.move_to_top(egui::LayerId::new(egui::Order::Foreground, window_id));
        }
        if close_clicked {
            if let Some(open) = open {
                *open = false;
            }
        }
        resp
    }
}

fn dialog_window<'a>(
    title: &'a str,
    open: &'a mut bool,
    width: f32,
    modal: bool,
) -> DialogWindow<'a> {
    let help = matches!(
        title,
        "Preferences" | "Render As" | "Record" | "Tempo/Key/Time Signature Change"
    );
    DialogWindow::new(title)
        .open(open)
        .default_width(width)
        .resizable(false)
        .modal(modal)
        .help(help)
}

/// [`dialog_window`] variant with resizable height: fixed width,
/// height between `min_h` and `max_h`, starting at `default_h`.
fn dialog_window_resizable_height<'a>(
    title: &'a str,
    open: &'a mut bool,
    width: f32,
    modal: bool,
    default_h: f32,
    min_h: f32,
    max_h: f32,
) -> DialogWindow<'a> {
    dialog_window(title, open, width, modal)
        .resizable(true)
        .default_size([width, default_h])
        .min_size([width, min_h])
        .max_size([width, max_h])
}

/// Clamp a caller-owned window's (size, min size, position) to
/// the screen. Pure, so the tiny-window behaviour is unit
/// testable without rendering a frame.
pub(crate) fn clamped_window_geometry(
    screen: egui::Rect,
    desired: [f32; 2],
    min: [f32; 2],
    pos: [f32; 2],
) -> ([f32; 2], [f32; 2], [f32; 2]) {
    // 8px total margin, matching DialogWindow's screen cap.
    let cap = [
        (screen.width() - 8.0).clamp(24.0, 100_000.0),
        (screen.height() - 8.0).clamp(24.0, 100_000.0),
    ];
    let clamp_size = |size: [f32; 2]| {
        [
            if size[0].is_finite() {
                size[0].clamp(24.0_f32.min(cap[0]), cap[0])
            } else {
                cap[0]
            },
            if size[1].is_finite() {
                size[1].clamp(24.0_f32.min(cap[1]), cap[1])
            } else {
                cap[1]
            },
        ]
    };
    let size = clamp_size(desired);
    let min = clamp_size(min);
    // Position so the whole window starts on screen when it fits.
    let pos = [
        if pos[0].is_finite() {
            pos[0].clamp(
                screen.left() + 4.0,
                (screen.right() - 4.0 - size[0]).max(screen.left() + 4.0),
            )
        } else {
            screen.left() + 4.0
        },
        if pos[1].is_finite() {
            pos[1].clamp(
                screen.top() + 4.0,
                (screen.bottom() - 4.0 - size[1]).max(screen.top() + 4.0),
            )
        } else {
            screen.top() + 4.0
        },
    ];
    (size, min, pos)
}

/// Window shell for the caller-owned dialogs that are not
/// rendered through [`DialogWindow`] (About / Project
/// Properties / Event List). Same classic frame, but the
/// desired/min size and default position are clamped to the
/// screen and the window is constrained to it, so at 320x240
/// the title bar and close button cannot start off-screen
/// (their bodies additionally scroll via
/// [`scrollable_caller_body`]). At normal sizes this is exactly
/// the geometry the callers used before.
pub(crate) fn caller_window(
    ctx: &egui::Context,
    title: &str,
    desired: [f32; 2],
    min: [f32; 2],
    pos: [f32; 2],
    resizable: bool,
) -> egui::Window<'static> {
    let screen = ctx.content_rect();
    let (size, min, pos) = clamped_window_geometry(screen, desired, min, pos);
    egui::Window::new(title.to_string())
        .title_bar(false)
        .collapsible(false)
        .resizable(resizable)
        .frame(dialog_frame())
        .constrain_to(screen.shrink(4.0))
        .default_pos(pos)
        .default_size(size)
        .min_size(min)
        .max_size([
            (screen.width() - 8.0).clamp(24.0, 100_000.0),
            (screen.height() - 8.0).clamp(24.0, 100_000.0),
        ])
}

/// Body wrapper for caller-owned dialogs: at the size the body
/// was designed for (`needed`, the window content size) it
/// renders directly, pixel-identical to before; in a smaller
/// window it scrolls both ways at the designed size, so every
/// control (including the OK/Cancel row and right-hand fields)
/// stays reachable instead of clipping off-screen.
pub(crate) fn scrollable_caller_body<R>(
    ui: &mut Ui,
    id_salt: &str,
    needed: [f32; 2],
    body: impl FnOnce(&mut Ui) -> R,
) -> R {
    let avail = ui.available_size();
    if avail.x >= needed[0] - 1.0 && avail.y >= needed[1] - 1.0 {
        return body(ui);
    }
    egui::ScrollArea::both()
        .id_salt(id_salt)
        .auto_shrink([false, false])
        .max_width(avail.x.max(0.0))
        .max_height(avail.y.max(0.0))
        .show(ui, |ui| {
            ui.set_min_size(egui::vec2(needed[0], needed[1]));
            body(ui)
        })
        .inner
}

/// Popup/keyboard state captured before a dialog body rendered,
/// stamped with the frame it belongs to.
#[derive(Clone, Copy)]
struct InputGuard {
    frame: u64,
    popup_open: bool,
    keyboard_wanted: bool,
    /// Keyboard was wanted last frame. egui clears focus on Esc
    /// in `begin_pass`, before any dialog renders, so on the Esc
    /// frame itself `keyboard_wanted` is already false; the
    /// previous frame is the only record that the Esc was aimed
    /// at a text field.
    prev_keyboard_wanted: bool,
}

fn capture_input_guard(ctx: &egui::Context) {
    let frame = ctx.cumulative_frame_nr();
    let previous = ctx.data(|d| d.get_temp::<InputGuard>(egui::Id::new("dialog-input-guard")));
    let prev_keyboard_wanted = match previous {
        Some(old) if old.frame == frame => old.prev_keyboard_wanted,
        Some(old) if old.frame + 1 == frame => old.keyboard_wanted,
        _ => false,
    };
    let guard = InputGuard {
        frame,
        popup_open: egui::Popup::is_any_open(ctx),
        keyboard_wanted: ctx.egui_wants_keyboard_input(),
        prev_keyboard_wanted,
    };
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("dialog-input-guard"), guard));
}

fn current_input_guard(ctx: &egui::Context) -> InputGuard {
    let frame = ctx.cumulative_frame_nr();
    ctx.data(|d| d.get_temp::<InputGuard>(egui::Id::new("dialog-input-guard")))
        .filter(|g| g.frame == frame)
        .unwrap_or(InputGuard {
            frame,
            popup_open: egui::Popup::is_any_open(ctx),
            keyboard_wanted: ctx.egui_wants_keyboard_input(),
            prev_keyboard_wanted: false,
        })
}

/// Consume a plain (or Shift-only) press of `key`, returning true
/// only for a fresh, non-repeat press.
///
/// Consuming matters: dialogs render before the app's shortcut
/// dispatch in the same frame, so an unconsumed Esc that closes a
/// dialog would fall through to the Escape shortcut (transport
/// stop) and an unconsumed Enter that confirms would fall through
/// to Enter (pause/resume). Ctrl/Cmd/Alt chords are left alone
/// (Ctrl+Esc is not Cancel), and held-key repeats are swallowed
/// without retriggering.
fn consume_dialog_key(ctx: &egui::Context, key: egui::Key) -> bool {
    ctx.input_mut(|i| {
        let mut fresh = false;
        i.events.retain(|event| match event {
            egui::Event::Key {
                key: event_key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } if *event_key == key && !modifiers.ctrl && !modifiers.command && !modifiers.alt => {
                if !repeat {
                    fresh = true;
                }
                false
            }
            _ => true,
        });
        fresh
    })
}

/// Esc pressed this frame (modal dialogs own it: Cancel, even
/// while a field is focused, as in the reference dialogs).
///
/// Returns false (swallowing the press) when the Esc was aimed at
/// a combo popup that was open before the dialog body rendered:
/// that Esc closes only the popup, a second Esc cancels.
pub fn esc_pressed(ctx: &egui::Context) -> bool {
    let guard = current_input_guard(ctx);
    let fresh = consume_dialog_key(ctx, egui::Key::Escape);
    fresh && !guard.popup_open
}

/// Esc with no popup/typing guard, for dialogs whose only field
/// is always focused (the marker-name prompt).
pub(crate) fn esc_pressed_unconditional(ctx: &egui::Context) -> bool {
    consume_dialog_key(ctx, egui::Key::Escape)
}

/// Enter pressed while not typing in a text field (default
/// button). Like [`esc_pressed`], an Enter that committed a
/// field edit or chose a combo item does not also confirm.
pub fn enter_pressed(ctx: &egui::Context) -> bool {
    let guard = current_input_guard(ctx);
    let fresh = consume_dialog_key(ctx, egui::Key::Enter);
    fresh && !guard.popup_open && !guard.keyboard_wanted && !ctx.egui_wants_keyboard_input()
}

/// Enter with no typing guard (marker-name prompt).
pub(crate) fn enter_pressed_unconditional(ctx: &egui::Context) -> bool {
    consume_dialog_key(ctx, egui::Key::Enter)
}

/// Capture the input guard at the start of a dialog body that is
/// not rendered through [`DialogWindow`] (About / Project
/// Properties / Event List), returning the guard to pass to
/// [`esc_pressed_guarded`] / [`enter_pressed_guarded`].
pub(crate) fn capture_body_input_guard(ctx: &egui::Context) -> (bool, bool) {
    capture_input_guard(ctx);
    let guard = current_input_guard(ctx);
    (
        guard.popup_open,
        guard.keyboard_wanted || guard.prev_keyboard_wanted,
    )
}

pub(crate) fn esc_pressed_guarded(ctx: &egui::Context, guard: (bool, bool)) -> bool {
    let fresh = consume_dialog_key(ctx, egui::Key::Escape);
    fresh && !guard.0
}

pub(crate) fn enter_pressed_guarded(ctx: &egui::Context, guard: (bool, bool)) -> bool {
    let fresh = consume_dialog_key(ctx, egui::Key::Enter);
    fresh && !guard.0 && !guard.1 && !ctx.egui_wants_keyboard_input()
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
    // Repair non-finite / out-of-vocabulary state before widgets
    // see it: a NaN DragValue clamps to its range maximum, so a
    // corrupt pitch would silently become +24 semitones.
    if !state.start.is_finite() {
        state.start = 0.0;
    }
    if !state.length.is_finite() || state.length <= 0.0 {
        state.length = 4.0;
    }
    state.source_start_samples = state.source_start_samples.max(0);
    if !state.pitch_semitones.is_finite() {
        state.pitch_semitones = 0.0;
    }
    if !state.gain_db.is_finite() {
        state.gain_db = 0.0;
    }
    if !state.tempo_bpm.is_finite() {
        state.tempo_bpm = 0.0;
    }
    if !state.beats.is_finite() {
        state.beats = 4.0;
    }
    if !["loop", "oneshot", "beatmapped", "midi", "bus"].contains(&state.track_kind.as_str()) {
        state.track_kind = "loop".to_string();
    }
    if state.root_note != "None" && !KEY_NAMES.contains(&state.root_note.as_str()) {
        state.root_note = "None".to_string();
    }
    let mut changed = false;
    // Reference 22: a small floating window (~230x182) with just the
    // track name, Start offset, Pitch shift and the quick-fade
    // checkbox; no separator and no Close button (title-bar X only).
    // The remaining fields are superset wiring, folded away by
    // default under "More".
    dialog_window_resizable_height("Event Properties", open, 264.0, false, 300.0, 200.0, 560.0)
        .show(ctx, |ui| {
            style_dialog_ui(ui);
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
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
                                            "None", "C", "C#", "D", "D#", "E", "F", "F#", "G",
                                            "G#", "A", "A#", "B",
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
        });
    if *open && esc_pressed(ctx) {
        *open = false;
    }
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
    /// "Default All" was confirmed: the dialog fields have already
    /// been reset to defaults; the caller should also reset any
    /// state it owns (e.g. key bindings). Not yet applied/persisted
    /// until OK/Apply.
    DefaultAll,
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
    /// Decoded-audio memory cap per file in GiB; 0 = unlimited.
    pub decoded_audio_limit_gb: u32,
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
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PrefsState {
    #[serde(skip)]
    pub tab: PrefsTab,
    /// "Default All" confirmation is showing. UI state only.
    #[serde(skip)]
    pub confirm_default_all: bool,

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
    /// Decoded-audio memory cap per file in GiB (0 = unlimited).
    pub decoded_audio_limit_gb: u32,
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
    /// Beat Map Wizard intro checkbox: offer the wizard automatically
    /// for long files.
    pub beatmap_auto_start_long_files: bool,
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
            confirm_default_all: false,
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
            decoded_audio_limit_gb: 2,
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
            beatmap_auto_start_long_files: true,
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

/// Tolerant deserialisation: each field is read independently,
/// so one corrupt field in a settings file (a negative unsigned
/// value, a string where a number belongs, a wrong-length array)
/// falls back to its default instead of discarding every
/// preference -- and, when embedded in the app settings file,
/// every other setting alongside it. Unknown fields are ignored;
/// a non-object value yields the defaults.
impl<'de> Deserialize<'de> for PrefsState {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let value = serde_json::Value::deserialize(deserializer)?;
        let mut prefs = PrefsState::default();
        let Some(object) = value.as_object() else {
            return Ok(prefs);
        };
        macro_rules! field {
            ($name:ident) => {
                if let Some(raw) = object.get(stringify!($name)) {
                    if let Ok(parsed) = serde_json::from_value(raw.clone()) {
                        prefs.$name = parsed;
                    }
                }
            };
        }
        field!(autosave);
        field!(autosave_minutes);
        field!(theme_light);
        field!(theme_mode);
        field!(open_last_project);
        field!(show_splash);
        field!(draw_event_contents);
        field!(undo_for_fx_params);
        field!(undo_depth);
        field!(confirm_media_delete);
        field!(close_media_when_inactive);
        field!(close_ports_when_inactive);
        field!(multimedia_keyboard);
        field!(prompt_region_marker_names);
        field!(large_render_64bit);
        field!(decoded_audio_limit_gb);
        field!(recent_enabled);
        field!(recent_projects);
        field!(temp_folder);
        field!(snap);
        field!(snap_grid_only);
        field!(grid);
        field!(ripple_edits);
        field!(lock_envelopes_to_events);
        field!(audio_device_type);
        field!(playback_device);
        field!(rear_device);
        field!(center_lfe_device);
        field!(record_device);
        field!(buffer_seconds);
        field!(buffer_frames);
        field!(sample_rate);
        field!(record_bit_depth);
        field!(auto_latency_offset);
        field!(latency_offset_ms);
        field!(loop_min_seconds);
        field!(loop_max_seconds);
        field!(beatmap_auto_start_long_files);
        field!(quick_fade_edges);
        field!(quick_fade_ms);
        field!(midi_in);
        field!(midi_out);
        field!(midi_thru);
        field!(generate_midi_clock);
        field!(enable_realtime_midi);
        field!(midi_input_channel);
        field!(plugin_path);
        field!(plugin_path_alt1);
        field!(plugin_path_alt2);
        field!(plugin_scan_on_startup);
        field!(tempo_min_bpm);
        field!(tempo_max_bpm);
        field!(editing_apps);
        field!(editing_app_names);
        field!(detect_external_editors);
        field!(default_track_kind);
        field!(default_fade_curve);
        field!(sync_generate_device);
        field!(sync_generate_frame_rate);
        field!(sync_clock_device);
        field!(sync_trigger_device);
        field!(sync_trigger_frame_rate);
        field!(envelope_color_target);
        field!(envelope_colors);
        field!(envelope_color_custom);
        field!(browser_multi_preview);
        field!(preview_loop_repeats);
        field!(preview_oneshot_seconds);
        field!(preview_tempo_mapped_measures);
        // Keep the usable entries of a partly-corrupt list.
        if let Some(raw) = object.get("disabled_instruments") {
            if let Some(items) = raw.as_array() {
                prefs.disabled_instruments = items
                    .iter()
                    .filter_map(|item| item.as_str().map(str::to_string))
                    .take(8192)
                    .collect();
            }
        }
        Ok(prefs)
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
        self.decoded_audio_limit_gb = self.decoded_audio_limit_gb.min(64);
        if !GRID_SPACINGS.contains(&self.grid.as_str()) {
            self.grid = "Ruler Marks".to_string();
        }
        // `f32::clamp` passes NaN straight through, and a NaN
        // tempo bound later panics in `clamp_tempo`; every float
        // field is therefore repaired to a finite default first.
        fn finite_clamp(v: f32, default: f32, min: f32, max: f32) -> f32 {
            if v.is_finite() {
                v.clamp(min, max)
            } else {
                default
            }
        }
        self.buffer_seconds = finite_clamp(self.buffer_seconds, 0.35, 0.05, 2.0);
        self.buffer_frames = self.buffer_frames.clamp(16, 16_384);
        if ![22_050, 44_100, 48_000, 88_200, 96_000, 192_000].contains(&self.sample_rate) {
            self.sample_rate = 44_100;
        }
        if ![16, 24, 32].contains(&self.record_bit_depth) {
            self.record_bit_depth = 16;
        }
        self.latency_offset_ms = finite_clamp(self.latency_offset_ms, 0.0, -1000.0, 1000.0);
        self.loop_min_seconds = finite_clamp(self.loop_min_seconds, 0.5, 0.0, 3600.0);
        self.loop_max_seconds = finite_clamp(self.loop_max_seconds, 30.0, 0.0, 3600.0);
        if self.loop_max_seconds < self.loop_min_seconds {
            std::mem::swap(&mut self.loop_min_seconds, &mut self.loop_max_seconds);
        }
        self.quick_fade_ms = self.quick_fade_ms.min(1000);
        self.midi_input_channel = self.midi_input_channel.clamp(-1, 15);
        self.tempo_min_bpm = finite_clamp(self.tempo_min_bpm, 70.0, 40.0, 300.0);
        self.tempo_max_bpm = finite_clamp(self.tempo_max_bpm, 200.0, 40.0, 300.0);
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
        // Bound stored strings: a corrupt settings file with a
        // multi-megabyte device name / path would otherwise be
        // cloned and laid out in combos every frame.
        fn cap_string(value: &mut String, max_chars: usize) {
            if value.chars().count() > max_chars {
                *value = value.chars().take(max_chars).collect();
            }
        }
        for value in [
            &mut self.temp_folder,
            &mut self.playback_device,
            &mut self.rear_device,
            &mut self.center_lfe_device,
            &mut self.record_device,
            &mut self.midi_in,
            &mut self.midi_out,
            &mut self.plugin_path,
            &mut self.plugin_path_alt1,
            &mut self.plugin_path_alt2,
            &mut self.sync_generate_device,
            &mut self.sync_clock_device,
            &mut self.sync_trigger_device,
        ] {
            cap_string(value, 4096);
        }
        for value in self
            .editing_apps
            .iter_mut()
            .chain(&mut self.editing_app_names)
        {
            cap_string(value, 4096);
        }
        self.disabled_instruments
            .retain(|name| !name.trim().is_empty());
        for name in &mut self.disabled_instruments {
            cap_string(name, 512);
        }
        self.disabled_instruments.sort();
        self.disabled_instruments.dedup();
        self.disabled_instruments.truncate(4096);
    }

    /// Whether any setting differs from `baseline` (the state when
    /// the dialog opened / was last applied). UI-only state (active
    /// tab, Default All confirmation) does not count, so switching
    /// tabs alone never enables Apply.
    pub fn is_dirty_vs(&self, baseline: &Self) -> bool {
        let mut a = self.clone();
        let mut b = baseline.clone();
        a.tab = PrefsTab::General;
        b.tab = PrefsTab::General;
        a.confirm_default_all = false;
        b.confirm_default_all = false;
        a != b
    }

    /// Reset every preference to its default, keeping the active tab
    /// (the confirmed "Default All" action).
    pub fn reset_to_defaults(&mut self) {
        let tab = self.tab;
        *self = PrefsState::default();
        self.tab = tab;
    }

    /// Serialise to pretty JSON (the persisted form).
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }

    /// Parse persisted JSON; unknown/missing fields fall back to
    /// defaults and the result is normalised.
    pub fn from_json(text: &str) -> Result<Self, String> {
        if text.len() > 4_000_000 {
            return Err("preferences file is implausibly large".to_string());
        }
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
        use std::io::Read;
        // Bounded read: a corrupt multi-gigabyte "preferences"
        // file must not be slurped whole before the size check.
        let mut file = match std::fs::File::open(path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(e) => return Err(e),
        };
        let mut text = String::new();
        file.by_ref().take(4_000_001).read_to_string(&mut text)?;
        Self::from_json(&text).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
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
        // Safe even before normalize() and while the user has
        // dragged the Editing-tab range inverted: NaN bounds used
        // to panic here, inverted bounds too.
        let mut lo = if self.tempo_min_bpm.is_finite() {
            self.tempo_min_bpm.clamp(40.0, 300.0)
        } else {
            70.0
        };
        let mut hi = if self.tempo_max_bpm.is_finite() {
            self.tempo_max_bpm.clamp(40.0, 300.0)
        } else {
            200.0
        };
        if hi < lo {
            std::mem::swap(&mut lo, &mut hi);
        }
        if bpm.is_nan() {
            120.0_f32.clamp(lo, hi)
        } else {
            bpm.clamp(lo, hi)
        }
    }

    /// Classify imported audio by length: shorter than the loop
    /// range is a one-shot, inside it a loop, longer tempo-mapped.
    pub fn classify_import(&self, seconds: f32) -> ImportKind {
        let lo = if self.loop_min_seconds.is_finite() {
            self.loop_min_seconds.max(0.0)
        } else {
            0.5
        };
        let hi = if self.loop_max_seconds.is_finite() {
            self.loop_max_seconds.max(lo)
        } else {
            30.0_f32.max(lo)
        };
        if !seconds.is_finite() {
            // NaN duration is unknown media, not a long file.
            return if seconds == f32::INFINITY {
                ImportKind::Beatmapped
            } else {
                ImportKind::OneShot
            };
        }
        if seconds < lo {
            ImportKind::OneShot
        } else if seconds <= hi {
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
            "Measures" => {
                if beats_per_measure.is_finite() {
                    beats_per_measure.clamp(1.0, 32.0)
                } else {
                    4.0
                }
            }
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
        let media_seconds = if media_seconds.is_finite() {
            media_seconds.max(0.0)
        } else {
            0.0
        };
        let repeats = self.preview_loop_repeats.clamp(1, 64);
        match kind {
            "loop" => PreviewPlan {
                repeats,
                max_seconds: media_seconds * repeats as f64,
            },
            "beatmapped" => {
                let measures = self.preview_tempo_mapped_measures.clamp(1, 256) as f64;
                let beats = if beats_per_measure.is_finite() {
                    beats_per_measure.clamp(1.0, 32.0)
                } else {
                    4.0
                };
                let measures_seconds = if bpm.is_finite() && bpm > 0.0 {
                    measures * beats * 60.0 / bpm.clamp(1.0, 1000.0)
                } else {
                    media_seconds
                };
                PreviewPlan {
                    repeats: 1,
                    max_seconds: measures_seconds.min(media_seconds).max(0.0),
                }
            }
            _ => PreviewPlan {
                repeats: 1,
                max_seconds: (self.preview_oneshot_seconds.clamp(1, 600) as f64).min(media_seconds),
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
        let seconds = if self.buffer_seconds.is_finite() {
            self.buffer_seconds.clamp(0.05, 2.0)
        } else {
            0.35
        };
        let rate = self.sample_rate.clamp(8_000, 192_000);
        ((seconds * rate as f32).round() as usize).max(1)
    }

    /// Make `theme_mode` and `theme_light` agree. A missing/invalid
    /// mode (older settings file) or a mode that disagrees with
    /// `theme_light` (the coordinator syncing the live theme into
    /// the dialog on open) is derived from `theme_light`; `"auto"`
    /// is left alone, with `theme_light` as its last resolved value.
    pub fn reconcile_theme(&mut self) {
        // Canonicalise hand-edited spellings (" Dark ") first.
        let trimmed = self.theme_mode.trim().to_ascii_lowercase();
        if ["light", "dark", "auto"].contains(&trimmed.as_str()) {
            self.theme_mode = trimmed;
        }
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
        match mode.trim().to_ascii_lowercase().as_str() {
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
        // Never propagate corrupt/un-normalised state (NaN floats,
        // a MIDI channel of 256 truncating to channel 0, an "inf"
        // frame rate) into live behaviour.
        let mut normalized = self.clone();
        normalized.normalize();
        normalized.effects_inner()
    }

    fn effects_inner(&self) -> PrefsEffects {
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
            decoded_audio_limit_gb: self.decoded_audio_limit_gb,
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
            quick_fade_samples: self.quick_fade_edges.then(|| {
                ((self.quick_fade_ms.min(1000) as u64 * self.sample_rate as u64) / 1000) as usize
            }),
            midi_in: device_option(&self.midi_in),
            midi_out: device_option(&self.midi_out),
            midi_thru: self.midi_thru,
            generate_midi_clock: self.generate_midi_clock,
            enable_realtime_midi: self.enable_realtime_midi,
            midi_input_channel: (0..=15)
                .contains(&self.midi_input_channel)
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
                generate_frame_rate: parse_frame_rate(&self.sync_generate_frame_rate),
                generate_clock_device: device_option(&self.sync_clock_device),
                trigger_device: device_option(&self.sync_trigger_device),
                trigger_frame_rate: parse_frame_rate(&self.sync_trigger_frame_rate),
            },
            browser_multi_preview: self.browser_multi_preview,
            preview_loop_repeats: self.preview_loop_repeats,
            preview_oneshot_seconds: self.preview_oneshot_seconds,
            preview_tempo_mapped_measures: self.preview_tempo_mapped_measures,
        }
    }
}

/// Sync frame rate from its label; anything non-finite or out of
/// range (a hand-edited "inf" parses as f32 infinity) is 25 fps.
fn parse_frame_rate(label: &str) -> f32 {
    label
        .trim()
        .parse::<f32>()
        .ok()
        .filter(|rate| rate.is_finite() && (1.0..=120.0).contains(rate))
        .unwrap_or(25.0)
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
        combo_display(value)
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
        // Keep the Browse button on-screen in a narrow dialog.
        let width = width.min((ui.available_width() - 87.0).max(60.0));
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
    keyboard_ui: impl FnMut(&mut Ui),
) -> PrefsAction {
    show_preferences_dirty(ctx, state, open, lists, None, false, keyboard_ui)
}

/// [`show_preferences_with`] with dirty tracking: Apply is greyed
/// while `state` matches `baseline` (the opened/last-applied state)
/// and `extra_dirty` (caller-owned state such as key bindings) is
/// false. With no baseline, Apply is always enabled.
pub fn show_preferences_dirty(
    ctx: &egui::Context,
    state: &mut PrefsState,
    open: &mut bool,
    lists: &PrefsLists<'_>,
    baseline: Option<&PrefsState>,
    extra_dirty: bool,
    mut keyboard_ui: impl FnMut(&mut Ui),
) -> PrefsAction {
    if !*open {
        // Never leave a Default All confirmation armed for the
        // next opening.
        state.confirm_default_all = false;
        return PrefsAction::None;
    }
    // Repair non-finite floats before widgets see them (a NaN
    // slider/DragValue jumps to its range maximum).
    for value in [
        &mut state.buffer_seconds,
        &mut state.latency_offset_ms,
        &mut state.loop_min_seconds,
        &mut state.loop_max_seconds,
        &mut state.tempo_min_bpm,
        &mut state.tempo_max_bpm,
    ] {
        if !value.is_finite() {
            *value = 0.0;
        }
    }
    let confirm_at_start = state.confirm_default_all;
    let mut action = PrefsAction::None;
    let mut close = false;
    // Reference 50: ~434x442 dialog, classic tab strip over a
    // sunken page, Default All inside the page at bottom-right,
    // OK/Cancel/Apply below it at bottom-right (all 75x23).
    dialog_window_resizable_height("Preferences", open, 444.0, true, 442.0, 320.0, 900.0).show(
        ctx,
        |ui| {
            style_dialog_ui(ui);
            if confirm_at_start {
                // The Default All confirmation is modal over this
                // dialog: fields, tabs and buttons behind it are
                // inert (the backdrop blocks the pointer; this
                // also blocks keyboard focus traversal).
                ui.disable();
            }
            let labels: Vec<&str> = PrefsTab::ALL.iter().map(|t| t.label()).collect();
            let selected = PrefsTab::ALL
                .iter()
                .position(|t| *t == state.tab)
                .unwrap_or(0);
            if let Some(i) = dialog_tab_bar(ui, &labels, selected) {
                state.tab = PrefsTab::ALL[i];
            }
            // Tab page follows the (resizable) dialog height. The
            // reserve must cover everything below the page (group
            // margins, Default All, button row): egui grows a
            // resizable window to fit overflowing content, so
            // under-reserving makes the dialog grow every frame.
            let page_h = (ui.available_height() - 76.0).clamp(40.0, 760.0);
            sunken_group(ui, |ui| {
                let page_w = ui.available_width();
                ui.allocate_ui_with_layout(
                    egui::vec2(page_w, page_h),
                    egui::Layout::top_down(egui::Align::Min),
                    |ui| {
                        egui::ScrollArea::vertical()
                            .max_height(page_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                ui.set_min_width(page_w);
                                ui.set_min_height(page_h);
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
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 23.0),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        if dialog_button_enabled(ui, !state.confirm_default_all, "Default All")
                            .clicked()
                        {
                            state.confirm_default_all = true;
                        }
                    },
                );
            });
            ui.add_space(6.0);
            let dirty = extra_dirty || baseline.is_none_or(|base| state.is_dirty_vs(base));
            let [ok, cancel, apply] = bottom_right_buttons_enabled(
                ui,
                ["OK", "Cancel", "Apply"],
                [
                    !state.confirm_default_all,
                    !state.confirm_default_all,
                    dirty && !state.confirm_default_all,
                ],
            );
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
        },
    );
    if !*open && state.confirm_default_all && !close {
        // Closed via the title-bar X while the confirmation was
        // up: do not resurrect the confirmation next opening.
        state.confirm_default_all = false;
        return PrefsAction::None;
    }
    // "Default All" confirmation, modal over the preferences dialog.
    if state.confirm_default_all {
        let mut confirm_open = true;
        let mut decision: Option<bool> = None;
        dialog_window("Default All", &mut confirm_open, 340.0, true).show(ctx, |ui| {
            style_dialog_ui(ui);
            ui.label(
                "Reset all preferences to their defaults?\n\
                 This replaces every setting in this dialog (including \
                 key bindings). Nothing is saved until you click OK or Apply.",
            );
            ui.add_space(8.0);
            let [yes, no] = bottom_right_buttons(ui, ["Yes", "No"]);
            if yes {
                decision = Some(true);
            }
            if no {
                decision = Some(false);
            }
        });
        if esc_pressed(ctx) {
            decision = Some(false);
        } else if enter_pressed(ctx) {
            decision = Some(true);
        }
        match decision {
            Some(true) => {
                state.reset_to_defaults();
                action = PrefsAction::DefaultAll;
            }
            Some(false) => state.confirm_default_all = false,
            None => {}
        }
        if !confirm_open {
            state.confirm_default_all = false;
        }
        // The confirmation owns Esc/Enter this frame.
        return action;
    }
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
        ui.allocate_exact_size(
            egui::vec2(388.0_f32.min(ui.available_width().max(0.0)), 64.0),
            egui::Sense::hover(),
        );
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
                ui.set_min_width(388.0_f32.min(ui.available_width().max(0.0)));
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
                ui.label("Decoded audio memory limit (GB, 0 = unlimited):");
                ui.add(egui::DragValue::new(&mut s.decoded_audio_limit_gb).range(0..=64));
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
        ui.set_min_width(388.0_f32.min(ui.available_width().max(0.0)));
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
        ui.set_min_width(388.0_f32.min(ui.available_width().max(0.0)));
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
        ui.set_min_width(388.0_f32.min(ui.available_width().max(0.0)));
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

    /// Whether `filename` is a plain file name the dialog may
    /// save: no path separators or traversal (`..`, `/`), no
    /// Windows-reserved characters or device names, a non-empty
    /// stem, and a bounded length. Save/Enter stay disabled
    /// while this is false.
    pub fn filename_valid(&self) -> bool {
        let name = self.filename.trim();
        if name.is_empty() || name.chars().count() > 200 {
            return false;
        }
        if name == "." || name == ".." || name.ends_with('.') {
            return false;
        }
        if name.chars().any(|c| {
            c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|')
        }) {
            return false;
        }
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
        if stem.trim().is_empty() {
            return false;
        }
        let upper = stem.trim().to_ascii_uppercase();
        !matches!(
            upper.as_str(),
            "CON"
                | "PRN"
                | "AUX"
                | "NUL"
                | "COM1"
                | "COM2"
                | "COM3"
                | "COM4"
                | "COM5"
                | "COM6"
                | "COM7"
                | "COM8"
                | "COM9"
                | "LPT1"
                | "LPT2"
                | "LPT3"
                | "LPT4"
                | "LPT5"
                | "LPT6"
                | "LPT7"
                | "LPT8"
                | "LPT9"
        )
    }

    /// `filename` with the format's extension appended (an existing
    /// matching extension is not duplicated). Path components are
    /// stripped and an empty stem becomes "Untitled", so even a
    /// caller that bypasses [`RenderAsState::filename_valid`]
    /// cannot be handed a traversal path.
    pub fn file_name_with_extension(&self) -> String {
        let ext = self.extension();
        let name = self.filename.trim();
        let name = name.rsplit(['/', '\\']).next().unwrap_or(name).trim();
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
        let stem = stem.trim().trim_end_matches('.').trim();
        let stem = if stem.is_empty() || stem == ".." {
            "Untitled"
        } else {
            stem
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
        clear_focus_once(ctx, "render-as");
        return None;
    }
    if !RENDER_FORMATS
        .iter()
        .any(|(value, _)| *value == state.format)
    {
        state.format = "wav".to_string();
    }
    let mut action = None;
    // Reference 51: ~422px wide save dialog; Save/Cancel/Custom.../
    // About... form a 75x23 column at the right, aligned with the
    // File name / Save as type / Template / Description rows.
    dialog_window_resizable_height("Render As", open, 430.0, true, 470.0, 380.0, 900.0).show(
        ctx,
        |ui| {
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
            // Cached folder listing: re-reading, sorting and
            // stat-ing a large folder every frame (the folder
            // field is user-typed, e.g. "/usr/lib") stalls the
            // dialog. Refresh only when the folder or its mtime
            // changes; collection itself is capped.
            #[derive(Clone)]
            struct Listing {
                dir: String,
                mtime_nanos: u128,
                total: usize,
                rows: Vec<(String, bool, String)>,
            }
            let dir_key = dir.to_string_lossy().into_owned();
            let mtime_nanos = std::fs::metadata(&dir)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let cache_id = egui::Id::new("render-as-folder-listing");
            let cached = ui
                .ctx()
                .data(|d| d.get_temp::<std::sync::Arc<Listing>>(cache_id))
                .filter(|listing| listing.dir == dir_key && listing.mtime_nanos == mtime_nanos);
            let listing = match cached {
                Some(listing) => listing,
                None => {
                    let mut rows: Vec<(String, bool, String)> = Vec::new();
                    let mut total = 0usize;
                    if let Ok(entries) = std::fs::read_dir(&dir) {
                        for entry in entries.flatten() {
                            total += 1;
                            if rows.len() < 500 {
                                let name = entry.file_name().to_string_lossy().into_owned();
                                let is_dir = entry.path().is_dir();
                                let modified = entry
                                    .metadata()
                                    .and_then(|m| m.modified())
                                    .ok()
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| format_modified_date(d.as_secs()))
                                    .unwrap_or_default();
                                rows.push((name, is_dir, modified));
                            }
                            if total >= 20_000 {
                                break;
                            }
                        }
                    }
                    rows.sort_by(|a, b| a.0.cmp(&b.0));
                    let listing = Listing {
                        dir: dir_key,
                        mtime_nanos,
                        total,
                        rows,
                    };
                    let listing = std::sync::Arc::new(listing);
                    ui.ctx()
                        .data_mut(|d| d.insert_temp(cache_id, listing.clone()));
                    listing
                }
            };
            let names = &listing.rows;
            // File list follows the (resizable) dialog height.
            let list_h = (ui.available_height() - 300.0).clamp(30.0, 560.0);
            sunken_field(ui, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(list_h)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(402.0_f32.min(ui.available_width().max(0.0)));
                        ui.set_min_height(list_h);
                        ui.horizontal(|ui| {
                            ui.label("Name");
                            ui.add_space(226.0);
                            ui.label("Date modified");
                        });
                        if listing.total > 50 {
                            ui.weak(format!("(showing 50 of {} entries)", listing.total));
                        }
                        for (name, is_dir, modified) in names.iter().take(50) {
                            let is_dir = *is_dir;
                            let modified = modified.clone();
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
            // Field column shrinks in a narrow window so the
            // Save/Cancel column stays on-screen.
            let field_w = (ui.available_width() - 170.0).clamp(70.0, 235.0);
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    egui::Grid::new("render-as-grid")
                        .num_columns(2)
                        .spacing([8.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("File name:");
                            let resp = text_field(ui, &mut state.filename, field_w);
                            focus_once(ui.ctx(), "render-as", &resp);
                            ui.end_row();

                            ui.label("Save as type:");
                            if combo_str(
                                ui,
                                "render-format",
                                &mut state.format,
                                &RENDER_FORMATS,
                                field_w,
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
                                field_w,
                            );
                            ui.end_row();

                            ui.label("Description:");
                            ui.add(
                                egui::TextEdit::multiline(&mut state.description)
                                    .desired_width(field_w)
                                    .desired_rows(2)
                                    .char_limit(8192)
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
                    let can_save = state.filename_valid();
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
        },
    );
    if action.is_none() && !*open {
        // Title-bar X is Cancel, and must not leave the
        // focus-once flag armed (the next opening would not
        // focus the file name field).
        action = Some(RenderAction::Cancel);
    }
    if action.is_none() && esc_pressed(ctx) {
        action = Some(RenderAction::Cancel);
    } else if action.is_none() && enter_pressed(ctx) && state.filename_valid() {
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
    // Clamp absurd timestamps (year 9999) before the civil-date
    // arithmetic so no intermediate can overflow.
    let secs = secs.min(253_402_300_799);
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
    // Single pass: substituted values are never re-scanned, so a
    // track literally named "{n}" stays "{n}" instead of being
    // expanded by a later replace.
    let mut out = String::with_capacity(template.len());
    let mut rest = template;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let tail = &rest[open..];
        if let Some(stripped) = tail.strip_prefix("{track}") {
            out.push_str(track);
            rest = stripped;
        } else if let Some(stripped) = tail.strip_prefix("{project}") {
            out.push_str(project);
            rest = stripped;
        } else if let Some(stripped) = tail.strip_prefix("{n}") {
            out.push_str(&n.to_string());
            rest = stripped;
        } else {
            out.push('{');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    out
}

/// Parse a measure.beat.tick position ("5.1.000", ticks are
/// thousandths of a beat) into timeline beats. Measure and beat are
/// 1-based. A bare number is taken as a beat count.
pub fn parse_position_beats(position: &str, beats_per_measure: f64) -> Result<f64, String> {
    let text = position.trim();
    if text.is_empty() || text.chars().count() > 32 {
        return Err("position is empty or too long".to_string());
    }
    let beats_per_measure = if beats_per_measure.is_finite() {
        beats_per_measure.clamp(1.0, 32.0)
    } else {
        4.0
    };
    let parts: Vec<&str> = text.split('.').collect();
    match parts.len() {
        // Bare beat count, integer or decimal ("12", "12.5").
        // "inf" / "NaN" / "1e999" parse as f64, so finiteness and
        // range are checked explicitly: a NaN start beat used to
        // sail through plan validation.
        1 | 2 => {
            let beats: f64 = text
                .parse()
                .map_err(|_| format!("invalid position {position:?}"))?;
            if !beats.is_finite() || !(0.0..=10_000_000.0).contains(&beats) {
                return Err(format!("position {position:?} is out of range"));
            }
            Ok(beats)
        }
        3 => {
            let measure: i64 = parts[0]
                .parse()
                .map_err(|_| format!("invalid measure in {position:?}"))?;
            let beat: i64 = parts[1]
                .parse()
                .map_err(|_| format!("invalid beat in {position:?}"))?;
            let ticks: i64 = parts[2]
                .parse()
                .map_err(|_| format!("invalid ticks in {position:?}"))?;
            if !(1..=1_000_000).contains(&measure)
                || !(1..=64).contains(&beat)
                || !(0..1000).contains(&ticks)
            {
                return Err(format!("position {position:?} is out of range"));
            }
            Ok(
                (measure - 1) as f64 * beats_per_measure
                    + (beat - 1) as f64
                    + ticks as f64 / 1000.0,
            )
        }
        _ => Err(format!(
            "position {position:?} should look like measure.beat.tick"
        )),
    }
}

/// Format timeline beats as a measure.beat.tick position string.
pub fn format_position_beats(beats: f64, beats_per_measure: f64) -> String {
    let bpm = if beats_per_measure.is_finite() {
        beats_per_measure.clamp(1.0, 32.0)
    } else {
        4.0
    };
    // inf / huge beats used to saturate `as i64` and then panic
    // on `+ 1` in debug builds.
    let beats = if beats.is_finite() {
        beats.clamp(0.0, 1.0e12)
    } else if beats == f64::INFINITY {
        1.0e12
    } else {
        0.0
    };
    let measure = (beats / bpm).floor();
    let within = beats - measure * bpm;
    let mut beat = within.floor();
    let mut ticks = ((within - beat) * 1000.0).round() as i64;
    let mut measure = measure as i64;
    if ticks >= 1000 {
        ticks -= 1000;
        beat += 1.0;
        if beat >= bpm {
            beat = 0.0;
            measure = measure.saturating_add(1);
        }
    }
    format!(
        "{}.{}.{:03}",
        measure.saturating_add(1),
        beat as i64 + 1,
        ticks
    )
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
        if file_name == "." || file_name == ".." || file_name.chars().count() > 200 {
            return Err("take file name is not a plain file name".to_string());
        }
        if file_name.chars().any(|c| c.is_control()) {
            return Err("take file name contains control characters".to_string());
        }
        if self.take_number == 0 || self.take_number > 9999 {
            return Err("take number is out of range".to_string());
        }
        if self.count_in_bars > 64 {
            return Err("count-in is out of range".to_string());
        }
        if ![22_050, 44_100, 48_000, 88_200, 96_000, 192_000].contains(&self.sample_rate) {
            return Err("sample rate is not supported".to_string());
        }
        if ![16, 24, 32].contains(&self.bit_depth) {
            return Err("bit depth is not supported".to_string());
        }
        if !["stereo", "left", "right", "mono"].contains(&self.input_channel.as_str()) {
            return Err("input channel is not supported".to_string());
        }
        let start_beat = if self.from_start {
            0.0
        } else {
            parse_position_beats(&self.position, beats_per_measure)?
        };
        let punch = if self.punch_enabled {
            // NaN comparisons are all false, so a NaN punch region
            // used to pass both checks below.
            if !self.punch_in_beat.is_finite() || !self.punch_out_beat.is_finite() {
                return Err("punch beats must be finite".to_string());
            }
            if self.punch_out_beat <= self.punch_in_beat {
                return Err("punch-out beat must be after punch-in beat".to_string());
            }
            if self.punch_in_beat < 0.0 || self.punch_out_beat > 10_000_000.0 {
                return Err("punch beats are out of range".to_string());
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
            count_in_beats: self.count_in_bars as f64
                * if beats_per_measure.is_finite() {
                    beats_per_measure.clamp(1.0, 32.0)
                } else {
                    4.0
                },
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
        // NaN.clamp is NaN, and `frac > NaN` is false for every
        // segment: a NaN level lit the whole meter red.
        let level = if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        };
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
        let peak = if peak.is_finite() {
            peak.clamp(0.0, 1.0)
        } else {
            0.0
        };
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
        clear_focus_once(ctx, "record");
        return None;
    }
    if ![22_050, 44_100, 48_000, 88_200, 96_000, 192_000].contains(&state.sample_rate) {
        state.sample_rate = 44_100;
    }
    if ![16, 24, 32].contains(&state.bit_depth) {
        state.bit_depth = 16;
    }
    if !["stereo", "left", "right", "mono"].contains(&state.input_channel.as_str()) {
        state.input_channel = "stereo".to_string();
    }
    state.take_number = state.take_number.clamp(1, 999);
    state.count_in_bars = state.count_in_bars.min(16);
    for beat in [&mut state.punch_in_beat, &mut state.punch_out_beat] {
        if !beat.is_finite() {
            *beat = 0.0;
        }
    }
    let sane_level = |level: f32| {
        if level.is_finite() {
            level.clamp(0.0, 1.0)
        } else {
            0.0
        }
    };
    state.level = sane_level(lists.level_l);
    state.level_r = sane_level(lists.level_r);
    state.peak_l = sane_level(state.peak_l);
    state.peak_r = sane_level(state.peak_r);
    state.peak_l = (state.peak_l * 0.98).max(state.level);
    state.peak_r = (state.peak_r * 0.98).max(state.level_r);
    let mut action = None;
    let mut close = false;
    // Reference 52: ~540x340, meter at the left, Start/Cancel as a
    // 75x23 column at the top-right, Monitor/Attributes/Change...
    // along the bottom.
    dialog_window_resizable_height("Record", open, 524.0, true, 380.0, 300.0, 640.0)
        .show(ctx, |ui| {
        style_dialog_ui(ui);
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
        if ui.available_width() < 420.0 {
            // Long checkbox/error labels must not force the
            // window wider than a tiny screen.
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
        }
        // Centre column shrinks in a narrow window so the
        // Start/Cancel column stays on-screen.
        let content_w = (ui.available_width() - 145.0).clamp(120.0, 362.0);
        ui.horizontal_top(|ui| {
            record_meter(ui, state.level, state.level_r, state.peak_l, state.peak_r);
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.set_width(content_w);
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
                            let name_resp = text_field(ui, &mut state.filename, (content_w - 90.0).clamp(60.0, 272.0));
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
                                .char_limit(32)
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
                                (content_w - 110.0).clamp(60.0, 272.0),
                            );
                        } else {
                            combo_device(
                                ui,
                                "record-audio-device",
                                &mut state.device,
                                lists.input_devices,
                                NO_DEVICE,
                                (content_w - 110.0).clamp(60.0, 272.0),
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
        ui.horizontal_wrapped(|ui| {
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
    });
    if action.is_none() && !*open {
        // Title-bar X is Cancel: without this, `recording` stayed
        // true and the next opening showed Stop with the setup
        // fields disabled although no take was running.
        state.recording = false;
        action = Some(RecordAction::Cancel);
        close = true;
    }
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
    state.key_root = state.key_root.rem_euclid(12);
    if !state.tempo_bpm.is_finite() {
        state.tempo_bpm = 120.0;
    }
    state.num = state.num.clamp(1, 32);
    if ![1, 2, 4, 8, 16, 32].contains(&state.den) {
        state.den = 4;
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
// Event List (reference 17: MIDI list editor columns)
// ---------------------------------------------------------------------

/// One row of the Event List, in the reference list-editor columns:
/// Track | H:M:S:F | M.B.T | Channel | Message | Data 1..4. The
/// caller builds rows from the project (conductor rows first, then
/// notes/controllers/bends and timeline events); this module only
/// renders them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct EventListRow {
    /// 0 = conductor track, otherwise 1-based track number.
    pub track: usize,
    /// Start beat (for sorting / seeking).
    pub beat: f32,
    pub hmsf: String,
    pub mbt: String,
    /// "-" for conductor rows, else 1-based channel.
    pub channel: String,
    pub message: String,
    pub data: [String; 4],
    /// Conductor/meta rows render in the reference's muted red;
    /// controller rows in blue; notes/events in the text colour.
    pub kind: EventListRowKind,
    /// Timeline event to select on click, if this row is one.
    pub select: Option<(usize, usize)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum EventListRowKind {
    #[default]
    Note,
    Controller,
    Meta,
}

/// What the Event List body reported this frame.
#[derive(Clone, Debug, PartialEq)]
pub enum EventListAction {
    /// Row clicked: select this timeline event (if any) and move the
    /// cursor to the row's beat.
    RowClicked {
        beat: f32,
        select: Option<(usize, usize)>,
        track: usize,
    },
    Play,
    Stop,
    GoToStart,
    GoToEnd,
    PrevMeasure,
    NextMeasure,
    /// Loop start/end fields edited (beats).
    LoopEdited(f32, f32),
    Help,
    Close,
}

/// Column widths for the reference list-editor grid (Data 4 flexes).
const EVENT_LIST_COLS: [f32; 8] = [44.0, 78.0, 62.0, 52.0, 150.0, 110.0, 130.0, 90.0];

fn event_row_colour(kind: EventListRowKind) -> Color32 {
    match kind {
        EventListRowKind::Note => text(),
        EventListRowKind::Controller => {
            if is_dark() {
                Color32::from_rgb(0x7F, 0xB8, 0xE8)
            } else {
                Color32::from_rgb(0x1E, 0x5A, 0xB0)
            }
        }
        EventListRowKind::Meta => {
            if is_dark() {
                Color32::from_rgb(0xE0, 0x90, 0x90)
            } else {
                Color32::from_rgb(0xA0, 0x3C, 0x46)
            }
        }
    }
}

/// Event List body (reference 17): header row with the current track
/// name, a grey banner, Track filter + position + toolbar, the
/// column grid in a sunken pane, and a transport/loop footer.
/// `track_names` feeds the filter combo (index 0 = conductor is not
/// offered; "All Tracks" shows everything). Filter and the selected
/// row live in egui temp data, so the caller keeps no extra state.
#[allow(clippy::too_many_arguments)]
pub fn show_event_list(
    ui: &mut Ui,
    title: &str,
    track_names: &[String],
    rows: &[EventListRow],
    position_label: &str,
    loop_region: (f32, f32),
    loop_labels: (String, String),
    playing: bool,
) -> Vec<EventListAction> {
    style_dialog_ui(ui);
    let input_guard = capture_body_input_guard(ui.ctx());
    let mut actions = Vec::new();
    if let Some(act) = dialog_title_bar(ui, title, false) {
        if act == DialogTitleAction::Close {
            actions.push(EventListAction::Close);
        }
    }
    // Grey banner strip (reference: product banner left, About right).
    let banner_h = 20.0;
    let banner_w = if ui.available_width().is_finite() {
        ui.available_width().max(0.0)
    } else {
        0.0
    };
    let (banner, _) = ui.allocate_exact_size(egui::vec2(banner_w, banner_h), egui::Sense::hover());
    let painter = ui.painter_at(banner);
    painter.rect_filled(banner, CornerRadius::ZERO, remap(Color32::from_gray(0x8A)));
    painter.text(
        egui::pos2(banner.left() + 6.0, banner.center().y),
        egui::Align2::LEFT_CENTER,
        "Alkali MIDI List Editor",
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
    let about_rect = egui::Rect::from_min_size(
        egui::pos2(
            (banner.right() - 52.0).max(banner.left()),
            banner.top() + 2.0,
        ),
        egui::vec2(50.0_f32.min(banner_w), 16.0),
    );
    let about = ui
        .interact(
            about_rect,
            ui.id().with("event-list-about"),
            egui::Sense::click(),
        )
        .on_hover_text("About the list editor (opens Help)");
    if about.is_pointer_button_down_on() {
        super::gui_theme::paint_bevel(&painter, about_rect, true);
    }
    painter.text(
        about_rect.center()
            + super::gui_theme::pressed_offset(true, about.is_pointer_button_down_on(), false),
        egui::Align2::CENTER_CENTER,
        "About ?",
        egui::FontId::proportional(11.0),
        Color32::WHITE,
    );
    if about.clicked() {
        actions.push(EventListAction::Help);
    }

    // Track filter + position + toolbar row.
    let filter_id = egui::Id::new("event-list-track-filter");
    let mut filter: i32 = ui.ctx().data(|d| d.get_temp(filter_id).unwrap_or(-1));
    if filter >= track_names.len() as i32 {
        // Stale filter from a project with more tracks: the combo
        // read "All Tracks" while the grid hid every track row.
        filter = -1;
    }
    ui.horizontal(|ui| {
        ui.label("Track:");
        let selected = if filter < 0 {
            "All Tracks".to_string()
        } else {
            track_names
                .get(filter as usize)
                .cloned()
                .unwrap_or_else(|| "All Tracks".into())
        };
        ui.style_mut().visuals.widgets.inactive.bg_fill = field();
        ui.style_mut().visuals.widgets.hovered.bg_fill = field();
        egui::ComboBox::from_id_salt("event-list-track")
            .selected_text(selected)
            .width(150.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut filter, -1, "All Tracks");
                for (i, name) in track_names.iter().enumerate() {
                    ui.selectable_value(&mut filter, i as i32, name);
                }
            });
        ui.style_mut().visuals.widgets.inactive.bg_fill = face();
        ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
        ui.add_space(8.0);
        ui.monospace(position_label);
        ui.add_space(8.0);
        // Toolbar: seek/measure navigation (reference icon row).
        if tool_square(ui, ph::SKIP_BACK, "Go to start", true).clicked() {
            actions.push(EventListAction::GoToStart);
        }
        if tool_square(ui, ph::CARET_LEFT, "Previous measure", true).clicked() {
            actions.push(EventListAction::PrevMeasure);
        }
        if tool_square(ui, ph::CARET_RIGHT, "Next measure", true).clicked() {
            actions.push(EventListAction::NextMeasure);
        }
        if tool_square(ui, ph::SKIP_FORWARD, "Go to end", true).clicked() {
            actions.push(EventListAction::GoToEnd);
        }
    });
    ui.ctx().data_mut(|d| d.insert_temp(filter_id, filter));

    // Column grid in a sunken pane; header row stays put.
    let footer_h = 30.0;
    let grid_h = (ui.available_height() - footer_h).max(120.0);
    let visible: Vec<&EventListRow> = rows
        .iter()
        .filter(|r| filter < 0 || r.track == filter as usize + 1 || r.track == 0)
        .collect();
    let selected_id = egui::Id::new("event-list-selected-row");
    let mut selected: Option<usize> = ui.ctx().data(|d| d.get_temp(selected_id).unwrap_or(None));
    if selected.is_some_and(|index| index >= visible.len()) {
        selected = None;
    }
    let grid_w = ui.available_width();
    sunken_field(ui, |ui| {
        ui.set_min_size(egui::vec2((grid_w - 10.0).max(200.0), grid_h));
        // Header.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (i, head) in [
                "Track", "H:M:S:F", "M.B.T", "Channel", "Message", "Data 1", "Data 2", "Data 3",
                "Data 4",
            ]
            .iter()
            .enumerate()
            {
                let w = if i == 8 {
                    (grid_w - EVENT_LIST_COLS.iter().sum::<f32>() - 14.0).max(120.0)
                } else {
                    EVENT_LIST_COLS[i]
                };
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 16.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, CornerRadius::ZERO, face());
                painter.rect_stroke(
                    rect,
                    CornerRadius::ZERO,
                    Stroke::new(1.0_f32, border()),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    egui::pos2(rect.left() + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    head,
                    egui::FontId::proportional(11.0),
                    text(),
                );
            }
        });
        // Virtualised rows: a project with tens of thousands of
        // events must not lay out every row every frame.
        egui::ScrollArea::vertical()
            .id_salt("event-list-rows")
            .auto_shrink([false, false])
            .max_height((grid_h - 20.0).max(30.0))
            .show_rows(ui, 16.0, visible.len(), |ui, range| {
                if visible.is_empty() {
                    ui.weak("No events. Paint events or add MIDI notes to see them here.");
                }
                for vi in range {
                    let row = visible[vi];
                    let colour = event_row_colour(row.kind);
                    let cells = [
                        row.track.to_string(),
                        combo_display(&row.hmsf),
                        combo_display(&row.mbt),
                        combo_display(&row.channel),
                        combo_display(&row.message),
                        combo_display(&row.data[0]),
                        combo_display(&row.data[1]),
                        combo_display(&row.data[2]),
                        combo_display(&row.data[3]),
                    ];
                    let mut row_clicked = false;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (i, cell) in cells.iter().enumerate() {
                            let w = if i == 8 {
                                (grid_w - EVENT_LIST_COLS.iter().sum::<f32>() - 14.0).max(120.0)
                            } else {
                                EVENT_LIST_COLS[i]
                            };
                            let (rect, resp) =
                                ui.allocate_exact_size(egui::vec2(w, 15.0), egui::Sense::click());
                            let painter = ui.painter_at(rect);
                            if selected == Some(vi) {
                                painter.rect_filled(rect, CornerRadius::ZERO, selection());
                            }
                            painter.line_segment(
                                [rect.right_top(), rect.right_bottom()],
                                Stroke::new(1.0_f32, remap(Color32::from_gray(0xD8))),
                            );
                            let clip = painter.with_clip_rect(rect);
                            clip.text(
                                egui::pos2(rect.left() + 4.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                cell,
                                egui::FontId::proportional(11.0),
                                colour,
                            );
                            if resp.clicked() {
                                row_clicked = true;
                            }
                        }
                    });
                    if row_clicked {
                        selected = Some(vi);
                        actions.push(EventListAction::RowClicked {
                            beat: if row.beat.is_finite() {
                                row.beat.max(0.0)
                            } else {
                                0.0
                            },
                            select: row.select,
                            track: row.track,
                        });
                    }
                }
            });
    });
    ui.ctx().data_mut(|d| d.insert_temp(selected_id, selected));

    // Transport + loop footer (reference bottom strip).
    ui.horizontal(|ui| {
        if tool_square(ui, ph::SKIP_BACK, "Go to start", true).clicked() {
            actions.push(EventListAction::GoToStart);
        }
        if tool_square(ui, ph::PLAY, "Play", !playing).clicked() {
            actions.push(EventListAction::Play);
        }
        if tool_square(ui, ph::PAUSE, "Pause / stop", playing).clicked() {
            actions.push(EventListAction::Stop);
        }
        if tool_square(ui, ph::STOP, "Stop", playing).clicked() {
            actions.push(EventListAction::Stop);
        }
        if tool_square(ui, ph::SKIP_FORWARD, "Go to end", true).clicked() {
            actions.push(EventListAction::GoToEnd);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let (mut start, mut end) = loop_region;
            let mut edited = false;
            // Right-to-left: end field first visually last.
            let end_resp = ui.add(
                egui::DragValue::new(&mut end)
                    .range(0.0..=100000.0)
                    .speed(0.05)
                    .custom_formatter(|v, _| {
                        let _ = v;
                        loop_labels.1.clone()
                    }),
            );
            let start_resp = ui.add(
                egui::DragValue::new(&mut start)
                    .range(0.0..=100000.0)
                    .speed(0.05)
                    .custom_formatter(|v, _| {
                        let _ = v;
                        loop_labels.0.clone()
                    }),
            );
            ui.label("Loop:");
            if start_resp.changed() || end_resp.changed() {
                edited = true;
            }
            if edited && start.is_finite() && end.is_finite() {
                // Never silently drop the edit: an end dragged
                // before the start clamps to a minimum loop.
                let start = start.max(0.0);
                let end = end.max(start + 0.0625);
                actions.push(EventListAction::LoopEdited(start, end));
            }
        });
    });
    if esc_pressed_guarded(ui.ctx(), input_guard) {
        actions.push(EventListAction::Close);
    }
    actions
}

// ---------------------------------------------------------------------
// Project Properties (reference 24 / 24b)
// ---------------------------------------------------------------------

/// Editable fields for Project Properties, borrowed from the app so
/// edits land in place exactly as before.
pub struct ProjectPropsFields<'a> {
    pub title: &'a mut String,
    pub artist: &'a mut String,
    pub engineer: &'a mut String,
    pub copyright: &'a mut String,
    pub comments: &'a mut String,
    pub master_surround: &'a mut bool,
    pub additional_buses: &'a mut u32,
    pub sample_rate: &'a mut u32,
    pub bit_depth: &'a mut u32,
    pub lfe_filter: &'a mut bool,
    pub lfe_cutoff: &'a mut String,
    pub lfe_quality: &'a mut String,
    pub start_new_projects: &'a mut bool,
    // Device superset, folded into the Audio tab's More section.
    pub output_device: &'a mut String,
    pub input_device: &'a mut String,
    pub buffer_frames: &'a mut u32,
    pub latency_ms: &'a mut f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProjectPropsAction {
    Ok,
    Cancel,
    Apply,
    Help,
    Close,
    AudioPreferences,
    SaveDevices,
}

/// Project Properties body (reference 24 Summary / 24b Audio):
/// tabbed sunken page, label/field rows, "Start all new projects
/// with these settings" under the page, OK/Cancel/Apply bottom
/// right, `?` help in the title bar. Device controls (not in the
/// reference) fold into a closed More section on the Audio tab.
/// `summary_line` is the project stats line shown under Comments;
/// `inputs`/`outputs` are the device names for the More section.
pub fn show_project_properties(
    ui: &mut Ui,
    tab: &mut usize,
    fields: ProjectPropsFields<'_>,
    summary_line: &str,
    inputs: &[String],
    outputs: &[String],
) -> Vec<ProjectPropsAction> {
    style_dialog_ui(ui);
    let input_guard = capture_body_input_guard(ui.ctx());
    *tab = (*tab).min(1);
    if !fields.latency_ms.is_finite() {
        *fields.latency_ms = 0.0;
    }
    let mut actions = Vec::new();
    match dialog_title_bar(ui, "Project Properties", true) {
        Some(DialogTitleAction::Help) => actions.push(ProjectPropsAction::Help),
        Some(DialogTitleAction::Close) => actions.push(ProjectPropsAction::Close),
        None => {}
    }
    let page_h = 300.0;
    let (clicked, ()) = tabbed_page(ui, &["Summary", "Audio"], *tab, |ui| {
        ui.set_min_height(page_h);
        if *tab == 0 {
            let label_w = 72.0;
            let field_w = (ui.available_width() - label_w - 12.0).max(160.0);
            egui::Grid::new("project-props-summary")
                .num_columns(2)
                .spacing([6.0, 5.0])
                .show(ui, |ui| {
                    for (label, value) in [
                        ("Title:", &mut *fields.title),
                        ("Artist:", &mut *fields.artist),
                        ("Engineer:", &mut *fields.engineer),
                        ("Copyright:", &mut *fields.copyright),
                    ] {
                        ui.label(label);
                        text_field(ui, value, field_w);
                        ui.end_row();
                    }
                    ui.label("Comments:");
                    ui.add(
                        egui::TextEdit::multiline(fields.comments)
                            .desired_width(field_w)
                            .desired_rows(9)
                            .char_limit(65_536)
                            .background_color(field()),
                    );
                    ui.end_row();
                });
            ui.add_space(4.0);
            ui.weak(summary_line);
        } else {
            let label_w = 210.0;
            let field_w = 150.0;
            egui::Grid::new("project-props-audio")
                .num_columns(2)
                .spacing([6.0, 5.0])
                .show(ui, |ui| {
                    ui.label("Master bus mode:");
                    ui.allocate_ui_with_layout(
                        egui::vec2(field_w, 21.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            let mut mode = if *fields.master_surround {
                                "5.1 Surround".to_string()
                            } else {
                                "Stereo".to_string()
                            };
                            if combo_plain(
                                ui,
                                "proj-master-mode",
                                &mut mode,
                                &["Stereo", "5.1 Surround"],
                                field_w,
                            ) {
                                *fields.master_surround = mode == "5.1 Surround";
                            }
                        },
                    );
                    ui.end_row();
                    ui.label("Number of additional stereo busses:");
                    ui.add(
                        egui::DragValue::new(fields.additional_buses)
                            .range(0..=26)
                            .speed(1.0),
                    );
                    ui.end_row();
                    ui.label("Sample rate (Hz):");
                    let mut rate = fields.sample_rate.to_string();
                    // Reference shows thousands separators (44,100).
                    let rate_label = match *fields.sample_rate {
                        44_100 => "44,100".to_string(),
                        22_050 => "22,050".to_string(),
                        48_000 => "48,000".to_string(),
                        88_200 => "88,200".to_string(),
                        96_000 => "96,000".to_string(),
                        192_000 => "192,000".to_string(),
                        other => other.to_string(),
                    };
                    let _ = label_w;
                    ui.allocate_ui_with_layout(
                        egui::vec2(field_w, 21.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.style_mut().visuals.widgets.inactive.bg_fill = field();
                            ui.style_mut().visuals.widgets.hovered.bg_fill = field();
                            egui::ComboBox::from_id_salt("proj-sample-rate")
                                .selected_text(rate_label)
                                .width(field_w)
                                .show_ui(ui, |ui| {
                                    for r in [22_050u32, 44_100, 48_000, 88_200, 96_000, 192_000] {
                                        let text = match r {
                                            44_100 => "44,100",
                                            22_050 => "22,050",
                                            48_000 => "48,000",
                                            88_200 => "88,200",
                                            96_000 => "96,000",
                                            _ => "192,000",
                                        };
                                        if ui
                                            .selectable_value(&mut rate, r.to_string(), text)
                                            .changed()
                                        {
                                            *fields.sample_rate = r;
                                        }
                                    }
                                });
                            ui.style_mut().visuals.widgets.inactive.bg_fill = face();
                            ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
                        },
                    );
                    ui.end_row();
                    ui.label("Bit depth:");
                    let mut bits = fields.bit_depth.to_string();
                    if combo_plain(ui, "proj-bit-depth", &mut bits, &["16", "24", "32"], 90.0) {
                        if let Ok(v) = bits.parse() {
                            *fields.bit_depth = v;
                        }
                    }
                    ui.end_row();
                });
            ui.add_space(2.0);
            ui.add_enabled(
                *fields.master_surround,
                egui::Checkbox::new(
                    fields.lfe_filter,
                    "Enable low-pass filter on LFE (surround projects only)",
                ),
            );
            ui.add_enabled_ui(*fields.master_surround && *fields.lfe_filter, |ui| {
                egui::Grid::new("project-props-lfe")
                    .num_columns(2)
                    .spacing([6.0, 5.0])
                    .show(ui, |ui| {
                        ui.label("Cutoff frequency for low-pass filter (Hz):");
                        combo_plain(
                            ui,
                            "proj-lfe-cutoff",
                            fields.lfe_cutoff,
                            &["80", "120 (Dolby pro/film)", "150", "200"],
                            170.0,
                        );
                        ui.end_row();
                        ui.label("Low-pass filter quality:");
                        combo_plain(
                            ui,
                            "proj-lfe-quality",
                            fields.lfe_quality,
                            &["Good", "Best"],
                            90.0,
                        );
                        ui.end_row();
                    });
            });
            ui.add_space(6.0);
            // Superset: device selection lives in Preferences in the
            // reference; keep it reachable but folded away.
            more_section(ui, "project-props-more", "More: audio devices", |ui| {
                egui::Grid::new("project-props-devices")
                    .num_columns(2)
                    .spacing([6.0, 5.0])
                    .show(ui, |ui| {
                        ui.label("Output:");
                        device_combo(ui, "proj-out-device", fields.output_device, outputs);
                        ui.end_row();
                        ui.label("Input:");
                        device_combo(ui, "proj-in-device", fields.input_device, inputs);
                        ui.end_row();
                        ui.label("Buffer (frames):");
                        ui.horizontal(|ui| {
                            for buf in [64u32, 128, 256, 512, 1024, 2048] {
                                ui.selectable_value(fields.buffer_frames, buf, buf.to_string());
                            }
                        });
                        ui.end_row();
                    });
                if ui
                    .add(
                        egui::Slider::new(fields.latency_ms, -100.0..=100.0)
                            .text("Record latency offset (ms)"),
                    )
                    .changed()
                {
                    // Applied when saved / on next record.
                }
                ui.horizontal(|ui| {
                    if dialog_button(ui, "Save device settings").clicked() {
                        actions.push(ProjectPropsAction::SaveDevices);
                    }
                    if dialog_button(ui, "Audio preferences...").clicked() {
                        actions.push(ProjectPropsAction::AudioPreferences);
                    }
                });
                ui.weak(
                    "Project audio is rendered at 44.1 kHz; the device rate is honoured by resampling on playback.",
                );
            });
        }
    });
    if let Some(i) = clicked {
        *tab = i;
    }
    ui.add_space(4.0);
    ui.checkbox(
        fields.start_new_projects,
        "Start all new projects with these settings",
    );
    ui.separator();
    let [ok, cancel, apply] = bottom_right_buttons(ui, ["OK", "Cancel", "Apply"]);
    if ok {
        actions.push(ProjectPropsAction::Ok);
    }
    if cancel {
        actions.push(ProjectPropsAction::Cancel);
    }
    if apply {
        actions.push(ProjectPropsAction::Apply);
    }
    if actions.is_empty() && esc_pressed_guarded(ui.ctx(), input_guard) {
        actions.push(ProjectPropsAction::Cancel);
    } else if actions.is_empty() && enter_pressed_guarded(ui.ctx(), input_guard) {
        actions.push(ProjectPropsAction::Ok);
    }
    actions
}

fn device_combo(ui: &mut Ui, id: &str, value: &mut String, names: &[String]) {
    ui.style_mut().visuals.widgets.inactive.bg_fill = field();
    ui.style_mut().visuals.widgets.hovered.bg_fill = field();
    let selected = if value.is_empty() {
        "System default".to_string()
    } else {
        combo_display(value)
    };
    egui::ComboBox::from_id_salt(id)
        .selected_text(selected)
        .width(220.0)
        .show_ui(ui, |ui| {
            ui.selectable_value(value, String::new(), "System default");
            for name in names {
                ui.selectable_value(value, name.clone(), name);
            }
        });
    ui.style_mut().visuals.widgets.inactive.bg_fill = face();
    ui.style_mut().visuals.widgets.hovered.bg_fill = button_hover();
}

// ---------------------------------------------------------------------
// About Alkali (reference 55, Alkali branding)
// ---------------------------------------------------------------------

/// Facts for the About dialog, gathered by the caller.
pub struct AboutInfo {
    pub version: String,
    /// Computer tab rows (label, value).
    pub computer: Vec<(String, String)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AboutAction {
    Ok,
    Close,
}

/// About body (reference 55): General / Computer / Copyrights tabs
/// over a sunken page, logo block + name/version on General, OK
/// bottom right. Alkali branding throughout; no reference artwork.
pub fn show_about(ui: &mut Ui, tab: &mut usize, info: &AboutInfo) -> Vec<AboutAction> {
    style_dialog_ui(ui);
    let input_guard = capture_body_input_guard(ui.ctx());
    *tab = (*tab).min(2);
    let mut actions = Vec::new();
    if let Some(DialogTitleAction::Close) = dialog_title_bar(ui, "About Alkali", false) {
        actions.push(AboutAction::Close);
    }
    let (clicked, ()) = tabbed_page(ui, &["General", "Computer", "Copyrights"], *tab, |ui| {
        ui.set_min_height(250.0);
        match *tab {
            0 => {
                ui.horizontal_top(|ui| {
                    // Alkali logo: original branding (assets/branding),
                    // drawn in code; light/dark variant follows theme.
                    let (rect, _) =
                        ui.allocate_exact_size(egui::vec2(72.0, 72.0), egui::Sense::hover());
                    super::gui_brand::draw_logo(&ui.painter_at(rect), rect, is_dark());
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new("Alkali").size(14.0).strong());
                        ui.label(format!("Version {}", info.version));
                        ui.label("Loop-based multitrack audio editor.");
                        ui.label("Pure Rust, clean-room implementation.");
                    });
                });
                ui.add_space(10.0);
                ui.label(
                    "Alkali is free software: you can redistribute it and/or modify \
                     it under the terms of the GNU General Public License, version 3. \
                     It is distributed in the hope that it will be useful, but \
                     WITHOUT ANY WARRANTY; without even the implied warranty of \
                     MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.",
                );
                ui.add_space(6.0);
                ui.hyperlink_to(
                    "GNU General Public License v3",
                    "https://www.gnu.org/licenses/gpl-3.0.html",
                );
            }
            1 => {
                egui::Grid::new("about-computer")
                    .num_columns(2)
                    .spacing([10.0, 4.0])
                    .show(ui, |ui| {
                        for (label, value) in info.computer.iter().take(100) {
                            ui.label(format!("{}:", combo_display(label)));
                            ui.add(egui::Label::new(combo_display(value)).truncate());
                            ui.end_row();
                        }
                    });
            }
            _ => {
                ui.label("Alkali is free software (GPL-3.0).");
                ui.add_space(4.0);
                ui.label("Third-party components (see NOTICE.md for the full list):");
                for line in [
                    "Phosphor icons via egui-phosphor (MIT)",
                    "Liberation Sans (SIL Open Font License 1.1)",
                    "egui / eframe, cpal, midir (MIT OR Apache-2.0)",
                    "symphonia (MPL-2.0), claxon (Apache-2.0)",
                    "rfd (MIT), rtrb (MIT OR Apache-2.0)",
                    "clack-host, vst3-host, fluidsynth-rs (MIT OR Apache-2.0)",
                ] {
                    ui.label(format!("- {line}"));
                }
            }
        }
    });
    if let Some(i) = clicked {
        *tab = i;
    }
    ui.add_space(4.0);
    ui.separator();
    let [ok] = bottom_right_buttons(ui, ["OK"]);
    if ok {
        actions.push(AboutAction::Ok);
    }
    if actions.is_empty() && esc_pressed_guarded(ui.ctx(), input_guard) {
        actions.push(AboutAction::Close);
    } else if actions.is_empty() && enter_pressed_guarded(ui.ctx(), input_guard) {
        actions.push(AboutAction::Ok);
    }
    actions
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caller_window_geometry_clamps_to_tiny_screen() {
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320.0, 240.0));
        // About / Project / Event List desired geometry at
        // 320x240: size and min fit the screen, position starts
        // on screen with the whole window visible.
        for (desired, min, pos) in [
            ([454.0, 400.0], [454.0, 400.0], [680.0, 220.0]),
            ([430.0, 470.0], [430.0, 470.0], [620.0, 180.0]),
            ([1060.0, 600.0], [760.0, 360.0], [300.0, 80.0]),
        ] {
            let (size, min, pos) = clamped_window_geometry(screen, desired, min, pos);
            assert!(size[0] <= 312.0 && size[1] <= 232.0, "{size:?}");
            assert!(
                min[0] <= size[0] && min[1] <= size[1],
                "{min:?} vs {size:?}"
            );
            assert!(
                pos[0] >= 4.0 && pos[0] + size[0] <= 316.0,
                "{pos:?} {size:?}"
            );
            assert!(
                pos[1] >= 4.0 && pos[1] + size[1] <= 236.0,
                "{pos:?} {size:?}"
            );
        }
        // Normal screen: geometry passes through unchanged.
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1000.0));
        let (size, min, pos) =
            clamped_window_geometry(screen, [454.0, 400.0], [454.0, 400.0], [680.0, 220.0]);
        assert_eq!(
            (size, min, pos),
            ([454.0, 400.0], [454.0, 400.0], [680.0, 220.0])
        );
        // Corrupt geometry cannot produce NaN/off-screen output.
        let (size, _, pos) = clamped_window_geometry(
            screen,
            [f32::NAN, -5.0],
            [f32::INFINITY, 0.0],
            [f32::NAN, 1e9],
        );
        assert!(size.iter().all(|v| v.is_finite() && *v >= 24.0));
        assert!(pos.iter().all(|v| v.is_finite()));
    }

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
            decoded_audio_limit_gb: 8,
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
        assert_eq!(fx.decoded_audio_limit_gb, 8);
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
        assert_eq!(d.decoded_audio_limit_gb, 2);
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

    #[test]
    fn prefs_dirty_tracking_ignores_tab_and_confirm() {
        let baseline = PrefsState::default();
        let mut state = baseline.clone();
        assert!(!state.is_dirty_vs(&baseline));
        state.tab = PrefsTab::Audio;
        state.confirm_default_all = true;
        assert!(
            !state.is_dirty_vs(&baseline),
            "tab/confirm are not settings"
        );
        state.autosave = !state.autosave;
        assert!(state.is_dirty_vs(&baseline));
        // Resetting to defaults (confirmed Default All) is dirty
        // against a changed baseline, clean against defaults, and
        // keeps the active tab.
        state.reset_to_defaults();
        assert_eq!(state.tab, PrefsTab::Audio);
        assert!(!state.confirm_default_all);
        assert!(!state.is_dirty_vs(&baseline));
        let mut changed = baseline.clone();
        changed.autosave = !changed.autosave;
        assert!(state.is_dirty_vs(&changed));
    }
    #[test]
    fn adversarial_prefs_corrupt_json_keeps_good_fields() {
        // One bad field must not discard the rest.
        let p = PrefsState::from_json(
            r#"{
                "autosave": false,
                "autosave_minutes": -5,
                "buffer_seconds": "loud",
                "sample_rate": 48000,
                "editing_apps": ["only-one"],
                "envelope_colors": [[1,2],[3,4,5],[6,7,8]],
                "disabled_instruments": ["Keep", 42, null, "Also"],
                "theme_mode": 7,
                "midi_input_channel": 99999999999999999999,
                "unknown_future_field": {"nested": true}
            }"#,
        )
        .unwrap();
        assert!(!p.autosave, "good bool kept");
        assert_eq!(p.autosave_minutes, 5, "negative u32 defaults");
        assert_eq!(p.buffer_seconds, PrefsState::default().buffer_seconds);
        assert_eq!(p.sample_rate, 48_000, "good number kept");
        assert_eq!(p.editing_apps, ["", "", ""], "wrong-length array defaults");
        assert_eq!(p.envelope_colors, ENVELOPE_DEFAULT_COLORS);
        assert_eq!(p.disabled_instruments, vec!["Also", "Keep"]);
        assert_eq!(p.theme_mode, "light");
        assert_eq!(p.midi_input_channel, -1);
        // Non-object JSON yields defaults, not an error that would
        // take the whole settings file down with it.
        for text in ["[]", "null", "42", "\"prefs\"", "true"] {
            assert_eq!(
                PrefsState::from_json(text).unwrap(),
                PrefsState::default(),
                "{text}"
            );
        }
        // Syntax errors still error; absurd size still errors.
        assert!(PrefsState::from_json("{not json").is_err());
        assert!(PrefsState::from_json(&" ".repeat(4_000_001)).is_err());
        // Extreme-but-valid numbers clamp in normalize.
        let p = PrefsState::from_json(
            r#"{"autosave_minutes": 4294967295, "buffer_seconds": 1e30,
                "tempo_min_bpm": -1e30, "preview_loop_repeats": 0}"#,
        )
        .unwrap();
        assert_eq!(p.autosave_minutes, 120);
        assert_eq!(p.buffer_seconds, 2.0);
        assert_eq!(p.tempo_min_bpm, 40.0);
        assert_eq!(p.preview_loop_repeats, 1);
    }

    #[test]
    fn adversarial_prefs_nonfinite_never_panics() {
        let mut p = PrefsState {
            buffer_seconds: f32::NAN,
            latency_offset_ms: f32::INFINITY,
            loop_min_seconds: f32::NAN,
            loop_max_seconds: f32::NEG_INFINITY,
            tempo_min_bpm: f32::NAN,
            tempo_max_bpm: f32::NAN,
            midi_input_channel: 256,
            sync_generate_frame_rate: "inf".to_string(),
            sync_trigger_frame_rate: "NaN".to_string(),
            ..PrefsState::default()
        };
        // Helpers are safe even before normalize.
        assert!(p.clamp_tempo(f32::NAN).is_finite());
        assert!(p.clamp_tempo(f32::INFINITY).is_finite());
        assert_eq!(p.classify_import(f32::NAN), ImportKind::OneShot);
        assert_eq!(p.classify_import(f32::INFINITY), ImportKind::Beatmapped);
        assert_eq!(p.grid_beats(f32::NAN), 1.0);
        let mut measures = p.clone();
        measures.grid = "Measures".to_string();
        assert_eq!(measures.grid_beats(f32::INFINITY), 4.0);
        assert!(p
            .preview_plan("loop", f64::NAN, f64::NAN, f64::NAN)
            .max_seconds
            .is_finite());
        assert!(p
            .preview_plan("beatmapped", 60.0, f64::INFINITY, f64::NAN)
            .max_seconds
            .is_finite());
        assert!(p.streaming_ring_frames() >= 1);
        let fx = p.effects();
        assert!(fx.buffer_seconds.is_finite());
        assert!(fx.tempo_min_bpm.is_finite() && fx.tempo_max_bpm.is_finite());
        assert_eq!(
            fx.midi_input_channel,
            Some(15),
            "256 clamps, never truncates to 0"
        );
        assert_eq!(fx.sync.generate_frame_rate, 25.0);
        assert_eq!(fx.sync.trigger_frame_rate, 25.0);
        p.normalize();
        assert!(p.buffer_seconds.is_finite());
        assert!(p.tempo_min_bpm <= p.tempo_max_bpm);
        // Inverted tempo range (dragged in the dialog) is safe.
        p.tempo_min_bpm = 300.0;
        p.tempo_max_bpm = 40.0;
        assert_eq!(p.clamp_tempo(120.0), 120.0);
        // Hand-edited theme spelling canonicalises.
        p.theme_mode = " Dark ".to_string();
        p.theme_light = false;
        p.normalize();
        assert_eq!(p.theme_mode, "dark");
        p.set_theme_mode(" AUTO ");
        assert_eq!(p.theme_mode, "auto");
    }

    #[test]
    fn adversarial_record_position_and_plan() {
        for bad in [
            "",
            " ",
            "inf",
            "-inf",
            "NaN",
            "1e999",
            "-5",
            "0.1.000",
            "1.0.000",
            "1.1.1000",
            "1.1.-1",
            "1.5.1.000",
            "999999999.1.000",
            "a.b.c",
            "1..1",
            "1.1.000.0",
            "12,5",
        ] {
            assert!(
                parse_position_beats(bad, 4.0).is_err(),
                "position {bad:?} must be rejected"
            );
        }
        assert_eq!(parse_position_beats("1.1.000", f64::NAN).unwrap(), 0.0);
        assert_eq!(parse_position_beats("2.1.000", f64::INFINITY).unwrap(), 4.0);
        // Formatting never panics, however absurd the input.
        for beats in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -1.0, 1e30, 0.0] {
            let text = format_position_beats(beats, 4.0);
            assert!(text.split('.').count() == 3, "{beats} -> {text}");
        }
        assert_eq!(format_position_beats(3.9999, 4.0), "2.1.000");
        assert_eq!(format_position_beats(6.5, f64::NAN), "2.3.500");

        let base = RecordState::default();
        for mutate in [
            (|s: &mut RecordState| s.position = "NaN".into()) as fn(&mut RecordState),
            |s: &mut RecordState| s.position = "inf".into(),
            |s: &mut RecordState| {
                s.punch_enabled = true;
                s.punch_in_beat = f64::NAN;
                s.punch_out_beat = 8.0;
            },
            |s: &mut RecordState| {
                s.punch_enabled = true;
                s.punch_in_beat = 0.0;
                s.punch_out_beat = f64::INFINITY;
            },
            |s: &mut RecordState| s.take_template = "..".into(),
            |s: &mut RecordState| s.take_template = ".".into(),
            |s: &mut RecordState| s.sample_rate = 0,
            |s: &mut RecordState| s.bit_depth = 8,
            |s: &mut RecordState| s.input_channel = "surround".into(),
            |s: &mut RecordState| s.take_number = 0,
            |s: &mut RecordState| s.count_in_bars = u32::MAX,
        ] {
            let mut state = base.clone();
            mutate(&mut state);
            assert!(state.plan(4.0, "Song").is_err(), "{state:?}");
        }
        // Template substitution is single-pass.
        assert_eq!(
            expand_take_template("{track} {n}", "{n}", "{track}", 3),
            "{n} 3"
        );
        assert_eq!(expand_take_template("{{n}}", "t", "p", 2), "{2}");
        assert_eq!(expand_take_template("{unknown}", "t", "p", 2), "{unknown}");
    }

    #[test]
    fn adversarial_render_filename_validation() {
        let mut r = RenderAsState::default();
        for bad in [
            "", "  ", ".", "..", "../evil", "a/b", "a\\b", "/abs", ".wav", "name.", "CON",
            "con.wav", "lpt1", "a:b", "a*b", "a?b", "a\"b", "a<b", "a>b", "a|b", "a\u{0}b",
        ] {
            r.filename = bad.to_string();
            assert!(!r.filename_valid(), "{bad:?} must be invalid");
            let out = r.file_name_with_extension();
            assert!(
                !out.contains(['/', '\\']) && !out.starts_with('.'),
                "{bad:?} -> {out:?} must stay a plain file name"
            );
        }
        for good in ["mix", "mix.wav", "My Song (final)", "take-2_v3", "console"] {
            r.filename = good.to_string();
            assert!(r.filename_valid(), "{good:?} must be valid");
        }
        r.filename = "../../etc/passwd".to_string();
        assert_eq!(r.file_name_with_extension(), "passwd.wav");
        r.filename = String::new();
        assert_eq!(r.file_name_with_extension(), "Untitled.wav");
        r.filename = "x".repeat(201);
        assert!(!r.filename_valid());
    }
}
