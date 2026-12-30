//! Adversarial regression tests (worker A): weird names, corrupt
//! containers, and the referenced-media quadratic blowup.
use alkali_project::{
    extract_strings, is_legacy_project_path, legacy_project_save_as_name, referenced_media,
};

#[test]
fn legacy_path_names() {
    for (name, legacy) in [
        ("x.acd", true),
        ("X.ACD", true),
        ("x.acd.bak", true),
        ("X.ACD.BAK", true),
        ("🎵.acd", true),
        ("🎵.acd.bak", true),
        (".acd", false),
        (".acd.bak", false),
        ("x.acd.bak.bak", false),
        ("x.bak", false),
        ("x.acd.txt", false),
        ("x.acd ", false),
        ("", false),
        ("/", false),
    ] {
        assert_eq!(is_legacy_project_path(name), legacy, "{name:?}");
    }
    assert_eq!(
        legacy_project_save_as_name("Hybrid.acd.bak").as_deref(),
        Some("Hybrid.acd.json")
    );
    assert_eq!(
        legacy_project_save_as_name("dir/🎵.ACD.BAK").as_deref(),
        Some("🎵.ACD.json")
    );
    assert_eq!(legacy_project_save_as_name(".acd.bak"), None);
    assert_eq!(legacy_project_save_as_name("x.acd.bak.bak"), None);
}

#[test]
fn extract_strings_zero_min_len_does_not_flood() {
    // min_len 0 used to emit an empty string per separator byte.
    assert!(extract_strings(&[0u8; 1000], 0).is_empty());
    let got = extract_strings(b"ab\0cd", 0);
    assert!(got.iter().all(|s| !s.is_empty()), "{got:?}");
    assert!(got.iter().any(|s| s == "ab") && got.iter().any(|s| s == "cd"));
}

#[test]
fn referenced_media_many_entries_dedupes_case_insensitively() {
    // 20k distinct references: the old quadratic dedup took
    // ~15 s (debug) for 16k; this must stay comfortably fast and
    // still dedupe case variants, keeping first-seen spelling.
    let mut data = Vec::new();
    for i in 0..20_000 {
        data.extend(format!("C:\\loops\\file{i}.wav\0").bytes());
    }
    data.extend(b"c:\\LOOPS\\FILE0.WAV\0");
    data.extend(b"C:\\loops\\file1.wav\0");
    let refs = referenced_media(&data);
    assert_eq!(refs.len(), 20_000);
    assert_eq!(refs[0], "C:\\loops\\file0.wav");
}
