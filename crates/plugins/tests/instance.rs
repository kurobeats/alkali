//! Plugin-free tests for the unified instance wrapper: error paths, MIDI
//! event construction/conversion and the parameter-snapshot codec. If a
//! real plug-in happens to be installed these tests still pass — none of
//! them load one.

use alkali_plugins::instance::{decode_param_snapshot, encode_param_snapshot};
use alkali_plugins::{LivePluginInstrument, MidiEventAt, MidiKind, PluginInstance, PluginKind};
use std::path::PathBuf;

fn missing(label: &str, ext: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "alkali-missing-{label}-{}-{nanos}.{ext}",
        std::process::id()
    ))
}

#[test]
fn instance_types_are_send() {
    fn assert_send<T: Send>() {}
    assert_send::<PluginInstance>();
    assert_send::<LivePluginInstrument>();
    assert_send::<MidiEventAt>();
}

#[test]
fn open_missing_clap_errors() {
    let path = missing("instance-clap", "clap");
    let err = PluginInstance::open_clap(&path, "com.example.synth", 48_000, 512)
        .expect_err("missing CLAP bundle should fail");
    assert!(!err.is_empty(), "{err}");
}

#[test]
fn open_missing_vst3_errors() {
    let path = missing("instance-vst3", "vst3");
    let err =
        PluginInstance::open_vst3(&path, 48_000, 512).expect_err("missing VST3 bundle should fail");
    assert!(!err.is_empty(), "{err}");
}

#[test]
fn open_by_extension_dispatches_and_errors() {
    let clap = missing("by-ext-clap", "clap");
    assert!(PluginInstance::open(&clap, Some("com.example.synth"), 48_000, 512).is_err());
    // CLAP without an id is rejected before touching the filesystem.
    let err = PluginInstance::open(&clap, None, 48_000, 512)
        .expect_err("CLAP without plug-in id should fail");
    assert!(err.contains("plug-in id"), "{err}");
    assert!(PluginInstance::open(&clap, Some(""), 48_000, 512).is_err());

    let vst3 = missing("by-ext-vst3", "vst3");
    assert!(PluginInstance::open(&vst3, None, 48_000, 512).is_err());
    // A plug-in id is ignored for VST3 (still fails: the bundle is missing).
    assert!(PluginInstance::open(&vst3, Some("ignored"), 48_000, 512).is_err());

    // Upper-case extensions dispatch the same way.
    let upper = missing("by-ext-upper", "VST3");
    let err = PluginInstance::open(&upper, None, 48_000, 512)
        .expect_err("missing upper-case VST3 should fail to load, not dispatch");
    assert!(!err.contains("unsupported"), "{err}");
}

#[test]
fn open_unsupported_extension_errors() {
    for ext in ["txt", "so", "dll", "dylib", "vst"] {
        let path = missing("unsupported", ext);
        let err = PluginInstance::open(&path, Some("com.example.synth"), 48_000, 512)
            .expect_err("unsupported extension should fail");
        assert!(err.contains("unsupported"), "{ext}: {err}");
    }
    let no_ext = std::env::temp_dir().join("alkali-no-extension");
    let err = PluginInstance::open(&no_ext, None, 48_000, 512)
        .expect_err("extensionless path should fail");
    assert!(err.contains("unsupported"), "{err}");
}

#[test]
fn open_rejects_invalid_config() {
    let clap = missing("config-clap", "clap");
    assert!(PluginInstance::open_clap(&clap, "com.example.synth", 0, 512).is_err());
    assert!(PluginInstance::open_clap(&clap, "com.example.synth", 48_000, 0).is_err());
    assert!(PluginInstance::open_clap(&clap, "", 48_000, 512).is_err());
    let vst3 = missing("config-vst3", "vst3");
    assert!(PluginInstance::open_vst3(&vst3, 0, 512).is_err());
    assert!(PluginInstance::open_vst3(&vst3, 48_000, 0).is_err());
}

#[test]
fn live_instrument_open_missing_errors() {
    let path = missing("live", "clap");
    assert!(LivePluginInstrument::open(&path, Some("com.example.synth"), 48_000, 512).is_err());
}

#[test]
fn midi_event_at_construction() {
    let on = MidiEventAt::note_on(128, 2, 60, 100);
    assert_eq!(on.offset, 128);
    assert_eq!(
        on.kind,
        MidiKind::NoteOn {
            channel: 2,
            pitch: 60,
            velocity: 100
        }
    );
    let off = MidiEventAt::note_off(256, 2, 60, 40);
    assert_eq!(
        off,
        MidiEventAt::new(
            256,
            MidiKind::NoteOff {
                channel: 2,
                pitch: 60,
                velocity: 40
            }
        )
    );
    assert_ne!(on, off);
    assert_eq!(on, on.clone());
}

#[test]
fn midi_bytes_conversion_and_clamping() {
    assert_eq!(
        MidiKind::NoteOn {
            channel: 0,
            pitch: 60,
            velocity: 100
        }
        .to_midi_bytes(),
        [0x90, 60, 100]
    );
    assert_eq!(
        MidiKind::NoteOff {
            channel: 15,
            pitch: 61,
            velocity: 0
        }
        .to_midi_bytes(),
        [0x8F, 61, 0]
    );
    assert_eq!(
        MidiKind::ControlChange {
            channel: 1,
            controller: 74,
            value: 127
        }
        .to_midi_bytes(),
        [0xB1, 74, 127]
    );
    assert_eq!(
        MidiKind::ProgramChange {
            channel: 3,
            program: 42
        }
        .to_midi_bytes(),
        [0xC3, 42, 0]
    );
    // Pitch bend: centre, extremes, and out-of-range clamping.
    for (value, expected) in [
        (0, [0xE0, 0x00, 0x40]),
        (-8192, [0xE0, 0x00, 0x00]),
        (8191, [0xE0, 0x7F, 0x7F]),
        (i16::MAX, [0xE0, 0x7F, 0x7F]),
        (i16::MIN, [0xE0, 0x00, 0x00]),
    ] {
        assert_eq!(
            MidiKind::PitchBend { channel: 0, value }.to_midi_bytes(),
            expected,
            "pitch bend {value}"
        );
    }
    // Channel and data bytes clamp to MIDI ranges.
    assert_eq!(
        MidiKind::NoteOn {
            channel: 200,
            pitch: 255,
            velocity: 255
        }
        .to_midi_bytes(),
        [0x9F, 127, 127]
    );
}

#[test]
fn param_snapshot_codec_roundtrip() {
    let snapshot = vec![(0u32, 0.0f64), (7, 0.5), (42, -12.25), (u32::MAX, 1e30)];
    let bytes = encode_param_snapshot(&snapshot);
    assert_eq!(decode_param_snapshot(&bytes).unwrap(), snapshot);

    let empty: Vec<(u32, f64)> = Vec::new();
    assert_eq!(
        decode_param_snapshot(&encode_param_snapshot(&empty)).unwrap(),
        empty
    );

    // NaN bit patterns survive the codec (set_param rejects them later).
    let nan = vec![(1u32, f64::NAN)];
    let decoded = decode_param_snapshot(&encode_param_snapshot(&nan)).unwrap();
    assert_eq!(decoded[0].0, 1);
    assert!(decoded[0].1.is_nan());
}

#[test]
fn param_snapshot_codec_rejects_garbage() {
    assert!(decode_param_snapshot(&[]).is_err());
    assert!(decode_param_snapshot(b"not a snapshot at all").is_err());
    let mut bytes = encode_param_snapshot(&[(1, 0.5)]);
    bytes.truncate(bytes.len() - 1);
    assert!(decode_param_snapshot(&bytes).is_err());
    let mut bytes = encode_param_snapshot(&[(1, 0.5)]);
    bytes.push(0);
    assert!(decode_param_snapshot(&bytes).is_err());
}

#[test]
fn plugin_kind_is_plain_data() {
    assert_eq!(PluginKind::Clap, PluginKind::Clap);
    assert_ne!(PluginKind::Clap, PluginKind::Vst3);
    assert_eq!(format!("{:?}", PluginKind::Vst3), "Vst3");
}
