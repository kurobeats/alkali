//! Explorer extras: right-drag drop-type choice menu and
//! delete/rename with confirmation, backed by real filesystem ops.
//!
//! Self-contained (classic light styling duplicated in miniature
//! from `gui_dialogs` so this module has no sibling dependency).
//! The coordinator registers it next to the other GUI modules, e.g.
//!
//! ```ignore
//! #[path = "gui_explorer_full.rs"]
//! #[allow(dead_code)]
//! mod gui_explorer_full;
//! ```
//!
//! and owns one of each state struct. Typical wiring:
//!
//! ```ignore
//! // On right-drag release over a track:
//! self.drop_choice.open_at(pointer_pos, dragged_path.clone());
//! // Every frame:
//! if let Some(kind) = gui_explorer_full::show_drop_choice(ctx, &mut self.drop_choice) {
//!     self.add_media_as(&self.drop_choice.path.clone(), kind.kind_str());
//! }
//! // Explorer context menu Delete/Rename:
//! if let Some(action) = gui_explorer_full::request_delete(
//!     &path, prefs.confirm_media_delete, in_use, &mut self.delete_confirm) {
//!     self.status = format!("{action:?}"); // deleted immediately, no confirm
//! }
//! if let Some(action) = gui_explorer_full::show_delete_confirm(ctx, &mut self.delete_confirm) {
//!     // ExplorerAction::Deleted / DeleteFailed / Cancelled
//! }
//! self.rename_state.open_for(path);
//! if let Some(action) = gui_explorer_full::show_rename(ctx, &mut self.rename_state) {
//!     // ExplorerAction::Renamed { from, to } / Cancelled
//! }
//! ```

use std::path::{Path, PathBuf};

use eframe::egui;
use egui::{Color32, CornerRadius, Frame, Margin, Stroke, Ui};
use egui_phosphor::regular as ph;

use super::gui_theme::{is_dark, palette, remap};

/// Error/warning red, brightened on the dark face.
fn error_red() -> Color32 {
    if is_dark() {
        Color32::from_rgb(255, 110, 110)
    } else {
        Color32::from_rgb(180, 30, 30)
    }
}

fn dialog_frame() -> Frame {
    Frame::new()
        .fill(palette().face)
        .stroke(Stroke::new(1.0_f32, remap(Color32::from_gray(160))))
        .corner_radius(CornerRadius::ZERO)
        .inner_margin(Margin::same(8))
}

fn style_ui(ui: &mut Ui) {
    let pal = palette();
    let style = ui.style_mut();
    let mut v = if pal.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    v.panel_fill = pal.face;
    v.window_fill = pal.face;
    v.extreme_bg_color = pal.field_bg;
    v.override_text_color = Some(pal.text);
    v.selection.bg_fill = pal.selection_soft;
    v.selection.stroke = Stroke::new(1.0_f32, pal.text);
    v.window_stroke = Stroke::new(1.0_f32, remap(Color32::from_gray(160)));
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
        w.fg_stroke = Stroke::new(1.0_f32, pal.text);
    }
    v.widgets.noninteractive.bg_fill = pal.face;
    v.widgets.noninteractive.weak_bg_fill = pal.face;
    v.widgets.inactive.bg_fill = pal.face;
    v.widgets.inactive.weak_bg_fill = pal.face;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, remap(Color32::from_gray(160)));
    v.widgets.hovered.bg_fill = pal.hover;
    v.widgets.hovered.weak_bg_fill = pal.hover;
    v.widgets.active.bg_fill = pal.selection_soft;
    v.widgets.active.weak_bg_fill = pal.selection_soft;
    super::gui_theme::apply_pressed_visuals(&mut v);
    style.visuals = v;
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(6.0, 2.0);
    style.spacing.interact_size = egui::vec2(20.0, 18.0);
}

fn dialog_button(ui: &mut Ui, label: &str) -> egui::Response {
    // Same indented push-button as the other dialogs.
    super::gui_dialogs::dialog_button(ui, label)
}

// ---------------------------------------------------------------------
// Right-drag drop-type choice
// ---------------------------------------------------------------------

/// Track type chosen from the right-drag drop menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropType {
    Loop,
    OneShot,
    Beatmapped,
    Midi,
}

impl DropType {
    pub const ALL: [DropType; 4] = [
        DropType::Loop,
        DropType::OneShot,
        DropType::Beatmapped,
        DropType::Midi,
    ];

    pub fn label(self) -> &'static str {
        match self {
            DropType::Loop => "Loop",
            DropType::OneShot => "One-shot",
            DropType::Beatmapped => "Beatmapped",
            DropType::Midi => "MIDI",
        }
    }

    /// Track-kind string used by the timeline (`"loop"`, ...).
    pub fn kind_str(self) -> &'static str {
        match self {
            DropType::Loop => "loop",
            DropType::OneShot => "oneshot",
            DropType::Beatmapped => "beatmapped",
            DropType::Midi => "midi",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            DropType::Loop => ph::REPEAT,
            DropType::OneShot => ph::PLAY,
            DropType::Beatmapped => ph::METRONOME,
            DropType::Midi => ph::PIANO_KEYS,
        }
    }

    /// Menu accelerator key (L / O / B / M).
    pub fn key(self) -> egui::Key {
        match self {
            DropType::Loop => egui::Key::L,
            DropType::OneShot => egui::Key::O,
            DropType::Beatmapped => egui::Key::B,
            DropType::Midi => egui::Key::M,
        }
    }

    /// Best-guess type from a file name: MIDI files drop as MIDI,
    /// everything else as a loop. Used to preselect/highlight.
    pub fn guess_for_path(path: &Path) -> DropType {
        let lower = path.to_string_lossy().to_lowercase();
        if lower.ends_with(".mid") || lower.ends_with(".midi") {
            DropType::Midi
        } else {
            DropType::Loop
        }
    }
}

/// State for the right-drag drop-type menu.
#[derive(Clone, Debug, Default)]
pub struct DropChoiceState {
    pub open: bool,
    /// Screen position the menu opens at (the drop point).
    pub pos: egui::Pos2,
    /// File being dropped.
    pub path: PathBuf,
    /// Highlighted entry (keyboard navigation / guess).
    pub highlighted: Option<DropType>,
}

impl DropChoiceState {
    /// Open the menu at `pos` for `path` (call on right-drag
    /// release, after the pointer press that started the drag, so
    /// the click-outside-to-cancel logic does not fire immediately).
    pub fn open_at(&mut self, pos: egui::Pos2, path: PathBuf) {
        self.highlighted = Some(DropType::guess_for_path(&path));
        // A NaN/infinite drop point (drag released outside the
        // window on some platforms) must not poison the Area rect.
        self.pos = egui::pos2(
            if pos.x.is_finite() { pos.x } else { 0.0 },
            if pos.y.is_finite() { pos.y } else { 0.0 },
        );
        self.path = path;
        self.open = true;
    }

    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Show the drop-type menu. Returns `Some(kind)` on the frame the
/// user picks an entry (click or L/O/B/M key); Escape or a click
/// outside cancels. Either way the menu closes. Arrow keys move
/// the highlight, Enter picks it.
pub fn show_drop_choice(ctx: &egui::Context, state: &mut DropChoiceState) -> Option<DropType> {
    if !state.open {
        return None;
    }
    let mut chosen: Option<DropType> = None;
    let mut cancel = false;

    // Keyboard: accelerators, arrows, Enter, Escape.
    ctx.input(|i| {
        if i.key_pressed(egui::Key::Escape) {
            cancel = true;
        }
        for kind in DropType::ALL {
            if i.key_pressed(kind.key()) {
                chosen = Some(kind);
            }
        }
        let current = state
            .highlighted
            .and_then(|h| DropType::ALL.iter().position(|k| *k == h))
            .unwrap_or(0);
        if i.key_pressed(egui::Key::ArrowDown) {
            state.highlighted = Some(DropType::ALL[(current + 1) % DropType::ALL.len()]);
        }
        if i.key_pressed(egui::Key::ArrowUp) {
            state.highlighted =
                Some(DropType::ALL[(current + DropType::ALL.len() - 1) % DropType::ALL.len()]);
        }
        if i.key_pressed(egui::Key::Enter) {
            chosen = state.highlighted;
        }
    });

    let is_midi_file = {
        let lower = state.path.to_string_lossy().to_lowercase();
        lower.ends_with(".mid") || lower.ends_with(".midi")
    };
    let valid = |kind: DropType| {
        if is_midi_file {
            kind == DropType::Midi
        } else {
            kind != DropType::Midi
        }
    };
    if chosen.is_some_and(|k| !valid(k)) {
        chosen = None;
    }
    let screen = ctx.content_rect();
    let pos = egui::pos2(
        state.pos.x.min(screen.right() - 226.0).max(screen.left()),
        state.pos.y.min(screen.bottom() - 150.0).max(screen.top()),
    );
    let response = egui::Area::new(egui::Id::new("explorer-drop-choice"))
        .fixed_pos(pos)
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            style_ui(ui);
            dialog_frame().show(ui, |ui| {
                ui.set_width(210.0);
                let name = state
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| state.path.to_string_lossy().into_owned());
                ui.weak(format!("Add as track type: {name}"));
                ui.separator();
                for kind in DropType::ALL {
                    let selected = state.highlighted == Some(kind);
                    let label = format!("{}  {} ({})", kind.icon(), kind.label(), accel(kind));
                    let button = egui::Button::new(label)
                        .corner_radius(CornerRadius::ZERO)
                        .fill(if selected {
                            palette().selection_soft
                        } else {
                            palette().face
                        })
                        .min_size(egui::vec2(198.0, 22.0));
                    let resp = ui.add_enabled(valid(kind), button);
                    if resp.hovered() {
                        state.highlighted = Some(kind);
                    }
                    if resp.clicked() {
                        chosen = Some(kind);
                    }
                }
            });
        });

    // Click outside cancels (the opening right-drag release is not
    // a press, so it cannot trigger this).
    if chosen.is_none() && ctx.input(|i| i.pointer.any_pressed()) {
        if let Some(p) = ctx.input(|i| i.pointer.latest_pos()) {
            if !response.response.rect.contains(p) {
                cancel = true;
            }
        }
    }

    if chosen.is_some() || cancel {
        state.open = false;
    }
    chosen
}

fn accel(kind: DropType) -> &'static str {
    match kind {
        DropType::Loop => "L",
        DropType::OneShot => "O",
        DropType::Beatmapped => "B",
        DropType::Midi => "M",
    }
}

// ---------------------------------------------------------------------
// Filesystem ops
// ---------------------------------------------------------------------

/// Why an Explorer file operation failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExplorerError {
    NotFound(PathBuf),
    AlreadyExists(PathBuf),
    InvalidName(String),
    IsDirectory(PathBuf),
    Io(String),
}

impl std::fmt::Display for ExplorerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ExplorerError::NotFound(p) => write!(f, "{} does not exist", p.display()),
            ExplorerError::AlreadyExists(p) => {
                write!(f, "{} already exists", p.display())
            }
            ExplorerError::InvalidName(name) => write!(f, "invalid file name {name:?}"),
            ExplorerError::IsDirectory(p) => {
                write!(
                    f,
                    "{} is a folder; only files can be deleted here",
                    p.display()
                )
            }
            ExplorerError::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ExplorerError {}

/// Validate a new file name (a single path component, no separators).
pub fn validate_file_name(name: &str) -> Result<String, ExplorerError> {
    let name = name.trim();
    // Single component, no separators/NUL, within the common
    // 255-byte component limit, and not a Windows reserved device
    // name / trailing dot-or-space form (renaming to those either
    // fails obscurely or silently lands on a different name).
    let stem = name.split('.').next().unwrap_or(name).to_ascii_uppercase();
    let reserved = matches!(
        stem.as_str(),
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
    );
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 255
        || name.ends_with(['.', ' '])
        || reserved
        || name.contains(['/', '\\', '\0'])
        || name.chars().any(|c| c.is_control())
    {
        return Err(ExplorerError::InvalidName(name.to_string()));
    }
    Ok(name.to_string())
}

/// Rename `path` to `new_name` in the same folder. Renaming to the
/// current name is a no-op success; renaming onto an existing file
/// is an error (never overwrites).
pub fn rename_file(path: &Path, new_name: &str) -> Result<PathBuf, ExplorerError> {
    let new_name = validate_file_name(new_name)?;
    if std::fs::symlink_metadata(path).is_err() {
        return Err(ExplorerError::NotFound(path.to_path_buf()));
    }
    let dest = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(&new_name),
        _ => PathBuf::from(&new_name),
    };
    if dest == path {
        return Ok(dest);
    }
    if std::fs::symlink_metadata(&dest).is_ok() {
        return Err(ExplorerError::AlreadyExists(dest));
    }
    std::fs::rename(path, &dest).map_err(|e| ExplorerError::Io(e.to_string()))?;
    Ok(dest)
}

/// Delete a single file (or symlink). Folders are refused so an
/// Explorer Delete can never wipe a directory tree.
pub fn delete_file(path: &Path) -> Result<(), ExplorerError> {
    let meta =
        std::fs::symlink_metadata(path).map_err(|_| ExplorerError::NotFound(path.to_path_buf()))?;
    if meta.is_dir() {
        return Err(ExplorerError::IsDirectory(path.to_path_buf()));
    }
    std::fs::remove_file(path).map_err(|e| ExplorerError::Io(e.to_string()))
}

/// Outcome of a delete/rename request, for the caller's status line
/// and Explorer refresh.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExplorerAction {
    Deleted(PathBuf),
    DeleteFailed {
        path: PathBuf,
        error: String,
    },
    Renamed {
        from: PathBuf,
        to: PathBuf,
    },
    /// Reserved for non-dialog rename paths; the rename dialog
    /// itself stays open and shows the error inline.
    #[allow(dead_code)]
    RenameFailed {
        path: PathBuf,
        error: String,
    },
    Cancelled,
}

// ---------------------------------------------------------------------
// Delete confirmation
// ---------------------------------------------------------------------

/// State for the delete-confirmation dialog.
#[derive(Clone, Debug, Default)]
pub struct DeleteConfirmState {
    pub open: bool,
    pub path: PathBuf,
    /// The file is used by the current project (stronger warning).
    pub in_use: bool,
}

impl DeleteConfirmState {
    pub fn open_for(&mut self, path: PathBuf, in_use: bool) {
        self.path = path;
        self.in_use = in_use;
        self.open = true;
    }
}

/// Request a delete honouring the confirm preference: with
/// `confirm == false` the file is deleted immediately and the
/// outcome returned; with `confirm == true` the dialog state is
/// opened and `None` returned (poll [`show_delete_confirm`]).
pub fn request_delete(
    path: &Path,
    confirm: bool,
    in_use: bool,
    state: &mut DeleteConfirmState,
) -> Option<ExplorerAction> {
    if confirm {
        state.open_for(path.to_path_buf(), in_use);
        None
    } else {
        Some(match delete_file(path) {
            Ok(()) => ExplorerAction::Deleted(path.to_path_buf()),
            Err(e) => ExplorerAction::DeleteFailed {
                path: path.to_path_buf(),
                error: e.to_string(),
            },
        })
    }
}

/// Show the delete-confirmation dialog. Confirming performs the
/// delete and returns the outcome; Cancel/Escape returns
/// [`ExplorerAction::Cancelled`]. Returns `None` while undecided.
pub fn show_delete_confirm(
    ctx: &egui::Context,
    state: &mut DeleteConfirmState,
) -> Option<ExplorerAction> {
    if !state.open {
        return None;
    }
    let mut action: Option<ExplorerAction> = None;
    let mut open = true;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.open = false;
        return Some(ExplorerAction::Cancelled);
    }
    super::gui_dialogs::DialogWindow::new("Confirm File Delete")
        .open(&mut open)
        .resizable(false)
        .modal(true)
        .default_width(400.0)
        .help(false)
        .show(ctx, |ui| {
            style_ui(ui);
            ui.set_min_width(380.0);
            ui.horizontal(|ui| {
                ui.label(ph::WARNING);
                ui.strong("Delete this file?");
            });
            ui.add_space(4.0);
            ui.label(state.path.to_string_lossy().as_ref());
            if state.in_use {
                ui.colored_label(
                    error_red(),
                    "This file is used by the current project. Tracks using it \
                     will lose their media.",
                );
            }
            ui.weak("This permanently deletes the file from disk.");
            ui.separator();
            ui.horizontal(|ui| {
                // Cancel first: it is the safe default / first tab stop.
                let cancel_resp = dialog_button(ui, "Cancel");
                if !ui.ctx().egui_wants_keyboard_input() {
                    // keep focus handling simple: Enter = Cancel
                    if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        action = Some(ExplorerAction::Cancelled);
                    }
                }
                if cancel_resp.clicked() {
                    action = Some(ExplorerAction::Cancelled);
                }
                if dialog_button(ui, &format!("{} Delete", ph::TRASH)).clicked() {
                    action = Some(match delete_file(&state.path) {
                        Ok(()) => ExplorerAction::Deleted(state.path.clone()),
                        Err(e) => ExplorerAction::DeleteFailed {
                            path: state.path.clone(),
                            error: e.to_string(),
                        },
                    });
                }
            });
        });
    if !open && action.is_none() {
        action = Some(ExplorerAction::Cancelled);
    }
    if action.is_some() {
        state.open = false;
    }
    action
}

// ---------------------------------------------------------------------
// Rename
// ---------------------------------------------------------------------

/// State for the rename dialog.
#[derive(Clone, Debug, Default)]
pub struct RenameState {
    pub open: bool,
    pub path: PathBuf,
    /// Edited file name (prefilled with the current name).
    pub new_name: String,
    /// Last validation/filesystem error, shown inline.
    pub error: Option<String>,
    focus_pending: bool,
}

impl RenameState {
    pub fn open_for(&mut self, path: PathBuf) {
        self.new_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        self.path = path;
        self.error = None;
        self.focus_pending = true;
        self.open = true;
    }
}

/// Show the rename dialog. Enter or Rename validates and performs
/// the rename: on success returns [`ExplorerAction::Renamed`] and
/// closes; on failure the dialog stays open with the error shown.
/// Cancel/Escape returns [`ExplorerAction::Cancelled`].
pub fn show_rename(ctx: &egui::Context, state: &mut RenameState) -> Option<ExplorerAction> {
    if !state.open {
        return None;
    }
    let mut action: Option<ExplorerAction> = None;
    let mut open = true;
    let mut confirm = false;
    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.open = false;
        return Some(ExplorerAction::Cancelled);
    }
    super::gui_dialogs::DialogWindow::new("Rename")
        .open(&mut open)
        .resizable(false)
        .modal(true)
        .default_width(400.0)
        .help(false)
        .show(ctx, |ui| {
            style_ui(ui);
            ui.set_min_width(380.0);
            ui.label(format!("{} Rename file:", ph::PENCIL_SIMPLE));
            ui.weak(state.path.to_string_lossy().as_ref());
            let edit = ui.add(
                egui::TextEdit::singleline(&mut state.new_name)
                    .desired_width(380.0)
                    .background_color(palette().field_bg),
            );
            if state.focus_pending {
                edit.request_focus();
                state.focus_pending = false;
            }
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                confirm = true;
            }
            if let Some(error) = &state.error {
                ui.colored_label(error_red(), error);
            }
            ui.separator();
            ui.horizontal(|ui| {
                let valid = validate_file_name(&state.new_name).is_ok();
                if ui
                    .add_enabled(
                        valid,
                        egui::Button::new("Rename")
                            .corner_radius(CornerRadius::ZERO)
                            .min_size(egui::vec2(75.0, 23.0)),
                    )
                    .clicked()
                {
                    confirm = true;
                }
                if dialog_button(ui, "Cancel").clicked() {
                    action = Some(ExplorerAction::Cancelled);
                }
            });
        });
    if confirm {
        match rename_file(&state.path, &state.new_name) {
            Ok(to) => {
                action = Some(ExplorerAction::Renamed {
                    from: state.path.clone(),
                    to,
                });
            }
            Err(e) => {
                // Stay open so the user can fix the name.
                state.error = Some(e.to_string());
                state.focus_pending = true;
            }
        }
    }
    if !open && action.is_none() {
        action = Some(ExplorerAction::Cancelled);
    }
    if action.is_some() {
        state.open = false;
    }
    action
}

// ---------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "alkali-explorer-test-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn drop_type_mapping_and_guess() {
        assert_eq!(DropType::Loop.kind_str(), "loop");
        assert_eq!(DropType::OneShot.kind_str(), "oneshot");
        assert_eq!(DropType::Beatmapped.kind_str(), "beatmapped");
        assert_eq!(DropType::Midi.kind_str(), "midi");
        assert_eq!(
            DropType::guess_for_path(Path::new("/x/song.MID")),
            DropType::Midi
        );
        assert_eq!(
            DropType::guess_for_path(Path::new("/x/loop.wav")),
            DropType::Loop
        );
        let mut state = DropChoiceState::default();
        state.open_at(egui::pos2(10.0, 20.0), PathBuf::from("/x/loop.wav"));
        assert!(state.open);
        assert_eq!(state.highlighted, Some(DropType::Loop));
        state.close();
        assert!(!state.open);
    }

    #[test]
    fn rename_file_ops() {
        let dir = temp_dir("rename");
        let from = dir.join("old name.wav");
        std::fs::write(&from, b"data").unwrap();

        let to = rename_file(&from, "new name.wav").unwrap();
        assert_eq!(to, dir.join("new name.wav"));
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"data");

        // Same name is a no-op success.
        assert_eq!(rename_file(&to, "new name.wav").unwrap(), to);

        // Never overwrites an existing file.
        let other = dir.join("other.wav");
        std::fs::write(&other, b"other").unwrap();
        assert_eq!(
            rename_file(&to, "other.wav"),
            Err(ExplorerError::AlreadyExists(other.clone()))
        );
        assert!(to.exists() && other.exists());

        // Invalid names and missing sources are errors, not panics.
        assert!(matches!(
            rename_file(&to, "sub/dir.wav"),
            Err(ExplorerError::InvalidName(_))
        ));
        assert!(matches!(
            rename_file(&to, "  "),
            Err(ExplorerError::InvalidName(_))
        ));
        assert!(matches!(
            rename_file(&dir.join("missing.wav"), "x.wav"),
            Err(ExplorerError::NotFound(_))
        ));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn delete_file_ops() {
        let dir = temp_dir("delete");
        let file = dir.join("take.wav");
        std::fs::write(&file, b"data").unwrap();
        delete_file(&file).unwrap();
        assert!(!file.exists());
        assert!(matches!(
            delete_file(&file),
            Err(ExplorerError::NotFound(_))
        ));

        // Folders are refused, contents untouched.
        let sub = dir.join("folder");
        std::fs::create_dir(&sub).unwrap();
        std::fs::write(sub.join("keep.wav"), b"keep").unwrap();
        assert_eq!(
            delete_file(&sub),
            Err(ExplorerError::IsDirectory(sub.clone()))
        );
        assert!(sub.join("keep.wav").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn request_delete_confirm_flow() {
        let dir = temp_dir("request");
        let file = dir.join("a.wav");
        std::fs::write(&file, b"a").unwrap();
        let mut state = DeleteConfirmState::default();

        // Confirm on: opens dialog, file untouched.
        assert_eq!(request_delete(&file, true, true, &mut state), None);
        assert!(state.open && state.in_use);
        assert!(file.exists());

        // Confirm off: deletes immediately.
        let action = request_delete(&file, false, false, &mut state).unwrap();
        assert_eq!(action, ExplorerAction::Deleted(file.clone()));
        assert!(!file.exists());

        // Failure is reported, not panicked.
        let action = request_delete(&file, false, false, &mut state).unwrap();
        assert!(matches!(action, ExplorerAction::DeleteFailed { .. }));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rename_state_prefills_name() {
        let mut state = RenameState::default();
        state.open_for(PathBuf::from("/music/Hybrid Bass.wav"));
        assert!(state.open);
        assert_eq!(state.new_name, "Hybrid Bass.wav");
        assert_eq!(state.error, None);
    }

    #[test]
    fn adversarial_names_and_symlinks() {
        for bad in ["CON", "con.wav", "lpt1.mid", "name.", "a\u{7}b.wav"] {
            assert!(validate_file_name(bad).is_err(), "{bad:?}");
        }
        assert!(validate_file_name(&"x".repeat(256)).is_err());
        assert!(validate_file_name(&"x".repeat(255)).is_ok());
        assert!(validate_file_name("caf\u{e9} \u{1f600}.wav").is_ok());
        // Non-finite drop position is sanitised, not propagated.
        let mut state = DropChoiceState::default();
        state.open_at(
            egui::pos2(f32::NAN, f32::INFINITY),
            PathBuf::from("/x/loop.wav"),
        );
        assert_eq!(state.pos, egui::pos2(0.0, 0.0));
        #[cfg(unix)]
        {
            let dir = temp_dir("symlink");
            let target = dir.join("target.wav");
            std::fs::write(&target, b"keep").unwrap();
            let link = dir.join("link.wav");
            std::os::unix::fs::symlink(&target, &link).unwrap();
            // Rename/delete act on the link itself, never the target.
            let renamed = rename_file(&link, "renamed.wav").unwrap();
            assert!(target.exists());
            delete_file(&renamed).unwrap();
            assert_eq!(std::fs::read(&target).unwrap(), b"keep");
            // A symlink loop is not a directory and delete unlinks it.
            let loop_link = dir.join("loop.wav");
            std::os::unix::fs::symlink(&loop_link, &loop_link).unwrap();
            delete_file(&loop_link).unwrap();
            std::fs::remove_dir_all(&dir).unwrap();
        }
    }
}
