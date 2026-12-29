use std::path::PathBuf;

use alkali_project::{extract_strings, parse_legacy_project, referenced_media, LegacyProject};

// ---------------------------------------------------------------------
// Legacy GUID-chunked container builder for synthetic fixtures.
// Mirrors the layout documented in crates/project/src/lib.rs.
// ---------------------------------------------------------------------

type Guid = [u8; 16];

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
fn root_form() -> Guid {
    guid("11111111-1111-1111-1111-111111111111")
}
fn media_fallback_guid() -> Guid {
    guid("22222222-2222-2222-2222-222222222222")
}
fn nested_form() -> Guid {
    guid("33333333-3333-3333-3333-333333333333")
}
fn timebase_leaf_guid() -> Guid {
    guid("44444444-4444-4444-4444-444444444444")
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

fn project_payload(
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
    p
}

fn project_node(
    sample_rate: u32,
    tempo: f64,
    meter_first: u16,
    meter_second: u16,
    ppq: u32,
) -> Vec<u8> {
    leaf(
        project_guid(),
        project_payload(sample_rate, tempo, meter_first, meter_second, ppq),
    )
}

fn utf16le(s: &str) -> Vec<u8> {
    s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect()
}

fn utf16le_z(s: &str) -> Vec<u8> {
    let mut out = utf16le(s);
    out.extend_from_slice(&[0, 0]);
    out
}

fn media_record(path: Option<&str>) -> Vec<u8> {
    let payload = match path {
        Some(p) => utf16le_z(p),
        None => Vec::new(),
    };
    leaf(event_list_form(), payload)
}

fn fallback_media_leaf(path: &str) -> Vec<u8> {
    leaf(media_fallback_guid(), utf16le_z(path))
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

fn source_loop_node_with_record(
    record: u32,
    flags: u32,
    root_note: u16,
    beats: u32,
    tempo: f32,
) -> Vec<u8> {
    let mut p = vec![0u8; 32];
    p[0..4].copy_from_slice(&record.to_le_bytes());
    p[8..12].copy_from_slice(&flags.to_le_bytes());
    p[12..14].copy_from_slice(&root_note.to_le_bytes());
    p[20..24].copy_from_slice(&beats.to_le_bytes());
    p[28..32].copy_from_slice(&tempo.to_le_bytes());
    leaf(source_loop_guid(), p)
}

fn source_loop_node(flags: u32, root_note: u16, beats: u32, tempo: f32) -> Vec<u8> {
    source_loop_node_with_record(32, flags, root_note, beats, tempo)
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

fn timebase_container(leaves: &[Vec<u8>]) -> Vec<u8> {
    list(timebase_form(), leaves)
}

fn track(children: &[Vec<u8>]) -> Vec<u8> {
    list(track_form(), children)
}

fn basic_track(events: &[Vec<u8>]) -> Vec<u8> {
    track(&[
        media_record(Some("C:\\Loops\\drums.wav")),
        event_list(events),
    ])
}

fn project_with_extra(
    sample_rate: u32,
    tempo: f64,
    meter_first: u16,
    meter_second: u16,
    ppq: u32,
    tracks: &[Vec<u8>],
    extras: &[Vec<u8>],
) -> Vec<u8> {
    let mut children = vec![
        project_node(sample_rate, tempo, meter_first, meter_second, ppq),
        list(track_list_form(), tracks),
    ];
    children.extend(extras.iter().cloned());
    root(root_form(), &children)
}

fn project_with_events(events: &[Vec<u8>]) -> Vec<u8> {
    let track = track(&[
        media_record(Some("C:\\Loops\\drums.wav")),
        event_list(events),
    ]);
    project_with_extra(44100, 120.0, 4, 4, 480, &[track], &[])
}

fn approx(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() <= 1e-9,
        "expected {expected}, got {actual}"
    );
}

// ---------------------------------------------------------------------
// extract_strings / referenced_media
// ---------------------------------------------------------------------

#[test]
fn extract_strings_min_len_boundary() {
    let bytes = b"ab\0abc\0abcd\0\0";
    assert_eq!(extract_strings(bytes, 4), vec!["abcd"]);
    assert_eq!(extract_strings(bytes, 3), vec!["abc", "abcd"]);
}

#[test]
fn extract_strings_utf16le_and_min_len_boundary() {
    let bytes = utf16le_z("ab")
        .into_iter()
        .chain(utf16le_z("abc"))
        .chain(utf16le_z("abcd"))
        .collect::<Vec<u8>>();
    assert_eq!(extract_strings(&bytes, 4), vec!["abcd"]);
    assert_eq!(extract_strings(&bytes, 3), vec!["abc", "abcd"]);
}

#[test]
fn extract_strings_mixed_ascii_and_utf16() {
    let mut bytes = vec![0u8; 5];
    bytes.extend_from_slice(b"drums.wav\0");
    bytes.extend_from_slice(&[0xff; 7]);
    bytes.extend_from_slice(&utf16le_z("bass.mid"));
    let found = extract_strings(&bytes, 5);
    assert_eq!(found, vec!["drums.wav", "bass.mid"]);
}

#[test]
fn extract_strings_empty_and_garbage() {
    assert!(extract_strings(&[], 1).is_empty());
    assert!(extract_strings(&[0u8; 32], 1).is_empty());
    let garbage: Vec<u8> = (0..=0x1f).chain([0x7f, 0x80, 0xff]).collect();
    assert!(extract_strings(&garbage, 1).is_empty());
}

#[test]
fn extract_strings_utf16_odd_alignment() {
    let mut bytes = vec![0xff];
    bytes.extend_from_slice(&utf16le_z("bass.mid"));
    assert_eq!(extract_strings(&bytes, 5), vec!["bass.mid"]);
}

#[test]
fn referenced_media_recognises_all_extensions_case_insensitively() {
    let names = [
        "C:\\Loops\\drums.wav",
        "C:\\Loops\\bass.mid",
        "C:\\Loops\\lead.midi",
        "C:\\Loops\\pad.aif",
        "C:\\Loops\\synth.aiff",
        "C:\\Loops\\vox.mp3",
    ];
    let mut bytes = Vec::new();
    for name in names {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    assert_eq!(referenced_media(&bytes), names.to_vec());

    let upper = [
        "DRUMS.WAV",
        "BASS.MID",
        "LEAD.MIDI",
        "PAD.AIF",
        "SYNTH.AIFF",
        "VOX.MP3",
    ];
    let mut bytes = Vec::new();
    for name in upper {
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
    }
    assert_eq!(referenced_media(&bytes), upper.to_vec());
}

#[test]
fn referenced_media_dedupes_exact_duplicates() {
    let bytes = b"C:\\Loops\\drums.wav\0C:\\Loops\\drums.wav\0C:\\Loops\\bass.mid\0";
    assert_eq!(
        referenced_media(bytes),
        vec!["C:\\Loops\\drums.wav", "C:\\Loops\\bass.mid"]
    );
}

#[test]
fn referenced_media_ignores_non_media_and_empty() {
    assert!(referenced_media(&[]).is_empty());
    assert!(referenced_media(b"readme.txt\0drums.wavx\0wav\0").is_empty());
    assert!(referenced_media(b"not-a-media-file\0").is_empty());
    // Minimum extracted string length is 5; exact boundary still qualifies.
    assert_eq!(referenced_media(b"a.wav\0"), vec!["a.wav"]);
    assert!(referenced_media(b".wav\0").is_empty());
}

// ---------------------------------------------------------------------
// parse_legacy_project: valid projects and timebase
// ---------------------------------------------------------------------

#[test]
fn parse_valid_minimal_project() {
    let data = project_with_extra(
        48000,
        110.0,
        4,
        5,
        960,
        &[track(&[
            media_record(Some("C:\\Loops\\drums.wav")),
            event_list(&[event_node(960, 1920), event_node(-480, 480)]),
        ])],
        &[],
    );
    let p = parse_legacy_project(&data).expect("valid project");
    assert_eq!(p.tempo_bpm, 110.0);
    assert_eq!(p.time_sig_num, 5);
    assert_eq!(p.time_sig_den, 4);
    assert_eq!(p.sample_rate, Some(48000));
    assert_eq!(p.tracks.len(), 1);
    let t = &p.tracks[0];
    assert_eq!(t.media_path.as_deref(), Some("C:\\Loops\\drums.wav"));
    assert_eq!(t.events.len(), 2);
    approx(t.events[0].position_beats, 1.0);
    approx(t.events[0].length_beats, 2.0);
    approx(t.events[1].position_beats, -0.5);
    approx(t.events[1].length_beats, 0.5);
    assert_eq!(t.source_tempo_bpm, None);
    assert_eq!(t.source_beats, None);
    assert!(!t.one_shot);
    assert_eq!(t.root_note, None);
}

#[test]
fn timebase_overrides_project_tempo_meter_and_ppq_and_skips_invalid_leaves() {
    let track = track(&[
        media_record(Some("clip.wav")),
        event_list(&[event_node(240, 960)]),
    ]);
    let timebase = timebase_container(&[
        timebase_leaf(19, 480, 400_000, 4, 3), // wrong record id
        timebase_leaf(20, 0, 400_000, 4, 3),   // ppq zero
        timebase_leaf(20, 480, 0, 4, 3),       // usec zero
        timebase_leaf(20, 480, 120_000, 4, 3), // 500 BPM, out of range
        timebase_leaf(20, 480, 400_000, 4, 3), // 150 BPM, 3/4
    ]);
    let data = project_with_extra(
        44100,
        90.0,
        4,
        5,
        960, // project says 5/4 and 960 ppq
        &[track],
        &[timebase],
    );
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tempo_bpm, 150.0);
    assert_eq!(p.time_sig_num, 3);
    assert_eq!(p.time_sig_den, 4);
    assert_eq!(p.sample_rate, Some(44100));
    approx(p.tracks[0].events[0].position_beats, 0.5);
    approx(p.tracks[0].events[0].length_beats, 2.0);
}

#[test]
fn timebase_with_bad_tempo_is_ignored() {
    let track = track(&[
        media_record(Some("clip.wav")),
        event_list(&[event_node(240, 960)]),
    ]);
    let timebase = timebase_container(&[timebase_leaf(20, 480, 120_000, 8, 1)]);
    let data = project_with_extra(44100, 90.0, 4, 5, 960, &[track], &[timebase]);
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tempo_bpm, 90.0);
    assert_eq!(p.time_sig_num, 5);
    assert_eq!(p.time_sig_den, 4);
    approx(p.tracks[0].events[0].position_beats, 0.25);
    approx(p.tracks[0].events[0].length_beats, 1.0);
}

#[test]
fn timebase_illegal_meter_keeps_project_meter() {
    let track = track(&[
        media_record(Some("clip.wav")),
        event_list(&[event_node(480, 480)]),
    ]);
    let timebase = timebase_container(&[timebase_leaf(20, 480, 500_000, 3, 5)]);
    let data = project_with_extra(44100, 90.0, 4, 5, 960, &[track], &[timebase]);
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tempo_bpm, 120.0);
    assert_eq!(p.time_sig_num, 5);
    assert_eq!(p.time_sig_den, 4);
    approx(p.tracks[0].events[0].position_beats, 1.0);
}

#[test]
fn timebase_tempo_rounds_usecond_value() {
    let track = basic_track(&[event_node(0, 480)]);
    let timebase = timebase_container(&[timebase_leaf(20, 480, 491_803, 4, 4)]);
    let data = project_with_extra(44100, 120.0, 4, 4, 480, &[track], &[timebase]);
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tempo_bpm, 122.0);
}

// ---------------------------------------------------------------------
// meter resolution
// ---------------------------------------------------------------------

#[test]
fn meter_disambiguation_denominator_first_both_legal_and_illegal() {
    fn parsed(first: u16, second: u16) -> (u16, u16) {
        let data = project_with_extra(44100, 120.0, first, second, 480, &[basic_track(&[])], &[]);
        let p = parse_legacy_project(&data).unwrap();
        (p.time_sig_num, p.time_sig_den)
    }

    // Denominator-first: only 4 is a legal denominator.
    assert_eq!(parsed(4, 3), (3, 4));
    assert_eq!(parsed(8, 5), (5, 8));
    // Same meter written numerator-first is still disambiguated.
    assert_eq!(parsed(5, 8), (5, 8));
    // Both values legal: second field wins as numerator.
    assert_eq!(parsed(4, 8), (8, 4));
    assert_eq!(parsed(8, 4), (4, 8));
    assert_eq!(parsed(4, 4), (4, 4));
    assert_eq!(parsed(32, 1), (1, 32));
    // Illegal pairs fall back to the default 4/4.
    assert_eq!(parsed(3, 5), (4, 4));
    assert_eq!(parsed(0, 4), (4, 4));
    assert_eq!(parsed(33, 4), (4, 4));
}

// ---------------------------------------------------------------------
// event parsing and filtering
// ---------------------------------------------------------------------

#[test]
fn ppq_converts_tick_positions_to_beats() {
    let data = project_with_events(&[
        event_node(240, 480),
        event_node(-480, 1),
        event_node(0, 0), // filtered
    ]);
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tracks[0].events.len(), 2);
    approx(p.tracks[0].events[0].position_beats, 0.5);
    approx(p.tracks[0].events[0].length_beats, 1.0);
    approx(p.tracks[0].events[1].position_beats, -1.0);
    approx(p.tracks[0].events[1].length_beats, 1.0 / 480.0);
}

#[test]
fn event_filtering_rejects_bad_lengths_positions_and_short_payloads() {
    const MAX_TICKS: i64 = 24 * 60 * 400 * 24576;
    let mut wrong_guid_payload = vec![0u8; 32];
    wrong_guid_payload[16..24].copy_from_slice(&480i64.to_le_bytes());
    wrong_guid_payload[24..32].copy_from_slice(&480i64.to_le_bytes());

    let events = vec![
        event_node(0, 0),
        event_node(0, -1),
        event_node(0, MAX_TICKS + 1),
        event_node(MAX_TICKS + 1, 1),
        event_node(-(MAX_TICKS + 1), 1),
        event_node(0, MAX_TICKS),
        event_node(MAX_TICKS, 1),
        event_node(-MAX_TICKS, 1),
        event_node(480, 240),
        leaf_raw(event_guid(), &[0u8; 31]),
        leaf(media_fallback_guid(), wrong_guid_payload),
    ];
    let p = parse_legacy_project(&project_with_events(&events)).unwrap();
    assert_eq!(p.tracks[0].events.len(), 4);
    approx(p.tracks[0].events[0].position_beats, 0.0);
    approx(p.tracks[0].events[0].length_beats, MAX_TICKS as f64 / 480.0);
    approx(
        p.tracks[0].events[1].position_beats,
        MAX_TICKS as f64 / 480.0,
    );
    approx(p.tracks[0].events[1].length_beats, 1.0 / 480.0);
    approx(
        p.tracks[0].events[2].position_beats,
        -(MAX_TICKS as f64) / 480.0,
    );
    approx(p.tracks[0].events[2].length_beats, 1.0 / 480.0);
    approx(p.tracks[0].events[3].position_beats, 1.0);
    approx(p.tracks[0].events[3].length_beats, 0.5);
}

// ---------------------------------------------------------------------
// source-loop metadata
// ---------------------------------------------------------------------

fn parse_single_track_source(extra_children: &[Vec<u8>]) -> LegacyProject {
    let mut children = vec![media_record(Some("C:\\Loops\\drums.wav"))];
    children.extend(extra_children.iter().cloned());
    children.push(event_list(&[]));
    let data = project_with_extra(44100, 120.0, 4, 4, 480, &[track(&children)], &[]);
    parse_legacy_project(&data).unwrap()
}

#[test]
fn source_loop_flags_one_shot_and_root_note() {
    let p = parse_single_track_source(&[source_loop_node(0x01, 0, 8, 128.0)]);
    let t = &p.tracks[0];
    approx(t.source_tempo_bpm.unwrap(), 128.0);
    assert_eq!(t.source_beats, Some(8.0));
    assert!(t.one_shot);
    assert_eq!(t.root_note, None);

    let p = parse_single_track_source(&[source_loop_node(0x02, 60, 4, 120.0)]);
    let t = &p.tracks[0];
    approx(t.source_tempo_bpm.unwrap(), 120.0);
    assert_eq!(t.source_beats, Some(4.0));
    assert!(!t.one_shot);
    assert_eq!(t.root_note, Some(60));

    let p = parse_single_track_source(&[source_loop_node(0x03, 127, 1_000_000, 400.0)]);
    let t = &p.tracks[0];
    approx(t.source_tempo_bpm.unwrap(), 400.0);
    assert_eq!(t.source_beats, Some(1_000_000.0));
    assert!(t.one_shot);
    assert_eq!(t.root_note, Some(127));
}

#[test]
fn source_loop_out_of_range_root_is_ignored() {
    for root in [128u16, 200, 65_535] {
        let p = parse_single_track_source(&[source_loop_node(0x02, root, 4, 120.0)]);
        let t = &p.tracks[0];
        assert_eq!(t.root_note, None, "root={root}");
        assert!(!t.one_shot);
        approx(t.source_tempo_bpm.unwrap(), 120.0);
    }
}

#[test]
fn source_loop_bad_tempo_is_skipped() {
    for tempo in [19.5f32, 0.0, 400.5, f32::NAN] {
        let p = parse_single_track_source(&[source_loop_node(0x03, 60, 8, tempo)]);
        let t = &p.tracks[0];
        assert_eq!(t.source_tempo_bpm, None, "tempo={tempo}");
        assert_eq!(t.source_beats, None);
        assert!(!t.one_shot);
        assert_eq!(t.root_note, None);
    }
}

#[test]
fn source_loop_bad_beats_and_bad_record_size_are_ignored() {
    let p = parse_single_track_source(&[source_loop_node(0x02, 60, 0, 120.0)]);
    let t = &p.tracks[0];
    approx(t.source_tempo_bpm.unwrap(), 120.0);
    assert_eq!(t.source_beats, None);
    assert_eq!(t.root_note, Some(60));

    let p = parse_single_track_source(&[source_loop_node(0x02, 60, 1_000_001, 120.0)]);
    let t = &p.tracks[0];
    assert_eq!(t.source_beats, None);

    let p = parse_single_track_source(&[source_loop_node_with_record(31, 0x03, 60, 8, 120.0)]);
    let t = &p.tracks[0];
    assert_eq!(t.source_tempo_bpm, None);
    assert_eq!(t.source_beats, None);
    assert!(!t.one_shot);
    assert_eq!(t.root_note, None);

    let p = parse_single_track_source(&[leaf_raw(source_loop_guid(), &[0u8; 31])]);
    let t = &p.tracks[0];
    assert_eq!(t.source_tempo_bpm, None);
}

#[test]
fn source_loop_skips_invalid_leaf_then_uses_next_valid() {
    let p = parse_single_track_source(&[
        source_loop_node(0x03, 60, 8, 10.0),
        source_loop_node(0x02, 57, 4, 125.0),
    ]);
    let t = &p.tracks[0];
    approx(t.source_tempo_bpm.unwrap(), 125.0);
    assert_eq!(t.source_beats, Some(4.0));
    assert_eq!(t.root_note, Some(57));
    assert!(!t.one_shot);
}

// ---------------------------------------------------------------------
// media path extraction and fallback
// ---------------------------------------------------------------------

#[test]
fn media_path_falls_back_to_other_leaf_when_record_missing_or_empty() {
    let data = project_with_extra(
        44100,
        120.0,
        4,
        4,
        480,
        &[track(&[
            fallback_media_leaf("C:\\Samples\\BASS.WAV"),
            event_list(&[]),
        ])],
        &[],
    );
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(
        p.tracks[0].media_path.as_deref(),
        Some("C:\\Samples\\BASS.WAV")
    );

    let data = project_with_extra(
        44100,
        120.0,
        4,
        4,
        480,
        &[track(&[
            media_record(None),
            fallback_media_leaf("C:\\Samples\\loop.aiff"),
            event_list(&[]),
        ])],
        &[],
    );
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(
        p.tracks[0].media_path.as_deref(),
        Some("C:\\Samples\\loop.aiff")
    );
}

#[test]
fn media_path_prefers_shortest_candidate_in_payload() {
    let mut payload = utf16le_z("C:\\Very\\Long\\Folder\\Name\\drums.wav");
    payload.extend_from_slice(&utf16le_z("a.wav"));
    let data = project_with_extra(
        44100,
        120.0,
        4,
        4,
        480,
        &[track(&[leaf(event_list_form(), payload), event_list(&[])])],
        &[],
    );
    let p = parse_legacy_project(&data).unwrap();
    assert_eq!(p.tracks[0].media_path.as_deref(), Some("a.wav"));
}

// ---------------------------------------------------------------------
// sample rate whitelist
// ---------------------------------------------------------------------

#[test]
fn sample_rate_whitelist_accepts_known_rates_and_rejects_others() {
    let allowed = [
        8000u32, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000, 88200, 96000, 176400,
        192000,
    ];
    for sr in allowed {
        let data = project_with_extra(sr, 120.0, 4, 4, 480, &[basic_track(&[])], &[]);
        let p = parse_legacy_project(&data).unwrap();
        assert_eq!(p.sample_rate, Some(sr), "sample rate {sr}");
    }
    for sr in [0u32, 1, 7999, 44101, 48001, 192001, 384000] {
        let data = project_with_extra(sr, 120.0, 4, 4, 480, &[basic_track(&[])], &[]);
        let p = parse_legacy_project(&data).unwrap();
        assert_eq!(p.sample_rate, None, "sample rate {sr}");
    }
}

// ---------------------------------------------------------------------
// rejection and structural gates
// ---------------------------------------------------------------------

#[test]
fn rejects_empty_short_wrong_magic_and_unknown_containers() {
    assert!(parse_legacy_project(&[]).is_none());
    assert!(parse_legacy_project(&[0u8; 39]).is_none());
    assert!(parse_legacy_project(&[0u8; 40]).is_none());

    let valid = project_with_extra(44100, 120.0, 4, 4, 480, &[basic_track(&[])], &[]);
    let mut wrong_magic = valid.clone();
    wrong_magic[0] ^= 0xff;
    assert!(parse_legacy_project(&wrong_magic).is_none());

    let unknown_container = root(
        guid("99999999-9999-9999-9999-999999999999"),
        &[leaf(media_fallback_guid(), utf16le_z("lonely.wav"))],
    );
    assert!(parse_legacy_project(&unknown_container).is_none());

    let no_project = root(root_form(), &[list(track_list_form(), &[basic_track(&[])])]);
    assert!(parse_legacy_project(&no_project).is_none());
}

#[test]
fn rejects_truncated_files() {
    let valid = project_with_extra(44100, 120.0, 4, 4, 480, &[basic_track(&[])], &[]);
    assert!(parse_legacy_project(&valid[..valid.len() - 1]).is_none());
    assert!(parse_legacy_project(&valid[..valid.len() / 2]).is_none());
    assert!(parse_legacy_project(&valid[..20]).is_none());

    let mut bad_root_size = valid.clone();
    bad_root_size[16..24].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(parse_legacy_project(&bad_root_size).is_none());
}

#[test]
fn rejects_project_payload_smaller_than_48_bytes() {
    let short_project = leaf_raw(
        project_guid(),
        &project_payload(44100, 120.0, 4, 4, 480)[..40],
    );
    let data = root(
        root_form(),
        &[short_project, list(track_list_form(), &[basic_track(&[])])],
    );
    assert!(parse_legacy_project(&data).is_none());

    let short_project = leaf_raw(
        project_guid(),
        &project_payload(44100, 120.0, 4, 4, 480)[..47],
    );
    let data = root(
        root_form(),
        &[short_project, list(track_list_form(), &[basic_track(&[])])],
    );
    assert!(parse_legacy_project(&data).is_none());
}

#[test]
fn rejects_missing_or_empty_track_list() {
    let data = root(root_form(), &[project_node(44100, 120.0, 4, 4, 480)]);
    assert!(parse_legacy_project(&data).is_none());

    let data = project_with_extra(44100, 120.0, 4, 4, 480, &[], &[]);
    assert!(parse_legacy_project(&data).is_none());

    let only_non_track = list(
        track_list_form(),
        &[leaf(media_fallback_guid(), utf16le_z("not-a-track.wav"))],
    );
    let data = root(
        root_form(),
        &[project_node(44100, 120.0, 4, 4, 480), only_non_track],
    );
    assert!(parse_legacy_project(&data).is_none());
}

#[test]
fn rejects_malformed_list_headers() {
    // LIST node with guid of a list but size below the 40-byte header minimum.
    let mut bad_list = Vec::new();
    bad_list.extend_from_slice(&list_guid());
    bad_list.extend_from_slice(&32u64.to_le_bytes());
    bad_list.extend_from_slice(&[0u8; 8]);
    let data = root(
        root_form(),
        &[
            project_node(44100, 120.0, 4, 4, 480),
            bad_list,
            list(track_list_form(), &[basic_track(&[])]),
        ],
    );
    assert!(parse_legacy_project(&data).is_none());
}

#[test]
fn deep_nesting_boundary_is_64_and_65_is_rejected() {
    fn nested_lists(depth: usize) -> Vec<u8> {
        let mut node = list(nested_form(), &[]);
        for _ in 1..depth {
            node = list(nested_form(), &[node]);
        }
        node
    }

    let accepted_depth_64 = project_with_extra(
        44100,
        120.0,
        4,
        4,
        480,
        &[basic_track(&[])],
        &[nested_lists(64)],
    );
    assert!(parse_legacy_project(&accepted_depth_64).is_some());

    let rejected_depth_65 = project_with_extra(
        44100,
        120.0,
        4,
        4,
        480,
        &[basic_track(&[])],
        &[nested_lists(65)],
    );
    assert!(parse_legacy_project(&rejected_depth_65).is_none());
}

// ---------------------------------------------------------------------
// Characterization against the real Hybrid.acd fixture
// ---------------------------------------------------------------------

fn fixture_bytes() -> Vec<u8> {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/hybrid/Hybrid.acd");
    std::fs::read(path).expect("read Hybrid.acd fixture")
}

const HYBRID_MEDIA: [&str; 8] = [
    "DESIGNER DANCE TOOLS hPROMO 01.WAV",
    "DESIGNER DANCE TOOLS hPROMO 02.WAV",
    "Hybrid Drums.mid",
    "Hybrid Bass.mid",
    "ELECTRONIC POINT-BLANK hPROMO 01.WAV",
    "PROTO TECHNO hPROMO 01.WAV",
    "Hybrid Piano.mid",
    "METAROCK VISIONS hPROMO 01.WAV",
];

const HYBRID_EVENT_COUNTS: [usize; 8] = [29, 24, 34, 23, 3, 88, 4, 41];

#[test]
fn hybrid_fixture_metadata_tracks_and_media_names() {
    let bytes = fixture_bytes();
    let p = parse_legacy_project(&bytes).expect("parse Hybrid.acd");
    assert_eq!(p.tempo_bpm, 122.0);
    assert_eq!(p.time_sig_num, 4);
    assert_eq!(p.time_sig_den, 4);
    assert_eq!(p.sample_rate, Some(44100));
    assert_eq!(p.tracks.len(), 8);

    let media: Vec<&str> = p
        .tracks
        .iter()
        .map(|t| t.media_path.as_deref().expect("track media path"))
        .collect();
    assert_eq!(media, HYBRID_MEDIA);

    let counts: Vec<usize> = p.tracks.iter().map(|t| t.events.len()).collect();
    assert_eq!(counts, HYBRID_EVENT_COUNTS);
}

#[test]
fn hybrid_fixture_representative_events_and_source_metadata() {
    let p = parse_legacy_project(&fixture_bytes()).unwrap();
    let event = |track: usize, index: usize| {
        let e = &p.tracks[track].events[index];
        (e.position_beats, e.length_beats)
    };

    assert_eq!(event(0, 0), (16.0, 2.0));
    assert_eq!(event(0, 1), (20.0, 2.0));
    assert_eq!(event(0, 28), (243.0, 0.5));

    assert_eq!(event(1, 0), (34.0, 2.0));
    assert_eq!(event(1, 23), (139.0, 8.0));

    assert_eq!(event(2, 0), (0.0, 48.0));
    assert_eq!(event(2, 33), (243.0, 0.25));

    assert_eq!(event(3, 0), (16.0, 4.5));
    assert_eq!(event(3, 22), (179.0, 64.0));

    assert_eq!(event(4, 0), (0.0, 46.0));
    assert_eq!(event(4, 2), (211.0, 32.0));

    assert_eq!(event(5, 0), (16.0, 1.0));
    assert_eq!(event(5, 87), (239.0, 4.0));

    assert_eq!(event(6, 0), (50.0, 16.0));
    assert_eq!(event(6, 1), (66.0, 46.5));
    assert_eq!(event(6, 3), (147.0, 96.0));

    assert_eq!(event(7, 0), (16.0, 6.0));
    approx(event(7, 40).0, 218.69844563802084);
    approx(event(7, 40).1, 24.301554361979168);

    approx(p.tracks[0].source_tempo_bpm.unwrap(), 127.903_320_312_5);
    assert_eq!(p.tracks[0].source_beats, Some(4.0));
    assert_eq!(p.tracks[0].root_note, None);

    approx(
        p.tracks[1].source_tempo_bpm.unwrap(),
        116.132_858_276_367_19,
    );
    assert_eq!(p.tracks[1].root_note, Some(57));

    for midi_track in [2usize, 3, 6] {
        assert_eq!(p.tracks[midi_track].source_tempo_bpm, None);
        assert_eq!(p.tracks[midi_track].source_beats, None);
        assert_eq!(p.tracks[midi_track].root_note, None);
    }

    approx(p.tracks[4].source_tempo_bpm.unwrap(), 120.0);
    assert_eq!(p.tracks[4].source_beats, Some(8.0));
    assert_eq!(p.tracks[4].root_note, Some(52));

    approx(
        p.tracks[5].source_tempo_bpm.unwrap(),
        141.000_625_610_351_56,
    );
    assert_eq!(p.tracks[5].root_note, Some(60));

    approx(
        p.tracks[7].source_tempo_bpm.unwrap(),
        118.401_184_082_031_25,
    );
    assert_eq!(p.tracks[7].root_note, Some(57));

    assert!(p.tracks.iter().all(|t| !t.one_shot));
}

#[test]
fn hybrid_fixture_parse_is_deterministic() {
    let bytes = fixture_bytes();
    let first = parse_legacy_project(&bytes).unwrap();
    let second = parse_legacy_project(&bytes).unwrap();
    assert_eq!(format!("{first:?}"), format!("{second:?}"));
}

#[test]
fn hybrid_fixture_referenced_media_finds_track_filenames() {
    let bytes = fixture_bytes();
    let refs = referenced_media(&bytes);
    for name in HYBRID_MEDIA {
        assert!(refs.iter().any(|r| r == name), "missing {name}: {refs:?}");
    }
    let mut unique = refs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), refs.len(), "duplicate references in {refs:?}");
    assert_eq!(refs, referenced_media(&bytes));
}

#[test]
fn referenced_media_dedupes_case_variants() {
    let bytes =
        b"C:\\Loops\\Drums.WAV\0C:\\loops\\drums.wav\0C:\\Loops\\BASS.MID\0c:\\loops\\bass.mid\0";
    assert_eq!(
        referenced_media(bytes),
        vec!["C:\\Loops\\Drums.WAV", "C:\\Loops\\BASS.MID"]
    );
}

#[test]
fn legacy_project_path_routing_and_save_as_name() {
    use alkali_project::{is_legacy_project_path, legacy_project_save_as_name};
    for yes in [
        "Hybrid.acd",
        "Hybrid.acd.bak",
        "Hybrid.ACD.BAK",
        "/x/y.Acd",
        "a.b.acd.bak",
    ] {
        assert!(is_legacy_project_path(yes), "{yes}");
    }
    for no in [
        "Hybrid.bak",
        "Hybrid.acd.txt",
        "Hybrid.json",
        ".acd",
        ".acd.bak",
        "acd",
        "x.acdbak",
    ] {
        assert!(!is_legacy_project_path(no), "{no}");
    }
    assert_eq!(
        legacy_project_save_as_name("Hybrid.acd.bak").as_deref(),
        Some("Hybrid.acd.json")
    );
    assert_eq!(
        legacy_project_save_as_name("/x/Hybrid.ACD.BAK").as_deref(),
        Some("Hybrid.ACD.json")
    );
    assert_eq!(
        legacy_project_save_as_name("Hybrid.acd").as_deref(),
        Some("Hybrid.acd.json")
    );
    assert_eq!(legacy_project_save_as_name("Hybrid.bak"), None);
}

#[test]
fn hybrid_renamed_acd_bak_parses_same() {
    let dir = std::env::temp_dir().join(format!("alkali-bak-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let bak = dir.join("Hybrid.acd.bak");
    std::fs::write(&bak, fixture_bytes()).unwrap();
    assert!(alkali_project::is_legacy_project_path(&bak));
    let p = parse_legacy_project(&std::fs::read(&bak).unwrap()).expect("parse .acd.bak");
    assert_eq!(p.tempo_bpm, 122.0);
    assert_eq!(p.tracks.len(), 8);
    let _ = std::fs::remove_dir_all(&dir);
}
