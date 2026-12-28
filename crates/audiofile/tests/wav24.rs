use alkali_audiofile::{read_wav, write_wav24};

const QUANT_TOL_24: f32 = 1.0 / 8_388_607.0;

fn le16(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap())
}

fn le32(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
}

#[test]
fn write_wav24_header_fields_for_stereo() {
    let samples = vec![0.0, 0.0, 0.5, -0.5, -1.0, 1.0];
    let bytes = write_wav24(&samples, 48_000, 2);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(le32(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(le32(&bytes, 16), 16);
    assert_eq!(le16(&bytes, 20), 1, "PCM tag");
    assert_eq!(le16(&bytes, 22), 2, "channels");
    assert_eq!(le32(&bytes, 24), 48_000);
    assert_eq!(le32(&bytes, 28), 48_000 * 2 * 3, "byte rate");
    assert_eq!(le16(&bytes, 32), 6, "block align");
    assert_eq!(le16(&bytes, 34), 24, "bits per sample");
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(le32(&bytes, 40) as usize, samples.len() * 3);
    assert_eq!(bytes.len(), 44 + samples.len() * 3);
}

#[test]
fn write_wav24_roundtrips_mono_and_stereo_within_24bit_tolerance() {
    let mono = vec![-1.0, -0.75, -0.25, 0.0, 0.25, 0.75, 1.0];
    let bytes = write_wav24(&mono, 44_100, 1);
    let back = read_wav(&bytes).unwrap();
    assert_eq!((back.sample_rate, back.channels), (44_100, 1));
    assert_eq!(back.frames(), mono.len());
    assert_eq!(back.samples.len(), mono.len());
    assert!(back.loop_meta.is_none());
    for (expected, actual) in mono.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= QUANT_TOL_24,
            "{expected} vs {actual}"
        );
    }

    let stereo = vec![0.1, -0.2, 0.3, -0.4, 0.5, -0.6, 0.7, -0.8];
    let bytes = write_wav24(&stereo, 48_000, 2);
    let back = read_wav(&bytes).unwrap();
    assert_eq!((back.sample_rate, back.channels), (48_000, 2));
    assert_eq!(back.frames(), stereo.len() / 2);
    assert_eq!(back.samples.len(), stereo.len());
    for (expected, actual) in stereo.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= QUANT_TOL_24,
            "{expected} vs {actual}"
        );
    }
}

#[test]
fn write_wav24_pads_odd_data_and_drops_partial_frame() {
    let odd = write_wav24(&[0.25], 44_100, 1);
    assert_eq!(odd.len(), 44 + 3 + 1);
    assert_eq!(le32(&odd, 4) as usize, odd.len() - 8);
    assert_eq!(le16(&odd, 32), 3);
    assert_eq!(le16(&odd, 34), 24);
    assert_eq!(le32(&odd, 40), 3);
    assert_eq!(odd[47], 0, "pad byte");
    let back = read_wav(&odd).unwrap();
    assert_eq!(back.frames(), 1);
    assert_eq!(back.samples.len(), 1);

    let partial = write_wav24(&[0.1, -0.1, 0.2, -0.2, 0.3], 48_000, 2);
    assert_eq!(le32(&partial, 40), 12, "two complete frames only");
    assert_eq!(partial.len(), 44 + 12);
    let back = read_wav(&partial).unwrap();
    assert_eq!(back.frames(), 2);
    assert_eq!(back.samples.len(), 4);
}

#[test]
fn write_wav24_handles_empty_and_zero_channels() {
    let empty = write_wav24(&[], 48_000, 2);
    assert_eq!(empty.len(), 44);
    assert_eq!(le32(&empty, 4), 36);
    assert_eq!(le32(&empty, 40), 0);
    let back = read_wav(&empty).unwrap();
    assert_eq!((back.sample_rate, back.channels), (48_000, 2));
    assert!(back.samples.is_empty());
    assert_eq!(back.frames(), 0);

    assert!(write_wav24(&[0.5, -0.5], 48_000, 0).is_empty());
    assert!(write_wav24(&[], 48_000, 0).is_empty());
}

#[test]
fn write_wav24_clamps_out_of_range_samples() {
    let bytes = write_wav24(&[1.0, -1.0, 2.0, -2.0, 100.0, -100.0], 48_000, 1);
    let back = read_wav(&bytes).unwrap();
    assert_eq!(back.samples.len(), 6);
    for s in &back.samples {
        assert!(s.abs() <= 1.0, "{s}");
    }
    for i in 0..6 {
        assert_eq!(back.samples[i], back.samples[i % 2], "sample {i}");
    }
    assert!((back.samples[0] - 1.0).abs() <= QUANT_TOL_24);
    assert!((back.samples[1] + 1.0).abs() <= QUANT_TOL_24);
}
