use alkali_audiofile::{dither_tpdf, loudness_lufs_approx, peak_dbfs};

fn approx(actual: f32, expected: f32, tol: f32, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: got {actual}, want {expected} (tol {tol})"
    );
}

#[test]
fn peak_dbfs_handles_empty_silence_full_scale_and_minus_six_db() {
    approx(peak_dbfs(&[]), -180.0, 1e-3, "empty");
    approx(peak_dbfs(&[0.0; 16]), -180.0, 1e-3, "silence");
    approx(peak_dbfs(&[-1.0, 0.0, 0.5, 1.0]), 0.0, 1e-6, "full scale");
    approx(peak_dbfs(&[1.0]), 0.0, 1e-6, "single full-scale sample");
    approx(
        peak_dbfs(&[0.5, -0.5]),
        20.0 * 0.5f32.log10(),
        1e-4,
        "-6 dB",
    );
    approx(
        peak_dbfs(&[-0.5]),
        20.0 * 0.5f32.log10(),
        1e-4,
        "-6 dB negative",
    );
}

#[test]
fn loudness_lufs_approx_handles_empty_and_constant_signals() {
    assert_eq!(loudness_lufs_approx(&[]), -70.0);

    let half = -0.691 + 10.0 * 0.25f32.log10();
    approx(
        loudness_lufs_approx(&[0.5; 100]),
        half,
        1e-4,
        "constant +0.5",
    );
    approx(
        loudness_lufs_approx(&[-0.5; 100]),
        half,
        1e-4,
        "constant -0.5",
    );
    approx(
        loudness_lufs_approx(&[1.0; 16]),
        -0.691,
        1e-3,
        "constant full scale",
    );
    approx(
        loudness_lufs_approx(&[0.0; 16]),
        -0.691 + 10.0 * 1e-12f32.log10(),
        1e-3,
        "silence",
    );
}

#[test]
fn dither_tpdf_is_deterministic_bounded_and_seed_sensitive() {
    let original = vec![0.0f32; 128];
    let initial_seed = 0x1234_5678_9abc_def0u64;
    let mut a = original.clone();
    let mut seed_a = initial_seed;
    let mut b = original.clone();
    let mut seed_b = initial_seed;
    dither_tpdf(&mut a, &mut seed_a);
    dither_tpdf(&mut b, &mut seed_b);
    assert_eq!(a, b);
    assert_eq!(seed_a, seed_b);
    assert_ne!(seed_a, initial_seed);
    assert_ne!(a, original);
    assert!(a.iter().all(|&x| x.abs() < 1.0 / 32_768.0));

    let mut constant = vec![0.25f32; 64];
    let mut seed_c = 42u64;
    dither_tpdf(&mut constant, &mut seed_c);
    assert!(constant.iter().any(|&x| (x - 0.25).abs() > 0.0));
    assert!(constant.iter().all(|&x| (x - 0.25).abs() < 1.0 / 32_768.0));

    let mut d = vec![0.0f32; 128];
    let mut seed_d = initial_seed + 1;
    dither_tpdf(&mut d, &mut seed_d);
    assert_ne!(a, d);

    let mut empty: [f32; 0] = [];
    let mut unchanged_seed = 99u64;
    dither_tpdf(&mut empty, &mut unchanged_seed);
    assert_eq!(unchanged_seed, 99);
}
