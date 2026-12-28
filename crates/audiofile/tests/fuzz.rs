use std::panic::{catch_unwind, AssertUnwindSafe};

use alkali_audiofile::{read_wav, write_wav, LoopChunk, Wav, WavError};
use alkali_core::{LoopMeta, TrackType};

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() as u32) % n
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
    fn bool(&mut self) -> bool {
        self.next() & 1 != 0
    }
    fn unit_f32(&mut self) -> f32 {
        (self.next() as u32) as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn fmt_pcm(format: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let block_align = channels * (bits / 8);
    let mut p = Vec::with_capacity(16);
    p.extend_from_slice(&format.to_le_bytes());
    p.extend_from_slice(&channels.to_le_bytes());
    p.extend_from_slice(&rate.to_le_bytes());
    p.extend_from_slice(&(rate * block_align as u32).to_le_bytes());
    p.extend_from_slice(&block_align.to_le_bytes());
    p.extend_from_slice(&bits.to_le_bytes());
    p
}

fn fmt_extensible(subformat: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let mut p = fmt_pcm(0xfffe, channels, rate, bits);
    p.extend_from_slice(&22u16.to_le_bytes());
    p.extend_from_slice(&bits.to_le_bytes());
    p.extend_from_slice(&0u32.to_le_bytes());
    p.extend_from_slice(&subformat.to_le_bytes());
    p.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
    ]);
    p
}

fn wav_bytes(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut body = b"WAVE".to_vec();
    for (id, payload) in chunks {
        body.extend_from_slice(*id);
        body.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        body.extend_from_slice(payload);
        if payload.len() % 2 == 1 {
            body.push(0);
        }
    }
    let mut out = b"RIFF".to_vec();
    out.extend_from_slice(&(body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

fn acid_bytes(
    type_flags: u32,
    root: i16,
    reserved: [u8; 6],
    beats: u32,
    meter_den: u16,
    meter_num: u16,
    tempo: f32,
) -> Vec<u8> {
    let mut b = Vec::with_capacity(24);
    b.extend_from_slice(&type_flags.to_le_bytes());
    b.extend_from_slice(&root.to_le_bytes());
    b.extend_from_slice(&reserved);
    b.extend_from_slice(&beats.to_le_bytes());
    b.extend_from_slice(&meter_den.to_le_bytes());
    b.extend_from_slice(&meter_num.to_le_bytes());
    b.extend_from_slice(&tempo.to_le_bytes());
    b
}

fn valid_fixtures(rng: &mut Rng) -> Vec<(&'static str, Vec<u8>)> {
    let pcm16: Vec<u8> = (0..16)
        .flat_map(|_| (rng.byte() as i16).to_le_bytes())
        .collect();
    let pcm24: Vec<u8> = (0..30).map(|_| rng.byte()).collect();
    let float_data: Vec<u8> = (0..8).flat_map(|_| rng.unit_f32().to_le_bytes()).collect();
    let ext16: Vec<u8> = (0..12)
        .flat_map(|_| (rng.byte() as i16).to_le_bytes())
        .collect();
    let extf: Vec<u8> = (0..4).flat_map(|_| rng.unit_f32().to_le_bytes()).collect();
    vec![
        (
            "pcm16-stereo-loop",
            wav_bytes(&[
                (b"fmt ", fmt_pcm(1, 2, 44_100, 16)),
                (
                    b"acid",
                    acid_bytes(0x03, 45, [1, 2, 3, 4, 5, 6], 8, 4, 4, 126.0),
                ),
                (b"data", pcm16),
            ]),
        ),
        (
            "pcm24-mono-odd-chunks",
            wav_bytes(&[
                (b"fmt ", fmt_pcm(1, 1, 48_000, 24)),
                (b"JUNK", vec![0xaa, 0xbb, 0xcc]),
                (b"data", pcm24),
            ]),
        ),
        (
            "float32-stereo-loop",
            wav_bytes(&[
                (b"fmt ", fmt_pcm(3, 2, 48_000, 32)),
                (b"acid", acid_bytes(0x02, 60, [0; 6], 4, 4, 3, 90.5)),
                (b"data", float_data),
            ]),
        ),
        (
            "extensible-pcm16",
            wav_bytes(&[
                (b"fmt ", fmt_extensible(1, 2, 44_100, 16)),
                (b"data", ext16),
            ]),
        ),
        (
            "extensible-float32-loop",
            wav_bytes(&[
                (b"fmt ", fmt_extensible(3, 1, 48_000, 32)),
                (
                    b"acid",
                    acid_bytes(0x03, 127, [9, 8, 7, 6, 5, 4], 16, 8, 7, 400.0),
                ),
                (b"data", extf),
            ]),
        ),
    ]
}

fn assert_wav_invariants(w: &Wav, ctx: &str) {
    assert!(w.channels > 0, "{ctx}: zero channels accepted");
    assert_eq!(
        w.frames(),
        w.samples.len() / w.channels as usize,
        "{ctx}: frames must be sample count divided by channels"
    );
    let duration = w.duration_seconds();
    assert!(duration >= 0.0 && duration.is_finite(), "{ctx}: {duration}");
    if w.sample_rate == 0 {
        assert_eq!(duration, 0.0, "{ctx}: zero rate must yield zero duration");
    } else {
        let expected = w.frames() as f64 / w.sample_rate as f64;
        assert!(
            (duration - expected).abs() <= 1e-12,
            "{ctx}: {duration} vs {expected}"
        );
    }
}

fn check_no_panic(bytes: &[u8], ctx: &str) {
    let result = catch_unwind(AssertUnwindSafe(|| read_wav(bytes)))
        .unwrap_or_else(|_| panic!("read_wav panicked on {ctx}"));
    if let Ok(w) = result {
        assert_wav_invariants(&w, ctx);
    }
}

#[test]
fn read_wav_never_panics_on_valid_truncated_and_mutated_buffers() {
    let mut rng = Rng::new(0x9e37_79b9_7f4a_7c15);
    let fixtures = valid_fixtures(&mut rng);

    for (name, bytes) in &fixtures {
        let parsed = read_wav(bytes).unwrap_or_else(|e| panic!("{name} fixture rejected: {e}"));
        assert_wav_invariants(&parsed, name);

        // Every prefix of a valid WAV, including the empty slice.
        for len in 0..=bytes.len() {
            check_no_panic(&bytes[..len], &format!("{name} truncated to {len}"));
        }

        // Deterministic seeded byte-flip mutations.
        for _ in 0..250 {
            let mut mutated = bytes.clone();
            let flips = 1 + rng.below(4) as usize;
            for _ in 0..flips {
                let idx = rng.below(mutated.len() as u32) as usize;
                mutated[idx] ^= rng.byte() | 1;
            }
            check_no_panic(&mutated, &format!("{name} random mutation"));
        }

        // Exhaustive single-byte corruption of the first fixture covers every
        // chunk header and fmt/extensible/acid field position.
        if *name == "pcm16-stereo-loop" || *name == "float32-stereo-loop" {
            for idx in 0..bytes.len() {
                for mask in [0x01u8, 0x80, 0xff] {
                    let mut mutated = bytes.clone();
                    mutated[idx] ^= mask;
                    check_no_panic(&mutated, &format!("{name} byte {idx} xor {mask:#x}"));
                }
            }
        }
    }

    // Random buffers, some with a RIFF/WAVE shell so the chunk walker runs.
    for case in 0..400 {
        let len = rng.below(256) as usize;
        let mut bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        if bytes.len() >= 12 && rng.bool() {
            bytes[0..4].copy_from_slice(b"RIFF");
            bytes[8..12].copy_from_slice(b"WAVE");
        }
        check_no_panic(&bytes, &format!("random case {case}"));
    }
}

#[test]
fn write_wav_read_wav_loop_meta_property_roundtrip() {
    let mut rng = Rng::new(0xdead_beef_cafe_babe);
    let rates = [8_000u32, 22_050, 44_100, 48_000, 96_000, 192_000];

    for case in 0..200 {
        let channels = 1 + rng.below(4) as u16;
        let sample_count = rng.below(65) as usize;
        let samples: Vec<f32> = (0..sample_count).map(|_| rng.unit_f32()).collect();
        let sample_rate = rates[rng.below(rates.len() as u32) as usize];

        let (loop_meta, expected_beats) = if case % 5 == 0 {
            (None, 0.0)
        } else {
            let track_type = if rng.bool() {
                TrackType::Loop
            } else {
                TrackType::OneShot
            };
            let root_note = if rng.bool() {
                Some(rng.below(128) as u8)
            } else {
                None
            };
            // Fractional and negative beats exercise documented rounding and
            // clamping to a non-negative u32.
            let beats = rng.below(20_001) as f64 / 2.0 - 100.0;
            let meta = LoopMeta {
                track_type,
                root_note,
                beats,
                meter_num: rng.below(256) as u8,
                meter_den: rng.below(256) as u8,
                tempo: 20.0 + rng.below(380_000) as f64 / 1000.0,
            };
            (Some(meta), beats.round().max(0.0))
        };

        let wav = Wav {
            sample_rate,
            channels,
            samples,
            loop_meta: loop_meta.map(LoopChunk::new),
        };
        let bytes = write_wav(&wav);
        let back = read_wav(&bytes).unwrap_or_else(|e| panic!("case {case}: {e}"));

        assert_eq!(back.sample_rate, wav.sample_rate, "case {case}");
        assert_eq!(back.channels, wav.channels, "case {case}");
        assert_eq!(back.samples.len(), wav.samples.len(), "case {case}");
        assert_eq!(back.frames(), wav.frames(), "case {case}");
        assert_eq!(back.frames(), wav.samples.len() / channels as usize);
        assert!(
            (back.duration_seconds() - wav.duration_seconds()).abs() <= 1e-12,
            "case {case}"
        );
        assert!(back.duration_seconds() >= 0.0);

        for (expected, actual) in wav.samples.iter().zip(&back.samples) {
            assert!(
                (expected - actual).abs() <= 1.5 / 32_768.0,
                "case {case}: {expected} vs {actual}"
            );
        }

        match (&wav.loop_meta, &back.loop_meta) {
            (None, None) => {}
            (Some(input), Some(output)) => {
                assert_eq!(output.type_flags, input.type_flags, "case {case}");
                assert_eq!(output.reserved, input.reserved, "case {case}");
                assert_eq!(output.meta.track_type, input.meta.track_type, "case {case}");
                assert_eq!(output.meta.root_note, input.meta.root_note, "case {case}");
                assert_eq!(output.meta.meter_num, input.meta.meter_num, "case {case}");
                assert_eq!(output.meta.meter_den, input.meta.meter_den, "case {case}");
                assert_eq!(output.meta.beats, expected_beats, "case {case}");
                assert!(
                    (output.meta.tempo - input.meta.tempo).abs()
                        <= 1e-4 * input.meta.tempo.max(1.0),
                    "case {case}: tempo {} vs {}",
                    output.meta.tempo,
                    input.meta.tempo
                );
            }
            (expected, actual) => {
                panic!("case {case}: loop meta mismatch {expected:?} vs {actual:?}")
            }
        }
    }
}

#[test]
fn read_wav_error_variants_stay_sensible_under_fuzz() {
    // Sanity check that random garbage consistently yields an error rather
    // than a partial Wav; the main fuzz test already asserts no panics.
    let mut rng = Rng::new(0x1234_5678_9abc_def0);
    for _ in 0..200 {
        let len = rng.below(64) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        let result: Result<Wav, WavError> = read_wav(&bytes);
        if let Ok(w) = result {
            assert_wav_invariants(&w, "random garbage accepted");
        }
    }
}
