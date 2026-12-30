use alkali_plugins::instance::{decode_param_snapshot, encode_param_snapshot};
use alkali_plugins::*;
use std::path::PathBuf;

#[test]
fn corrupt_and_empty_plugin_files_error_cleanly() {
    let dir = std::env::temp_dir().join(format!("alkali-adv-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (name, bytes) in [
        ("empty.clap", &[][..]),
        ("garbage.clap", &b"not a shared library at all"[..]),
        ("truncated.clap", &[0x7f, b'E', b'L', b'F'][..]),
    ] {
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        assert!(describe_bundle(&path).is_err(), "{name}");
        assert_eq!(plugin_latency(&path, "com.example.x"), 0, "{name}");
        assert!(
            process_stereo(&path, "com.example.x", &[0.0; 4], 48_000).is_err(),
            "{name}"
        );
        assert!(list_params(&path, "com.example.x").is_err(), "{name}");
        assert!(
            PluginInstance::open(&path, Some("com.example.x"), 48_000, 512).is_err(),
            "{name}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn weird_sample_rates_and_block_sizes_rejected_before_load() {
    let missing = PathBuf::from("/nonexistent/nope.clap");
    for sr in [0u32, u32::MAX] {
        let err = process_stereo(&missing, "com.example.x", &[0.0; 4], sr).unwrap_err();
        assert!(err.contains("sample rate"), "{sr}: {err}");
        assert!(PluginInstance::open_clap(&missing, "com.example.x", sr, 512).is_err());
    }
    for block in [0usize, usize::MAX, 1 << 30] {
        assert!(
            PluginInstance::open_clap(&missing, "com.example.x", 48_000, block).is_err(),
            "{block}"
        );
        assert!(
            PluginInstance::open_vst3(&missing, 48_000, block).is_err(),
            "{block}"
        );
    }
    assert!(process_stereo(&missing, "", &[0.0; 4], 48_000).is_err());
    assert!(list_params(&missing, "").is_err());
}

#[test]
fn schedule_weird_notes() {
    let notes = [
        (f64::NAN, 1.0, 60, 100),
        (0.0, f64::INFINITY, 60, 100),
        (0.0, 0.0, 60, 100),
        (-1.0, 2.0, 255, 255),
        (1e300, 1.0, 60, 100),
    ];
    let events = schedule_note_events(&notes, 120.0, 48_000, 48_000);
    assert!(events
        .iter()
        .all(|(sample, _, pitch, vel)| *sample <= 48_000 && *pitch <= 127 && *vel <= 127));
    assert!(schedule_note_events(&notes, f64::NAN, 48_000, 100).is_empty());
    assert!(schedule_note_events(&notes, 120.0, 0, 100).is_empty());
    assert!(schedule_note_events(&notes, 120.0, 48_000, 0).is_empty());
    // Zero-length / retrigger ordering still holds.
    let events =
        schedule_channel_note_events(&[(0.0, 1.0, 60, 100, 200, 255)], 120.0, 48_000, 48_000);
    assert!(events.iter().all(|e| e.4 <= 15 && e.3 <= 127));
}

#[test]
fn param_snapshot_corruption() {
    assert!(decode_param_snapshot(&[]).is_err());
    assert!(decode_param_snapshot(b"ALKPS1").is_err());
    let mut bytes = encode_param_snapshot(&[(1, 0.5), (2, f64::NAN)]);
    bytes.truncate(bytes.len() - 1);
    assert!(decode_param_snapshot(&bytes).is_err());
    // Count field claiming far more entries than present.
    let mut bytes = encode_param_snapshot(&[(1, 0.5)]);
    bytes[6..10].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(decode_param_snapshot(&bytes).is_err());
}

#[test]
fn vst3_render_weird_parameters() {
    let missing = std::path::Path::new("/nonexistent/nope.vst3");
    let notes = [(0.0, 1.0, 60, 100)];
    assert!(render_vst3_instrument(missing, &notes, f64::NAN, 48_000, 4.0).is_err());
    assert!(render_vst3_instrument(missing, &notes, 120.0, 0, 4.0).is_err());
    assert!(render_vst3_instrument(missing, &notes, 120.0, 48_000, f64::INFINITY).is_err());
    // Length demanding an unbounded allocation errors before loading.
    let err = render_vst3_instrument(missing, &notes, 1.0, 48_000, 1e12).unwrap_err();
    assert!(err.contains("too large"), "{err}");
    assert!(!is_vst3_instrument(missing));
    assert!(vst3_classes(missing).is_empty());
}
