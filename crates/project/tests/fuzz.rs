use std::panic::{catch_unwind, AssertUnwindSafe};

use alkali_project::{extract_strings, parse_legacy_project, referenced_media, LegacyProject};

type Guid = [u8; 16];

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
    fn below(&mut self, n: u32) -> u32 {
        (self.next() as u32) % n
    }
    fn byte(&mut self) -> u8 {
        self.next() as u8
    }
}

fn guid(s: &str) -> Guid {
    let hex: String = s.chars().filter(|c| *c != '-').collect();
    assert_eq!(hex.len(), 32, "bad guid {s}");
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

fn riff_guid() -> Guid {
    guid("66666972-912e-11cf-a5d6-28db04c10000")
}
fn list_guid() -> Guid {
    guid("7473696c-912f-11cf-a5d6-28db04c10000")
}
fn project_guid() -> Guid {
    guid("b28f2d5a-230f-11d2-86af-00c04f8edb8a")
}
fn track_list_form() -> Guid {
    guid("4d6c0747-2316-11d2-86b0-00c04f8edb8a")
}
fn track_form() -> Guid {
    guid("4d6c0748-2316-11d2-86b0-00c04f8edb8a")
}
fn event_list_form() -> Guid {
    guid("4d6c0749-2316-11d2-86b0-00c04f8edb8a")
}
fn event_guid() -> Guid {
    guid("168d206a-2321-11d2-86b0-00c04f8edb8a")
}
fn source_loop_guid() -> Guid {
    guid("5c538752-e345-4f78-83b8-551935b4c6f7")
}
fn timebase_form() -> Guid {
    guid("946739be-391a-4384-8785-38bda35f409a")
}
fn timebase_leaf_guid() -> Guid {
    guid("44444444-4444-4444-4444-444444444444")
}
fn root_form() -> Guid {
    guid("11111111-1111-1111-1111-111111111111")
}
fn media_fallback_guid() -> Guid {
    guid("22222222-2222-2222-2222-222222222222")
}

fn pad8(buf: &mut Vec<u8>) {
    while !buf.len().is_multiple_of(8) {
        buf.push(0);
    }
}

fn leaf_raw(g: Guid, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&g);
    out.extend_from_slice(&((24 + payload.len()) as u64).to_le_bytes());
    out.extend_from_slice(payload);
    pad8(&mut out);
    out
}

fn leaf(g: Guid, mut payload: Vec<u8>) -> Vec<u8> {
    pad8(&mut payload);
    leaf_raw(g, &payload)
}

fn list(form: Guid, children: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(&form);
    for child in children {
        body.extend_from_slice(child);
    }
    let size = (24 + body.len()) as u64;
    let mut out = Vec::new();
    out.extend_from_slice(&list_guid());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&body);
    pad8(&mut out);
    out
}

fn root(form: Guid, children: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Vec::new();
    for child in children {
        body.extend_from_slice(child);
    }
    let size = (40 + body.len()) as u64;
    let mut out = Vec::new();
    out.extend_from_slice(&riff_guid());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&form);
    out.extend_from_slice(&body);
    out
}

fn project_node(
    sample_rate: u32,
    tempo: f64,
    meter_first: u16,
    meter_second: u16,
    ppq: u32,
) -> Vec<u8> {
    let mut p = vec![0u8; 48];
    p[12..16].copy_from_slice(&sample_rate.to_le_bytes());
    p[24..32].copy_from_slice(&tempo.to_le_bytes());
    p[40..42].copy_from_slice(&meter_first.to_le_bytes());
    p[42..44].copy_from_slice(&meter_second.to_le_bytes());
    p[44..48].copy_from_slice(&ppq.to_le_bytes());
    leaf(project_guid(), p)
}

fn utf16le_z(s: &str) -> Vec<u8> {
    let mut out: Vec<u8> = s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    out.extend_from_slice(&[0, 0]);
    out
}

fn media_record(path: &str) -> Vec<u8> {
    leaf(event_list_form(), utf16le_z(path))
}

fn event_node(position: i64, length: i64) -> Vec<u8> {
    let mut p = vec![0u8; 32];
    p[16..24].copy_from_slice(&position.to_le_bytes());
    p[24..32].copy_from_slice(&length.to_le_bytes());
    leaf(event_guid(), p)
}

fn event_list(events: &[Vec<u8>]) -> Vec<u8> {
    list(event_list_form(), events)
}

fn source_loop_node(flags: u32, root_note: u16, beats: u32, tempo: f32) -> Vec<u8> {
    let mut p = vec![0u8; 32];
    p[0..4].copy_from_slice(&32u32.to_le_bytes());
    p[8..12].copy_from_slice(&flags.to_le_bytes());
    p[12..14].copy_from_slice(&root_note.to_le_bytes());
    p[20..24].copy_from_slice(&beats.to_le_bytes());
    p[28..32].copy_from_slice(&tempo.to_le_bytes());
    leaf(source_loop_guid(), p)
}

fn timebase_leaf(record: u32, ppq: u32, usec: u32, meter_a: u16, meter_b: u16) -> Vec<u8> {
    let mut p = vec![0u8; 24];
    p[0..4].copy_from_slice(&record.to_le_bytes());
    p[4..8].copy_from_slice(&ppq.to_le_bytes());
    p[8..12].copy_from_slice(&usec.to_le_bytes());
    p[16..18].copy_from_slice(&meter_a.to_le_bytes());
    p[18..20].copy_from_slice(&meter_b.to_le_bytes());
    leaf(timebase_leaf_guid(), p)
}

fn synthetic_project() -> Vec<u8> {
    let track_a = list(
        track_form(),
        &[
            media_record("C:\\Loops\\drums.wav"),
            event_list(&[event_node(960, 1920), event_node(-480, 480)]),
            source_loop_node(0x03, 45, 8, 120.0),
        ],
    );
    let track_b = list(
        track_form(),
        &[
            leaf(media_fallback_guid(), utf16le_z("C:\\Loops\\bass.mid")),
            event_list(&[]),
        ],
    );
    root(
        root_form(),
        &[
            project_node(48000, 110.0, 4, 5, 960),
            list(track_list_form(), &[track_a, track_b]),
            list(timebase_form(), &[timebase_leaf(20, 960, 500_000, 4, 4)]),
        ],
    )
}

fn assert_project_invariants(project: &LegacyProject, ctx: &str) {
    assert!(
        (20.0..=400.0).contains(&project.tempo_bpm),
        "{ctx}: tempo {} out of range",
        project.tempo_bpm
    );
    assert!(
        (1..=32).contains(&project.time_sig_num),
        "{ctx}: numerator {}",
        project.time_sig_num
    );
    assert!(
        matches!(project.time_sig_den, 1 | 2 | 4 | 8 | 16 | 32),
        "{ctx}: denominator {}",
        project.time_sig_den
    );
    if let Some(rate) = project.sample_rate {
        assert!(
            [
                8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400,
                192000,
            ]
            .contains(&rate),
            "{ctx}: sample rate {rate}"
        );
    }
    assert!(
        !project.tracks.is_empty(),
        "{ctx}: parsed project has no tracks"
    );
    for track in &project.tracks {
        if let Some(tempo) = track.source_tempo_bpm {
            assert!(
                (20.0..=400.0).contains(&tempo),
                "{ctx}: source tempo {tempo}"
            );
        }
        if let Some(beats) = track.source_beats {
            assert!((1.0..=1_000_000.0).contains(&beats), "{ctx}: beats {beats}");
        }
        if let Some(root) = track.root_note {
            assert!(root <= 127, "{ctx}: root note {root}");
        }
        for event in &track.events {
            assert!(
                event.position_beats.is_finite(),
                "{ctx}: non-finite event position"
            );
            assert!(
                event.length_beats.is_finite() && event.length_beats > 0.0,
                "{ctx}: invalid event length {}",
                event.length_beats
            );
        }
    }
}

fn check_extract_invariants(bytes: &[u8], min_len: usize) {
    let strings = extract_strings(bytes, min_len);
    for s in &strings {
        assert!(
            s.len() >= min_len,
            "extract_strings({min_len}) returned short {s:?}"
        );
        assert!(
            s.chars().all(|c| (' '..='~').contains(&c)),
            "extract_strings returned non-printable ASCII {s:?}"
        );
    }

    let refs = referenced_media(bytes);
    let mut seen_lower = Vec::new();
    for r in &refs {
        assert!(r.len() >= 5, "referenced_media short entry {r:?}");
        assert!(
            r.chars().all(|c| (' '..='~').contains(&c)),
            "referenced_media non-printable {r:?}"
        );
        let lower = r.to_lowercase();
        assert!(
            [".wav", ".mid", ".midi", ".aif", ".aiff", ".mp3"]
                .iter()
                .any(|ext| lower.ends_with(ext)),
            "referenced_media entry without media extension {r:?}"
        );
        assert!(
            !seen_lower.contains(&lower),
            "referenced_media duplicate case variant {r:?} in {refs:?}"
        );
        seen_lower.push(lower);
    }
}

fn check_parse_no_panic(bytes: &[u8], ctx: &str) {
    let result = catch_unwind(AssertUnwindSafe(|| parse_legacy_project(bytes)))
        .unwrap_or_else(|_| panic!("parse_legacy_project panicked on {ctx}"));
    if let Some(project) = result {
        assert_project_invariants(&project, ctx);
    }
}

#[test]
fn parse_extract_and_media_never_panic_on_truncated_and_mutated_project() {
    let valid = synthetic_project();
    let baseline = parse_legacy_project(&valid).expect("synthetic fixture must parse");
    assert_project_invariants(&baseline, "synthetic fixture");
    assert_eq!(baseline.tempo_bpm, 120.0);
    assert_eq!((baseline.time_sig_num, baseline.time_sig_den), (4, 4));
    assert_eq!(baseline.tracks.len(), 2);
    assert!(referenced_media(&valid)
        .iter()
        .any(|s| s == "C:\\Loops\\drums.wav"));
    assert!(referenced_media(&valid)
        .iter()
        .any(|s| s == "C:\\Loops\\bass.mid"));

    for len in 0..=valid.len() {
        let prefix = &valid[..len];
        check_parse_no_panic(prefix, &format!("truncated to {len}"));
        check_extract_invariants(prefix, 5);
    }

    let mut rng = Rng::new(0xa076_1d64_78bd_642f);
    for case in 0..300 {
        let mut mutated = valid.clone();
        let flips = 1 + rng.below(4) as usize;
        for _ in 0..flips {
            let idx = rng.below(mutated.len() as u32) as usize;
            mutated[idx] ^= rng.byte() | 1;
        }
        check_parse_no_panic(&mutated, &format!("random mutation {case}"));
        check_extract_invariants(&mutated, 5);
    }

    // Exhaustive single-byte corruption with deterministic masks.
    for idx in 0..valid.len() {
        for mask in [0x01u8, 0x80, 0xff] {
            let mut mutated = valid.clone();
            mutated[idx] ^= mask;
            check_parse_no_panic(&mutated, &format!("byte {idx} xor {mask:#x}"));
            check_extract_invariants(&mutated, 5);
        }
    }
}

#[test]
fn parse_legacy_project_huge_node_size_overflow_regression() {
    let mut data = vec![0u8; 64];
    data[0..16].copy_from_slice(&riff_guid());
    data[16..24].copy_from_slice(&64u64.to_le_bytes());
    data[24..40].copy_from_slice(&root_form());
    data[56..64].copy_from_slice(&u64::MAX.to_le_bytes());
    let parsed = parse_legacy_project(&data);
    if let Some(project) = parsed {
        assert_project_invariants(&project, "huge node size");
    }
}

#[test]
fn extract_strings_and_referenced_media_invariants_on_random_bytes() {
    let mut rng = Rng::new(0xe703_7ed1_a0b4_28db);
    for case in 0..300 {
        let len = rng.below(300) as usize;
        let bytes: Vec<u8> = (0..len).map(|_| rng.byte()).collect();
        for min_len in [1usize, 3, 5, 8] {
            let strings = extract_strings(&bytes, min_len);
            for s in &strings {
                assert!(
                    s.len() >= min_len,
                    "case {case}: short string {s:?} for min_len {min_len}"
                );
                assert!(
                    s.chars().all(|c| (' '..='~').contains(&c)),
                    "case {case}: non-printable string {s:?}"
                );
            }
        }
        check_extract_invariants(&bytes, 5);
        check_parse_no_panic(&bytes, &format!("random case {case}"));
    }
}
