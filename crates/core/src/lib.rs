//! The the original model in miniature: loops know their tempo and key, the project
//! has a tempo and key, and painting repeats loops on the beat grid.
//!
//! Time is measured in beats (f64) at this layer. Sample-accurate time lives
//! in the engine; beats are what the user paints.

/// How a piece of audio behaves on the timeline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrackType {
    /// Follows project tempo and key. The classic loop.
    Loop,
    /// Plays exactly as recorded, ignores tempo and key.
    OneShot,
    /// Long recording with a beat map; follows tempo and key.
    BeatMapped,
    Midi,
    Bus,
    Video,
}

/// Metadata from an loop-tagged WAV loop-metadata chunk.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopMeta {
    pub track_type: TrackType,
    /// MIDI note number of the root, or None if the loop has no key centre.
    pub root_note: Option<u8>,
    /// Length of the loop in beats at its original tempo.
    pub beats: f64,
    pub meter_num: u8,
    pub meter_den: u8,
    /// Original tempo in BPM.
    pub tempo: f64,
}

impl LoopMeta {
    /// Playback rate needed to fit this loop to `project_tempo`.
    /// 1.0 = no stretch. One-shots never stretch.
    pub fn stretch_ratio(&self, project_tempo: f64) -> f64 {
        match self.track_type {
            TrackType::Loop | TrackType::BeatMapped => {
                if !self.tempo.is_finite() || self.tempo <= 0.0 || !project_tempo.is_finite() {
                    // A corrupt loop tempo (or project tempo) must not
                    // propagate inf/NaN into the stretch engine.
                    return 1.0;
                }
                // Zero project tempo stays 0.0 (callers treat it as
                // "no playback"); negatives clamp there too, and the
                // ratio is capped so a tiny loop tempo cannot demand
                // an unbounded stretch.
                (project_tempo.max(0.0) / self.tempo).clamp(0.0, 64.0)
            }
            _ => 1.0,
        }
    }

    /// Semitones to shift so the loop root lands on `project_root`.
    /// Chooses the smallest shift (within a tritone) like the original does.
    pub fn pitch_shift_semitones(&self, project_root: u8) -> i32 {
        let Some(root) = self.root_note else {
            return 0;
        };
        if !matches!(self.track_type, TrackType::Loop | TrackType::BeatMapped) {
            return 0;
        }
        let mut diff = (project_root as i32 - root as i32).rem_euclid(12);
        if diff > 6 {
            diff -= 12;
        }
        diff
    }
}

/// A tempo change on the timeline. The map is a sorted list of these;
/// tempo between markers is the last marker's tempo (step, not ramp —
/// ramps are an envelope concern in the engine).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoMarker {
    pub beat: f64,
    pub bpm: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TempoMap {
    markers: Vec<TempoMarker>,
}

/// Tempos outside this range are clamped: a 1e-300 or 1e300 BPM marker
/// would otherwise turn beat<->second conversion into inf/0 downstream.
pub const MIN_BPM: f64 = 1.0;
pub const MAX_BPM: f64 = 1_000.0;

fn sanitize_bpm(bpm: f64) -> f64 {
    if bpm.is_finite() && bpm > 0.0 {
        bpm.clamp(MIN_BPM, MAX_BPM)
    } else {
        120.0
    }
}

impl TempoMap {
    pub fn new(bpm: f64) -> Self {
        Self {
            markers: vec![TempoMarker {
                beat: 0.0,
                bpm: sanitize_bpm(bpm),
            }],
        }
    }

    pub fn set(&mut self, beat: f64, bpm: f64) {
        if !beat.is_finite() || !bpm.is_finite() || bpm <= 0.0 {
            return;
        }
        let bpm = sanitize_bpm(bpm);
        match self.markers.iter_mut().find(|m| m.beat == beat) {
            Some(m) => m.bpm = bpm,
            None => {
                self.markers.push(TempoMarker { beat, bpm });
                self.markers.sort_by(|a, b| a.beat.total_cmp(&b.beat));
            }
        }
    }

    pub fn bpm_at(&self, beat: f64) -> f64 {
        if beat.is_nan() {
            return self.markers.first().map(|m| m.bpm).unwrap_or(120.0);
        }
        self.markers
            .iter()
            .rev()
            .find(|m| m.beat <= beat)
            .map(|m| m.bpm)
            .unwrap_or_else(|| self.markers.first().map(|m| m.bpm).unwrap_or(120.0))
    }

    /// Convert a beat position to seconds, integrating the tempo map.
    pub fn beat_to_seconds(&self, beat: f64) -> f64 {
        if beat.is_nan() {
            return 0.0;
        }
        // Before the first marker, extrapolate at its tempo (the first
        // marker's beat is the zero-seconds origin).
        if let Some(first) = self.markers.first() {
            if beat < first.beat {
                return ((beat - first.beat) * 60.0 / first.bpm).clamp(-f64::MAX, f64::MAX);
            }
        }
        let mut seconds = 0.0;
        for pair in self.markers.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if beat <= a.beat {
                break;
            }
            let span = beat.min(b.beat) - a.beat;
            seconds += span * 60.0 / a.bpm;
            if beat <= b.beat {
                return seconds.clamp(-f64::MAX, f64::MAX);
            }
        }
        if let Some(last) = self.markers.last() {
            if beat > last.beat {
                seconds += (beat - last.beat) * 60.0 / last.bpm;
            }
        }
        // Saturate rather than return inf for absurd beat positions.
        seconds.clamp(-f64::MAX, f64::MAX)
    }
}

/// One painted repetition of a loop on a track.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    pub start_beat: f64,
    pub length_beats: f64,
}

/// Paint `loop_beats`-long repetitions from `from` to `to`, snapped to the
/// loop grid — the core painting gesture. Partial final repetition is kept,
/// trimmed to `to`.
/// Upper bound on painted repetitions. A microscopic loop length over a
/// huge range would otherwise loop (nearly) forever allocating events;
/// painting truncates at this many repetitions instead.
pub const MAX_PAINT_EVENTS: usize = 1_000_000;

pub fn paint(loop_beats: f64, from: f64, to: f64) -> Vec<Event> {
    if !loop_beats.is_finite()
        || !from.is_finite()
        || !to.is_finite()
        || loop_beats <= 0.0
        || to <= from
    {
        return Vec::new();
    }
    let mut events = Vec::new();
    let mut start = from;
    while start < to && events.len() < MAX_PAINT_EVENTS {
        let len = loop_beats.min(to - start);
        events.push(Event {
            start_beat: start,
            length_beats: len,
        });
        let next = start + loop_beats;
        if next <= start {
            // loop_beats is below the float resolution at `start`:
            // further repetitions would never advance.
            break;
        }
        start = next;
    }
    events
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drum_loop() -> LoopMeta {
        LoopMeta {
            track_type: TrackType::Loop,
            root_note: None,
            beats: 8.0,
            meter_num: 4,
            meter_den: 4,
            tempo: 120.0,
        }
    }

    #[test]
    fn loop_stretches_to_project_tempo() {
        assert_eq!(drum_loop().stretch_ratio(120.0), 1.0);
        assert_eq!(drum_loop().stretch_ratio(60.0), 0.5);
        assert_eq!(drum_loop().stretch_ratio(180.0), 1.5);
    }

    #[test]
    fn one_shot_never_stretches_or_shifts() {
        let mut hit = drum_loop();
        hit.track_type = TrackType::OneShot;
        hit.root_note = Some(60);
        assert_eq!(hit.stretch_ratio(90.0), 1.0);
        assert_eq!(hit.pitch_shift_semitones(62), 0);
    }

    #[test]
    fn pitch_shift_takes_shortest_path() {
        let mut bass = drum_loop();
        bass.root_note = Some(45); // A
        assert_eq!(bass.pitch_shift_semitones(48), 3); // A -> C
        assert_eq!(bass.pitch_shift_semitones(43), -2); // A -> G
        assert_eq!(bass.pitch_shift_semitones(45), 0);
    }

    #[test]
    fn tempo_map_integrates() {
        let mut map = TempoMap::new(120.0); // 0.5 s per beat
        map.set(8.0, 60.0); // then 1 s per beat
        assert_eq!(map.bpm_at(0.0), 120.0);
        assert_eq!(map.bpm_at(100.0), 60.0);
        assert_eq!(map.beat_to_seconds(8.0), 4.0);
        assert_eq!(map.beat_to_seconds(12.0), 8.0);
    }

    #[test]
    fn paint_repeats_and_trims() {
        let events = paint(8.0, 0.0, 20.0);
        assert_eq!(events.len(), 3);
        assert_eq!(events[2].start_beat, 16.0);
        assert_eq!(events[2].length_beats, 4.0);
        assert!(paint(8.0, 8.0, 8.0).is_empty());
    }
}
