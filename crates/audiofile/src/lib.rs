//! WAV decode/encode and the loop-tagged-WAV loop-metadata chunk.
//!
//! Pure Rust, no dependencies beyond `core`. Decodes PCM 16/24-bit and
//! IEEE float32 (including WAVE_FORMAT_EXTENSIBLE wrappers), encodes
//! PCM16 and PCM24. The loop-metadata chunk is the community-documented 24-byte form:
//! type flags, root note, beat count, meter, original tempo. The two
//! undocumented fields in the middle are preserved verbatim via
//! [`LoopChunk::reserved`] so files round-trip until black-box captures
//! from build 237 settle what they mean.

pub mod analysis;
pub mod decode;
pub use decode::{decode_audio, decode_audio_file, supported_import_extensions};

use alkali_core::{LoopMeta, TrackType};

#[derive(Debug, Clone, PartialEq)]
pub struct Wav {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved samples, normalised to -1.0..=1.0.
    pub samples: Vec<f32>,
    pub loop_meta: Option<LoopChunk>,
}

impl Wav {
    pub fn frames(&self) -> usize {
        if self.channels == 0 {
            0
        } else {
            self.samples.len() / self.channels as usize
        }
    }
    pub fn duration_seconds(&self) -> f64 {
        if self.sample_rate == 0 {
            0.0
        } else {
            self.frames() as f64 / self.sample_rate as f64
        }
    }
}

/// The loop-metadata chunk: the core model plus the undocumented bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LoopChunk {
    pub meta: LoopMeta,
    /// Raw type-flags word. Bit 0 set = one-shot (documented). Other
    /// bits are preserved, not interpreted, pending black-box captures
    /// (e.g. how beat-mapped files are flagged).
    pub type_flags: u32,
    /// Bytes 6..12: an i16 and an f32 whose meaning is undocumented.
    pub reserved: [u8; 6],
}

impl LoopChunk {
    pub fn new(meta: LoopMeta) -> Self {
        let mut type_flags = match meta.track_type {
            TrackType::OneShot => 1,
            _ => 0,
        };
        if meta.root_note.is_some() {
            type_flags |= 0x02;
        }
        // Reserved u16 defaults to 0x8000 in real files.
        Self {
            meta,
            type_flags,
            reserved: [0x00, 0x80, 0, 0, 0, 0],
        }
    }

    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 24 {
            return None;
        }
        let type_flags = u32::from_le_bytes(bytes[0..4].try_into().ok()?);
        let root = i16::from_le_bytes(bytes[4..6].try_into().ok()?);
        let mut reserved = [0u8; 6];
        reserved.copy_from_slice(&bytes[6..12]);
        let beats = u32::from_le_bytes(bytes[12..16].try_into().ok()?);
        // Byte-verified layout: denominator first, then numerator.
        let meter_den = u16::from_le_bytes(bytes[16..18].try_into().ok()?);
        let meter_num = u16::from_le_bytes(bytes[18..20].try_into().ok()?);
        let tempo = f32::from_le_bytes(bytes[20..24].try_into().ok()?);
        Some(Self {
            meta: LoopMeta {
                track_type: if type_flags & 1 != 0 {
                    TrackType::OneShot
                } else {
                    TrackType::Loop
                },
                // Root note only counts when flag bit 1 is set; otherwise
                // the stored value is a default (0x3c), not a real root.
                root_note: if type_flags & 0x02 != 0 && (0..=127).contains(&root) {
                    Some(root as u8)
                } else {
                    None
                },
                beats: beats as f64,
                meter_num: meter_num.min(255) as u8,
                meter_den: meter_den.min(255) as u8,
                tempo: tempo as f64,
            },
            type_flags,
            reserved,
        })
    }

    fn encode(&self) -> [u8; 24] {
        let mut b = [0u8; 24];
        b[0..4].copy_from_slice(&self.type_flags.to_le_bytes());
        let root: i16 = self.meta.root_note.map(|n| n as i16).unwrap_or(0x3c);
        b[4..6].copy_from_slice(&root.to_le_bytes());
        b[6..12].copy_from_slice(&self.reserved);
        b[12..16].copy_from_slice(&(self.meta.beats.round().max(0.0) as u32).to_le_bytes());
        b[16..18].copy_from_slice(&(self.meta.meter_den as u16).to_le_bytes());
        b[18..20].copy_from_slice(&(self.meta.meter_num as u16).to_le_bytes());
        b[20..24].copy_from_slice(&(self.meta.tempo as f32).to_le_bytes());
        b
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WavError {
    NotRiffWave,
    MissingFmt,
    MissingData,
    UnsupportedFormat { format: u16, bits: u16 },
    Truncated,
}

impl std::fmt::Display for WavError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotRiffWave => write!(f, "not a RIFF/WAVE file"),
            Self::MissingFmt => write!(f, "missing fmt chunk"),
            Self::MissingData => write!(f, "missing data chunk"),
            Self::UnsupportedFormat { format, bits } => {
                write!(f, "unsupported WAV format {format} at {bits} bits")
            }
            Self::Truncated => write!(f, "file is truncated"),
        }
    }
}
impl std::error::Error for WavError {}

fn u16le(b: &[u8]) -> u16 {
    u16::from_le_bytes([b[0], b[1]])
}
fn u32le(b: &[u8]) -> u32 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]])
}

pub fn read_wav(bytes: &[u8]) -> Result<Wav, WavError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(WavError::NotRiffWave);
    }
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    let mut loop_meta = None;
    let mut pos = 12usize;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size = u32le(&bytes[pos + 4..pos + 8]) as usize;
        let start = pos + 8;
        let end = start.saturating_add(size);
        if end > bytes.len() {
            return Err(WavError::Truncated);
        }
        let chunk = &bytes[start..end];
        match id {
            b"fmt " => {
                if chunk.len() < 16 {
                    return Err(WavError::Truncated);
                }
                let mut format = u16le(&chunk[0..2]);
                if format == 0xFFFE && chunk.len() >= 40 {
                    format = u16le(&chunk[24..26]);
                }
                fmt = Some((
                    format,
                    u16le(&chunk[2..4]),
                    u32le(&chunk[4..8]),
                    u16le(&chunk[14..16]),
                ));
            }
            b"data" => data = Some(chunk),
            b"acid" => loop_meta = LoopChunk::parse(chunk),
            _ => {}
        }
        pos = end + (size & 1);
    }
    let (format, channels, sample_rate, bits) = fmt.ok_or(WavError::MissingFmt)?;
    let data = data.ok_or(WavError::MissingData)?;
    if channels == 0 {
        return Err(WavError::UnsupportedFormat { format, bits });
    }
    let samples: Vec<f32> = match (format, bits) {
        (1, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| i16::from_le_bytes([c[0], c[1]]) as f32 / 32768.0)
            .collect(),
        (1, 24) => data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|c| (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0)
            .collect(),
        (3, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| f32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
        _ => return Err(WavError::UnsupportedFormat { format, bits }),
    };
    Ok(Wav {
        sample_rate,
        channels,
        samples,
        loop_meta,
    })
}

/// Encode as PCM16 WAV, loop-metadata chunk (if any) before `data`.
pub fn write_wav(wav: &Wav) -> Vec<u8> {
    let data_len = wav.samples.len() * 2;
    let meta_len = if wav.loop_meta.is_some() { 8 + 24 } else { 0 };
    let riff_len = 4 + (8 + 16) + meta_len + (8 + data_len + (data_len & 1));
    let mut out = Vec::with_capacity(8 + riff_len);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(riff_len as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&wav.channels.to_le_bytes());
    out.extend_from_slice(&wav.sample_rate.to_le_bytes());
    out.extend_from_slice(&(wav.sample_rate * wav.channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(wav.channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    if let Some(chunk) = &wav.loop_meta {
        out.extend_from_slice(b"acid");
        out.extend_from_slice(&24u32.to_le_bytes());
        out.extend_from_slice(&chunk.encode());
    }
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in &wav.samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
    }
    if data_len & 1 == 1 {
        out.push(0);
    }
    out
}

/// Encode interleaved f32 as 24-bit PCM WAV, clamping samples to -1.0..=1.0.
/// Returns empty for zero channels. Trailing partial frame is dropped.
pub fn write_wav24(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<u8> {
    if channels == 0 {
        return Vec::new();
    }
    let sample_count = (samples.len() / channels as usize) * channels as usize;
    let data_len = sample_count * 3;
    let pad = data_len & 1;
    let mut out = Vec::with_capacity(44 + data_len + pad);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data_len + pad) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 3).to_le_bytes());
    out.extend_from_slice(&(channels * 3).to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data_len as u32).to_le_bytes());
    for s in &samples[..sample_count] {
        let v = (s.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32;
        out.extend_from_slice(&v.to_le_bytes()[..3]);
    }
    if pad == 1 {
        out.push(0);
    }
    out
}

/// Encode interleaved stereo f32 as 16-bit FLAC (pure Rust, flacenc).
pub fn write_flac(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    use flacenc::component::BitRepr;
    use flacenc::error::Verify;
    let pcm: Vec<i32> = samples
        .iter()
        .map(|s| (s.clamp(-1.0, 1.0) * 32767.0) as i32)
        .collect();
    let config = flacenc::config::Encoder::default()
        .into_verified()
        .map_err(|e| format!("{e:?}"))?;
    let source = flacenc::source::MemSource::from_samples(&pcm, 2, 16, sample_rate as usize);
    let stream = flacenc::encode_with_fixed_block_size(&config, source, 4096)
        .map_err(|e| format!("{e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    let _ = stream.write(&mut sink);
    Ok(sink.as_slice().to_vec())
}

/// Encode interleaved stereo f32 as MP3 (pure Rust, rusty_mp3).
pub fn write_mp3(samples: &[f32], sample_rate: u32, bitrate_kbps: u32) -> Result<Vec<u8>, String> {
    let mut encoder = rusty_mp3::Mp3Encoder::new(rusty_mp3::Mp3EncoderConfig {
        bitrate_kbps,
        vbr_quality: None,
    });
    encoder
        .push_pcm_f32(samples, 2, sample_rate)
        .map_err(|e| format!("{e:?}"))?;
    encoder.finish();
    let mut out = Vec::new();
    while let Ok(packet) = encoder.next_packet() {
        out.extend(packet);
    }
    Ok(out)
}

/// Write interleaved multi-channel f32 as 16-bit WAV (e.g. 5.1 = 6ch,
/// channel order L R C LFE Ls Rs).
pub fn write_wav_multichannel(samples: &[f32], channels: u16, sample_rate: u32) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&(sample_rate * channels as u32 * 2).to_le_bytes());
    out.extend_from_slice(&(channels * 2).to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

fn ogg_crc(data: &[u8]) -> u32 {
    // Ogg CRC-32 (poly 0x04c11db7, no reflection).
    let mut crc = 0u32;
    for &b in data {
        crc ^= (b as u32) << 24;
        for _ in 0..8 {
            crc = if crc & 0x8000_0000 != 0 {
                (crc << 1) ^ 0x04c1_1db7
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn ogg_page(serial: u32, seq: u32, granule: u64, header_type: u8, packets: &[&[u8]]) -> Vec<u8> {
    let mut segments = Vec::new();
    let mut body = Vec::new();
    for packet in packets {
        let mut remaining = packet.len();
        loop {
            let take = remaining.min(255);
            segments.push(take as u8);
            remaining -= take;
            if take < 255 {
                break;
            }
        }
        body.extend_from_slice(packet);
    }
    let mut page = Vec::new();
    page.extend_from_slice(b"OggS");
    page.push(0);
    page.push(header_type);
    page.extend_from_slice(&granule.to_le_bytes());
    page.extend_from_slice(&serial.to_le_bytes());
    page.extend_from_slice(&seq.to_le_bytes());
    page.extend_from_slice(&[0, 0, 0, 0]); // CRC placeholder
    page.push(segments.len() as u8);
    page.extend_from_slice(&segments);
    page.extend_from_slice(&body);
    let crc = ogg_crc(&page);
    page[22..26].copy_from_slice(&crc.to_le_bytes());
    page
}

/// Encode interleaved stereo f32 as Ogg Opus (pure Rust, rusty-opus).
/// Input is resampled to 48 kHz by linear interpolation if needed.
pub fn write_opus(samples: &[f32], sample_rate: u32) -> Result<Vec<u8>, String> {
    let pcm48: Vec<f32> = if sample_rate == 48_000 {
        samples.to_vec()
    } else {
        let frames = samples.len() / 2;
        let out_frames = (frames as f64 * 48_000.0 / sample_rate as f64) as usize;
        let mut out = vec![0.0f32; out_frames * 2];
        for f in 0..out_frames {
            let src = f as f64 * sample_rate as f64 / 48_000.0;
            let i0 = (src as usize).min(frames.saturating_sub(1));
            let frac = (src - src.floor()) as f32;
            let i1 = (i0 + 1).min(frames.saturating_sub(1));
            for ch in 0..2 {
                out[f * 2 + ch] = samples[i0 * 2 + ch] * (1.0 - frac) + samples[i1 * 2 + ch] * frac;
            }
        }
        out
    };
    let mut encoder = rusty_opus::OpusEncoder::new(48_000, 2, rusty_opus::Application::Audio)
        .map_err(|e| format!("{e:?}"))?;
    let serial = 0x414c_4b41u32;
    let mut out = Vec::new();
    let mut head = Vec::new();
    head.extend_from_slice(b"OpusHead");
    head.push(1); // version
    head.push(2); // channels
    head.extend_from_slice(&312u16.to_le_bytes()); // pre-skip
    head.extend_from_slice(&sample_rate.to_le_bytes());
    head.extend_from_slice(&0i16.to_le_bytes()); // gain
    head.push(0); // mapping family
    out.extend(ogg_page(serial, 0, 0, 0x02, &[&head]));
    let mut tags = Vec::new();
    tags.extend_from_slice(b"OpusTags");
    tags.extend_from_slice(&6u32.to_le_bytes());
    tags.extend_from_slice(b"Alkali");
    tags.extend_from_slice(&0u32.to_le_bytes());
    out.extend(ogg_page(serial, 1, 0, 0x00, &[&tags]));

    let frame = 960usize; // 20ms at 48k
    let total_frames = pcm48.len() / 2;
    let mut seq = 2u32;
    let mut pos = 0usize;
    let mut packet_buf = vec![0u8; 4000];
    while pos < total_frames {
        let mut chunk = vec![0.0f32; frame * 2];
        let n = frame.min(total_frames - pos);
        chunk[..n * 2].copy_from_slice(&pcm48[pos * 2..(pos + n) * 2]);
        let len = encoder
            .encode(&chunk, frame, &mut packet_buf)
            .map_err(|e| format!("{e:?}"))?;
        pos += frame;
        let granule = (pos as u64).min(total_frames as u64) + 312;
        let last = pos >= total_frames;
        out.extend(ogg_page(
            serial,
            seq,
            granule,
            if last { 0x04 } else { 0x00 },
            &[&packet_buf[..len]],
        ));
        seq += 1;
    }
    Ok(out)
}

/// Write AIFF (16-bit big-endian PCM, FORM/COMM/SSND).
pub fn write_aiff(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<u8> {
    if channels == 0 {
        return Vec::new();
    }
    let frames = (samples.len() / channels as usize) as u32;
    let data_len = frames * channels as u32 * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"FORM");
    out.extend((4 + 8 + 18 + 8 + 8 + data_len).to_be_bytes());
    out.extend_from_slice(b"AIFF");
    out.extend_from_slice(b"COMM");
    out.extend(18u32.to_be_bytes());
    out.extend(channels.to_be_bytes());
    out.extend(frames.to_be_bytes());
    out.extend(16u16.to_be_bytes());
    // 80-bit extended sample rate
    let rate = sample_rate as f64;
    let exp = rate.log2().floor() as i32;
    let mantissa = (rate / 2f64.powi(exp - 63)) as u64;
    out.extend(((exp + 16383) as u16).to_be_bytes());
    out.extend(mantissa.to_be_bytes());
    out.extend_from_slice(b"SSND");
    out.extend((data_len + 8).to_be_bytes());
    out.extend(0u32.to_be_bytes()); // offset
    out.extend(0u32.to_be_bytes()); // block size
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_be_bytes());
    }
    out
}

/// Peak, RMS-based loudness estimate (LUFS-ish, ungated) and TPDF dither.
pub fn peak_dbfs(samples: &[f32]) -> f32 {
    let peak = samples.iter().fold(0.0f32, |a, s| a.max(s.abs()));
    20.0 * peak.max(1e-9).log10()
}
pub fn loudness_lufs_approx(samples: &[f32]) -> f32 {
    if samples.is_empty() {
        return -70.0;
    }
    let mean_sq = samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32;
    -0.691 + 10.0 * mean_sq.max(1e-12).log10()
}
pub fn dither_tpdf(samples: &mut [f32], seed: &mut u64) {
    for s in samples.iter_mut() {
        let mut next = || {
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed >> 40) as f32 / (1u64 << 24) as f32 - 0.5
        };
        *s += (next() + next()) / 32768.0;
    }
}

/// BWF bext chunk writer: WAV with Broadcast Wave extension chunk.
pub fn write_bwf(samples: &[f32], sample_rate: u32, description: &str) -> Vec<u8> {
    let wav = Wav {
        sample_rate,
        channels: 2,
        samples: samples.to_vec(),
        loop_meta: None,
    };
    let base = write_wav(&wav);
    // Insert bext before data chunk: find "data"
    let Some(pos) = base.windows(4).position(|w| w == b"data") else {
        return base;
    };
    let mut bext = vec![0u8; 602];
    let desc = description.as_bytes();
    bext[..desc.len().min(256)].copy_from_slice(&desc[..desc.len().min(256)]);
    bext[346..348].copy_from_slice(&1u16.to_le_bytes()); // version
    let mut out = Vec::new();
    out.extend_from_slice(&base[..pos]);
    out.extend_from_slice(b"bext");
    out.extend((bext.len() as u32).to_le_bytes());
    out.extend_from_slice(&bext);
    out.extend_from_slice(&base[pos..]);
    let riff_size = (out.len() - 8) as u32;
    out[4..8].copy_from_slice(&riff_size.to_le_bytes());
    out
}

/// RF64 WAV (ds64 chunk) for >4GB renders.
pub fn write_rf64(samples: &[f32], sample_rate: u32) -> Vec<u8> {
    let data_len = samples.len() as u64 * 2;
    let mut out = Vec::new();
    out.extend_from_slice(b"RF64");
    out.extend(0xffffffffu32.to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"ds64");
    out.extend(28u32.to_le_bytes());
    out.extend((72 + data_len).to_le_bytes()); // riff size 64
    out.extend(data_len.to_le_bytes());
    out.extend(((samples.len() / 2) as u64).to_le_bytes()); // sample count
    out.extend(0u32.to_le_bytes()); // table length
    out.extend_from_slice(b"fmt ");
    out.extend(16u32.to_le_bytes());
    out.extend(1u16.to_le_bytes());
    out.extend(2u16.to_le_bytes());
    out.extend(sample_rate.to_le_bytes());
    out.extend((sample_rate * 4).to_le_bytes());
    out.extend(4u16.to_le_bytes());
    out.extend(16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend(0xffffffffu32.to_le_bytes());
    for s in samples {
        out.extend(((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bass_loop() -> Wav {
        Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: vec![0.0, 0.5, -0.5, 1.0, -1.0, 0.25],
            loop_meta: Some(LoopChunk::new(LoopMeta {
                track_type: TrackType::Loop,
                root_note: Some(45),
                beats: 8.0,
                meter_num: 4,
                meter_den: 4,
                tempo: 126.0,
            })),
        }
    }

    #[test]
    fn loop_tagged_wav_round_trips() {
        let wav = bass_loop();
        let bytes = write_wav(&wav);
        assert!(bytes.windows(4).any(|w| w == b"acid"));
        let back = read_wav(&bytes).unwrap();
        assert_eq!(
            (back.sample_rate, back.channels, back.frames()),
            (44_100, 2, 3)
        );
        let meta = back.loop_meta.unwrap().meta;
        assert_eq!(meta.track_type, TrackType::Loop);
        assert_eq!(meta.root_note, Some(45));
        assert_eq!(meta.beats, 8.0);
        assert_eq!((meta.meter_num, meta.meter_den), (4, 4));
        assert_eq!(meta.tempo, 126.0);
        for (a, b) in wav.samples.iter().zip(&back.samples) {
            assert!((a - b).abs() < 1.0 / 32767.0, "{a} vs {b}");
        }
    }

    #[test]
    fn one_shot_and_no_transpose_round_trip() {
        let mut wav = bass_loop();
        wav.loop_meta = Some(LoopChunk::new(LoopMeta {
            track_type: TrackType::OneShot,
            root_note: None,
            beats: 0.0,
            meter_num: 4,
            meter_den: 4,
            tempo: 0.0,
        }));
        let meta = read_wav(&write_wav(&wav)).unwrap().loop_meta.unwrap().meta;
        assert_eq!(meta.track_type, TrackType::OneShot);
        assert_eq!(meta.root_note, None);
    }

    #[test]
    fn decodes_24_bit_and_float() {
        fn build(format: u16, bits: u16, data: &[u8]) -> Vec<u8> {
            let mut b = Vec::new();
            b.extend_from_slice(b"RIFF");
            b.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
            b.extend_from_slice(b"WAVEfmt ");
            b.extend_from_slice(&16u32.to_le_bytes());
            b.extend_from_slice(&format.to_le_bytes());
            b.extend_from_slice(&1u16.to_le_bytes());
            b.extend_from_slice(&48_000u32.to_le_bytes());
            b.extend_from_slice(&48_000u32.to_le_bytes());
            b.extend_from_slice(&4u16.to_le_bytes());
            b.extend_from_slice(&bits.to_le_bytes());
            b.extend_from_slice(b"data");
            b.extend_from_slice(&(data.len() as u32).to_le_bytes());
            b.extend_from_slice(data);
            b
        }
        let w = read_wav(&build(1, 24, &[0x00, 0x00, 0x40])).unwrap();
        assert!((w.samples[0] - 0.5).abs() < 1e-6);
        assert!(w.loop_meta.is_none());
        let w = read_wav(&build(3, 32, &(-0.25f32).to_le_bytes())).unwrap();
        assert_eq!(w.samples[0], -0.25);
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(read_wav(b"nope").unwrap_err(), WavError::NotRiffWave);
        assert_eq!(read_wav(&[]).unwrap_err(), WavError::NotRiffWave);
    }
}
