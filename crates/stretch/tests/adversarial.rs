use alkali_stretch::{
    conform_hq, loop_crossfade, pitch_shift, resample, time_stretch, time_stretch_window,
};

#[test]
fn short_input_stretch_does_not_panic() {
    // Regression: window was forced to >=64 frames, so the overlap
    // search indexed past inputs shorter than the window.
    for frames in [1usize, 2, 10, 63, 64, 100] {
        let input = vec![0.5f32; frames];
        for ratio in [0.1, 0.5, 2.0, 10.0, 100.0] {
            let out = time_stretch(&input, 1, ratio);
            assert!(out.iter().all(|s| s.is_finite()), "{frames} {ratio}");
        }
    }
    let stereo = vec![0.25f32; 20];
    assert!(time_stretch(&stereo, 2, 10.0).iter().all(|s| s.is_finite()));
}

#[test]
fn extreme_ratios_and_windows_are_safe() {
    let input: Vec<f32> = (0..4096).map(|i| (i as f32 * 0.01).sin()).collect();
    for ratio in [0.0, -1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        assert!(time_stretch(&input, 1, ratio).is_empty(), "{ratio}");
        assert!(resample(&input, 1, ratio).is_empty(), "{ratio}");
    }
    for window in [0usize, 1, 3, 64, usize::MAX] {
        let out = time_stretch_window(&input, 1, 1.5, window);
        assert!(out.iter().all(|s| s.is_finite()), "window {window}");
    }
    // Channels that do not divide the input, and absurd counts.
    assert!(time_stretch(&input, usize::MAX, 2.0).is_empty());
    assert!(time_stretch(&input, 3, 2.0).iter().all(|s| s.is_finite()));
    assert!(time_stretch(&[], 2, 2.0).is_empty());
}

#[test]
fn non_finite_samples_do_not_propagate() {
    let mut input = vec![0.5f32; 8192];
    input[100] = f32::NAN;
    input[200] = f32::INFINITY;
    input[300] = f32::NEG_INFINITY;
    for out in [
        time_stretch(&input, 1, 1.5),
        time_stretch(&input, 1, 1.0),
        resample(&input, 1, 0.5),
        pitch_shift(&input, 1, 12.0),
        loop_crossfade(&input, 1, 512),
    ] {
        assert!(out.iter().all(|s| s.is_finite()));
    }
}

#[test]
fn pitch_shift_extreme_semitones() {
    let input = vec![0.5f32; 4096];
    for st in [
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        1e9,
        -1e9,
        48.0,
        -48.0,
    ] {
        let out = pitch_shift(&input, 1, st);
        assert_eq!(out.len(), input.len(), "{st}");
        assert!(out.iter().all(|s| s.is_finite()), "{st}");
    }
}

#[test]
fn conform_hq_rejects_weird_parameters() {
    let samples = vec![0.1f32; 4096];
    assert!(conform_hq(&samples, 0, 44_100, 120.0, 90.0, 0.0).is_none());
    assert!(conform_hq(&samples, 2, 0, 120.0, 90.0, 0.0).is_none());
    assert!(conform_hq(&samples, 2, 44_100, f64::NAN, 90.0, 0.0).is_none());
    assert!(conform_hq(&samples, 2, 44_100, 120.0, 0.0, 0.0).is_none());
    assert!(conform_hq(&samples, usize::MAX, 44_100, 120.0, 90.0, 0.0).is_none());
    // Tempo ratio demanding an unbounded output.
    assert!(conform_hq(&samples, 2, 44_100, 1e9, 1e-9, 0.0).is_none());
    assert_eq!(
        conform_hq(&[], 2, 44_100, 120.0, 90.0, 0.0),
        Some(Vec::new())
    );
}
