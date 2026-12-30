use alkali_engine::*;
use std::sync::Arc;

fn finite(samples: &[f32]) {
    assert!(samples.iter().all(|s| s.is_finite()), "{samples:?}");
}

#[test]
fn fx_zero_and_huge_sample_rates_do_not_panic() {
    // Regression: sr=0 made the biquad clamp bounds inverted (panic),
    // and BlockMixer::new(0) hit it via the reverb bus.
    for sr in [0u32, 1, 100, u32::MAX] {
        let mut s = vec![0.5f32, -0.5, 0.25, -0.25];
        fx::process(
            &mut s,
            sr,
            &fx::FxParams {
                cutoff_hz: 1_000.0,
                delay_mix: 0.5,
                reverb_mix: 0.5,
                ..Default::default()
            },
        );
        finite(&s);
        let mut s = vec![0.5f32, -0.5];
        fx2::process(
            &mut s,
            sr,
            &fx2::Fx2Params {
                chorus_mix: 0.5,
                eq_low_db: 12.0,
                ..Default::default()
            },
        );
        finite(&s);
        let mut s = vec![0.5f32, -0.5];
        fx3::process(
            &mut s,
            sr,
            &fx3::Fx3Params {
                phaser_mix: 0.5,
                autopan_depth: 1.0,
                ..Default::default()
            },
        );
        finite(&s);
        let mut s = vec![0.5f32; 256];
        conv::process(&mut s, sr, 0.5, 1.0);
        finite(&s);
        let mut mixer = BlockMixer::new(sr);
        let mut out = [1.0f32; 4];
        mixer.process_block(&mut out, 0); // empty project render
        finite(&out);
    }
}

#[test]
fn fx_non_finite_params_and_samples_do_not_poison_state() {
    let sr = 44_100;
    let mut state = fx::FxState::new(
        sr,
        fx::FxParams {
            cutoff_hz: f32::NAN,
            delay_seconds: f32::INFINITY,
            delay_mix: f32::NAN,
            delay_feedback: f32::NAN,
            reverb_mix: f32::INFINITY,
        },
    );
    let mut s = vec![f32::NAN, f32::INFINITY, 0.5, -0.5];
    state.process(&mut s);
    finite(&s);
    state.set_params(fx::FxParams {
        delay_mix: 0.5,
        delay_seconds: 0.01,
        ..Default::default()
    });
    let mut s = vec![0.5f32; 4096];
    state.process(&mut s);
    finite(&s);

    let mut s = vec![0.5f32; 4096];
    fx2::process(
        &mut s,
        sr,
        &fx2::Fx2Params {
            chorus_mix: f32::INFINITY,
            flange_mix: f32::NAN,
            drive: f32::INFINITY,
            eq_low_db: 1e30,
            eq_mid_db: f32::NAN,
            eq_high_db: -1e30,
        },
    );
    finite(&s);

    // Autopan depth past 1.0 used to sqrt a negative and NaN the frame.
    let mut s = vec![0.5f32; 4096];
    fx3::process(
        &mut s,
        sr,
        &fx3::Fx3Params {
            autopan_depth: 100.0,
            phaser_mix: f32::NAN,
            ring_mix: f32::INFINITY,
            ..Default::default()
        },
    );
    finite(&s);
}

#[test]
fn mixer_weird_gains_pan_sends_and_source_stay_finite() {
    let mut mixer = BlockMixer::new(44_100);
    let mut track = MixTrack::new(Arc::from(
        vec![0.5, f32::NAN, f32::INFINITY, 0.5].as_slice(),
    ));
    track.gain = f32::NAN;
    track.pan = f32::INFINITY;
    track.bus_send = f32::NAN;
    track.bus_sends = vec![(0, f32::INFINITY), (usize::MAX, 1.0)];
    track.sidechain_from = Some(0);
    track.sidechain_amount = f32::NAN;
    track.delay_frames = usize::MAX;
    track.insert = Some(Box::new(|buf: &mut [f32]| buf.fill(f32::NAN)));
    mixer.add_track(track);
    mixer.add_bus("bus", ChainParams::default(), f32::NAN);
    mixer.master_gain = f32::INFINITY;
    mixer.bus_return = f32::NAN;
    mixer.bpm = f64::NAN;
    mixer.project_bpm = -1.0;
    mixer.tempo_markers = vec![(0.0, f64::NAN), (4.0, 1e300), (f64::NAN, 120.0)];
    mixer.key_env = vec![(0.0, f32::NAN), (4.0, 1e30)];
    mixer.metronome = true;
    mixer.loop_region = Some((usize::MAX - 1, usize::MAX));
    mixer.punch_region = Some((10, 5));
    let mut out = [0.0f32; 1024];
    mixer.process_block(&mut out, usize::MAX - 10);
    finite(&out);
    // And it recovers once parameters are sane again (no poisoned bus).
    mixer.tracks[0].gain = 1.0;
    mixer.tracks[0].insert = None;
    mixer.tracks[0].delay_frames = 0;
    mixer.master_gain = 1.0;
    mixer.loop_region = None;
    mixer.punch_region = None;
    mixer.process_block(&mut out, 0);
    finite(&out);
}

#[test]
fn mixer_delete_everything_drops_stale_state() {
    let mut mixer = BlockMixer::new(44_100);
    let mut track = MixTrack::new(Arc::from(vec![0.5f32; 8192].as_slice()));
    track.fx.fx.delay_mix = 1.0;
    track.fx.fx.delay_seconds = 0.01;
    mixer.add_track(track);
    let mut out = [0.0f32; 8192];
    mixer.process_block(&mut out, 0);
    // Delete everything, then add a silent track: no delay tail from
    // the deleted track may leak into it.
    mixer.tracks.clear();
    mixer.add_track(MixTrack::new(Arc::from(vec![0.0f32; 8192].as_slice())));
    mixer.process_block(&mut out, 0);
    assert!(out.iter().all(|s| *s == 0.0), "stale FX state leaked");
}

#[test]
fn record_buffer_huge_start_frame_is_bounded() {
    let mut buf = RecordBuffer::default();
    assert_eq!(buf.write_block(usize::MAX, &[0.5, 0.5]), 0);
    assert_eq!(buf.write_block(1 << 40, &[0.5, 0.5]), 0);
    assert!(buf.existing.is_empty());
    buf.latency_frames = i32::MIN;
    assert_eq!(buf.write_block(0, &[f32::NAN, f32::INFINITY]), 0);
    buf.latency_frames = 0;
    assert_eq!(buf.write_block(0, &[f32::NAN, f32::INFINITY]), 1);
    finite(&buf.existing);
}

#[test]
fn live_synth_weird_gain_and_pitch() {
    let mut synth = LiveSynth::new(0);
    synth.master_gain = f32::NAN;
    synth.note_on(255, 255);
    synth.note_on(0, 1);
    let mut out = vec![0.0f32; 8192];
    synth.process_block(&mut out);
    finite(&out);
    synth.master_gain = f32::INFINITY;
    synth.process_block(&mut out);
    finite(&out);
}

#[test]
fn play_and_record_reject_weird_rates_and_durations() {
    assert!(play_buffer(vec![0.0; 4], 0, None).is_err());
    assert!(record(-1.0, 44_100).is_err());
    assert!(record(f32::NAN, 44_100).is_err());
    assert!(record(f32::INFINITY, 44_100).is_err());
    assert!(record(1.0, 0).is_err());
}
