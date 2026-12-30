use alkali_audiofile::{read_wav, write_wav, LoopChunk, Wav};
use alkali_core::{LoopMeta, TrackType};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

const SR: u32 = 44_100;
const BIN: &str = env!("CARGO_BIN_EXE_alkali");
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
            "alkali-cli-{label}-{}-{n}-{nanos}",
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

fn run_cli(args: &[&str]) -> Output {
    Command::new(BIN).args(args).output().expect("spawn alkali")
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn stderr(out: &Output) -> String {
    String::from_utf8_lossy(&out.stderr).into_owned()
}

fn sine(frames: usize, freq: f64, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let t = i as f64 / SR as f64;
            (2.0 * std::f64::consts::PI * freq * t).sin() as f32 * amp
        })
        .collect()
}

fn stereo_wav(frames: usize, freq: f64, amp: f32) -> Wav {
    let mut samples = Vec::with_capacity(frames * 2);
    for s in sine(frames, freq, amp) {
        samples.extend_from_slice(&[s, s]);
    }
    Wav {
        sample_rate: SR,
        channels: 2,
        samples,
        loop_meta: None,
    }
}

fn mono_wav(frames: usize, freq: f64, amp: f32) -> Wav {
    Wav {
        sample_rate: SR,
        channels: 1,
        samples: sine(frames, freq, amp),
        loop_meta: None,
    }
}

fn click_wav(bpm: f64, seconds: f64) -> Wav {
    let frames = (seconds * SR as f64) as usize;
    let period = 60.0 / bpm;
    let first = 0.31;
    let mut seed = 12345u32;
    let samples = (0..frames)
        .map(|i| {
            let t = i as f64 / SR as f64;
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let noise = ((seed >> 8) as f32 / (1u32 << 24) as f32 - 0.5) * 0.02;
            let since = (t - first).rem_euclid(period);
            let thump = if t >= first && since < 0.06 {
                ((since * 2.0 * std::f64::consts::PI * 90.0).sin() * (1.0 - since / 0.06)) as f32
                    * 0.8
            } else {
                0.0
            };
            (noise + thump).clamp(-1.0, 1.0)
        })
        .collect();
    Wav {
        sample_rate: SR,
        channels: 1,
        samples,
        loop_meta: None,
    }
}

fn write_wav_file(path: &Path, wav: &Wav) {
    fs::write(path, write_wav(wav)).expect("write WAV");
}

fn rms(samples: &[f32]) -> f32 {
    (samples.iter().map(|s| s * s).sum::<f32>() / samples.len().max(1) as f32).sqrt()
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0f32, |m, s| m.max(s.abs()))
}

fn peak_db(samples: &[f32]) -> f32 {
    20.0 * peak(samples).max(1e-12).log10()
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
    out[0..4].copy_from_slice(&raw[0..4].iter().rev().cloned().collect::<Vec<_>>());
    out[4..6].copy_from_slice(&raw[4..6].iter().rev().cloned().collect::<Vec<_>>());
    out[6..8].copy_from_slice(&raw[6..8].iter().rev().cloned().collect::<Vec<_>>());
    out[8..16].copy_from_slice(&raw[8..16]);
    out
}

fn legacy_node(guid: &str, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(24 + payload.len() + 7);
    out.extend_from_slice(&legacy_guid(guid));
    out.extend_from_slice(&((24 + payload.len()) as u64).to_le_bytes());
    out.extend_from_slice(payload);
    while out.len() % 8 != 0 {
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
fn demo_renders_expected_durations_and_is_deterministic() {
    let dir = TempDir::new("demo");
    let path_120a = dir.join("demo-120a.wav");
    let path_120b = dir.join("demo-120b.wav");
    let path_90 = dir.join("demo-90.wav");

    let spawn = |path: &Path, bpm: &str, key: &str| {
        Command::new(BIN)
            .args(["demo", path_str(path), bpm, key])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn demo")
    };
    let child_120a = spawn(&path_120a, "120", "0");
    let child_120b = spawn(&path_120b, "120", "0");
    let child_90 = spawn(&path_90, "90", "2");
    let out_120a = child_120a.wait_with_output().expect("wait demo 120a");
    let out_120b = child_120b.wait_with_output().expect("wait demo 120b");
    let out_90 = child_90.wait_with_output().expect("wait demo 90");

    for (label, out) in [("120a", &out_120a), ("120b", &out_120b), ("90", &out_90)] {
        assert!(out.status.success(), "{label} failed: {}", stderr(out));
        assert!(stdout(out).contains("wrote "), "{label}: {}", stdout(out));
    }
    assert!(
        stdout(&out_120a).contains("120 BPM"),
        "{}",
        stdout(&out_120a)
    );
    assert!(stdout(&out_90).contains("90 BPM"), "{}", stdout(&out_90));

    let bytes_120a = fs::read(&path_120a).expect("read 120a output");
    let bytes_120b = fs::read(&path_120b).expect("read 120b output");
    let bytes_90 = fs::read(&path_90).expect("read 90 output");
    assert_eq!(
        bytes_120a, bytes_120b,
        "demo renders must be byte-identical across runs"
    );
    assert_ne!(bytes_120a, bytes_90, "90/2 render must differ from 120/0");

    let wav_120 = read_wav(&bytes_120a).expect("read 120 WAV");
    assert_eq!(wav_120.sample_rate, SR);
    assert_eq!(wav_120.channels, 2);
    assert!(
        (wav_120.duration_seconds() - 16.0).abs() < 0.05,
        "120 BPM duration {}",
        wav_120.duration_seconds()
    );
    assert_eq!(wav_120.frames(), 705_600, "120 BPM golden frame count");
    assert_finite(&wav_120.samples, "demo 120");
    assert!(
        wav_120.samples.iter().all(|s| s.abs() <= 1.0),
        "120 samples bounded"
    );
    let peak_db_120 = peak_db(&wav_120.samples);
    assert!(
        (-1.1..=-0.6).contains(&peak_db_120),
        "120 peak_db {peak_db_120}"
    );
    let rms_120 = rms(&wav_120.samples);
    assert!((0.17..=0.195).contains(&rms_120), "120 RMS {rms_120}");

    let wav_90 = read_wav(&bytes_90).expect("read 90 WAV");
    assert_eq!(wav_90.sample_rate, SR);
    assert_eq!(wav_90.channels, 2);
    assert!(
        (wav_90.duration_seconds() - 32.0 * 60.0 / 90.0).abs() < 0.05,
        "90 BPM duration {}",
        wav_90.duration_seconds()
    );
    assert_eq!(wav_90.frames(), 940_800, "90 BPM golden frame count");
    assert_finite(&wav_90.samples, "demo 90");
    assert!(
        wav_90.samples.iter().all(|s| s.abs() <= 1.0),
        "90 samples bounded"
    );
    let peak_db_90 = peak_db(&wav_90.samples);
    assert!(
        (-1.1..=-0.6).contains(&peak_db_90),
        "90 peak_db {peak_db_90}"
    );
    let rms_90 = rms(&wav_90.samples);
    assert!((0.165..=0.185).contains(&rms_90), "90 RMS {rms_90}");
}

#[test]
fn cli_respects_prefs_decoded_audio_limit() {
    let dir = TempDir::new("decoded-cap");
    // 3 hours of 1 Hz mono: within the default 4 h / 2 GiB cap,
    // over the 1 GiB setting's scaled 2 h duration bound.
    let wav = Wav {
        sample_rate: 1,
        channels: 1,
        samples: vec![0.0; 10_800],
        loop_meta: None,
    };
    let path = dir.join("three-hours.wav");
    write_wav_file(&path, &wav);

    let default_home = dir.join("home-default");
    let limited_home = dir.join("home-limited");
    let cfg = limited_home.join(".config/alkali");
    fs::create_dir_all(&cfg).expect("create config dir");
    fs::write(
        cfg.join("settings.json"),
        r#"{"prefs":{"decoded_audio_limit_gb":1}}"#,
    )
    .expect("write settings");

    let ok = Command::new(BIN)
        .env("HOME", &default_home)
        .args(["info", path_str(&path)])
        .output()
        .expect("spawn alkali");
    assert!(
        ok.status.success(),
        "default cap should allow: {}",
        stderr(&ok)
    );

    let limited = Command::new(BIN)
        .env("HOME", &limited_home)
        .args(["info", path_str(&path)])
        .output()
        .expect("spawn alkali");
    assert!(
        !limited.status.success(),
        "1 GiB setting should reject 3 h file"
    );
    assert!(
        stderr(&limited).contains("decoded audio too large"),
        "{}",
        stderr(&limited)
    );
}

#[test]
fn info_prints_tagged_loop_metadata() {
    let dir = TempDir::new("info-tagged");
    let path = dir.join("tagged.wav");
    let wav = Wav {
        sample_rate: SR,
        channels: 2,
        samples: vec![0.1, 0.1, 0.2, 0.2],
        loop_meta: Some(LoopChunk::new(LoopMeta {
            track_type: TrackType::Loop,
            root_note: Some(45),
            beats: 8.0,
            meter_num: 4,
            meter_den: 4,
            tempo: 120.0,
        })),
    };
    write_wav_file(&path, &wav);

    let out = run_cli(&["info", path_str(&path)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("44100 Hz, 2 ch"), "{s}");
    assert!(s.contains("loop metadata: Loop"), "{s}");
    assert!(s.contains("root Some(45)"), "{s}");
    assert!(s.contains("8 beats"), "{s}");
    assert!(s.contains("4/4"), "{s}");
    assert!(s.contains("120.0 BPM"), "{s}");
}

#[test]
fn info_untagged_prints_no_loop_metadata() {
    let dir = TempDir::new("info-untagged");
    let path = dir.join("untagged.wav");
    let wav = Wav {
        sample_rate: SR,
        channels: 2,
        samples: vec![0.1, 0.1, 0.2, 0.2],
        loop_meta: None,
    };
    write_wav_file(&path, &wav);

    let out = run_cli(&["info", path_str(&path)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("44100 Hz, 2 ch"), "{s}");
    assert!(s.contains("no loop metadata"), "{s}");
    assert!(!s.contains("root "), "{s}");
    assert!(!s.contains("120.0 BPM"), "{s}");
}

#[test]
fn info_missing_or_invalid_wav_reports_message_without_crash() {
    let dir = TempDir::new("info-errors");
    let missing = dir.join("missing.wav");
    let out = run_cli(&["info", path_str(&missing)]);
    assert!(
        !out.status.success(),
        "missing path should fail: {}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty());
    let err = stderr(&out);
    assert!(err.contains("could not read WAV"), "{err}");
    assert!(err.contains(path_str(&missing)), "{err}");

    let invalid = dir.join("invalid.wav");
    fs::write(&invalid, b"not a wave file").expect("write invalid file");
    let out = run_cli(&["info", path_str(&invalid)]);
    assert!(
        !out.status.success(),
        "invalid WAV should fail: {}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty());
    let err = stderr(&out);
    assert!(err.contains("could not read WAV"), "{err}");
    assert!(err.contains(path_str(&invalid)), "{err}");
}

#[test]
fn beatmap_detects_click_tempos_and_beats_count() {
    let dir = TempDir::new("beatmap-clicks");
    for bpm in [120.0, 100.0] {
        let path = dir.join(&format!("click-{bpm:.0}.wav"));
        write_wav_file(&path, &click_wav(bpm, 8.0));
        let out = run_cli(&["beatmap", path_str(&path)]);
        assert!(out.status.success(), "stderr: {}", stderr(&out));
        let s = stdout(&out);
        let rest = s
            .split(": ")
            .nth(1)
            .unwrap_or_else(|| panic!("unexpected beatmap output: {s}"));
        let tokens: Vec<&str> = rest.split_whitespace().collect();
        assert_eq!(tokens.get(1), Some(&"BPM"), "{s}");
        let read_bpm: f64 = tokens[0]
            .parse()
            .unwrap_or_else(|_| panic!("bad BPM token: {s}"));
        let beats_idx = tokens
            .iter()
            .position(|t| *t == "beats")
            .expect("beats token");
        let beats: usize = tokens[beats_idx - 1]
            .parse()
            .unwrap_or_else(|_| panic!("bad beats token: {s}"));
        assert!(
            (read_bpm - bpm).abs() < 2.0,
            "expected {bpm}, got {read_bpm}: {s}"
        );
        let expected_beats = 8.0 * bpm / 60.0;
        assert!(
            (beats as f64 - expected_beats).abs() <= 2.0,
            "expected ~{expected_beats} beats, got {beats}: {s}"
        );
        assert!(s.contains("confidence"), "{s}");
    }
}

#[test]
fn beatmap_silence_reports_no_tempo_on_stderr() {
    let dir = TempDir::new("beatmap-silence");
    let path = dir.join("silence.wav");
    let wav = Wav {
        sample_rate: SR,
        channels: 1,
        samples: vec![0.0; SR as usize * 6],
        loop_meta: None,
    };
    write_wav_file(&path, &wav);

    let out = run_cli(&["beatmap", path_str(&path)]);
    assert!(
        !out.status.success(),
        "silence should fail: {}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("found no tempo"), "{err}");
    assert!(err.contains(path_str(&path)), "{err}");
}

#[test]
fn convert_writes_valid_wav_flac_and_mp3() {
    let dir = TempDir::new("convert");
    let input = dir.join("in.wav");
    let wav = stereo_wav(SR as usize / 10, 440.0, 0.5);
    write_wav_file(&input, &wav);

    let out_wav = dir.join("out.wav");
    let out = run_cli(&["convert", path_str(&input), path_str(&out_wav)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("wrote "), "{}", stdout(&out));
    let roundtrip = read_wav(&fs::read(&out_wav).expect("read wav output")).expect("valid WAV");
    assert_eq!(roundtrip.sample_rate, SR);
    assert_eq!(roundtrip.channels, 2);
    assert_eq!(roundtrip.frames(), wav.frames());
    assert!(rms(&roundtrip.samples) > 0.1, "roundtrip too quiet");

    let out_flac = dir.join("out.flac");
    let out = run_cli(&["convert", path_str(&input), path_str(&out_flac)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("wrote "), "{}", stdout(&out));
    let flac = fs::read(&out_flac).expect("read flac output");
    assert!(flac.len() > 4, "flac too short");
    assert!(flac.starts_with(b"fLaC"), "missing fLaC marker");

    let out_mp3 = dir.join("out.mp3");
    let out = run_cli(&["convert", path_str(&input), path_str(&out_mp3)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("wrote "), "{}", stdout(&out));
    let mp3 = fs::read(&out_mp3).expect("read mp3 output");
    assert!(mp3.len() > 100, "mp3 too short: {}", mp3.len());
    let sync = mp3[0] == 0xFF && (mp3[1] & 0xE0) == 0xE0;
    assert!(
        sync || mp3.starts_with(b"ID3"),
        "no MP3 frame sync or ID3 tag: {:02x?}",
        &mp3[..mp3.len().min(4)]
    );
}

#[test]
fn convert_mono_wav_to_wav_preserves_mono_current_behavior() {
    let dir = TempDir::new("convert-mono");
    let input = dir.join("mono.wav");
    let wav = mono_wav(SR as usize / 10, 440.0, 0.5);
    write_wav_file(&input, &wav);

    let out_wav = dir.join("out.wav");
    let out = run_cli(&["convert", path_str(&input), path_str(&out_wav)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).contains("wrote "), "{}", stdout(&out));
    let result = read_wav(&fs::read(&out_wav).expect("read output")).expect("valid WAV");
    assert_eq!(
        result.channels, 1,
        "current convert WAV branch preserves source channels"
    );
    assert_eq!(result.sample_rate, SR);
    assert_eq!(result.frames(), wav.frames());
    assert!(rms(&result.samples) > 0.1, "output too quiet");
}

#[test]
fn convert_missing_input_reports_error_and_creates_no_output() {
    let dir = TempDir::new("convert-missing");
    let input = dir.join("missing.wav");
    let output = dir.join("out.flac");
    let out = run_cli(&["convert", path_str(&input), path_str(&output)]);
    assert!(
        !out.status.success(),
        "missing input should fail: {}",
        stderr(&out)
    );
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("could not read WAV"), "{err}");
    assert!(err.contains(path_str(&input)), "{err}");
    assert!(!output.exists(), "missing input should not create output");
}

#[test]
fn import_legacy_prints_fixture_metadata_and_track_list() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid.acd");
    let out = run_cli(&["import-legacy", path_str(&fixture)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("122.00 BPM, 4/4, 8 tracks"), "{s}");
    assert_eq!(
        s.lines().filter(|l| l.starts_with("  track ")).count(),
        8,
        "{s}"
    );
    for expected in [
        "DESIGNER DANCE TOOLS hPROMO 01.WAV (29 events)",
        "DESIGNER DANCE TOOLS hPROMO 02.WAV (24 events)",
        "Hybrid Drums.mid (34 events)",
        "Hybrid Bass.mid (23 events)",
        "ELECTRONIC POINT-BLANK hPROMO 01.WAV (3 events)",
        "PROTO TECHNO hPROMO 01.WAV (88 events)",
        "Hybrid Piano.mid (4 events)",
        "METAROCK VISIONS hPROMO 01.WAV (41 events)",
    ] {
        assert!(s.contains(expected), "missing {expected} in:\n{s}");
    }
    assert!(s.contains("beat 16.00 length 2.00"), "{s}");
}

#[test]
fn legacy_acd_bak_import_info_and_render() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid.acd");
    let dir = TempDir::new("legacy-bak");
    let bak = dir.join("Hybrid.acd.bak");
    fs::copy(&fixture, &bak).expect("copy fixture as .acd.bak");
    for cmd in ["import-legacy", "info"] {
        let out = run_cli(&[cmd, path_str(&bak)]);
        assert!(out.status.success(), "{cmd} stderr: {}", stderr(&out));
        assert!(
            stdout(&out).contains("122.00 BPM, 4/4, 8 tracks"),
            "{cmd}: {}",
            stdout(&out)
        );
    }
    // render-legacy accepts the backup name too (media missing in
    // the temp dir, so it renders silence and reports missing).
    let rendered = dir.join("bak-render.wav");
    let out = run_cli(&["render-legacy", path_str(&bak), path_str(&rendered)]);
    assert!(
        rendered.exists(),
        "render-legacy .acd.bak: {}",
        stderr(&out)
    );
}

#[test]
fn import_legacy_garbage_falls_back_to_media_references() {
    let dir = TempDir::new("import-garbage");
    let path = dir.join("garbage.acd");
    let mut bytes = vec![0xFFu8; 16];
    bytes.extend_from_slice(b"C:\\Loops\\drums.wav\0");
    bytes.extend_from_slice(&[0u8; 8]);
    fs::write(&path, &bytes).expect("write garbage project");

    let out = run_cli(&["import-legacy", path_str(&path)]);
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(
        s.contains(&format!("{} bytes, 1 media references", bytes.len())),
        "{s}"
    );
    assert!(s.contains("C:\\Loops\\drums.wav"), "{s}");
    assert!(!s.contains("BPM"), "{s}");
}

#[test]
fn render_legacy_renders_synthetic_single_track_project() {
    let dir = TempDir::new("render-legacy");
    let media_path = dir.join("loop.wav");
    write_wav_file(&media_path, &stereo_wav(SR as usize / 2, 440.0, 0.5));
    let project = dir.join("project.acd");
    fs::write(&project, synthetic_legacy_project(120.0, "loop.wav", 1)).expect("write project");
    let output_a = dir.join("rendered-a.wav");
    let output_b = dir.join("rendered-b.wav");

    for output in [&output_a, &output_b] {
        let out = run_cli(&["render-legacy", path_str(&project), path_str(output)]);
        assert!(out.status.success(), "stderr: {}", stderr(&out));
        let s = stdout(&out);
        assert!(s.contains("Rendered"), "{s}");
        assert!(s.contains("120 BPM"), "{s}");
        assert!(s.contains("1 beats"), "{s}");
        assert!(s.contains("0.5s"), "{s}");
    }

    let bytes_a = fs::read(&output_a).expect("read rendered a");
    let bytes_b = fs::read(&output_b).expect("read rendered b");
    assert_eq!(
        bytes_a, bytes_b,
        "synthetic legacy render must be byte-identical across runs"
    );
    let rendered = read_wav(&bytes_a).expect("valid WAV");
    assert_eq!(rendered.sample_rate, SR);
    assert_eq!(rendered.channels, 2);
    assert_eq!(rendered.frames(), 22_050, "synthetic legacy golden frames");
    assert!(
        (rendered.duration_seconds() - 0.5).abs() < 1e-6,
        "duration {}",
        rendered.duration_seconds()
    );
    assert_finite(&rendered.samples, "rendered");
    let peak_db = peak_db(&rendered.samples);
    assert!(
        (-10.0..=-9.0).contains(&peak_db),
        "synthetic legacy peak_db {peak_db}"
    );
    let rms = rms(&rendered.samples);
    assert!((0.22..=0.25).contains(&rms), "synthetic legacy RMS {rms}");
}

#[test]
fn scan_plugins_empty_search_paths_reports_none() {
    let dir = TempDir::new("scan-empty");
    let claps = dir.join("claps");
    let home = dir.join("home");
    fs::create_dir_all(&claps).expect("create claps");
    fs::create_dir_all(&home).expect("create home");

    let out = Command::new(BIN)
        .arg("scan-plugins")
        .env("CLAP_PATH", &claps)
        .env("HOME", &home)
        .env("ALKALI_CLAP_IGNORE_SYSTEM", "1")
        .output()
        .expect("spawn scan-plugins");
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(s.contains("no CLAP plug-ins found in"), "{s}");
    assert!(s.contains(path_str(&claps)), "{s}");
    assert!(!s.contains("skipped"), "{s}");
}

#[test]
fn scan_plugins_invalid_clap_exits_success_without_crashing() {
    let dir = TempDir::new("scan-invalid");
    let claps = dir.join("claps");
    let home = dir.join("home");
    fs::create_dir_all(&claps).expect("create claps");
    fs::create_dir_all(&home).expect("create home");
    fs::write(claps.join("bogus.clap"), b"not a real clap plugin").expect("write bogus clap");

    let out = Command::new(BIN)
        .arg("scan-plugins")
        .env("CLAP_PATH", &claps)
        .env("HOME", &home)
        .env("ALKALI_CLAP_IGNORE_SYSTEM", "1")
        .output()
        .expect("spawn scan-plugins");
    assert!(out.status.success(), "stderr: {}", stderr(&out));
    let s = stdout(&out);
    assert!(!s.contains("no CLAP plug-ins found"), "{s}");
    assert!(!s.contains("panicked"), "{s}");
    let err = stderr(&out);
    assert!(err.contains("skipped (crashed or failed)"), "{err}");
    assert!(!err.contains("panicked"), "{err}");
}

#[test]
fn scan_one_nonexistent_bundle_prints_error_and_fails() {
    let dir = TempDir::new("scan-one");
    let missing = dir.join("missing.clap");
    let out = run_cli(&["scan-one", path_str(&missing)]);
    assert!(!out.status.success(), "stderr: {}", stderr(&out));
    assert!(stdout(&out).is_empty(), "{}", stdout(&out));
    let err = stderr(&out);
    assert!(err.contains("missing.clap"), "{err}");
    assert!(err.to_lowercase().contains("failed"), "{err}");
}

#[test]
fn unknown_subcommand_prints_usage_and_fails() {
    let out = run_cli(&["definitely-not-a-subcommand"]);
    assert!(!out.status.success(), "stderr: {}", stderr(&out));
    let s = stderr(&out);
    assert!(s.contains("Usage:"), "{s}");
    assert!(s.contains("alkali demo"), "{s}");
    assert!(s.contains("import-legacy"), "{s}");
}

#[test]
fn demo_rejects_invalid_bpm_and_key_shift() {
    let dir = TempDir::new("demo-invalid");
    let out_path = dir.join("out.wav");
    for args in [
        vec!["demo", path_str(&out_path), "0", "0"],
        vec!["demo", path_str(&out_path), "-120", "0"],
        vec!["demo", path_str(&out_path), "NaN", "0"],
        vec!["demo", path_str(&out_path), "120", "NaN"],
    ] {
        let out = run_cli(&args);
        assert!(!out.status.success(), "args {args:?} should fail");
        assert!(!out_path.exists(), "args {args:?} created output");
        assert!(stderr(&out).contains("invalid"), "{}", stderr(&out));
    }
}

#[test]
fn render_legacy_missing_or_invalid_project_fails_cleanly() {
    let dir = TempDir::new("render-legacy-errors");
    let missing = dir.join("missing.acd");
    let out = run_cli(&["render-legacy", path_str(&missing)]);
    assert!(!out.status.success());
    assert!(stderr(&out).contains("could not read"), "{}", stderr(&out));
    assert!(!stderr(&out).contains("panicked"), "{}", stderr(&out));

    let invalid = dir.join("invalid.acd");
    fs::write(&invalid, b"not a legacy project").unwrap();
    let out = run_cli(&["render-legacy", path_str(&invalid)]);
    assert!(!out.status.success());
    assert!(
        stderr(&out).contains("could not parse legacy project"),
        "{}",
        stderr(&out)
    );
}

fn pseudo_random_bytes(seed: &mut u64, len: usize) -> Vec<u8> {
    (0..len)
        .map(|_| {
            *seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (*seed >> 33) as u8
        })
        .collect()
}

#[test]
fn malformed_input_bytes_fail_cleanly_across_cli_commands() {
    let dir = TempDir::new("robust-bytes");
    let mut seed = 0x9e37_79b9_7f4a_7c15u64;
    let mut cases: Vec<(String, Vec<u8>)> = vec![
        ("empty".to_string(), Vec::new()),
        (
            "riff-only".to_string(),
            b"RIFF\x04\x00\x00\x00WAVE".to_vec(),
        ),
        (
            "riff-huge-chunk".to_string(),
            b"RIFF\xff\xff\xff\xffWAVEfmt \xff\xff\xff\xff\0\0\0\0".to_vec(),
        ),
        (
            "mthd-truncated".to_string(),
            b"MThd\x00\x00\x00\x06".to_vec(),
        ),
        (
            "ascii-garbage".to_string(),
            b"this is not an audio file\n".to_vec(),
        ),
        (
            "nul-ff".to_string(),
            vec![0u8, 0xff, 0x7f, 0x80, 0, 1, 2, 3],
        ),
    ];
    for (i, len) in [1usize, 13, 256, 2048].into_iter().enumerate() {
        cases.push((format!("random-{i}"), pseudo_random_bytes(&mut seed, len)));
    }

    for (label, bytes) in &cases {
        let input = dir.join(&format!("{label}.bin"));
        fs::write(&input, bytes).expect("write fuzz input");

        for cmd in ["info", "beatmap"] {
            let out = run_cli(&[cmd, path_str(&input)]);
            assert!(!out.status.success(), "{label} {cmd} should fail");
            let err = stderr(&out);
            assert!(err.contains("could not read WAV"), "{label} {cmd}: {err}");
            assert!(!err.contains("panicked"), "{label} {cmd}: {err}");
        }

        let convert_out = dir.join(&format!("{label}-convert.wav"));
        let out = run_cli(&["convert", path_str(&input), path_str(&convert_out)]);
        assert!(!out.status.success(), "{label} convert should fail");
        let err = stderr(&out);
        assert!(err.contains("could not read WAV"), "{label} convert: {err}");
        assert!(!err.contains("panicked"), "{label} convert: {err}");
        assert!(
            !convert_out.exists(),
            "{label} failed convert left output behind"
        );

        let out = run_cli(&["import-legacy", path_str(&input)]);
        assert!(
            out.status.success(),
            "{label} import-legacy: {}",
            stderr(&out)
        );
        assert!(stdout(&out).contains("bytes"), "{label}: {}", stdout(&out));
        assert!(
            !stderr(&out).contains("panicked"),
            "{label}: {}",
            stderr(&out)
        );

        let render_out = dir.join(&format!("{label}-render.wav"));
        let out = run_cli(&["render-legacy", path_str(&input), path_str(&render_out)]);
        assert!(!out.status.success(), "{label} render-legacy should fail");
        let err = stderr(&out);
        assert!(
            err.contains("could not parse legacy project"),
            "{label} render-legacy: {err}"
        );
        assert!(!err.contains("panicked"), "{label} render-legacy: {err}");
        assert!(
            !render_out.exists(),
            "{label} failed render-legacy left output behind"
        );
    }

    let missing = dir.join("missing.bin");
    let out = run_cli(&["import-legacy", path_str(&missing)]);
    assert!(!out.status.success(), "missing import-legacy should fail");
    assert!(stderr(&out).contains("could not read"), "{}", stderr(&out));
    assert!(!stderr(&out).contains("panicked"), "{}", stderr(&out));
}

#[test]
fn truncated_and_mutated_wav_fixtures_fail_cleanly() {
    let dir = TempDir::new("robust-wav");
    let base_path = dir.join("base.wav");
    write_wav_file(&base_path, &stereo_wav(SR as usize / 10, 440.0, 0.5));
    let base = fs::read(&base_path).expect("read base wav");
    assert!(base.len() > 44);

    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    // Note: base.len() - 1 (missing final byte of last frame) is
    // salvaged by the general decoder fallback and no longer fails;
    // substantial truncation still must fail cleanly.
    for cut in [0usize, 4, 12, 24, base.len() / 2] {
        cases.push((format!("trunc-{cut}"), base[..cut].to_vec()));
    }
    let mut bad_magic = base.clone();
    bad_magic[0] = b'X';
    cases.push(("bad-magic".to_string(), bad_magic));
    let mut zero_channels = base.clone();
    zero_channels[22..24].copy_from_slice(&0u16.to_le_bytes());
    cases.push(("zero-channels".to_string(), zero_channels));
    let mut bad_format = base.clone();
    bad_format[20..22].copy_from_slice(&2u16.to_le_bytes());
    cases.push(("bad-format".to_string(), bad_format));
    let mut bad_bits = base.clone();
    bad_bits[34..36].copy_from_slice(&7u16.to_le_bytes());
    cases.push(("bad-bits".to_string(), bad_bits));

    for (label, bytes) in &cases {
        let input = dir.join(&format!("{label}.wav"));
        fs::write(&input, bytes).expect("write mutated wav");
        for cmd in ["info", "beatmap"] {
            let out = run_cli(&[cmd, path_str(&input)]);
            assert!(!out.status.success(), "{label} {cmd} should fail");
            let err = stderr(&out);
            assert!(err.contains("could not read WAV"), "{label} {cmd}: {err}");
            assert!(!err.contains("panicked"), "{label} {cmd}: {err}");
        }
        let convert_out = dir.join(&format!("{label}-out.wav"));
        let out = run_cli(&["convert", path_str(&input), path_str(&convert_out)]);
        assert!(!out.status.success(), "{label} convert should fail");
        let err = stderr(&out);
        assert!(err.contains("could not read WAV"), "{label} convert: {err}");
        assert!(!err.contains("panicked"), "{label} convert: {err}");
        assert!(
            !convert_out.exists(),
            "{label} failed convert left output behind"
        );
    }

    // Mutating only PCM payload keeps the WAV valid and must still convert.
    let mut mutated = base.clone();
    mutated[100] ^= 0x01;
    let input = dir.join("mutated-data.wav");
    fs::write(&input, &mutated).expect("write payload-mutated wav");
    let out = run_cli(&["info", path_str(&input)]);
    assert!(
        out.status.success(),
        "mutated payload info: {}",
        stderr(&out)
    );
    assert!(stdout(&out).contains("44100 Hz, 2 ch"), "{}", stdout(&out));
    let out = run_cli(&["beatmap", path_str(&input)]);
    let err = stderr(&out);
    assert!(!err.contains("panicked"), "mutated payload beatmap: {err}");
    if !out.status.success() {
        assert!(err.contains("beat mapping found no tempo"), "{err}");
    }
    let convert_out = dir.join("mutated-data-out.wav");
    let out = run_cli(&["convert", path_str(&input), path_str(&convert_out)]);
    assert!(
        out.status.success(),
        "mutated payload convert: {}",
        stderr(&out)
    );
    let converted =
        read_wav(&fs::read(&convert_out).expect("read converted")).expect("converted WAV is valid");
    assert_eq!((converted.sample_rate, converted.channels), (SR, 2));
    assert_finite(&converted.samples, "converted mutated payload");
}

#[test]
fn truncated_and_mutated_midi_fixtures_render_without_crashing() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid Drums.mid");
    let base = fs::read(&fixture).expect("read MIDI fixture");
    let mut cases: Vec<(String, Vec<u8>)> = Vec::new();
    for cut in [0usize, 4, 8, 14, base.len() / 2, base.len() - 1] {
        cases.push((format!("trunc-{cut}"), base[..cut].to_vec()));
    }
    for pos in [0usize, 10, 20, base.len() / 2, base.len() - 1] {
        let mut midi = base.clone();
        midi[pos] ^= 0x80;
        cases.push((format!("flip-{pos}"), midi));
    }

    for (label, midi) in cases {
        let dir = TempDir::new(&format!("robust-midi-{label}"));
        fs::write(dir.join("Hybrid Drums.mid"), &midi).expect("write mutated midi");
        let project = dir.join("project.acd");
        fs::write(
            &project,
            synthetic_legacy_project(120.0, "Hybrid Drums.mid", 1),
        )
        .expect("write project");
        let output = dir.join("out.wav");
        let out = run_cli(&["render-legacy", path_str(&project), path_str(&output)]);
        let err = stderr(&out);
        assert!(!err.contains("panicked"), "{label}: {err}");
        // Unreadable MIDI is now reported as missing media (exit
        // nonzero) instead of silently dropped; output is still
        // rendered either way.
        assert!(
            out.status.success() || err.contains("missing media"),
            "{label} failed: {err}"
        );
        let bytes = fs::read(&output).unwrap_or_else(|_| panic!("{label} left no output"));
        let wav = read_wav(&bytes).unwrap_or_else(|e| panic!("{label} invalid WAV: {e}"));
        assert_eq!((wav.sample_rate, wav.channels), (SR, 2), "{label}");
        assert_eq!(wav.frames(), 22_050, "{label} frame count");
        assert_finite(&wav.samples, &label);
    }
}

#[test]
fn truncated_legacy_project_fails_cleanly_without_output() {
    let base = synthetic_legacy_project(120.0, "loop.wav", 1);
    for cut in [0usize, 4, 16, 39, base.len() / 2, base.len() - 1] {
        let dir = TempDir::new(&format!("robust-acd-{cut}"));
        let project = dir.join("project.acd");
        fs::write(&project, &base[..cut]).expect("write truncated project");
        let output = dir.join("out.wav");
        let out = run_cli(&["render-legacy", path_str(&project), path_str(&output)]);
        assert!(!out.status.success(), "cut {cut} should fail");
        let err = stderr(&out);
        assert!(
            err.contains("could not parse legacy project"),
            "cut {cut}: {err}"
        );
        assert!(!err.contains("panicked"), "cut {cut}: {err}");
        assert!(!output.exists(), "cut {cut} left render output behind");
    }
}
