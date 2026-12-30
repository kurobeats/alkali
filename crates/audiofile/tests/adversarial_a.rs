//! Adversarial regression tests (worker A): corrupt/truncated/
//! renamed audio, zero/huge rates, encoder guards, analysis hangs.
use alkali_audiofile::analysis::*;
use alkali_audiofile::*;

fn tone(n: usize) -> Vec<f32> {
    (0..n).map(|i| (i as f32 * 0.01).sin() * 0.5).collect()
}

fn build_wav(fmt: u16, bits: u16, data: &[u8], ch: u16, sr: u32) -> Vec<u8> {
    let mut body = b"WAVEfmt ".to_vec();
    body.extend(16u32.to_le_bytes());
    body.extend(fmt.to_le_bytes());
    body.extend(ch.to_le_bytes());
    body.extend(sr.to_le_bytes());
    body.extend(sr.saturating_mul(2).to_le_bytes());
    body.extend(2u16.to_le_bytes());
    body.extend(bits.to_le_bytes());
    body.extend(b"data");
    body.extend((data.len() as u32).to_le_bytes());
    body.extend(data);
    let mut out = b"RIFF".to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    out
}

#[test]
fn read_wav_rejects_zero_rate_and_zero_channels() {
    assert!(read_wav(&build_wav(1, 16, &[0; 100], 2, 0)).is_err());
    assert!(read_wav(&build_wav(1, 16, &[0; 100], 0, 44_100)).is_err());
}

#[test]
fn read_wav_clamps_placeholder_and_truncated_data() {
    // Streaming/RF64-style 0xFFFFFFFF data size.
    let mut b = build_wav(1, 16, &[0; 100], 1, 44_100);
    let pos = b.windows(4).position(|w| w == b"data").unwrap();
    b[pos + 4..pos + 8].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    assert_eq!(read_wav(&b).unwrap().samples.len(), 50);
    // Genuinely truncated data is still an error (existing contract).
    let b = build_wav(1, 16, &[0; 100], 1, 44_100);
    assert_eq!(
        read_wav(&b[..b.len() - 40]).unwrap_err(),
        WavError::Truncated
    );
    // Truncated trailing junk chunk does not discard the file.
    let mut b = build_wav(1, 16, &[0; 100], 1, 44_100);
    b.extend(b"JUNK");
    b.extend(9999u32.to_le_bytes());
    b.extend([0u8; 4]);
    assert_eq!(read_wav(&b).unwrap().samples.len(), 50);
}

#[test]
fn rf64_output_reads_back() {
    let rf = write_rf64(&tone(1000), 44_100);
    let w = read_wav(&rf).expect("own RF64 output must be readable");
    assert_eq!(w.samples.len(), 1000);
    assert_eq!(w.channels, 2);
}

#[test]
fn corrupt_acid_tempo_is_sanitised() {
    for tempo in [f32::NAN, f32::INFINITY, -120.0] {
        let mut b = build_wav(1, 16, &[0; 100], 2, 44_100);
        // Insert acid chunk before data.
        let pos = b.windows(4).position(|w| w == b"data").unwrap();
        let mut acid = Vec::new();
        acid.extend(0u32.to_le_bytes());
        acid.extend(60i16.to_le_bytes());
        acid.extend([0u8; 6]);
        acid.extend(8u32.to_le_bytes());
        acid.extend(4u16.to_le_bytes());
        acid.extend(4u16.to_le_bytes());
        acid.extend(tempo.to_le_bytes());
        let mut chunk = b"acid".to_vec();
        chunk.extend((acid.len() as u32).to_le_bytes());
        chunk.extend(acid);
        b.splice(pos..pos, chunk);
        let meta = read_wav(&b).unwrap().loop_meta.unwrap().meta;
        assert_eq!(meta.tempo, 0.0, "tempo {tempo}");
    }
}

#[test]
fn writers_do_not_overflow_on_huge_rates() {
    let w = Wav {
        sample_rate: u32::MAX,
        channels: 2,
        samples: tone(10),
        loop_meta: None,
    };
    assert!(!write_wav(&w).is_empty());
    assert!(!write_wav24(&tone(10), u32::MAX, 2).is_empty());
    assert!(!write_wav_multichannel(&tone(10), 2, u32::MAX).is_empty());
    assert!(!write_rf64(&tone(10), u32::MAX).is_empty());
    // Zero channels: empty, consistently.
    assert!(write_wav(&Wav {
        channels: 0,
        ..w.clone()
    })
    .is_empty());
    assert!(write_wav_multichannel(&tone(4), 0, 44_100).is_empty());
}

#[test]
fn encoders_reject_zero_and_absurd_rates() {
    assert!(write_flac(&tone(8820), 0).is_err());
    assert!(write_flac(&tone(8820), u32::MAX).is_err());
    assert!(write_opus(&tone(882), 0).is_err());
    assert!(write_opus(&tone(882), 1).is_err());
    assert!(write_aiff(&tone(10), 0, 2).is_empty());
    // Odd sample counts drop the trailing partial frame.
    let flac = write_flac(&tone(8821), 44_100).unwrap();
    assert_eq!(
        decode_audio(&flac, Some("flac")).unwrap().samples.len(),
        8820
    );
    // AIFF header frame count matches the bytes written.
    let aiff = write_aiff(&tone(5), 44_100, 2);
    assert_eq!(decode_audio(&aiff, Some("aiff")).unwrap().samples.len(), 4);
}

#[test]
fn opus_corrupt_end_granule_does_not_panic() {
    let mut opus = write_opus(&tone(44_100), 44_100).unwrap();
    let pos = opus.windows(4).rposition(|w| w == b"OggS").unwrap();
    opus[pos + 6..pos + 14].copy_from_slice(&(u64::MAX - 1).to_le_bytes());
    assert!(decode_audio(&opus, Some("opus")).is_some());
    // Every truncation of a valid opus/flac/mp3/aiff: no panic.
    let flac = write_flac(&tone(44_100), 44_100).unwrap();
    let mp3 = write_mp3(&tone(44_100), 44_100, 128).unwrap();
    let aiff = write_aiff(&tone(44_100), 44_100, 2);
    for bytes in [&opus, &flac, &mp3, &aiff] {
        for len in (0..=bytes.len()).step_by(113) {
            let _ = decode_audio(&bytes[..len], None);
        }
        // Renamed: hint must not matter for content-sniffed formats.
        assert!(decode_audio(bytes, Some("json")).is_some());
    }
}

#[test]
fn analysis_bad_fft_sizes_and_channel_counts_do_not_hang_or_panic() {
    for f in [0usize, 1, 3, 1000] {
        assert!(spectrogram(&tone(4096), 2, f, 256).is_empty() || f == 1);
        let _ = noise_profile(&tone(4096), 2, f);
        let _ = spectrum(&tone(4096), 2, 44_100, f);
    }
    // Profile length 2 -> fft_size 2 -> hop 0 used to hang forever.
    assert_eq!(reduce_noise(&tone(4096), 2, &[0.1, 0.2], 12.0).len(), 4096);
    // Non-power-of-two profile.
    assert_eq!(
        reduce_noise(&tone(4096), 2, &vec![0.1; 1001], 12.0).len(),
        4096
    );
    // Absurd channel counts.
    let _ = true_peak_db(&tone(100), 10_000_000);
    let _ = spectral_attenuate(&tone(100), 1_000_000, 44_100, 100.0, 1000.0, -12.0);
    // Zero sample rate.
    assert!(find_silence(&tone(100), 2, 0, -60.0, 0.1).is_empty());
    assert!(detect_onsets(&tone(4096), 2, 0, 0.5).is_empty());
    assert_eq!(lufs_gated(&[f32::NAN; 1000], 2, 44_100), -70.0);
}

#[test]
fn generators_clamp_absurd_durations() {
    assert!(generate_silence(f64::INFINITY, 44_100).is_empty());
    assert!(generate_silence(-5.0, 44_100).is_empty());
    assert!(generate_tone(440.0, f64::NAN, 44_100, ToneShape::Sine).is_empty());
    assert!(generate_noise(1e9, 44_100, NoiseKind::White).len() <= 64_000_000);
}

#[test]
fn dither_zero_seed_is_not_dc() {
    let mut samples = vec![0.0f32; 1000];
    let mut seed = 0u64;
    dither_tpdf(&mut samples, &mut seed);
    assert!(samples.iter().any(|s| *s != samples[0]));
    assert_eq!(loudness_lufs_approx(&[f32::NAN; 10]), -70.0);
}
