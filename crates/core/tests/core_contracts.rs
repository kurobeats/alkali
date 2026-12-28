use alkali_core::{paint, LoopMeta, TempoMap, TrackType};

const EPS: f64 = 1e-12;

fn approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= EPS,
        "expected {expected}, got {actual}"
    );
}

fn meta(track_type: TrackType, root_note: Option<u8>, tempo: f64) -> LoopMeta {
    LoopMeta {
        track_type,
        root_note,
        beats: 8.0,
        meter_num: 4,
        meter_den: 4,
        tempo,
    }
}

#[test]
fn stretch_ratio_covers_all_track_types() {
    let all = [
        TrackType::Loop,
        TrackType::BeatMapped,
        TrackType::OneShot,
        TrackType::Midi,
        TrackType::Bus,
        TrackType::Video,
    ];
    for track_type in all {
        let m = meta(track_type, Some(60), 120.0);
        let expected = match track_type {
            TrackType::Loop | TrackType::BeatMapped => 0.75,
            TrackType::OneShot | TrackType::Midi | TrackType::Bus | TrackType::Video => 1.0,
        };
        assert_eq!(m.stretch_ratio(90.0), expected, "{track_type:?}");
    }
}

#[test]
fn stretch_ratio_handles_zero_and_extreme_project_tempos() {
    let loop_meta = meta(TrackType::Loop, None, 120.0);
    assert_eq!(loop_meta.stretch_ratio(0.0), 0.0);
    assert_eq!(loop_meta.stretch_ratio(240.0), 2.0);
    assert_eq!(loop_meta.stretch_ratio(30.0), 0.25);
    let mapped = meta(TrackType::BeatMapped, None, 60.0);
    assert_eq!(mapped.stretch_ratio(180.0), 3.0);
}

#[test]
fn pitch_shift_is_zero_without_root_note() {
    for track_type in [TrackType::Loop, TrackType::BeatMapped] {
        let m = meta(track_type, None, 120.0);
        assert_eq!(m.pitch_shift_semitones(0), 0, "{track_type:?}");
        assert_eq!(m.pitch_shift_semitones(127), 0, "{track_type:?}");
    }
}

#[test]
fn pitch_shift_is_zero_for_non_loop_kinds() {
    for track_type in [
        TrackType::OneShot,
        TrackType::Midi,
        TrackType::Bus,
        TrackType::Video,
    ] {
        let m = meta(track_type, Some(60), 120.0);
        assert_eq!(m.pitch_shift_semitones(67), 0, "{track_type:?}");
        assert_eq!(m.pitch_shift_semitones(0), 0, "{track_type:?}");
    }
}

#[test]
fn pitch_shift_shortest_path_boundaries() {
    let loop_meta = meta(TrackType::Loop, Some(60), 120.0);
    let expected_from_root_60 = [0, 1, 2, 3, 4, 5, 6, -5, -4, -3, -2, -1, 0];
    for (delta, expected) in expected_from_root_60.into_iter().enumerate() {
        let project_root = 60 + delta as u8;
        assert_eq!(
            loop_meta.pitch_shift_semitones(project_root),
            expected,
            "project_root={project_root}"
        );
    }
    assert_eq!(loop_meta.pitch_shift_semitones(59), -1);
    assert_eq!(loop_meta.pitch_shift_semitones(54), 6);
    assert_eq!(loop_meta.pitch_shift_semitones(53), 5);
}

#[test]
fn pitch_shift_beat_mapped_uses_same_shortest_path() {
    let mapped = meta(TrackType::BeatMapped, Some(45), 120.0);
    assert_eq!(mapped.pitch_shift_semitones(45), 0);
    assert_eq!(mapped.pitch_shift_semitones(51), 6);
    assert_eq!(mapped.pitch_shift_semitones(52), -5);
    assert_eq!(mapped.pitch_shift_semitones(43), -2);
}

#[test]
fn pitch_shift_handles_midi_endpoints_0_and_127() {
    let root_zero = meta(TrackType::Loop, Some(0), 120.0);
    assert_eq!(root_zero.pitch_shift_semitones(0), 0);
    assert_eq!(root_zero.pitch_shift_semitones(6), 6);
    assert_eq!(root_zero.pitch_shift_semitones(7), -5);
    assert_eq!(root_zero.pitch_shift_semitones(127), -5);

    let root_127 = meta(TrackType::Loop, Some(127), 120.0);
    assert_eq!(root_127.pitch_shift_semitones(127), 0);
    assert_eq!(root_127.pitch_shift_semitones(0), 5);
    assert_eq!(root_127.pitch_shift_semitones(121), 6);
    assert_eq!(root_127.pitch_shift_semitones(122), -5);
}

#[test]
fn tempo_map_new_has_constant_tempo_from_zero() {
    let map = TempoMap::new(120.0);
    assert_eq!(map.bpm_at(0.0), 120.0);
    assert_eq!(map.bpm_at(0.5), 120.0);
    assert_eq!(map.bpm_at(10_000.0), 120.0);
    approx(map.beat_to_seconds(0.0), 0.0);
    approx(map.beat_to_seconds(0.5), 0.25);
    approx(map.beat_to_seconds(1.5), 0.75);
    approx(map.beat_to_seconds(4.0), 2.0);
}

#[test]
fn tempo_map_set_overwrites_existing_marker() {
    let mut map = TempoMap::new(120.0);
    map.set(0.0, 60.0);
    assert_eq!(map.bpm_at(0.0), 60.0);
    approx(map.beat_to_seconds(1.0), 1.0);

    map.set(4.0, 120.0);
    map.set(4.0, 240.0);
    assert_eq!(map.bpm_at(3.999), 60.0);
    assert_eq!(map.bpm_at(4.0), 240.0);
    assert_eq!(map.bpm_at(100.0), 240.0);
    approx(map.beat_to_seconds(4.0), 4.0);
    approx(map.beat_to_seconds(5.0), 4.25);
}

#[test]
fn tempo_map_set_inserts_markers_out_of_order() {
    let mut map = TempoMap::new(120.0);
    map.set(12.0, 60.0);
    map.set(4.0, 240.0);
    map.set(8.0, 180.0);

    assert_eq!(map.bpm_at(0.0), 120.0);
    assert_eq!(map.bpm_at(4.0), 240.0);
    assert_eq!(map.bpm_at(8.0), 180.0);
    assert_eq!(map.bpm_at(12.0), 60.0);

    approx(map.beat_to_seconds(4.0), 2.0);
    approx(map.beat_to_seconds(8.0), 3.0);
    approx(map.beat_to_seconds(12.0), 3.0 + 4.0 / 3.0);
    approx(map.beat_to_seconds(16.0), 3.0 + 4.0 / 3.0 + 4.0);
}

#[test]
fn tempo_map_bpm_at_exact_boundaries_and_after_last() {
    let mut map = TempoMap::new(120.0);
    map.set(4.0, 240.0);
    map.set(8.0, 180.0);
    map.set(12.0, 60.0);

    assert_eq!(map.bpm_at(0.0), 120.0);
    assert_eq!(map.bpm_at(3.999), 120.0);
    assert_eq!(map.bpm_at(4.0), 240.0);
    assert_eq!(map.bpm_at(7.999), 240.0);
    assert_eq!(map.bpm_at(8.0), 180.0);
    assert_eq!(map.bpm_at(11.999), 180.0);
    assert_eq!(map.bpm_at(12.0), 60.0);
    assert_eq!(map.bpm_at(1_000.0), 60.0);
}

#[test]
fn tempo_map_beat_to_seconds_multisegment_and_fractional_beats() {
    let mut map = TempoMap::new(120.0);
    map.set(4.0, 240.0);
    map.set(8.0, 180.0);
    map.set(12.0, 60.0);

    approx(map.beat_to_seconds(0.0), 0.0);
    approx(map.beat_to_seconds(0.5), 0.25);
    approx(map.beat_to_seconds(2.0), 1.0);
    approx(map.beat_to_seconds(4.0), 2.0);
    approx(map.beat_to_seconds(4.5), 2.125);
    approx(map.beat_to_seconds(6.0), 2.5);
    approx(map.beat_to_seconds(8.0), 3.0);
    approx(map.beat_to_seconds(10.0), 3.0 + 2.0 / 3.0);
    approx(map.beat_to_seconds(12.0), 3.0 + 4.0 / 3.0);
    approx(map.beat_to_seconds(14.0), 3.0 + 4.0 / 3.0 + 2.0);
}

#[test]
fn paint_rejects_non_positive_loop_and_empty_range() {
    assert!(paint(0.0, 0.0, 8.0).is_empty());
    assert!(paint(-1.0, 0.0, 8.0).is_empty());
    assert!(paint(-0.5, -4.0, 4.0).is_empty());
    assert!(paint(4.0, 8.0, 8.0).is_empty());
    assert!(paint(4.0, 8.0, 4.0).is_empty());
    assert!(paint(4.0, 4.0, 4.0).is_empty());
}

#[test]
fn paint_exact_multiples() {
    let events = paint(2.0, 0.0, 6.0);
    let starts: Vec<f64> = events.iter().map(|e| e.start_beat).collect();
    let lengths: Vec<f64> = events.iter().map(|e| e.length_beats).collect();
    assert_eq!(starts, vec![0.0, 2.0, 4.0]);
    assert_eq!(lengths, vec![2.0, 2.0, 2.0]);
}

#[test]
fn paint_partial_final_repetition_is_trimmed() {
    let events = paint(4.0, 0.0, 10.0);
    let starts: Vec<f64> = events.iter().map(|e| e.start_beat).collect();
    let lengths: Vec<f64> = events.iter().map(|e| e.length_beats).collect();
    assert_eq!(starts, vec![0.0, 4.0, 8.0]);
    assert_eq!(lengths, vec![4.0, 4.0, 2.0]);
}

#[test]
fn paint_fractional_loop_length() {
    let events = paint(0.75, 0.0, 2.0);
    let starts: Vec<f64> = events.iter().map(|e| e.start_beat).collect();
    let lengths: Vec<f64> = events.iter().map(|e| e.length_beats).collect();
    assert_eq!(starts, vec![0.0, 0.75, 1.5]);
    assert_eq!(lengths, vec![0.75, 0.75, 0.5]);
}

#[test]
fn paint_non_zero_start_and_negative_start() {
    let events = paint(4.0, 2.0, 11.0);
    let starts: Vec<f64> = events.iter().map(|e| e.start_beat).collect();
    let lengths: Vec<f64> = events.iter().map(|e| e.length_beats).collect();
    assert_eq!(starts, vec![2.0, 6.0, 10.0]);
    assert_eq!(lengths, vec![4.0, 4.0, 1.0]);

    let neg = paint(2.0, -4.0, 5.0);
    let starts: Vec<f64> = neg.iter().map(|e| e.start_beat).collect();
    let lengths: Vec<f64> = neg.iter().map(|e| e.length_beats).collect();
    assert_eq!(starts, vec![-4.0, -2.0, 0.0, 2.0, 4.0]);
    assert_eq!(lengths, vec![2.0, 2.0, 2.0, 2.0, 1.0]);
}

#[test]
fn paint_invariants_contiguous_and_sum_lengths() {
    let cases = [
        (8.0, 0.0, 20.0),
        (4.0, 0.0, 10.0),
        (0.75, 0.0, 2.0),
        (4.0, 2.0, 11.0),
        (2.0, -4.0, 5.0),
        (3.0, 1.5, 16.5),
        (5.0, 0.0, 5.000_1),
    ];
    for (loop_beats, from, to) in cases {
        let events = paint(loop_beats, from, to);
        assert!(!events.is_empty(), "{loop_beats} {from} {to}");
        approx(events[0].start_beat, from);
        let mut total = 0.0;
        for (i, event) in events.iter().enumerate() {
            assert!(event.start_beat < to);
            assert!(event.length_beats > 0.0);
            assert!(event.length_beats <= loop_beats + EPS);
            assert!(event.start_beat + event.length_beats <= to + EPS);
            if i > 0 {
                let prev = events[i - 1];
                approx(prev.start_beat + prev.length_beats, event.start_beat);
                assert!(prev.length_beats <= loop_beats + EPS);
            }
            total += event.length_beats;
        }
        approx(total, to - from);
        let last = events.last().unwrap();
        approx(last.start_beat + last.length_beats, to);
    }
}

#[test]
fn tempo_map_ignores_non_finite_and_non_positive_markers() {
    let mut map = TempoMap::new(120.0);
    map.set(4.0, 90.0);
    let before_bpm = map.bpm_at(0.0);
    map.set(f64::NAN, 100.0);
    map.set(f64::INFINITY, 100.0);
    map.set(8.0, f64::NAN);
    map.set(8.0, f64::INFINITY);
    map.set(8.0, 0.0);
    map.set(8.0, -60.0);
    approx(map.bpm_at(0.0), before_bpm);
    approx(map.bpm_at(4.0), 90.0);
    approx(map.bpm_at(8.0), 90.0);
    approx(map.bpm_at(100.0), 90.0);
    approx(map.beat_to_seconds(4.0), 4.0 * 60.0 / 120.0);
    approx(
        map.beat_to_seconds(8.0),
        4.0 * 60.0 / 120.0 + 4.0 * 60.0 / 90.0,
    );
}
