use alkali_audiofile::{read_wav, write_wav, LoopChunk, Wav, WavError};
use alkali_core::{LoopMeta, TrackType};

const QUANT_TOL: f32 = 1.5 / 32768.0;

fn le16(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap())
}

fn le32(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
}

fn find(bytes: &[u8], needle: &[u8]) -> usize {
    bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("missing {:?}", String::from_utf8_lossy(needle)))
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
    assert_eq!(p.len(), 16);
    p
}

fn fmt_extensible(subformat: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8> {
    let mut p = fmt_pcm(0xFFFE, channels, rate, bits);
    p.extend_from_slice(&22u16.to_le_bytes()); // cbSize
    p.extend_from_slice(&bits.to_le_bytes()); // valid bits per sample
    p.extend_from_slice(&0u32.to_le_bytes()); // channel mask
    p.extend_from_slice(&subformat.to_le_bytes());
    p.extend_from_slice(&[
        0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xaa, 0x00, 0x38, 0x9b, 0x71,
    ]);
    assert_eq!(p.len(), 40);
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

fn pcm16_le(values: &[i16]) -> Vec<u8> {
    let mut out = Vec::with_capacity(values.len() * 2);
    for v in values {
        out.extend_from_slice(&v.to_le_bytes());
    }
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
    assert_eq!(b.len(), 24);
    b
}

fn wav_with_acid(acid: Vec<u8>) -> Vec<u8> {
    wav_bytes(&[
        (b"fmt ", fmt_pcm(1, 1, 48000, 16)),
        (b"acid", acid),
        (b"data", pcm16_le(&[0, 0])),
    ])
}

fn loop_meta(track_type: TrackType, root_note: Option<u8>, beats: f64, tempo: f64) -> LoopMeta {
    LoopMeta {
        track_type,
        root_note,
        beats,
        meter_num: 4,
        meter_den: 4,
        tempo,
    }
}

#[test]
fn write_wav_roundtrips_mono_and_stereo_with_pcm16_tolerance() {
    let mono = Wav {
        sample_rate: 22_050,
        channels: 1,
        samples: vec![-1.0, -0.5, 0.0, 0.25, 0.5, 1.0],
        loop_meta: None,
    };
    let bytes = write_wav(&mono);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(le32(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(le32(&bytes, 16), 16);
    assert_eq!(le16(&bytes, 20), 1);
    assert_eq!(le16(&bytes, 22), 1);
    assert_eq!(le32(&bytes, 24), 22_050);
    assert_eq!(le16(&bytes, 34), 16);
    let data = find(&bytes, b"data");
    assert_eq!(le32(&bytes, data + 4) as usize, mono.samples.len() * 2);
    assert_eq!(bytes.len(), data + 8 + mono.samples.len() * 2);

    let back = read_wav(&bytes).unwrap();
    assert_eq!((back.sample_rate, back.channels), (22_050, 1));
    assert_eq!(back.frames(), mono.samples.len());
    assert!(back.loop_meta.is_none());
    for (expected, actual) in mono.samples.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= QUANT_TOL,
            "{expected} vs {actual}"
        );
    }

    let stereo = Wav {
        sample_rate: 48_000,
        channels: 2,
        samples: vec![0.1, -0.2, 0.3, -0.4, 0.5, -0.6],
        loop_meta: None,
    };
    let bytes = write_wav(&stereo);
    let back = read_wav(&bytes).unwrap();
    assert_eq!((back.sample_rate, back.channels), (48_000, 2));
    assert_eq!(back.frames(), 3);
    assert_eq!(back.samples.len(), stereo.samples.len());
    for (expected, actual) in stereo.samples.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= QUANT_TOL,
            "{expected} vs {actual}"
        );
    }
}

#[test]
fn loop_metadata_present_has_acid_before_data_and_absent_omits_it() {
    let meta = LoopMeta {
        track_type: TrackType::Loop,
        root_note: Some(60),
        beats: 4.0,
        meter_num: 3,
        meter_den: 4,
        tempo: 100.0,
    };
    let mut wav = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples: vec![0.25, -0.25, 0.5, -0.5],
        loop_meta: Some(LoopChunk::new(meta)),
    };
    let bytes = write_wav(&wav);
    let acid = find(&bytes, b"acid");
    let data = find(&bytes, b"data");
    assert!(acid < data, "acid at {acid}, data at {data}");
    assert_eq!(le32(&bytes, acid + 4), 24);
    let back = read_wav(&bytes).unwrap();
    assert_eq!(back.loop_meta, wav.loop_meta);

    wav.loop_meta = None;
    let bytes = write_wav(&wav);
    assert!(!bytes.windows(4).any(|w| w == b"acid"));
    assert!(read_wav(&bytes).unwrap().loop_meta.is_none());
}

#[test]
fn empty_sample_roundtrip_and_time_helpers_handle_zero_channels_and_rate() {
    let empty = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples: vec![],
        loop_meta: None,
    };
    let bytes = write_wav(&empty);
    let data = find(&bytes, b"data");
    assert_eq!(le32(&bytes, data + 4), 0);
    let back = read_wav(&bytes).unwrap();
    assert!(back.samples.is_empty());
    assert_eq!(back.frames(), 0);
    assert_eq!(back.duration_seconds(), 0.0);

    let no_channels = Wav {
        sample_rate: 44_100,
        channels: 0,
        samples: vec![1.0, 2.0],
        loop_meta: None,
    };
    assert_eq!(no_channels.frames(), 0);
    assert_eq!(no_channels.duration_seconds(), 0.0);

    let no_rate = Wav {
        sample_rate: 0,
        channels: 2,
        samples: vec![0.0; 4],
        loop_meta: None,
    };
    assert_eq!(no_rate.frames(), 2);
    assert_eq!(no_rate.duration_seconds(), 0.0);

    let normal = Wav {
        sample_rate: 44_100,
        channels: 2,
        samples: vec![0.0; 44_100],
        loop_meta: None,
    };
    assert_eq!(normal.frames(), 22_050);
    assert!((normal.duration_seconds() - 0.5).abs() < 1e-12);
}

#[test]
fn decodes_pcm16_pcm24_and_float32_samples() {
    let pcm16 = wav_bytes(&[
        (b"fmt ", fmt_pcm(1, 1, 48_000, 16)),
        (b"data", pcm16_le(&[-32768, 32767, 0, 16384])),
    ]);
    let w = read_wav(&pcm16).unwrap();
    assert_eq!(w.samples.len(), 4);
    assert_eq!(w.samples[0], -1.0);
    assert!((w.samples[1] - 32_767.0 / 32_768.0).abs() < 1e-7);
    assert_eq!(w.samples[2], 0.0);
    assert_eq!(w.samples[3], 0.5);

    let mut data24 = Vec::new();
    for v in [0i32, 0x40_0000, -0x40_0000, 0x7f_ffff, -0x80_0000] {
        let b = v.to_le_bytes();
        data24.extend_from_slice(&b[0..3]);
    }
    let pcm24 = wav_bytes(&[(b"fmt ", fmt_pcm(1, 1, 48_000, 24)), (b"data", data24)]);
    let w = read_wav(&pcm24).unwrap();
    let expected24 = [0.0, 0.5, -0.5, 8_388_607.0 / 8_388_608.0, -1.0];
    assert_eq!(w.samples.len(), expected24.len());
    for (actual, expected) in w.samples.iter().zip(expected24) {
        assert!((actual - expected).abs() < 1e-6, "{actual} vs {expected}");
    }

    let floats = [-1.0f32, -0.25, 0.0, 0.75, 1.0];
    let mut dataf = Vec::new();
    for f in floats {
        dataf.extend_from_slice(&f.to_le_bytes());
    }
    let float = wav_bytes(&[(b"fmt ", fmt_pcm(3, 1, 48_000, 32)), (b"data", dataf)]);
    let w = read_wav(&float).unwrap();
    assert_eq!(w.samples, floats);
}

#[test]
fn decodes_wave_format_extensible_pcm16_and_float32() {
    let ext16 = wav_bytes(&[
        (b"fmt ", fmt_extensible(1, 2, 44_100, 16)),
        (b"data", pcm16_le(&[0, 16384, -16384, 32767])),
    ]);
    let w = read_wav(&ext16).unwrap();
    assert_eq!((w.sample_rate, w.channels), (44_100, 2));
    assert_eq!(w.frames(), 2);
    assert_eq!(w.samples[0], 0.0);
    assert_eq!(w.samples[1], 0.5);
    assert_eq!(w.samples[2], -0.5);
    assert!((w.samples[3] - 32_767.0 / 32_768.0).abs() < 1e-7);

    let mut float_data = Vec::new();
    for f in [-0.5f32, 0.125] {
        float_data.extend_from_slice(&f.to_le_bytes());
    }
    let extf = wav_bytes(&[
        (b"fmt ", fmt_extensible(3, 1, 48_000, 32)),
        (b"data", float_data),
    ]);
    let w = read_wav(&extf).unwrap();
    assert_eq!((w.sample_rate, w.channels), (48_000, 1));
    assert_eq!(w.samples, vec![-0.5, 0.125]);

    let mut short_ext = fmt_extensible(1, 1, 48_000, 16);
    short_ext.truncate(24);
    let malformed = wav_bytes(&[(b"fmt ", short_ext), (b"data", pcm16_le(&[0]))]);
    assert_eq!(
        read_wav(&malformed).unwrap_err(),
        WavError::UnsupportedFormat {
            format: 0xFFFE,
            bits: 16
        }
    );
}

#[test]
fn skips_unknown_chunks_including_odd_size_padding_and_embedded_ids() {
    let bytes = wav_bytes(&[
        (b"fmt ", fmt_pcm(1, 1, 48_000, 16)),
        (b"JUNK", vec![1, 2, 3]),
        (b"LIST", b"data".to_vec()),
        (b"JUNK", vec![0xAA]),
        (b"data", pcm16_le(&[16384, -16384])),
        (b"JUNK", vec![7]),
    ]);
    let w = read_wav(&bytes).unwrap();
    assert_eq!(w.samples, vec![0.5, -0.5]);
    assert!(w.loop_meta.is_none());
}

#[test]
fn short_or_malformed_acid_chunk_leaves_loop_meta_none() {
    for len in [0usize, 4, 12, 23] {
        let bytes = wav_with_acid(vec![0u8; len]);
        let w = read_wav(&bytes).unwrap();
        assert!(w.loop_meta.is_none(), "len {len} produced loop metadata");
        assert_eq!(w.frames(), 2);
    }
}

#[test]
fn read_wav_rejects_short_garbage_and_non_riff_or_wave_inputs() {
    for garbage in [
        &b""[..],
        b"RIFF",
        b"RIFF\x24\x00\x00\x00WAV",
        b"not a wav file at all",
        b"RIFX\x00\x00\x00\x00WAVE",
        b"RIFF\x00\x00\x00\x00AVI ",
    ] {
        assert_eq!(
            read_wav(garbage).unwrap_err(),
            WavError::NotRiffWave,
            "{:?}",
            String::from_utf8_lossy(garbage)
        );
    }
}

#[test]
fn read_wav_reports_missing_and_truncated_chunks() {
    assert_eq!(
        read_wav(&wav_bytes(&[(b"data", pcm16_le(&[0]))])).unwrap_err(),
        WavError::MissingFmt
    );
    assert_eq!(
        read_wav(&wav_bytes(&[(b"fmt ", fmt_pcm(1, 1, 48_000, 16))])).unwrap_err(),
        WavError::MissingData
    );

    let mut truncated_data = wav_bytes(&[
        (b"fmt ", fmt_pcm(1, 1, 48_000, 16)),
        (b"data", pcm16_le(&[0, 1])),
    ]);
    truncated_data.pop();
    assert_eq!(read_wav(&truncated_data).unwrap_err(), WavError::Truncated);

    let mut declared = wav_bytes(&[
        (b"fmt ", fmt_pcm(1, 1, 48_000, 16)),
        (b"data", pcm16_le(&[0])),
    ]);
    let data = find(&declared, b"data");
    declared[data + 4..data + 8].copy_from_slice(&4u32.to_le_bytes());
    assert_eq!(read_wav(&declared).unwrap_err(), WavError::Truncated);

    let mut short_fmt = fmt_pcm(1, 1, 48_000, 16);
    short_fmt.truncate(12);
    let bytes = wav_bytes(&[(b"fmt ", short_fmt), (b"data", pcm16_le(&[0]))]);
    assert_eq!(read_wav(&bytes).unwrap_err(), WavError::Truncated);
}

#[test]
fn read_wav_rejects_unsupported_format_bits_and_zero_channels() {
    let with =
        |fmt_payload: Vec<u8>| wav_bytes(&[(b"fmt ", fmt_payload), (b"data", pcm16_le(&[0]))]);
    assert_eq!(
        read_wav(&with(fmt_pcm(1, 1, 48_000, 8))).unwrap_err(),
        WavError::UnsupportedFormat { format: 1, bits: 8 }
    );
    assert_eq!(
        read_wav(&with(fmt_pcm(1, 1, 48_000, 32))).unwrap_err(),
        WavError::UnsupportedFormat {
            format: 1,
            bits: 32
        }
    );
    assert_eq!(
        read_wav(&with(fmt_pcm(2, 1, 48_000, 16))).unwrap_err(),
        WavError::UnsupportedFormat {
            format: 2,
            bits: 16
        }
    );
    assert_eq!(
        read_wav(&with(fmt_pcm(3, 1, 48_000, 16))).unwrap_err(),
        WavError::UnsupportedFormat {
            format: 3,
            bits: 16
        }
    );
    assert_eq!(
        read_wav(&with(fmt_pcm(1, 0, 48_000, 16))).unwrap_err(),
        WavError::UnsupportedFormat {
            format: 1,
            bits: 16
        }
    );
}

#[test]
fn wav_error_display_matches_variants() {
    assert_eq!(WavError::NotRiffWave.to_string(), "not a RIFF/WAVE file");
    assert_eq!(WavError::MissingFmt.to_string(), "missing fmt chunk");
    assert_eq!(WavError::MissingData.to_string(), "missing data chunk");
    assert_eq!(
        WavError::UnsupportedFormat {
            format: 3,
            bits: 32
        }
        .to_string(),
        "unsupported WAV format 3 at 32 bits"
    );
    assert_eq!(WavError::Truncated.to_string(), "file is truncated");
    let boxed: Box<dyn std::error::Error> = Box::new(WavError::Truncated);
    assert_eq!(boxed.to_string(), "file is truncated");
}

#[test]
fn loop_chunk_new_sets_one_shot_and_root_flags_with_default_reserved() {
    let cases = [
        (TrackType::Loop, None, 0u32),
        (TrackType::Loop, Some(60), 0x02),
        (TrackType::OneShot, None, 0x01),
        (TrackType::OneShot, Some(60), 0x03),
        (TrackType::BeatMapped, None, 0),
        (TrackType::BeatMapped, Some(36), 0x02),
    ];
    for (track_type, root, expected_flags) in cases {
        let chunk = LoopChunk::new(loop_meta(track_type, root, 8.0, 120.0));
        assert_eq!(chunk.type_flags, expected_flags, "{track_type:?} {root:?}");
        assert_eq!(chunk.reserved, [0x00, 0x80, 0, 0, 0, 0]);
        assert_eq!(chunk.meta.track_type, track_type);
        assert_eq!(chunk.meta.root_note, root);
    }
}

#[test]
fn loop_chunk_roundtrips_reserved_bytes_unknown_flags_and_meter_order() {
    let chunk = LoopChunk {
        meta: LoopMeta {
            track_type: TrackType::Loop,
            root_note: Some(42),
            beats: 12.0,
            meter_num: 7,
            meter_den: 8,
            tempo: 120.25,
        },
        type_flags: 0xA5A5_0006,
        reserved: [0xDE, 0xAD, 0xBE, 0xEF, 0x01, 0x02],
    };
    let wav = Wav {
        sample_rate: 48_000,
        channels: 1,
        samples: vec![0.0, 0.5, -0.5],
        loop_meta: Some(chunk),
    };
    let back = read_wav(&write_wav(&wav)).unwrap().loop_meta.unwrap();
    assert_eq!(back, chunk);
    assert_eq!(back.meta.meter_num, 7);
    assert_eq!(back.meta.meter_den, 8);

    let one_shot = LoopChunk {
        meta: LoopMeta {
            track_type: TrackType::OneShot,
            root_note: None,
            beats: 1.0,
            meter_num: 4,
            meter_den: 4,
            tempo: 90.0,
        },
        type_flags: 0x0000_0011,
        reserved: [9, 8, 7, 6, 5, 4],
    };
    let wav = Wav {
        sample_rate: 44_100,
        channels: 1,
        samples: vec![0.0],
        loop_meta: Some(one_shot),
    };
    let back = read_wav(&write_wav(&wav)).unwrap().loop_meta.unwrap();
    assert_eq!(back, one_shot);
}

#[test]
fn loop_chunk_clamps_meter_and_ignores_out_of_range_or_unflagged_roots() {
    let bytes = wav_with_acid(acid_bytes(0x02, 128, [0; 6], 3, 300, 400, 90.5));
    let meta = read_wav(&bytes).unwrap().loop_meta.unwrap();
    assert_eq!(meta.meta.root_note, None);
    assert_eq!(meta.meta.meter_den, 255);
    assert_eq!(meta.meta.meter_num, 255);
    assert_eq!(meta.meta.beats, 3.0);
    assert_eq!(meta.type_flags, 0x02);
    assert!((meta.meta.tempo - 90.5).abs() < 1e-4);

    let negative_root = wav_with_acid(acid_bytes(0x02, -1, [0; 6], 0, 4, 4, 0.0));
    assert_eq!(
        read_wav(&negative_root)
            .unwrap()
            .loop_meta
            .unwrap()
            .meta
            .root_note,
        None
    );

    let max_root = wav_with_acid(acid_bytes(0x02, 127, [0; 6], 0, 4, 4, 0.0));
    assert_eq!(
        read_wav(&max_root)
            .unwrap()
            .loop_meta
            .unwrap()
            .meta
            .root_note,
        Some(127)
    );

    let unflagged_root = wav_with_acid(acid_bytes(0x0000_0014, 60, [0; 6], 0, 4, 4, 0.0));
    let parsed = read_wav(&unflagged_root).unwrap().loop_meta.unwrap();
    assert_eq!(parsed.meta.root_note, None);
    assert_eq!(parsed.type_flags, 0x0000_0014);
}

#[test]
fn loop_chunk_rounds_beats_and_clamps_negative_to_zero() {
    for (beats, expected) in [(8.4, 8.0), (8.5, 9.0), (8.6, 9.0), (0.0, 0.0), (-2.0, 0.0)] {
        let wav = Wav {
            sample_rate: 44_100,
            channels: 1,
            samples: vec![0.0, 0.0],
            loop_meta: Some(LoopChunk::new(loop_meta(
                TrackType::Loop,
                None,
                beats,
                120.0,
            ))),
        };
        let back = read_wav(&write_wav(&wav)).unwrap().loop_meta.unwrap();
        assert_eq!(back.meta.beats, expected, "input beats {beats}");
    }
}

#[test]
fn loop_chunk_tempo_roundtrips_within_f32_tolerance() {
    let wav = Wav {
        sample_rate: 44_100,
        channels: 1,
        samples: vec![0.0],
        loop_meta: Some(LoopChunk::new(loop_meta(TrackType::Loop, None, 4.0, 126.3))),
    };
    let back = read_wav(&write_wav(&wav)).unwrap().loop_meta.unwrap();
    assert!(
        (back.meta.tempo - 126.3).abs() < 1e-3,
        "tempo {} not close to 126.3",
        back.meta.tempo
    );
}
