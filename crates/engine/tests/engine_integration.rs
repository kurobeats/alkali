use alkali_engine::{conv, fx, fx2, fx3, play_buffer, record};

fn stereo_from_mono(mono: &[f32]) -> Vec<f32> {
    mono.iter().flat_map(|&s| [s, s]).collect()
}

fn sine_stereo(frames: usize, freq: f32, amp: f32, sr: f32) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (2.0 * std::f32::consts::PI * freq * i as f32 / sr).sin() * amp;
            [v, v]
        })
        .collect()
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

fn max_abs(samples: &[f32]) -> f32 {
    samples.iter().map(|s| s.abs()).fold(0.0f32, f32::max)
}

#[test]
fn fx_default_params_are_identity() {
    let input: Vec<f32> = (0..2048).map(|i| (i as f32 * 0.017).sin() * 0.6).collect();
    let expected = input.clone();
    let mut samples = input;
    fx::process(&mut samples, 44_100, &fx::FxParams::default());
    assert_eq!(samples, expected);
}

#[test]
fn fx_delay_echo_timing_amplitude_and_channel_isolation() {
    let sr = 44_100u32;
    let frames = 1_000usize;
    let delay_frames = (0.02 * sr as f32) as usize;
    let mut samples = vec![0.0f32; frames * 2];
    samples[0] = 1.0;
    samples[1] = 0.0;
    let p = fx::FxParams {
        delay_seconds: 0.02,
        delay_mix: 0.5,
        delay_feedback: 0.0,
        reverb_mix: 0.0,
        ..Default::default()
    };
    fx::process(&mut samples, sr, &p);
    assert_finite(&samples, "delay echo");
    assert_eq!(delay_frames, 882);

    // Dry impulse passes the lowpass path; echo appears one delay later.
    assert!(samples[0].abs() > 0.3, "dry impulse {}", samples[0]);
    let before_echo = samples[(delay_frames - 1) * 2].abs();
    let echo = samples[delay_frames * 2].abs();
    assert!(before_echo < 0.01, "pre-echo leaked: {before_echo}");
    assert!(
        (0.25..0.45).contains(&echo),
        "echo amplitude {echo} at frame {delay_frames}"
    );

    // Right channel was silent and must stay silent (no channel bleed).
    for frame in 0..frames {
        assert!(samples[frame * 2 + 1].abs() < 1e-6, "right frame {frame}");
    }
}

#[test]
fn fx_delay_feedback_decays_successive_echoes() {
    let sr = 8_000u32;
    let frames = 320usize;
    let delay_frames = (0.01 * sr as f32) as usize;
    let mut samples = vec![0.0f32; frames * 2];
    samples[0] = 1.0;
    samples[1] = 1.0;
    let p = fx::FxParams {
        delay_seconds: 0.01,
        delay_mix: 0.25,
        delay_feedback: 0.5,
        reverb_mix: 0.0,
        ..Default::default()
    };
    fx::process(&mut samples, sr, &p);
    assert_finite(&samples, "delay feedback");
    assert_eq!(delay_frames, 80);

    let e1 = samples[delay_frames * 2];
    let e2 = samples[(delay_frames * 2) * 2];
    let e3 = samples[(delay_frames * 3) * 2];
    assert!(e1 > 0.1, "first echo {e1}");
    assert!(e2 > 0.0, "second echo {e2}");
    assert!(e3 > 0.0, "third echo {e3}");
    assert!((e2 / e1 - 0.5).abs() < 0.05, "decay ratio {e2}/{e1}");
    assert!((e3 / e2 - 0.5).abs() < 0.05, "decay ratio {e3}/{e2}");
}

#[test]
fn fx_lowpass_passes_lows_and_attenuates_highs() {
    let sr = 16_000u32;
    let frames = 1_600usize;
    let p = fx::FxParams {
        cutoff_hz: 500.0,
        ..Default::default()
    };

    let low = sine_stereo(frames, 100.0, 0.5, sr as f32);
    let mut low_out = low.clone();
    fx::process(&mut low_out, sr, &p);
    let low_before = rms(&low[frames..]);
    let low_after = rms(&low_out[frames..]);
    assert!(
        low_after > low_before * 0.7,
        "low rms {low_after} vs {low_before}"
    );

    let high = sine_stereo(frames, 5_000.0, 0.5, sr as f32);
    let mut high_out = high.clone();
    fx::process(&mut high_out, sr, &p);
    let high_before = rms(&high[frames..]);
    let high_after = rms(&high_out[frames..]);
    assert!(
        high_after < high_before * 0.1,
        "high rms {high_after} vs {high_before}"
    );
    assert_finite(&high_out, "lowpass");
}

#[test]
fn fx_cutoff_clamps_at_low_and_high_boundaries() {
    let sr = 8_000u32;
    let frames = 512usize;
    let input = sine_stereo(frames, 440.0, 0.4, sr as f32);

    let mut low_zero = input.clone();
    fx::process(
        &mut low_zero,
        sr,
        &fx::FxParams {
            cutoff_hz: 0.0,
            ..Default::default()
        },
    );
    let mut low_clamped = input.clone();
    fx::process(
        &mut low_clamped,
        sr,
        &fx::FxParams {
            cutoff_hz: 40.0,
            ..Default::default()
        },
    );
    assert_eq!(low_zero, low_clamped, "cutoff below 40 Hz should clamp");
    assert_finite(&low_zero, "low cutoff");

    let p_high = fx::FxParams {
        cutoff_hz: 1.0e9,
        delay_seconds: 0.01,
        delay_mix: 0.25,
        reverb_mix: 0.0,
        ..Default::default()
    };
    let mut high_extreme = input.clone();
    fx::process(&mut high_extreme, sr, &p_high);
    let mut high_clamped = input;
    fx::process(
        &mut high_clamped,
        sr,
        &fx::FxParams {
            cutoff_hz: 17_999.0,
            ..p_high
        },
    );
    assert_eq!(high_extreme, high_clamped, "cutoff above Nyquist clamp");
    assert_finite(&high_extreme, "high cutoff");
}

#[test]
fn fx_reverb_adds_a_finite_tail() {
    let sr = 8_000u32;
    let frames = 4_000usize;
    let mut samples = vec![0.0f32; frames * 2];
    samples[0] = 1.0;
    samples[1] = 1.0;
    let p = fx::FxParams {
        cutoff_hz: 18_000.0,
        delay_mix: 0.0,
        reverb_mix: 0.5,
        ..Default::default()
    };
    fx::process(&mut samples, sr, &p);
    assert_finite(&samples, "reverb");
    let tail_max = max_abs(&samples[1_000 * 2..]);
    assert!(tail_max > 1e-4, "reverb tail too quiet: {tail_max}");
    assert!(tail_max < 10.0, "reverb tail too large: {tail_max}");
    assert!(samples[frames * 2 - 1].abs() > 1e-5, "tail ended silent");
}

#[test]
fn fx_empty_short_and_zero_inputs_are_safe() {
    let active = fx::FxParams {
        cutoff_hz: 500.0,
        delay_seconds: 0.01,
        delay_mix: 0.5,
        delay_feedback: 0.5,
        reverb_mix: 0.5,
    };
    let mut empty: Vec<f32> = Vec::new();
    fx::process(&mut empty, 44_100, &active);
    assert!(empty.is_empty());

    let mut one_frame = vec![0.25f32, -0.25];
    fx::process(&mut one_frame, 44_100, &active);
    assert_finite(&one_frame, "fx one frame");

    let mut odd = vec![0.25f32];
    fx::process(&mut odd, 44_100, &active);
    assert_eq!(odd, vec![0.25], "odd trailing sample is left untouched");

    let mut three = vec![0.25f32, -0.25, 0.5];
    fx::process(&mut three, 44_100, &active);
    assert_finite(&three, "fx odd buffer");
    assert_eq!(three[2], 0.5, "odd trailing sample is left untouched");

    let mut zeros = vec![0.0f32; 64 * 2];
    fx::process(&mut zeros, 44_100, &active);
    assert!(
        zeros.iter().all(|s| s.abs() < 1e-6),
        "zero input produced {:?}",
        max_abs(&zeros)
    );
}

#[test]
fn fx2_default_params_are_identity() {
    let input: Vec<f32> = (0..1024).map(|i| (i as f32 * 0.031).cos() * 0.5).collect();
    let expected = input.clone();
    let mut samples = input;
    fx2::process(&mut samples, 44_100, &fx2::Fx2Params::default());
    assert_eq!(samples, expected);
}

#[test]
fn fx2_drive_saturates_and_stays_bounded() {
    let values = [
        -10.0f32, -2.0, -1.0, -0.9, -0.1, 0.0, 0.1, 0.9, 1.0, 2.0, 10.0,
    ];
    let mut samples: Vec<f32> = values.iter().flat_map(|&v| [v, v]).collect();
    let p = fx2::Fx2Params {
        drive: 1.0,
        ..Default::default()
    };
    fx2::process(&mut samples, 44_100, &p);
    assert_finite(&samples, "drive");

    for (i, &v) in values.iter().enumerate() {
        let out = samples[i * 2];
        assert_eq!(out, samples[i * 2 + 1], "channels must match at {v}");
        assert!(out.abs() <= 1.0 / 3.0 + 1e-4, "drive bound at {v}: {out}");
        let expected = (v * 10.0).tanh() / 3.0;
        assert!(
            (out - expected).abs() < 1e-4,
            "drive {v}: {out} vs {expected}"
        );
    }
    for i in 0..values.len() {
        let neg = samples[(values.len() - 1 - i) * 2];
        assert!(
            (samples[i * 2] + neg).abs() < 1e-5,
            "drive symmetry at index {i}"
        );
    }
    assert!(samples[4 * 2].abs() > 0.2, "small input should not vanish");
}

#[test]
fn fx2_eq_bands_boost_and_cut() {
    let sr = 44_100u32;
    let frames = 8_192usize;
    let start = frames / 2;
    let cases = [
        ("low", 100.0f32, 1.3f32, 0.8f32),
        ("mid", 1_000.0, 1.3, 0.8),
        ("high", 6_000.0, 1.2, 0.85),
    ];
    for (band, freq, boost_min, cut_max) in cases {
        let input = sine_stereo(frames, freq, 0.25, sr as f32);
        let before = rms(&input[start * 2..]);

        let boost_params = match band {
            "low" => fx2::Fx2Params {
                eq_low_db: 12.0,
                ..Default::default()
            },
            "mid" => fx2::Fx2Params {
                eq_mid_db: 12.0,
                ..Default::default()
            },
            _ => fx2::Fx2Params {
                eq_high_db: 12.0,
                ..Default::default()
            },
        };
        let mut boosted = input.clone();
        fx2::process(&mut boosted, sr, &boost_params);
        let boosted_rms = rms(&boosted[start * 2..]);
        assert!(
            boosted_rms > before * boost_min,
            "{band} boost: {boosted_rms} vs {before}"
        );

        let cut_params = match band {
            "low" => fx2::Fx2Params {
                eq_low_db: -12.0,
                ..Default::default()
            },
            "mid" => fx2::Fx2Params {
                eq_mid_db: -12.0,
                ..Default::default()
            },
            _ => fx2::Fx2Params {
                eq_high_db: -12.0,
                ..Default::default()
            },
        };
        let mut cut = input.clone();
        fx2::process(&mut cut, sr, &cut_params);
        let cut_rms = rms(&cut[start * 2..]);
        assert!(
            cut_rms < before * cut_max,
            "{band} cut: {cut_rms} vs {before}"
        );
        assert_finite(&boosted, "eq boost");
        assert_finite(&cut, "eq cut");
    }
}

#[test]
fn fx2_chorus_and_flange_change_output_but_stay_bounded() {
    let sr = 44_100u32;
    let frames = 4_096usize;
    let input = sine_stereo(frames, 440.0, 0.4, sr as f32);

    for p in [
        fx2::Fx2Params {
            chorus_mix: 0.5,
            ..Default::default()
        },
        fx2::Fx2Params {
            flange_mix: 0.5,
            ..Default::default()
        },
    ] {
        let mut out = input.clone();
        fx2::process(&mut out, sr, &p);
        assert_ne!(out, input, "effect should change output: {p:?}");
        assert_finite(&out, "modulated delay");
        assert!(
            max_abs(&out) <= 0.4 * 1.5 + 1e-4,
            "modulated delay exceeded expected bound: {}",
            max_abs(&out)
        );
    }
}

#[test]
fn fx2_extreme_params_are_finite() {
    let sr = 44_100u32;
    let frames = 1_024usize;
    let input = sine_stereo(frames, 440.0, 0.5, sr as f32);
    let p = fx2::Fx2Params {
        chorus_mix: 2.0,
        flange_mix: 2.0,
        drive: 100.0,
        eq_low_db: 24.0,
        eq_mid_db: -24.0,
        eq_high_db: 24.0,
    };
    let mut out = input;
    fx2::process(&mut out, sr, &p);
    assert_finite(&out, "fx2 extreme");
    assert_eq!(out.len(), frames * 2);
}

#[test]
fn fx2_empty_and_short_inputs_are_safe() {
    let active = fx2::Fx2Params {
        chorus_mix: 0.5,
        flange_mix: 0.5,
        drive: 0.5,
        eq_low_db: 6.0,
        eq_mid_db: -6.0,
        eq_high_db: 6.0,
    };
    let mut empty: Vec<f32> = Vec::new();
    fx2::process(&mut empty, 44_100, &active);
    assert!(empty.is_empty());

    let mut one_frame = vec![0.25f32, -0.25];
    fx2::process(&mut one_frame, 44_100, &active);
    assert_finite(&one_frame, "fx2 one frame");

    let mut three = vec![0.25f32, -0.25, 0.5];
    fx2::process(&mut three, 44_100, &active);
    assert_finite(&three, "fx2 odd buffer");
    assert_eq!(three[2], 0.5, "odd trailing sample is left untouched");
}

#[test]
fn fx3_invert_is_exact_negation() {
    let input = [
        0.0f32,
        -0.0,
        0.5,
        -0.5,
        1.0,
        -1.0,
        0.125,
        -0.333_333_34,
        1e-6,
        -1e-6,
    ];
    let mut out = input;
    fx3::process(
        &mut out,
        44_100,
        &fx3::Fx3Params {
            invert: true,
            ..Default::default()
        },
    );
    for (i, (a, b)) in out.iter().zip(input.iter()).enumerate() {
        assert_eq!(*a, -*b, "invert mismatch at {i}");
    }
}

#[test]
fn fx3_dc_remove_converges_to_zero() {
    let sr = 8_000u32;
    let frames = 5_000usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for _ in 0..frames {
        samples.push(0.5f32);
        samples.push(-0.5f32);
    }
    fx3::process(
        &mut samples,
        sr,
        &fx3::Fx3Params {
            dc_remove: true,
            ..Default::default()
        },
    );
    assert_finite(&samples, "dc remove");
    let left = |frame: usize| samples[frame * 2].abs();
    assert!(left(0) > 0.4, "first sample not passed: {}", left(0));
    assert!(left(1_000) > left(2_000));
    assert!(left(2_000) > left(4_000));
    assert!(left(4_000) > left(frames - 1));
    assert!(
        left(frames - 1) < 0.01,
        "dc did not converge: {}",
        left(frames - 1)
    );
    for frame in 0..frames {
        assert!(
            (samples[frame * 2] + samples[frame * 2 + 1]).abs() < 1e-4,
            "channel symmetry at frame {frame}"
        );
    }
}

#[test]
fn fx3_ring_modulator_is_bounded_and_modulates() {
    let sr = 8_000u32;
    let frames = 4_000usize;
    let input = sine_stereo(frames, 440.0, 0.5, sr as f32);
    let mut out = input.clone();
    fx3::process(
        &mut out,
        sr,
        &fx3::Fx3Params {
            ring_mix: 1.0,
            ..Default::default()
        },
    );
    assert_finite(&out, "ring mod");
    assert!(out[0].abs() < 1e-6, "carrier starts at zero: {}", out[0]);
    assert!(max_abs(&out) <= 0.5 + 1e-4, "ring bound {}", max_abs(&out));
    assert_ne!(out, input);
}

#[test]
fn fx3_phaser_is_finite_and_bounded() {
    let sr = 8_000u32;
    let frames = 4_000usize;
    let input = sine_stereo(frames, 440.0, 0.5, sr as f32);
    let mut out = input.clone();
    fx3::process(
        &mut out,
        sr,
        &fx3::Fx3Params {
            phaser_mix: 0.7,
            ..Default::default()
        },
    );
    assert_finite(&out, "phaser");
    assert_ne!(out, input);
    assert!(max_abs(&out) < 2.0, "phaser bound {}", max_abs(&out));
    assert!(rms(&out) > 0.05, "phaser output silent");
}

#[test]
fn fx3_autopan_modulates_left_right_and_stays_bounded() {
    let sr = 8_000u32;
    let frames = 8_001usize;
    let input = stereo_from_mono(&vec![0.5f32; frames]);
    let mut out = input;
    fx3::process(
        &mut out,
        sr,
        &fx3::Fx3Params {
            autopan_depth: 1.0,
            ..Default::default()
        },
    );
    assert_finite(&out, "autopan");
    assert!(
        max_abs(&out) <= 0.5 * 1.4 + 1e-4,
        "autopan bound {}",
        max_abs(&out)
    );
    // At t = 0.25 s the pan is positive, so right exceeds left.
    let frame = 2_000usize;
    let l = out[frame * 2];
    let r = out[frame * 2 + 1];
    assert!(r > l * 1.2, "pan at 0.25s: L={l} R={r}");
    // At t = 1 s the pan is at its positive peak: left is muted.
    let frame = 8_000usize;
    assert!(
        out[frame * 2].abs() < 0.01,
        "left at 1s: {}",
        out[frame * 2]
    );
    assert!(
        out[frame * 2 + 1].abs() > 0.6,
        "right at 1s: {}",
        out[frame * 2 + 1]
    );
}

#[test]
fn fx3_empty_and_short_inputs_are_safe() {
    let active = fx3::Fx3Params {
        phaser_mix: 0.5,
        ring_mix: 0.5,
        autopan_depth: 0.5,
        invert: true,
        dc_remove: true,
    };
    let mut empty: Vec<f32> = Vec::new();
    fx3::process(&mut empty, 44_100, &active);
    assert!(empty.is_empty());

    let mut one_frame = vec![0.25f32, -0.25];
    fx3::process(&mut one_frame, 44_100, &active);
    assert_finite(&one_frame, "fx3 one frame");

    let mut three = vec![0.25f32, -0.25, 0.5];
    fx3::process(&mut three, 44_100, &active);
    assert_finite(&three, "fx3 odd buffer");
    assert_eq!(three[2], 0.5, "odd trailing sample is left untouched");

    let mut zeros = vec![0.0f32; 64 * 2];
    fx3::process(&mut zeros, 44_100, &active);
    assert!(
        zeros.iter().all(|s| s.abs() < 1e-6),
        "fx3 zero input produced {}",
        max_abs(&zeros)
    );
}

#[test]
fn fx3_combined_processing_is_finite_and_bounded() {
    let sr = 8_000u32;
    let frames = 2_001usize;
    let input = sine_stereo(frames, 330.0, 0.3, sr as f32);
    let mut out = input.clone();
    fx3::process(
        &mut out,
        sr,
        &fx3::Fx3Params {
            phaser_mix: 0.5,
            ring_mix: 0.5,
            autopan_depth: 0.5,
            invert: true,
            dc_remove: true,
        },
    );
    assert_eq!(out.len(), input.len());
    assert_finite(&out, "fx3 combined");
    assert_ne!(out, input);
    assert!(max_abs(&out) < 2.0, "combined bound {}", max_abs(&out));
    assert!(rms(&out) > 0.01, "combined output silent");
}

#[test]
fn conv_mix_zero_is_exact_identity() {
    let input: Vec<f32> = (0..256).map(|i| (i as f32 * 0.11).sin() * 0.5).collect();
    let mut samples = input.clone();
    conv::process(&mut samples, 44_100, 0.0, 0.5);
    assert_eq!(samples, input);

    let mut negative = input.clone();
    conv::process(&mut negative, 44_100, -1.0, 0.5);
    assert_eq!(negative, input);
}

#[test]
fn conv_adds_deterministic_tail_after_impulse() {
    let sr = 8_000u32;
    let frames = 800usize;
    let mut first = vec![0.0f32; frames * 2];
    first[0] = 1.0;
    first[1] = 1.0;
    let mut second = first.clone();
    conv::process(&mut first, sr, 0.5, 0.05);
    conv::process(&mut second, sr, 0.5, 0.05);
    assert_eq!(first, second, "conv must be deterministic");
    assert_finite(&first, "conv tail");

    let tail_energy: f32 = first[4 * 2..400 * 2].iter().map(|s| s * s).sum();
    assert!(tail_energy > 0.0, "no reverb tail after impulse");
    for frame in 400..frames {
        assert_eq!(first[frame * 2], 0.0, "tail past IR at frame {frame}");
        assert_eq!(first[frame * 2 + 1], 0.0, "tail past IR at frame {frame}");
    }
    assert!(first[0].is_finite());
}

#[test]
fn conv_mix_one_is_finite_and_removes_dry_with_zero_decay() {
    let sr = 8_000u32;
    let frames = 400usize;
    let input = sine_stereo(frames, 330.0, 0.5, sr as f32);
    let mut wet = input.clone();
    conv::process(&mut wet, sr, 1.0, 0.05);
    assert_eq!(wet.len(), input.len());
    assert_finite(&wet, "conv mix 1");
    assert!(max_abs(&wet) < 2.0, "conv mix 1 bound {}", max_abs(&wet));

    let mut dry_removed = stereo_from_mono(&[0.5f32; 16]);
    let expected_zero = vec![0.0f32; dry_removed.len()];
    conv::process(&mut dry_removed, sr, 1.0, 0.0);
    assert_eq!(dry_removed, expected_zero);
}

#[test]
fn conv_empty_short_and_odd_inputs_are_safe() {
    let mut empty: Vec<f32> = Vec::new();
    conv::process(&mut empty, 44_100, 0.5, 0.5);
    assert!(empty.is_empty());

    let mut one_frame = vec![0.25f32, -0.25];
    conv::process(&mut one_frame, 44_100, 0.5, 0.1);
    assert_finite(&one_frame, "conv one frame");

    let mut odd = vec![0.25f32];
    conv::process(&mut odd, 44_100, 0.5, 0.1);
    assert_finite(&odd, "conv odd input");
}

#[test]
fn play_buffer_empty_returns_err_or_stoppable_player() {
    match play_buffer(Vec::new(), 44_100, None) {
        Ok(player) => {
            assert_eq!(player.sample_rate, 44_100);
            let _ = player.position_frames();
            player.stop();
            drop(player);
        }
        Err(message) => assert!(!message.is_empty(), "error message should be descriptive"),
    }
}

#[test]
fn record_zero_seconds_returns_err_or_finite_stereo() {
    match record(0.0, 44_100) {
        Ok(samples) => {
            assert_eq!(samples.len() % 2, 0, "recorded samples must be stereo");
            assert_finite(&samples, "record");
        }
        Err(message) => assert!(!message.is_empty(), "error message should be descriptive"),
    }
}
