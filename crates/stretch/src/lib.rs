//! Time-stretch and pitch-shift for loop-tagged loops.
//!
//! WSOLA (Waveform-similarity OverLap-Add): the input is cut into
//! windowed grains; each output grain is chosen near the expected input
//! position by maximising cross-correlation with the tail of what has
//! already been written, then overlap-added. Pitch is preserved because
//! grains themselves are never resampled.
//!
//! Pitch-shift is the classic pairing: resample by the pitch ratio
//! (changes pitch and duration), then WSOLA back to the original length.

/// Default grain size in frames (~46 ms at 44.1 kHz).
pub const DEFAULT_WINDOW: usize = 2048;

/// Hard cap on output size (interleaved samples) for any single
/// stretch/resample call: an extreme ratio truncates at this many
/// samples instead of attempting an unbounded allocation.
pub const MAX_OUTPUT_SAMPLES: usize = 1 << 27;

fn clean(sample: f32) -> f32 {
    if sample.is_finite() {
        sample
    } else {
        0.0
    }
}

/// Output frame count for `in_frames * ratio`, or `None` when the ratio
/// is not a positive finite number. Saturates at the output cap.
fn capped_out_frames(in_frames: usize, channels: usize, ratio: f64) -> Option<usize> {
    if !ratio.is_finite() || ratio <= 0.0 {
        return None;
    }
    let cap = (MAX_OUTPUT_SAMPLES / channels.max(1)).max(1);
    let wanted = in_frames as f64 * ratio;
    if wanted >= cap as f64 {
        Some(cap)
    } else {
        Some((wanted as usize).max(1))
    }
}

/// Time-stretch interleaved audio by `ratio` (>1 = longer/slower,
/// <1 = shorter/faster) without changing pitch.
pub fn time_stretch(input: &[f32], channels: usize, ratio: f64) -> Vec<f32> {
    time_stretch_window(input, channels, ratio, DEFAULT_WINDOW)
}

pub fn time_stretch_window(input: &[f32], channels: usize, ratio: f64, window: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let in_frames = input.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    let Some(out_frames) = capped_out_frames(in_frames, ch, ratio) else {
        return Vec::new();
    };
    if (ratio - 1.0).abs() < 1e-9 {
        return input.iter().map(|&s| clean(s)).collect();
    }
    if in_frames < 64 {
        // Too short for WSOLA grains (the overlap search would read
        // past the input); plain resample is the honest fallback.
        return resample(input, channels, ratio);
    }
    let win = window.clamp(64, 65_536).min(in_frames);
    let hop_out = (win / 4).max(1);
    let search = win / 2;
    let mut out = vec![0.0f32; out_frames * ch];
    let mut norm = vec![0.0f32; out_frames];
    let hann: Vec<f32> = (0..win)
        .map(|i| {
            let x = i as f32 / (win - 1) as f32;
            0.5 - 0.5 * (2.0 * std::f32::consts::PI * x).cos()
        })
        .collect();

    let mut out_pos = 0usize;
    let mut first = true;
    while out_pos < out_frames {
        let expected = (out_pos as f64 / ratio) as isize;
        let src = if first {
            0
        } else {
            let overlap = win - hop_out;
            let lo = (expected - search as isize).max(0);
            let hi =
                (expected + search as isize).min((in_frames - overlap.min(in_frames)) as isize);
            let mut best = expected.clamp(0, in_frames as isize - 1);
            let mut best_score = f32::MIN;
            if hi >= lo && out_pos + overlap <= out_frames {
                // Coarse-to-fine search: stride 8 over candidates and
                // samples, then refine +-8 at full resolution.
                let score_at = |cand: isize, stride: usize| -> f32 {
                    let mut score = 0.0f32;
                    let mut i = 0;
                    while i < overlap {
                        for c in 0..ch {
                            score += out[(out_pos + i) * ch + c]
                                * clean(input[(cand as usize + i) * ch + c]);
                        }
                        i += stride;
                    }
                    score
                };
                let mut cand = lo;
                while cand <= hi {
                    let score = score_at(cand, 8);
                    if score > best_score {
                        best_score = score;
                        best = cand;
                    }
                    cand += 8;
                }
                let rlo = (best - 8).max(lo);
                let rhi = (best + 8).min(hi);
                best_score = f32::MIN;
                for cand in rlo..=rhi {
                    let score = score_at(cand, 2);
                    if score > best_score {
                        best_score = score;
                        best = cand;
                    }
                }
            }
            best
        };
        first = false;
        for (i, &w) in hann.iter().enumerate().take(win) {
            let dst = out_pos + i;
            if dst >= out_frames {
                break;
            }
            let s = src + i as isize;
            for c in 0..ch {
                let v = if s >= 0 && (s as usize) < in_frames {
                    clean(input[s as usize * ch + c])
                } else {
                    0.0
                };
                out[dst * ch + c] += v * w;
            }
            norm[dst] += w;
        }
        out_pos += hop_out;
    }
    for f in 0..out_frames {
        if norm[f] > 1e-6 {
            for c in 0..ch {
                out[f * ch + c] /= norm[f];
            }
        }
    }
    out
}

/// Resample interleaved audio by `ratio` (>1 = longer, pitch down).
pub fn resample(input: &[f32], channels: usize, ratio: f64) -> Vec<f32> {
    let ch = channels.max(1);
    let in_frames = input.len() / ch;
    if in_frames == 0 {
        return Vec::new();
    }
    let Some(out_frames) = capped_out_frames(in_frames, ch, ratio) else {
        return Vec::new();
    };
    let mut out = vec![0.0f32; out_frames * ch];
    for f in 0..out_frames {
        let pos = f as f64 / ratio;
        let i0 = (pos.floor() as usize).min(in_frames - 1);
        let frac = (pos - pos.floor()) as f32;
        let i1 = (i0 + 1).min(in_frames - 1);
        for c in 0..ch {
            out[f * ch + c] =
                clean(input[i0 * ch + c]) * (1.0 - frac) + clean(input[i1 * ch + c]) * frac;
        }
    }
    out
}

/// Pitch-shift by `semitones` without changing duration.
pub fn pitch_shift(input: &[f32], channels: usize, semitones: f64) -> Vec<f32> {
    if !semitones.is_finite() || semitones.abs() < 1e-9 {
        return input.iter().map(|&s| clean(s)).collect();
    }
    // Beyond +/-4 octaves the intermediate resample is unbounded.
    let semitones = semitones.clamp(-48.0, 48.0);
    let ratio = 2f64.powf(-semitones / 12.0);
    let resampled = resample(input, channels, ratio);
    let mut out = time_stretch(&resampled, channels, 1.0 / ratio);
    out.truncate(input.len());
    out.resize(input.len(), 0.0);
    out
}

/// Blend the loop tail into its head so repeats don't click.
/// Returns a copy shortened by `fade_frames`.
pub fn loop_crossfade(input: &[f32], channels: usize, fade_frames: usize) -> Vec<f32> {
    let ch = channels.max(1);
    let frames = input.len() / ch;
    if fade_frames == 0 || fade_frames >= frames {
        return input.iter().map(|&s| clean(s)).collect();
    }
    let keep = frames - fade_frames;
    let mut out: Vec<f32> = input[..keep * ch].iter().map(|&s| clean(s)).collect();
    for i in 0..fade_frames {
        let t = i as f32 / fade_frames as f32;
        for c in 0..ch {
            let head = clean(input[i * ch + c]);
            let tail = clean(input[(keep + i) * ch + c]);
            out[i * ch + c] = head * t.sqrt() + tail * (1.0 - t).sqrt();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(frames: usize, freq: f64, sr: f64) -> Vec<f32> {
        (0..frames)
            .map(|i| (2.0 * std::f64::consts::PI * freq * i as f64 / sr).sin() as f32 * 0.8)
            .collect()
    }

    fn zero_crossing_freq(samples: &[f32], sr: f64) -> f64 {
        let mut crossings = 0;
        for w in samples.windows(2) {
            if w[0] <= 0.0 && w[1] > 0.0 {
                crossings += 1;
            }
        }
        crossings as f64 * sr / samples.len() as f64
    }

    #[test]
    fn stretch_length_scales() {
        let input = sine(44_100, 440.0, 44_100.0);
        let longer = time_stretch(&input, 1, 1.5);
        let shorter = time_stretch(&input, 1, 0.75);
        assert!(
            (longer.len() as f64 - 66_150.0).abs() < 100.0,
            "{}",
            longer.len()
        );
        assert!(
            (shorter.len() as f64 - 33_075.0).abs() < 100.0,
            "{}",
            shorter.len()
        );
    }

    #[test]
    fn stretch_preserves_pitch() {
        let input = sine(44_100, 440.0, 44_100.0);
        for ratio in [0.8, 1.25, 1.5] {
            let out = time_stretch(&input, 1, ratio);
            let mid = &out[out.len() / 4..out.len() * 3 / 4];
            let f = zero_crossing_freq(mid, 44_100.0);
            assert!((f - 440.0).abs() < 15.0, "ratio {ratio}: {f} Hz");
        }
    }

    #[test]
    fn stretch_unity_is_identity() {
        let input = sine(1_000, 220.0, 44_100.0);
        assert_eq!(time_stretch(&input, 1, 1.0), input);
    }

    #[test]
    fn pitch_shift_up_octave_keeps_length() {
        let input = sine(44_100, 220.0, 44_100.0);
        let out = pitch_shift(&input, 1, 12.0);
        assert_eq!(out.len(), input.len());
        let mid = &out[out.len() / 4..out.len() * 3 / 4];
        let f = zero_crossing_freq(mid, 44_100.0);
        assert!((f - 440.0).abs() < 25.0, "{f} Hz");
    }

    #[test]
    fn stereo_stays_coherent() {
        let mono = sine(44_100, 330.0, 44_100.0);
        let stereo: Vec<f32> = mono.iter().flat_map(|&s| [s, s]).collect();
        let out = time_stretch(&stereo, 2, 1.333);
        assert_eq!(out.len() % 2, 0);
        for pair in out.as_chunks::<2>().0 {
            assert!((pair[0] - pair[1]).abs() < 1e-6);
        }
    }

    #[test]
    fn loop_crossfade_shortens() {
        let input = sine(10_000, 100.0, 44_100.0);
        assert_eq!(loop_crossfade(&input, 1, 1_000).len(), 9_000);
    }
}

/// High-quality conform via timestretch-rs (pure Rust, MIT):
/// tempo change with pitch held, plus independent pitch shift.
/// Returns None on any error so callers can fall back to WSOLA.
pub fn conform_hq(
    samples: &[f32],
    channels: usize,
    sample_rate: u32,
    source_bpm: f64,
    target_bpm: f64,
    semitones: f64,
) -> Option<Vec<f32>> {
    if channels == 0
        || channels > 8
        || !(1_000..=768_000).contains(&sample_rate)
        || !source_bpm.is_finite()
        || !target_bpm.is_finite()
        || source_bpm <= 0.0
        || target_bpm <= 0.0
        || !semitones.is_finite()
        || samples.len() > MAX_OUTPUT_SAMPLES
    {
        return None;
    }
    // Output length scales with source/target tempo; refuse work that
    // would exceed the same output cap as the WSOLA path.
    let expected = samples.len() as f64 * source_bpm / target_bpm;
    if !expected.is_finite() || expected > MAX_OUTPUT_SAMPLES as f64 {
        return None;
    }
    if samples.is_empty() {
        return Some(Vec::new());
    }
    let semitones = semitones.clamp(-48.0, 48.0);
    let tempo = timestretch::TempoRate::from_bpm(source_bpm, target_bpm).ok()?;
    let pitch = timestretch::PitchRatio::from_semitones(semitones).ok()?;
    let config = timestretch::SessionConfig {
        source_sample_rate: sample_rate,
        output_sample_rate: sample_rate,
        channels,
        parameters: timestretch::Parameters {
            tempo,
            pitch,
            constraint: timestretch::RatioConstraint::PreservePitch,
        },
        ..Default::default()
    };
    let sanitized: Vec<f32>;
    let samples = if samples.iter().all(|s| s.is_finite()) {
        samples
    } else {
        sanitized = samples.iter().map(|&s| clean(s)).collect();
        &sanitized
    };
    timestretch::render(samples, config)
        .ok()
        .map(|r| r.samples.into_iter().map(clean).collect())
}

#[cfg(test)]
mod hq_tests {
    use super::*;
    #[test]
    fn hq_conform_length() {
        let sr = 44_100;
        let samples: Vec<f32> = (0..sr * 2)
            .map(|i| ((i as f32) * 0.05).sin() * 0.5)
            .collect();
        let out = conform_hq(&samples, 2, sr, 120.0, 90.0, 0.0).expect("hq render");
        let ratio = out.len() as f64 / samples.len() as f64;
        assert!((ratio - 120.0 / 90.0).abs() < 0.05, "ratio {ratio}");
    }
}
