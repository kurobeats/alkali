use alkali_midi::{render_soundfont, Note};

fn note(start_beat: f64, length_beats: f64, pitch: u8, velocity: u8, channel: u8) -> Note {
    Note {
        start_beat,
        length_beats,
        pitch,
        velocity,
        channel,
        off_velocity: 0,
    }
}

#[test]
fn render_soundfont_rejects_garbage_bytes() {
    let notes = [note(0.0, 0.25, 60, 100, 0)];
    assert!(render_soundfont(&notes, b"not a soundfont", 120.0, 44_100, 1.0).is_none());
    assert!(render_soundfont(&notes, &[], 120.0, 44_100, 1.0).is_none());
}

#[test]
fn render_soundfont_renders_dls_fixture() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/fixtures/hybrid/LoFi Drum Kit.dls"
    );
    let font = std::fs::read(path).expect("read DLS fixture");
    // The fixture's single DLS instrument is bank 0 / program 0, so use a
    // melodic channel; channel 9 would look for GM drum bank 128.
    let notes = [note(0.0, 0.25, 36, 110, 0), note(0.25, 0.25, 42, 110, 0)];

    let audio = render_soundfont(&notes, &font, 120.0, 44_100, 1.0)
        .expect("DLS fixture should load and render");

    // 1 beat at 120 BPM, 44.1 kHz => 22,050 frames, interleaved stereo.
    assert_eq!(audio.len(), 22_050 * 2);
    assert!(audio.iter().all(|s| s.is_finite()));
    assert!(
        audio.iter().any(|s| s.abs() > 1e-4),
        "rendered fixture audio must not be silent"
    );
}
