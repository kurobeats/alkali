use alkali_plugins::{
    is_vst3_instrument, render_vst3_instrument, schedule_channel_note_events, schedule_note_events,
    vst3_classes,
};
use std::path::PathBuf;

#[test]
fn schedule_converts_beats_to_samples() {
    // 120 bpm, 48 kHz: 24_000 frames per beat.
    let ev = schedule_note_events(
        &[(0.0, 1.0, 60, 100), (1.5, 0.5, 64, 90)],
        120.0,
        48_000,
        96_000,
    );
    assert_eq!(
        ev,
        vec![
            (0, true, 60, 100),
            (24_000, false, 60, 0),
            (36_000, true, 64, 90),
            (48_000, false, 64, 0),
        ]
    );
}

#[test]
fn schedule_clips_and_drops() {
    // Starts past the end, zero velocity, and a note ringing past the end.
    let ev = schedule_note_events(
        &[(10.0, 1.0, 60, 100), (0.0, 1.0, 61, 0), (3.0, 4.0, 62, 127)],
        120.0,
        48_000,
        96_000,
    );
    assert_eq!(ev, vec![(72_000, true, 62, 127), (96_000, false, 62, 0)]);
    assert!(schedule_note_events(&[(0.0, 1.0, 60, 100)], 0.0, 48_000, 100).is_empty());
}

#[test]
fn schedule_off_before_retrigger() {
    let ev = schedule_note_events(
        &[(0.0, 1.0, 60, 100), (1.0, 1.0, 60, 80)],
        120.0,
        48_000,
        96_000,
    );
    assert_eq!(ev[1], (24_000, false, 60, 0));
    assert_eq!(ev[2], (24_000, true, 60, 80));
}

#[test]
fn missing_bundle_is_not_instrument() {
    let path = PathBuf::from("/nonexistent/nope.vst3");
    assert!(!is_vst3_instrument(&path));
    assert!(vst3_classes(&path).is_empty());
    assert!(render_vst3_instrument(&path, &[(0.0, 1.0, 60, 100)], 120.0, 48_000, 4.0).is_err());
    assert!(render_vst3_instrument(&path, &[], 0.0, 48_000, 4.0).is_err());
}

#[test]
fn schedule_channel_keeps_channel_and_off_velocity() {
    let ev = schedule_channel_note_events(
        &[(0.0, 1.0, 60, 100, 9, 42), (0.0, 1.0, 60, 90, 3, 7)],
        120.0,
        48_000,
        96_000,
    );
    assert!(ev.contains(&(0, true, 60, 100, 9)));
    assert!(ev.contains(&(24_000, false, 60, 42, 9)));
    assert!(ev.contains(&(0, true, 60, 90, 3)));
    assert!(ev.contains(&(24_000, false, 60, 7, 3)));
}
