use alkali_audiofile::analysis::*;

const SR: u32 = 44_100;

fn rms(s: &[f32]) -> f32 {
    (s.iter().map(|x| x * x).sum::<f32>() / s.len().max(1) as f32).sqrt()
}

#[test]
fn fft_roundtrip_and_known_bin() {
    let n = 256;
    let mut re: Vec<f32> = (0..n)
        .map(|i| (2.0 * std::f32::consts::PI * 8.0 * i as f32 / n as f32).sin())
        .collect();
    let orig = re.clone();
    let mut im = vec![0.0; n];
    fft(&mut re, &mut im, false);
    let peak_bin = (0..n / 2)
        .max_by(|&a, &b| {
            (re[a] * re[a] + im[a] * im[a])
                .partial_cmp(&(re[b] * re[b] + im[b] * im[b]))
                .unwrap()
        })
        .unwrap();
    assert_eq!(peak_bin, 8);
    fft(&mut re, &mut im, true);
    for (a, b) in re.iter().zip(orig.iter()) {
        assert!((a - b).abs() < 1e-4);
    }
}

#[test]
fn spectrogram_finds_tone_bin() {
    let tone = generate_tone(1000.0, 0.5, SR, ToneShape::Sine);
    let spec = spectrogram(&tone, 1, 2048, 512);
    assert!(!spec.is_empty());
    assert_eq!(spec[0].len(), 1025);
    let frame = &spec[spec.len() / 2];
    let peak = frame
        .iter()
        .enumerate()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
        .unwrap()
        .0;
    let freq = peak as f32 * SR as f32 / 2048.0;
    assert!((freq - 1000.0).abs() < 30.0, "peak at {freq}");
    assert!(frame[peak] > -10.0); // amp 0.5 sine ≈ -6 dB
}

#[test]
fn spectral_attenuate_kills_band_keeps_other() {
    let low = generate_tone(200.0, 1.0, SR, ToneShape::Sine);
    let high = generate_tone(5000.0, 1.0, SR, ToneShape::Sine);
    let mix: Vec<f32> = low.iter().zip(&high).map(|(a, b)| a + b).collect();
    let out = spectral_attenuate(&mix, 1, SR, 4000.0, 6000.0, -40.0);
    assert_eq!(out.len(), mix.len());
    // Remaining should be mostly the 200 Hz tone (rms ≈ 0.35).
    let mid = &out[SR as usize / 4..SR as usize * 3 / 4];
    assert!((rms(mid) - 0.3535).abs() < 0.06, "rms {}", rms(mid));
    // Identity: 0 dB reconstructs.
    let id = spectral_attenuate(&mix, 1, SR, 4000.0, 6000.0, 0.0);
    let err: f32 = id
        .iter()
        .zip(&mix)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max);
    assert!(err < 0.02, "identity err {err}");
}

#[test]
fn noise_reduction_lowers_noise_floor() {
    let noise = generate_noise(2.0, SR, NoiseKind::White);
    let profile = noise_profile(&noise[..SR as usize], 1, 2048);
    assert_eq!(profile.len(), 1025);
    let tone = generate_tone(1000.0, 1.0, SR, ToneShape::Sine);
    let noisy: Vec<f32> = tone
        .iter()
        .zip(&noise[SR as usize..])
        .map(|(a, b)| a + b * 0.5)
        .collect();
    let cleaned = reduce_noise(&noisy, 1, &profile, 12.0);
    let resid = |s: &[f32]| {
        s.iter()
            .zip(&tone)
            .map(|(a, b)| (a - b) * (a - b))
            .sum::<f32>()
            .sqrt()
    };
    assert!(resid(&cleaned) < resid(&noisy) * 0.8);
}

#[test]
fn click_removal_interpolates_spikes() {
    let mut s = generate_tone(440.0, 0.5, SR, ToneShape::Sine);
    s[1000] = 1.0;
    s[5000] = -1.0;
    s[9000] = 0.95;
    let fixed = remove_clicks(&mut s, 1, 0.3);
    assert_eq!(fixed, 3);
    assert!(s[1000].abs() < 0.6 && s[5000].abs() < 0.6);
    // Clean signal untouched.
    let mut clean = generate_tone(440.0, 0.5, SR, ToneShape::Sine);
    assert_eq!(remove_clicks(&mut clean, 1, 0.3), 0);
}

#[test]
fn clipping_and_silence_regions() {
    let mut s = vec![0.1f32; 1000];
    s[100..110].fill(1.0);
    s[500..505].fill(-1.0);
    assert_eq!(find_clipping(&s, 1, 0.999), vec![(100, 110), (500, 505)]);

    let mut audio = generate_tone(440.0, 0.5, SR, ToneShape::Sine);
    audio.extend(generate_silence(1.0, SR));
    audio.extend(generate_tone(440.0, 0.5, SR, ToneShape::Sine));
    let sil = find_silence(&audio, 1, SR, -50.0, 0.3);
    assert_eq!(sil.len(), 1);
    assert!((sil[0].0 - 0.5).abs() < 0.02 && (sil[0].1 - 1.5).abs() < 0.02);
    let sounds = find_sound_regions(&audio, 1, SR, -50.0, 0.3);
    assert_eq!(sounds.len(), 2);
}

#[test]
fn spectrum_peak_frequency() {
    let tone = generate_tone(2000.0, 1.0, SR, ToneShape::Sine);
    let spec = spectrum(&tone, 1, SR, 4096);
    let peak = spec
        .iter()
        .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
        .unwrap();
    assert!((peak.0 - 2000.0).abs() < 20.0);
}

#[test]
fn generators_shapes_and_noise() {
    for shape in [
        ToneShape::Sine,
        ToneShape::Square,
        ToneShape::Sawtooth,
        ToneShape::Triangle,
    ] {
        let t = generate_tone(440.0, 0.1, SR, shape);
        assert_eq!(t.len(), 4410);
        assert!(t.iter().all(|s| s.abs() <= 0.5));
        assert!(rms(&t) > 0.2);
    }
    let white = generate_noise(1.0, SR, NoiseKind::White);
    let pink = generate_noise(1.0, SR, NoiseKind::Pink);
    assert!(rms(&white) > 0.1 && rms(&pink) > 0.05);
    // Pink has less high-frequency energy: mean abs diff smaller.
    let diff = |s: &[f32]| s.windows(2).map(|w| (w[1] - w[0]).abs()).sum::<f32>() / s.len() as f32;
    assert!(diff(&pink) < diff(&white));
    assert_eq!(generate_silence(0.5, SR).len(), 22050);
}

#[test]
fn onsets_find_clicks() {
    let mut s = generate_silence(2.0, SR);
    for &t in &[0.25f64, 0.75, 1.25, 1.75] {
        let start = (t * SR as f64) as usize;
        for i in 0..2000 {
            s[start + i] = 0.8
                * (-(i as f32) / 300.0).exp()
                * (2.0 * std::f32::consts::PI * 150.0 * i as f32 / SR as f32).sin();
        }
    }
    let onsets = detect_onsets(&s, 1, SR, 0.7);
    assert_eq!(onsets.len(), 4, "{onsets:?}");
    for (got, want) in onsets.iter().zip([0.25, 0.75, 1.25, 1.75]) {
        assert!((got - want).abs() < 0.05, "{got} vs {want}");
    }
}

#[test]
fn gated_lufs_and_true_peak() {
    // Full-scale-ish stereo sine: K-weighted ≈ -3 LUFS for 0 dBFS
    // stereo sine (BS.1770 reference behaviour).
    let mono = generate_tone(1000.0, 2.0, SR, ToneShape::Sine); // amp 0.5
    let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, s]).collect();
    let lufs = lufs_gated(&stereo, 2, SR);
    assert!((lufs - (-6.7)).abs() < 1.0, "lufs {lufs}");
    // Silence gates out entirely.
    assert_eq!(lufs_gated(&generate_silence(1.0, SR), 1, SR), -70.0);
    // Quiet tail shouldn't drag integrated loudness much (gating):
    let mut with_tail = stereo.clone();
    with_tail.extend(generate_silence(4.0, SR).iter().flat_map(|&s| [s, s]));
    let lufs2 = lufs_gated(&with_tail, 2, SR);
    assert!((lufs2 - lufs).abs() < 1.0, "{lufs} vs {lufs2}");

    // Inter-sample peak: sine at fs/4 phase-shifted peaks between samples.
    let s: Vec<f32> = (0..1000)
        .map(|i| (2.0 * std::f32::consts::PI * 0.25 * i as f32 + 0.6).sin())
        .collect();
    let sample_peak = s.iter().fold(0.0f32, |a, x| a.max(x.abs()));
    let tp = true_peak_db(&s, 1);
    assert!(tp > 20.0 * sample_peak.log10());
    assert!(tp <= 0.1 && tp > -0.5, "true peak {tp}");
}
