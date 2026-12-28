use alkali_stretch::{
    conform_hq, loop_crossfade, pitch_shift, resample, time_stretch, time_stretch_window,
};

const SR: f64 = 44_100.0;

fn sine(frames: usize, freq: f64, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| ((2.0 * std::f64::consts::PI * freq * i as f64 / SR).sin() as f32) * amp)
        .collect()
}

fn zero_crossing_freq(samples: &[f32], sr: f64) -> f64 {
    let crossings = samples
        .windows(2)
        .filter(|w| w[0] <= 0.0 && w[1] > 0.0)
        .count();
    crossings as f64 * sr / samples.len() as f64
}

fn assert_finite(samples: &[f32], label: &str) {
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "{label} contains non-finite samples"
    );
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn time_stretch_empty_and_non_positive_ratio_yield_empty() {
    assert!(time_stretch(&[], 1, 1.5).is_empty());
    assert!(time_stretch(&[0.1], 2, 1.5).is_empty());
    assert!(time_stretch_window(&[], 2, 1.5, 512).is_empty());

    let input = sine(256, 440.0, 0.5);
    assert!(time_stretch(&input, 1, 0.0).is_empty());
    assert!(time_stretch(&input, 1, -1.0).is_empty());
    assert!(time_stretch_window(&input, 1, -0.25, 128).is_empty());
}

#[test]
fn time_stretch_unity_ratio_is_exact_identity_mono_and_stereo() {
    let mono: Vec<f32> = (0..257).map(|i| (i as f32 * 0.13).sin()).collect();
    assert_eq!(time_stretch(&mono, 1, 1.0), mono);
    assert_eq!(time_stretch_window(&mono, 1, 1.0, 8), mono);

    let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, -s]).collect();
    assert_eq!(time_stretch(&stereo, 2, 1.0), stereo);
    assert_eq!(time_stretch_window(&stereo, 2, 1.0 + 1e-12, 64), stereo);
}

#[test]
fn time_stretch_mono_and_stereo_lengths_follow_ratio() {
    let input = sine(4_096, 440.0, 0.5);
    for ratio in [0.5, 0.8, 1.25, 1.5, 2.0] {
        let expected = (4_096.0 * ratio) as usize;
        let mono = time_stretch(&input, 1, ratio);
        assert_eq!(mono.len(), expected, "mono ratio {ratio}");
        assert_finite(&mono, "mono stretch");

        let stereo: Vec<f32> = input.iter().flat_map(|&s| [s, s]).collect();
        let out = time_stretch(&stereo, 2, ratio);
        assert_eq!(out.len(), expected * 2, "stereo ratio {ratio}");
        assert_eq!(out.len() % 2, 0);
        assert_finite(&out, "stereo stretch");
    }
}

#[test]
fn time_stretch_small_input_and_window_clamps_safely() {
    let input = sine(32, 300.0, 0.5);
    let out = time_stretch_window(&input, 1, 1.5, 8);
    assert_eq!(out.len(), 48);
    assert_finite(&out, "small input window 8");

    let out = time_stretch_window(&input, 1, 1.5, 0);
    assert_eq!(out.len(), 48);
    assert_finite(&out, "small input window 0");

    let stereo: Vec<f32> = input.iter().flat_map(|&s| [s, -s]).collect();
    let out = time_stretch_window(&stereo, 2, 0.75, 1);
    assert_eq!(out.len(), 24 * 2);
    assert_eq!(out.len() % 2, 0);
    assert_finite(&out, "small stereo window 1");
}

#[test]
fn time_stretch_preserves_pitch_across_ratios() {
    let input = sine(22_050, 330.0, 0.8);
    for ratio in [0.5, 0.8, 1.25, 1.5, 2.0] {
        let out = time_stretch(&input, 1, ratio);
        let expected_len = (22_050.0 * ratio) as usize;
        assert_eq!(out.len(), expected_len, "ratio {ratio}");
        assert_finite(&out, "ratio pitch finite");
        let mid = &out[out.len() / 4..out.len() * 3 / 4];
        let f = zero_crossing_freq(mid, SR);
        assert!((f - 330.0).abs() < 15.0, "ratio {ratio}: {f} Hz");
    }
}

#[test]
fn time_stretch_sine_is_finite_and_non_silent() {
    let input = sine(8_192, 440.0, 0.8);
    for ratio in [0.75, 1.5] {
        let out = time_stretch(&input, 1, ratio);
        assert_finite(&out, "sine stretch");
        let mid = &out[out.len() / 4..out.len() * 3 / 4];
        assert!(rms(mid) > 0.2, "ratio {ratio}: rms {}", rms(mid));
    }
}

#[test]
fn time_stretch_preserves_dc_level() {
    let input = vec![0.25f32; 4_096];
    let out = time_stretch(&input, 1, 1.5);
    assert_eq!(out.len(), 6_144);
    assert_finite(&out, "dc stretch");
    let mean: f32 = out.iter().sum::<f32>() / out.len() as f32;
    assert!((mean - 0.25).abs() < 0.02, "mean {mean}");
    let middle = &out[100..out.len() - 2_048];
    assert!(
        middle.iter().all(|s| (s - 0.25).abs() < 1e-4),
        "middle DC deviation"
    );
}

#[test]
fn time_stretch_stereo_does_not_bleed_between_channels() {
    let left = sine(8_192, 330.0, 0.8);
    let stereo: Vec<f32> = left.iter().flat_map(|&s| [s, 0.0]).collect();
    let out = time_stretch(&stereo, 2, 1.25);
    assert_eq!(out.len() % 2, 0);
    assert!(out.as_chunks::<2>().0.iter().all(|p| p[1] == 0.0));
    let left_out: Vec<f32> = out.as_chunks::<2>().0.iter().map(|p| p[0]).collect();
    assert!(rms(&left_out) > 0.2);
}

#[test]
fn resample_empty_and_non_positive_ratio_yield_empty() {
    assert!(resample(&[], 1, 2.0).is_empty());
    assert!(resample(&[0.1], 2, 2.0).is_empty());
    let input = sine(128, 440.0, 0.5);
    assert!(resample(&input, 1, 0.0).is_empty());
    assert!(resample(&input, 1, -2.0).is_empty());
}

#[test]
fn resample_unity_ratio_is_identity_within_tolerance() {
    let input = sine(512, 440.0, 0.7);
    let out = resample(&input, 1, 1.0);
    assert_eq!(out.len(), input.len());
    for (i, (a, b)) in input.iter().zip(out.iter()).enumerate() {
        assert!((a - b).abs() < 1e-6, "sample {i}: {a} vs {b}");
    }
}

#[test]
fn resample_scales_length_and_interpolates_ramp() {
    for (frames, ratio) in [(100usize, 2.0), (100, 0.5), (101, 1.5)] {
        let input = vec![0.1f32; frames];
        let out = resample(&input, 1, ratio);
        assert_eq!(out.len(), (frames as f64 * ratio) as usize);
        assert_finite(&out, "resample length");
    }

    let ramp = [0.0f32, 1.0, 2.0, 3.0];
    let up = resample(&ramp, 1, 2.0);
    let expected = [0.0f32, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.0];
    assert_eq!(up.len(), expected.len());
    for (i, (a, b)) in up.iter().zip(expected.iter()).enumerate() {
        assert!((a - b).abs() < 1e-6, "sample {i}: {a} vs {b}");
    }
}

#[test]
fn resample_stereo_keeps_interleaving_and_channel_values() {
    let stereo = [0.0f32, 10.0, 1.0, 11.0, 2.0, 12.0, 3.0, 13.0];
    let out = resample(&stereo, 2, 2.0);
    assert_eq!(out.len(), 16);
    let expected = [
        0.0f32, 10.0, 0.5, 10.5, 1.0, 11.0, 1.5, 11.5, 2.0, 12.0, 2.5, 12.5, 3.0, 13.0, 3.0, 13.0,
    ];
    for (i, (a, b)) in out.iter().zip(expected.iter()).enumerate() {
        assert!((a - b).abs() < 1e-6, "sample {i}: {a} vs {b}");
    }
}

#[test]
fn pitch_shift_zero_semitones_is_exact_identity() {
    let input: Vec<f32> = (0..513).map(|i| (i as f32 * 0.07).cos()).collect();
    assert_eq!(pitch_shift(&input, 1, 0.0), input);
    assert_eq!(pitch_shift(&input, 1, 1e-12), input);
}

#[test]
fn pitch_shift_preserves_length_for_shifted_audio() {
    let input = sine(8_192, 440.0, 0.7);
    for semitones in [-12.0, -5.0, 7.0, 12.0] {
        let out = pitch_shift(&input, 1, semitones);
        assert_eq!(out.len(), input.len(), "semitones {semitones}");
        assert_finite(&out, "pitch shift length");
    }

    let stereo: Vec<f32> = input.iter().flat_map(|&s| [s, -s]).collect();
    let out = pitch_shift(&stereo, 2, 7.0);
    assert_eq!(out.len(), stereo.len());
    assert_eq!(out.len() % 2, 0);
}

#[test]
fn pitch_shift_plus_minus_octave_frequency_tolerance() {
    let down_input = sine(22_050, 440.0, 0.8);
    let down = pitch_shift(&down_input, 1, -12.0);
    let mid = &down[down.len() / 4..down.len() * 3 / 4];
    let f_down = zero_crossing_freq(mid, SR);
    assert!((f_down - 220.0).abs() < 20.0, "-12 semitones: {f_down} Hz");

    let up_input = sine(22_050, 220.0, 0.8);
    let up = pitch_shift(&up_input, 1, 12.0);
    let mid = &up[up.len() / 4..up.len() * 3 / 4];
    let f_up = zero_crossing_freq(mid, SR);
    assert!((f_up - 440.0).abs() < 20.0, "+12 semitones: {f_up} Hz");
}

#[test]
fn pitch_shift_empty_and_short_inputs_are_safe() {
    assert!(pitch_shift(&[], 1, 12.0).is_empty());
    assert!(pitch_shift(&[], 2, -12.0).is_empty());

    for frames in [1usize, 2, 10, 63] {
        let input = sine(frames, 440.0, 0.5);
        let out = pitch_shift(&input, 1, 12.0);
        assert_eq!(out.len(), frames, "frames {frames}");
        assert_finite(&out, "short pitch shift");

        let stereo: Vec<f32> = input.iter().flat_map(|&s| [s, s]).collect();
        let out = pitch_shift(&stereo, 2, -7.0);
        assert_eq!(out.len(), stereo.len(), "stereo frames {frames}");
        assert_eq!(out.len() % 2, 0);
        assert_finite(&out, "short stereo pitch shift");
    }
}

#[test]
fn loop_crossfade_zero_or_large_fade_is_unchanged() {
    let input = sine(128, 100.0, 0.8);
    assert_eq!(loop_crossfade(&input, 1, 0), input);
    assert_eq!(loop_crossfade(&input, 1, 128), input);
    assert_eq!(loop_crossfade(&input, 1, 1_000), input);
    assert_eq!(loop_crossfade(&input, 1, usize::MAX), input);

    let stereo: Vec<f32> = input.iter().flat_map(|&s| [s, -s]).collect();
    assert_eq!(loop_crossfade(&stereo, 2, 0), stereo);
    assert_eq!(loop_crossfade(&stereo, 2, 128), stereo);

    assert!(loop_crossfade(&[], 1, 0).is_empty());
    assert!(loop_crossfade(&[], 2, 10).is_empty());
}

#[test]
fn loop_crossfade_shortens_by_fade_frames_and_blends_boundaries() {
    let mut input = vec![0.0f32; 16];
    for (i, s) in input[..8].iter_mut().enumerate() {
        *s = 1.0 + i as f32 * 0.0;
    }
    for (i, s) in input[8..].iter_mut().enumerate() {
        *s = 0.25 + i as f32 * 0.05;
    }
    let fade = 4;
    let keep = 12;
    let out = loop_crossfade(&input, 1, fade);
    assert_eq!(out.len(), keep);

    // Unfaded region is copied verbatim.
    assert_eq!(&out[fade..], &input[fade..keep]);

    // Fade window mixes head (old start) with tail (old keep..keep+fade).
    for i in 0..fade {
        let t = i as f32 / fade as f32;
        let expected = input[i] * t.sqrt() + input[keep + i] * (1.0 - t).sqrt();
        assert!((out[i] - expected).abs() < 1e-6, "fade sample {i}");
    }
    // Equal-power endpoints: start is tail, last faded sample is mostly head.
    assert_eq!(out[0], input[keep]);
    assert!(out[0] < out[fade - 1]);
}

#[test]
fn loop_crossfade_equal_power_constant_signals() {
    let input = vec![1.0f32; 8];
    let out = loop_crossfade(&input, 1, 4);
    assert_eq!(out.len(), 4);
    let midpoint = out[2];
    assert!(
        (midpoint - std::f32::consts::SQRT_2).abs() < 1e-6,
        "mid {midpoint}"
    );
    assert!(midpoint > 1.0);
    for sample in &out {
        assert!(sample.is_finite());
        assert!((*sample - 1.0).abs() < 0.5);
    }
}

#[test]
fn loop_crossfade_stereo_processes_channels_independently() {
    let frames = 10;
    let fade = 4;
    let mut stereo = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        stereo.push(1.0 + i as f32 * 0.01);
        stereo.push(-(1.0 + i as f32 * 0.01));
    }
    let out = loop_crossfade(&stereo, 2, fade);
    assert_eq!(out.len(), (frames - fade) * 2);
    for pair in out.as_chunks::<2>().0 {
        assert!((pair[0] + pair[1]).abs() < 1e-6, "pair {pair:?}");
    }
}

#[test]
fn loop_crossfade_handles_tiny_and_odd_inputs_without_oob() {
    let input = [0.1f32, 0.2, 0.3, 0.4, 0.5];
    let out = loop_crossfade(&input, 2, 1);
    assert_eq!(out.len(), 2);
    // The one faded frame is replaced by the old tail frame at t = 0.
    assert_eq!(out, [0.3, 0.4]);

    let out = loop_crossfade(&input, 2, 2);
    assert_eq!(out, input);

    let out = loop_crossfade(&[0.7], 2, 1);
    assert_eq!(out, [0.7]);

    let out = loop_crossfade(&[0.7], 0, 0);
    assert_eq!(out, [0.7]);
}

#[test]
fn conform_hq_tempo_only_scales_length_for_120_to_90_and_150() {
    let frames = 44_100;
    let input = sine(frames, 220.0, 0.5);
    for (target_bpm, expected_ratio) in [(90.0, 120.0 / 90.0), (150.0, 120.0 / 150.0)] {
        let out = conform_hq(&input, 1, 44_100, 120.0, target_bpm, 0.0)
            .expect("tempo-only conform should succeed");
        assert_finite(&out, "conform tempo");
        let ratio = out.len() as f64 / input.len() as f64;
        assert!(
            (ratio - expected_ratio).abs() < 0.05,
            "120->{target_bpm}: ratio {ratio}, expected {expected_ratio}"
        );
        assert!(rms(&out) > 0.05, "120->{target_bpm}: output near silent");
    }
}

#[test]
fn conform_hq_semitone_shift_keeps_length_and_shifts_pitch() {
    let frames = 44_100;
    let input = sine(frames, 220.0, 0.6);
    let out = conform_hq(&input, 1, 44_100, 120.0, 120.0, 12.0)
        .expect("pitch-only conform should succeed");
    assert_finite(&out, "conform pitch");
    let ratio = out.len() as f64 / input.len() as f64;
    assert!((ratio - 1.0).abs() < 0.05, "length ratio {ratio}");
    let mid = &out[out.len() / 4..out.len() * 3 / 4];
    let f = zero_crossing_freq(mid, SR);
    assert!((f - 440.0).abs() < 30.0, "shifted frequency {f} Hz");
}

#[test]
fn conform_hq_stereo_keeps_interleaving_and_both_channels_audible() {
    let frames = 44_100;
    let left = sine(frames, 220.0, 0.5);
    let right = sine(frames, 330.0, 0.5);
    let stereo: Vec<f32> = left
        .iter()
        .zip(&right)
        .flat_map(|(&l, &r)| [l, r])
        .collect();
    let out =
        conform_hq(&stereo, 2, 44_100, 120.0, 90.0, 0.0).expect("stereo conform should succeed");
    assert_eq!(out.len() % 2, 0, "stereo output must stay interleaved");
    assert_finite(&out, "stereo conform");
    let l: Vec<f32> = out.as_chunks::<2>().0.iter().map(|p| p[0]).collect();
    let r: Vec<f32> = out.as_chunks::<2>().0.iter().map(|p| p[1]).collect();
    assert!(rms(&l) > 0.05, "left silent: {}", rms(&l));
    assert!(rms(&r) > 0.05, "right silent: {}", rms(&r));
}

#[test]
fn conform_hq_invalid_bpm_returns_none() {
    let input = sine(4_096, 220.0, 0.5);
    assert!(conform_hq(&input, 1, 44_100, 0.0, 120.0, 0.0).is_none());
    assert!(conform_hq(&input, 1, 44_100, 120.0, 0.0, 0.0).is_none());
    assert!(conform_hq(&input, 1, 44_100, -120.0, 120.0, 0.0).is_none());
}

#[test]
fn conform_hq_tiny_inputs_are_safe() {
    for frames in [0usize, 1, 16, 63] {
        let input = sine(frames, 220.0, 0.5);
        if let Some(out) = conform_hq(&input, 1, 44_100, 120.0, 90.0, 0.0) {
            assert_finite(&out, "tiny conform");
        }
        if let Some(out) = conform_hq(&input, 2, 44_100, 120.0, 120.0, 12.0) {
            assert_finite(&out, "tiny stereo conform");
            assert_eq!(out.len() % 2, 0);
        }
    }
}
