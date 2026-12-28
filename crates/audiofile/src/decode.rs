//! Non-WAV audio import: FLAC, MP3, AIFF, Ogg Vorbis, AAC/ALAC (MP4),
//! and Ogg Opus.
//!
//! Decoding uses symphonia (pure Rust, MPL-2.0) for container/codec
//! work; Ogg Opus is demuxed here and decoded with rusty-opus, since
//! symphonia has no Opus decoder. Native WAV decoding stays first so
//! loop metadata is preserved.

use crate::{read_wav, Wav};
use std::io::Cursor;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Extensions the Explorer/import path can offer.
pub fn supported_import_extensions() -> &'static [&'static str] {
    &[
        "wav", "wave", "flac", "mp3", "aif", "aiff", "ogg", "oga", "opus", "m4a", "mp4", "aac",
    ]
}

/// Decode any supported audio file from bytes. `hint_ext` is the file
/// extension without the dot, if known (helps format probing).
pub fn decode_audio(bytes: &[u8], hint_ext: Option<&str>) -> Option<Wav> {
    if bytes.is_empty() {
        return None;
    }
    // Native WAV first: preserves loop metadata.
    if let Ok(wav) = read_wav(bytes) {
        return Some(wav);
    }
    // Ogg Opus: symphonia cannot decode Opus.
    if is_ogg_opus(bytes) {
        if let Some(wav) = decode_ogg_opus(bytes) {
            return Some(wav);
        }
    }
    if bytes.starts_with(b"fLaC") {
        if let Some(wav) = decode_flac(bytes) {
            return Some(wav);
        }
    }
    decode_symphonia(bytes, hint_ext)
}

/// Decode any supported audio file from a path.
pub fn decode_audio_file(path: &std::path::Path) -> Option<Wav> {
    let bytes = std::fs::read(path).ok()?;
    let ext = path.extension().and_then(|e| e.to_str());
    decode_audio(&bytes, ext)
}

/// FLAC via claxon: symphonia's demuxer rejects some valid streams
/// (e.g. flacenc output without a seek table).
fn decode_flac(bytes: &[u8]) -> Option<Wav> {
    let mut reader = claxon::FlacReader::new(Cursor::new(bytes)).ok()?;
    let info = reader.streaminfo();
    let scale = 1.0 / (1i64 << (info.bits_per_sample - 1)) as f32;
    let mut samples = Vec::new();
    for sample in reader.samples() {
        samples.push(sample.ok()? as f32 * scale);
    }
    if samples.is_empty() || info.channels == 0 {
        return None;
    }
    Some(Wav {
        sample_rate: info.sample_rate,
        channels: info.channels as u16,
        samples,
        loop_meta: None,
    })
}

fn decode_symphonia(bytes: &[u8], hint_ext: Option<&str>) -> Option<Wav> {
    let mut hint = Hint::new();
    if let Some(ext) = hint_ext {
        hint.with_extension(ext.trim_start_matches('.'));
    }
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes.to_vec())), Default::default());
    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .ok()?;
    let track = format.default_track(TrackType::Audio)?;
    let track_id = track.id;
    let params = track.codec_params.as_ref()?.audio()?;
    let mut sample_rate = params.sample_rate.unwrap_or(44_100);
    let mut channels = params
        .channels
        .as_ref()
        .map(|c| c.count() as u16)
        .unwrap_or(2);
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .ok()?;
    let mut samples: Vec<f32> = Vec::new();
    let mut chunk: Vec<f32> = Vec::new();
    while let Ok(Some(packet)) = format.next_packet() {
        if packet.track_id != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(buf) => {
                sample_rate = buf.spec().rate();
                channels = buf.spec().channels().count() as u16;
                chunk.resize(buf.samples_interleaved(), 0.0);
                buf.copy_to_slice_interleaved(&mut chunk);
                samples.extend_from_slice(&chunk);
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => continue,
            Err(_) => break,
        }
    }
    if samples.is_empty() || channels == 0 {
        return None;
    }
    let ch = channels as usize;
    samples.truncate(samples.len() / ch * ch);
    Some(Wav {
        sample_rate,
        channels,
        samples,
        loop_meta: None,
    })
}

fn is_ogg_opus(bytes: &[u8]) -> bool {
    bytes.len() > 64
        && &bytes[0..4] == b"OggS"
        && bytes[..bytes.len().min(128)]
            .windows(8)
            .any(|w| w == b"OpusHead")
}

/// Minimal Ogg demux + rusty-opus decode. Output is 48 kHz (Opus
/// native); pre-skip and end-granule trimming applied.
fn decode_ogg_opus(bytes: &[u8]) -> Option<Wav> {
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
    let mut channels: usize = 2;
    let mut preskip: usize = 0;
    let mut end_granule: Option<u64> = None;
    let mut pos = 0usize;
    while pos + 27 <= bytes.len() {
        if &bytes[pos..pos + 4] != b"OggS" {
            // Resync to next page.
            match bytes[pos + 1..].windows(4).position(|w| w == b"OggS") {
                Some(off) => {
                    pos += 1 + off;
                    continue;
                }
                None => break,
            }
        }
        let header_type = bytes[pos + 5];
        let granule = u64::from_le_bytes(bytes[pos + 6..pos + 14].try_into().ok()?);
        let n_segments = bytes[pos + 26] as usize;
        let seg_table = pos + 27;
        if seg_table + n_segments > bytes.len() {
            break;
        }
        let mut data = seg_table + n_segments;
        for i in 0..n_segments {
            let seg_len = bytes[seg_table + i] as usize;
            if data + seg_len > bytes.len() {
                return finish_opus(packets, channels, preskip, end_granule);
            }
            current.extend_from_slice(&bytes[data..data + seg_len]);
            data += seg_len;
            if seg_len < 255 {
                packets.push(std::mem::take(&mut current));
            }
        }
        if header_type & 0x04 != 0 && granule != u64::MAX {
            end_granule = Some(granule);
        }
        pos = data;
    }
    // Header packet carries channel count and pre-skip.
    if let Some(head) = packets.first() {
        if head.len() >= 12 && &head[0..8] == b"OpusHead" {
            channels = (head[9] as usize).clamp(1, 2);
            preskip = u16::from_le_bytes([head[10], head[11]]) as usize;
        }
    }
    finish_opus(packets, channels, preskip, end_granule)
}

fn finish_opus(
    packets: Vec<Vec<u8>>,
    channels: usize,
    preskip: usize,
    end_granule: Option<u64>,
) -> Option<Wav> {
    let mut decoder = rusty_opus::OpusDecoder::new(48_000, channels).ok()?;
    let mut samples: Vec<f32> = Vec::new();
    for packet in packets.iter().skip(1) {
        if packet.starts_with(b"OpusTags") {
            continue;
        }
        // Max Opus frame: 120 ms = 5760 samples/channel at 48 kHz.
        let mut out = vec![0.0f32; 5760 * channels];
        match decoder.decode(packet, 5760, &mut out) {
            Ok(frames) => samples.extend_from_slice(&out[..frames * channels]),
            Err(_) => continue,
        }
    }
    if samples.is_empty() {
        return None;
    }
    // Trim pre-skip, then to end granule (which counts from stream
    // start including pre-skip).
    let skip = (preskip * channels).min(samples.len());
    samples.drain(..skip);
    if let Some(granule) = end_granule {
        let wanted = (granule as usize).saturating_sub(preskip) * channels;
        if wanted > 0 && wanted < samples.len() {
            samples.truncate(wanted);
        }
    }
    Some(Wav {
        sample_rate: 48_000,
        channels: channels as u16,
        samples,
        loop_meta: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{write_aiff, write_flac, write_mp3, write_opus, write_wav};

    fn tone(seconds: f32, sr: u32) -> Vec<f32> {
        let frames = (seconds * sr as f32) as usize;
        (0..frames)
            .flat_map(|i| {
                let v = (2.0 * std::f32::consts::PI * 440.0 * i as f32 / sr as f32).sin() * 0.5;
                [v, v]
            })
            .collect()
    }

    fn energy(wav: &Wav) -> f32 {
        wav.samples.iter().map(|s| s * s).sum::<f32>() / wav.samples.len().max(1) as f32
    }

    #[test]
    fn flac_roundtrip() {
        let bytes = write_flac(&tone(1.0, 44_100), 44_100).unwrap();
        let wav = decode_audio(&bytes, Some("flac")).expect("flac decodes");
        assert_eq!(wav.sample_rate, 44_100);
        assert!((wav.duration_seconds() - 1.0).abs() < 0.05);
        assert!(energy(&wav) > 0.01);
    }

    #[test]
    fn mp3_roundtrip() {
        let bytes = write_mp3(&tone(1.0, 44_100), 44_100, 128).unwrap();
        let wav = decode_audio(&bytes, Some("mp3")).expect("mp3 decodes");
        assert!((wav.duration_seconds() - 1.0).abs() < 0.15);
        assert!(energy(&wav) > 0.005);
    }

    #[test]
    fn aiff_roundtrip() {
        let bytes = write_aiff(&tone(0.5, 44_100), 44_100, 2);
        let wav = decode_audio(&bytes, Some("aiff")).expect("aiff decodes");
        assert_eq!(wav.channels, 2);
        assert!((wav.duration_seconds() - 0.5).abs() < 0.02);
        assert!(energy(&wav) > 0.01);
    }

    #[test]
    fn opus_roundtrip() {
        let bytes = write_opus(&tone(1.0, 44_100), 44_100).unwrap();
        let wav = decode_audio(&bytes, Some("opus")).expect("opus decodes");
        assert_eq!(wav.sample_rate, 48_000);
        assert!((wav.duration_seconds() - 1.0).abs() < 0.1);
        assert!(energy(&wav) > 0.005);
    }

    #[test]
    fn wav_still_native() {
        let src = Wav {
            sample_rate: 44_100,
            channels: 2,
            samples: tone(0.25, 44_100),
            loop_meta: None,
        };
        let wav = decode_audio(&write_wav(&src), Some("wav")).unwrap();
        assert_eq!(wav.frames(), src.frames());
    }

    #[test]
    fn garbage_is_none() {
        assert!(decode_audio(b"not audio at all, just text........", Some("flac")).is_none());
        assert!(decode_audio(&[], None).is_none());
        assert!(decode_audio(&[0u8; 256], None).is_none());
    }

    #[test]
    fn extensions_listed() {
        let exts = supported_import_extensions();
        for e in ["wav", "flac", "mp3", "aiff", "opus", "ogg"] {
            assert!(exts.contains(&e));
        }
    }
}
