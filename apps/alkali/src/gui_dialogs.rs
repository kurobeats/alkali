//! Classic-styled modal/floating dialogs for the timeline GUI.
//!
//! Self-contained: depends only on `eframe::egui` (0.34). The parent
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
//! Styling is the classic light look regardless of the app theme:
//! dialog grey `#F0F0F0`, white input fields, square corners, 1px grey
//! borders. See [`dialog_frame`], [`field_frame`] and
//! [`classic_light_visuals`].

use eframe::egui;
use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui};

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

/// Frame for a whole dialog window: grey fill, square corners, thin
/// grey border, no shadow.
pub fn dialog_frame() -> Frame {
    Frame::new()
        .fill(DIALOG_GREY)
        .stroke(Stroke::new(1.0_f32, BORDER_GREY))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::same(8))
}

/// Frame for an inset white field / list area inside a dialog.
pub fn field_frame() -> Frame {
    Frame::new()
        .fill(FIELD_WHITE)
        .stroke(Stroke::new(1.0_f32, BORDER_GREY))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::same(4))
}

/// Frame for a labelled group box on the dialog grey.
pub fn group_frame() -> Frame {
    Frame::new()
        .fill(DIALOG_GREY)
        .stroke(Stroke::new(1.0_f32, BORDER_GREY))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::same(6))
}

/// The classic light [`egui::Visuals`] used inside every dialog here:
/// `#F0F0F0` panels, white fields, black text, square widgets.
pub fn classic_light_visuals() -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.panel_fill = DIALOG_GREY;
    v.window_fill = DIALOG_GREY;
    v.extreme_bg_color = FIELD_WHITE;
    v.faint_bg_color = Color32::from_rgb(232, 232, 232);
    v.code_bg_color = FIELD_WHITE;
    v.override_text_color = Some(TEXT_BLACK);
    v.weak_text_color = Some(Color32::from_gray(90));
    v.selection.bg_fill = SELECTION_BLUE;
    v.selection.stroke = Stroke::new(1.0_f32, TEXT_BLACK);
    v.window_stroke = Stroke::new(1.0_f32, BORDER_GREY);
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
        w.fg_stroke = Stroke::new(1.0_f32, TEXT_BLACK);
    }
    v.widgets.noninteractive.bg_fill = DIALOG_GREY;
    v.widgets.noninteractive.weak_bg_fill = DIALOG_GREY;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(192));
    v.widgets.inactive.bg_fill = DIALOG_GREY;
    v.widgets.inactive.weak_bg_fill = DIALOG_GREY;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, BORDER_GREY);
    v.widgets.hovered.bg_fill = FIELD_WHITE;
    v.widgets.hovered.weak_bg_fill = FIELD_WHITE;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(120));
    v.widgets.active.bg_fill = SELECTION_BLUE;
    v.widgets.active.weak_bg_fill = SELECTION_BLUE;
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, Color32::from_gray(90));
    v.widgets.open.bg_fill = FIELD_WHITE;
    v.widgets.open.weak_bg_fill = FIELD_WHITE;
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, BORDER_GREY);
    v
}

/// Apply the classic light styling (visuals + tight spacing) to a
/// dialog's `Ui`. Called at the top of every dialog body here; also
/// handy for caller-supplied sub-UIs such as the preferences keyboard
/// section.
pub fn style_dialog_ui(ui: &mut Ui) {
    let style = ui.style_mut();
    style.visuals = classic_light_visuals();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(6.0, 2.0);
    style.spacing.interact_size = egui::vec2(20.0, 18.0);
    style.spacing.combo_width = 180.0;
    style.spacing.slider_width = 160.0;
    style.spacing.slider_rail_height = 4.0;
    style.spacing.indent = 14.0;
}

/// A classic push-button, minimum 75x23 like the reference dialogs.
fn dialog_button(ui: &mut Ui, label: &str) -> egui::Response {
    ui.add(
        egui::Button::new(label)
            .corner_radius(CornerRadius::ZERO)
            .min_size(egui::vec2(75.0, 23.0)),
    )
}

/// White single-line text field of the given width.
fn text_field(ui: &mut Ui, text: &mut String, width: f32) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(text)
            .desired_width(width)
            .background_color(FIELD_WHITE),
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
    changed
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
        .frame(dialog_frame());
    if modal {
        window = window
            .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
            .movable(false);
    }
    window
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
    let mut close = false;
    dialog_window("Event Properties", open, 340.0, false).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal(|ui| {
            ui.strong(format!(
                "{}  (event {})",
                if state.track_name.is_empty() {
                    "(unnamed track)"
                } else {
                    state.track_name.as_str()
                },
                state.event_index + 1
            ));
        });
        ui.separator();
        egui::Grid::new("event-props-grid")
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
                    150.0,
                );
                ui.end_row();

                ui.label("Start (beats):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.start)
                            .range(0.0..=1_000_000.0)
                            .speed(0.25)
                            .fixed_decimals(3),
                    )
                    .changed();
                ui.end_row();

                ui.label("Length (beats):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.length)
                            .range(0.001..=1_000_000.0)
                            .speed(0.25)
                            .fixed_decimals(3),
                    )
                    .changed();
                ui.end_row();

                ui.label("Start offset (samples):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.source_start_samples)
                            .range(0..=i64::MAX)
                            .speed(16.0),
                    )
                    .changed();
                ui.end_row();

                ui.label("Pitch shift (semitones):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.pitch_semitones)
                            .range(-24.0..=24.0)
                            .speed(0.01)
                            .fixed_decimals(3),
                    )
                    .changed();
                ui.end_row();

                ui.label("Gain (dB):");
                changed |= ui
                    .add(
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
                        "None", "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                    ],
                    150.0,
                );
                ui.end_row();

                ui.label("Media tempo (BPM):");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.tempo_bpm)
                            .range(0.0..=400.0)
                            .speed(0.1)
                            .fixed_decimals(3),
                    )
                    .changed();
                ui.end_row();

                ui.label("Media beats:");
                changed |= ui
                    .add(
                        egui::DragValue::new(&mut state.beats)
                            .range(0.0..=1024.0)
                            .speed(0.25)
                            .fixed_decimals(2),
                    )
                    .changed();
                ui.end_row();
            });
        ui.add_space(4.0);
        changed |= ui
            .checkbox(&mut state.quick_fade, "Quick fade edges to prevent clicks")
            .changed();
        ui.separator();
        ui.horizontal(|ui| {
            if dialog_button(ui, "Close").clicked() {
                close = true;
            }
        });
    });
    if close {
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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
            PrefsTab::Instruments => "Instruments",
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
}

/// All preferences-dialog fields, grouped by tab. Defaults follow the
/// reference captures (autosave on, 0.35 s playback buffering, quick
/// fade 10 ms, tempo range 70-200 BPM, preview counts 1/5/4, ...).
#[derive(Clone, Debug, PartialEq)]
pub struct PrefsState {
    pub tab: PrefsTab,

    // General
    /// Enable autosave / crash-recovery snapshots.
    pub autosave: bool,
    pub autosave_minutes: u32,
    /// Classic light theme (true) vs dark theme.
    pub theme_light: bool,
    pub open_last_project: bool,
    pub show_splash: bool,
    pub draw_event_contents: bool,
    /// Create undo points for effect parameter changes.
    pub undo_for_fx_params: bool,
    /// Undo history depth; 0 = unlimited.
    pub undo_depth: u32,
    pub confirm_media_delete: bool,
    /// Close audio/MIDI ports while the app is not active.
    pub close_ports_when_inactive: bool,
    pub multimedia_keyboard: bool,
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
    pub audio_device_type: String,
    /// Default stereo/front playback device name.
    pub playback_device: String,
    pub rear_device: String,
    pub center_lfe_device: String,
    /// Playback buffering in seconds (reference slider).
    pub buffer_seconds: f32,
    /// Audio buffer size in frames.
    pub buffer_frames: u32,
    pub sample_rate: u32,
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

    // Instruments (plug-in search folders)
    pub plugin_path: String,
    pub plugin_path_alt1: String,
    pub plugin_path_alt2: String,
    pub plugin_scan_on_startup: bool,

    // Editing
    pub tempo_min_bpm: f32,
    pub tempo_max_bpm: f32,
    /// External editing application paths (3 slots).
    pub editing_apps: [String; 3],
    pub editing_app_names: [String; 3],
    /// Default kind for newly added tracks: "loop", "oneshot", ...
    pub default_track_kind: String,
    /// Default envelope fade curve: "smooth", "linear", "fast", ...
    pub default_fade_curve: String,

    // Sync
    /// "Off", "Generate timecode", "Generate clock" or
    /// "Trigger from timecode".
    pub sync_mode: String,
    pub sync_output_device: String,
    pub sync_input_device: String,
    /// Timecode frame rate label: "24", "25", "29.97" or "30".
    pub sync_frame_rate: String,

    // Other
    /// Envelope colour being edited: "Volume", "Pan" or "Bus send".
    pub envelope_color_target: String,
    pub envelope_color_custom: bool,
    pub envelope_rgb: [u8; 3],
    /// Enable multiple-selection preview in the media browser.
    pub browser_multi_preview: bool,
    pub preview_loop_repeats: u32,
    pub preview_oneshot_seconds: u32,
    pub preview_tempo_mapped_measures: u32,
}

impl Default for PrefsState {
    fn default() -> Self {
        Self {
            tab: PrefsTab::General,
            autosave: true,
            autosave_minutes: 5,
            theme_light: true,
            open_last_project: true,
            show_splash: true,
            draw_event_contents: true,
            undo_for_fx_params: true,
            undo_depth: 0,
            confirm_media_delete: true,
            close_ports_when_inactive: true,
            multimedia_keyboard: true,
            recent_projects: 6,
            temp_folder: String::new(),
            snap: true,
            snap_grid_only: false,
            grid: "Ruler Marks".to_string(),
            ripple_edits: false,
            lock_envelopes_to_events: false,

            audio_device_type: "System default".to_string(),
            playback_device: "(None)".to_string(),
            rear_device: "(None)".to_string(),
            center_lfe_device: "(None)".to_string(),
            buffer_seconds: 0.35,
            buffer_frames: 512,
            sample_rate: 44_100,
            auto_latency_offset: true,
            latency_offset_ms: 0.0,
            loop_min_seconds: 0.5,
            loop_max_seconds: 30.0,
            quick_fade_edges: true,
            quick_fade_ms: 10,

            midi_in: "(None)".to_string(),
            midi_out: "(None)".to_string(),
            midi_thru: false,
            generate_midi_clock: false,
            enable_realtime_midi: true,

            plugin_path: String::new(),
            plugin_path_alt1: String::new(),
            plugin_path_alt2: String::new(),
            plugin_scan_on_startup: false,

            tempo_min_bpm: 70.0,
            tempo_max_bpm: 200.0,
            editing_apps: [String::new(), String::new(), String::new()],
            editing_app_names: [String::new(), String::new(), String::new()],
            default_track_kind: "loop".to_string(),
            default_fade_curve: "smooth".to_string(),

            sync_mode: "Off".to_string(),
            sync_output_device: "(None)".to_string(),
            sync_input_device: "(None)".to_string(),
            sync_frame_rate: "25".to_string(),

            envelope_color_target: "Volume".to_string(),
            envelope_color_custom: false,
            envelope_rgb: [127, 127, 255],
            browser_multi_preview: true,
            preview_loop_repeats: 1,
            preview_oneshot_seconds: 5,
            preview_tempo_mapped_measures: 4,
        }
    }
}

impl PrefsState {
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

/// Show the tabbed Preferences dialog. `keyboard_ui` is rendered at
/// the bottom of the General tab (under a "Keyboard" heading) so the
/// caller can embed its existing key-binding editor without this
/// module knowing about bindings.
pub fn show_preferences(
    ctx: &egui::Context,
    state: &mut PrefsState,
    open: &mut bool,
    mut keyboard_ui: impl FnMut(&mut Ui),
) -> PrefsAction {
    if !*open {
        return PrefsAction::None;
    }
    let mut action = PrefsAction::None;
    let mut close = false;
    dialog_window("Preferences", open, 520.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal_wrapped(|ui| {
            for tab in PrefsTab::ALL {
                ui.selectable_value(&mut state.tab, tab, tab.label());
            }
        });
        ui.separator();
        group_frame().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .max_height(380.0)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.set_min_width(470.0);
                    match state.tab {
                        PrefsTab::General => prefs_general(ui, state, &mut keyboard_ui),
                        PrefsTab::Audio => prefs_audio(ui, state),
                        PrefsTab::Midi => prefs_midi(ui, state),
                        PrefsTab::Instruments => prefs_instruments(ui, state),
                        PrefsTab::Video => {
                            ui.label("Video preferences");
                            ui.add_space(4.0);
                            ui.weak(
                                "Video is out of scope for this application; \
                                 there are no video settings to configure.",
                            );
                        }
                        PrefsTab::Editing => prefs_editing(ui, state),
                        PrefsTab::Sync => prefs_sync(ui, state),
                        PrefsTab::Other => prefs_other(ui, state),
                    }
                });
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if dialog_button(ui, "OK").clicked() {
                action = PrefsAction::Applied;
                close = true;
            }
            if dialog_button(ui, "Cancel").clicked() {
                close = true;
            }
            if dialog_button(ui, "Apply").clicked() {
                action = PrefsAction::Applied;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if dialog_button(ui, "Default All").clicked() {
                    let tab = state.tab;
                    *state = PrefsState::default();
                    state.tab = tab;
                }
            });
        });
    });
    if close {
        *open = false;
    }
    action
}

fn prefs_general(ui: &mut Ui, s: &mut PrefsState, keyboard_ui: &mut impl FnMut(&mut Ui)) {
    ui.label("General preferences:");
    field_frame().show(ui, |ui| {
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
            &mut s.close_ports_when_inactive,
            "Close audio and MIDI ports when this is not the active application",
        );
        ui.checkbox(
            &mut s.multimedia_keyboard,
            "Enable multimedia keyboard support",
        );
        ui.checkbox(&mut s.theme_light, "Use classic light theme");
        ui.checkbox(&mut s.autosave, "Enable autosave (crash recovery)");
        ui.horizontal(|ui| {
            ui.label("Autosave every (minutes):");
            ui.add_enabled(
                s.autosave,
                egui::DragValue::new(&mut s.autosave_minutes).range(1..=120),
            );
        });
    });
    ui.add_space(4.0);
    egui::Grid::new("prefs-general-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Undo history depth (0 = unlimited):");
            ui.add(egui::DragValue::new(&mut s.undo_depth).range(0..=10_000));
            ui.end_row();
            ui.label("Recently used project list:");
            ui.add(egui::DragValue::new(&mut s.recent_projects).range(0..=32));
            ui.end_row();
            ui.label("Temporary files folder:");
            text_field(ui, &mut s.temp_folder, 280.0);
            ui.end_row();
            ui.label("Grid spacing:");
            combo_plain(ui, "prefs-grid", &mut s.grid, &GRID_SPACINGS, 200.0);
            ui.end_row();
        });
    ui.checkbox(&mut s.snap, "Enable snapping");
    ui.add_enabled_ui(s.snap, |ui| {
        ui.checkbox(&mut s.snap_grid_only, "Snap to grid only");
    });
    ui.checkbox(&mut s.ripple_edits, "Ripple edits");
    ui.checkbox(&mut s.lock_envelopes_to_events, "Lock envelopes to events");
    ui.separator();
    ui.strong("Keyboard");
    keyboard_ui(ui);
}

fn prefs_audio(ui: &mut Ui, s: &mut PrefsState) {
    egui::Grid::new("prefs-audio-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Audio device type:");
            text_field(ui, &mut s.audio_device_type, 240.0);
            ui.end_row();
            ui.label("Default stereo and front playback device:");
            text_field(ui, &mut s.playback_device, 240.0);
            ui.end_row();
            ui.label("Default rear playback device:");
            text_field(ui, &mut s.rear_device, 240.0);
            ui.end_row();
            ui.label("Default center and LFE playback device:");
            text_field(ui, &mut s.center_lfe_device, 240.0);
            ui.end_row();
            ui.label("Sample rate (Hz):");
            egui::ComboBox::from_id_salt("prefs-sample-rate")
                .selected_text(format!("{}", s.sample_rate))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for rate in [22_050u32, 44_100, 48_000, 88_200, 96_000, 192_000] {
                        ui.selectable_value(&mut s.sample_rate, rate, format!("{rate}"));
                    }
                });
            ui.end_row();
            ui.label("Buffer size (frames):");
            egui::ComboBox::from_id_salt("prefs-buffer-frames")
                .selected_text(format!("{}", s.buffer_frames))
                .width(120.0)
                .show_ui(ui, |ui| {
                    for frames in [64u32, 128, 256, 512, 1024, 2048, 4096] {
                        ui.selectable_value(&mut s.buffer_frames, frames, format!("{frames}"));
                    }
                });
            ui.end_row();
        });
    ui.horizontal(|ui| {
        ui.label("Playback buffering (seconds):");
        ui.add(egui::Slider::new(&mut s.buffer_seconds, 0.05..=2.0).fixed_decimals(2));
    });
    ui.checkbox(
        &mut s.auto_latency_offset,
        "Automatically detect and offset for hardware recording latency",
    );
    ui.horizontal(|ui| {
        ui.label("User recording latency offset (ms):");
        ui.add_enabled(
            !s.auto_latency_offset,
            egui::DragValue::new(&mut s.latency_offset_ms)
                .range(-1000.0..=1000.0)
                .speed(0.5)
                .fixed_decimals(1),
        );
    });
    ui.horizontal(|ui| {
        ui.label("Open files as loops if between (seconds):");
        ui.add(
            egui::DragValue::new(&mut s.loop_min_seconds)
                .range(0.0..=600.0)
                .speed(0.1)
                .fixed_decimals(1),
        );
        ui.label("and");
        ui.add(
            egui::DragValue::new(&mut s.loop_max_seconds)
                .range(0.0..=3600.0)
                .speed(0.5)
                .fixed_decimals(1),
        );
    });
    ui.checkbox(
        &mut s.quick_fade_edges,
        "Quick fade edit edges of audio events",
    );
    ui.horizontal(|ui| {
        ui.label("Quick fade time (ms):");
        ui.add_enabled(
            s.quick_fade_edges,
            egui::DragValue::new(&mut s.quick_fade_ms).range(0..=1000),
        );
    });
}

fn prefs_midi(ui: &mut Ui, s: &mut PrefsState) {
    ui.label("Make these devices available for MIDI track playback:");
    field_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong("Output port");
            ui.add_space(120.0);
            ui.strong("MIDI thru from");
        });
        ui.separator();
        text_field(ui, &mut s.midi_out, 320.0);
    });
    ui.add_space(6.0);
    ui.label("Make these devices available for MIDI input:");
    field_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong("Input port");
            ui.add_space(120.0);
            ui.strong("MIDI thru to");
        });
        ui.separator();
        text_field(ui, &mut s.midi_in, 320.0);
    });
    ui.add_space(4.0);
    ui.checkbox(&mut s.midi_thru, "Enable MIDI thru");
    ui.checkbox(
        &mut s.generate_midi_clock,
        "Generate MIDI clock on playback devices",
    );
    ui.checkbox(&mut s.enable_realtime_midi, "Enable real-time MIDI");
}

fn prefs_instruments(ui: &mut Ui, s: &mut PrefsState) {
    egui::Grid::new("prefs-instruments-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Default instrument search folder:");
            text_field(ui, &mut s.plugin_path, 280.0);
            ui.end_row();
            ui.label("Alternate search folder 1:");
            text_field(ui, &mut s.plugin_path_alt1, 280.0);
            ui.end_row();
            ui.label("Alternate search folder 2:");
            text_field(ui, &mut s.plugin_path_alt2, 280.0);
            ui.end_row();
        });
    ui.checkbox(
        &mut s.plugin_scan_on_startup,
        "Scan for instruments on startup",
    );
    ui.add_space(4.0);
    ui.label("Instruments available as soft synths:");
    field_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.strong("Name");
            ui.add_space(140.0);
            ui.strong("Vendor");
            ui.add_space(80.0);
            ui.strong("Location");
        });
        ui.separator();
        ui.weak("(populated by the caller's plug-in scan)");
    });
}

fn prefs_editing(ui: &mut Ui, s: &mut PrefsState) {
    ui.horizontal(|ui| {
        ui.label("Project tempo range (40 to 300 BPM):");
        ui.add(
            egui::DragValue::new(&mut s.tempo_min_bpm)
                .range(40.0..=300.0)
                .speed(1.0)
                .fixed_decimals(0),
        );
        ui.label("to");
        ui.add(
            egui::DragValue::new(&mut s.tempo_max_bpm)
                .range(40.0..=300.0)
                .speed(1.0)
                .fixed_decimals(0),
        );
    });
    for i in 0..3 {
        ui.add_space(4.0);
        ui.label(format!("Editing application {}:", i + 1));
        text_field(ui, &mut s.editing_apps[i], 360.0);
        ui.horizontal(|ui| {
            ui.add_space(60.0);
            ui.label("Name:");
            text_field(ui, &mut s.editing_app_names[i], 200.0);
            if dialog_button(ui, "Clear").clicked() {
                s.editing_apps[i].clear();
                s.editing_app_names[i].clear();
            }
        });
    }
    ui.separator();
    egui::Grid::new("prefs-editing-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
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
}

fn prefs_sync(ui: &mut Ui, s: &mut PrefsState) {
    ui.weak(
        "The timecode generate device can't be shared with MIDI playback \
         devices. If no devices are listed, check the MIDI page and \
         deselect the device you want to use for timecode generation.",
    );
    ui.add_space(4.0);
    egui::Grid::new("prefs-sync-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Sync mode:");
            combo_plain(
                ui,
                "prefs-sync-mode",
                &mut s.sync_mode,
                &[
                    "Off",
                    "Generate timecode",
                    "Generate clock",
                    "Trigger from timecode",
                ],
                220.0,
            );
            ui.end_row();
            ui.label("Generate: output device:");
            text_field(ui, &mut s.sync_output_device, 240.0);
            ui.end_row();
            ui.label("Trigger: input device:");
            text_field(ui, &mut s.sync_input_device, 240.0);
            ui.end_row();
            ui.label("Frame rate:");
            combo_plain(
                ui,
                "prefs-sync-frame-rate",
                &mut s.sync_frame_rate,
                &["24", "25", "29.97", "30"],
                120.0,
            );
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
            &["Volume", "Pan", "Bus send"],
            160.0,
        );
    });
    ui.radio_value(&mut s.envelope_color_custom, false, "Default");
    ui.radio_value(&mut s.envelope_color_custom, true, "Custom:");
    ui.add_enabled_ui(s.envelope_color_custom, |ui| {
        for (i, name) in ["Red:", "Green:", "Blue:"].iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(*name);
                ui.add(egui::Slider::new(&mut s.envelope_rgb[i], 0..=255));
            });
        }
    });
    // Colour swatch.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(90.0, 28.0), egui::Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::ZERO,
        Color32::from_rgb(s.envelope_rgb[0], s.envelope_rgb[1], s.envelope_rgb[2]),
    );
    ui.painter().rect_stroke(
        rect,
        CornerRadius::ZERO,
        Stroke::new(1.0_f32, BORDER_GREY),
        egui::StrokeKind::Inside,
    );
    ui.separator();
    ui.checkbox(
        &mut s.browser_multi_preview,
        "Enable multiple-selection preview in media browser",
    );
    egui::Grid::new("prefs-other-grid")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Number of times to repeat each loop:");
            ui.add(egui::DragValue::new(&mut s.preview_loop_repeats).range(1..=64));
            ui.end_row();
            ui.label("Seconds of each one-shot to play:");
            ui.add(egui::DragValue::new(&mut s.preview_oneshot_seconds).range(1..=600));
            ui.end_row();
            ui.label("Number of tempo-mapped measures to play:");
            ui.add(egui::DragValue::new(&mut s.preview_tempo_mapped_measures).range(1..=256));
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
    ("ogg", "Ogg Vorbis (*.ogg)"),
    ("aiff", "AIFF (*.aif)"),
    ("opus", "Opus (*.opus)"),
];

/// Default description text for a render format value.
pub fn render_format_description(format: &str) -> &'static str {
    match format {
        "flac" => "Render lossless FLAC audio.",
        "mp3" => "Render MP3 audio.",
        "ogg" => "Render Ogg Vorbis audio.",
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
        }
    }
}

impl RenderAsState {
    /// File extension for the chosen format (AIFF renders as `.aif`).
    pub fn extension(&self) -> &'static str {
        match self.format.as_str() {
            "flac" => "flac",
            "mp3" => "mp3",
            "ogg" => "ogg",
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
        if name
            .rsplit('.')
            .next()
            .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        {
            name.to_string()
        } else {
            format!("{name}.{ext}")
        }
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
    dialog_window("Render As", open, 460.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        egui::Grid::new("render-as-grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.label("File name:");
                text_field(ui, &mut state.filename, 300.0);
                ui.end_row();

                ui.label("Save as type:");
                if combo_str(
                    ui,
                    "render-format",
                    &mut state.format,
                    &RENDER_FORMATS,
                    300.0,
                ) {
                    state.description = render_format_description(&state.format).to_string();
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
                    300.0,
                );
                ui.end_row();

                ui.label("Description:");
                ui.add(
                    egui::TextEdit::multiline(&mut state.description)
                        .desired_width(300.0)
                        .desired_rows(3)
                        .background_color(FIELD_WHITE),
                );
                ui.end_row();
            });
        ui.add_space(4.0);
        ui.checkbox(&mut state.loop_only, "Render loop region only");
        ui.checkbox(&mut state.markers, "Save project markers with media file");
        ui.checkbox(
            &mut state.separate_tracks,
            "Save each track as a separate file",
        );
        ui.separator();
        ui.horizontal(|ui| {
            let can_save = !state.filename.trim().is_empty();
            if ui
                .add_enabled(
                    can_save,
                    egui::Button::new("Save")
                        .corner_radius(CornerRadius::ZERO)
                        .min_size(egui::vec2(75.0, 23.0)),
                )
                .clicked()
            {
                action = Some(RenderAction::Save);
            }
            if dialog_button(ui, "Cancel").clicked() {
                action = Some(RenderAction::Cancel);
            }
            if can_save {
                ui.weak(state.file_name_with_extension());
            }
        });
    });
    if action.is_some() {
        *open = false;
    }
    action
}

// ---------------------------------------------------------------------
// Record
// ---------------------------------------------------------------------

/// State for the Record dialog. There is deliberately no count-in
/// option: recording starts immediately from the project start or the
/// given position.
#[derive(Clone, Debug, PartialEq)]
pub struct RecordState {
    /// Record type: false = Audio, true = MIDI.
    pub midi: bool,
    pub filename: String,
    pub folder: String,
    /// Record from start of project (true) or from `position`.
    pub from_start: bool,
    /// Start position as a measure.beat.tick string, e.g. "5.1.000".
    pub position: String,
    /// Make the new track follow project tempo (tempo-mapped track).
    pub beatmapped: bool,
    pub monitor: bool,
    /// Record device name; "(None)" when unselected.
    pub device: String,
    pub sample_rate: u32,
    pub bit_depth: u32,
    /// Free-space readout for `folder`, filled in by the caller.
    pub free_space: String,
    /// Elapsed recording time readout, filled in by the caller.
    pub time_recorded: String,
    /// Input level 0.0..=1.0 for the L/R meter, filled in by the caller.
    pub level: f32,
}

impl Default for RecordState {
    fn default() -> Self {
        Self {
            midi: false,
            filename: "Record Take 1".to_string(),
            folder: String::new(),
            from_start: false,
            position: "1.1.000".to_string(),
            beatmapped: true,
            monitor: true,
            device: "(None)".to_string(),
            sample_rate: 44_100,
            bit_depth: 16,
            free_space: String::new(),
            time_recorded: "00:00:00".to_string(),
            level: 0.0,
        }
    }
}

/// What the user did in the Record dialog this frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RecordAction {
    Start,
    Cancel,
}

/// Show the Record dialog. Returns `Some(action)` on the frame the
/// user presses Start or Cancel (both close the dialog), else `None`.
pub fn show_record(
    ctx: &egui::Context,
    state: &mut RecordState,
    open: &mut bool,
) -> Option<RecordAction> {
    if !*open {
        return None;
    }
    let mut action = None;
    dialog_window("Record", open, 500.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        ui.horizontal_top(|ui| {
            // L/R level meter, classic green-on-dark bars.
            ui.vertical(|ui| {
                ui.label("-Inf.");
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(26.0, 150.0), egui::Sense::hover());
                let painter = ui.painter();
                for i in 0..2 {
                    let x = rect.left() + i as f32 * 14.0;
                    let bar = egui::Rect::from_min_size(
                        egui::pos2(x, rect.top()),
                        egui::vec2(10.0, rect.height()),
                    );
                    painter.rect_filled(bar, CornerRadius::ZERO, Color32::from_gray(60));
                    let level = state.level.clamp(0.0, 1.0);
                    let filled = egui::Rect::from_min_size(
                        egui::pos2(x, rect.bottom() - rect.height() * level),
                        egui::vec2(10.0, rect.height() * level),
                    );
                    painter.rect_filled(filled, CornerRadius::ZERO, Color32::from_rgb(0, 200, 85));
                    painter.rect_stroke(
                        bar,
                        CornerRadius::ZERO,
                        Stroke::new(1.0_f32, BORDER_GREY),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.label("-57");
            });
            ui.add_space(6.0);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label("Record type:");
                    ui.radio_value(&mut state.midi, false, "Audio");
                    ui.radio_value(&mut state.midi, true, "MIDI");
                });
                egui::Grid::new("record-grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("File name:");
                        text_field(ui, &mut state.filename, 280.0);
                        ui.end_row();
                        ui.label("Record folder:");
                        text_field(ui, &mut state.folder, 280.0);
                        ui.end_row();
                        ui.label("Free space:");
                        ui.label(if state.free_space.is_empty() {
                            "—"
                        } else {
                            state.free_space.as_str()
                        });
                        ui.end_row();
                        ui.label("Time recorded:");
                        ui.monospace(state.time_recorded.as_str());
                        ui.end_row();
                    });
                ui.separator();
                ui.label("Record from:");
                ui.radio_value(&mut state.from_start, true, "Start of project");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut state.from_start, false, "Position:");
                    ui.add_enabled(
                        !state.from_start,
                        egui::TextEdit::singleline(&mut state.position)
                            .desired_width(90.0)
                            .background_color(FIELD_WHITE),
                    );
                });
                ui.checkbox(
                    &mut state.beatmapped,
                    "Make new track follow project tempo (tempo-mapped track)",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("Record device:");
                    text_field(ui, &mut state.device, 240.0);
                });
                ui.horizontal(|ui| {
                    ui.checkbox(&mut state.monitor, "Monitor");
                    ui.label("Attributes:");
                    ui.label(format!("{} Hz, {} Bit", state.sample_rate, state.bit_depth));
                });
            });
        });
        ui.separator();
        ui.horizontal(|ui| {
            if dialog_button(ui, "Start").clicked() {
                action = Some(RecordAction::Start);
            }
            if dialog_button(ui, "Cancel").clicked() {
                action = Some(RecordAction::Cancel);
            }
        });
    });
    if action.is_some() {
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
    dialog_window("Tempo/Key/Time Signature Change", open, 360.0, true).show(ctx, |ui| {
        style_dialog_ui(ui);
        egui::Grid::new("tempo-key-grid")
            .num_columns(2)
            .spacing([8.0, 6.0])
            .show(ui, |ui| {
                ui.checkbox(&mut state.change_key, "Key change:");
                ui.add_enabled_ui(state.change_key, |ui| {
                    egui::ComboBox::from_id_salt("tempo-key-root")
                        .selected_text(key_name(state.key_root))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for root in 0..12 {
                                ui.selectable_value(
                                    &mut state.key_root,
                                    root,
                                    KEY_NAMES[root as usize],
                                );
                            }
                        });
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

                ui.label("Beats per measure:");
                ui.add_enabled(
                    state.change_sig,
                    egui::DragValue::new(&mut state.num).range(1..=32),
                );
                ui.end_row();

                ui.label("Beat value:");
                ui.add_enabled_ui(state.change_sig, |ui| {
                    egui::ComboBox::from_id_salt("tempo-key-den")
                        .selected_text(format!("{}", state.den))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for den in [1, 2, 4, 8, 16, 32] {
                                ui.selectable_value(&mut state.den, den, format!("{den}"));
                            }
                        });
                });
                ui.end_row();
            });
        ui.separator();
        ui.horizontal(|ui| {
            if dialog_button(ui, "OK").clicked() {
                confirmed = true;
                close = true;
            }
            if dialog_button(ui, "Cancel").clicked() {
                close = true;
            }
        });
    });
    if close {
        *open = false;
    }
    confirmed.then_some(())
}
