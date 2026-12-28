use alkali_audiofile::{
    read_wav, write_aiff, write_bwf, write_flac, write_mp3, write_opus, write_rf64,
    write_wav_multichannel,
};

const WRITE_TOL: f32 = 1.5 / 32768.0;

fn le16(bytes: &[u8], off: usize) -> u16 {
    u16::from_le_bytes(bytes[off..off + 2].try_into().unwrap())
}

fn le32(bytes: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap())
}

fn be16(bytes: &[u8], off: usize) -> u16 {
    u16::from_be_bytes(bytes[off..off + 2].try_into().unwrap())
}

fn be32(bytes: &[u8], off: usize) -> u32 {
    u32::from_be_bytes(bytes[off..off + 4].try_into().unwrap())
}

fn find(bytes: &[u8], needle: &[u8]) -> usize {
    bytes
        .windows(needle.len())
        .position(|w| w == needle)
        .unwrap_or_else(|| panic!("missing {:?}", String::from_utf8_lossy(needle)))
}

fn stereo_ramp(frames: usize) -> Vec<f32> {
    let mut out = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = if frames <= 1 {
            0.0
        } else {
            i as f32 / (frames - 1) as f32
        };
        out.push(t * 0.8 - 0.4);
        out.push(0.4 - t * 0.8);
    }
    out
}

#[test]
fn write_flac_emits_magic_and_nonempty_stereo_streaminfo() {
    let frames = 2_205usize;
    let samples = stereo_ramp(frames);
    let bytes = write_flac(&samples, 44_100).unwrap();
    assert_eq!(&bytes[0..4], b"fLaC");
    assert!(bytes.len() > 42, "too short: {}", bytes.len());
    assert_eq!(bytes[4] & 0x7f, 0, "first metadata block is STREAMINFO");
    assert_eq!(bytes[4] & 0x80, 0x80, "STREAMINFO is last metadata block");
    assert_eq!(&bytes[5..8], &[0, 0, 34]);
    let packed = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
    assert_eq!(packed >> 44, 44_100);
    assert_eq!(((packed >> 41) & 0x7) + 1, 2);
    assert_eq!(((packed >> 36) & 0x1f) + 1, 16);
    assert_eq!(packed & ((1u64 << 36) - 1), frames as u64);
}

#[test]
fn write_mp3_produces_nonempty_mpeg_audio_frames() {
    let samples = stereo_ramp(4_410); // 100 ms at 44.1 kHz stereo
    let bytes = write_mp3(&samples, 44_100, 128).unwrap();
    assert!(!bytes.is_empty());
    assert!(
        bytes.len() > 100,
        "unexpectedly small output: {}",
        bytes.len()
    );
    assert_eq!(bytes[0], 0xFF, "expected MPEG frame sync");
    assert_eq!(bytes[1] & 0xE0, 0xE0, "expected MPEG frame sync");
}

struct OggPage<'a> {
    header_type: u8,
    granule: u64,
    serial: u32,
    seq: u32,
    body: &'a [u8],
}

fn parse_ogg_pages(data: &[u8]) -> Vec<OggPage<'_>> {
    let mut pages = Vec::new();
    let mut pos = 0usize;
    while pos < data.len() {
        assert!(pos + 27 <= data.len(), "short Ogg header at {pos}");
        assert_eq!(&data[pos..pos + 4], b"OggS");
        assert_eq!(data[pos + 4], 0);
        let header_type = data[pos + 5];
        let granule = u64::from_le_bytes(data[pos + 6..pos + 14].try_into().unwrap());
        let serial = le32(data, pos + 14);
        let seq = le32(data, pos + 18);
        let nsegs = data[pos + 26] as usize;
        let table_end = pos + 27 + nsegs;
        assert!(table_end <= data.len(), "short segment table at {pos}");
        let body_len: usize = data[pos + 27..table_end].iter().map(|&s| s as usize).sum();
        let body_end = table_end + body_len;
        assert!(body_end <= data.len(), "short Ogg body at {pos}");
        pages.push(OggPage {
            header_type,
            granule,
            serial,
            seq,
            body: &data[table_end..body_end],
        });
        pos = body_end;
    }
    pages
}

#[test]
fn write_opus_emits_ogg_headers_resamples_44100_and_sets_eos() {
    let input_frames = 960usize; // 20 ms at 44.1 kHz -> 1044 frames at 48 kHz -> 2 audio pages
    let samples = stereo_ramp(input_frames);
    let bytes = write_opus(&samples, 44_100).unwrap();
    assert_eq!(&bytes[0..4], b"OggS");
    assert!(bytes.windows(8).any(|w| w == b"OpusHead"));
    assert!(bytes.windows(8).any(|w| w == b"OpusTags"));

    let pages = parse_ogg_pages(&bytes);
    assert_eq!(pages.len(), 4, "two header pages plus two audio pages");
    assert_eq!(pages[0].header_type & 0x02, 0x02, "BOS on first page");
    assert_eq!(pages[0].granule, 0);
    assert_eq!(pages[0].seq, 0);
    let head = pages[0].body;
    assert_eq!(&head[0..8], b"OpusHead");
    assert_eq!(head[8], 1);
    assert_eq!(head[9], 2);
    assert_eq!(le16(head, 10), 312);
    assert_eq!(le32(head, 12), 44_100);
    assert_eq!(head[18], 0);

    assert_eq!(pages[1].seq, 1);
    assert_eq!(pages[1].header_type & 0x04, 0);
    assert!(pages[1].body.starts_with(b"OpusTags"));

    let serial = pages[0].serial;
    assert_eq!(serial, 0x414c_4b41);
    for (i, page) in pages.iter().enumerate() {
        assert_eq!(page.serial, serial);
        assert_eq!(page.seq, i as u32);
        if i + 1 < pages.len() {
            assert_eq!(page.header_type & 0x04, 0, "unexpected EOS on page {i}");
        }
    }
    let last = pages.last().unwrap();
    assert_ne!(last.header_type & 0x04, 0, "last page has EOS");
    let expected_out_frames = (input_frames as f64 * 48_000.0 / 44_100.0) as usize;
    assert_eq!(expected_out_frames, 1_044);
    assert_eq!(last.granule, expected_out_frames as u64 + 312);
    assert!(!pages[2].body.is_empty());
    assert!(!pages[3].body.is_empty());
}

#[test]
fn write_opus_handles_empty_and_short_inputs() {
    for rate in [48_000u32, 44_100] {
        let empty = write_opus(&[], rate).unwrap();
        assert_eq!(&empty[0..4], b"OggS");
        let pages = parse_ogg_pages(&empty);
        assert!(pages.len() >= 2);
        assert_eq!(&pages[0].body[0..8], b"OpusHead");
        assert!(pages[1].body.starts_with(b"OpusTags"));
    }

    let short = write_opus(&[0.5, -0.5], 48_000).unwrap();
    let pages = parse_ogg_pages(&short);
    assert!(pages.len() >= 3);
    let last = pages.last().unwrap();
    assert_ne!(last.header_type & 0x04, 0);
    assert_eq!(last.granule, 1 + 312);
}

fn decode_extended(bytes: &[u8]) -> f64 {
    assert_eq!(bytes.len(), 10);
    let sign = bytes[0] & 0x80 != 0;
    let exp = u16::from_be_bytes([bytes[0] & 0x7f, bytes[1]]) as i32;
    let mantissa = u64::from_be_bytes(bytes[2..10].try_into().unwrap());
    if exp == 0 && mantissa == 0 {
        return 0.0;
    }
    let value = (mantissa as f64 / (1u64 << 63) as f64) * 2f64.powi(exp - 16_383);
    if sign {
        -value
    } else {
        value
    }
}

#[test]
fn write_aiff_structure_big_endian_fields_rates_and_samples() {
    let samples = vec![0.0f32, 0.5, -0.5, 1.0, -1.0, 0.25, 0.75, -0.75];
    for rate in [44_100u32, 48_000, 22_050] {
        let bytes = write_aiff(&samples, rate, 2);
        assert_eq!(&bytes[0..4], b"FORM");
        assert_eq!(be32(&bytes, 4) as usize, bytes.len() - 8);
        assert_eq!(&bytes[8..12], b"AIFF");
        assert_eq!(&bytes[12..16], b"COMM");
        assert_eq!(be32(&bytes, 16), 18);
        assert_eq!(be16(&bytes, 20), 2);
        assert_eq!(be32(&bytes, 22), 4);
        assert_eq!(be16(&bytes, 26), 16);
        let decoded_rate = decode_extended(&bytes[28..38]);
        assert!(
            (decoded_rate - rate as f64).abs() < 1e-6,
            "rate {rate} decoded as {decoded_rate}"
        );
        assert_eq!(&bytes[38..42], b"SSND");
        assert_eq!(be32(&bytes, 42) as usize, 8 + samples.len() * 2);
        assert_eq!(be32(&bytes, 46), 0);
        assert_eq!(be32(&bytes, 50), 0);
        assert_eq!(bytes.len(), 54 + samples.len() * 2);

        for (i, expected) in samples.iter().enumerate() {
            let off = 54 + i * 2;
            let raw = i16::from_be_bytes(bytes[off..off + 2].try_into().unwrap());
            let actual = raw as f32 / 32_767.0;
            assert!(
                (actual - expected).abs() <= 1.0 / 32_767.0 + 1e-6,
                "sample {i} at rate {rate}: {actual} vs {expected}"
            );
        }
    }
}

#[test]
fn write_bwf_inserts_bext_before_data_truncates_desc_and_rewrites_riff_size() {
    let samples = stereo_ramp(50);
    let description = format!("{}TAIL", "A".repeat(280));
    let bytes = write_bwf(&samples, 48_000, &description);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(le32(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"WAVE");

    let bext = find(&bytes, b"bext");
    let data = find(&bytes, b"data");
    assert!(bext < data, "bext at {bext}, data at {data}");
    assert_eq!(le32(&bytes, bext + 4), 602);
    assert_eq!(data, bext + 8 + 602);
    assert_eq!(bytes.len(), 654 + samples.len() * 2);
    let body = &bytes[bext + 8..bext + 8 + 602];
    assert_eq!(&body[..256], &[b'A'; 256]);
    assert!(
        body[256..346].iter().all(|&b| b == 0),
        "description not truncated"
    );
    assert_eq!(le16(body, 346), 1, "BWF version field at spec offset 346");

    assert_eq!(le32(&bytes, data + 4) as usize, samples.len() * 2);
    let back = read_wav(&bytes).unwrap();
    assert_eq!((back.sample_rate, back.channels), (48_000, 2));
    assert_eq!(back.frames(), samples.len() / 2);
    assert!(back.loop_meta.is_none());
    for (expected, actual) in samples.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= WRITE_TOL,
            "{expected} vs {actual}"
        );
    }
}

#[test]
fn write_rf64_ds64_fields_data_marker_and_pcm_samples() {
    let samples = stereo_ramp(64);
    let bytes = write_rf64(&samples, 48_000);
    assert_eq!(&bytes[0..4], b"RF64");
    assert_eq!(le32(&bytes, 4), 0xFFFF_FFFF);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"ds64");
    assert_eq!(le32(&bytes, 16), 28);

    let riff_size64 = u64::from_le_bytes(bytes[20..28].try_into().unwrap());
    let data_size64 = u64::from_le_bytes(bytes[28..36].try_into().unwrap());
    let sample_count64 = u64::from_le_bytes(bytes[36..44].try_into().unwrap());
    assert_eq!(le32(&bytes, 44), 0);
    assert_eq!(data_size64, (samples.len() * 2) as u64);
    assert_eq!(sample_count64, (samples.len() / 2) as u64);
    assert_eq!(
        riff_size64,
        (bytes.len() - 8) as u64,
        "riffSize64 must match file length - 8"
    );

    assert_eq!(&bytes[48..52], b"fmt ");
    assert_eq!(le32(&bytes, 52), 16);
    assert_eq!(le16(&bytes, 56), 1);
    assert_eq!(le16(&bytes, 58), 2);
    assert_eq!(le32(&bytes, 60), 48_000);
    assert_eq!(le32(&bytes, 64), 48_000 * 4);
    assert_eq!(le16(&bytes, 68), 4);
    assert_eq!(le16(&bytes, 70), 16);

    assert_eq!(&bytes[72..76], b"data");
    assert_eq!(le32(&bytes, 76), 0xFFFF_FFFF);
    let payload = &bytes[80..];
    assert_eq!(payload.len(), samples.len() * 2);
    for (i, expected) in samples.iter().enumerate() {
        let raw = i16::from_le_bytes(payload[i * 2..i * 2 + 2].try_into().unwrap());
        let actual = raw as f32 / 32_768.0;
        assert!(
            (actual - expected).abs() <= 2.0 / 32_768.0,
            "sample {i}: {actual} vs {expected}"
        );
    }
}

#[test]
fn write_wav_multichannel_has_header_fields_and_reads_back_as_six_channels() {
    let channels = 6u16;
    let frames = 3usize;
    let rate = 48_000u32;
    let samples: Vec<f32> = (0..frames * channels as usize)
        .map(|i| (i as f32 - 8.0) / 16.0)
        .collect();
    let bytes = write_wav_multichannel(&samples, channels, rate);
    assert_eq!(&bytes[0..4], b"RIFF");
    assert_eq!(le32(&bytes, 4) as usize, bytes.len() - 8);
    assert_eq!(&bytes[8..12], b"WAVE");
    assert_eq!(&bytes[12..16], b"fmt ");
    assert_eq!(le32(&bytes, 16), 16);
    assert_eq!(le16(&bytes, 20), 1);
    assert_eq!(le16(&bytes, 22), channels);
    assert_eq!(le32(&bytes, 24), rate);
    assert_eq!(le32(&bytes, 28), rate * channels as u32 * 2);
    assert_eq!(le16(&bytes, 32), channels * 2);
    assert_eq!(le16(&bytes, 34), 16);
    assert_eq!(&bytes[36..40], b"data");
    assert_eq!(le32(&bytes, 40) as usize, samples.len() * 2);
    assert_eq!(bytes.len(), 44 + samples.len() * 2);

    let back = read_wav(&bytes).unwrap();
    assert_eq!(back.channels, 6);
    assert_eq!(back.sample_rate, rate);
    assert_eq!(back.frames(), frames);
    assert_eq!(back.samples.len(), samples.len());
    assert!(back.loop_meta.is_none());
    for (expected, actual) in samples.iter().zip(&back.samples) {
        assert!(
            (expected - actual).abs() <= 2.0 / 32_768.0,
            "{expected} vs {actual}"
        );
    }
}

#[test]
fn write_aiff_zero_channels_returns_empty_without_panicking() {
    let bytes = write_aiff(&[0.5, -0.5, 0.25, -0.25], 44_100, 0);
    assert!(bytes.is_empty());
}
