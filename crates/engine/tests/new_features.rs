use std::sync::Arc;

use alkali_engine::conv::ConvState;
use alkali_engine::fx::FxParams;
use alkali_engine::streaming::{BlockMixer, ChainParams, MixTrack, PitchShiftState};
use alkali_engine::{
    list_input_devices, list_output_devices, AudioSettings, LiveInstrument, LiveSynth,
    RecordBuffer, Recorder, StreamingPlayer,
};

fn const_track(value: f32, frames: usize) -> MixTrack {
    MixTrack::new(Arc::from(vec![value; frames * 2].into_boxed_slice()))
}

fn impulse_track(at: usize, frames: usize) -> MixTrack {
    let mut src = vec![0.0f32; frames * 2];
    src[at * 2] = 0.8;
    src[at * 2 + 1] = 0.8;
    MixTrack::new(Arc::from(src.into_boxed_slice()))
}

fn peak_frame(out: &[f32]) -> usize {
    out.as_chunks::<2>()
        .0
        .iter()
        .enumerate()
        .max_by(|a, b| a.1[0].abs().partial_cmp(&b.1[0].abs()).unwrap())
        .map(|(i, _)| i)
        .unwrap_or(0)
}

#[test]
fn named_bus_send_gain_and_mute() {
    let mut mixer = BlockMixer::new(8_000);
    let bus = mixer.add_bus("verb", ChainParams::default(), 2.0);
    assert_eq!(mixer.buses[bus].name, "verb");
    let mut track = const_track(0.4, 1_024);
    track.bus_sends = vec![(bus, 0.5), (99, 1.0)]; // invalid index ignored
    mixer.add_track(track);
    let mut out = vec![0.0f32; 16];
    mixer.process_block(&mut out, 0);
    // Dry 0.4 + bus return (0.4 * send 0.5 * gain 2.0) = 0.8 pre-clip.
    assert!((out[0] - 0.8f32.tanh()).abs() < 1e-6, "{}", out[0]);

    mixer.buses[bus].mute = true;
    mixer.process_block(&mut out, 0);
    assert!((out[0] - 0.4f32.tanh()).abs() < 1e-6, "{}", out[0]);
}

#[test]
fn named_bus_has_its_own_fx() {
    let mut mixer = BlockMixer::new(8_000);
    let fx = ChainParams {
        fx: FxParams {
            delay_seconds: 0.01, // 80 frames at 8 kHz
            delay_mix: 0.8,
            delay_feedback: 0.0,
            ..FxParams::default()
        },
        ..ChainParams::default()
    };
    let bus = mixer.add_bus("echo", fx, 1.0);
    let mut track = impulse_track(0, 512);
    track.bus_sends = vec![(bus, 1.0)];
    mixer.add_track(track);
    let mut out = vec![0.0f32; 512 * 2];
    mixer.process_block(&mut out, 0);
    // Dry impulse is long gone by frame 80; the bus delay echo is not.
    let echo = out[80 * 2].abs();
    assert!(echo > 0.05, "bus echo {echo}");
}

#[test]
fn sidechain_ducks_target_when_source_loud() {
    let build = |sidechain: bool| {
        let mut mixer = BlockMixer::new(8_000);
        mixer.add_track(const_track(1.0, 8_000)); // source, index 0
        let mut target = const_track(0.5, 8_000);
        if sidechain {
            target.sidechain_from = Some(0);
            target.sidechain_amount = 1.0;
        }
        mixer.add_track(target);
        let mut out = vec![0.0f32; 512 * 2];
        for block in 0..8 {
            mixer.process_block(&mut out, block * 512);
        }
        out[0]
    };
    let unducked = build(false);
    let ducked = build(true);
    assert!((unducked - 1.5f32.tanh()).abs() < 1e-5, "{unducked}");
    // Target fully ducked: only the source remains.
    assert!((ducked - 1.0f32.tanh()).abs() < 0.01, "{ducked}");
    assert!(ducked < unducked - 0.05);
}

#[test]
fn sidechain_invalid_source_is_ignored() {
    let mut mixer = BlockMixer::new(8_000);
    let mut track = const_track(0.5, 1_024);
    track.sidechain_from = Some(42);
    track.sidechain_amount = 1.0;
    mixer.add_track(track);
    let mut out = vec![0.0f32; 16];
    mixer.process_block(&mut out, 0);
    assert!((out[0] - 0.5f32.tanh()).abs() < 1e-6);
}

#[test]
fn conv_state_block_matches_whole_and_mixer_tail() {
    let sr = 8_000;
    let input: Vec<f32> = (0..2_000)
        .flat_map(|i| {
            let v = if i == 0 {
                1.0
            } else {
                (i as f32 * 0.03).sin() * 0.2
            };
            [v, v]
        })
        .collect();
    let mut whole = input.clone();
    alkali_engine::conv::process(&mut whole, sr, 0.6, 0.2);
    let mut blocked = input;
    let mut state = ConvState::new(sr, 0.6, 0.2);
    for chunk in blocked.chunks_mut(128 * 2) {
        state.process(chunk);
    }
    assert_eq!(whole, blocked);

    // Through the mixer: impulse acquires a tail.
    let mut mixer = BlockMixer::new(sr);
    let mut track = impulse_track(0, 4_000);
    track.conv_mix = 0.6;
    track.conv_decay_seconds = 0.2;
    mixer.add_track(track);
    let mut out = vec![0.0f32; 4_000 * 2];
    mixer.process_block(&mut out, 0);
    let tail: f32 = out[500 * 2..].iter().map(|s| s.abs()).sum();
    assert!(tail > 0.0, "conv tail silent");
    assert!(out.iter().all(|s| s.is_finite()));
}

#[test]
fn metronome_clicks_at_beats() {
    let sr = 8_000;
    let mut mixer = BlockMixer::new(sr);
    mixer.metronome = true;
    mixer.bpm = 120.0; // beat every 4000 frames
    mixer.beats_per_bar = 4;
    let mut out = vec![0.0f32; 8_000 * 2];
    mixer.process_block(&mut out, 0);
    let window_max = |from: usize, to: usize| {
        out[from * 2..to * 2]
            .iter()
            .map(|s| s.abs())
            .fold(0.0f32, f32::max)
    };
    assert!(window_max(0, 200) > 0.1, "accent click missing");
    assert_eq!(window_max(1_000, 3_900), 0.0, "click leaked between beats");
    assert!(window_max(4_000, 4_200) > 0.05, "second beat click missing");

    // Split blocks: click lands at the start of the second block.
    let mut mixer = BlockMixer::new(sr);
    mixer.metronome = true;
    mixer.bpm = 120.0;
    let mut first = vec![0.0f32; 4_000 * 2];
    mixer.process_block(&mut first, 0);
    let mut second = vec![0.0f32; 4_000 * 2];
    mixer.process_block(&mut second, 4_000);
    let max = second[..400].iter().map(|s| s.abs()).fold(0.0f32, f32::max);
    assert!(max > 0.05, "split-block click {max}");
}

#[test]
fn punch_silences_outside_region() {
    let mut mixer = BlockMixer::new(8_000);
    mixer.add_track(const_track(0.5, 1_024));
    mixer.punch_region = Some((100, 200));
    let mut out = vec![0.0f32; 400 * 2];
    mixer.process_block(&mut out, 0);
    assert!(out[..100 * 2].iter().all(|s| *s == 0.0));
    assert!((out[150 * 2] - 0.5f32.tanh()).abs() < 1e-6);
    assert!(out[200 * 2..].iter().all(|s| *s == 0.0));
}

#[test]
fn tempo_marker_math() {
    let mut mixer = BlockMixer::new(8_000);
    mixer.project_bpm = 120.0; // 4000 frames per beat at project tempo
                               // No markers: plain project tempo.
    assert_eq!(mixer.frame_to_beat(4_000), 1.0);
    assert_eq!(mixer.beat_to_frame(2.0), 8_000.0);

    mixer.tempo_markers = vec![(4.0, 60.0)];
    assert_eq!(mixer.bpm_at_beat(0.0), 120.0);
    assert_eq!(mixer.bpm_at_beat(4.0), 60.0);
    assert_eq!(mixer.beat_to_frame(4.0), 16_000.0);
    assert_eq!(mixer.beat_to_frame(5.0), 24_000.0); // 8000 frames/beat now
    assert_eq!(mixer.frame_to_beat(20_000), 4.5);
    for beat in [0.0, 1.5, 4.0, 7.25, 100.0] {
        let frame = mixer.beat_to_frame(beat);
        let back = mixer.frame_to_beat(frame as usize);
        assert!(
            (back - beat).abs() < 0.001,
            "beat {beat} -> {frame} -> {back}"
        );
    }

    // Marker at beat 0, double tempo.
    mixer.tempo_markers = vec![(0.0, 240.0)];
    assert_eq!(mixer.frame_to_beat(2_000), 1.0);
    assert_eq!(mixer.beat_to_frame(1.0), 2_000.0);
}

#[test]
fn tempo_marker_source_advance() {
    // Source impulse at frame 4000 = beat 1 at project tempo 120.
    let build = |markers: Vec<(f64, f64)>| {
        let mut mixer = BlockMixer::new(8_000);
        mixer.project_bpm = 120.0;
        mixer.tempo_markers = markers;
        mixer.add_track(impulse_track(4_000, 16_000));
        let mut out = vec![0.0f32; 16_000 * 2];
        mixer.process_block(&mut out, 0);
        peak_frame(&out)
    };
    // No markers: exact old behaviour.
    assert_eq!(build(vec![]), 4_000);
    // Double tempo: beat 1 arrives after 2000 output frames; the
    // source is consumed at twice the rate (half the duration).
    let doubled = build(vec![(0.0, 240.0)]);
    assert!(
        (doubled as i64 - 2_000).abs() <= 1,
        "doubled peak {doubled}"
    );
    // Half tempo: beat 1 arrives after 8000 frames.
    let halved = build(vec![(0.0, 60.0)]);
    assert!((halved as i64 - 8_000).abs() <= 1, "halved peak {halved}");
}

#[test]
fn key_env_pitch_shifts_master() {
    let sr = 44_100u32;
    let frames = sr as usize;
    let src: Vec<f32> = (0..frames)
        .flat_map(|i| {
            let v = (std::f32::consts::TAU * 440.0 * i as f32 / sr as f32).sin() * 0.4;
            [v, v]
        })
        .collect();
    let crossings = |s: &[f32]| {
        s[s.len() / 2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|f| f[0])
            .collect::<Vec<_>>()
            .windows(2)
            .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
            .count()
    };
    let mut mixer = BlockMixer::new(sr);
    mixer.bpm = 120.0;
    mixer.project_bpm = 120.0;
    mixer.key_env = vec![(0.0, 12.0)];
    mixer.add_track(MixTrack::new(Arc::from(src.clone().into_boxed_slice())));
    let mut out = vec![0.0f32; frames * 2];
    for (block, chunk) in out.chunks_mut(512 * 2).enumerate() {
        mixer.process_block(chunk, block * 512);
    }
    assert!(out.iter().all(|s| s.is_finite()));
    let before = crossings(&src) as f32;
    let after = crossings(&out) as f32;
    assert!(after > before * 1.6, "crossings {before} -> {after}");
    assert!(after < before * 2.5, "crossings {before} -> {after}");

    // Direct shifter, octave down.
    let mut down = src.clone();
    let mut state = PitchShiftState::new(sr);
    state.set_semitones(-12.0);
    state.process(&mut down);
    let after = crossings(&down) as f32;
    assert!(after < before * 0.75, "down crossings {before} -> {after}");
    assert!(down.iter().all(|s| s.is_finite()));
}

#[test]
fn live_synth_through_trait_object() {
    let mut synth: Box<dyn LiveInstrument> = Box::new(LiveSynth::new(44_100));
    synth.note_on(69, 110);
    let mut out = vec![0.25f32; 8_192]; // adds into existing content
    synth.process_block(&mut out);
    assert!(out.iter().all(|s| s.is_finite()));
    assert!(out.iter().any(|s| (s - 0.25).abs() > 0.01));
    synth.pitch_bend(-8192);
    synth.control_change(1, 64);
    synth.note_off(69);
    let mut tail = vec![0.0f32; 44_100 * 2];
    synth.process_block(&mut tail);
    let late = tail[tail.len() - 4_096..]
        .iter()
        .map(|s| s.abs())
        .fold(0.0f32, f32::max);
    assert!(late < 0.001, "release tail peak {late}");
}

#[test]
fn record_buffer_punch_overdub_latency_combined() {
    let mut buf = RecordBuffer::new(vec![1.0; 40]);
    buf.punch = Some((5, 10));
    buf.overdub = true;
    buf.latency_frames = 2;
    // Captured at frame 7..17, shifted to 5..15, punch keeps 5..10.
    let written = buf.write_block(7, &[0.5; 20]);
    assert_eq!(written, 5);
    assert_eq!(&buf.existing[0..10], &[1.0; 10]);
    assert_eq!(&buf.existing[10..20], &[1.5; 10]);
    assert_eq!(&buf.existing[20..], &[1.0; 20]);
    let take = buf.finish_take().unwrap();
    assert_eq!(take.start_frame, 5);
    assert_eq!(take.frames(), 5);
    // Take holds the dry input, not the overdubbed result.
    assert!(take.samples.iter().all(|s| *s == 0.5));
}

#[test]
fn devices_and_settings_are_graceful() {
    let settings = AudioSettings::default();
    assert_eq!(settings.output_device, None);
    assert_eq!(settings.input_device, None);
    assert_eq!(settings.sample_rate, None);
    assert_eq!(settings.buffer_frames, None);
    // Must not panic headless; contents depend on the machine.
    let _ = list_output_devices();
    let _ = list_input_devices();

    // Bogus device/rate/buffer fall back gracefully: either a working
    // player on defaults or a descriptive error, never a panic.
    let bogus = AudioSettings {
        output_device: Some("no such device xyz".to_string()),
        input_device: Some("no such device xyz".to_string()),
        sample_rate: Some(12_345),
        buffer_frames: Some(999_999),
    };
    match StreamingPlayer::start_with_settings(&bogus, 8192, |_rate| {
        |out: &mut [f32]| out.fill(0.0)
    }) {
        Ok(mut player) => player.stop(),
        Err(message) => assert!(!message.is_empty()),
    }
    let mut recorder = Recorder::new(bogus);
    recorder.set_armed(true);
    match recorder.start() {
        Ok(()) => recorder.stop(),
        Err(message) => assert!(!message.is_empty()),
    }
}
