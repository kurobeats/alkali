use alkali_audiofile::{read_wav, write_wav, Wav};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const BIN: &str = env!("CARGO_BIN_EXE_alkali");
const SR: u32 = 44_100;
static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let n = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "alkali-golden-{label}-{}-{n}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn join(&self, name: &str) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn path_str(path: &Path) -> &str {
    path.to_str().expect("temp path is UTF-8")
}

fn stereo_wav(frames: usize, freq: f64, amp: f32) -> Wav {
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / SR as f64;
        let s = ((2.0 * std::f64::consts::PI * freq * t).sin() as f32) * amp;
        samples.extend_from_slice(&[s, s]);
    }
    Wav {
        sample_rate: SR,
        channels: 2,
        samples,
        loop_meta: None,
    }
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

fn assert_finite(samples: &[f32], label: &str) {
    assert!(
        samples.iter().all(|s| s.is_finite()),
        "{label} contains non-finite samples"
    );
}

fn legacy_guid(s: &str) -> [u8; 16] {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    let raw: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).unwrap())
        .collect();
    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&raw[0..4].iter().rev().copied().collect::<Vec<_>>());
    out[4..6].copy_from_slice(&raw[4..6].iter().rev().copied().collect::<Vec<_>>());
    out[6..8].copy_from_slice(&raw[6..8].iter().rev().copied().collect::<Vec<_>>());
    out[8..16].copy_from_slice(&raw[8..16]);
    out
}

fn legacy_node(guid: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + payload.len() + 7);
    out.extend_from_slice(&legacy_guid(guid));
    out.extend_from_slice(&((24 + payload.len()) as u64).to_le_bytes());
    out.extend_from_slice(payload);
    while !out.len().is_multiple_of(8) {
        out.push(0);
    }
    out
}

fn legacy_list_node(form: &str, children: &[Vec<u8>]) -> Vec<u8> {
    let mut payload = legacy_guid(form).to_vec();
    for child in children {
        payload.extend_from_slice(child);
    }
    legacy_node("7473696c-912f-11cf-a5d6-28db04c10000", &payload)
}

// Minimal legacy project with one source audio track and one event.
fn synthetic_legacy_project(bpm: f64, media: &str, length_beats: i64) -> Vec<u8> {
    const PPQ: i64 = 480;
    let mut meta = vec![0u8; 48];
    meta[12..16].copy_from_slice(&SR.to_le_bytes());
    meta[24..32].copy_from_slice(&bpm.to_le_bytes());
    meta[40..42].copy_from_slice(&4u16.to_le_bytes());
    meta[42..44].copy_from_slice(&4u16.to_le_bytes());
    meta[44..48].copy_from_slice(&(PPQ as u32).to_le_bytes());
    let project = legacy_node("b28f2d5a-230f-11d2-86af-00c04f8edb8a", &meta);

    let mut media_payload = Vec::new();
    for unit in media.encode_utf16() {
        media_payload.extend_from_slice(&unit.to_le_bytes());
    }
    media_payload.extend_from_slice(&[0, 0]);
    let record = legacy_node("4d6c0749-2316-11d2-86b0-00c04f8edb8a", &media_payload);

    let mut event_payload = vec![0u8; 32];
    event_payload[16..24].copy_from_slice(&0i64.to_le_bytes());
    event_payload[24..32].copy_from_slice(&(length_beats * PPQ).to_le_bytes());
    let event = legacy_node("168d206a-2321-11d2-86b0-00c04f8edb8a", &event_payload);
    let events = legacy_list_node("4d6c0749-2316-11d2-86b0-00c04f8edb8a", &[event]);
    let track = legacy_list_node("4d6c0748-2316-11d2-86b0-00c04f8edb8a", &[record, events]);
    let track_list = legacy_list_node("4d6c0747-2316-11d2-86b0-00c04f8edb8a", &[track]);

    let mut children = project;
    children.extend_from_slice(&track_list);
    let mut root = Vec::with_capacity(40 + children.len());
    root.extend_from_slice(&legacy_guid("66666972-912e-11cf-a5d6-28db04c10000"));
    root.extend_from_slice(&((40 + children.len()) as u64).to_le_bytes());
    root.extend_from_slice(&legacy_guid("7473696c-912f-11cf-a5d6-28db04c10000"));
    root.extend_from_slice(&children);
    root
}

#[test]
fn synthetic_render_golden_metrics_and_determinism() {
    let dir = TempDir::new("synthetic");
    let media = dir.join("loop.wav");
    fs::write(&media, write_wav(&stereo_wav(SR as usize / 2, 440.0, 0.5)))
        .expect("write media WAV");
    let project = dir.join("project.acd");
    fs::write(&project, synthetic_legacy_project(120.0, "loop.wav", 1))
        .expect("write synthetic project");
    let out_a = dir.join("rendered-a.wav");
    let out_b = dir.join("rendered-b.wav");

    for out in [&out_a, &out_b] {
        let result = Command::new(BIN)
            .args(["render-legacy", path_str(&project), path_str(out)])
            .output()
            .expect("spawn render-legacy");
        assert!(
            result.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&result.stderr)
        );
        let stdout = String::from_utf8_lossy(&result.stdout);
        assert!(stdout.contains("Rendered"), "{stdout}");
        assert!(stdout.contains("120 BPM"), "{stdout}");
        assert!(stdout.contains("1 beats"), "{stdout}");
        assert!(stdout.contains("0.5s"), "{stdout}");
    }

    let bytes_a = fs::read(&out_a).expect("read rendered A");
    let bytes_b = fs::read(&out_b).expect("read rendered B");
    assert_eq!(
        bytes_a, bytes_b,
        "render must be byte-identical across runs"
    );

    let wav = read_wav(&bytes_a).expect("valid rendered WAV");
    assert_eq!(wav.sample_rate, SR);
    assert_eq!(wav.channels, 2);
    assert_eq!(wav.frames(), 22_050);
    let duration = wav.duration_seconds();
    assert!((duration - 0.5).abs() < 1e-6, "duration {duration}");
    assert_finite(&wav.samples, "synthetic render");
    assert!(
        wav.samples.iter().all(|s| s.abs() <= 1.0),
        "synthetic samples bounded"
    );
    let peak = peak(&wav.samples);
    let rms = rms(&wav.samples);
    assert!((peak - 0.3363).abs() < 0.005, "peak {peak}");
    assert!((rms - 0.2342).abs() < 0.005, "RMS {rms}");
}

/// Slow characterization against the real Hybrid.acd fixture.
/// Run with: cargo test -p alkali --test golden -- --ignored --nocapture
#[test]
#[ignore = "slow: renders real Hybrid fixture"]
fn hybrid_fixture_golden_metrics() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid.acd");
    let dir = TempDir::new("hybrid");
    let output = dir.join("hybrid.wav");
    let output_b = dir.join("hybrid-b.wav");

    for out_path in [&output, &output_b] {
        let out = Command::new(BIN)
            .args(["render-legacy", path_str(&fixture), path_str(out_path)])
            .output()
            .expect("spawn render-legacy");
        assert!(
            out.status.success(),
            "stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("Rendered"), "{stdout}");
        assert!(stdout.contains("122 BPM"), "{stdout}");
        assert!(stdout.contains("244 beats"), "{stdout}");
        assert!(stdout.contains("119.8s"), "{stdout}");
    }
    let bytes = fs::read(&output).expect("read rendered WAV");
    let bytes_b = fs::read(&output_b).expect("read rendered WAV B");
    assert_eq!(
        bytes, bytes_b,
        "hybrid render must be byte-identical across runs"
    );

    let wav = read_wav(&bytes).expect("valid WAV");
    assert_eq!(wav.sample_rate, 44_100);
    assert_eq!(wav.channels, 2);
    let duration = wav.duration_seconds();
    assert!((duration - 119.75).abs() < 0.05, "duration {duration}");
    assert_finite(&wav.samples, "hybrid render");
    assert!(
        wav.samples.iter().all(|s| s.abs() <= 1.0),
        "hybrid samples bounded"
    );
    let peak = peak(&wav.samples);
    let rms = rms(&wav.samples);
    assert!((peak - 0.8887).abs() < 0.005, "peak {peak}");
    assert!((rms - 0.1847).abs() < 0.005, "RMS {rms}");
}
