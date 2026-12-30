//! Full-parity windows, part C (clean-room; layout/fields observed from
//! the functional reference report and screenshots 19/20/21/23, the
//! time-ruler submenu, the envelope-point context menu, and the
//! playing-state capture — no artwork, names, or other assets copied).
//!
//! Contents:
//! * Plug-in chooser/manager: category tree over scanned CLAP/VST3 (plus
//!   built-in FX), real scan helpers, and a chain model with
//!   add/remove/reorder/bypass/preset state.
//! * Soft synth properties: soundfont/bank/program/volume/pan state, the
//!   128 General MIDI program names, and a piano-strip audition keyboard.
//! * Surround panner: XY pad over a keyframe list, LFE/centre/smoothness,
//!   a 5.1 speaker diagram, and the pure pan-law helper that matches the
//!   existing 5.1 render math in `gui.rs`.
//! * Track properties: full field state, waveform preview from a peaks
//!   slice, apply/revert against a [`Track`].
//! * Time-ruler formats: every entry of the reference Time Ruler submenu
//!   (plus Measures), readout formatting, and ruler label generation.
//! * Envelope point cut/copy/paste over `Vec<(beat, value)>`.
//! * A synthetic playback model (playhead + meter peak/decay/clip) that
//!   needs no audio device, for tests and offline previews.
//!
//! # Integration hooks (coordinator; no `gui.rs` edit needed to build)
//!
//! This module is declared from `gui_ext.rs`
//! (`#[path = "gui_full_c.rs"] pub(crate) mod gui_full_c;`) and its state
//! lives in `ExtState::full_c: FullCState`, so everything below already
//! compiles and is unit-tested. To surface it, swap the existing stub
//! window bodies in `gui.rs` for the `AlkaliApp` methods here:
//!
//! ```ignore
//! // Plug-In Chooser window (was: category labels + "Scan…" stub):
//! if self.show_plugin_chooser { self.plugin_chooser_window_c(ctx); }
//! // Soft Synth Properties (Alt+8), Surround Panner (Alt+7),
//! // Track Properties (Alt+6):
//! if self.show_synth { self.soft_synth_window_c(ctx); }
//! if self.show_surround { self.surround_window_c(ctx); }
//! if self.show_track_props { self.track_properties_window_c(ctx); }
//! ```
//!
//! Time ruler: replace the label-only submenu with
//! `gui_ext::gui_full_c::time_ruler_menu_ui(ui, &mut self.ext.full_c.ruler_format, &mut self.show_timecode)`
//! (borrow `self.ext.full_c` fields disjointly from the rest of `self`),
//! draw labels with `self.draw_time_ruler_c(ui, rect, view_start, px_per_beat)`,
//! and format readouts with `self.ruler_readout_c(beat)`. "Set Time at
//! Cursor" should set `self.ext.full_c.ruler_offset_secs` so the cursor
//! reads zero: `offset = -beat * 60.0 / bpm`.
//!
//! Envelope context menu: render `envelope_point_menu_ui(ui, clipboard_empty)`
//! inside the existing envelope context menu and dispatch the returned
//! [`EnvMenuAction`] with the free functions [`env_copy`]/[`env_cut`]/
//! [`EnvelopeClipboard::paste`] against the active envelope `Vec`, storing
//! the clipboard in `self.ext.full_c.env_clipboard` (take it out with
//! `std::mem::take` while mutating a track envelope, then put it back).
//!
//! Persistence: the full plug-in chain (including bypassed slots) is
//! stored in `Track::plugin_chain_json`, with the first active slot
//! mirrored into the legacy single-insert fields the engine reads;
//! synth bank/program live in `Track::synth_bank_msb/lsb` +
//! `synth_program` (bank also mirrored as CC 0/32 at beat 0 so MIDI
//! export carries it); surround centre/smoothness live in
//! `Track::surround_center`/`surround_smoothness`. All are
//! `#[serde(default)]`, so older projects load unchanged.

use super::super::gui_parity::{self, MeterState};
use super::super::gui_theme::{is_dark, palette, remap};
use super::super::*;
use super::set_env_point;
use egui_phosphor::regular as ph;
use serde::{Deserialize, Serialize};

// ---------------------------------------------------------------------------
// Shared bits
// ---------------------------------------------------------------------------

/// Classic light dialog background (reference `#F0F0F0`); light-theme
/// reference value, themed at draw sites via `palette()`/`remap()`.
pub(crate) const CLASSIC_BG: egui::Color32 = egui::Color32::from_rgb(0xF0, 0xF0, 0xF0);
/// White list/preview pane (light-theme reference value; see above).
pub(crate) const PANE_BG: egui::Color32 = egui::Color32::WHITE;
/// Pane border grey (light-theme reference value; see above).
pub(crate) const PANE_BORDER: egui::Color32 = egui::Color32::from_rgb(0xA0, 0xA0, 0xA0);

fn finite_or(v: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v
    } else {
        fallback
    }
}

fn clamp_finite(v: f32, lo: f32, hi: f32) -> f32 {
    finite_or(v, lo).clamp(lo, hi)
}

/// All gui_full_c window state, owned by `ExtState::full_c`.
#[derive(Default)]
pub(crate) struct FullCState {
    pub plugin_chooser: PluginChooserState,
    /// Track index the chooser chain was loaded from (reload on change).
    pub plugin_chooser_track: Option<usize>,
    /// Chain as seeded when the chooser opened; Cancel/X/Esc restore it
    /// so a cancelled edit session truly cancels (and reopening reseeds).
    pub plugin_chooser_snapshot: Option<PluginChain>,
    /// Name of the pinned target track when the chooser opened.
    pub plugin_chooser_target_name: String,
    pub synth: SoftSynthState,
    /// Track index the synth state was loaded from (reload on change).
    pub synth_track: Option<usize>,
    pub surround: SurroundState,
    pub surround_track: Option<usize>,
    pub track_props: TrackPropsState,
    pub track_props_track: Option<usize>,
    /// Cached stereo peaks + info for the track-properties source.
    pub track_props_preview: Option<(String, Vec<f32>, Vec<f32>, TrackPropsInfo)>,
    pub ruler_format: TimeRulerFormat,
    /// Added to every readout (the "Set Time at Cursor" offset).
    pub ruler_offset_secs: f64,
    pub env_clipboard: EnvelopeClipboard,
}

// ---------------------------------------------------------------------------
// Plug-in chooser / manager (reference 19)
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum PluginFormat {
    Clap,
    Vst3,
    Builtin,
}

impl PluginFormat {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Clap => "CLAP",
            Self::Vst3 => "VST3",
            Self::Builtin => "Built-in",
        }
    }
    /// Guess the format from a plug-in path extension.
    pub(crate) fn from_path(path: &str) -> Self {
        let lower = path.to_lowercase();
        if lower.ends_with(".vst3") {
            Self::Vst3
        } else if lower.ends_with(".clap") {
            Self::Clap
        } else {
            Self::Builtin
        }
    }
}

/// One chooser row: a scanned CLAP/VST3 plug-in or a built-in effect.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct PluginEntry {
    pub name: String,
    pub vendor: String,
    /// Display category, e.g. "Reverb", "EQ", "Instrument".
    pub category: String,
    pub path: String,
    /// CLAP plug-in id; empty for VST3/built-in.
    pub id: String,
    pub format: PluginFormat,
    pub is_instrument: bool,
    /// Exposes parameters the host can automate.
    pub automatable: bool,
}

impl PluginEntry {
    pub(crate) fn builtin(name: &str, category: &str) -> Self {
        Self {
            name: name.into(),
            vendor: "Alkali".into(),
            category: category.into(),
            path: String::new(),
            id: format!("builtin:{}", name.to_lowercase().replace(' ', "-")),
            format: PluginFormat::Builtin,
            is_instrument: false,
            automatable: true,
        }
    }

    pub(crate) fn from_clap(info: &alkali_plugins::PluginInfo) -> Self {
        let is_instrument = infer_is_instrument(&info.name);
        Self {
            category: infer_category(&info.name, is_instrument).into(),
            name: if info.name.is_empty() {
                info.id.clone()
            } else {
                info.name.clone()
            },
            vendor: info.vendor.clone(),
            path: info.path.to_string_lossy().into_owned(),
            id: info.id.clone(),
            format: PluginFormat::Clap,
            is_instrument,
            automatable: true,
        }
    }

    /// Parse one `alkali_plugins::scan_vst3()` line, `"Name (/path/to.vst3)"`.
    pub(crate) fn from_vst3_scan_line(line: &str) -> Option<Self> {
        let open = line.rfind(" (")?;
        let name = line[..open].trim().to_string();
        let path = line[open + 2..].trim_end_matches(')').trim().to_string();
        if name.is_empty() || path.is_empty() {
            return None;
        }
        let is_instrument = alkali_plugins::is_vst3_instrument(std::path::Path::new(&path));
        // Class categories ("Fx|Reverb", "Instrument|Synth", …) refine the
        // display category when the bundle is readable.
        let class_category = alkali_plugins::vst3_classes(std::path::Path::new(&path))
            .into_iter()
            .map(|(_, cat)| cat)
            .find(|c| !c.is_empty());
        let category = class_category
            .as_deref()
            .and_then(|c| c.rsplit('|').next())
            .map(str::trim)
            .filter(|c| !c.is_empty() && *c != "Audio Module Class")
            .map(str::to_string)
            .unwrap_or_else(|| infer_category(&name, is_instrument).into());
        Some(Self {
            name,
            vendor: String::new(),
            category,
            path,
            id: String::new(),
            format: PluginFormat::Vst3,
            is_instrument,
            automatable: true,
        })
    }

    /// Stable identity for de-duplication: `path|id` (built-ins use id).
    pub(crate) fn key(&self) -> String {
        format!("{}|{}", self.path, self.id)
    }

    pub(crate) fn vendor_label(&self) -> &str {
        if self.vendor.trim().is_empty() {
            "Unknown vendor"
        } else {
            &self.vendor
        }
    }

    pub(crate) fn category_label(&self) -> &str {
        if self.category.trim().is_empty() {
            "Uncategorised"
        } else {
            &self.category
        }
    }
}

fn infer_is_instrument(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "synth",
        "piano",
        "organ",
        "sampler",
        "drum machine",
        "instrument",
    ]
    .iter()
    .any(|k| n.contains(k))
}

/// Keyword category guess for scanned plug-ins whose metadata carries no
/// usable category. Order matters (specific before generic).
pub(crate) fn infer_category(name: &str, is_instrument: bool) -> &'static str {
    let n = name.to_lowercase();
    let has = |keys: &[&str]| keys.iter().any(|k| n.contains(k));
    if has(&["reverb", "room", "hall", "plate"]) {
        "Reverb"
    } else if has(&["delay", "echo"]) {
        "Delay"
    } else if has(&["compress", "limiter", "gate", "expander", "dynamics"]) {
        "Dynamics"
    } else if has(&["eq", "equali", "filter"]) {
        "EQ / Filter"
    } else if has(&["distort", "drive", "saturat", "fuzz", "amp"]) {
        "Distortion"
    } else if has(&["chorus", "flang", "phaser", "vibrato", "tremolo"]) {
        "Modulation"
    } else if has(&["pitch", "tune", "harmon"]) {
        "Pitch"
    } else if is_instrument {
        "Instrument"
    } else {
        "Effect"
    }
}

/// Built-in effects already implemented in the engine/track FX, shown in
/// the chooser alongside scanned third-party plug-ins.
pub(crate) fn builtin_plugin_entries() -> Vec<PluginEntry> {
    [
        ("EQ", "EQ / Filter"),
        ("Compressor", "Dynamics"),
        ("Reverb", "Reverb"),
        ("Delay", "Delay"),
        ("Chorus", "Modulation"),
        ("Flanger", "Modulation"),
        ("Phaser", "Modulation"),
        ("Drive", "Distortion"),
        ("Convolution", "Reverb"),
        ("Ring Modulator", "Modulation"),
        ("Auto-Pan", "Modulation"),
        ("Vocal Chain", "Packaged Chains"),
        ("Master Chain", "Packaged Chains"),
        ("Drum Chain", "Packaged Chains"),
    ]
    .iter()
    .map(|(name, cat)| PluginEntry::builtin(name, cat))
    .collect()
}

/// How the category tree groups entries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PluginGroupBy {
    Category,
    Vendor,
    Format,
}

/// A named group of entry indices (indices into the scanned list).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PluginGroup {
    pub label: String,
    pub indices: Vec<usize>,
}

/// Group entries by category/vendor/format. Groups sort by label;
/// entries inside a group sort by name (case-insensitive).
pub(crate) fn group_plugins(entries: &[PluginEntry], by: PluginGroupBy) -> Vec<PluginGroup> {
    // Hash-indexed grouping: the linear scan was O(entries x groups)
    // and ran every frame in the chooser (10k plug-ins x 1k vendors).
    let mut groups: Vec<PluginGroup> = Vec::new();
    let mut by_label: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for (i, entry) in entries.iter().enumerate() {
        let label = match by {
            PluginGroupBy::Category => entry.category_label().to_string(),
            PluginGroupBy::Vendor => entry.vendor_label().to_string(),
            PluginGroupBy::Format => entry.format.label().to_string(),
        };
        match by_label.get(&label) {
            Some(&g) => groups[g].indices.push(i),
            None => {
                by_label.insert(label.clone(), groups.len());
                groups.push(PluginGroup {
                    label,
                    indices: vec![i],
                });
            }
        }
    }
    for g in &mut groups {
        g.indices
            .sort_by_cached_key(|&i| entries[i].name.to_lowercase());
    }
    groups.sort_by_cached_key(|g| g.label.to_lowercase());
    groups
}

/// A selectable filter in the chooser's category tree.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PluginFilter {
    All,
    Automatable,
    PackagedChains,
    TrackOptimized,
    Instruments,
    Effects,
    Builtin,
    ThirdParty,
    Category(String),
    Vendor(String),
    Format(PluginFormat),
}

impl PluginFilter {
    pub(crate) fn label(&self) -> String {
        match self {
            Self::All => "All".into(),
            Self::Automatable => "Automatable".into(),
            Self::PackagedChains => "Packaged Chains".into(),
            Self::TrackOptimized => "Track Optimized".into(),
            Self::Instruments => "Instruments".into(),
            Self::Effects => "Effects".into(),
            Self::Builtin => "Built-in FX".into(),
            Self::ThirdParty => "Third Party".into(),
            Self::Category(c) => c.clone(),
            Self::Vendor(v) => v.clone(),
            Self::Format(f) => f.label().into(),
        }
    }

    pub(crate) fn matches(&self, entry: &PluginEntry) -> bool {
        match self {
            Self::All => true,
            Self::Automatable => entry.automatable,
            Self::PackagedChains => entry.category_label() == "Packaged Chains",
            Self::TrackOptimized => entry.format == PluginFormat::Builtin && !entry.is_instrument,
            Self::Instruments => entry.is_instrument,
            Self::Effects => !entry.is_instrument,
            Self::Builtin => entry.format == PluginFormat::Builtin,
            Self::ThirdParty => entry.format != PluginFormat::Builtin,
            Self::Category(c) => entry.category_label() == c,
            Self::Vendor(v) => entry.vendor_label() == v,
            Self::Format(f) => entry.format == *f,
        }
    }
}

/// One row of the category tree (flattened, with indent depth).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct CategoryNode {
    pub label: String,
    pub count: usize,
    pub depth: usize,
    pub filter: PluginFilter,
}

/// Build the chooser tree: fixed top-level filters (mirroring the
/// reference tree shape: All / Automatable / … / Third Party), then
/// per-category and per-vendor nodes with counts.
pub(crate) fn category_tree(entries: &[PluginEntry]) -> Vec<CategoryNode> {
    let count = |f: &PluginFilter| entries.iter().filter(|e| f.matches(e)).count();
    let mut nodes = vec![CategoryNode {
        label: "Audio FX".into(),
        count: entries.len(),
        depth: 0,
        filter: PluginFilter::All,
    }];
    for filter in [
        PluginFilter::All,
        PluginFilter::Automatable,
        PluginFilter::PackagedChains,
        PluginFilter::Builtin,
        PluginFilter::ThirdParty,
        PluginFilter::TrackOptimized,
        PluginFilter::Instruments,
        PluginFilter::Effects,
    ] {
        nodes.push(CategoryNode {
            label: filter.label(),
            count: count(&filter),
            depth: 1,
            filter,
        });
    }
    for group in group_plugins(entries, PluginGroupBy::Category) {
        nodes.push(CategoryNode {
            label: group.label.clone(),
            count: group.indices.len(),
            depth: 2,
            filter: PluginFilter::Category(group.label),
        });
    }
    for group in group_plugins(entries, PluginGroupBy::Vendor) {
        // Built-ins already have their own node; skip the house vendor.
        if group.label == "Alkali" {
            continue;
        }
        nodes.push(CategoryNode {
            label: group.label.clone(),
            count: group.indices.len(),
            depth: 2,
            filter: PluginFilter::Vendor(group.label),
        });
    }
    nodes
}

/// Result of a real scan: entries plus per-bundle errors (a broken bundle
/// must not hide the rest).
#[derive(Clone, Debug, Default)]
pub(crate) struct ScanReport {
    pub entries: Vec<PluginEntry>,
    pub errors: Vec<String>,
}

/// Scan CLAP bundles. Note: describing a bundle loads it, which runs the
/// plug-in's entry point — only invoke on explicit user action.
pub(crate) fn scan_clap_plugins() -> ScanReport {
    let mut report = ScanReport::default();
    for bundle in alkali_plugins::find_bundles() {
        match alkali_plugins::describe_bundle(&bundle) {
            Ok(infos) => report
                .entries
                .extend(infos.iter().map(PluginEntry::from_clap)),
            Err(e) => report.errors.push(format!("{}: {e}", bundle.display())),
        }
    }
    report
}

/// Scan VST3 plug-ins in the standard locations.
pub(crate) fn scan_vst3_plugins() -> ScanReport {
    let mut report = ScanReport::default();
    for line in alkali_plugins::scan_vst3() {
        match PluginEntry::from_vst3_scan_line(&line) {
            Some(entry) => report.entries.push(entry),
            None => report.errors.push(format!("Unparsed scan result: {line}")),
        }
    }
    report
}

/// De-duplicate by [`PluginEntry::key`], keeping the first occurrence.
pub(crate) fn dedup_entries(entries: Vec<PluginEntry>) -> Vec<PluginEntry> {
    let mut seen = std::collections::HashSet::new();
    entries
        .into_iter()
        .filter(|e| seen.insert(e.key()))
        .collect()
}

/// Full scan: built-ins first, then CLAP, then VST3, de-duplicated and
/// sorted by name within the list (grouping re-sorts for display anyway).
pub(crate) fn scan_all_plugins() -> ScanReport {
    let clap = scan_clap_plugins();
    let vst3 = scan_vst3_plugins();
    let mut entries = builtin_plugin_entries();
    entries.extend(clap.entries);
    entries.extend(vst3.entries);
    let mut errors = clap.errors;
    errors.extend(vst3.errors);
    ScanReport {
        entries: dedup_entries(entries),
        errors,
    }
}

/// One slot in a track's plug-in chain, with its preset state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct ChainSlot {
    pub entry: PluginEntry,
    pub bypassed: bool,
    #[serde(default)]
    pub preset_name: String,
    #[serde(default)]
    pub param_values: Vec<(u32, f64)>,
    #[serde(default)]
    pub state_b64: String,
}

impl ChainSlot {
    pub(crate) fn new(entry: PluginEntry) -> Self {
        Self {
            entry,
            bypassed: false,
            preset_name: String::new(),
            param_values: Vec::new(),
            state_b64: String::new(),
        }
    }
}

/// Slider spec for a built-in effect: (label, default, min, max). The
/// amount is stored on the slot as param id 0 and is what
/// [`PluginChain::apply_to_track`] writes into the track FX fields, so
/// removing/bypassing the slot (or lowering the slider) really does
/// turn the effect down/off. Packaged chains scale their preset.
pub(crate) fn builtin_param_spec(name: &str) -> Option<(&'static str, f64, f64, f64)> {
    Some(match name {
        "Reverb" | "Delay" | "Convolution" => ("Mix", 0.25, 0.0, 0.8),
        "Chorus" | "Flanger" | "Phaser" => ("Mix", 0.3, 0.0, 0.9),
        "Drive" => ("Drive", 0.3, 0.0, 1.0),
        "Ring Modulator" => ("Mix", 0.2, 0.0, 1.0),
        "Auto-Pan" => ("Depth", 0.5, 0.0, 1.0),
        "EQ" => ("Mid (dB)", 1.5, -15.0, 15.0),
        "Compressor" => ("Clip gain", 0.9, 0.1, 1.0),
        "Vocal Chain" | "Master Chain" | "Drum Chain" => ("Amount", 1.0, 0.0, 1.0),
        _ => return None,
    })
}

/// An ordered plug-in chain (the chooser's top strip in the reference).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct PluginChain {
    pub slots: Vec<ChainSlot>,
    #[serde(skip)]
    pub selected: Option<usize>,
}

impl PluginChain {
    /// Append a plug-in; returns its slot index. Duplicates are allowed
    /// (two delays in a row is a legitimate chain).
    pub(crate) fn add(&mut self, entry: PluginEntry) -> usize {
        // Rapid Add/double-click storms must not grow the chain
        // without bound (strip painting + apply are O(slots)/frame).
        const MAX_SLOTS: usize = 256;
        if self.slots.len() >= MAX_SLOTS {
            self.selected = Some(self.slots.len() - 1);
            return self.slots.len() - 1;
        }
        let mut slot = ChainSlot::new(entry);
        if slot.entry.format == PluginFormat::Builtin {
            if let Some((_, default, _, _)) = builtin_param_spec(&slot.entry.name) {
                slot.param_values = vec![(0, default)];
            }
        }
        self.slots.push(slot);
        self.selected = Some(self.slots.len() - 1);
        self.slots.len() - 1
    }

    pub(crate) fn remove(&mut self, index: usize) -> Option<ChainSlot> {
        if index >= self.slots.len() {
            return None;
        }
        let slot = self.slots.remove(index);
        self.selected = match self.selected {
            Some(s) if s == index => {
                if self.slots.is_empty() {
                    None
                } else {
                    Some(index.min(self.slots.len() - 1))
                }
            }
            Some(s) if s > index => Some(s - 1),
            other => other,
        };
        Some(slot)
    }

    pub(crate) fn clear(&mut self) {
        self.slots.clear();
        self.selected = None;
    }

    /// Move a slot; selection follows the moved slot.
    pub(crate) fn move_slot(&mut self, from: usize, to: usize) -> bool {
        if from >= self.slots.len() || to >= self.slots.len() {
            return false;
        }
        if from != to {
            let slot = self.slots.remove(from);
            self.slots.insert(to, slot);
        }
        self.selected = Some(to);
        true
    }

    pub(crate) fn set_bypass(&mut self, index: usize, bypassed: bool) -> bool {
        match self.slots.get_mut(index) {
            Some(slot) => {
                slot.bypassed = bypassed;
                true
            }
            None => false,
        }
    }

    pub(crate) fn toggle_bypass(&mut self, index: usize) -> Option<bool> {
        let slot = self.slots.get_mut(index)?;
        slot.bypassed = !slot.bypassed;
        Some(slot.bypassed)
    }

    /// Non-bypassed slots, in chain order.
    pub(crate) fn active_slots(&self) -> impl Iterator<Item = &ChainSlot> {
        self.slots.iter().filter(|s| !s.bypassed)
    }

    /// Active third-party slots beyond the first: the engine renders a
    /// single legacy insert, so these are stored but not audible yet.
    /// Built-ins are always audible (they drive the track FX fields).
    pub(crate) fn inaudible_active_count(&self) -> usize {
        self.active_slots()
            .filter(|s| s.entry.format != PluginFormat::Builtin)
            .count()
            .saturating_sub(1)
    }

    /// Amount stored on a built-in slot (param id 0), or its default.
    pub(crate) fn builtin_amount(slot: &ChainSlot) -> f64 {
        let (default, lo, hi) = builtin_param_spec(&slot.entry.name)
            .map(|(_, d, lo, hi)| (d, lo, hi))
            .unwrap_or((0.0, 0.0, 1.0));
        // Clamp to the slider spec: a crafted preset amount of 1e9
        // otherwise writes straight into track FX gains.
        slot.param_values
            .iter()
            .find(|(id, _)| *id == 0)
            .map(|(_, v)| *v)
            .filter(|v| v.is_finite())
            .unwrap_or(default)
            .clamp(lo, hi)
    }

    /// Store preset state on a slot (name + parameter values + state blob).
    pub(crate) fn set_preset(
        &mut self,
        index: usize,
        name: &str,
        param_values: Vec<(u32, f64)>,
        state_b64: &str,
    ) -> bool {
        match self.slots.get_mut(index) {
            Some(slot) => {
                slot.preset_name = name.to_string();
                slot.param_values = param_values;
                slot.state_b64 = state_b64.to_string();
                true
            }
            None => false,
        }
    }

    /// Serialise the whole chain as a packaged-chain preset (JSON).
    pub(crate) fn preset_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".into())
    }

    pub(crate) fn from_preset_json(json: &str) -> Result<Self, String> {
        let mut chain: Self = serde_json::from_str(json).map_err(|e| e.to_string())?;
        chain.slots.truncate(256);
        for slot in &mut chain.slots {
            slot.param_values.retain(|(_, v)| v.is_finite());
            slot.param_values.truncate(4096);
            if slot.state_b64.len() > 16 * 1024 * 1024 {
                slot.state_b64.clear();
            }
        }
        chain.selected = if chain.slots.is_empty() {
            None
        } else {
            Some(0)
        };
        Ok(chain)
    }

    /// Seed a chain from a track: the stored full chain when present,
    /// else the legacy single stored plug-in, if any.
    pub(crate) fn from_track(track: &Track) -> Self {
        if !track.plugin_chain_json.trim().is_empty() {
            if let Ok(chain) = Self::from_preset_json(&track.plugin_chain_json) {
                return chain;
            }
        }
        let mut chain = Self::default();
        if track.plugin_path.is_empty() && track.plugin_id.is_empty() {
            return chain;
        }
        let format = PluginFormat::from_path(&track.plugin_path);
        let name = if !track.plugin_id.is_empty() {
            track.plugin_id.clone()
        } else {
            std::path::Path::new(&track.plugin_path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Plug-in".into())
        };
        let mut slot = ChainSlot::new(PluginEntry {
            category: infer_category(&name, track.kind == "midi").into(),
            name,
            vendor: String::new(),
            path: track.plugin_path.clone(),
            id: track.plugin_id.clone(),
            format,
            is_instrument: track.kind == "midi",
            automatable: true,
        });
        slot.param_values = track.param_values.clone();
        slot.state_b64 = track.plugin_state_b64.clone();
        chain.slots.push(slot);
        chain.selected = Some(0);
        chain
    }

    /// Write the chain back to a track. The whole chain (including
    /// bypassed slots) persists in `plugin_chain_json`.
    ///
    /// Built-in FX are derived from the chain every apply: the
    /// chain-driven fields are first reset to their defaults, then
    /// each active built-in slot writes its stored amount. Removing
    /// or bypassing a built-in therefore really turns it off (the old
    /// max/min-only merge left e.g. reverb at 0.25 forever). Note this
    /// means OK replaces built-in FX set elsewhere (Tools sliders);
    /// the chooser UI says so.
    ///
    /// The first active *third-party* slot is mirrored into the legacy
    /// single-insert fields the engine reads — a built-in in front of
    /// it no longer silences it. Returns how many further active
    /// third-party slots are stored but not audible yet, so callers
    /// can report that honestly instead of "chain applied".
    pub(crate) fn apply_to_track(&self, track: &mut Track) -> usize {
        track.plugin_chain_json = if self.slots.is_empty() {
            String::new()
        } else {
            self.preset_json()
        };
        // Reset chain-driven built-in FX to defaults first.
        track.fx_reverb_mix = 0.0;
        track.fx_delay_mix = 0.0;
        track.fx_chorus = 0.0;
        track.fx_flange = 0.0;
        track.fx_phaser = 0.0;
        track.fx_drive = 0.0;
        track.fx_conv = 0.0;
        track.fx_ring = 0.0;
        track.fx_autopan = 0.0;
        track.eq_low = 0.0;
        track.eq_mid = 0.0;
        track.eq_high = 0.0;
        track.clip_gain = 1.0;
        for slot in self.active_slots() {
            if slot.entry.format != PluginFormat::Builtin {
                continue;
            }
            let amount = Self::builtin_amount(slot) as f32;
            match slot.entry.name.as_str() {
                "Reverb" => track.fx_reverb_mix = track.fx_reverb_mix.max(amount),
                "Delay" => track.fx_delay_mix = track.fx_delay_mix.max(amount),
                "Chorus" => track.fx_chorus = track.fx_chorus.max(amount),
                "Flanger" => track.fx_flange = track.fx_flange.max(amount),
                "Phaser" => track.fx_phaser = track.fx_phaser.max(amount),
                "Drive" => track.fx_drive = track.fx_drive.max(amount),
                "Convolution" => track.fx_conv = track.fx_conv.max(amount),
                "Ring Modulator" => track.fx_ring = track.fx_ring.max(amount),
                "Auto-Pan" => track.fx_autopan = track.fx_autopan.max(amount),
                "EQ" => {
                    if amount.abs() >= track.eq_mid.abs() {
                        track.eq_mid = amount;
                    }
                }
                "Compressor" => track.clip_gain = track.clip_gain.min(amount),
                "Vocal Chain" => {
                    track.eq_mid = 2.0 * amount;
                    track.fx_reverb_mix = track.fx_reverb_mix.max(0.18 * amount);
                    track.fx_delay_mix = track.fx_delay_mix.max(0.12 * amount);
                    track.clip_gain = track.clip_gain.min(1.0 - 0.1 * amount);
                }
                "Master Chain" => {
                    track.eq_low = amount;
                    track.eq_high = amount;
                    track.fx_reverb_mix = track.fx_reverb_mix.max(0.1 * amount);
                }
                "Drum Chain" => {
                    track.eq_low = 2.0 * amount;
                    track.fx_drive = track.fx_drive.max(0.15 * amount);
                    track.fx_reverb_mix = track.fx_reverb_mix.max(0.12 * amount);
                }
                _ => {}
            }
        }
        match self
            .active_slots()
            .find(|slot| slot.entry.format != PluginFormat::Builtin)
        {
            Some(slot) => {
                track.plugin_path = slot.entry.path.clone();
                track.plugin_id = slot.entry.id.clone();
                track.param_values = slot.param_values.clone();
                track.plugin_state_b64 = slot.state_b64.clone();
            }
            None => {
                track.plugin_path.clear();
                track.plugin_id.clear();
                track.param_values.clear();
                track.plugin_state_b64.clear();
            }
        }
        self.inaudible_active_count()
    }
}

/// Chooser window state. Not `Clone`: it owns the background-scan
/// channel so scanning never freezes the UI thread.
#[derive(Debug)]
pub(crate) struct PluginChooserState {
    pub entries: Vec<PluginEntry>,
    pub errors: Vec<String>,
    pub filter: PluginFilter,
    pub search: String,
    pub selected_entry: Option<usize>,
    pub chain: PluginChain,
    pub scanned: bool,
    /// Edit buffer for the selected slot's preset name.
    pub preset_name: String,
    /// Instrument names disabled in Preferences > VST Instruments;
    /// hidden from the chooser (effects are never hidden).
    pub disabled_instruments: Vec<String>,
    /// Pinned target track name, shown in the header (set by the
    /// window fn when the chooser opens).
    pub target_name: String,
    /// Note under the header, e.g. current track differs from target.
    pub target_note: String,
    /// Transient user-visible notice (preset IO result, confirmations).
    pub notice: Option<String>,
    /// Background scan in flight, if any.
    scan_rx: Option<std::sync::mpsc::Receiver<ScanReport>>,
    /// Search field has been autofocused for this opening.
    search_focused: bool,
    /// Empty-chain OK was clicked once; second click confirms clearing.
    confirm_clear_insert: bool,
    /// Cached category tree + visible indices, keyed by an entries
    /// fingerprint (and filter/search/disabled for visible). The
    /// chooser previously regrouped + resorted every frame.
    cached_nodes: Option<(u64, Vec<CategoryNode>)>,
    cached_visible: Option<(u64, Vec<usize>)>,
}

impl Default for PluginChooserState {
    fn default() -> Self {
        Self {
            entries: builtin_plugin_entries(),
            errors: Vec::new(),
            filter: PluginFilter::All,
            search: String::new(),
            selected_entry: None,
            chain: PluginChain::default(),
            scanned: false,
            preset_name: String::new(),
            disabled_instruments: Vec::new(),
            target_name: String::new(),
            target_note: String::new(),
            notice: None,
            scan_rx: None,
            search_focused: false,
            confirm_clear_insert: false,
            cached_nodes: None,
            cached_visible: None,
        }
    }
}

impl PluginChooserState {
    /// Run the real CLAP+VST3 scan and refresh the list (chain is kept).
    pub(crate) fn rescan(&mut self) {
        let report = scan_all_plugins();
        self.entries = report.entries;
        self.errors = report.errors;
        self.scanned = true;
        self.selected_entry = None;
    }

    /// Start a scan on a background thread; the UI polls with
    /// [`Self::poll_scan`] and stays responsive meanwhile.
    pub(crate) fn start_scan(&mut self) {
        if self.scan_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(scan_all_plugins());
        });
        self.scan_rx = Some(rx);
        self.notice = Some("Scanning CLAP / VST3 plug-ins...".into());
    }

    pub(crate) fn scanning(&self) -> bool {
        self.scan_rx.is_some()
    }

    /// Collect a finished background scan. Returns
    /// `Some((found, errors))` on the frame it lands.
    pub(crate) fn poll_scan(&mut self) -> Option<(usize, usize)> {
        let rx = self.scan_rx.as_ref()?;
        match rx.try_recv() {
            Ok(report) => {
                self.scan_rx = None;
                self.entries = report.entries;
                self.errors = report.errors;
                self.scanned = true;
                self.selected_entry = None;
                self.notice = Some(format!(
                    "Scan complete: {} plug-ins, {} errors",
                    self.entries.len(),
                    self.errors.len()
                ));
                Some((self.entries.len(), self.errors.len()))
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.scan_rx = None;
                self.notice = Some("Scan failed: scanner thread stopped".into());
                Some((self.entries.len(), self.errors.len() + 1))
            }
        }
    }

    /// Indices visible under the current filter + search text, name-sorted.
    pub(crate) fn visible_indices(&self) -> Vec<usize> {
        let needle = self.search.trim().to_lowercase();
        let mut indices: Vec<usize> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| self.filter.matches(e))
            .filter(|(_, e)| {
                !(e.is_instrument
                    && self
                        .disabled_instruments
                        .iter()
                        .any(|d| d.eq_ignore_ascii_case(&e.name)))
            })
            .filter(|(_, e)| {
                needle.is_empty()
                    || e.name.to_lowercase().contains(&needle)
                    || e.vendor.to_lowercase().contains(&needle)
                    || e.category.to_lowercase().contains(&needle)
            })
            .map(|(i, _)| i)
            .collect();
        indices.sort_by_cached_key(|&i| self.entries[i].name.to_lowercase());
        indices
    }

    fn entries_fingerprint(&self) -> u64 {
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325 ^ self.entries.len() as u64;
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                hash ^= b as u64;
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for e in &self.entries {
            mix(e.name.as_bytes());
            mix(e.vendor.as_bytes());
            mix(e.category.as_bytes());
            mix(&[e.format as u8, e.is_instrument as u8, e.automatable as u8]);
        }
        hash
    }

    pub(crate) fn category_nodes(&mut self) -> Vec<CategoryNode> {
        let key = self.entries_fingerprint();
        if let Some((k, nodes)) = &self.cached_nodes {
            if *k == key {
                return nodes.clone();
            }
        }
        let nodes = category_tree(&self.entries);
        self.cached_nodes = Some((key, nodes.clone()));
        nodes
    }

    pub(crate) fn visible_indices_cached(&mut self) -> Vec<usize> {
        let mut key = self.entries_fingerprint();
        let mut mix = |bytes: &[u8]| {
            for &b in bytes {
                key ^= b as u64;
                key = key.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        mix(self.filter.label().as_bytes());
        mix(self.search.as_bytes());
        for d in &self.disabled_instruments {
            mix(d.as_bytes());
        }
        if let Some((k, visible)) = &self.cached_visible {
            if *k == key {
                return visible.clone();
            }
        }
        let visible = self.visible_indices();
        self.cached_visible = Some((key, visible.clone()));
        visible
    }

    /// Add the currently selected entry to the chain.
    pub(crate) fn add_selected(&mut self) -> Option<usize> {
        let entry = self.entries.get(self.selected_entry?)?.clone();
        self.confirm_clear_insert = false;
        Some(self.chain.add(entry))
    }

    /// Apply the preset-name edit buffer to the selected slot (so
    /// typing a name then clicking OK does not lose it).
    pub(crate) fn commit_preset_name(&mut self) {
        if let Some(i) = self.chain.selected {
            if let Some(slot) = self.chain.slots.get_mut(i) {
                if slot.preset_name != self.preset_name {
                    slot.preset_name = self.preset_name.clone();
                }
            }
        }
    }
}

/// What the chooser UI did this frame; the caller applies chain changes
/// to the track (and pushes undo) as it sees fit.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum PluginChooserAction {
    Scanned {
        found: usize,
        errors: usize,
    },
    Added(usize),
    Removed(usize),
    BypassToggled(usize, bool),
    Moved {
        from: usize,
        to: usize,
    },
    Cleared,
    PresetNamed(usize, String),
    /// OK/Apply: write the chain to the current track.
    ApplyToTrack,
    Close,
    /// Title-bar `?` button: open Help.
    Help,
}

/// Draw the plug-in chooser body (reference 19): chain strip across
/// the top, category tree left, plug-in list centre, and the
/// OK/Cancel/Add/Remove/Save As... button rail at the right.
/// Search/scan sit in the icon row over the list; selected-slot
/// controls and preset load/clear fold into a closed More section
/// under the list. Built-in slots expose their amount slider there;
/// scanning runs on a background thread with a visible notice.
pub(crate) fn plugin_chooser_ui(
    ui: &mut egui::Ui,
    state: &mut PluginChooserState,
) -> Vec<PluginChooserAction> {
    use super::super::gui_dialogs as dlg;
    dlg::style_dialog_ui(ui);
    let mut actions = Vec::new();
    if let Some((found, errors)) = state.poll_scan() {
        actions.push(PluginChooserAction::Scanned { found, errors });
    }
    if state.scanning() {
        ui.ctx().request_repaint();
    }
    let rail_w = 92.0;
    let body_w = (ui.available_width() - rail_w - 8.0).max(420.0);

    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(body_w);
            // Chain strip: slots as boxes joined by arrows, or the
            // reference's centred empty-chain text.
            let strip_h = 34.0;
            let (strip, _) = ui.allocate_exact_size(
                egui::vec2(body_w, strip_h),
                egui::Sense::hover(),
            );
            let painter = ui.painter_at(strip);
            painter.rect_stroke(
                strip,
                egui::CornerRadius::ZERO,
                egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
                egui::StrokeKind::Inside,
            );
            if state.chain.slots.is_empty() {
                painter.text(
                    strip.center(),
                    egui::Align2::CENTER_CENTER,
                    "No Plug-Ins in Chain",
                    egui::FontId::proportional(11.0),
                    palette().text,
                );
            } else {
                // Lay slot boxes left to right inside the strip.
                let mut x = strip.left() + 6.0;
                let slots: Vec<(String, String, bool)> = state
                    .chain
                    .slots
                    .iter()
                    .map(|slot| {
                        (
                            if slot.bypassed {
                                format!("({})", slot.entry.name)
                            } else {
                                slot.entry.name.clone()
                            },
                            slot.preset_name.clone(),
                            slot.bypassed,
                        )
                    })
                    .collect();
                for (i, (label, preset_name, _)) in slots.into_iter().enumerate() {
                    let text_w = painter
                        .layout_no_wrap(
                            label.clone(),
                            egui::FontId::proportional(11.0),
                            palette().text,
                        )
                        .size()
                        .x;
                    let box_w = (text_w + 16.0).min(strip.right() - x - 4.0);
                    if box_w < 30.0 {
                        painter.text(
                            egui::pos2(x, strip.center().y),
                            egui::Align2::LEFT_CENTER,
                            "...",
                            egui::FontId::proportional(11.0),
                            palette().text,
                        );
                        break;
                    }
                    let slot_rect = egui::Rect::from_min_size(
                        egui::pos2(x, strip.top() + 5.0),
                        egui::vec2(box_w, strip_h - 10.0),
                    );
                    let resp = ui.interact(
                        slot_rect,
                        ui.id().with(("chain-slot", i)),
                        egui::Sense::click(),
                    );
                    let fill = if state.chain.selected == Some(i) {
                        palette().selection_soft
                    } else {
                        palette().sunken
                    };
                    painter.rect_filled(slot_rect, egui::CornerRadius::ZERO, fill);
                    painter.rect_stroke(
                        slot_rect,
                        egui::CornerRadius::ZERO,
                        egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
                        egui::StrokeKind::Inside,
                    );
                    let clip = painter.with_clip_rect(slot_rect);
                    clip.text(
                        slot_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &label,
                        egui::FontId::proportional(11.0),
                        palette().text,
                    );
                    if resp.clicked() {
                        state.commit_preset_name();
                        state.chain.selected = Some(i);
                        state.preset_name = preset_name;
                    }
                    x += box_w;
                    if i + 1 < state.chain.slots.len() && x + 14.0 < strip.right() {
                        painter.text(
                            egui::pos2(x + 7.0, strip.center().y),
                            egui::Align2::CENTER_CENTER,
                            ">",
                            egui::FontId::proportional(11.0),
                            palette().weak_text,
                        );
                        x += 14.0;
                    }
                }
            }
            if !state.target_note.is_empty() {
                ui.weak(&state.target_note);
            }
            let inaudible = state.chain.inaudible_active_count();
            if inaudible > 0 {
                ui.colored_label(
                    if is_dark() {
                        egui::Color32::from_rgb(0xE8, 0xA0, 0x50)
                    } else {
                        egui::Color32::from_rgb(0xB0, 0x5A, 0x00)
                    },
                    format!(
                        "Only the first third-party plug-in in the chain is audible; \
                         {inaudible} further active plug-in slot(s) will be stored but not heard yet. \
                         Built-in FX in the chain are audible."
                    ),
                );
            }
            if let Some(notice) = &state.notice {
                ui.horizontal(|ui| {
                    if state.scanning() {
                        ui.spinner();
                    }
                    ui.label(notice);
                });
            }

            // Category path combo + icon row over the panes
            // (reference: folder combo left, small icons right).
            ui.horizontal(|ui| {
                let mut filter_label = state.filter.label();
                let nodes = state.category_nodes();
                ui.style_mut().visuals.widgets.inactive.bg_fill = palette().field_bg;
                ui.style_mut().visuals.widgets.hovered.bg_fill = palette().field_bg;
                egui::ComboBox::from_id_salt("chooser-category-path")
                    .selected_text(filter_label.clone())
                    .width((body_w - 120.0).max(180.0))
                    .show_ui(ui, |ui| {
                        for node in &nodes {
                            let indent = "    ".repeat(node.depth);
                            if ui
                                .selectable_value(
                                    &mut filter_label,
                                    node.filter.label(),
                                    format!("{indent}{}", node.label),
                                )
                                .changed()
                            {
                                state.filter = node.filter.clone();
                            }
                        }
                    });
                ui.style_mut().visuals.widgets.inactive.bg_fill = palette().face;
                ui.style_mut().visuals.widgets.hovered.bg_fill = palette().hover;
                let search_id = egui::Id::new("chooser-search-open");
                let mut search_open: bool =
                    ui.ctx().data(|d| d.get_temp(search_id).unwrap_or(false));
                if dlg::tool_square(ui, ph::MAGNIFYING_GLASS, "Search plug-ins", true).clicked() {
                    search_open = !search_open;
                    if !search_open {
                        state.search.clear();
                    }
                    state.search_focused = false;
                }
                ui.ctx().data_mut(|d| d.insert_temp(search_id, search_open));
                if dlg::tool_square(
                    ui,
                    ph::ARROWS_CLOCKWISE,
                    if state.scanning() {
                        "Scanning CLAP / VST3 plug-ins..."
                    } else {
                        "Scan CLAP / VST3 plug-ins (background)"
                    },
                    !state.scanning(),
                )
                .clicked()
                {
                    state.start_scan();
                }
                if search_open || !state.search.is_empty() {
                    let search = ui.add(
                        egui::TextEdit::singleline(&mut state.search)
                            .hint_text("Search plug-ins")
                            .desired_width(180.0),
                    );
                    if !state.search_focused {
                        state.search_focused = true;
                        search.request_focus();
                    }
                    // Enter adds the selected (or first visible) plug-in.
                    if search.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        if state.selected_entry.is_none() {
                            state.selected_entry = state.visible_indices().first().copied();
                        }
                        if let Some(slot) = state.add_selected() {
                            actions.push(PluginChooserAction::Added(slot));
                        }
                    }
                }
            });

            // Tree + list panes fill the height above the More fold.
            let list_h = (ui.available_height() - 34.0).clamp(140.0, 560.0);
            ui.horizontal_top(|ui| {
                // Category tree: reference nodes first, the rest folded.
                let tree_w = 168.0;
                egui::Frame::new()
                    .fill(palette().sunken)
                    .stroke(egui::Stroke::new(1.0_f32, remap(PANE_BORDER)))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(tree_w, list_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_size(egui::vec2(tree_w, list_h));
                                egui::ScrollArea::vertical()
                                    .id_salt("full-c-plugin-tree")
                                    .auto_shrink([false, false])
                                    .max_height(list_h)
                                    .show(ui, |ui| {
                                        let nodes = state.category_nodes();
                                        // Reference tree (19): Audio FX with
                                        // All/Automatable/Packaged Chains/
                                        // Built-in/Third Party/Track Optimized.
                                        let reference = [
                                            PluginFilter::All,
                                            PluginFilter::Automatable,
                                            PluginFilter::PackagedChains,
                                            PluginFilter::Builtin,
                                            PluginFilter::ThirdParty,
                                            PluginFilter::TrackOptimized,
                                        ];
                                        for node in nodes.iter().filter(|n| {
                                            n.depth == 0 || reference.contains(&n.filter)
                                        }) {
                                            let indent = "    ".repeat(node.depth);
                                            let text = format!(
                                                "{}{} {}",
                                                indent,
                                                ph::FOLDER,
                                                node.label
                                            );
                                            if ui
                                                .selectable_label(
                                                    state.filter == node.filter,
                                                    text,
                                                )
                                                .clicked()
                                            {
                                                state.filter = node.filter.clone();
                                            }
                                        }
                                        dlg::more_section(
                                            ui,
                                            "chooser-more-categories",
                                            "More categories",
                                            |ui| {
                                                for node in nodes.iter().filter(|n| {
                                                    n.depth > 0
                                                        && !reference.contains(&n.filter)
                                                }) {
                                                    let text = format!(
                                                        "{} {} ({})",
                                                        ph::FOLDER,
                                                        node.label,
                                                        node.count
                                                    );
                                                    if ui
                                                        .selectable_label(
                                                            state.filter == node.filter,
                                                            text,
                                                        )
                                                        .clicked()
                                                    {
                                                        state.filter = node.filter.clone();
                                                    }
                                                }
                                            },
                                        );
                                    });
                            },
                        );
                    });

                // Plug-in list: names only, as in the reference;
                // vendor/format/path are on the hover text.
                let list_w = (body_w - tree_w - 12.0).max(220.0);
                egui::Frame::new()
                    .fill(palette().sunken)
                    .stroke(egui::Stroke::new(1.0_f32, remap(PANE_BORDER)))
                    .show(ui, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(list_w, list_h),
                            egui::Layout::top_down(egui::Align::Min),
                            |ui| {
                                ui.set_min_size(egui::vec2(list_w, list_h));
                                egui::ScrollArea::vertical()
                                    .id_salt("full-c-plugin-list")
                                    .auto_shrink([false, false])
                                    .max_height(list_h)
                                    .show(ui, |ui| {
                                        let visible = state.visible_indices_cached();
                                        if visible.is_empty() {
                                            ui.weak(if state.scanned {
                                                "No plug-ins match."
                                            } else {
                                                "Built-ins only — scan to find CLAP/VST3."
                                            });
                                        }
                                        for i in visible {
                                            let entry = &state.entries[i];
                                            let resp = ui
                                                .selectable_label(
                                                    state.selected_entry == Some(i),
                                                    &entry.name,
                                                )
                                                .on_hover_text(format!(
                                                    "{} · {}\n{}\n{}",
                                                    entry.vendor_label(),
                                                    entry.format.label(),
                                                    entry.category_label(),
                                                    entry.path
                                                ));
                                            if resp.clicked() {
                                                state.selected_entry = Some(i);
                                            }
                                            if resp.double_clicked() {
                                                state.selected_entry = Some(i);
                                                if let Some(slot) = state.add_selected() {
                                                    actions
                                                        .push(PluginChooserAction::Added(slot));
                                                }
                                            }
                                        }
                                    });
                            },
                        );
                    });
            });

            // Selected-slot controls + preset IO, folded away.
            dlg::more_section(ui, "chooser-more", "More: selected slot and chain presets", |ui| {
                ui.weak(
                    "OK sets this track's built-in FX from the chain: removing or bypassing \
                     a built-in resets it. Cancel discards chain edits.",
                );
                let selected = state.chain.selected;
                if let Some(i) = selected.filter(|i| *i < state.chain.slots.len()) {
                    ui.horizontal(|ui| {
                        ui.label(format!("Slot {}: {}", i + 1, state.chain.slots[i].entry.name));
                        let mut bypassed = state.chain.slots[i].bypassed;
                        if ui.checkbox(&mut bypassed, "Bypass").changed() {
                            state.chain.set_bypass(i, bypassed);
                            actions.push(PluginChooserAction::BypassToggled(i, bypassed));
                        }
                        if ui
                            .add_enabled(i > 0, egui::Button::new(ph::CARET_UP))
                            .on_hover_text("Move earlier in chain")
                            .clicked()
                            && state.chain.move_slot(i, i - 1)
                        {
                            actions.push(PluginChooserAction::Moved { from: i, to: i - 1 });
                        }
                        if ui
                            .add_enabled(
                                i + 1 < state.chain.slots.len(),
                                egui::Button::new(ph::CARET_DOWN),
                            )
                            .on_hover_text("Move later in chain")
                            .clicked()
                            && state.chain.move_slot(i, i + 1)
                        {
                            actions.push(PluginChooserAction::Moved { from: i, to: i + 1 });
                        }
                    });
                    let slot_name = state.chain.slots[i].entry.name.clone();
                    let is_builtin = state.chain.slots[i].entry.format == PluginFormat::Builtin;
                    if is_builtin {
                        if let Some((label, _, lo, hi)) = builtin_param_spec(&slot_name) {
                            let mut amount = PluginChain::builtin_amount(&state.chain.slots[i]);
                            ui.horizontal(|ui| {
                                ui.label(format!("{slot_name} {label}"));
                                if super::super::gui_dialogs::classic_slider(ui, egui::Slider::new(&mut amount, lo..=hi).fixed_decimals(2))
                                    .changed()
                                {
                                    let slot = &mut state.chain.slots[i];
                                    slot.param_values.retain(|(id, _)| *id != 0);
                                    slot.param_values.push((0, amount));
                                }
                            });
                        }
                    } else {
                        ui.weak(
                            "Third-party parameters: use the plug-in editor \
                             after OK (first active plug-in only).",
                        );
                    }
                    ui.horizontal(|ui| {
                        ui.label("Preset name:");
                        ui.text_edit_singleline(&mut state.preset_name);
                        ui.weak("Applied on OK.");
                    });
                } else {
                    ui.weak("No chain slot selected.");
                }
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(
                            !state.chain.slots.is_empty(),
                            egui::Button::new(format!("{} Clear chain", ph::TRASH)),
                        )
                        .clicked()
                    {
                        state.chain.clear();
                        state.preset_name.clear();
                        actions.push(PluginChooserAction::Cleared);
                    }
                    if ui.button("Load chain preset...").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Alkali chain preset", &["json"])
                            .pick_file()
                        {
                            state.notice = Some(match std::fs::read_to_string(&path) {
                                Ok(json) => match PluginChain::from_preset_json(&json) {
                                    Ok(chain) => {
                                        state.chain = chain;
                                        state.confirm_clear_insert = false;
                                        format!("Chain preset loaded from {}", path.display())
                                    }
                                    Err(e) => format!("Could not load chain preset: {e}"),
                                },
                                Err(e) => format!("Could not read chain preset: {e}"),
                            });
                        }
                    }
                });
                for error in state.errors.iter().take(3) {
                    ui.weak(format!("Scan: {error}"));
                }
            });
        });

        // Right button rail (reference order).
        ui.vertical(|ui| {
            ui.set_width(rail_w);
            // Only warn once OK has actually asked (empty chain at
            // open needs no confirmation and reads plain OK).
            let ok_label = if state
                .notice
                .as_deref()
                .is_some_and(|n| n.starts_with("Chain is empty"))
            {
                "OK — clear?"
            } else {
                "OK"
            };
            if dlg::dialog_button(ui, ok_label).clicked() {
                if state.chain.slots.is_empty() && !state.confirm_clear_insert {
                    state.confirm_clear_insert = true;
                    state.notice = Some(
                        "Chain is empty: OK will clear this track's insert and built-in FX. \
                         Click OK again to confirm."
                            .into(),
                    );
                } else {
                    state.commit_preset_name();
                    actions.push(PluginChooserAction::ApplyToTrack);
                }
            }
            if dlg::dialog_button(ui, "Cancel").clicked() {
                actions.push(PluginChooserAction::Close);
            }
            ui.add_space(10.0);
            if dlg::dialog_button_enabled(ui, state.selected_entry.is_some(), "Add").clicked() {
                if let Some(slot) = state.add_selected() {
                    actions.push(PluginChooserAction::Added(slot));
                }
            }
            let selected = state.chain.selected;
            if dlg::dialog_button_enabled(ui, selected.is_some(), "Remove").clicked() {
                if let Some(i) = selected {
                    state.chain.remove(i);
                    state.confirm_clear_insert = false;
                    state.preset_name = state
                        .chain
                        .selected
                        .and_then(|s| state.chain.slots.get(s))
                        .map(|s| s.preset_name.clone())
                        .unwrap_or_default();
                    actions.push(PluginChooserAction::Removed(i));
                }
            }
            if dlg::dialog_button_enabled(ui, !state.chain.slots.is_empty(), "Save As...")
                .clicked()
            {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Alkali chain preset", &["json"])
                    .set_file_name("chain.json")
                    .save_file()
                {
                    state.notice = Some(match std::fs::write(&path, state.chain.preset_json()) {
                        Ok(()) => format!("Chain preset saved to {}", path.display()),
                        Err(e) => format!("Could not save chain preset: {e}"),
                    });
                }
            }
        });
    });
    actions
}

// ---------------------------------------------------------------------------
// Soft synth properties (reference 20)
// ---------------------------------------------------------------------------

/// The 128 Roland GS (SC-55 compatible) program names, index = program number.
pub(crate) const GM_PROGRAMS: [&str; 128] = [
    "Piano 1",
    "Piano 2",
    "Piano 3",
    "Honky-tonk",
    "E.Piano 1",
    "E.Piano 2",
    "Harpsichord",
    "Clav.",
    "Celesta",
    "Glockenspiel",
    "Music Box",
    "Vibraphone",
    "Marimba",
    "Xylophone",
    "Tubular Bells",
    "Dulcimer",
    "Drawbar Organ",
    "Percussive Organ",
    "Rock Organ",
    "Church Organ",
    "Reed Organ",
    "Accordion",
    "Harmonica",
    "Tango Accordion",
    "Nylon Guitar",
    "Steel Guitar",
    "Jazz Guitar",
    "Clean Guitar",
    "Muted Guitar",
    "Overdrive Guitar",
    "Distortion Guitar",
    "Guitar Harmonics",
    "Acoustic Bass",
    "Fingered Bass",
    "Picked Bass",
    "Fretless Bass",
    "Slap Bass 1",
    "Slap Bass 2",
    "Synth Bass 1",
    "Synth Bass 2",
    "Violin",
    "Viola",
    "Cello",
    "Contrabass",
    "Tremolo Strings",
    "Pizzicato Strings",
    "Orchestral Harp",
    "Timpani",
    "String Ensemble 1",
    "String Ensemble 2",
    "Synth Strings 1",
    "Synth Strings 2",
    "Choir Aahs",
    "Voice Oohs",
    "Synth Voice",
    "Orchestra Hit",
    "Trumpet",
    "Trombone",
    "Tuba",
    "Muted Trumpet",
    "French Horn",
    "Brass Section",
    "Synth Brass 1",
    "Synth Brass 2",
    "Soprano Sax",
    "Alto Sax",
    "Tenor Sax",
    "Baritone Sax",
    "Oboe",
    "English Horn",
    "Bassoon",
    "Clarinet",
    "Piccolo",
    "Flute",
    "Recorder",
    "Pan Flute",
    "Bottle Blow",
    "Shakuhachi",
    "Whistle",
    "Ocarina",
    "Square Wave",
    "Saw Wave",
    "Calliope",
    "Chiff",
    "Charang",
    "Voice",
    "Fifths",
    "Bass + Lead",
    "New Age",
    "Warm",
    "Polysynth",
    "Choir",
    "Bowed",
    "Metallic",
    "Halo",
    "Sweep",
    "Rain",
    "Soundtrack",
    "Crystal",
    "Atmosphere",
    "Brightness",
    "Goblins",
    "Echoes",
    "Sci-Fi",
    "Sitar",
    "Banjo",
    "Shamisen",
    "Koto",
    "Kalimba",
    "Bagpipe",
    "Fiddle",
    "Shanai",
    "Tinkle Bell",
    "Agogo",
    "Steel Drums",
    "Woodblock",
    "Taiko",
    "Melodic Tom",
    "Synth Drum",
    "Reverse Cymbal",
    "Guitar Fret Noise",
    "Breath Noise",
    "Seashore",
    "Bird Tweet",
    "Telephone Ring",
    "Helicopter",
    "Applause",
    "Gunshot",
];

/// GM family (8 programs each) for a program number.
pub(crate) fn gm_family(program: u8) -> &'static str {
    const FAMILIES: [&str; 16] = [
        "Piano",
        "Chromatic Percussion",
        "Organ",
        "Guitar",
        "Bass",
        "Strings",
        "Ensemble",
        "Brass",
        "Reed",
        "Pipe",
        "Synth Lead",
        "Synth Pad",
        "Synth Effects",
        "Ethnic",
        "Percussive",
        "Sound Effects",
    ];
    FAMILIES[(program.min(127) / 8) as usize]
}

pub(crate) fn gm_program_name(program: u8) -> &'static str {
    GM_PROGRAMS[program.min(127) as usize]
}

pub(crate) fn is_black_key(pitch: u8) -> bool {
    matches!(pitch % 12, 1 | 3 | 6 | 8 | 10)
}

/// "C4", "F#3", … (middle C = C4 = 60).
pub(crate) fn note_name(pitch: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[(pitch % 12) as usize], pitch as i32 / 12 - 1)
}

/// Soft-synth voice state for one MIDI track.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SoftSynthState {
    /// DLS/SF2 path; empty = built-in synth.
    pub soundfont_path: String,
    pub bank_msb: u8,
    pub bank_lsb: u8,
    pub program: u8,
    /// Linear volume 0.0..=1.5 (matches track volume).
    pub volume: f32,
    /// -1.0 (left) ..= 1.0 (right).
    pub pan: f32,
    /// MIDI channel 0..=15.
    pub channel: u8,
    /// Base octave of the audition keyboard (4 = starts at middle C).
    pub octave: u8,
    pub velocity: u8,
    /// Note currently held on the audition keyboard, if any.
    pub pressed_note: Option<u8>,
}

impl Default for SoftSynthState {
    fn default() -> Self {
        Self {
            soundfont_path: String::new(),
            bank_msb: 0,
            bank_lsb: 0,
            program: 0,
            volume: 0.5,
            pan: 0.0,
            channel: 0,
            octave: 4,
            velocity: 100,
            pressed_note: None,
        }
    }
}

impl SoftSynthState {
    pub(crate) fn sanitize(&mut self) {
        self.bank_msb = self.bank_msb.min(127);
        self.bank_lsb = self.bank_lsb.min(127);
        self.program = self.program.min(127);
        self.volume = clamp_finite(self.volume, 0.0, 1.5);
        self.pan = clamp_finite(self.pan, -1.0, 1.0);
        self.channel = self.channel.min(15);
        self.octave = self.octave.clamp(0, 8);
        self.velocity = self.velocity.clamp(1, 127);
    }

    /// 14-bit bank number (MSB is the high 7 bits).
    pub(crate) fn bank(&self) -> u16 {
        ((self.bank_msb as u16) << 7) | self.bank_lsb as u16
    }

    pub(crate) fn set_bank(&mut self, bank: u16) {
        self.bank_msb = ((bank >> 7) & 0x7F) as u8;
        self.bank_lsb = (bank & 0x7F) as u8;
    }

    pub(crate) fn program_name(&self) -> &'static str {
        gm_program_name(self.program)
    }

    /// Step the program, wrapping at both ends; returns the new program.
    pub(crate) fn step_program(&mut self, delta: i32) -> u8 {
        self.program = (self.program as i32 + delta).rem_euclid(128) as u8;
        self.program
    }

    /// First note of the audition keyboard.
    pub(crate) fn base_note(&self) -> u8 {
        ((self.octave as u16 + 1) * 12).min(127) as u8
    }

    pub(crate) fn from_track(track: &Track) -> Self {
        let mut state = Self {
            soundfont_path: track.soundfont.clone(),
            volume: track.volume,
            pan: env_at(&track.pan_env, 0.0, 0.0),
            channel: track.midi_channel.clamp(0, 15) as u8,
            ..Self::default()
        };
        state.bank_msb = track.synth_bank_msb.min(127);
        state.bank_lsb = track.synth_bank_lsb.min(127);
        state.program = track.synth_program.min(127);
        // Older projects persisted bank only as CC 0/32 at beat 0;
        // honour those when the dedicated fields are still zero.
        for &(beat, controller, value, _) in &track.cc_events {
            if beat.abs() < 0.01 {
                match controller {
                    0 if state.bank_msb == 0 => state.bank_msb = value.min(127),
                    32 if state.bank_lsb == 0 => state.bank_lsb = value.min(127),
                    _ => {}
                }
            }
        }
        state.sanitize();
        state
    }

    /// Write the voice back to a track. Soundfont, volume, channel,
    /// bank and program persist in dedicated track fields; pan persists
    /// as the beat-0 pan-envelope point, and bank is also mirrored as
    /// CC 0/32 events at beat 0 so MIDI export carries it.
    pub(crate) fn apply_to_track(&self, track: &mut Track) {
        let mut state = self.clone();
        state.sanitize();
        track.synth_bank_msb = state.bank_msb;
        track.synth_bank_lsb = state.bank_lsb;
        track.synth_program = state.program;
        track.soundfont = state.soundfont_path.clone();
        track.volume = state.volume;
        track.midi_channel = state.channel as i32;
        if state.pan.abs() > f32::EPSILON || !track.pan_env.is_empty() {
            set_env_point(&mut track.pan_env, 0.0, state.pan);
        }
        track.cc_events.retain(|&(beat, controller, _, channel)| {
            !(beat.abs() < 0.01 && matches!(controller, 0 | 32) && channel == state.channel)
        });
        if state.bank() != 0 {
            track
                .cc_events
                .push((0.0, 0, state.bank_msb, state.channel));
            track
                .cc_events
                .push((0.0, 32, state.bank_lsb, state.channel));
            track
                .cc_events
                .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        }
    }
}

/// Which piano key (if any) is under `pos` in a strip of `octaves`
/// octaves starting at `base_note`. Black keys win over white keys.
pub(crate) fn piano_key_at(
    rect: egui::Rect,
    pos: egui::Pos2,
    base_note: u8,
    octaves: u8,
) -> Option<u8> {
    if !rect.contains(pos) || octaves == 0 {
        return None;
    }
    let notes: Vec<u8> = (0..octaves as u16 * 12)
        .filter_map(|i| u8::try_from(base_note as u16 + i).ok())
        .collect();
    let whites: Vec<u8> = notes
        .iter()
        .copied()
        .filter(|n| !is_black_key(*n))
        .collect();
    if whites.is_empty() {
        return None;
    }
    let white_w = rect.width() / whites.len() as f32;
    // Black keys occupy the top 62% and straddle white-key boundaries.
    if pos.y <= rect.top() + rect.height() * 0.62 {
        for &note in notes.iter().filter(|n| is_black_key(**n)) {
            // Boundary after the white key below this black key.
            let below = whites.iter().filter(|w| **w < note).count();
            let cx = rect.left() + below as f32 * white_w;
            let half = white_w * 0.32;
            if (pos.x - cx).abs() <= half {
                return Some(note);
            }
        }
    }
    let index = ((pos.x - rect.left()) / white_w) as usize;
    whites.get(index.min(whites.len() - 1)).copied()
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SynthAction {
    NoteOn {
        note: u8,
        velocity: u8,
    },
    NoteOff {
        note: u8,
    },
    ProgramChanged(u8),
    BankChanged(u16),
    SoundfontChanged(String),
    /// Volume/pan/channel edited (apply to track, no undo needed).
    MixerChanged,
}

/// Draw the audition piano strip (2 octaves from the state's base note).
/// Pressing/dragging emits note on/off actions; releasing emits note-off.
pub(crate) fn piano_strip_ui(ui: &mut egui::Ui, state: &mut SoftSynthState) -> Vec<SynthAction> {
    let mut actions = Vec::new();
    let width = ui.available_width().max(280.0);
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, 84.0), egui::Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let base = state.base_note();
    let octaves = 2u8;
    let whites: Vec<u8> = (0..octaves as u16 * 12)
        .filter_map(|i| u8::try_from(base as u16 + i).ok())
        .filter(|n| !is_black_key(*n))
        .collect();
    let white_w = rect.width() / whites.len().max(1) as f32;
    for (i, &note) in whites.iter().enumerate() {
        let key = egui::Rect::from_min_size(
            egui::pos2(rect.left() + i as f32 * white_w, rect.top()),
            egui::vec2(white_w, rect.height()),
        );
        let fill = if state.pressed_note == Some(note) {
            egui::Color32::from_rgb(0x89, 0xBD, 0xE6)
        } else if is_dark() {
            egui::Color32::from_gray(0x3C)
        } else {
            egui::Color32::WHITE
        };
        painter.rect_filled(key, 0.0, fill);
        painter.rect_stroke(
            key,
            0.0,
            egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
            egui::StrokeKind::Inside,
        );
        if note % 12 == 0 {
            painter.text(
                egui::pos2(key.center().x, rect.bottom() - 4.0),
                egui::Align2::CENTER_BOTTOM,
                note_name(note),
                egui::FontId::proportional(10.0),
                remap(egui::Color32::from_gray(90)),
            );
        }
    }
    for i in 0..octaves as u16 * 12 {
        let Ok(note) = u8::try_from(base as u16 + i) else {
            continue;
        };
        if !is_black_key(note) {
            continue;
        }
        let below = whites.iter().filter(|w| **w < note).count();
        let cx = rect.left() + below as f32 * white_w;
        let key = egui::Rect::from_min_size(
            egui::pos2(cx - white_w * 0.32, rect.top()),
            egui::vec2(white_w * 0.64, rect.height() * 0.62),
        );
        let fill = if state.pressed_note == Some(note) {
            egui::Color32::from_rgb(0x30, 0x60, 0xA0)
        } else {
            egui::Color32::from_gray(25)
        };
        painter.rect_filled(key, 0.0, fill);
    }

    let pointer_note = resp
        .interact_pointer_pos()
        .and_then(|pos| piano_key_at(rect, pos, base, octaves));
    if resp.is_pointer_button_down_on() {
        if pointer_note != state.pressed_note {
            if let Some(old) = state.pressed_note.take() {
                actions.push(SynthAction::NoteOff { note: old });
            }
            if let Some(note) = pointer_note {
                state.pressed_note = Some(note);
                actions.push(SynthAction::NoteOn {
                    note,
                    velocity: state.velocity,
                });
            }
        }
    } else if let Some(old) = state.pressed_note.take() {
        actions.push(SynthAction::NoteOff { note: old });
    }
    actions
}

/// Soft synth properties body (reference 20): synth name header with
/// Edit button, Voice set combo, and the Available voices table
/// (Type / Patch name / Patch # / Bank MSB / Bank LSB). Bank,
/// channel, volume/pan and the audition keyboard fold into a closed
/// More section (the Edit button opens it).
pub(crate) fn soft_synth_ui(
    ui: &mut egui::Ui,
    state: &mut SoftSynthState,
    synth_name: &str,
) -> Vec<SynthAction> {
    use super::super::gui_dialogs as dlg;
    dlg::style_dialog_ui(ui);
    let mut actions = Vec::new();
    let more_id = egui::Id::new("soft-synth-more-open");
    let mut more_open: bool = ui.ctx().data(|d| d.get_temp(more_id).unwrap_or(false));

    // Header: chip + synth name left, Edit button right.
    ui.horizontal(|ui| {
        let (chip, _) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::hover());
        let painter = ui.painter_at(chip);
        painter.rect_filled(
            chip,
            egui::CornerRadius::ZERO,
            egui::Color32::from_rgb(0x8A, 0x3B, 0x3B),
        );
        painter.text(
            chip.center(),
            egui::Align2::CENTER_CENTER,
            ph::PIANO_KEYS,
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        ui.label(egui::RichText::new(synth_name).size(12.0));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if dlg::dialog_button(ui, "Edit Soft Synth...").clicked() {
                more_open = !more_open;
            }
            if dlg::tool_square(ui, ph::CARET_DOWN, "Next patch", true).clicked() {
                actions.push(SynthAction::ProgramChanged(state.step_program(1)));
            }
            if dlg::tool_square(ui, ph::CARET_UP, "Previous patch", true).clicked() {
                actions.push(SynthAction::ProgramChanged(state.step_program(-1)));
            }
        });
    });
    ui.separator();

    // Voice set row: combo + browse/clear icons.
    ui.horizontal(|ui| {
        ui.label("Voice set:");
        let shown = if state.soundfont_path.is_empty() {
            "Built-in synth (16 bit)".to_string()
        } else {
            std::path::Path::new(&state.soundfont_path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| state.soundfont_path.clone())
        };
        ui.style_mut().visuals.widgets.inactive.bg_fill = palette().field_bg;
        ui.style_mut().visuals.widgets.hovered.bg_fill = palette().field_bg;
        egui::ComboBox::from_id_salt("synth-voice-set")
            .selected_text(shown)
            .width((ui.available_width() - 130.0).clamp(160.0, 340.0))
            .show_ui(ui, |ui| {
                if ui
                    .selectable_label(state.soundfont_path.is_empty(), "Built-in synth (16 bit)")
                    .clicked()
                    && !state.soundfont_path.is_empty()
                {
                    state.soundfont_path.clear();
                    actions.push(SynthAction::SoundfontChanged(String::new()));
                }
                if !state.soundfont_path.is_empty() {
                    let _ = ui.selectable_label(true, &state.soundfont_path);
                }
            });
        ui.style_mut().visuals.widgets.inactive.bg_fill = palette().face;
        ui.style_mut().visuals.widgets.hovered.bg_fill = palette().hover;
        if dlg::tool_square(
            ui,
            ph::FOLDER_OPEN,
            "Browse for a soundfont (.sf2/.dls)...",
            true,
        )
        .clicked()
        {
            if let Some(picked) = rfd::FileDialog::new()
                .add_filter("Soundfont", &["sf2", "dls"])
                .pick_file()
            {
                state.soundfont_path = picked.to_string_lossy().into_owned();
                actions.push(SynthAction::SoundfontChanged(state.soundfont_path.clone()));
            }
        }
        if dlg::tool_square(
            ui,
            ph::X,
            "Clear voice set (use built-in synth)",
            !state.soundfont_path.is_empty(),
        )
        .clicked()
        {
            state.soundfont_path.clear();
            actions.push(SynthAction::SoundfontChanged(String::new()));
        }
    });

    ui.label("Available voices:");
    // Table with reference column widths; Patch name flexes.
    let table_h = (ui.available_height() - if more_open { 260.0 } else { 96.0 }).clamp(90.0, 300.0);
    let total_w = ui.available_width();
    let cols = [
        64.0,
        (total_w - 64.0 - 62.0 - 72.0 - 72.0).max(110.0),
        62.0,
        72.0,
        72.0,
    ];
    dlg::sunken_field(ui, |ui| {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (i, head) in ["Type", "Patch name", "Patch #", "Bank MSB", "Bank LSB"]
                .iter()
                .enumerate()
            {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(cols[i], 16.0), egui::Sense::hover());
                let painter = ui.painter_at(rect);
                painter.rect_filled(rect, egui::CornerRadius::ZERO, palette().face);
                painter.rect_stroke(
                    rect,
                    egui::CornerRadius::ZERO,
                    egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
                    egui::StrokeKind::Inside,
                );
                painter.text(
                    egui::pos2(rect.left() + 4.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    head,
                    egui::FontId::proportional(11.0),
                    palette().text,
                );
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("full-c-synth-voices")
            .max_height(table_h)
            .show(ui, |ui| {
                for (program, name) in GM_PROGRAMS.iter().enumerate() {
                    let program = program as u8;
                    let selected = state.program == program;
                    let mut clicked = false;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let cells = [
                            format!("{} Voice", ph::SPEAKER_HIGH),
                            name.to_string(),
                            program.to_string(),
                            state.bank_msb.to_string(),
                            state.bank_lsb.to_string(),
                        ];
                        for (i, cell) in cells.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(cols[i], 15.0),
                                egui::Sense::click(),
                            );
                            let painter = ui.painter_at(rect);
                            if selected {
                                painter.rect_filled(
                                    rect,
                                    egui::CornerRadius::ZERO,
                                    palette().selection_soft,
                                );
                            }
                            painter.line_segment(
                                [rect.right_top(), rect.right_bottom()],
                                egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(0xD8))),
                            );
                            let clip = painter.with_clip_rect(rect);
                            clip.text(
                                egui::pos2(rect.left() + 4.0, rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                cell,
                                egui::FontId::proportional(11.0),
                                palette().text,
                            );
                            if resp.clicked() {
                                clicked = true;
                            }
                        }
                    });
                    if clicked && !selected {
                        state.program = program;
                        actions.push(SynthAction::ProgramChanged(program));
                    }
                }
            });
    });
    ui.weak(format!(
        "{} — {} (bank {})",
        state.program,
        state.program_name(),
        state.bank()
    ));

    // Superset controls, folded (Edit Soft Synth... toggles).
    let header = egui::CollapsingHeader::new(
        egui::RichText::new("More: bank, channel, volume, audition keyboard").size(11.0),
    )
    .id_salt("soft-synth-more")
    .open(Some(more_open));
    let shown = header.show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label("Voice set path:");
            let mut path = state.soundfont_path.clone();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut path)
                        .hint_text("Built-in synth (or .sf2/.dls path)")
                        .desired_width(280.0),
                )
                .changed()
            {
                state.soundfont_path = path.clone();
                actions.push(SynthAction::SoundfontChanged(path));
            }
        });
        ui.horizontal(|ui| {
            ui.label("Bank MSB");
            let mut msb = state.bank_msb as i32;
            if ui
                .add(egui::DragValue::new(&mut msb).range(0..=127))
                .changed()
            {
                state.bank_msb = msb as u8;
                actions.push(SynthAction::BankChanged(state.bank()));
            }
            ui.label("Bank LSB");
            let mut lsb = state.bank_lsb as i32;
            if ui
                .add(egui::DragValue::new(&mut lsb).range(0..=127))
                .changed()
            {
                state.bank_lsb = lsb as u8;
                actions.push(SynthAction::BankChanged(state.bank()));
            }
            ui.label("Channel");
            let mut channel = state.channel as i32 + 1;
            if ui
                .add(egui::DragValue::new(&mut channel).range(1..=16))
                .changed()
            {
                state.channel = (channel - 1) as u8;
                actions.push(SynthAction::MixerChanged);
            }
        });
        if super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.volume, 0.0..=1.5).text("Volume"),
        )
        .changed()
        {
            actions.push(SynthAction::MixerChanged);
        }
        if super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.pan, -1.0..=1.0).text("Pan"),
        )
        .changed()
        {
            actions.push(SynthAction::MixerChanged);
        }
        ui.horizontal(|ui| {
            ui.label("Keyboard octave");
            let mut octave = state.octave as i32;
            if ui
                .add(egui::DragValue::new(&mut octave).range(0..=8))
                .changed()
            {
                state.octave = octave as u8;
            }
            ui.label("Velocity");
            let mut velocity = state.velocity as i32;
            if ui
                .add(egui::DragValue::new(&mut velocity).range(1..=127))
                .changed()
            {
                state.velocity = velocity as u8;
            }
            ui.weak("Click/drag the keys to audition.");
        });
        actions.extend(piano_strip_ui(ui, state));
    });
    // CollapsingHeader with .open(Some(..)) is controlled: track the
    // header click ourselves so Edit and the header stay in sync.
    if shown.header_response.clicked() {
        more_open = !more_open;
    }
    ui.ctx().data_mut(|d| d.insert_temp(more_id, more_open));
    state.sanitize();
    actions
}

// ---------------------------------------------------------------------------
// Surround panner (reference 21)
// ---------------------------------------------------------------------------

/// One surround automation keyframe: position + LFE send at a beat.
/// x: -1 left .. 1 right; y: -1 front .. 1 rear; lfe: 0..=1.5.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct SurroundKeyframe {
    pub beat: f32,
    pub x: f32,
    pub y: f32,
    pub lfe: f32,
}

/// Per-speaker linear gains for a 5.1 placement (order L, R, C, LFE,
/// Ls, Rs — the channel order of the existing 5.1 render).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct SurroundGains {
    pub l: f32,
    pub r: f32,
    pub c: f32,
    pub lfe: f32,
    pub ls: f32,
    pub rs: f32,
}

impl SurroundGains {
    pub(crate) fn as_array(self) -> [f32; 6] {
        [self.l, self.r, self.c, self.lfe, self.ls, self.rs]
    }
}

/// Constant-power surround pan law, matching `render_surround` in
/// `gui.rs`: front/rear and left/right split by square root, centre
/// from front-centre proximity scaled by `center` (0..=1, default
/// render uses 0.7), corners boosted by √2 so front-centre puts unity
/// in both L and R and a hard corner reaches √2 — exactly as the
/// existing render does — LFE passed through (clamped 0..=1.5).
pub(crate) fn surround_gains(x: f32, y: f32, lfe: f32, center: f32) -> SurroundGains {
    let x = clamp_finite(x, -1.0, 1.0);
    let y = clamp_finite(y, -1.0, 1.0);
    let front = ((1.0 - y) / 2.0).sqrt();
    let rear = ((1.0 + y) / 2.0).sqrt();
    let left = ((1.0 - x) / 2.0).sqrt();
    let right = ((1.0 + x) / 2.0).sqrt();
    let boost = std::f32::consts::SQRT_2;
    SurroundGains {
        l: front * left * boost,
        r: front * right * boost,
        c: front * (1.0 - x.abs()) * clamp_finite(center, 0.0, 1.0),
        lfe: clamp_finite(lfe, 0.0, 1.5),
        ls: rear * left * boost,
        rs: rear * right * boost,
    }
}

/// Gain in dB for display; silence reads as `-Inf`.
pub(crate) fn gain_db_label(gain: f32) -> String {
    if gain <= 0.001 {
        "-Inf".into()
    } else {
        format!("{:.1}", 20.0 * gain.log10())
    }
}

/// 5.1 speaker positions in XY-pad coordinates (x right, y rear),
/// in render channel order.
pub(crate) const SPEAKERS_5_1: [(&str, f32, f32); 6] = [
    ("L", -0.78, -0.78),
    ("R", 0.78, -0.78),
    ("C", 0.0, -0.82),
    ("LFE", 0.45, -0.55),
    ("Ls", -0.78, 0.76),
    ("Rs", 0.78, 0.76),
];

/// Surround panner state for one track.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SurroundState {
    pub x: f32,
    pub y: f32,
    pub lfe: f32,
    /// Centre-channel amount 0..=1 (reference "Center:" slider).
    pub center: f32,
    /// 0 = linear keyframe interpolation, 1 = fully smoothed (cosine).
    pub smoothness: f32,
    pub keyframes: Vec<SurroundKeyframe>,
    pub selected: Option<usize>,
}

impl Default for SurroundState {
    fn default() -> Self {
        Self {
            x: 0.0,
            y: -1.0,
            lfe: 0.8,
            center: 0.7,
            smoothness: 1.0,
            keyframes: Vec::new(),
            selected: None,
        }
    }
}

impl SurroundState {
    fn sort_keyframes(&mut self) {
        self.keyframes.sort_by(|a, b| {
            a.beat
                .partial_cmp(&b.beat)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
    }

    /// Add (or replace, within 0.01 beat) a keyframe from the current
    /// pad position. Returns its index after sorting.
    pub(crate) fn add_keyframe(&mut self, beat: f32) -> usize {
        let beat = finite_or(beat, 0.0).max(0.0);
        let key = SurroundKeyframe {
            beat,
            x: clamp_finite(self.x, -1.0, 1.0),
            y: clamp_finite(self.y, -1.0, 1.0),
            lfe: clamp_finite(self.lfe, 0.0, 1.5),
        };
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|k| (k.beat - beat).abs() < 0.01)
        {
            *existing = key;
        } else {
            self.keyframes.push(key);
            self.sort_keyframes();
        }
        let index = self
            .keyframes
            .iter()
            .position(|k| (k.beat - beat).abs() < 0.01)
            .unwrap_or(0);
        self.selected = Some(index);
        index
    }

    /// Move a keyframe in time and/or position; selection follows it.
    pub(crate) fn move_keyframe(&mut self, index: usize, beat: f32, x: f32, y: f32) -> bool {
        let Some(key) = self.keyframes.get_mut(index) else {
            return false;
        };
        key.beat = finite_or(beat, key.beat).max(0.0);
        key.x = clamp_finite(x, -1.0, 1.0);
        key.y = clamp_finite(y, -1.0, 1.0);
        let beat = key.beat;
        self.sort_keyframes();
        self.selected = self.keyframes.iter().position(|k| k.beat == beat);
        true
    }

    pub(crate) fn delete_keyframe(&mut self, index: usize) -> Option<SurroundKeyframe> {
        if index >= self.keyframes.len() {
            return None;
        }
        let key = self.keyframes.remove(index);
        self.selected = match self.selected {
            Some(s) if s == index => {
                if self.keyframes.is_empty() {
                    None
                } else {
                    Some(index.min(self.keyframes.len() - 1))
                }
            }
            Some(s) if s > index => Some(s - 1),
            other => other,
        };
        Some(key)
    }

    /// Delete the keyframe nearest `beat` within `tolerance` beats.
    pub(crate) fn delete_keyframe_at(&mut self, beat: f32, tolerance: f32) -> bool {
        let nearest = self
            .keyframes
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                (a.beat - beat)
                    .abs()
                    .partial_cmp(&(b.beat - beat).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .filter(|(_, k)| (k.beat - beat).abs() <= tolerance)
            .map(|(i, _)| i);
        match nearest {
            Some(i) => self.delete_keyframe(i).is_some(),
            None => false,
        }
    }

    pub(crate) fn clear_keyframes(&mut self) {
        self.keyframes.clear();
        self.selected = None;
    }

    /// Interpolated (x, y, lfe) at a beat. With no keyframes this is the
    /// static pad position; ends hold. Smoothness blends the linear
    /// ramp toward a cosine (smoothstep) ramp.
    pub(crate) fn position_at(&self, beat: f32) -> (f32, f32, f32) {
        let keys = &self.keyframes;
        if keys.is_empty() {
            return (self.x, self.y, self.lfe);
        }
        if beat <= keys[0].beat {
            let k = keys[0];
            return (k.x, k.y, k.lfe);
        }
        for w in keys.windows(2) {
            if beat <= w[1].beat {
                let span = (w[1].beat - w[0].beat).max(1e-6);
                let t = ((beat - w[0].beat) / span).clamp(0.0, 1.0);
                let smooth = 0.5 - 0.5 * (t * std::f32::consts::PI).cos();
                let mix = t + (smooth - t) * clamp_finite(self.smoothness, 0.0, 1.0);
                return (
                    w[0].x + (w[1].x - w[0].x) * mix,
                    w[0].y + (w[1].y - w[0].y) * mix,
                    w[0].lfe + (w[1].lfe - w[0].lfe) * mix,
                );
            }
        }
        let k = keys[keys.len() - 1];
        (k.x, k.y, k.lfe)
    }

    pub(crate) fn gains_at(&self, beat: f32) -> SurroundGains {
        let (x, y, lfe) = self.position_at(beat);
        surround_gains(x, y, lfe, self.center)
    }

    /// Merge a track's three surround envelopes into one keyframe list
    /// (union of beats; each axis sampled from its own envelope).
    pub(crate) fn from_track(track: &Track) -> Self {
        let mut beats: Vec<f32> = track
            .surround_env
            .iter()
            .chain(track.surround_y_env.iter())
            .chain(track.lfe_env.iter())
            .map(|p| p.0)
            .collect();
        beats.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        beats.dedup_by(|a, b| (*a - *b).abs() < 0.01);
        Self {
            x: track.surround_x,
            y: track.surround_y,
            lfe: track.lfe_gain,
            center: clamp_finite(track.surround_center, 0.0, 1.0),
            smoothness: clamp_finite(track.surround_smoothness, 0.0, 1.0),
            keyframes: beats
                .iter()
                .map(|&beat| SurroundKeyframe {
                    beat,
                    x: env_at(&track.surround_env, beat, track.surround_x),
                    y: env_at(&track.surround_y_env, beat, track.surround_y),
                    lfe: env_at(&track.lfe_env, beat, track.lfe_gain),
                })
                .collect(),
            ..Self::default()
        }
    }

    /// Write position, centre, smoothness and keyframes back to the
    /// track's surround fields and envelopes.
    pub(crate) fn apply_to_track(&self, track: &mut Track) {
        track.surround_center = clamp_finite(self.center, 0.0, 1.0);
        track.surround_smoothness = clamp_finite(self.smoothness, 0.0, 1.0);
        track.surround_x = clamp_finite(self.x, -1.0, 1.0);
        track.surround_y = clamp_finite(self.y, -1.0, 1.0);
        track.lfe_gain = clamp_finite(self.lfe, 0.0, 1.5);
        track.surround_env = self
            .keyframes
            .iter()
            .map(|k| super::super::EnvPoint::new(k.beat, k.x))
            .collect();
        track.surround_y_env = self
            .keyframes
            .iter()
            .map(|k| super::super::EnvPoint::new(k.beat, k.y))
            .collect();
        track.lfe_env = self
            .keyframes
            .iter()
            .map(|k| super::super::EnvPoint::new(k.beat, k.lfe))
            .collect();
    }
}

/// Map pad coordinates (-1..=1, y front..rear) into a rect.
fn pad_pos(rect: egui::Rect, x: f32, y: f32) -> egui::Pos2 {
    egui::pos2(
        rect.left() + (clamp_finite(x, -1.0, 1.0) + 1.0) / 2.0 * rect.width(),
        rect.top() + (clamp_finite(y, -1.0, 1.0) + 1.0) / 2.0 * rect.height(),
    )
}

/// Draw the 5.1 speaker layout inside `rect` as in the reference:
/// blue speaker cones in grey arcs at the corners and top centre,
/// each with its dB value. Cone size/brightness follows the gain.
/// The LFE has no cone in the reference (it is the header toggle).
pub(crate) fn draw_speaker_layout(painter: &egui::Painter, rect: egui::Rect, gains: SurroundGains) {
    let values = gains.as_array();
    for (i, (_label, x, y)) in SPEAKERS_5_1.iter().enumerate() {
        if i == 3 {
            continue; // LFE: header toggle, no cone
        }
        let centre = pad_pos(rect, *x, *y);
        let gain = values[i].clamp(0.0, 1.5);
        // Grey arc disc behind the cone.
        let disc_r = 26.0;
        painter.circle_filled(centre, disc_r, remap(egui::Color32::from_gray(0xE2)));
        // Speaker cone pointing toward the pad centre.
        let dir = (rect.center() - centre).normalized();
        let perp = egui::vec2(-dir.y, dir.x);
        let size = 9.0 + gain * 7.0;
        let tip = centre + dir * size;
        let base_a = centre - dir * (size * 0.55) + perp * (size * 0.8);
        let base_b = centre - dir * (size * 0.55) - perp * (size * 0.8);
        let shade = (110.0 + gain * 120.0).min(255.0) as u8;
        painter.add(egui::Shape::convex_polygon(
            vec![tip, base_a, base_b],
            egui::Color32::from_rgb(0x30, 0x50, shade),
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0x20, 0x30, 0x80)),
        ));
        painter.circle_filled(
            centre - dir * (size * 0.55),
            3.0,
            egui::Color32::from_rgb(0x20, 0x30, 0x80),
        );
        // dB value under front speakers, above rear ones.
        // Front labels sit under the disc; rear labels inside it,
        // clear of the pad edge and caption.
        let (label_pos, align) = if *y < 0.0 {
            (
                centre + egui::vec2(0.0, disc_r - 4.0),
                egui::Align2::CENTER_TOP,
            )
        } else {
            (
                centre + egui::vec2(0.0, disc_r - 12.0),
                egui::Align2::CENTER_CENTER,
            )
        };
        painter.text(
            label_pos,
            align,
            gain_db_label(values[i]),
            egui::FontId::proportional(10.0),
            palette().text,
        );
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SurroundAction {
    PositionChanged,
    KeyframeAdded(f32),
    KeyframeMoved(usize),
    KeyframeDeleted(usize),
    Cleared,
    LfeChanged,
}

/// Surround panner body (reference 21): track header with LFE
/// toggle, square XY pad with speaker cones and dashed grid,
/// "Add Channels (0 dB Center)" caption, Center and Smoothness
/// sliders. LFE send, numeric position and the keyframe list fold
/// into a closed More section.
pub(crate) fn surround_panner_ui(
    ui: &mut egui::Ui,
    state: &mut SurroundState,
    cursor_beat: f32,
    track_name: &str,
) -> Vec<SurroundAction> {
    use super::super::gui_dialogs as dlg;
    dlg::style_dialog_ui(ui);
    let mut actions = Vec::new();
    let lfe_id = egui::Id::new("surround-lfe-open");
    let mut lfe_open: bool = ui.ctx().data(|d| d.get_temp(lfe_id).unwrap_or(false));

    // Header: chip + track name, LFE toggle at the right.
    ui.horizontal(|ui| {
        let (chip, _) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::hover());
        let painter = ui.painter_at(chip);
        painter.rect_filled(
            chip,
            egui::CornerRadius::ZERO,
            egui::Color32::from_rgb(0x2E, 0x5E, 0x8A),
        );
        painter.text(
            chip.center(),
            egui::Align2::CENTER_CENTER,
            ph::SPEAKER_HIGH,
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        let name_w = (ui.available_width() - 90.0).max(60.0);
        ui.allocate_ui_with_layout(
            egui::vec2(name_w, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                ui.label(egui::RichText::new(track_name).size(12.0));
            },
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .selectable_label(lfe_open, "LFE")
                .on_hover_text("LFE send level")
                .clicked()
            {
                lfe_open = !lfe_open;
            }
            ui.label(ph::ARROWS_OUT_CARDINAL)
                .on_hover_text("Drag in the pad to position this track");
        });
    });
    ui.ctx().data_mut(|d| d.insert_temp(lfe_id, lfe_open));
    if lfe_open {
        ui.horizontal(|ui| {
            ui.label("LFE send:");
            if super::super::gui_dialogs::classic_slider(
                ui,
                egui::Slider::new(&mut state.lfe, 0.0..=1.5).show_value(false),
            )
            .changed()
            {
                actions.push(SurroundAction::LfeChanged);
            }
            ui.label(gain_db_label(state.lfe));
        });
    }

    // XY pad.
    let pad_size = ui.available_width().clamp(200.0, 300.0);
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(pad_size, pad_size),
        egui::Sense::click_and_drag(),
    );
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, egui::CornerRadius::ZERO, palette().sunken);
    // Dashed orange grid (reference): 3x3 divisions.
    let grid_colour = if is_dark() {
        egui::Color32::from_rgb(0xB0, 0x70, 0x40)
    } else {
        egui::Color32::from_rgb(0xE0, 0x90, 0x50)
    };
    for i in 1..3 {
        let fx = rect.left() + rect.width() * i as f32 / 3.0;
        let fy = rect.top() + rect.height() * i as f32 / 3.0;
        for (a, b) in [
            (egui::pos2(fx, rect.top()), egui::pos2(fx, rect.bottom())),
            (egui::pos2(rect.left(), fy), egui::pos2(rect.right(), fy)),
        ] {
            let len = (b - a).length();
            let dir = (b - a) / len;
            let mut t = 0.0;
            while t < len {
                let end = (t + 5.0).min(len);
                painter.line_segment(
                    [a + dir * t, a + dir * end],
                    egui::Stroke::new(1.0_f32, grid_colour),
                );
                t += 9.0;
            }
        }
    }
    draw_speaker_layout(&painter, rect, state.gains_at(cursor_beat));
    // Keyframe path + markers.
    for w in state.keyframes.windows(2) {
        painter.line_segment(
            [pad_pos(rect, w[0].x, w[0].y), pad_pos(rect, w[1].x, w[1].y)],
            egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(0xE0, 0x90, 0x30)),
        );
    }
    for (i, key) in state.keyframes.iter().enumerate() {
        let pos = pad_pos(rect, key.x, key.y);
        let fill = if state.selected == Some(i) {
            egui::Color32::from_rgb(0xE0, 0x40, 0x30)
        } else {
            egui::Color32::from_rgb(0xF0, 0xC8, 0x60)
        };
        painter.rect_filled(
            egui::Rect::from_center_size(pos, egui::vec2(9.0, 9.0)),
            egui::CornerRadius::ZERO,
            fill,
        );
    }
    // Current position: orange diamond (reference marker).
    let (cx, cy, _) = state.position_at(cursor_beat);
    let pos = pad_pos(rect, cx, cy);
    painter.add(egui::Shape::convex_polygon(
        vec![
            pos + egui::vec2(0.0, -7.0),
            pos + egui::vec2(7.0, 0.0),
            pos + egui::vec2(0.0, 7.0),
            pos + egui::vec2(-7.0, 0.0),
        ],
        egui::Color32::from_rgb(0xF0, 0x80, 0x20),
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(0xA0, 0x50, 0x10)),
    ));
    painter.text(
        egui::pos2(rect.center().x, rect.bottom() - 6.0),
        egui::Align2::CENTER_BOTTOM,
        "Add Channels (0 dB Center)",
        egui::FontId::proportional(11.0),
        palette().text,
    );
    painter.rect_stroke(
        rect,
        egui::CornerRadius::ZERO,
        egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
        egui::StrokeKind::Inside,
    );
    if resp.dragged() || resp.clicked() {
        if let Some(pos) = resp.interact_pointer_pos() {
            let x = (((pos.x - rect.left()) / rect.width()) * 2.0 - 1.0).clamp(-1.0, 1.0);
            let y = (((pos.y - rect.top()) / rect.height()) * 2.0 - 1.0).clamp(-1.0, 1.0);
            state.x = x;
            state.y = y;
            if let Some(i) = state.selected {
                if let Some(key) = state.keyframes.get(i).copied() {
                    state.move_keyframe(i, key.beat, x, y);
                    actions.push(SurroundAction::KeyframeMoved(i));
                }
            }
            actions.push(SurroundAction::PositionChanged);
        }
    }

    // Center / Smoothness sliders with right-hand values.
    let center_label = gain_db_label(state.center);
    let smoothness_label = format!("{:.0} %", state.smoothness * 100.0);
    for (label, value, shown) in [
        ("Center:", &mut state.center, center_label),
        ("Smoothness:", &mut state.smoothness, smoothness_label),
    ] {
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(78.0, 21.0),
                egui::Layout::left_to_right(egui::Align::Center),
                |ui| {
                    ui.label(label);
                },
            );
            let slider_w = (ui.available_width() - 52.0).max(80.0);
            ui.style_mut().spacing.slider_width = slider_w;
            if super::super::gui_dialogs::classic_slider(
                ui,
                egui::Slider::new(value, 0.0..=1.0).show_value(false),
            )
            .changed()
            {
                actions.push(SurroundAction::PositionChanged);
            }
            ui.label(shown);
        });
    }

    // Superset: numeric position + keyframes, folded.
    dlg::more_section(ui, "surround-more", "More: position and keyframes", |ui| {
        if super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.x, -1.0..=1.0).text("Left / right"),
        )
        .changed()
        {
            actions.push(SurroundAction::PositionChanged);
        }
        if super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.y, -1.0..=1.0).text("Front / rear"),
        )
        .changed()
        {
            actions.push(SurroundAction::PositionChanged);
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .button(format!("{} Keyframe at {:.1}", ph::PLUS, cursor_beat))
                .clicked()
            {
                state.add_keyframe(cursor_beat);
                actions.push(SurroundAction::KeyframeAdded(cursor_beat));
            }
            if ui
                .add_enabled(
                    state.selected.is_some(),
                    egui::Button::new(format!("{} Delete", ph::TRASH)),
                )
                .clicked()
            {
                if let Some(i) = state.selected {
                    state.delete_keyframe(i);
                    actions.push(SurroundAction::KeyframeDeleted(i));
                }
            }
            if ui
                .add_enabled(!state.keyframes.is_empty(), egui::Button::new("Clear"))
                .clicked()
            {
                state.clear_keyframes();
                actions.push(SurroundAction::Cleared);
            }
        });
        egui::ScrollArea::vertical()
            .id_salt("full-c-surround-keys")
            .max_height(130.0)
            .show(ui, |ui| {
                let mut move_to: Option<(usize, f32, f32, f32)> = None;
                for (i, key) in state.keyframes.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                state.selected == Some(i),
                                format!("#{i} beat {:.2}", key.beat),
                            )
                            .clicked()
                        {
                            state.selected = Some(i);
                            state.x = key.x;
                            state.y = key.y;
                            state.lfe = key.lfe;
                        }
                        let mut beat = key.beat;
                        if ui
                            .add(
                                egui::DragValue::new(&mut beat)
                                    .range(0.0..=4096.0)
                                    .speed(0.05),
                            )
                            .changed()
                        {
                            move_to = Some((i, beat, key.x, key.y));
                        }
                        ui.weak(format!("x {:.2} y {:.2} lfe {:.2}", key.x, key.y, key.lfe));
                    });
                }
                if let Some((i, beat, x, y)) = move_to {
                    state.move_keyframe(i, beat, x, y);
                    actions.push(SurroundAction::KeyframeMoved(i));
                }
            });
        let gains = state.gains_at(cursor_beat);
        ui.weak(format!(
            "L {}  R {}  C {}  LFE {}  Ls {}  Rs {} dB",
            gain_db_label(gains.l),
            gain_db_label(gains.r),
            gain_db_label(gains.c),
            gain_db_label(gains.lfe),
            gain_db_label(gains.ls),
            gain_db_label(gains.rs),
        ));
    });
    actions
}

// ---------------------------------------------------------------------------
// Track properties (reference 23)
// ---------------------------------------------------------------------------

/// Track kinds offered in the properties dialog.
pub(crate) const TRACK_KINDS: [&str; 6] = ["loop", "oneshot", "beatmapped", "midi", "bus", "video"];

/// Full editable field set for one track (General + Stretch tabs).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TrackPropsState {
    pub name: String,
    pub kind: String,
    pub source: String,
    pub color: [u8; 3],
    pub volume: f32,
    pub clip_gain: f32,
    pub bus_send: f32,
    pub bus_target: i32,
    pub muted: bool,
    pub solo: bool,
    pub armed: bool,
    pub audio_armed: bool,
    pub monitor: bool,
    pub midi_channel: i32,
    pub root_note: Option<u8>,
    pub loop_beats: f32,
    pub detected_bpm: Option<f64>,
    pub pitch_shift: f32,
    pub reversed: bool,
    pub invert: bool,
    pub quick_fade: bool,
    pub soundfont: String,
    pub plugin_path: String,
    pub plugin_id: String,
    pub vca_group: u32,
    pub sidechain_from: i32,
    /// 0 = General, 1 = Stretch.
    pub tab: usize,
}

impl Default for TrackPropsState {
    fn default() -> Self {
        Self {
            name: String::new(),
            kind: "loop".into(),
            source: String::new(),
            color: [90, 140, 220],
            volume: 0.5,
            clip_gain: 1.0,
            bus_send: 0.0,
            bus_target: -1,
            muted: false,
            solo: false,
            armed: false,
            audio_armed: false,
            monitor: false,
            midi_channel: -1,
            root_note: None,
            loop_beats: 8.0,
            detected_bpm: None,
            pitch_shift: 0.0,
            reversed: false,
            invert: false,
            quick_fade: true,
            soundfont: String::new(),
            plugin_path: String::new(),
            plugin_id: String::new(),
            vca_group: 0,
            sidechain_from: -1,
            tab: 0,
        }
    }
}

impl TrackPropsState {
    pub(crate) fn from_track(track: &Track) -> Self {
        Self {
            name: track.name.clone(),
            kind: track.kind.clone(),
            source: track.source.clone(),
            color: track.color,
            volume: track.volume,
            clip_gain: track.clip_gain,
            bus_send: track.bus_send,
            bus_target: track.bus_target,
            muted: track.muted,
            solo: track.solo,
            armed: track.armed,
            audio_armed: track.audio_armed,
            monitor: track.monitor,
            midi_channel: track.midi_channel,
            root_note: track.root_note,
            loop_beats: track.loop_beats,
            detected_bpm: track.detected_bpm,
            pitch_shift: track.pitch_shift,
            reversed: track.reversed,
            invert: track.invert,
            quick_fade: track.quick_fade,
            soundfont: track.soundfont.clone(),
            plugin_path: track.plugin_path.clone(),
            plugin_id: track.plugin_id.clone(),
            vca_group: track.vca_group,
            sidechain_from: track.sidechain_from,
            tab: 0,
        }
    }

    /// Clamp every field into the range the engine accepts. An empty
    /// name or unknown kind is left for `apply_to_track` to reject.
    pub(crate) fn sanitize(&mut self) {
        self.volume = clamp_finite(self.volume, 0.0, 1.5);
        self.clip_gain = clamp_finite(self.clip_gain, 0.01, 4.0);
        self.bus_send = clamp_finite(self.bus_send, 0.0, 1.0);
        self.midi_channel = self.midi_channel.clamp(-1, 15);
        self.loop_beats = clamp_finite(self.loop_beats, 0.25, 512.0);
        self.pitch_shift = clamp_finite(self.pitch_shift, -24.0, 24.0);
        self.vca_group = self.vca_group.min(3);
        if let Some(bpm) = self.detected_bpm {
            self.detected_bpm = if bpm.is_finite() && bpm > 0.0 {
                Some(bpm.clamp(20.0, 400.0))
            } else {
                None
            };
        }
    }

    /// True when any field differs from the track (tab excluded).
    pub(crate) fn differs_from(&self, track: &Track) -> bool {
        let mut current = Self::from_track(track);
        current.tab = self.tab;
        *self != current
    }

    /// Apply to a track. Empty name / unknown kind keep the track's
    /// existing values rather than corrupting it.
    pub(crate) fn apply_to_track(&self, track: &mut Track) {
        let mut state = self.clone();
        state.sanitize();
        if !state.name.trim().is_empty() {
            track.name = state.name.clone();
        }
        if TRACK_KINDS.contains(&state.kind.as_str()) {
            track.kind = state.kind.clone();
        }
        track.source = state.source;
        track.color = state.color;
        track.volume = state.volume;
        track.clip_gain = state.clip_gain;
        track.bus_send = state.bus_send;
        track.bus_target = state.bus_target;
        track.muted = state.muted;
        track.solo = state.solo;
        track.armed = state.armed;
        track.audio_armed = state.audio_armed;
        track.monitor = state.monitor;
        track.midi_channel = state.midi_channel;
        track.root_note = state.root_note;
        track.loop_beats = state.loop_beats;
        track.detected_bpm = state.detected_bpm;
        track.pitch_shift = state.pitch_shift;
        track.reversed = state.reversed;
        track.invert = state.invert;
        track.quick_fade = state.quick_fade;
        track.soundfont = state.soundfont;
        track.plugin_path = state.plugin_path;
        track.plugin_id = state.plugin_id;
        track.vca_group = state.vca_group;
        track.sidechain_from = state.sidechain_from;
    }
}

/// Reduce interleaved samples to `buckets` peak amplitudes (0..=1+).
pub(crate) fn peaks_from_samples(samples: &[f32], channels: usize, buckets: usize) -> Vec<f32> {
    if buckets == 0 {
        return Vec::new();
    }
    let channels = channels.max(1);
    let frames = samples.len() / channels;
    if frames == 0 {
        return vec![0.0; buckets];
    }
    (0..buckets)
        .map(|b| {
            let start = b * frames / buckets;
            let end = ((b + 1) * frames / buckets).max(start + 1).min(frames);
            let mut peak = 0.0f32;
            for f in start..end {
                for c in 0..channels {
                    peak = peak.max(samples[f * channels + c].abs());
                }
            }
            finite_or(peak, 0.0)
        })
        .collect()
}

/// Resample a peaks slice to exactly `columns` peak values (max of the
/// bins each column covers; empty input gives zeroes).
pub(crate) fn peak_columns(peaks: &[f32], columns: usize) -> Vec<f32> {
    if columns == 0 {
        return Vec::new();
    }
    if peaks.is_empty() {
        return vec![0.0; columns];
    }
    (0..columns)
        .map(|col| {
            let start = col * peaks.len() / columns;
            let end = ((col + 1) * peaks.len() / columns)
                .max(start + 1)
                .min(peaks.len());
            peaks[start..end]
                .iter()
                .fold(0.0f32, |acc, p| acc.max(finite_or(p.abs(), 0.0)))
        })
        .collect()
}

/// Read-only source facts shown in the Track Properties info block
/// (reference 23, left column under the pitch field).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct TrackPropsInfo {
    pub copyright: String,
    /// e.g. "44,100 Hz, 16 Bit, Stereo".
    pub attributes: String,
    /// e.g. "120.000 BPM" (empty when unknown).
    pub tempo: String,
    /// e.g. "2.8 MB, 705,600 samples".
    pub size: String,
    pub file_name: String,
    pub location: String,
    /// Source duration in seconds (time ruler); 0 = unknown.
    pub duration_secs: f32,
}

/// Stereo waveform preview (reference 23): bar ruler on top, two
/// waveform lanes in the track colour on a white pane, time ruler
/// below, grey tail past the loop end. Returns the response so
/// callers can seek/audition on click.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_stereo_waveform(
    ui: &mut egui::Ui,
    left: &[f32],
    right: &[f32],
    color: [u8; 3],
    loop_beats: f32,
    beats_per_bar: f32,
    duration_secs: f32,
    height: f32,
) -> egui::Response {
    let width = ui.available_width().max(200.0);
    let ruler_h = 16.0;
    let total_h = height.max(80.0) + ruler_h * 2.0;
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, total_h), egui::Sense::click());
    let painter = ui.painter_at(rect);
    let wave_rect = egui::Rect::from_min_max(
        egui::pos2(rect.left(), rect.top() + ruler_h),
        egui::pos2(rect.right(), rect.bottom() - ruler_h),
    );
    // Grey tail past the loop end, as in the reference.
    let view_beats = (loop_beats * 1.12).max(1.0);
    let end_x = rect.left() + rect.width() * (loop_beats / view_beats).clamp(0.05, 1.0);
    painter.rect_filled(wave_rect, egui::CornerRadius::ZERO, palette().sunken);
    painter.rect_filled(
        egui::Rect::from_min_max(egui::pos2(end_x, wave_rect.top()), wave_rect.right_bottom()),
        egui::CornerRadius::ZERO,
        palette().empty_bg,
    );
    // Bar gridlines + ruler labels (1.1, 2.1, ...).
    let per_bar = beats_per_bar.max(1.0);
    let bars = (view_beats / per_bar).ceil() as u32;
    for bar in 0..=bars {
        let beat = bar as f32 * per_bar;
        let x = rect.left() + rect.width() * beat / view_beats;
        if x > rect.right() {
            break;
        }
        painter.line_segment(
            [
                egui::pos2(x, wave_rect.top()),
                egui::pos2(x, wave_rect.bottom()),
            ],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(210))),
        );
        painter.text(
            egui::pos2(x + 2.0, rect.top() + 2.0),
            egui::Align2::LEFT_TOP,
            format!("{}.1", bar + 1),
            egui::FontId::proportional(10.0),
            palette().text,
        );
    }
    // Beat subdivisions, fainter.
    let mut beat = 0.0f32;
    while beat < view_beats {
        let x = rect.left() + rect.width() * beat / view_beats;
        painter.line_segment(
            [
                egui::pos2(x, wave_rect.top()),
                egui::pos2(x, wave_rect.bottom()),
            ],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(232))),
        );
        beat += 1.0;
    }
    // Two lanes.
    let lane_h = wave_rect.height() / 2.0;
    let wave_colour = egui::Color32::from_rgb(color[0], color[1], color[2]);
    for (lane, peaks) in [(0usize, left), (1usize, right)] {
        let top = wave_rect.top() + lane as f32 * lane_h;
        let mid = top + lane_h / 2.0;
        painter.line_segment(
            [egui::pos2(wave_rect.left(), mid), egui::pos2(end_x, mid)],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(190))),
        );
        if peaks.is_empty() {
            if lane == 0 {
                painter.text(
                    wave_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "No waveform (no loadable audio source)",
                    egui::FontId::proportional(11.0),
                    palette().weak_text,
                );
            }
            continue;
        }
        let columns = (end_x - wave_rect.left()).ceil().max(1.0) as usize;
        let half = (lane_h / 2.0 - 2.0).max(1.0);
        for (col, peak) in peak_columns(peaks, columns).iter().enumerate() {
            let extent = (peak.clamp(0.0, 1.0) * half).max(0.5);
            let x = wave_rect.left() + col as f32 + 0.5;
            painter.line_segment(
                [egui::pos2(x, mid - extent), egui::pos2(x, mid + extent)],
                egui::Stroke::new(1.0_f32, wave_colour),
            );
        }
    }
    painter.line_segment(
        [
            egui::pos2(wave_rect.left(), wave_rect.center().y),
            egui::pos2(wave_rect.right(), wave_rect.center().y),
        ],
        egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(160))),
    );
    // Time ruler below.
    if duration_secs > 0.0 {
        let view_secs = duration_secs * view_beats / loop_beats.max(0.25);
        let step = if view_secs > 60.0 {
            10.0
        } else if view_secs > 24.0 {
            4.0
        } else {
            2.0
        };
        let mut t = 0.0f32;
        while t <= view_secs {
            let x = rect.left() + rect.width() * t / view_secs;
            if x > rect.right() {
                break;
            }
            painter.line_segment(
                [
                    egui::pos2(x, rect.bottom() - ruler_h),
                    egui::pos2(x, rect.bottom() - ruler_h + 4.0),
                ],
                egui::Stroke::new(1.0_f32, palette().weak_text),
            );
            let mins = (t / 60.0) as u32;
            let secs = (t % 60.0) as u32;
            painter.text(
                egui::pos2(x + 2.0, rect.bottom() - ruler_h + 4.0),
                egui::Align2::LEFT_TOP,
                format!("00:{mins:02}:{secs:02}"),
                egui::FontId::proportional(10.0),
                palette().text,
            );
            t += step;
        }
    }
    painter.rect_stroke(
        wave_rect,
        egui::CornerRadius::ZERO,
        egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
        egui::StrokeKind::Inside,
    );
    resp
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum TrackPropsAction {
    Apply,
    Revert,
    /// Reload the source file (drop cached peaks / re-decode).
    ReloadSource,
    /// Pick a replacement source file.
    ReplaceSource,
    /// Preview the source from the start.
    Preview,
    StopPreview,
    /// MIDI tracks: open the Event List (reference List Editor tab).
    OpenListEditor,
}

/// Display label for a track kind in the Track type combo.
fn track_kind_label(kind: &str) -> &'static str {
    match kind {
        "loop" => "Loop",
        "oneshot" => "One-shot",
        "beatmapped" => "Beatmapped",
        "midi" => "MIDI",
        "bus" => "Bus",
        "video" => "Video",
        _ => "Loop",
    }
}

/// Track properties body (reference 23): name header with
/// Reload.../Replace..., General/Stretch tabs, left field column
/// (Track type, Pitch shift, source info) beside the stereo
/// waveform, transport row underneath. Superset fields fold into a
/// closed More section. `dirty` drives Apply/Revert enablement.
#[allow(clippy::too_many_arguments)]
pub(crate) fn track_properties_ui(
    ui: &mut egui::Ui,
    state: &mut TrackPropsState,
    left_peaks: &[f32],
    right_peaks: &[f32],
    info: &TrackPropsInfo,
    beats_per_bar: f32,
    position_label: &str,
    dirty: bool,
) -> Vec<TrackPropsAction> {
    use super::super::gui_dialogs as dlg;
    dlg::style_dialog_ui(ui);
    let mut actions = Vec::new();

    // Header: colour chip + name, Reload/Replace + apply/revert right.
    ui.horizontal(|ui| {
        let (chip, _) = ui.allocate_exact_size(egui::vec2(26.0, 20.0), egui::Sense::hover());
        let painter = ui.painter_at(chip);
        painter.rect_filled(
            chip,
            egui::CornerRadius::ZERO,
            egui::Color32::from_rgb(state.color[0], state.color[1], state.color[2]),
        );
        painter.text(
            chip.center(),
            egui::Align2::CENTER_CENTER,
            ph::WAVEFORM,
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
        ui.label(egui::RichText::new(&state.name).size(12.0));
        if dirty {
            ui.weak("(modified)");
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if dlg::tool_square(ui, ph::ARROW_COUNTER_CLOCKWISE, "Revert changes", dirty).clicked()
            {
                actions.push(TrackPropsAction::Revert);
            }
            if dlg::tool_square(ui, ph::FLOPPY_DISK, "Apply changes", dirty).clicked() {
                actions.push(TrackPropsAction::Apply);
            }
            ui.separator();
            if ui.button(format!("{} Replace...", ph::FILE)).clicked() {
                actions.push(TrackPropsAction::ReplaceSource);
            }
            if ui
                .button(format!("{} Reload...", ph::ARROWS_CLOCKWISE))
                .clicked()
            {
                actions.push(TrackPropsAction::ReloadSource);
            }
        });
    });

    let is_midi = state.kind == "midi";
    let tab_labels: &[&str] = if is_midi {
        &["General", "List Editor"]
    } else {
        &["General", "Stretch"]
    };
    if state.tab >= tab_labels.len() {
        state.tab = 0;
    }
    let (clicked, ()) = dlg::tabbed_page(ui, tab_labels, state.tab, |ui| {
        ui.horizontal_top(|ui| {
            // Left field column.
            ui.vertical(|ui| {
                ui.set_width(232.0);
                egui::Grid::new("track-props-fields")
                    .num_columns(2)
                    .spacing([6.0, 5.0])
                    .show(ui, |ui| {
                        ui.label("Track type:");
                        let mut label = track_kind_label(&state.kind).to_string();
                        let kinds: &[&str] = if state.tab == 1 && !is_midi {
                            &["loop", "oneshot", "beatmapped"]
                        } else {
                            &TRACK_KINDS
                        };
                        let labels: Vec<&str> = kinds.iter().map(|k| track_kind_label(k)).collect();
                        if dlg::combo_plain(ui, "track-props-kind", &mut label, &labels, 130.0) {
                            if let Some(kind) = kinds.iter().find(|k| track_kind_label(k) == label)
                            {
                                state.kind = kind.to_string();
                            }
                        }
                        ui.end_row();
                        ui.label("Pitch shift (semitones):");
                        ui.add(
                            egui::DragValue::new(&mut state.pitch_shift)
                                .range(-24.0..=24.0)
                                .speed(0.05)
                                .fixed_decimals(3),
                        );
                        ui.end_row();
                        if state.tab == 1 && !is_midi {
                            ui.label("Loop beats:");
                            ui.add(
                                egui::DragValue::new(&mut state.loop_beats)
                                    .range(0.25..=512.0)
                                    .speed(0.25),
                            );
                            ui.end_row();
                            ui.label("Detected tempo (BPM):");
                            let mut bpm = state.detected_bpm.unwrap_or(0.0);
                            if ui
                                .add(
                                    egui::DragValue::new(&mut bpm)
                                        .range(0.0..=400.0)
                                        .speed(0.1)
                                        .fixed_decimals(3),
                                )
                                .changed()
                            {
                                state.detected_bpm = if bpm > 0.0 { Some(bpm) } else { None };
                            }
                            ui.end_row();
                            ui.label("Root note:");
                            let mut root_label = state
                                .root_note
                                .map(note_name)
                                .unwrap_or_else(|| "None".into());
                            let mut options: Vec<String> = vec!["None".into()];
                            options.extend((0..128u8).map(note_name));
                            let refs: Vec<&str> = options.iter().map(|s| s.as_str()).collect();
                            if dlg::combo_plain(
                                ui,
                                "track-props-root",
                                &mut root_label,
                                &refs,
                                90.0,
                            ) {
                                state.root_note = (0..128u8).find(|n| note_name(*n) == root_label);
                            }
                            ui.end_row();
                        }
                    });
                if state.tab == 1 && !is_midi {
                    ui.horizontal(|ui| {
                        ui.toggle_value(&mut state.reversed, "Reversed");
                        ui.toggle_value(&mut state.invert, "Invert phase");
                    });
                }
                ui.separator();
                // Source info block (reference left column).
                egui::Grid::new("track-props-info")
                    .num_columns(2)
                    .spacing([6.0, 3.0])
                    .show(ui, |ui| {
                        for (label, value) in [
                            ("Copyright:", info.copyright.as_str()),
                            ("Attributes:", info.attributes.as_str()),
                            ("Tempo:", info.tempo.as_str()),
                            ("Size:", info.size.as_str()),
                            ("File name:", info.file_name.as_str()),
                            ("Location:", info.location.as_str()),
                        ] {
                            ui.label(label);
                            ui.label(if value.is_empty() { "-" } else { value });
                            ui.end_row();
                        }
                    });
            });
            ui.separator();
            // Waveform pane.
            ui.vertical(|ui| {
                let wave_h = (ui.available_height() - 64.0).clamp(120.0, 520.0);
                draw_stereo_waveform(
                    ui,
                    left_peaks,
                    right_peaks,
                    state.color,
                    state.loop_beats,
                    beats_per_bar,
                    info.duration_secs,
                    wave_h,
                );
                // Transport row + position readout.
                ui.horizontal(|ui| {
                    if dlg::tool_square(ui, ph::REPEAT, "Loop preview", true).clicked() {
                        actions.push(TrackPropsAction::Preview);
                    }
                    if dlg::tool_square(ui, ph::PLAY, "Preview", true).clicked() {
                        actions.push(TrackPropsAction::Preview);
                    }
                    if dlg::tool_square(ui, ph::STOP, "Stop preview", true).clicked() {
                        actions.push(TrackPropsAction::StopPreview);
                    }
                    if dlg::tool_square(ui, ph::SKIP_BACK, "Back to start", true).clicked() {
                        actions.push(TrackPropsAction::StopPreview);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.monospace(position_label);
                    });
                });
            });
        });
    });
    if let Some(i) = clicked {
        if is_midi && i == 1 {
            actions.push(TrackPropsAction::OpenListEditor);
        } else {
            state.tab = i;
        }
    }

    // Superset fields, folded away.
    dlg::more_section(ui, "track-props-more", "More: track settings", |ui| {
        egui::Grid::new("track-props-more-grid")
            .num_columns(2)
            .spacing([6.0, 5.0])
            .show(ui, |ui| {
                ui.label("Name:");
                ui.text_edit_singleline(&mut state.name);
                ui.end_row();
                ui.label("Source:");
                ui.text_edit_singleline(&mut state.source);
                ui.end_row();
                ui.label("Soundfont:");
                ui.text_edit_singleline(&mut state.soundfont);
                ui.end_row();
                ui.label("Plug-in path:");
                ui.text_edit_singleline(&mut state.plugin_path);
                ui.end_row();
                ui.label("Plug-in id:");
                ui.text_edit_singleline(&mut state.plugin_id);
                ui.end_row();
                ui.label("Colour:");
                ui.horizontal(|ui| {
                    for swatch in [
                        [90, 140, 220],
                        [220, 120, 80],
                        [110, 200, 130],
                        [220, 170, 80],
                        [170, 110, 210],
                        [90, 200, 200],
                        [220, 90, 120],
                        [150, 150, 150],
                    ] {
                        let (rect, resp) =
                            ui.allocate_exact_size(egui::vec2(18.0, 14.0), egui::Sense::click());
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(
                            rect,
                            egui::CornerRadius::ZERO,
                            egui::Color32::from_rgb(swatch[0], swatch[1], swatch[2]),
                        );
                        if state.color == swatch {
                            painter.rect_stroke(
                                rect,
                                egui::CornerRadius::ZERO,
                                egui::Stroke::new(2.0_f32, palette().text),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if resp.clicked() {
                            state.color = swatch;
                        }
                    }
                });
                ui.end_row();
            });
        super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.volume, 0.0..=1.5).text("Volume"),
        );
        super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.clip_gain, 0.01..=4.0).text("Clip gain"),
        );
        super::super::gui_dialogs::classic_slider(
            ui,
            egui::Slider::new(&mut state.bus_send, 0.0..=1.0).text("Bus send"),
        );
        ui.horizontal_wrapped(|ui| {
            ui.toggle_value(&mut state.muted, "Muted");
            ui.toggle_value(&mut state.solo, "Solo");
            ui.toggle_value(&mut state.armed, "Arm (MIDI)");
            ui.toggle_value(&mut state.audio_armed, "Arm (audio)");
            ui.toggle_value(&mut state.monitor, "Monitor");
            ui.toggle_value(&mut state.quick_fade, "Quick fade");
        });
        ui.horizontal_wrapped(|ui| {
            ui.label("MIDI channel (-1 omni)");
            ui.add(egui::DragValue::new(&mut state.midi_channel).range(-1..=15));
            ui.label("Bus target");
            ui.add(egui::DragValue::new(&mut state.bus_target).range(-1..=31));
            ui.label("VCA group");
            ui.add(egui::DragValue::new(&mut state.vca_group).range(0..=3));
            ui.label("Sidechain from");
            ui.add(egui::DragValue::new(&mut state.sidechain_from).range(-1..=63));
        });
        ui.horizontal(|ui| {
            if ui
                .add_enabled(dirty, egui::Button::new(format!("{} Apply", ph::CHECK)))
                .clicked()
            {
                actions.push(TrackPropsAction::Apply);
            }
            if ui.add_enabled(dirty, egui::Button::new("Revert")).clicked() {
                actions.push(TrackPropsAction::Revert);
            }
        });
    });
    state.sanitize();
    actions
}

// ---------------------------------------------------------------------------
// Time ruler formats (reference Time Ruler submenu)
// ---------------------------------------------------------------------------

/// Ruler/readout format. `Measures` is the musical default; the rest
/// mirror the reference submenu entries in order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum TimeRulerFormat {
    #[default]
    Measures,
    Samples,
    Time,
    Seconds,
    TimeAndFrames,
    AbsoluteFrames,
    FeetFrames16mm,
    FeetFrames35mm,
    SmpteFilm24,
    SmpteEbu25,
    SmpteNonDrop2997,
    SmpteDrop2997,
    Smpte30,
}

impl TimeRulerFormat {
    pub(crate) const ALL: [Self; 13] = [
        Self::Measures,
        Self::Samples,
        Self::Time,
        Self::Seconds,
        Self::TimeAndFrames,
        Self::AbsoluteFrames,
        Self::FeetFrames16mm,
        Self::FeetFrames35mm,
        Self::SmpteFilm24,
        Self::SmpteEbu25,
        Self::SmpteNonDrop2997,
        Self::SmpteDrop2997,
        Self::Smpte30,
    ];

    /// Menu label, as in the reference submenu.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Measures => "Measures",
            Self::Samples => "Samples",
            Self::Time => "Time",
            Self::Seconds => "Seconds",
            Self::TimeAndFrames => "Time & Frames",
            Self::AbsoluteFrames => "Absolute Frames",
            Self::FeetFrames16mm => "Feet and Frames 16mm (40 fps)",
            Self::FeetFrames35mm => "Feet and Frames 35mm (16 fps)",
            Self::SmpteFilm24 => "SMPTE Film Sync (24 fps)",
            Self::SmpteEbu25 => "SMPTE EBU (25 fps, Video)",
            Self::SmpteNonDrop2997 => "SMPTE Non-Drop (29.97 fps, Video)",
            Self::SmpteDrop2997 => "SMPTE Drop (29.97 fps, Video)",
            Self::Smpte30 => "SMPTE 30 (30 fps, Audio)",
        }
    }

    pub(crate) fn from_label(label: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|f| f.label() == label)
    }

    /// Real frame rate for frame-based formats (29.97 = 30000/1001).
    pub(crate) fn frame_rate(self) -> Option<f64> {
        match self {
            Self::TimeAndFrames | Self::AbsoluteFrames | Self::Smpte30 => Some(30.0),
            Self::FeetFrames16mm | Self::FeetFrames35mm | Self::SmpteFilm24 => Some(24.0),
            Self::SmpteEbu25 => Some(25.0),
            Self::SmpteNonDrop2997 | Self::SmpteDrop2997 => Some(30_000.0 / 1001.0),
            _ => None,
        }
    }
}

/// Musical/technical context a readout is formatted against.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct RulerContext {
    pub bpm: f64,
    pub sample_rate: u32,
    pub sig_num: u32,
    pub sig_den: u32,
    /// Added to elapsed seconds ("Set Time at Cursor" offset).
    pub offset_secs: f64,
}

impl Default for RulerContext {
    fn default() -> Self {
        Self {
            bpm: 120.0,
            sample_rate: SR,
            sig_num: 4,
            sig_den: 4,
            offset_secs: 0.0,
        }
    }
}

impl RulerContext {
    pub(crate) fn beats_per_bar(&self) -> f64 {
        let num = self.sig_num.max(1) as f64;
        let den = self.sig_den.max(1) as f64;
        (num * 4.0 / den).max(0.25)
    }

    fn bpm(&self) -> f64 {
        if self.bpm.is_finite() && self.bpm > 0.0 {
            self.bpm
        } else {
            120.0
        }
    }

    /// Elapsed seconds at a beat, offset applied, never negative.
    pub(crate) fn seconds_at(&self, beat: f32) -> f64 {
        let beat = if beat.is_finite() {
            beat.max(0.0) as f64
        } else {
            0.0
        };
        let offset = if self.offset_secs.is_finite() {
            self.offset_secs
        } else {
            0.0
        };
        (beat * 60.0 / self.bpm() + offset).max(0.0)
    }
}

fn group_thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// `HH:MM:SS:FF` (or `HH:MM:SS;FF` for drop-frame) at a nominal rate.
/// `real_fps` converts seconds to a frame count; numbering then runs at
/// `nominal_fps`, dropping two frame numbers per minute (except every
/// tenth) when `drop` is set.
pub(crate) fn format_timecode(secs: f64, nominal_fps: u32, real_fps: f64, drop: bool) -> String {
    let secs = if secs.is_finite() {
        secs.clamp(0.0, 1e9)
    } else {
        0.0
    };
    let real_fps = if real_fps.is_finite() && real_fps > 0.0 {
        real_fps
    } else {
        nominal_fps.max(1) as f64
    };
    let frames = (secs * real_fps).round() as u64;
    if drop {
        // 10-minute block: 9 minutes of 1798 frames + 1 of 1800.
        let block = frames / 17_982;
        let rem = frames % 17_982;
        let (minute_in_block, frame_in_minute) = if rem < 1800 {
            (0u64, rem)
        } else {
            let rem = rem - 1800;
            (1 + rem / 1798, rem % 1798)
        };
        let nominal = frame_in_minute + if minute_in_block == 0 { 0 } else { 2 };
        let total_minutes = block * 10 + minute_in_block;
        return format!(
            "{:02}:{:02}:{:02};{:02}",
            total_minutes / 60,
            total_minutes % 60,
            nominal / 30,
            nominal % 30
        );
    }
    let fps = nominal_fps.max(1) as u64;
    let ff = frames % fps;
    let total_secs = frames / fps;
    format!(
        "{:02}:{:02}:{:02}:{:02}",
        total_secs / 3600,
        (total_secs / 60) % 60,
        total_secs % 60,
        ff
    )
}

/// Format a position readout in the given ruler format.
pub(crate) fn format_readout(format: TimeRulerFormat, beat: f32, ctx: &RulerContext) -> String {
    let secs = ctx.seconds_at(beat);
    match format {
        TimeRulerFormat::Measures => {
            let beat = if beat.is_finite() {
                beat.max(0.0) as f64
            } else {
                0.0
            };
            let per_bar = ctx.beats_per_bar();
            let bar = ((beat / per_bar).floor() as u64).saturating_add(1);
            let in_bar = beat % per_bar;
            format!(
                "{}.{}.{:03}",
                bar,
                (in_bar.floor() as u64).saturating_add(1),
                (in_bar.fract() * 1000.0).round() as u64 % 1000
            )
        }
        TimeRulerFormat::Samples => {
            let rate = ctx.sample_rate.max(1) as f64;
            group_thousands((secs * rate).round() as u64)
        }
        TimeRulerFormat::Time => format!(
            "{:02}:{:02}:{:02}.{:03}",
            (secs / 3600.0) as u64,
            ((secs / 60.0) % 60.0) as u64,
            (secs % 60.0) as u64,
            (secs.fract() * 1000.0).round() as u64 % 1000
        ),
        TimeRulerFormat::Seconds => format!("{secs:.3}"),
        TimeRulerFormat::TimeAndFrames => format_timecode(secs, 30, 30.0, false),
        TimeRulerFormat::AbsoluteFrames => group_thousands((secs * 30.0).round() as u64),
        TimeRulerFormat::FeetFrames16mm => feet_and_frames(secs, 40),
        TimeRulerFormat::FeetFrames35mm => feet_and_frames(secs, 16),
        TimeRulerFormat::SmpteFilm24 => format_timecode(secs, 24, 24.0, false),
        TimeRulerFormat::SmpteEbu25 => format_timecode(secs, 25, 25.0, false),
        TimeRulerFormat::SmpteNonDrop2997 => format_timecode(secs, 30, 30_000.0 / 1001.0, false),
        TimeRulerFormat::SmpteDrop2997 => format_timecode(secs, 30, 30_000.0 / 1001.0, true),
        TimeRulerFormat::Smpte30 => format_timecode(secs, 30, 30.0, false),
    }
}

/// Film feet+frames at 24 fps; `frames_per_foot` is 40 (16mm) or 16 (35mm).
fn feet_and_frames(secs: f64, frames_per_foot: u64) -> String {
    let frames_per_foot = frames_per_foot.max(1);
    let secs = if secs.is_finite() {
        secs.clamp(0.0, 1e9)
    } else {
        0.0
    };
    let frames = (secs * 24.0).round() as u64;
    format!(
        "{}+{:02}",
        frames / frames_per_foot,
        frames % frames_per_foot
    )
}

/// One ruler tick label.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct RulerLabel {
    pub beat: f32,
    pub text: String,
    pub major: bool,
}

/// Candidate label steps in beats for a format, smallest first.
fn ruler_step_candidates(format: TimeRulerFormat, ctx: &RulerContext) -> Vec<f64> {
    let beats = |secs: f64| secs * ctx.bpm() / 60.0;
    match format {
        TimeRulerFormat::Measures => [0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 32.0, 64.0]
            .iter()
            .map(|bars| bars * ctx.beats_per_bar())
            .collect(),
        TimeRulerFormat::Samples => {
            let rate = ctx.sample_rate.max(1) as f64;
            [
                1_000.0, 5_000.0, 10_000.0, 22_050.0, 44_100.0, 88_200.0, 176_400.0, 441_000.0,
            ]
            .iter()
            .map(|samples| beats(samples / rate))
            .collect()
        }
        _ => [
            0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0,
        ]
        .iter()
        .map(|secs| beats(*secs))
        .collect(),
    }
}

/// Shorter label form used on the ruler itself.
fn ruler_label_text(format: TimeRulerFormat, beat: f32, ctx: &RulerContext) -> String {
    match format {
        // Bar.beat without the tick fraction, e.g. "5.1".
        TimeRulerFormat::Measures => {
            let full = format_readout(format, beat, ctx);
            full.rsplit_once('.')
                .map(|(head, _)| head.to_string())
                .unwrap_or(full)
        }
        // Trim trailing zeroes: "0", "0.5", "12.25".
        TimeRulerFormat::Seconds => {
            let text = format_readout(format, beat, ctx);
            text.trim_end_matches('0').trim_end_matches('.').to_string()
        }
        _ => format_readout(format, beat, ctx),
    }
}

/// Generate ruler labels between two beats at a zoom level, choosing
/// the smallest step whose on-screen spacing is at least ~72 px.
/// Switching format changes both the step ladder and the label text.
pub(crate) fn ruler_labels(
    format: TimeRulerFormat,
    start_beat: f32,
    end_beat: f32,
    px_per_beat: f32,
    ctx: &RulerContext,
) -> Vec<RulerLabel> {
    if !start_beat.is_finite() || !end_beat.is_finite() || end_beat <= start_beat {
        return Vec::new();
    }
    let px = if px_per_beat.is_finite() && px_per_beat > 0.0 {
        px_per_beat as f64
    } else {
        10.0
    };
    let candidates = ruler_step_candidates(format, ctx);
    let step = candidates
        .iter()
        .copied()
        .find(|s| s * px >= 72.0)
        .unwrap_or_else(|| *candidates.last().unwrap_or(&4.0));
    // Clamp to >= 0 first: from a huge negative start the loop
    // below incremented index-by-index toward 0 without pushing
    // (labels.len() cap never fired) — an effective hang.
    let first_index = ((start_beat.max(0.0) as f64 / step).ceil() as i64).max(0);
    let mut labels = Vec::new();
    let mut index = first_index;
    loop {
        let beat = index as f64 * step;
        if beat > end_beat as f64 || labels.len() >= 1000 {
            break;
        }
        if beat >= 0.0 {
            labels.push(RulerLabel {
                beat: beat as f32,
                text: ruler_label_text(format, beat as f32, ctx),
                major: index.rem_euclid(4) == 0,
            });
        }
        index = index.saturating_add(1);
    }
    labels
}

/// Time Ruler submenu body: Show Time Ruler toggle plus a radio entry
/// per format. Returns true when anything changed.
pub(crate) fn time_ruler_menu_ui(
    ui: &mut egui::Ui,
    format: &mut TimeRulerFormat,
    show_ruler: &mut bool,
) -> bool {
    let mut changed = ui.toggle_value(show_ruler, "Show Time Ruler").changed();
    ui.separator();
    for candidate in TimeRulerFormat::ALL {
        if ui
            .selectable_label(*format == candidate, candidate.label())
            .clicked()
        {
            *format = candidate;
            *show_ruler = true;
            changed = true;
            ui.close();
        }
    }
    changed
}

/// Draw ruler ticks/labels inside `rect` for the visible beat range.
pub(crate) fn draw_time_ruler(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    format: TimeRulerFormat,
    view_start_beat: f32,
    px_per_beat: f32,
    ctx: &RulerContext,
) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, palette().ruler_bg);
    let px = if px_per_beat.is_finite() && px_per_beat > 0.0 {
        px_per_beat
    } else {
        10.0
    };
    let end_beat = view_start_beat + rect.width() / px;
    for label in ruler_labels(format, view_start_beat, end_beat, px, ctx) {
        let x = rect.left() + (label.beat - view_start_beat) * px;
        let tick_h = if label.major { 7.0 } else { 4.0 };
        painter.line_segment(
            [
                egui::pos2(x, rect.bottom() - tick_h),
                egui::pos2(x, rect.bottom()),
            ],
            egui::Stroke::new(1.0_f32, remap(egui::Color32::from_gray(110))),
        );
        painter.text(
            egui::pos2(x + 2.0, rect.top() + 1.0),
            egui::Align2::LEFT_TOP,
            &label.text,
            egui::FontId::proportional(10.0),
            remap(egui::Color32::from_gray(50)),
        );
    }
    painter.line_segment(
        [rect.left_bottom(), rect.right_bottom()],
        egui::Stroke::new(1.0_f32, remap(PANE_BORDER)),
    );
}

// ---------------------------------------------------------------------------
// Envelope point cut / copy / paste (reference envelope context menu)
// ---------------------------------------------------------------------------

/// Envelope points on the clipboard, beats relative to the first point.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct EnvelopeClipboard {
    pub points: Vec<super::super::EnvPoint>,
}

impl EnvelopeClipboard {
    pub(crate) fn is_empty(&self) -> bool {
        self.points.is_empty()
    }

    /// Span in beats from first to last clipboard point.
    pub(crate) fn span_beats(&self) -> f32 {
        match (self.points.first(), self.points.last()) {
            (Some(first), Some(last)) => (last.0 - first.0).max(0.0),
            _ => 0.0,
        }
    }

    /// Paste at `at_beat`: existing points within 0.01 beat of a pasted
    /// point are replaced, values optionally clamped to `value_range`,
    /// and the envelope stays sorted. Returns the inserted indices.
    pub(crate) fn paste(
        &self,
        env: &mut Vec<super::super::EnvPoint>,
        at_beat: f32,
        value_range: Option<(f32, f32)>,
    ) -> Vec<usize> {
        if self.points.is_empty() || !at_beat.is_finite() {
            return Vec::new();
        }
        let at_beat = at_beat.max(0.0);
        let pasted: Vec<super::super::EnvPoint> = self
            .points
            .iter()
            .map(|point| {
                let value = match value_range {
                    Some((lo, hi)) => clamp_finite(point.1, lo, hi),
                    None => finite_or(point.1, 0.0),
                };
                super::super::EnvPoint((at_beat + point.0).max(0.0), value, point.2.clone())
            })
            .collect();
        // Sorted-merge instead of retain-any + position-per-point
        // (both O(env x pasted): pasting a select-all clipboard
        // into a large envelope hung quadratically, worse on
        // every repeat paste).
        let mut pasted_sorted = pasted.clone();
        pasted_sorted.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        env.retain(|p| {
            let i = pasted_sorted.partition_point(|q| q.0 < p.0 - 0.01);
            !pasted_sorted
                .get(i)
                .is_some_and(|q| (p.0 - q.0).abs() < 0.01)
        });
        env.extend(pasted.iter().cloned());
        env.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
        pasted
            .iter()
            .filter_map(|q| {
                // Closest point within tolerance (checking only
                // the partition candidate missed exact matches
                // when neighbours sit one tolerance away).
                let i = env.partition_point(|p| p.0 < q.0);
                [i.checked_sub(1), Some(i)]
                    .into_iter()
                    .flatten()
                    .filter(|&j| env.get(j).is_some_and(|p| (p.0 - q.0).abs() < 0.01))
                    .min_by(|&a, &b| {
                        (env[a].0 - q.0)
                            .abs()
                            .partial_cmp(&(env[b].0 - q.0).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
            })
            .collect()
    }
}

fn valid_indices(env: &[super::super::EnvPoint], indices: &[usize]) -> Vec<usize> {
    let mut valid: Vec<usize> = indices.iter().copied().filter(|i| *i < env.len()).collect();
    valid.sort_unstable();
    valid.dedup();
    valid
}

/// Copy the given points (beats made relative to the earliest copied).
pub(crate) fn env_copy(env: &[super::super::EnvPoint], indices: &[usize]) -> EnvelopeClipboard {
    let indices = valid_indices(env, indices);
    let Some(&first) = indices.first() else {
        return EnvelopeClipboard::default();
    };
    // Earliest beat is the origin, not the first index: an
    // unsorted envelope (or reversed selection) previously
    // collapsed every earlier point onto beat 0.
    let _ = first;
    let origin = indices
        .iter()
        .map(|&i| env[i].0)
        .filter(|b| b.is_finite())
        .fold(f32::INFINITY, f32::min);
    let origin = if origin.is_finite() { origin } else { 0.0 };
    let mut points: Vec<_> = indices
        .iter()
        .filter(|&&i| env[i].0.is_finite() && env[i].1.is_finite())
        .map(|&i| super::super::EnvPoint((env[i].0 - origin).max(0.0), env[i].1, env[i].2.clone()))
        .collect();
    points.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    EnvelopeClipboard { points }
}

/// Copy every point inside a beat range (inclusive).
pub(crate) fn env_copy_range(
    env: &[super::super::EnvPoint],
    start_beat: f32,
    end_beat: f32,
) -> EnvelopeClipboard {
    let (lo, hi) = if start_beat <= end_beat {
        (start_beat, end_beat)
    } else {
        (end_beat, start_beat)
    };
    let indices: Vec<usize> = env
        .iter()
        .enumerate()
        .filter(|(_, p)| p.0 >= lo && p.0 <= hi)
        .map(|(i, _)| i)
        .collect();
    env_copy(env, &indices)
}

/// Cut the given points: copy them, then remove them from the envelope.
pub(crate) fn env_cut(
    env: &mut Vec<super::super::EnvPoint>,
    indices: &[usize],
) -> EnvelopeClipboard {
    let clipboard = env_copy(env, indices);
    env_delete(env, indices);
    clipboard
}

/// Delete the given points; returns how many were removed.
pub(crate) fn env_delete(env: &mut Vec<super::super::EnvPoint>, indices: &[usize]) -> usize {
    // Single retain pass; remove-per-index was O(n^2) on
    // select-all delete of a large envelope.
    let indices = valid_indices(env, indices);
    let count = indices.len();
    if count == 0 {
        return 0;
    }
    let drop: std::collections::HashSet<usize> = indices.into_iter().collect();
    let mut i = 0;
    env.retain(|_| {
        let keep = !drop.contains(&i);
        i += 1;
        keep
    });
    count
}

/// Set the given points to one value (context menu "Set to … dB").
pub(crate) fn env_set_value(env: &mut [super::super::EnvPoint], indices: &[usize], value: f32) {
    for i in valid_indices(env, indices) {
        env[i].1 = value;
    }
}

/// Reset the whole envelope to a single point at beat 0 ("Reset All").
pub(crate) fn env_reset(env: &mut Vec<super::super::EnvPoint>, value: f32) {
    env.clear();
    env.push(super::super::EnvPoint::new(0.0, value));
}

/// Actions from the envelope-point context menu. Labels come from
/// `gui_parity::ENVELOPE_CTX` so the two menus cannot drift apart.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum EnvMenuAction {
    /// Set to 6.0 / 0.0 / -Inf dB (linear gain: 1.995 / 1.0 / 0.0).
    SetGainDb(f32),
    SetTo,
    Cut,
    Copy,
    Paste,
    Delete,
    /// "Linear Fade" / "Fast Fade" / … / "Hold".
    Fade(&'static str),
    SelectAll,
    ResetAll,
}

/// Render the envelope-point context menu (Paste disabled when the
/// clipboard is empty). Call inside a context-menu closure.
pub(crate) fn envelope_point_menu_ui(
    ui: &mut egui::Ui,
    clipboard_empty: bool,
    current_curve: &str,
) -> Option<EnvMenuAction> {
    let mut chosen = None;
    for (label, _) in gui_parity::ENVELOPE_CTX {
        let action = match *label {
            "Set to 6.0 dB" => EnvMenuAction::SetGainDb(6.0),
            "Set to 0.0 dB" => EnvMenuAction::SetGainDb(0.0),
            "Set to -Inf dB" => EnvMenuAction::SetGainDb(f32::NEG_INFINITY),
            "Set To..." => EnvMenuAction::SetTo,
            "Cut" => EnvMenuAction::Cut,
            "Copy" => EnvMenuAction::Copy,
            "Paste" => EnvMenuAction::Paste,
            "Delete" => EnvMenuAction::Delete,
            "Select All" => EnvMenuAction::SelectAll,
            "Reset All" => EnvMenuAction::ResetAll,
            fade => EnvMenuAction::Fade(fade),
        };
        let enabled = action != EnvMenuAction::Paste || !clipboard_empty;
        let curve = match *label {
            "Linear Fade" => Some("linear"),
            "Fast Fade" => Some("fast"),
            "Slow Fade" => Some("slow"),
            "Smooth Fade" => Some("smooth"),
            "Sharp Fade" => Some("sharp"),
            "Hold" => Some("hold"),
            _ => None,
        };
        let text = if curve == Some(current_curve) {
            format!("\u{2713} {label}")
        } else if curve.is_some() {
            format!("   {label}")
        } else {
            label.to_string()
        };
        if ui
            .add_enabled(enabled, egui::Button::new(text).frame(false))
            .clicked()
        {
            chosen = Some(action);
            ui.close();
        }
    }
    chosen
}

/// Linear gain for a dB value from the envelope menu (-Inf dB = 0).
pub(crate) fn gain_from_db(db: f32) -> f32 {
    if db.is_finite() {
        10f32.powf(db / 20.0)
    } else if db > 0.0 {
        f32::MAX
    } else {
        0.0
    }
}

// ---------------------------------------------------------------------------
// Synthetic playback (reference 03, playing state) — no audio device
// ---------------------------------------------------------------------------

/// Deterministic playhead + meter model mirroring the live behaviour:
/// the playhead advances at `bpm`, wraps inside the loop region (or
/// stops at `end_beat`), current peaks decay at the mixer's
/// 0.82-per-frame-at-60fps rate, and peak-hold/clip come from
/// [`MeterState`]. Feed it peaks from anywhere (render, test signal).
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackSim {
    pub beat: f32,
    pub bpm: f64,
    pub playing: bool,
    pub loop_region: Option<(f32, f32)>,
    pub end_beat: f32,
    /// Current (decaying) per-channel peak level, linear.
    pub level: (f32, f32),
    pub meter: MeterState,
    /// How many times the loop has wrapped.
    pub loop_count: u32,
}

impl Default for PlaybackSim {
    fn default() -> Self {
        Self {
            beat: 0.0,
            bpm: 120.0,
            playing: false,
            loop_region: None,
            end_beat: 64.0,
            level: (0.0, 0.0),
            meter: MeterState::default(),
            loop_count: 0,
        }
    }
}

impl PlaybackSim {
    pub(crate) fn play(&mut self) {
        self.playing = true;
    }

    pub(crate) fn stop(&mut self) {
        self.playing = false;
    }

    pub(crate) fn seek(&mut self, beat: f32) {
        self.beat = clamp_finite(beat, 0.0, self.end_beat.max(0.0));
    }

    /// Advance by `dt_secs`, feeding this frame's stereo peaks.
    /// Returns the new playhead beat. Meter/level keep decaying even
    /// while stopped (peaks are then ignored, as with no player).
    pub(crate) fn advance(&mut self, dt_secs: f32, peaks: (f32, f32)) -> f32 {
        let dt = if dt_secs.is_finite() {
            dt_secs.max(0.0)
        } else {
            0.0
        };
        if self.playing && dt > 0.0 {
            let bpm = if self.bpm.is_finite() && self.bpm > 0.0 {
                self.bpm
            } else {
                120.0
            };
            self.beat += (dt as f64 * bpm / 60.0) as f32;
            match self.loop_region {
                Some((start, end)) if end > start && self.beat >= end => {
                    let len = end - start;
                    let wraps = ((self.beat - start) / len).floor();
                    self.loop_count += wraps.max(1.0) as u32;
                    self.beat = start + (self.beat - start).rem_euclid(len);
                }
                _ => {
                    if self.beat >= self.end_beat {
                        self.beat = self.end_beat;
                        self.playing = false;
                    }
                }
            }
        }
        let peaks = if self.playing {
            (finite_or(peaks.0.abs(), 0.0), finite_or(peaks.1.abs(), 0.0))
        } else {
            (0.0, 0.0)
        };
        // Same decay as poll_output_meters: 0.82 per frame at 60 fps.
        let decay = 0.82f32.powf(dt * 60.0);
        self.level = (
            (self.level.0 * decay).max(peaks.0),
            (self.level.1 * decay).max(peaks.1),
        );
        self.meter.update(peaks, dt);
        self.beat
    }
}

/// Deterministic synthetic stereo peak at a beat (for demos/tests):
/// a beat-accented pulse, right channel slightly quieter and offset.
pub(crate) fn synthetic_peak(beat: f32) -> (f32, f32) {
    let pulse = |phase: f32| {
        let frac = phase.rem_euclid(1.0);
        (1.0 - frac) * (1.0 - frac)
    };
    let accent = if beat.rem_euclid(4.0) < 1.0 {
        0.95
    } else {
        0.7
    };
    (accent * pulse(beat), accent * 0.85 * pulse(beat + 0.5))
}

// ---------------------------------------------------------------------------
// AlkaliApp windows (integration surface)
// ---------------------------------------------------------------------------

impl AlkaliApp {
    /// Plug-In Chooser window. The target track is pinned and the
    /// chain snapshotted when the window opens: switching tracks
    /// while it is open neither retargets OK nor discards edits, and
    /// Cancel / X / Esc restore the snapshot and reseed on reopen.
    pub(crate) fn plugin_chooser_window_c(&mut self, ctx: &egui::Context) {
        if self.ext.full_c.plugin_chooser_track.is_none() {
            let track = self.tracks.get(self.current_track);
            self.ext.full_c.plugin_chooser.chain =
                track.map(PluginChain::from_track).unwrap_or_default();
            self.ext.full_c.plugin_chooser.preset_name = self
                .ext
                .full_c
                .plugin_chooser
                .chain
                .selected
                .and_then(|i| self.ext.full_c.plugin_chooser.chain.slots.get(i))
                .map(|slot| slot.preset_name.clone())
                .unwrap_or_default();
            self.ext.full_c.plugin_chooser_snapshot =
                Some(self.ext.full_c.plugin_chooser.chain.clone());
            self.ext.full_c.plugin_chooser_track = Some(self.current_track);
            self.ext.full_c.plugin_chooser_target_name = track
                .map(|t| t.name.clone())
                .unwrap_or_else(|| "(no track)".into());
            // Only confirm empty-chain OK when it would clear something.
            self.ext.full_c.plugin_chooser.confirm_clear_insert =
                self.ext.full_c.plugin_chooser.chain.slots.is_empty();
            self.ext.full_c.plugin_chooser.search_focused = false;
            self.ext.full_c.plugin_chooser.notice = None;
        }
        let pinned = self
            .ext
            .full_c
            .plugin_chooser_track
            .unwrap_or(self.current_track);
        self.ext.full_c.plugin_chooser.target_name =
            self.ext.full_c.plugin_chooser_target_name.clone();
        self.ext.full_c.plugin_chooser.target_note = if pinned != self.current_track {
            let current = self
                .tracks
                .get(self.current_track)
                .map(|t| t.name.as_str())
                .unwrap_or("(none)");
            format!("Current track is now {current}; OK still applies to the pinned target above.")
        } else {
            String::new()
        };

        let esc =
            ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !ctx.egui_wants_keyboard_input();
        let mut open = true;
        let mut actions = Vec::new();
        let title = format!(
            "Plug-In Chooser - {}",
            self.ext.full_c.plugin_chooser_target_name
        );
        egui::Window::new("Plug-In Chooser")
            .id(egui::Id::new("plugin-chooser-window"))
            .title_bar(false)
            .collapsible(false)
            .frame(super::super::gui_dialogs::dialog_frame())
            .open(&mut open)
            .default_pos([260.0, 90.0])
            .default_size([980.0, 560.0])
            .min_size([760.0, 440.0])
            .show(ctx, |ui| {
                super::super::gui_dialogs::style_dialog_ui(ui);
                match super::super::gui_dialogs::dialog_title_bar(ui, &title, true) {
                    Some(super::super::gui_dialogs::DialogTitleAction::Help) => {
                        actions.push(PluginChooserAction::Help);
                    }
                    Some(super::super::gui_dialogs::DialogTitleAction::Close) => {
                        actions.push(PluginChooserAction::Close);
                    }
                    None => {}
                }
                actions.extend(plugin_chooser_ui(ui, &mut self.ext.full_c.plugin_chooser));
            });

        let mut close_cancel = esc || !open;
        for action in actions {
            match action {
                PluginChooserAction::ApplyToTrack => {
                    let target_ok = self
                        .tracks
                        .get(pinned)
                        .is_some_and(|t| t.name == self.ext.full_c.plugin_chooser_target_name);
                    if target_ok {
                        self.push_undo();
                        let chain = self.ext.full_c.plugin_chooser.chain.clone();
                        if let Some(track) = self.tracks.get_mut(pinned) {
                            let inaudible = chain.apply_to_track(track);
                            self.status = if inaudible > 0 {
                                format!(
                                    "Plug-in chain applied to {} ({} slots; built-ins + first plug-in audible, {inaudible} further plug-in slot(s) stored but not audible yet)",
                                    self.ext.full_c.plugin_chooser_target_name,
                                    chain.slots.len()
                                )
                            } else {
                                format!(
                                    "Plug-in chain applied to {} ({} slots)",
                                    self.ext.full_c.plugin_chooser_target_name,
                                    chain.slots.len()
                                )
                            };
                        }
                    } else {
                        self.status =
                            "Plug-in chooser target track changed; nothing applied".into();
                    }
                    self.ext.full_c.plugin_chooser_track = None;
                    self.ext.full_c.plugin_chooser_snapshot = None;
                    self.show_plugin_chooser = false;
                    close_cancel = false;
                }
                PluginChooserAction::Close => close_cancel = true,
                PluginChooserAction::Help => {
                    self.show_help_contents = true;
                    self.status =
                        "Plug-In Chooser: double-click or Add to build the chain, OK applies it"
                            .into();
                }
                PluginChooserAction::Scanned { found, errors } => {
                    self.status = format!("Plug-in scan: {found} found, {errors} errors");
                }
                _ => {}
            }
        }
        if close_cancel {
            // Cancel truly cancels: restore the opening snapshot and
            // clear the pin so reopening reseeds from the track.
            if let Some(snapshot) = self.ext.full_c.plugin_chooser_snapshot.take() {
                self.ext.full_c.plugin_chooser.chain = snapshot;
            }
            self.ext.full_c.plugin_chooser_track = None;
            self.show_plugin_chooser = false;
            self.status = "Plug-in chooser cancelled; chain unchanged".into();
        }
    }

    /// Soft Synth Properties body, shared by the floating window and
    /// the bottom dock tab (Alt+8); keyboard auditions through the
    /// existing live synth / plug-in instrument path.
    pub(crate) fn soft_synth_body_c(&mut self, ui: &mut egui::Ui) {
        if self.ext.full_c.synth_track != Some(self.current_track) {
            if let Some(track) = self.tracks.get(self.current_track) {
                self.ext.full_c.synth = SoftSynthState::from_track(track);
            }
            self.ext.full_c.synth_track = Some(self.current_track);
        }
        let synth_name = if self.ext.full_c.synth.soundfont_path.is_empty() {
            "Built-in Soft Synth".to_string()
        } else {
            std::path::Path::new(&self.ext.full_c.synth.soundfont_path)
                .file_stem()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Soft Synth".into())
        };
        let actions = soft_synth_ui(ui, &mut self.ext.full_c.synth, &synth_name);
        let mut apply = false;
        let mut undo_first = false;
        for action in actions {
            match action {
                SynthAction::NoteOn { note, velocity } => {
                    self.audition_note(self.current_track, note, velocity);
                }
                SynthAction::NoteOff { note } => self.audition_note_off(note),
                SynthAction::ProgramChanged(program) => {
                    apply = true;
                    undo_first = true;
                    self.status = format!("Program {program}: {}", gm_program_name(program));
                }
                SynthAction::BankChanged(_) | SynthAction::SoundfontChanged(_) => {
                    apply = true;
                    undo_first = true;
                }
                SynthAction::MixerChanged => apply = true,
            }
        }
        if apply {
            if undo_first {
                self.push_undo();
            }
            let synth = self.ext.full_c.synth.clone();
            if let Some(track) = self.tracks.get_mut(self.current_track) {
                synth.apply_to_track(track);
            }
        }
    }

    pub(crate) fn soft_synth_window_c(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut close = false;
        egui::Window::new("Soft Synth Properties")
            .id(egui::Id::new("soft-synth-window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .frame(super::super::gui_dialogs::dialog_frame())
            .open(&mut open)
            .default_pos([560.0, 120.0])
            .default_size([485.0, 380.0])
            .min_size([460.0, 340.0])
            .show(ctx, |ui| {
                super::super::gui_dialogs::style_dialog_ui(ui);
                if let Some(super::super::gui_dialogs::DialogTitleAction::Close) =
                    super::super::gui_dialogs::dialog_title_bar(ui, "Soft Synth Properties", false)
                {
                    close = true;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.soft_synth_body_c(ui));
            });
        if !open || close {
            self.show_synth = false;
            if let Some(note) = self.ext.full_c.synth.pressed_note.take() {
                self.audition_note_off(note);
            }
        }
    }

    /// Surround Panner body, shared by the floating window and dock tab.
    pub(crate) fn surround_body_c(&mut self, ui: &mut egui::Ui) {
        if self.ext.full_c.surround_track != Some(self.current_track) {
            if let Some(track) = self.tracks.get(self.current_track) {
                self.ext.full_c.surround = SurroundState::from_track(track);
            }
            self.ext.full_c.surround_track = Some(self.current_track);
        }
        let track_name = self
            .tracks
            .get(self.current_track)
            .map(|t| t.name.clone())
            .unwrap_or_else(|| "No track".into());
        let cursor = self.cursor_beat;
        if !self.master_bus_surround {
            ui.heading("No Surround Project");
            ui.label("This project is stereo. Enable 5.1 surround to pan tracks in surround.");
            if ui.button("Enable 5.1 Surround").clicked() {
                self.master_bus_surround = true;
                self.status = "5.1 surround project enabled".into();
            }
            return;
        }
        let actions = surround_panner_ui(ui, &mut self.ext.full_c.surround, cursor, &track_name);
        if !actions.is_empty() {
            if actions.iter().any(|a| {
                matches!(
                    a,
                    SurroundAction::KeyframeAdded(_)
                        | SurroundAction::KeyframeDeleted(_)
                        | SurroundAction::Cleared
                )
            }) {
                self.push_undo();
            }
            let surround = self.ext.full_c.surround.clone();
            if let Some(track) = self.tracks.get_mut(self.current_track) {
                surround.apply_to_track(track);
            }
        }
    }

    pub(crate) fn surround_window_c(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut close = false;
        egui::Window::new("Surround Panner")
            .id(egui::Id::new("surround-panner-window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .frame(super::super::gui_dialogs::dialog_frame())
            .open(&mut open)
            .default_pos([640.0, 140.0])
            .default_size([292.0, 470.0])
            .min_size([260.0, 400.0])
            .max_size([340.0, 900.0])
            .show(ctx, |ui| {
                super::super::gui_dialogs::style_dialog_ui(ui);
                if let Some(super::super::gui_dialogs::DialogTitleAction::Close) =
                    super::super::gui_dialogs::dialog_title_bar(ui, "Surround Panner", false)
                {
                    close = true;
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.surround_body_c(ui));
            });
        if !open || close {
            self.show_surround = false;
        }
    }

    /// Track Properties body, shared by the floating window and dock tab.
    pub(crate) fn track_properties_body_c(&mut self, ui: &mut egui::Ui) {
        if self.ext.full_c.track_props_track != Some(self.current_track) {
            if let Some(track) = self.tracks.get(self.current_track) {
                let tab = self.ext.full_c.track_props.tab;
                self.ext.full_c.track_props = TrackPropsState::from_track(track);
                self.ext.full_c.track_props.tab = tab;
            }
            self.ext.full_c.track_props_track = Some(self.current_track);
        }
        // Stereo peaks + source info, computed once per source.
        let source = self.ext.full_c.track_props.source.clone();
        let cache_hit = self
            .ext
            .full_c
            .track_props_preview
            .as_ref()
            .is_some_and(|(src, ..)| *src == source);
        if !cache_hit {
            let (left, right, info) = match load_source(&source) {
                Some(wav) => {
                    let (left, right) = stereo_peaks(&wav, 1024);
                    let path = std::path::Path::new(&source);
                    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
                    let info = TrackPropsInfo {
                        copyright: self.project_copyright.clone(),
                        attributes: format!(
                            "{} Hz, {}",
                            group_thousands(wav.sample_rate as u64),
                            if wav.channels > 1 { "Stereo" } else { "Mono" }
                        ),
                        tempo: self
                            .ext
                            .full_c
                            .track_props
                            .detected_bpm
                            .map(|bpm| format!("{bpm:.3} BPM"))
                            .unwrap_or_default(),
                        size: if size > 0 {
                            format!(
                                "{:.1} MB, {} samples",
                                size as f64 / 1_000_000.0,
                                group_thousands(wav.frames() as u64)
                            )
                        } else {
                            format!("{} samples", group_thousands(wav.frames() as u64))
                        },
                        file_name: path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| source.clone()),
                        location: path
                            .parent()
                            .map(|d| d.to_string_lossy().into_owned())
                            .unwrap_or_default(),
                        duration_secs: wav.duration_seconds() as f32,
                    };
                    (left, right, info)
                }
                None => (Vec::new(), Vec::new(), TrackPropsInfo::default()),
            };
            self.ext.full_c.track_props_preview = Some((source.clone(), left, right, info));
        }
        let (_, left, right, info) = self
            .ext
            .full_c
            .track_props_preview
            .clone()
            .unwrap_or_default();
        let dirty = self
            .tracks
            .get(self.current_track)
            .is_some_and(|t| self.ext.full_c.track_props.differs_from(t));
        let position = fmt_pos(self.cursor_beat, self.time_sig_num, self.time_sig_den);
        let beats_per_bar = self.per_bar();
        let actions = track_properties_ui(
            ui,
            &mut self.ext.full_c.track_props,
            &left,
            &right,
            &info,
            beats_per_bar,
            &position,
            dirty,
        );
        for action in actions {
            match action {
                TrackPropsAction::Apply => {
                    self.push_undo();
                    let props = self.ext.full_c.track_props.clone();
                    if let Some(track) = self.tracks.get_mut(self.current_track) {
                        props.apply_to_track(track);
                    }
                    self.status = "Track properties applied".into();
                }
                TrackPropsAction::Revert => {
                    if let Some(track) = self.tracks.get(self.current_track) {
                        let tab = self.ext.full_c.track_props.tab;
                        self.ext.full_c.track_props = TrackPropsState::from_track(track);
                        self.ext.full_c.track_props.tab = tab;
                    }
                }
                TrackPropsAction::ReloadSource => {
                    self.peaks.remove(&source);
                    self.ext.full_c.track_props_preview = None;
                    self.status = format!("Reloaded {source}");
                }
                TrackPropsAction::Preview => match load_source(&source) {
                    Some(wav) => {
                        let end = wav.duration_seconds();
                        self.play_wav_slice(&wav, 0.0, end, None, "Track preview");
                    }
                    None => self.status = "Track preview: source not loadable".into(),
                },
                TrackPropsAction::StopPreview => {
                    self.player = None;
                }
                TrackPropsAction::OpenListEditor => {
                    self.show_event_list = true;
                }
                TrackPropsAction::ReplaceSource => {
                    if let Some(path) = rfd::FileDialog::new()
                        .add_filter(
                            "Audio / MIDI",
                            &[
                                "wav", "aif", "aiff", "flac", "mp3", "ogg", "opus", "mid", "midi",
                            ],
                        )
                        .pick_file()
                    {
                        self.ext.full_c.track_props.source = path.to_string_lossy().into_owned();
                    }
                }
            }
        }
    }

    pub(crate) fn track_properties_window_c(&mut self, ctx: &egui::Context) {
        let mut open = true;
        let mut close = false;
        egui::Window::new("Track Properties")
            .id(egui::Id::new("track-properties-window"))
            .title_bar(false)
            .collapsible(false)
            .resizable(true)
            .frame(super::super::gui_dialogs::dialog_frame())
            .open(&mut open)
            .default_pos([300.0, 90.0])
            .default_size([980.0, 560.0])
            .min_size([640.0, 420.0])
            .show(ctx, |ui| {
                super::super::gui_dialogs::style_dialog_ui(ui);
                if let Some(super::super::gui_dialogs::DialogTitleAction::Close) =
                    super::super::gui_dialogs::dialog_title_bar(ui, "Track Properties", false)
                {
                    close = true;
                }
                egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.track_properties_body_c(ui));
            });
        if !open || close {
            self.show_track_props = false;
        }
    }

    /// Ruler context from current project settings.
    pub(crate) fn ruler_context_c(&self) -> RulerContext {
        RulerContext {
            bpm: self.bpm,
            sample_rate: self.ext.device.sample_rate,
            sig_num: self.time_sig_num,
            sig_den: self.time_sig_den,
            offset_secs: self.ext.full_c.ruler_offset_secs,
        }
    }

    /// Readout for a beat in the selected ruler format.
    pub(crate) fn ruler_readout_c(&self, beat: f32) -> String {
        format_readout(self.ext.full_c.ruler_format, beat, &self.ruler_context_c())
    }

    /// Draw the time ruler in `rect` using the selected format.
    pub(crate) fn draw_time_ruler_c(
        &self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        view_start_beat: f32,
        px_per_beat: f32,
    ) {
        draw_time_ruler(
            ui,
            rect,
            self.ext.full_c.ruler_format,
            view_start_beat,
            px_per_beat,
            &self.ruler_context_c(),
        );
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_entry(name: &str, vendor: &str, category: &str, format: PluginFormat) -> PluginEntry {
        PluginEntry {
            name: name.into(),
            vendor: vendor.into(),
            category: category.into(),
            path: format!(
                "/plugins/{}.{}",
                name.replace(' ', "_"),
                format.label().to_lowercase()
            ),
            id: format!("id.{name}"),
            format,
            is_instrument: category == "Instrument",
            automatable: name != "Static",
        }
    }

    fn fake_entries() -> Vec<PluginEntry> {
        vec![
            fake_entry("Big Verb", "Acme", "Reverb", PluginFormat::Clap),
            fake_entry("Echo Box", "Acme", "Delay", PluginFormat::Vst3),
            fake_entry("Mega Synth", "Beta", "Instrument", PluginFormat::Clap),
            fake_entry("Static", "", "", PluginFormat::Vst3),
            PluginEntry::builtin("EQ", "EQ / Filter"),
        ]
    }

    #[test]
    fn plugin_grouping_and_tree() {
        let entries = fake_entries();
        let by_category = group_plugins(&entries, PluginGroupBy::Category);
        let labels: Vec<&str> = by_category.iter().map(|g| g.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "Delay",
                "EQ / Filter",
                "Instrument",
                "Reverb",
                "Uncategorised"
            ]
        );

        let by_vendor = group_plugins(&entries, PluginGroupBy::Vendor);
        let acme = by_vendor.iter().find(|g| g.label == "Acme").unwrap();
        assert_eq!(acme.indices.len(), 2);
        // Name-sorted inside the group.
        assert_eq!(entries[acme.indices[0]].name, "Big Verb");
        assert!(by_vendor.iter().any(|g| g.label == "Unknown vendor"));

        let by_format = group_plugins(&entries, PluginGroupBy::Format);
        assert_eq!(by_format.len(), 3);

        let tree = category_tree(&entries);
        assert_eq!(tree[0].label, "Audio FX");
        assert_eq!(tree[0].count, 5);
        let third_party = tree.iter().find(|n| n.label == "Third Party").unwrap();
        assert_eq!(third_party.count, 4);
        let automatable = tree.iter().find(|n| n.label == "Automatable").unwrap();
        assert_eq!(automatable.count, 4, "Static is not automatable");
        assert!(tree
            .iter()
            .any(|n| n.filter == PluginFilter::Vendor("Beta".into())));
        assert!(
            !tree.iter().any(|n| n.label == "Alkali"),
            "house vendor hidden"
        );

        assert!(PluginFilter::Instruments.matches(&entries[2]));
        assert!(!PluginFilter::Effects.matches(&entries[2]));
        assert!(PluginFilter::Category("Reverb".into()).matches(&entries[0]));
    }

    #[test]
    fn plugin_scan_parsing_and_dedup() {
        // VST3 scan line parsing (missing bundle: category inferred).
        let entry = PluginEntry::from_vst3_scan_line("Echo Box (/tmp/echo.vst3)").unwrap();
        assert_eq!(entry.name, "Echo Box");
        assert_eq!(entry.path, "/tmp/echo.vst3");
        assert_eq!(entry.format, PluginFormat::Vst3);
        assert_eq!(entry.category, "Delay");
        assert!(PluginEntry::from_vst3_scan_line("no parens here").is_none());
        assert!(PluginEntry::from_vst3_scan_line(" (/tmp/x.vst3)").is_none());

        assert_eq!(infer_category("Plate Reverb Deluxe", false), "Reverb");
        assert_eq!(infer_category("Mystery Box", true), "Instrument");
        assert_eq!(infer_category("Mystery Box", false), "Effect");

        let mut entries = fake_entries();
        entries.push(entries[0].clone());
        assert_eq!(dedup_entries(entries).len(), 5);

        // Built-ins are always present even with nothing scanned.
        let state = PluginChooserState::default();
        assert!(!state.entries.is_empty());
        assert!(state
            .entries
            .iter()
            .all(|e| e.format == PluginFormat::Builtin));
    }

    #[test]
    fn plugin_chain_ops_and_preset() {
        let entries = fake_entries();
        let mut chain = PluginChain::default();
        assert_eq!(chain.add(entries[0].clone()), 0);
        assert_eq!(chain.add(entries[1].clone()), 1);
        assert_eq!(chain.add(entries[0].clone()), 2, "duplicates allowed");
        assert_eq!(chain.selected, Some(2));

        assert_eq!(chain.toggle_bypass(1), Some(true));
        assert_eq!(chain.active_slots().count(), 2);
        assert_eq!(chain.toggle_bypass(99), None);

        assert!(chain.move_slot(2, 0));
        assert_eq!(chain.selected, Some(0));
        assert!(!chain.move_slot(0, 99));

        assert!(chain.set_preset(0, "Warm", vec![(3, 0.5)], "aGk="));
        assert_eq!(chain.slots[0].preset_name, "Warm");
        assert!(!chain.set_preset(99, "x", vec![], ""));

        // Preset JSON round-trip (packaged chain).
        let restored = PluginChain::from_preset_json(&chain.preset_json()).unwrap();
        assert_eq!(restored.slots, chain.slots);
        assert!(PluginChain::from_preset_json("not json").is_err());

        let removed = chain.remove(0).unwrap();
        assert_eq!(removed.preset_name, "Warm");
        assert_eq!(chain.slots.len(), 2);
        assert!(chain.remove(99).is_none());
        chain.clear();
        assert!(chain.slots.is_empty());
        assert_eq!(chain.selected, None);
    }

    #[test]
    fn plugin_chain_track_roundtrip() {
        let mut track = blank_track("T", "loop", [1, 2, 3]);
        assert!(PluginChain::from_track(&track).slots.is_empty());

        let entries = fake_entries();
        let mut chain = PluginChain::default();
        chain.add(entries[0].clone());
        chain.add(entries[1].clone());
        // Whole chain persists; first active third-party slot mirrors
        // to legacy fields, the second is stored but inaudible (1).
        assert_eq!(chain.apply_to_track(&mut track), 1);
        assert_eq!(track.plugin_id, "id.Big Verb");
        assert_eq!(track.plugin_path, entries[0].path);
        assert_eq!(PluginChain::from_track(&track).slots.len(), 2);

        // Bypassing the first slot promotes the second.
        chain.set_bypass(0, true);
        assert_eq!(chain.apply_to_track(&mut track), 0);
        assert_eq!(track.plugin_id, "id.Echo Box");

        // Fully bypassed clears the legacy insert but keeps the chain.
        chain.set_bypass(1, true);
        chain.apply_to_track(&mut track);
        assert!(track.plugin_id.is_empty() && track.plugin_path.is_empty());
        let kept = PluginChain::from_track(&track);
        assert_eq!(kept.slots.len(), 2);
        assert!(kept.slots.iter().all(|s| s.bypassed));
        // Empty chain clears everything.
        chain.clear();
        chain.apply_to_track(&mut track);
        assert!(track.plugin_chain_json.is_empty());
        assert!(PluginChain::from_track(&track).slots.is_empty());

        // And back: a stored plug-in seeds a one-slot chain.
        track.plugin_path = "/p/verb.clap".into();
        track.plugin_id = "id.verb".into();
        track.param_values = vec![(1, 2.0)];
        let seeded = PluginChain::from_track(&track);
        assert_eq!(seeded.slots.len(), 1);
        assert_eq!(seeded.slots[0].entry.format, PluginFormat::Clap);
        assert_eq!(seeded.slots[0].param_values, vec![(1, 2.0)]);
    }

    #[test]
    fn builtin_removal_and_bypass_reset_fx() {
        let mut track = blank_track("T", "loop", [1, 2, 3]);
        track.fx_reverb_mix = 0.6;
        track.clip_gain = 0.5;
        let builtins = builtin_plugin_entries();
        let reverb = builtins.iter().find(|e| e.name == "Reverb").unwrap();
        let comp = builtins.iter().find(|e| e.name == "Compressor").unwrap();
        let mut chain = PluginChain::default();
        chain.add(reverb.clone());
        chain.add(comp.clone());
        // Amounts seeded from defaults, not max-merged with old values.
        assert_eq!(PluginChain::builtin_amount(&chain.slots[0]), 0.25);
        chain.apply_to_track(&mut track);
        assert_eq!(track.fx_reverb_mix, 0.25);
        assert_eq!(track.clip_gain, 0.9);
        // Slider amount is honoured.
        chain.slots[0].param_values = vec![(0, 0.5)];
        chain.apply_to_track(&mut track);
        assert_eq!(track.fx_reverb_mix, 0.5);
        // Bypass resets; removal resets; empty chain resets all.
        chain.set_bypass(0, true);
        chain.apply_to_track(&mut track);
        assert_eq!(track.fx_reverb_mix, 0.0);
        chain.remove(1);
        chain.apply_to_track(&mut track);
        assert_eq!(track.clip_gain, 1.0, "compressor removal restores gain");
        chain.clear();
        track.eq_mid = 3.0;
        chain.apply_to_track(&mut track);
        assert_eq!(track.eq_mid, 0.0);
    }

    #[test]
    fn builtin_first_does_not_silence_third_party() {
        let mut track = blank_track("T", "loop", [1, 2, 3]);
        let entries = fake_entries();
        let mut chain = PluginChain::default();
        chain.add(PluginEntry::builtin("Reverb", "Reverb"));
        chain.add(entries[0].clone());
        chain.add(entries[1].clone());
        // Built-in audible via FX fields, first plug-in via legacy
        // insert, second plug-in honestly reported inaudible.
        assert_eq!(chain.apply_to_track(&mut track), 1);
        assert_eq!(track.fx_reverb_mix, 0.25);
        assert_eq!(track.plugin_id, "id.Big Verb");
        assert_eq!(chain.inaudible_active_count(), 1);
    }

    #[test]
    fn chooser_visible_filter_and_search() {
        let mut state = PluginChooserState {
            entries: fake_entries(),
            ..PluginChooserState::default()
        };
        assert_eq!(state.visible_indices().len(), 5);
        state.filter = PluginFilter::Vendor("Acme".into());
        assert_eq!(state.visible_indices().len(), 2);
        state.filter = PluginFilter::All;
        state.search = "synth".into();
        let visible = state.visible_indices_cached();
        assert_eq!(visible.len(), 1);
        assert_eq!(state.entries[visible[0]].name, "Mega Synth");
        state.selected_entry = Some(visible[0]);
        assert_eq!(state.add_selected(), Some(0));
        assert_eq!(state.chain.slots[0].entry.name, "Mega Synth");
    }

    #[test]
    fn chooser_hides_disabled_instruments_only() {
        let mut state = PluginChooserState {
            entries: fake_entries(),
            disabled_instruments: vec!["mega synth".into(), "EQ".into()],
            ..PluginChooserState::default()
        };
        let names: Vec<&str> = state
            .visible_indices()
            .iter()
            .map(|&i| state.entries[i].name.as_str())
            .collect();
        assert!(!names.contains(&"Mega Synth"), "disabled instrument hidden");
        assert!(names.contains(&"EQ"), "effects are never hidden");
        state.disabled_instruments.clear();
        assert_eq!(state.visible_indices().len(), 5, "re-enable restores");
    }

    #[test]
    fn gm_programs_and_synth_state() {
        assert_eq!(GM_PROGRAMS.len(), 128);
        assert_eq!(gm_program_name(0), "Piano 1");
        assert_eq!(gm_program_name(56), "Trumpet");
        assert_eq!(gm_program_name(127), "Gunshot");
        assert_eq!(gm_program_name(200), "Gunshot", "clamped");
        assert_eq!(gm_family(0), "Piano");
        assert_eq!(gm_family(40), "Strings");
        assert_eq!(gm_family(120), "Sound Effects");

        let mut synth = SoftSynthState::default();
        assert_eq!(synth.step_program(-1), 127, "wraps down");
        assert_eq!(synth.step_program(1), 0, "wraps up");
        synth.set_bank(0x1234 & 0x3FFF);
        assert_eq!(synth.bank(), 0x1234 & 0x3FFF);
        assert_eq!(synth.base_note(), 60);
        synth.octave = 3;
        assert_eq!(synth.base_note(), 48);

        synth.volume = 99.0;
        synth.pan = -99.0;
        synth.sanitize();
        assert_eq!(synth.volume, 1.5);
        assert_eq!(synth.pan, -1.0);
    }

    #[test]
    fn synth_track_roundtrip() {
        let mut track = blank_track("Keys", "midi", [1, 2, 3]);
        let synth = SoftSynthState {
            soundfont_path: "/fonts/piano.sf2".into(),
            bank_msb: 1,
            bank_lsb: 2,
            program: 4,
            volume: 0.9,
            pan: -0.25,
            channel: 3,
            ..SoftSynthState::default()
        };
        synth.apply_to_track(&mut track);
        assert_eq!(track.soundfont, "/fonts/piano.sf2");
        assert_eq!(track.volume, 0.9);
        assert_eq!(track.midi_channel, 3);
        assert_eq!(env_at(&track.pan_env, 0.0, 0.0), -0.25);
        // Bank/program persisted in track fields (bank also as CC 0/32).
        assert_eq!((track.synth_bank_msb, track.synth_bank_lsb), (1, 2));
        assert_eq!(track.synth_program, 4);
        let back = SoftSynthState::from_track(&track);
        assert_eq!((back.bank_msb, back.bank_lsb), (1, 2));
        assert_eq!(back.program, 4);
        assert_eq!(back.soundfont_path, "/fonts/piano.sf2");
        // Re-applying with bank 0 removes the CC pair (no duplicates).
        let mut synth2 = synth.clone();
        synth2.set_bank(0);
        synth2.apply_to_track(&mut track);
        synth2.apply_to_track(&mut track);
        assert!(track
            .cc_events
            .iter()
            .all(|&(_, c, _, _)| c != 0 && c != 32));
    }

    #[test]
    fn piano_geometry() {
        assert!(is_black_key(61));
        assert!(!is_black_key(60));
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(61), "C#4");
        assert_eq!(note_name(0), "C-1");
        assert_eq!(note_name(127), "G9");

        // 2 octaves from C4 in a 280x84 strip: 14 white keys, 20px each.
        let rect = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(280.0, 84.0));
        // Bottom strip is all white keys.
        assert_eq!(piano_key_at(rect, egui::pos2(10.0, 80.0), 60, 2), Some(60));
        assert_eq!(piano_key_at(rect, egui::pos2(30.0, 80.0), 60, 2), Some(62));
        // Top strip on the C/D boundary is C#.
        assert_eq!(piano_key_at(rect, egui::pos2(20.0, 10.0), 60, 2), Some(61));
        // No black key between E and F (boundary at x=60).
        assert_eq!(piano_key_at(rect, egui::pos2(59.0, 10.0), 60, 2), Some(64));
        assert_eq!(piano_key_at(rect, egui::pos2(61.0, 10.0), 60, 2), Some(65));
        assert_eq!(piano_key_at(rect, egui::pos2(-5.0, 10.0), 60, 2), None);
        assert_eq!(piano_key_at(rect, egui::pos2(10.0, 10.0), 60, 0), None);
    }

    #[test]
    fn surround_pan_law() {
        // Front centre: L/R unity each (√2 corner boost, as rendered),
        // centre 0.7, rears silent.
        let g = surround_gains(0.0, -1.0, 0.8, 0.7);
        assert!((g.l - 1.0).abs() < 1e-6);
        assert!((g.r - g.l).abs() < 1e-6);
        assert!((g.c - 0.7).abs() < 1e-6);
        assert_eq!(g.ls, 0.0);
        assert_eq!(g.rs, 0.0);
        assert_eq!(g.lfe, 0.8);

        // Hard front-left corner: L at √2 (+3 dB), rest silent.
        let g = surround_gains(-1.0, -1.0, 0.0, 0.7);
        assert!((g.l - std::f32::consts::SQRT_2).abs() < 1e-6, "{}", g.l);
        assert_eq!((g.r, g.c, g.ls, g.rs), (0.0, 0.0, 0.0, 0.0));

        // Rear right, and constant power across the front arc.
        let g = surround_gains(1.0, 1.0, 2.0, 0.7);
        assert!((g.rs - std::f32::consts::SQRT_2).abs() < 1e-6);
        assert_eq!(g.lfe, 1.5, "LFE clamped");
        for x in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            let g = surround_gains(x, -1.0, 0.0, 0.0);
            // √2 boost: total front power is 2 across the arc.
            let power = g.l * g.l + g.r * g.r;
            assert!((power - 2.0).abs() < 1e-5, "x={x} power={power}");
        }
        // Non-finite input cannot poison the gains.
        let g = surround_gains(f32::NAN, f32::INFINITY, f32::NAN, 0.7);
        assert!(g.as_array().iter().all(|v| v.is_finite()));
        assert_eq!(gain_db_label(0.0), "-Inf");
        assert_eq!(gain_db_label(1.0), "0.0");
        assert_eq!(SPEAKERS_5_1.len(), 6);
        assert_eq!(SPEAKERS_5_1[3].0, "LFE");
    }

    #[test]
    fn surround_keyframes() {
        let mut state = SurroundState {
            x: -1.0,
            y: -1.0,
            lfe: 0.5,
            smoothness: 0.0, // linear for exact midpoint maths
            ..SurroundState::default()
        };
        assert_eq!(
            state.position_at(10.0),
            (-1.0, -1.0, 0.5),
            "no keys: static"
        );
        assert_eq!(state.add_keyframe(0.0), 0);
        state.x = 1.0;
        state.y = 1.0;
        state.lfe = 1.0;
        assert_eq!(state.add_keyframe(8.0), 1);
        // Re-adding at the same beat replaces instead of duplicating.
        state.x = 0.5;
        assert_eq!(state.add_keyframe(8.0), 1);
        assert_eq!(state.keyframes.len(), 2);
        assert_eq!(state.keyframes[1].x, 0.5);

        let (x, y, lfe) = state.position_at(4.0);
        assert!((x - -0.25).abs() < 1e-6 && (y - 0.0).abs() < 1e-6 && (lfe - 0.75).abs() < 1e-6);
        assert_eq!(state.position_at(-4.0).0, -1.0, "holds first");
        assert_eq!(state.position_at(99.0).0, 0.5, "holds last");

        // Move in time: order and selection follow.
        assert!(state.move_keyframe(1, 2.0, 0.5, 1.0));
        assert_eq!(state.keyframes[1].beat, 2.0);
        assert!(state.move_keyframe(1, 16.0, 0.5, 1.0));
        assert_eq!(state.selected, Some(1));
        assert!(!state.move_keyframe(99, 0.0, 0.0, 0.0));

        assert!(state.delete_keyframe_at(16.1, 0.25));
        assert_eq!(state.keyframes.len(), 1);
        assert!(!state.delete_keyframe_at(16.0, 0.25));
        assert!(state.delete_keyframe(0).is_some());
        assert_eq!(state.selected, None);

        // Smoothness bends the midpoint ramp but not the endpoints.
        let mut smooth = SurroundState {
            smoothness: 1.0,
            ..SurroundState::default()
        };
        smooth.x = -1.0;
        smooth.add_keyframe(0.0);
        smooth.x = 1.0;
        smooth.add_keyframe(8.0);
        assert_eq!(smooth.position_at(0.0).0, -1.0);
        assert_eq!(smooth.position_at(8.0).0, 1.0);
        assert!(smooth.position_at(2.0).0 < -0.5, "cosine lags linear early");
    }

    #[test]
    fn surround_track_roundtrip() {
        let mut track = blank_track("S", "loop", [1, 2, 3]);
        track.surround_x = 0.25;
        track.surround_y = -0.5;
        track.lfe_gain = 0.6;
        track.surround_env = vec![
            super::super::EnvPoint::new(0.0, -1.0),
            super::super::EnvPoint::new(8.0, 1.0),
        ];
        track.surround_y_env = vec![
            super::super::EnvPoint::new(0.0, -1.0),
            super::super::EnvPoint::new(4.0, 1.0),
        ];
        track.lfe_env = vec![super::super::EnvPoint::new(8.0, 1.2)];
        let state = SurroundState::from_track(&track);
        // Union of beats 0, 4, 8 with per-axis sampling.
        assert_eq!(state.keyframes.len(), 3);
        assert_eq!(state.keyframes[1].beat, 4.0);
        assert_eq!(state.keyframes[1].x, 0.0, "x interpolated at beat 4");
        assert_eq!(state.keyframes[1].y, 1.0);
        assert_eq!(state.keyframes[2].lfe, 1.2);

        let mut out = blank_track("S2", "loop", [1, 2, 3]);
        let mut state = state;
        state.center = 0.35;
        state.smoothness = 0.25;
        state.apply_to_track(&mut out);
        assert_eq!(out.surround_center, 0.35);
        assert_eq!(out.surround_smoothness, 0.25);
        assert_eq!(out.surround_env.len(), 3);
        assert_eq!(out.surround_y_env.len(), 3);
        assert_eq!(out.lfe_env.len(), 3);
        assert_eq!(out.surround_x, 0.25);
        let again = SurroundState::from_track(&out);
        assert_eq!(again.keyframes, state.keyframes);
    }

    #[test]
    fn track_props_apply_and_dirty() {
        let mut track = blank_track("Old", "loop", [1, 2, 3]);
        track.volume = 0.5;
        let mut props = TrackPropsState::from_track(&track);
        assert!(!props.differs_from(&track));
        props.tab = 1;
        assert!(!props.differs_from(&track), "tab is not a field change");

        props.name = "New".into();
        props.kind = "beatmapped".into();
        props.volume = 99.0; // clamped on apply
        props.pitch_shift = 3.0;
        props.root_note = Some(57);
        props.muted = true;
        assert!(props.differs_from(&track));
        props.apply_to_track(&mut track);
        assert_eq!(track.name, "New");
        assert_eq!(track.kind, "beatmapped");
        assert_eq!(track.volume, 1.5);
        assert_eq!(track.pitch_shift, 3.0);
        assert_eq!(track.root_note, Some(57));
        assert!(track.muted);

        // Empty name / unknown kind never corrupt the track.
        let mut bad = TrackPropsState::from_track(&track);
        bad.name = "   ".into();
        bad.kind = "nonsense".into();
        bad.apply_to_track(&mut track);
        assert_eq!(track.name, "New");
        assert_eq!(track.kind, "beatmapped");
    }

    #[test]
    fn waveform_peaks_helpers() {
        let samples = vec![0.1, -0.5, 0.2, 0.3, -1.0, 0.0, 0.4, -0.4];
        let peaks = peaks_from_samples(&samples, 2, 2);
        assert_eq!(peaks, vec![0.5, 1.0]);
        assert_eq!(peaks_from_samples(&[], 2, 3), vec![0.0, 0.0, 0.0]);
        assert!(peaks_from_samples(&samples, 2, 0).is_empty());

        assert_eq!(peak_columns(&[0.1, 0.9, 0.2, 0.4], 2), vec![0.9, 0.4]);
        assert_eq!(peak_columns(&[], 3), vec![0.0, 0.0, 0.0]);
        assert_eq!(peak_columns(&[0.5], 4), vec![0.5, 0.5, 0.5, 0.5]);
        assert!(peak_columns(&[0.5], 0).is_empty());
        // Non-finite peaks read as silence, not NaN columns.
        assert_eq!(peak_columns(&[f32::NAN, 0.25], 1), vec![0.25]);
    }

    fn ctx120() -> RulerContext {
        RulerContext {
            bpm: 120.0,
            sample_rate: 44_100,
            sig_num: 4,
            sig_den: 4,
            offset_secs: 0.0,
        }
    }

    #[test]
    fn ruler_readouts_each_format() {
        let ctx = ctx120();
        // Beat 16 at 120 BPM = 8 seconds, bar 5.
        let beat = 16.0;
        assert_eq!(
            format_readout(TimeRulerFormat::Measures, beat, &ctx),
            "5.1.000"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Time, beat, &ctx),
            "00:00:08.000"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Seconds, beat, &ctx),
            "8.000"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Samples, beat, &ctx),
            "352,800"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::TimeAndFrames, beat, &ctx),
            "00:00:08:00"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::AbsoluteFrames, beat, &ctx),
            "240"
        );
        // 8 s at 24 fps = 192 frames: 16mm 4+32, 35mm 12+00.
        assert_eq!(
            format_readout(TimeRulerFormat::FeetFrames16mm, beat, &ctx),
            "4+32"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::FeetFrames35mm, beat, &ctx),
            "12+00"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::SmpteFilm24, beat, &ctx),
            "00:00:08:00"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::SmpteEbu25, beat, &ctx),
            "00:00:08:00"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Smpte30, beat, &ctx),
            "00:00:08:00"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::SmpteNonDrop2997, beat, &ctx),
            "00:00:08:00"
        );
        // At one minute the 29.97 slowdown shows in non-drop numbering
        // (1798 frames), while drop-frame numbering stays on wall time.
        assert_eq!(
            format_readout(TimeRulerFormat::SmpteNonDrop2997, 120.0, &ctx),
            "00:00:59:28"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::SmpteDrop2997, beat, &ctx),
            "00:00:08;00"
        );

        // Fractional beat + non-4/4 signature (6/8 = 3 quarter beats/bar).
        let ctx68 = RulerContext {
            sig_num: 6,
            sig_den: 8,
            ..ctx120()
        };
        assert_eq!(
            format_readout(TimeRulerFormat::Measures, 7.5, &ctx68),
            "3.2.500"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Measures, 0.0, &ctx),
            "1.1.000"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Time, 1.0, &ctx),
            "00:00:00.500"
        );

        // Offset ("Set Time at Cursor") shifts time-based formats only.
        let shifted = RulerContext {
            offset_secs: 3600.0,
            ..ctx120()
        };
        assert_eq!(
            format_readout(TimeRulerFormat::Time, 0.0, &shifted),
            "01:00:00.000"
        );
        assert_eq!(
            format_readout(TimeRulerFormat::Measures, 0.0, &shifted),
            "1.1.000"
        );

        // Every menu label round-trips.
        for format in TimeRulerFormat::ALL {
            assert_eq!(TimeRulerFormat::from_label(format.label()), Some(format));
        }
        assert_eq!(TimeRulerFormat::from_label("Bogus"), None);
    }

    #[test]
    fn drop_frame_numbering() {
        let fps = 30_000.0 / 1001.0;
        let at_frame = |frames: f64| format_timecode(frames / fps, 30, fps, true);
        assert_eq!(at_frame(0.0), "00:00:00;00");
        assert_eq!(at_frame(1799.0), "00:00:59;29");
        assert_eq!(at_frame(1800.0), "00:01:00;02", "first dropped numbers");
        assert_eq!(at_frame(17_981.0), "00:09:59;29");
        assert_eq!(at_frame(17_982.0), "00:10:00;00", "tenth minute drops none");
        // Non-drop keeps counting through the same wall time.
        assert_eq!(format_timecode(1800.0 / fps, 30, fps, false), "00:01:00:00");
    }

    #[test]
    fn ruler_labels_switch_with_format() {
        let ctx = ctx120();
        // ~10 px/beat (reference default zoom): measures step 2 bars.
        let measures = ruler_labels(TimeRulerFormat::Measures, 0.0, 64.0, 10.1, &ctx);
        assert_eq!(measures[0].text, "1.1");
        assert_eq!(measures[1].beat, 8.0);
        assert_eq!(measures[1].text, "3.1");
        assert!(measures[0].major);

        // Same zoom in Seconds: 5-second steps = 10 beats at 120 BPM.
        let seconds = ruler_labels(TimeRulerFormat::Seconds, 0.0, 64.0, 10.1, &ctx);
        assert_eq!(seconds[0].text, "0");
        assert_eq!(seconds[1].beat, 10.0);
        assert_eq!(seconds[1].text, "5");

        let time = ruler_labels(TimeRulerFormat::Time, 0.0, 64.0, 10.1, &ctx);
        assert_eq!(time[1].text, "00:00:05.000");

        // Zoomed in, steps shrink; labels stay inside the range.
        let zoomed = ruler_labels(TimeRulerFormat::Measures, 3.0, 11.0, 80.0, &ctx);
        assert!(zoomed.iter().all(|l| (3.0..=11.0).contains(&l.beat)));
        assert!(zoomed.len() > 2);
        assert!(ruler_labels(TimeRulerFormat::Time, 8.0, 8.0, 10.0, &ctx).is_empty());
        assert!(ruler_labels(TimeRulerFormat::Time, f32::NAN, 8.0, 10.0, &ctx).is_empty());
    }

    #[test]
    fn envelope_cut_copy_paste() {
        let mut env = vec![
            super::super::EnvPoint::new(0.0, 0.2),
            super::super::EnvPoint::new(4.0, 0.6),
            super::super::EnvPoint::new(8.0, 1.0),
            super::super::EnvPoint::with_curve(12.0, 0.4, "fast"),
        ];

        // Copy makes beats relative; original untouched.
        let clip = env_copy(&env, &[1, 2]);
        assert_eq!(
            clip.points,
            vec![
                super::super::EnvPoint::new(0.0, 0.6),
                super::super::EnvPoint::new(4.0, 1.0)
            ]
        );
        assert_eq!(clip.span_beats(), 4.0);
        assert_eq!(env.len(), 4);

        // Paste at a beat offset, sorted into place.
        let inserted = clip.paste(&mut env, 16.0, None);
        assert_eq!(inserted, vec![4, 5]);
        assert_eq!(env[4], super::super::EnvPoint::new(16.0, 0.6));
        assert_eq!(env[5], super::super::EnvPoint::new(20.0, 1.0));

        // Pasting over an existing point replaces it.
        let inserted = clip.paste(&mut env, 8.0, Some((0.0, 0.5)));
        assert_eq!(env.iter().filter(|p| p.0 == 8.0).count(), 1);
        assert_eq!(
            env[inserted[0]],
            super::super::EnvPoint::new(8.0, 0.5),
            "value clamped to range"
        );

        // Cut removes and returns the points.
        let mut env = vec![
            super::super::EnvPoint::new(0.0, 0.2),
            super::super::EnvPoint::new(4.0, 0.6),
            super::super::EnvPoint::new(8.0, 1.0),
        ];
        let clip = env_cut(&mut env, &[2, 0, 0, 99]);
        assert_eq!(
            clip.points,
            vec![
                super::super::EnvPoint::new(0.0, 0.2),
                super::super::EnvPoint::new(8.0, 1.0)
            ]
        );
        assert_eq!(env, vec![super::super::EnvPoint::new(4.0, 0.6)]);

        // Range copy, set value, delete, reset.
        let env = vec![
            super::super::EnvPoint::new(0.0, 0.2),
            super::super::EnvPoint::new(4.0, 0.6),
            super::super::EnvPoint::new(8.0, 1.0),
        ];
        assert_eq!(env_copy_range(&env, 8.0, 4.0).points.len(), 2);
        let mut env = env;
        env_set_value(&mut env, &[0, 2], 1.0);
        assert_eq!(
            env,
            vec![
                super::super::EnvPoint::new(0.0, 1.0),
                super::super::EnvPoint::new(4.0, 0.6),
                super::super::EnvPoint::new(8.0, 1.0)
            ]
        );
        assert_eq!(env_delete(&mut env, &[1, 42]), 1);
        env_reset(&mut env, 0.5);
        assert_eq!(env, vec![super::super::EnvPoint::new(0.0, 0.5)]);

        // Empty clipboard pastes nothing; dB menu values convert.
        assert!(EnvelopeClipboard::default()
            .paste(&mut env, 4.0, None)
            .is_empty());
        assert!((gain_from_db(6.0) - 1.995).abs() < 0.001);
        assert_eq!(gain_from_db(0.0), 1.0);
        assert_eq!(gain_from_db(f32::NEG_INFINITY), 0.0);
    }

    #[test]
    fn playing_synthetic_playhead_and_meters() {
        // 03-playing, without an audio device: playhead advance, loop
        // wrap, meter peak/decay/clip.
        let mut sim = PlaybackSim {
            bpm: 120.0,
            loop_region: Some((0.0, 8.0)),
            end_beat: 64.0,
            ..PlaybackSim::default()
        };
        // Stopped: no advance, peaks ignored.
        assert_eq!(sim.advance(0.5, (0.9, 0.9)), 0.0);
        assert_eq!(sim.level, (0.0, 0.0));

        sim.play();
        // 0.5 s at 120 BPM = 1 beat.
        assert_eq!(sim.advance(0.5, (0.5, 0.25)), 1.0);
        assert_eq!(sim.level, (0.5, 0.25));
        assert_eq!(sim.meter.peak_hold, (0.5, 0.25));
        assert!(!sim.meter.is_clipped());

        // Level decays at 0.82/frame (60 fps) under quieter peaks,
        // while the held peak stays put during its hold time.
        sim.advance(1.0 / 60.0, (0.0, 0.0));
        assert!((sim.level.0 - 0.5 * 0.82).abs() < 1e-6);
        assert_eq!(sim.meter.peak_hold.0, 0.5);

        // Clip latches at 0 dBFS and survives quiet frames until reset.
        sim.advance(0.25, (1.0, 0.1));
        assert_eq!(sim.meter.clip, (true, false));
        sim.advance(0.25, (0.0, 0.0));
        assert!(sim.meter.clip.0);
        sim.meter.reset_clip();
        assert!(!sim.meter.is_clipped());

        // Loop wrap: from beat 7.5, 0.5 s crosses the 8-beat loop end.
        sim.seek(7.5);
        assert_eq!(sim.advance(0.5, (0.1, 0.1)), 0.5);
        assert_eq!(sim.loop_count, 1);
        assert!(sim.playing);

        // Peak hold falls after the hold time (20 dB/s in MeterState).
        let mut sim = PlaybackSim::default();
        sim.play();
        sim.advance(0.0, (1.0, 0.0));
        assert_eq!(sim.meter.peak_hold.0, 1.0);
        sim.advance(gui_parity::METER_HOLD_SECS + 1.0, (0.0, 0.0));
        assert!(
            sim.meter.peak_hold.0 < 0.2,
            "held peak fell: {}",
            sim.meter.peak_hold.0
        );
        assert!(sim.level.0 < 0.01, "current level decayed away");

        // No loop: playback stops at the project end.
        let mut sim = PlaybackSim {
            end_beat: 4.0,
            ..PlaybackSim::default()
        };
        sim.play();
        assert_eq!(sim.advance(10.0, (0.5, 0.5)), 4.0);
        assert!(!sim.playing);

        // Synthetic peak source is deterministic and bounded.
        assert_eq!(synthetic_peak(0.0), (0.95, 0.95 * 0.85 * 0.25));
        for i in 0..64 {
            let (l, r) = synthetic_peak(i as f32 * 0.25);
            assert!((0.0..=1.0).contains(&l) && (0.0..=1.0).contains(&r));
        }
    }

    #[test]
    fn adversarial_chooser_envelope_ruler() {
        // Empty chooser + stale selection + synthetic frames.
        let mut state = PluginChooserState {
            entries: Vec::new(),
            selected_entry: Some(usize::MAX),
            ..Default::default()
        };
        assert!(state.visible_indices_cached().is_empty());
        assert_eq!(state.add_selected(), None);
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show_inside(ui, |ui| {
                    let _ = plugin_chooser_ui(ui, &mut state);
                });
            });
        }
        // Chain cap under Add storms; crafted amount clamped.
        let mut chain = PluginChain::default();
        for _ in 0..300 {
            chain.add(PluginEntry::builtin("Reverb", "Reverb"));
        }
        assert_eq!(chain.slots.len(), 256);
        chain.slots[0].param_values = vec![(0, 1e9)];
        assert!(PluginChain::builtin_amount(&chain.slots[0]) <= 0.8);
        // Reversed/unsorted envelope copy keeps relative spacing.
        let env = vec![
            super::super::EnvPoint::new(8.0, 0.8),
            super::super::EnvPoint::new(2.0, 0.2),
            super::super::EnvPoint::new(5.0, 0.5),
        ];
        let clip = env_copy(&env, &[0, 1, 2]);
        let beats: Vec<f32> = clip.points.iter().map(|p| p.0).collect();
        assert_eq!(beats, vec![0.0, 3.0, 6.0]);
        // Large paste/delete complete (linear-ish) and stay sorted.
        let mut big: Vec<_> = (0..20_000)
            .map(|i| super::super::EnvPoint::new(i as f32 * 0.1, 0.5))
            .collect();
        let all: Vec<usize> = (0..big.len()).collect();
        let clip = env_copy(&big, &all);
        let pasted = clip.paste(&mut big, 5000.0, Some((0.0, 1.5)));
        assert_eq!(pasted.len(), 20_000);
        assert!(big.windows(2).all(|w| w[0].0 <= w[1].0));
        let all: Vec<usize> = (0..big.len()).collect();
        assert_eq!(env_delete(&mut big, &all), 40_000);
        assert!(big.is_empty());
        // Ruler from a huge negative start returns promptly.
        let labels = ruler_labels(
            TimeRulerFormat::Measures,
            -1e30,
            64.0,
            10.0,
            &RulerContext::default(),
        );
        assert!(!labels.is_empty() && labels.len() <= 1000);
        let _ = format_timecode(1e300, 30, f64::NAN, true);
        let _ = format_readout(TimeRulerFormat::Measures, 1e30, &RulerContext::default());
    }
}
