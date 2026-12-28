use std::sync::Arc;

use alkali_engine::fx::{FxParams, FxState};
use alkali_engine::fx2::{Fx2Params, Fx2State};
use alkali_engine::fx3::{Fx3Params, Fx3State};
use alkali_engine::streaming::{BlockMixer, ChainParams, MixTrack, RingDrainer, RingFiller};

fn signal(frames: usize) -> Vec<f32> {
    (0..frames)
        .flat_map(|i| {
            let v = (i as f32 * 0.013).sin() * 0.6 + if i % 997 == 0 { 0.4 } else { 0.0 };
            [v, v * 0.8]
        })
        .collect()
}

#[test]
fn fx_block_processing_matches_whole_buffer() {
    let sr = 44_100;
    let input = signal(sr as usize);
    let p = FxParams {
        cutoff_hz: 2_000.0,
        delay_seconds: 0.1,
        delay_mix: 0.4,
        delay_feedback: 0.4,
        reverb_mix: 0.3,
    };
    let mut whole = input.clone();
    alkali_engine::fx::process(&mut whole, sr, &p);
    let mut blocked = input.clone();
    let mut state = FxState::new(sr, p);
    for chunk in blocked.chunks_mut(512 * 2) {
        state.process(chunk);
    }
    assert_eq!(whole, blocked);
}

#[test]
fn fx2_fx3_block_processing_matches_whole_buffer() {
    let sr = 44_100;
    let input = signal(sr as usize);
    let p2 = Fx2Params {
        chorus_mix: 0.4,
        flange_mix: 0.2,
        drive: 0.3,
        eq_low_db: 4.0,
        eq_mid_db: -3.0,
        eq_high_db: 2.0,
    };
    let mut whole = input.clone();
    alkali_engine::fx2::process(&mut whole, sr, &p2);
    let mut blocked = input.clone();
    let mut state = Fx2State::new(sr, p2);
    for chunk in blocked.chunks_mut(333 * 2) {
        state.process(chunk);
    }
    assert_eq!(whole, blocked);

    let p3 = Fx3Params {
        phaser_mix: 0.5,
        ring_mix: 0.3,
        autopan_depth: 0.6,
        invert: false,
        dc_remove: true,
    };
    let mut whole = input.clone();
    alkali_engine::fx3::process(&mut whole, sr, &p3);
    let mut blocked = input.clone();
    let mut state = Fx3State::new(sr, p3);
    for chunk in blocked.chunks_mut(333 * 2) {
        state.process(chunk);
    }
    assert_eq!(whole, blocked);
}

fn const_track(value: f32, frames: usize) -> MixTrack {
    MixTrack::new(Arc::from(vec![value; frames * 2].into_boxed_slice()))
}

#[test]
fn mixer_gain_pan_mute_solo() {
    let mut mixer = BlockMixer::new(44_100);
    let mut t = const_track(0.5, 1024);
    t.gain = 0.5;
    t.pan = -1.0;
    mixer.add_track(t);
    let mut out = vec![0.0f32; 8];
    mixer.process_block(&mut out, 0);
    // Hard left: L = tanh(0.5 * 0.5 * sqrt2), R = 0.
    let expected = (0.5f32 * 0.5 * std::f32::consts::SQRT_2).tanh();
    assert!((out[0] - expected).abs() < 1e-6, "{} vs {expected}", out[0]);
    assert_eq!(out[1], 0.0);

    mixer.tracks[0].mute = true;
    mixer.process_block(&mut out, 0);
    assert!(out.iter().all(|s| *s == 0.0));

    // Solo: second track silences the first.
    mixer.tracks[0].mute = false;
    mixer.tracks[0].pan = 0.0;
    let mut solo = const_track(0.25, 1024);
    solo.solo = true;
    mixer.add_track(solo);
    mixer.process_block(&mut out, 0);
    let expected = 0.25f32.tanh();
    assert!((out[0] - expected).abs() < 1e-6, "{} vs {expected}", out[0]);
}

#[test]
fn mixer_loop_wrap_and_bus_tail() {
    let mut mixer = BlockMixer::new(44_100);
    let mut src = vec![0.0f32; 16];
    src[0] = 0.8;
    src[1] = 0.8;
    let mut t = MixTrack::new(Arc::from(src.into_boxed_slice()));
    t.bus_send = 0.5;
    mixer.add_track(t);
    mixer.loop_region = Some((0, 8));
    let mut out = vec![0.0f32; 32];
    mixer.process_block(&mut out, 6);
    // Frame 8 wraps to frame 0 (impulse) at output frame 2.
    assert!(out[2 * 2] > 0.5, "wrapped impulse {}", out[4]);
    // Reverb bus produces a tail after the dry impulse.
    let tail: f32 = out[8..].iter().map(|s| s.abs()).sum();
    assert!(tail > 0.0);
}

#[test]
fn mixer_fx_state_persists_across_blocks() {
    let sr = 44_100;
    let src: Arc<[f32]> = Arc::from(signal(sr as usize).into_boxed_slice());
    let fx = ChainParams {
        fx: FxParams {
            delay_seconds: 0.05,
            delay_mix: 0.5,
            delay_feedback: 0.5,
            reverb_mix: 0.2,
            ..FxParams::default()
        },
        ..ChainParams::default()
    };
    let mut a = BlockMixer::new(sr);
    let mut t = MixTrack::new(src.clone());
    t.fx = fx;
    a.add_track(t);
    let mut whole = vec![0.0f32; sr as usize * 2];
    a.process_block(&mut whole, 0);

    let mut b = BlockMixer::new(sr);
    let mut t = MixTrack::new(src);
    t.fx = fx;
    b.add_track(t);
    let mut blocked = vec![0.0f32; sr as usize * 2];
    let mut frame = 0;
    for chunk in blocked.chunks_mut(512 * 2) {
        let n = chunk.len() / 2;
        b.process_block(chunk, frame);
        frame += n;
    }
    assert_eq!(whole, blocked);
}

#[test]
fn ring_filler_and_drainer_without_device() {
    let (producer, consumer) = rtrb::RingBuffer::<f32>::new(2048);
    let mut counter = 0.0f32;
    let mut filler = RingFiller::new(producer, move |out: &mut [f32]| {
        for s in out.iter_mut() {
            *s = counter;
            counter += 1.0;
        }
    });
    let written = filler.fill_available();
    assert_eq!(written, 1024);
    assert_eq!(filler.fill_available(), 0); // ring full

    let mut drainer = RingDrainer::new(consumer);
    let mut out = vec![0.0f32; 16];
    drainer.drain_into(&mut out, 2);
    assert_eq!(&out[..4], &[0.0, 1.0, 2.0, 3.0]);
    assert_eq!(
        drainer
            .position_frames
            .load(std::sync::atomic::Ordering::Relaxed),
        8
    );

    // Drain past empty: silence + underruns counted.
    let mut big = vec![1.0f32; 4096];
    drainer.drain_into(&mut big, 2);
    assert!(
        drainer
            .underrun_frames
            .load(std::sync::atomic::Ordering::Relaxed)
            > 0
    );
    assert_eq!(big[4095], 0.0);
}

#[test]
fn track_insert_processes_block() {
    let mut mixer = BlockMixer::new(44_100);
    let mut t = const_track(0.25, 128);
    t.insert = Some(Box::new(|buf: &mut [f32]| {
        for s in buf.iter_mut() {
            *s *= 2.0;
        }
    }));
    mixer.add_track(t);
    let mut out = vec![0.0f32; 128 * 2];
    mixer.process_block(&mut out, 0);
    assert!(out.iter().all(|s| (*s - (0.5f32).tanh()).abs() < 1e-6));
}
