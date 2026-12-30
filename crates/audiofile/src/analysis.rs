//! Analysis and restoration DSP: FFT/STFT, spectral editing, noise
//! reduction, click removal, clipping/silence detection, spectrum
//! plotting data, signal generators, onset detection and loudness.
//!
//! Clean-room implementations of standard, published techniques
//! (radix-2 FFT, Hann-windowed STFT overlap-add, spectral subtraction,
//! BS.1770-style gated loudness). All functions take interleaved
//! samples plus a channel count unless noted; generators return mono.

use std::f32::consts::PI;

// ---------- FFT ----------

/// In-place iterative radix-2 FFT. `re`/`im` must have equal length,
/// a power of two. `inverse` scales by 1/n.
pub fn fft(re: &mut [f32], im: &mut [f32], inverse: bool) {
    let n = re.len();
    assert_eq!(n, im.len());
    assert!(n.is_power_of_two(), "fft size must be a power of two");
    if n < 2 {
        return;
    }
    // Bit-reversal permutation.
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let sign = if inverse { 1.0 } else { -1.0 };
    let mut len = 2;
    while len <= n {
        let ang = sign * 2.0 * PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for chunk in (0..n).step_by(len) {
            let (mut cwr, mut cwi) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let a = chunk + k;
                let b = a + len / 2;
                let tr = re[b] * cwr - im[b] * cwi;
                let ti = re[b] * cwi + im[b] * cwr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nwr = cwr * wr - cwi * wi;
                cwi = cwr * wi + cwi * wr;
                cwr = nwr;
            }
        }
        len <<= 1;
    }
    if inverse {
        for v in re.iter_mut().chain(im.iter_mut()) {
            *v /= n as f32;
        }
    }
}

fn hann(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / n as f32).cos())
        .collect()
}

fn mono_mix(samples: &[f32], channels: usize) -> Vec<f32> {
    let ch = channels.max(1);
    samples
        .chunks_exact(ch)
        .map(|f| f.iter().sum::<f32>() / ch as f32)
        .collect()
}

fn deinterleave(samples: &[f32], channels: usize) -> Vec<Vec<f32>> {
    // Cap at the sample count: a corrupt/absurd channel count
    // otherwise allocates that many planes (hang/OOM) for a
    // handful of samples. Extra channels would be empty anyway.
    let ch = channels.max(1).min(samples.len().max(1));
    (0..ch)
        .map(|c| {
            samples
                .iter()
                .skip(c)
                .step_by(ch)
                .copied()
                .collect::<Vec<f32>>()
        })
        .collect()
}

fn interleave(planes: &[Vec<f32>]) -> Vec<f32> {
    let frames = planes.first().map_or(0, |p| p.len());
    let mut out = vec![0.0f32; frames * planes.len()];
    for (c, plane) in planes.iter().enumerate() {
        for (f, &s) in plane.iter().enumerate() {
            out[f * planes.len() + c] = s;
        }
    }
    out
}

/// STFT magnitude spectrogram of the mono mix, in dBFS per bin.
/// Returns one Vec per frame, each `fft_size/2 + 1` bins.
pub fn spectrogram(samples: &[f32], channels: usize, fft_size: usize, hop: usize) -> Vec<Vec<f32>> {
    if fft_size < 2 || !fft_size.is_power_of_two() {
        return Vec::new();
    }
    let mono = mono_mix(samples, channels);
    let win = hann(fft_size);
    let hop = hop.max(1);
    let mut frames = Vec::new();
    if mono.len() < fft_size {
        return frames;
    }
    let mut start = 0;
    while start + fft_size <= mono.len() {
        let mut re: Vec<f32> = (0..fft_size).map(|i| mono[start + i] * win[i]).collect();
        let mut im = vec![0.0f32; fft_size];
        fft(&mut re, &mut im, false);
        // Hann coherent gain 0.5; a full-scale sine peaks near 0 dB.
        let scale = 4.0 / fft_size as f32;
        frames.push(
            (0..=fft_size / 2)
                .map(|k| {
                    let mag = (re[k] * re[k] + im[k] * im[k]).sqrt() * scale;
                    20.0 * mag.max(1e-9).log10()
                })
                .collect(),
        );
        start += hop;
    }
    frames
}

/// Averaged magnitude spectrum as (frequency Hz, dBFS) pairs,
/// suitable for a plot-spectrum display.
pub fn spectrum(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    fft_size: usize,
) -> Vec<(f32, f32)> {
    let frames = spectrogram(samples, channels, fft_size, fft_size / 2);
    if frames.is_empty() {
        return Vec::new();
    }
    let bins = frames[0].len();
    (0..bins)
        .map(|k| {
            // Average in linear power, report dB.
            let mean_pow =
                frames.iter().map(|f| 10f32.powf(f[k] / 10.0)).sum::<f32>() / frames.len() as f32;
            (
                k as f32 * sample_rate as f32 / fft_size as f32,
                10.0 * mean_pow.max(1e-18).log10(),
            )
        })
        .collect()
}

// ---------- STFT processing core ----------

/// Run `edit` over each STFT frame of one channel (complex bins,
/// full fft_size) and overlap-add back. Identity edit reconstructs
/// the input (Hann, 75% overlap, window-sum normalisation).
fn stft_process<F: FnMut(&mut [f32], &mut [f32])>(
    input: &[f32],
    fft_size: usize,
    mut edit: F,
) -> Vec<f32> {
    if fft_size < 4 || !fft_size.is_power_of_two() {
        // hop would be 0 (infinite loop) or fft() would panic.
        return input.to_vec();
    }
    let hop = fft_size / 4;
    let win = hann(fft_size);
    let padded_len = input.len() + fft_size;
    let mut out = vec![0.0f32; padded_len];
    let mut norm = vec![0.0f32; padded_len];
    let mut start = 0usize;
    loop {
        let mut re = vec![0.0f32; fft_size];
        let mut im = vec![0.0f32; fft_size];
        for i in 0..fft_size {
            let idx = start + i;
            if idx >= fft_size / 2 && idx - fft_size / 2 < input.len() {
                re[i] = input[idx - fft_size / 2] * win[i];
            }
        }
        fft(&mut re, &mut im, false);
        edit(&mut re, &mut im);
        fft(&mut re, &mut im, true);
        for i in 0..fft_size {
            let idx = start + i;
            if idx < padded_len {
                out[idx] += re[i] * win[i];
                norm[idx] += win[i] * win[i];
            }
        }
        if start >= input.len() + fft_size / 2 {
            break;
        }
        start += hop;
    }
    (0..input.len())
        .map(|i| {
            let idx = i + fft_size / 2;
            if norm[idx] > 1e-6 {
                out[idx] / norm[idx]
            } else {
                0.0
            }
        })
        .collect()
}

/// Attenuate (or boost, positive `gain_db`) the frequency band
/// `freq_lo..=freq_hi` Hz via STFT bin scaling with smooth band edges.
pub fn spectral_attenuate(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    freq_lo: f32,
    freq_hi: f32,
    gain_db: f32,
) -> Vec<f32> {
    let fft_size = 2048;
    let gain = 10f32.powf(gain_db / 20.0);
    let bin_hz = sample_rate as f32 / fft_size as f32;
    let planes: Vec<Vec<f32>> = deinterleave(samples, channels)
        .iter()
        .map(|plane| {
            stft_process(plane, fft_size, |re, im| {
                for k in 0..fft_size {
                    let f = if k <= fft_size / 2 {
                        k as f32 * bin_hz
                    } else {
                        (fft_size - k) as f32 * bin_hz
                    };
                    // Raised-cosine edges over one octave-ish margin.
                    let edge = (freq_hi - freq_lo).max(bin_hz) * 0.25;
                    let w = smooth_band(f, freq_lo, freq_hi, edge);
                    let g = 1.0 + (gain - 1.0) * w;
                    re[k] *= g;
                    im[k] *= g;
                }
            })
        })
        .collect();
    interleave(&planes)
}

fn smooth_band(f: f32, lo: f32, hi: f32, edge: f32) -> f32 {
    let rise = ((f - (lo - edge)) / (2.0 * edge)).clamp(0.0, 1.0);
    let fall = (((hi + edge) - f) / (2.0 * edge)).clamp(0.0, 1.0);
    let s = |x: f32| 0.5 - 0.5 * (PI * x).cos();
    s(rise) * s(fall)
}

// ---------- Noise reduction ----------

/// Average magnitude spectrum (linear, per bin, fft_size/2+1 bins)
/// of a noise-only region; feed to [`reduce_noise`].
pub fn noise_profile(samples: &[f32], channels: usize, fft_size: usize) -> Vec<f32> {
    if fft_size < 2 || !fft_size.is_power_of_two() {
        return Vec::new();
    }
    let mono = mono_mix(samples, channels);
    let win = hann(fft_size);
    let hop = (fft_size / 2).max(1);
    let bins = fft_size / 2 + 1;
    let mut acc = vec![0.0f32; bins];
    let mut count = 0usize;
    let mut start = 0;
    while start + fft_size <= mono.len() {
        let mut re: Vec<f32> = (0..fft_size).map(|i| mono[start + i] * win[i]).collect();
        let mut im = vec![0.0f32; fft_size];
        fft(&mut re, &mut im, false);
        for (k, a) in acc.iter_mut().enumerate() {
            *a += (re[k] * re[k] + im[k] * im[k]).sqrt();
        }
        count += 1;
        start += hop;
    }
    if count > 0 {
        for a in &mut acc {
            *a /= count as f32;
        }
    }
    acc
}

/// Spectral-subtraction noise reduction. `profile` from
/// [`noise_profile`] (its fft_size is inferred). `amount_db` is the
/// subtraction strength in dB (e.g. 12.0); a spectral floor of
/// -amount_db relative to each bin limits musical noise.
pub fn reduce_noise(samples: &[f32], channels: usize, profile: &[f32], amount_db: f32) -> Vec<f32> {
    if profile.len() < 2 {
        return samples.to_vec();
    }
    let fft_size = (profile.len() - 1) * 2;
    let strength = 10f32.powf(amount_db / 20.0) / 4.0;
    let floor = 10f32.powf(-amount_db / 20.0);
    let planes: Vec<Vec<f32>> = deinterleave(samples, channels)
        .iter()
        .map(|plane| {
            stft_process(plane, fft_size, |re, im| {
                for k in 0..fft_size {
                    let bin = if k <= fft_size / 2 { k } else { fft_size - k };
                    let mag = (re[k] * re[k] + im[k] * im[k]).sqrt();
                    if mag < 1e-12 {
                        continue;
                    }
                    let cleaned = (mag - strength * profile[bin]).max(mag * floor);
                    let g = cleaned / mag;
                    re[k] *= g;
                    im[k] *= g;
                }
            })
        })
        .collect();
    interleave(&planes)
}

// ---------- Click removal / clipping / silence ----------

/// Detect isolated spikes (deviating from the median of nearby
/// samples by more than `threshold`, linear) and interpolate over
/// them in place. Returns the number of samples repaired.
pub fn remove_clicks(samples: &mut [f32], channels: usize, threshold: f32) -> usize {
    let ch = channels.max(1);
    let frames = samples.len() / ch;
    let mut fixed = 0;
    for c in 0..ch {
        let at = |s: &[f32], f: usize| s[f * ch + c];
        let mut f = 2;
        while f + 2 < frames {
            let mut neigh = [
                at(samples, f - 2),
                at(samples, f - 1),
                at(samples, f + 1),
                at(samples, f + 2),
            ];
            neigh.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let median = 0.5 * (neigh[1] + neigh[2]);
            if (at(samples, f) - median).abs() > threshold
                && (at(samples, f - 1) - at(samples, f + 1)).abs() <= threshold
            {
                let v = 0.5 * (at(samples, f - 1) + at(samples, f + 1));
                samples[f * ch + c] = v;
                fixed += 1;
            }
            f += 1;
        }
    }
    fixed
}

/// Frame ranges [start, end) where any channel meets/exceeds
/// `threshold` (linear, e.g. 0.999).
pub fn find_clipping(samples: &[f32], channels: usize, threshold: f32) -> Vec<(usize, usize)> {
    let ch = channels.max(1);
    let mut ranges = Vec::new();
    let mut start: Option<usize> = None;
    for (f, frame) in samples.chunks_exact(ch).enumerate() {
        let clipped = frame.iter().any(|s| s.abs() >= threshold);
        match (clipped, start) {
            (true, None) => start = Some(f),
            (false, Some(s)) => {
                ranges.push((s, f));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        ranges.push((s, samples.len() / ch));
    }
    ranges
}

/// Silence regions (start, end) in seconds: peak below
/// `threshold_db` dBFS sustained for at least `min_seconds`.
pub fn find_silence(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    threshold_db: f32,
    min_seconds: f64,
) -> Vec<(f64, f64)> {
    if sample_rate == 0 {
        return Vec::new();
    }
    let ch = channels.max(1);
    let thresh = 10f32.powf(threshold_db / 20.0);
    let min_frames = (min_seconds * sample_rate as f64) as usize;
    let mut regions = Vec::new();
    let mut start: Option<usize> = None;
    let frames = samples.len() / ch;
    for f in 0..=frames {
        let quiet = f < frames
            && samples[f * ch..(f + 1) * ch]
                .iter()
                .all(|s| s.abs() < thresh);
        match (quiet, start) {
            (true, None) => start = Some(f),
            (false, Some(s)) => {
                if f - s >= min_frames.max(1) {
                    regions.push((s as f64 / sample_rate as f64, f as f64 / sample_rate as f64));
                }
                start = None;
            }
            _ => {}
        }
    }
    regions
}

/// Sound regions (inverse of [`find_silence`]) for labelling:
/// non-silent spans separated by at least `min_silence_seconds`.
pub fn find_sound_regions(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    threshold_db: f32,
    min_silence_seconds: f64,
) -> Vec<(f64, f64)> {
    let total = samples.len() / channels.max(1);
    let total_s = total as f64 / sample_rate as f64;
    let silences = find_silence(
        samples,
        channels,
        sample_rate,
        threshold_db,
        min_silence_seconds,
    );
    let mut regions = Vec::new();
    let mut cursor = 0.0;
    for (s, e) in silences {
        if s > cursor {
            regions.push((cursor, s));
        }
        cursor = cursor.max(e);
    }
    if total_s > cursor {
        regions.push((cursor, total_s));
    }
    regions
}

// ---------- Generators (mono) ----------

/// Sample count for a generator: non-finite/negative durations
/// give 0, absurd ones are clamped instead of aborting on a
/// multi-gigabyte allocation (seconds = 1e9 previously did).
fn generator_len(seconds: f64, sample_rate: u32) -> usize {
    const MAX_SAMPLES: f64 = 64_000_000.0;
    if !seconds.is_finite() || seconds <= 0.0 || sample_rate == 0 {
        return 0;
    }
    (seconds * sample_rate as f64).min(MAX_SAMPLES) as usize
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToneShape {
    Sine,
    Square,
    Sawtooth,
    Triangle,
}

/// Mono tone, amplitude 0.5.
pub fn generate_tone(freq: f32, seconds: f64, sample_rate: u32, shape: ToneShape) -> Vec<f32> {
    let n = generator_len(seconds, sample_rate);
    (0..n)
        .map(|i| {
            let phase = (i as f64 * freq as f64 / sample_rate as f64).fract() as f32;
            0.5 * match shape {
                ToneShape::Sine => (2.0 * PI * phase).sin(),
                ToneShape::Square => {
                    if phase < 0.5 {
                        1.0
                    } else {
                        -1.0
                    }
                }
                ToneShape::Sawtooth => 2.0 * phase - 1.0,
                ToneShape::Triangle => {
                    if phase < 0.5 {
                        4.0 * phase - 1.0
                    } else {
                        3.0 - 4.0 * phase
                    }
                }
            }
        })
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoiseKind {
    White,
    Pink,
}

/// Mono noise, deterministic seed. Pink uses the classic
/// Paul Kellet economical filter approximation.
pub fn generate_noise(seconds: f64, sample_rate: u32, kind: NoiseKind) -> Vec<f32> {
    let n = generator_len(seconds, sample_rate);
    let mut seed = 0x2545_F491_4F6C_DD1Du64;
    let mut white = move || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    };
    match kind {
        NoiseKind::White => (0..n).map(|_| 0.5 * white()).collect(),
        NoiseKind::Pink => {
            let (mut b0, mut b1, mut b2) = (0.0f32, 0.0f32, 0.0f32);
            (0..n)
                .map(|_| {
                    let w = white();
                    b0 = 0.99765 * b0 + w * 0.0990460;
                    b1 = 0.96300 * b1 + w * 0.2965164;
                    b2 = 0.57000 * b2 + w * 1.0526913;
                    (b0 + b1 + b2 + w * 0.1848) * 0.25
                })
                .collect()
        }
    }
}

pub fn generate_silence(seconds: f64, sample_rate: u32) -> Vec<f32> {
    vec![0.0; generator_len(seconds, sample_rate)]
}

// ---------- Onset detection ----------

/// Energy-flux onset detection (rhythm-ferret style): returns onset
/// times in seconds. `sensitivity` 0..1, higher finds more.
pub fn detect_onsets(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    sensitivity: f32,
) -> Vec<f64> {
    if sample_rate == 0 {
        return Vec::new();
    }
    let mono = mono_mix(samples, channels);
    let hop = 256usize;
    let win = 512usize;
    if mono.len() < win * 2 {
        return Vec::new();
    }
    let energies: Vec<f32> = (0..mono.len() - win)
        .step_by(hop)
        .map(|s| mono[s..s + win].iter().map(|x| x * x).sum::<f32>() / win as f32)
        .collect();
    let flux: Vec<f32> = energies
        .windows(2)
        .map(|w| (w[1].sqrt() - w[0].sqrt()).max(0.0))
        .collect();
    let mut sorted = flux.clone();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let median = sorted[sorted.len() / 2];
    let max = sorted.last().copied().unwrap_or(0.0);
    let thresh = median + (1.0 - sensitivity.clamp(0.0, 1.0)) * 0.5 * (max - median);
    let min_gap = (0.08 * sample_rate as f64 / hop as f64) as usize; // 80 ms
    let mut onsets = Vec::new();
    let mut last = 0isize - min_gap as isize;
    for i in 1..flux.len().saturating_sub(1) {
        if flux[i] > thresh
            && flux[i] >= flux[i - 1]
            && flux[i] >= flux[i + 1]
            && i as isize - last >= min_gap as isize
        {
            onsets.push((i * hop) as f64 / sample_rate as f64);
            last = i as isize;
        }
    }
    onsets
}

// ---------- Loudness ----------

struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn run(&mut self, input: f64) -> f64 {
        let out = self.b[0] * input + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [input, self.x[0]];
        self.y = [out, self.y[0]];
        out
    }
}

/// BS.1770 K-weighting: high shelf (pre-filter) + RLB high-pass,
/// coefficients from the standard RBJ formulas at the given rate.
fn k_weighting(sample_rate: u32) -> (Biquad, Biquad) {
    let sr = sample_rate as f64;
    // Shelf: f0 1681.97 Hz, gain +3.9998 dB, Q 0.707175.
    let (f0, g, q) = (1681.974450955533, 3.999843853973347, 0.7071752369554196);
    let a_amp = 10f64.powf(g / 40.0);
    let w = 2.0 * std::f64::consts::PI * f0 / sr;
    let alpha = w.sin() / (2.0 * q);
    let cos = w.cos();
    let sq = 2.0 * a_amp.sqrt() * alpha;
    let shelf = Biquad {
        b: [
            a_amp * ((a_amp + 1.0) + (a_amp - 1.0) * cos + sq),
            -2.0 * a_amp * ((a_amp - 1.0) + (a_amp + 1.0) * cos),
            a_amp * ((a_amp + 1.0) + (a_amp - 1.0) * cos - sq),
        ],
        a: [
            2.0 * ((a_amp - 1.0) - (a_amp + 1.0) * cos),
            (a_amp + 1.0) - (a_amp - 1.0) * cos - sq,
        ],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    let a0 = (a_amp + 1.0) - (a_amp - 1.0) * cos + sq;
    let shelf = Biquad {
        b: [shelf.b[0] / a0, shelf.b[1] / a0, shelf.b[2] / a0],
        a: [shelf.a[0] / a0, shelf.a[1] / a0],
        ..shelf
    };
    // RLB high-pass: f0 38.135 Hz, Q 0.500327.
    let (f0, q) = (38.13547087602444, 0.5003270373238773);
    let w = 2.0 * std::f64::consts::PI * f0 / sr;
    let alpha = w.sin() / (2.0 * q);
    let cos = w.cos();
    let a0 = 1.0 + alpha;
    let hp = Biquad {
        b: [
            (1.0 + cos) / 2.0 / a0,
            -(1.0 + cos) / a0,
            (1.0 + cos) / 2.0 / a0,
        ],
        a: [-2.0 * cos / a0, (1.0 - alpha) / a0],
        x: [0.0; 2],
        y: [0.0; 2],
    };
    (shelf, hp)
}

/// Integrated gated loudness (LUFS), BS.1770 style: K-weighted,
/// 400 ms blocks at 75% overlap, absolute gate -70 LUFS and
/// relative gate -10 LU. Channel weights 1.0 (L/R/C); surround
/// weights not applied.
pub fn lufs_gated(samples: &[f32], channels: usize, sample_rate: u32) -> f32 {
    let ch = channels.max(1);
    let frames = samples.len() / ch;
    let block = (0.4 * sample_rate as f64) as usize;
    if frames == 0 || block == 0 {
        return -70.0;
    }
    // K-weight each channel once.
    let mut weighted = vec![0.0f64; samples.len()];
    for c in 0..ch {
        let (mut shelf, mut hp) = k_weighting(sample_rate);
        for f in 0..frames {
            let v = hp.run(shelf.run(samples[f * ch + c] as f64));
            weighted[f * ch + c] = v;
        }
    }
    let hop = (block / 4).max(1);
    let mut block_loudness = Vec::new();
    let mut start = 0;
    while start + block <= frames || (start == 0 && frames < block) {
        let end = (start + block).min(frames);
        let mut sum = 0.0f64;
        for c in 0..ch {
            let ms: f64 = (start..end)
                .map(|f| weighted[f * ch + c].powi(2))
                .sum::<f64>()
                / (end - start) as f64;
            sum += ms;
        }
        block_loudness.push(-0.691 + 10.0 * sum.max(1e-12).log10());
        if frames < block {
            break;
        }
        start += hop;
    }
    let gated_mean = |blocks: &[f64]| -> f64 {
        let mean_pow =
            blocks.iter().map(|l| 10f64.powf(l / 10.0)).sum::<f64>() / blocks.len().max(1) as f64;
        10.0 * mean_pow.max(1e-12).log10()
    };
    let abs_gated: Vec<f64> = block_loudness
        .iter()
        .copied()
        .filter(|l| *l > -70.0)
        .collect();
    if abs_gated.is_empty() {
        return -70.0;
    }
    let relative = gated_mean(&abs_gated) - 10.0;
    let rel_gated: Vec<f64> = abs_gated
        .iter()
        .copied()
        .filter(|l| *l > relative)
        .collect();
    let result = if rel_gated.is_empty() {
        gated_mean(&abs_gated)
    } else {
        gated_mean(&rel_gated)
    };
    // NaN/inf samples poison the filters; report the floor.
    if result.is_finite() {
        result as f32
    } else {
        -70.0
    }
}

/// True-peak estimate in dBTP via 4x windowed-sinc interpolation
/// (16 taps) between samples, per channel.
pub fn true_peak_db(samples: &[f32], channels: usize) -> f32 {
    let ch = channels.max(1);
    let mut peak = 0.0f32;
    for plane in deinterleave(samples, ch) {
        for &s in &plane {
            peak = peak.max(s.abs());
        }
        for f in 0..plane.len().saturating_sub(1) {
            for step in 1..4 {
                let frac = step as f32 / 4.0;
                let mut v = 0.0f32;
                for tap in -7i32..=8 {
                    let idx = f as i32 + tap;
                    if idx < 0 || idx as usize >= plane.len() {
                        continue;
                    }
                    let x = frac - tap as f32;
                    let sinc = if x.abs() < 1e-6 {
                        1.0
                    } else {
                        (PI * x).sin() / (PI * x)
                    };
                    let window = 0.5 + 0.5 * (PI * x / 8.0).cos();
                    v += plane[idx as usize] * sinc * window;
                }
                peak = peak.max(v.abs());
            }
        }
    }
    20.0 * peak.max(1e-9).log10()
}
