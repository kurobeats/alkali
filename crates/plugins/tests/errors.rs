use alkali_plugins::{
    describe_bundle, open_editor, plugin_latency, process_stereo, process_stereo_automated,
    PluginInfo,
};
use std::path::PathBuf;

fn missing_bundle(label: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "alkali-missing-{label}-{}-{nanos}.clap",
        std::process::id()
    ))
}

fn stereo_click() -> Vec<f32> {
    (0..512)
        .flat_map(|i| {
            let sample = if i == 0 { 0.25 } else { 0.0 };
            [sample, sample]
        })
        .collect()
}

#[test]
fn describe_bundle_returns_err_for_missing_path() {
    let path = missing_bundle("describe");

    let result = describe_bundle(&path);

    let err = result.expect_err("missing bundle should fail to load");
    assert!(!err.is_empty());
}

#[test]
fn process_stereo_returns_err_for_missing_path() {
    let path = missing_bundle("process");

    let result = process_stereo(&path, "com.example.synth", &stereo_click(), 48_000);

    let err = result.expect_err("missing bundle should fail to load");
    assert!(!err.is_empty());
}

#[test]
fn process_stereo_automated_returns_err_for_missing_path() {
    let path = missing_bundle("process-automated");
    let points = [(0usize, 0.5f64)];

    let result = process_stereo_automated(
        &path,
        "com.example.synth",
        &stereo_click(),
        48_000,
        Some((42, &points)),
    );

    let err = result.expect_err("missing bundle should fail to load");
    assert!(!err.is_empty());
}

#[test]
fn plugin_latency_returns_zero_for_missing_path() {
    let path = missing_bundle("latency");

    assert_eq!(plugin_latency(&path, "com.example.synth"), 0);
}

#[test]
fn open_editor_returns_err_for_missing_path() {
    let path = missing_bundle("editor");

    let result = open_editor(&path, "com.example.synth");

    let err = result.expect_err("missing bundle should fail before opening a window");
    assert!(!err.is_empty());
}

#[test]
fn plugin_info_clones_and_formats_debug() {
    let info = PluginInfo {
        path: PathBuf::from("/tmp/example.clap"),
        id: "com.example.synth".into(),
        name: "Example Synth".into(),
        vendor: "VendorCo".into(),
    };

    let cloned = info.clone();

    assert_eq!(cloned.path, info.path);
    assert_eq!(cloned.id, info.id);
    assert_eq!(cloned.name, info.name);
    assert_eq!(cloned.vendor, info.vendor);

    let debug = format!("{info:?}");
    assert!(debug.contains("PluginInfo"));
    assert!(debug.contains("example.clap"));
    assert!(debug.contains("com.example.synth"));
    assert!(debug.contains("Example Synth"));
    assert!(debug.contains("VendorCo"));
    assert_eq!(format!("{cloned:?}"), debug);
}
