//! Live-playable instruments: a small trait plus a built-in polyphonic
//! synth, so the GUI can audition notes without any external plugin or
//! MIDI dependency. Events are plain numbers (pitch/velocity/CC), the
//! caller translates whatever protocol it speaks into these calls.

/// A live instrument. [`process_block`](LiveInstrument::process_block)
/// *adds* interleaved stereo into the buffer (it does not overwrite),
/// so several instruments / a mixer can share one output block.
pub trait LiveInstrument {
    /// Start a note. `pitch` is a MIDI note number (69 = A4),
    /// `velocity` 1..=127 (0 is treated as note-off, per convention).
    fn note_on(&mut self, pitch: u8, velocity: u8);
    fn note_off(&mut self, pitch: u8);
    /// Continuous controller: 1 = mod wheel (vibrato), 7 = volume,
    /// 64 = sustain pedal, 120/123 = all notes off, 121 = reset
    /// controllers. Others are ignored by [`LiveSynth`].
    fn control_change(&mut self, cc: u8, value: u8);
    /// Pitch bend, -8192..=8191 (0 = centre), +/-2 semitones.
    fn pitch_bend(&mut self, value: i16);
    fn all_notes_off(&mut self);
    /// Add this instrument's output into interleaved stereo `out`.
    /// A trailing odd sample is left untouched.
    fn process_block(&mut self, out: &mut [f32]);
}

const MAX_VOICES: usize = 32;

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    Release,
}

struct Voice {
    pitch: u8,
    /// Base frequency in Hz before bend/vibrato.
    freq: f32,
    velocity: f32,
    phase_saw: f32,
    phase_sub: f32,
    /// One-pole lowpass state taming the naive saw.
    lp: f32,
    level: f32,
    stage: Stage,
    /// Note released while the sustain pedal was down.
    pedal_held: bool,
    /// Monotonic start order, for voice stealing.
    age: u64,
}

/// Polyphonic synth: saw oscillator + square sub-oscillator one octave
/// down, ADSR-ish envelope (fast attack, decay to sustain, release),
/// velocity sensitivity, pitch bend and mod-wheel vibrato.
///
/// The saw is naive (aliasing at high pitches); the one-pole lowpass
/// keeps it mellow rather than bright. Good enough for auditioning.
pub struct LiveSynth {
    sample_rate: u32,
    voices: Vec<Voice>,
    bend_semitones: f32,
    mod_wheel: f32,
    volume: f32,
    sustain_pedal: bool,
    vibrato_phase: f32,
    next_age: u64,
    /// Overall output gain applied on top of velocity/volume.
    pub master_gain: f32,
}

impl Default for LiveSynth {
    fn default() -> Self {
        Self::new(44_100)
    }
}

impl LiveSynth {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate: crate::sanitize_sample_rate(sample_rate),
            voices: Vec::new(),
            bend_semitones: 0.0,
            mod_wheel: 0.0,
            volume: 1.0,
            sustain_pedal: false,
            vibrato_phase: 0.0,
            next_age: 0,
            master_gain: 0.5,
        }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn set_sample_rate(&mut self, sample_rate: u32) {
        self.sample_rate = crate::sanitize_sample_rate(sample_rate);
    }

    /// Voices currently sounding (including release tails).
    pub fn active_voices(&self) -> usize {
        self.voices.len()
    }
}

impl LiveInstrument for LiveSynth {
    fn note_on(&mut self, pitch: u8, velocity: u8) {
        if velocity == 0 {
            self.note_off(pitch);
            return;
        }
        // Retriggering the same pitch replaces its voice.
        self.voices.retain(|v| v.pitch != pitch);
        if self.voices.len() >= MAX_VOICES {
            if let Some(oldest) = self
                .voices
                .iter()
                .enumerate()
                .min_by_key(|(_, v)| v.age)
                .map(|(i, _)| i)
            {
                self.voices.remove(oldest);
            }
        }
        let freq = 440.0 * 2f32.powf((pitch as f32 - 69.0) / 12.0);
        self.next_age += 1;
        self.voices.push(Voice {
            pitch,
            freq,
            velocity: (velocity.min(127) as f32 / 127.0).powf(1.5),
            phase_saw: 0.0,
            phase_sub: 0.0,
            lp: 0.0,
            level: 0.0,
            stage: Stage::Attack,
            pedal_held: false,
            age: self.next_age,
        });
    }

    fn note_off(&mut self, pitch: u8) {
        for voice in &mut self.voices {
            if voice.pitch == pitch && voice.stage != Stage::Release {
                if self.sustain_pedal {
                    voice.pedal_held = true;
                } else {
                    voice.stage = Stage::Release;
                }
            }
        }
    }

    fn control_change(&mut self, cc: u8, value: u8) {
        let v = value.min(127) as f32 / 127.0;
        match cc {
            1 => self.mod_wheel = v,
            7 => self.volume = v,
            64 => {
                self.sustain_pedal = value >= 64;
                if !self.sustain_pedal {
                    for voice in &mut self.voices {
                        if voice.pedal_held {
                            voice.pedal_held = false;
                            voice.stage = Stage::Release;
                        }
                    }
                }
            }
            120 | 123 => self.all_notes_off(),
            121 => {
                self.mod_wheel = 0.0;
                self.volume = 1.0;
                self.bend_semitones = 0.0;
                if self.sustain_pedal {
                    self.sustain_pedal = false;
                    for voice in &mut self.voices {
                        if voice.pedal_held {
                            voice.pedal_held = false;
                            voice.stage = Stage::Release;
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn pitch_bend(&mut self, value: i16) {
        self.bend_semitones = (value.clamp(-8192, 8191) as f32 / 8192.0) * 2.0;
    }

    fn all_notes_off(&mut self) {
        for voice in &mut self.voices {
            voice.stage = Stage::Release;
            voice.pedal_held = false;
        }
    }

    fn process_block(&mut self, out: &mut [f32]) {
        let sr = self.sample_rate as f32;
        // Envelope rates (per-frame increments / coefficients).
        let attack_inc = 1.0 / (0.005 * sr).max(1.0);
        let decay_coeff = (-1.0 / (0.12 * sr)).exp();
        let release_coeff = (-1.0 / (0.12 * sr)).exp();
        let sustain = 0.6f32;
        let gain = crate::clamp_finite(self.master_gain, 0.0, -4.0, 4.0) * self.volume;

        for frame in out.chunks_mut(2) {
            if frame.len() < 2 {
                continue;
            }
            self.vibrato_phase = (self.vibrato_phase + 5.0 / sr) % 1.0;
            let vibrato_st =
                (self.vibrato_phase * std::f32::consts::TAU).sin() * self.mod_wheel * 0.5;
            let bend_factor = 2f32.powf((self.bend_semitones + vibrato_st) / 12.0);

            let mut mix = 0.0f32;
            for voice in &mut self.voices {
                match voice.stage {
                    Stage::Attack => {
                        voice.level += attack_inc;
                        if voice.level >= 1.0 {
                            voice.level = 1.0;
                            voice.stage = Stage::Decay;
                        }
                    }
                    Stage::Decay => {
                        voice.level = sustain + (voice.level - sustain) * decay_coeff;
                        if (voice.level - sustain).abs() < 0.001 {
                            voice.level = sustain;
                            voice.stage = Stage::Sustain;
                        }
                    }
                    Stage::Sustain => voice.level = sustain,
                    Stage::Release => voice.level *= release_coeff,
                }
                let freq = voice.freq * bend_factor;
                voice.phase_saw = (voice.phase_saw + freq / sr) % 1.0;
                voice.phase_sub = (voice.phase_sub + freq * 0.5 / sr) % 1.0;
                let saw = voice.phase_saw * 2.0 - 1.0;
                let sub = if voice.phase_sub < 0.5 { 1.0 } else { -1.0 };
                let raw = saw * 0.7 + sub * 0.3;
                // One-pole lowpass, brighter with velocity.
                let cutoff = 800.0 + voice.velocity * 4_000.0;
                let a = 1.0 - (-std::f32::consts::TAU * cutoff / sr).exp();
                voice.lp = crate::clean_sample(voice.lp + a * (raw - voice.lp));
                mix += voice.lp * voice.level * voice.velocity;
            }
            let sample = crate::clean_sample(mix * gain);
            frame[0] = crate::clean_sample(frame[0]) + sample;
            frame[1] = crate::clean_sample(frame[1]) + sample;
        }
        self.voices
            .retain(|v| !(v.stage == Stage::Release && v.level < 0.001));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    #[test]
    fn note_on_sounds_and_release_decays() {
        let sr = 44_100;
        let mut synth = LiveSynth::new(sr);
        let mut silent = vec![0.0f32; 4_096];
        synth.process_block(&mut silent);
        assert!(silent.iter().all(|s| *s == 0.0));

        synth.note_on(69, 100);
        let mut held = vec![0.0f32; sr as usize * 2 / 2];
        synth.process_block(&mut held);
        assert!(held.iter().all(|s| s.is_finite()));
        assert!(rms(&held) > 0.01, "held rms {}", rms(&held));
        assert_eq!(synth.active_voices(), 1);

        synth.note_off(69);
        let mut tail = vec![0.0f32; sr as usize * 2];
        synth.process_block(&mut tail);
        let early = rms(&tail[..8_192]);
        let late = rms(&tail[tail.len() - 8_192..]);
        assert!(late < early * 0.1, "release {early} -> {late}");
        assert_eq!(synth.active_voices(), 0);
    }

    #[test]
    fn polyphony_bend_and_velocity_zero() {
        let mut synth = LiveSynth::new(44_100);
        for pitch in [60u8, 64, 67] {
            synth.note_on(pitch, 90);
        }
        assert_eq!(synth.active_voices(), 3);
        synth.pitch_bend(8191);
        synth.control_change(1, 127);
        let mut out = vec![0.0f32; 8_192];
        synth.process_block(&mut out);
        assert!(out.iter().all(|s| s.is_finite()));
        assert!(rms(&out) > 0.005);
        synth.note_on(60, 0); // velocity 0 == note off
        synth.all_notes_off();
        let mut tail = vec![0.0f32; 44_100 * 2];
        synth.process_block(&mut tail);
        assert_eq!(synth.active_voices(), 0);
    }

    #[test]
    fn sustain_pedal_holds_notes() {
        let mut synth = LiveSynth::new(44_100);
        synth.control_change(64, 127);
        synth.note_on(69, 100);
        let mut out = vec![0.0f32; 8_192];
        synth.process_block(&mut out);
        synth.note_off(69);
        synth.process_block(&mut out);
        assert_eq!(synth.active_voices(), 1);
        // Still at sustain level, not releasing.
        let mut held = vec![0.0f32; 8_192];
        synth.process_block(&mut held);
        assert!(rms(&held) > 0.01);
        synth.control_change(64, 0);
        let mut tail = vec![0.0f32; 44_100 * 2];
        synth.process_block(&mut tail);
        assert_eq!(synth.active_voices(), 0);
    }
}
