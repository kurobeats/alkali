//! Non-WAV audio import: FLAC, MP3, AIFF, Ogg Vorbis, AAC/ALAC (MP4),
//! and Ogg Opus.
//!
//! Decoding uses symphonia (pure Rust, MPL-2.0) for container/codec
//! work; Ogg Opus is demuxed here and decoded with rusty-opus, since
//! symphonia has no Opus decoder. Native WAV decoding stays first so
//! loop metadata is preserved.

use crate::{decoded_size_limit_message, decoded_size_ok, read_wav, Wav, WavError};

/// Why a decode failed. `TooLarge` is kept distinct from
/// `Unsupported` so callers can tell the user the file was
/// rejected by the decoded-size cap (see
/// [`crate::MAX_DECODED_SAMPLES`]) instead of a bare "cannot load".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// Not a supported/corrupt audio file.
    Unsupported,
    /// Decoded size would exceed the cap; rejected before the
    /// oversized buffer was allocated.
    TooLarge,
}

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsupported => write!(f, "unsupported or corrupt audio file"),
            Self::TooLarge => write!(f, "{}", decoded_size_limit_message()),
        }
    }
}
impl std::error::Error for DecodeError {}

use std::io::Cursor;
use symphonia::core::codecs::audio::AudioDecoderOptions;
use symphonia::core::errors::Error;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;

/// Largest encoded file `try_decode_audio_file` will read into
/// memory. Decoded output is capped far below this; the input
/// bound only stops a multi-gigabyte file being slurped whole
/// before any header check can run. 4 GiB still admits a float32
/// WAV at the full decoded cap.
pub const MAX_ENCODED_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Extensions the Explorer/import path can offer.
pub fn supported_import_extensions() -> &'static [&'static str] {
    &[
        "wav", "wave", "flac", "mp3", "aif", "aiff", "ogg", "oga", "opus", "m4a", "mp4", "aac",
    ]
}

/// Decode any supported audio file from bytes. `hint_ext` is the file
/// extension without the dot, if known (helps format probing).
/// `None` covers both unsupported/corrupt input and the
/// decoded-size cap; use [`try_decode_audio`] to tell them apart.
pub fn decode_audio(bytes: &[u8], hint_ext: Option<&str>) -> Option<Wav> {
    try_decode_audio(bytes, hint_ext).ok()
}

/// [`decode_audio`] with the failure reason preserved. The
/// decoded-size cap is enforced on every path: header-declared
/// lengths are checked up front where the format carries them,
/// and the sample buffer is checked as it grows everywhere else,
/// so a decompression bomb is rejected instead of OOMing.
pub fn try_decode_audio(bytes: &[u8], hint_ext: Option<&str>) -> Result<Wav, DecodeError> {
    if bytes.is_empty() {
        return Err(DecodeError::Unsupported);
    }
    // Native WAV first: preserves loop metadata. A WAV rejected
    // only for size must not fall through and be re-decoded (and
    // re-allocated) by the general decoder.
    match read_wav(bytes) {
        Ok(wav) => return Ok(wav),
        Err(WavError::TooLarge) => return Err(DecodeError::TooLarge),
        Err(_) => {}
    }
    // Ogg Opus: symphonia cannot decode Opus.
    if is_ogg_opus(bytes) {
        match decode_ogg_opus(bytes) {
            Ok(wav) => return Ok(wav),
            Err(DecodeError::TooLarge) => return Err(DecodeError::TooLarge),
            Err(DecodeError::Unsupported) => {}
        }
    }
    if bytes.starts_with(b"fLaC") {
        match decode_flac(bytes) {
            Ok(wav) => return Ok(wav),
            Err(DecodeError::TooLarge) => return Err(DecodeError::TooLarge),
            Err(DecodeError::Unsupported) => {}
        }
    }
    decode_symphonia(bytes, hint_ext)
}

/// Decode any supported audio file from a path.
pub fn decode_audio_file(path: &std::path::Path) -> Option<Wav> {
    try_decode_audio_file(path).ok()
}

/// [`decode_audio_file`] with the failure reason preserved.
/// Regular files only, and the encoded size is bounded before
/// reading (see `max_encoded_bytes`).
pub fn try_decode_audio_file(path: &std::path::Path) -> Result<Wav, DecodeError> {
    let meta = std::fs::metadata(path).map_err(|_| DecodeError::Unsupported)?;
    if !meta.is_file() {
        return Err(DecodeError::Unsupported);
    }
    if meta.len() > crate::max_encoded_bytes() {
        return Err(DecodeError::TooLarge);
    }
    let bytes = std::fs::read(path).map_err(|_| DecodeError::Unsupported)?;
    let ext = path.extension().and_then(|e| e.to_str());
    try_decode_audio(&bytes, ext)
}

/// FLAC via claxon: symphonia's demuxer rejects some valid streams
/// (e.g. flacenc output without a seek table).
fn decode_flac(bytes: &[u8]) -> Result<Wav, DecodeError> {
    let mut reader =
        claxon::FlacReader::new(Cursor::new(bytes)).map_err(|_| DecodeError::Unsupported)?;
    let info = reader.streaminfo();
    // Corrupt STREAMINFO: bits 0 underflowed the shift below.
    if !(4..=32).contains(&info.bits_per_sample)
        || info.channels == 0
        || info.channels > 8
        || info.sample_rate == 0
    {
        return Err(DecodeError::Unsupported);
    }
    // STREAMINFO total (inter-channel samples) when present:
    // reject a bomb from its header, before decoding any frame.
    // Absent/zero means unknown, so the growth check below is
    // the backstop either way (headers can lie low, too).
    if let Some(total_frames) = info.samples.filter(|&n| n > 0) {
        let total = total_frames.saturating_mul(info.channels as u64);
        if !decoded_size_ok(total, info.channels, info.sample_rate) {
            return Err(DecodeError::TooLarge);
        }
    }
    let scale = 1.0 / (1i64 << (info.bits_per_sample - 1)) as f32;
    let mut samples = Vec::new();
    for sample in reader.samples() {
        let sample = sample.map_err(|_| DecodeError::Unsupported)?;
        if !decoded_size_ok(samples.len() as u64 + 1, info.channels, info.sample_rate) {
            return Err(DecodeError::TooLarge);
        }
        samples.push(sample as f32 * scale);
    }
    if samples.is_empty() {
        return Err(DecodeError::Unsupported);
    }
    Ok(Wav {
        sample_rate: info.sample_rate,
        channels: info.channels as u16,
        samples,
        loop_meta: None,
    })
}

fn decode_symphonia(bytes: &[u8], hint_ext: Option<&str>) -> Result<Wav, DecodeError> {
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
        .map_err(|_| DecodeError::Unsupported)?;
    let track = format
        .default_track(TrackType::Audio)
        .ok_or(DecodeError::Unsupported)?;
    let track_id = track.id;
    let declared_frames = track.num_frames;
    let params = track
        .codec_params
        .as_ref()
        .and_then(|p| p.audio())
        .ok_or(DecodeError::Unsupported)?;
    let mut sample_rate = params.sample_rate.unwrap_or(44_100);
    let mut channels = params
        .channels
        .as_ref()
        .map(|c| c.count() as u16)
        .unwrap_or(2);
    // Container-declared frame count, when present: reject a
    // bomb from its header. Absent or lying headers are caught
    // by the per-packet growth check below.
    if let Some(frames) = declared_frames.filter(|&n| n > 0) {
        let total = frames.saturating_mul(channels as u64);
        if channels > 0 && sample_rate > 0 && !decoded_size_ok(total, channels as u32, sample_rate)
        {
            return Err(DecodeError::TooLarge);
        }
    }
    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(params, &AudioDecoderOptions::default())
        .map_err(|_| DecodeError::Unsupported)?;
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
                // Check before resizing/extending: one packet
                // must not push the buffer past the cap, and a
                // single absurd packet must not be copied either.
                if channels == 0 || sample_rate == 0 {
                    return Err(DecodeError::Unsupported);
                }
                let next = samples.len() as u64 + buf.samples_interleaved() as u64;
                if !decoded_size_ok(next, channels as u32, sample_rate) {
                    return Err(DecodeError::TooLarge);
                }
                chunk.resize(buf.samples_interleaved(), 0.0);
                buf.copy_to_slice_interleaved(&mut chunk);
                samples.extend_from_slice(&chunk);
            }
            Err(Error::DecodeError(_)) | Err(Error::IoError(_)) => continue,
            Err(_) => break,
        }
    }
    if samples.is_empty() || channels == 0 || sample_rate == 0 {
        return Err(DecodeError::Unsupported);
    }
    let ch = channels as usize;
    samples.truncate(samples.len() / ch * ch);
    Ok(Wav {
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
fn decode_ogg_opus(bytes: &[u8]) -> Result<Wav, DecodeError> {
    let mut packets: Vec<Vec<u8>> = Vec::new();
    let mut current: Vec<u8> = Vec::new();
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
        let granule = u64::from_le_bytes(
            bytes[pos + 6..pos + 14]
                .try_into()
                .map_err(|_| DecodeError::Unsupported)?,
        );
        let n_segments = bytes[pos + 26] as usize;
        let seg_table = pos + 27;
        if seg_table + n_segments > bytes.len() {
            break;
        }
        let mut data = seg_table + n_segments;
        for i in 0..n_segments {
            let seg_len = bytes[seg_table + i] as usize;
            if data + seg_len > bytes.len() {
                return finish_opus(packets, end_granule);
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
    finish_opus(packets, end_granule)
}

fn finish_opus(packets: Vec<Vec<u8>>, end_granule: Option<u64>) -> Result<Wav, DecodeError> {
    // Header packet carries channel count and pre-skip. Parsed
    // here (not by the demux loop) so a truncated final page,
    // which returns early, still gets mono/pre-skip right.
    let (mut channels, mut preskip) = (2usize, 0usize);
    if let Some(head) = packets.first() {
        if head.len() >= 12 && &head[0..8] == b"OpusHead" {
            channels = (head[9] as usize).clamp(1, 2);
            preskip = u16::from_le_bytes([head[10], head[11]]) as usize;
        }
    }
    let mut decoder =
        rusty_opus::OpusDecoder::new(48_000, channels).map_err(|_| DecodeError::Unsupported)?;
    let mut samples: Vec<f32> = Vec::new();
    for packet in packets.iter().skip(1) {
        if packet.starts_with(b"OpusTags") {
            continue;
        }
        // Max Opus frame: 120 ms = 5760 samples/channel at 48 kHz.
        let mut out = vec![0.0f32; 5760 * channels];
        match decoder.decode(packet, 5760, &mut out) {
            Ok(frames) => {
                // Growth check before extending. The end granule
                // is deliberately not trusted for this: a corrupt
                // granule on a short stream is tolerated (trim
                // only), so the decoded buffer itself is bounded.
                let next = samples.len() as u64 + (frames * channels) as u64;
                if !decoded_size_ok(next, channels as u32, 48_000) {
                    return Err(DecodeError::TooLarge);
                }
                samples.extend_from_slice(&out[..frames * channels]);
            }
            Err(_) => continue,
        }
    }
    if samples.is_empty() {
        return Err(DecodeError::Unsupported);
    }
    // Trim pre-skip, then to end granule (which counts from stream
    // start including pre-skip).
    let skip = (preskip * channels).min(samples.len());
    samples.drain(..skip);
    if let Some(granule) = end_granule {
        // Corrupt EOS granule (near u64::MAX) overflowed this
        // multiplication and panicked the whole import.
        if let Some(wanted) = (granule as usize)
            .saturating_sub(preskip)
            .checked_mul(channels)
        {
            if wanted > 0 && wanted < samples.len() {
                samples.truncate(wanted);
            }
        }
    }
    Ok(Wav {
        sample_rate: 48_000,
        channels: channels as u16,
        samples,
        loop_meta: None,
    })
}

#[cfg(test)]
mod tests {
    static CAP_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    use super::*;
    use crate::{
        decoded_audio_sample_limit, set_decoded_audio_limit_gb, write_aiff, write_flac, write_mp3,
        write_opus, write_wav, MAX_DECODED_SAMPLES,
    };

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
    fn decoded_size_cap_boundaries() {
        use crate::{MAX_DECODED_SAMPLES, MAX_DECODED_SECONDS};
        let _guard = CAP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Sample-count bound: exactly at the cap fits (mono
        // 48 kHz, so duration is not the binding limit), one
        // sample over does not. No allocation: counts only.
        assert!(decoded_size_ok(MAX_DECODED_SAMPLES as u64, 1, 48_000));
        assert!(!decoded_size_ok(MAX_DECODED_SAMPLES as u64 + 1, 1, 48_000));
        // Duration bound: 4 hours at a low rate fits, past it
        // does not, even with a tiny sample count.
        let four_hours = 8_000 * MAX_DECODED_SECONDS;
        assert!(decoded_size_ok(four_hours, 1, 8_000));
        assert!(!decoded_size_ok(four_hours + 8_000, 1, 8_000));
        // Corrupt geometry never fits.
        assert!(!decoded_size_ok(0, 0, 48_000));
        assert!(!decoded_size_ok(0, 2, 0));
        // Error names the limits so the user can act on it.
        let msg = DecodeError::TooLarge.to_string();
        assert!(msg.contains("too large"), "{msg}");
        assert!(msg.contains("trim or split"), "{msg}");
    }

    #[test]
    fn decoded_cap_is_adjustable_and_restores_default() {
        let _guard = CAP_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        // Default 2 GiB = 1<<29 f32 samples; 1 GiB halves both bounds.
        let at_default = MAX_DECODED_SAMPLES as u64;
        set_decoded_audio_limit_gb(1);
        assert!(!decoded_size_ok(at_default, 1, 48_000));
        assert_eq!(decoded_audio_sample_limit(), (1u64 << 30) / 4);
        assert_eq!(crate::max_encoded_bytes(), 4 * 1024 * 1024 * 1024);
        assert!(decoded_size_limit_message().contains("1 GiB"));
        // 0 = unlimited: headers claiming hundreds of gigabytes fit
        // the check without allocating anything.
        set_decoded_audio_limit_gb(0);
        assert!(decoded_size_ok(1u64 << 40, 1, 48_000));
        set_decoded_audio_limit_gb(2);
        assert!(decoded_size_ok(at_default, 1, 48_000));
        assert_eq!(decoded_audio_sample_limit(), at_default);
        assert!(!decoded_size_ok(at_default + 1, 1, 48_000));
    }

    #[test]
    fn wav_claiming_days_of_audio_is_too_large_not_allocated() {
        // 1 Hz sample rate + 20k mono frames = 5.5 hours in a
        // 40 KB file: the duration cap rejects it from the
        // header arithmetic, and it must not fall through to
        // the general decoder.
        let src = Wav {
            sample_rate: 1,
            channels: 1,
            samples: vec![0.0; 20_000],
            loop_meta: None,
        };
        let bytes = write_wav(&src);
        assert_eq!(read_wav(&bytes).unwrap_err(), WavError::TooLarge);
        assert_eq!(
            try_decode_audio(&bytes, Some("wav")).unwrap_err(),
            DecodeError::TooLarge
        );
        assert!(decode_audio(&bytes, Some("wav")).is_none());
        // Same frames at a real rate decode fine.
        let src = Wav {
            sample_rate: 44_100,
            ..src
        };
        assert!(try_decode_audio(&write_wav(&src), Some("wav")).is_ok());
    }

    #[test]
    fn flac_header_claiming_huge_total_is_too_large() {
        // Patch STREAMINFO's 36-bit total-samples field (bytes
        // 18..26 of the file, low bits of the packed
        // rate/channels/bps/total word) to claim far more audio
        // than the cap: rejected from the header, without
        // decoding frames into a giant buffer.
        let mut bytes = write_flac(&tone(0.1, 44_100), 44_100).unwrap();
        assert_eq!(&bytes[0..4], b"fLaC");
        // Total samples occupies the low 36 bits of bytes
        // 18..26; set them all (68 billion frames).
        bytes[21] |= 0x0f;
        for b in &mut bytes[22..26] {
            *b = 0xff;
        }
        assert_eq!(
            try_decode_audio(&bytes, Some("flac")).unwrap_err(),
            DecodeError::TooLarge
        );
    }

    #[test]
    fn extensions_listed() {
        let exts = supported_import_extensions();
        for e in ["wav", "flac", "mp3", "aiff", "opus", "ogg"] {
            assert!(exts.contains(&e));
        }
    }
}
