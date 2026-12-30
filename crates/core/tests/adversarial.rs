use alkali_core::{paint, LoopMeta, TempoMap, TrackType, MAX_PAINT_EVENTS};

fn meta(tempo: f64) -> LoopMeta {
    LoopMeta {
        track_type: TrackType::Loop,
        root_note: Some(60),
        beats: 8.0,
        meter_num: 4,
        meter_den: 4,
        tempo,
    }
}

#[test]
fn stretch_ratio_never_non_finite() {
    for tempo in [0.0, -120.0, f64::NAN, f64::INFINITY, 1e-300] {
        for project in [0.0, -1.0, 120.0, f64::NAN, f64::INFINITY, 1e300] {
            let r = meta(tempo).stretch_ratio(project);
            assert!(
                r.is_finite() && (0.0..=64.0).contains(&r),
                "{tempo} {project} -> {r}"
            );
        }
    }
    assert_eq!(meta(120.0).stretch_ratio(0.0), 0.0);
}

#[test]
fn tempo_map_extreme_bpm_and_beats_stay_finite() {
    for bpm in [0.0, -60.0, f64::NAN, f64::INFINITY, 1e-300, 1e300] {
        let mut map = TempoMap::new(bpm);
        map.set(4.0, bpm);
        assert!((1.0..=1_000.0).contains(&map.bpm_at(0.0)), "{bpm}");
        assert!(map.beat_to_seconds(8.0).is_finite());
    }
    let map = TempoMap::new(120.0);
    assert_eq!(map.beat_to_seconds(f64::NAN), 0.0);
    assert!(map.beat_to_seconds(f64::INFINITY).is_finite());
    assert!(map.beat_to_seconds(-4.0) < 0.0);
    assert_eq!(map.bpm_at(f64::NAN), 120.0);
}

#[test]
fn paint_non_finite_and_microscopic_loops_terminate() {
    assert!(paint(f64::NAN, 0.0, 8.0).is_empty());
    assert!(paint(4.0, f64::NAN, 8.0).is_empty());
    assert!(paint(4.0, 0.0, f64::INFINITY).is_empty());
    assert!(paint(f64::INFINITY, 0.0, 8.0).is_empty());
    // Below float resolution at `from`: must not spin forever.
    let events = paint(1e-300, 1e9, 1e9 + 8.0);
    assert!(events.len() <= 1);
    // Huge range truncates at the cap instead of allocating forever.
    let events = paint(1.0, 0.0, 1e12);
    assert_eq!(events.len(), MAX_PAINT_EVENTS);
}
