fn main() {
    let samples: Vec<f32> = (0..44100 * 2)
        .map(|i| ((i as f32) * 0.05).sin() * 0.5)
        .collect();
    let flac = alkali_audiofile::write_flac(&samples, 44100).unwrap();
    let mp3 = alkali_audiofile::write_mp3(&samples, 44100, 320).unwrap();
    std::fs::write("/tmp/test.flac", &flac).unwrap();
    std::fs::write("/tmp/test.mp3", &mp3).unwrap();
    println!("flac {} bytes magic {:?}", flac.len(), &flac[0..4]);
    println!("mp3 {} bytes magic {:02x?}", mp3.len(), &mp3[0..3]);
    let opus = alkali_audiofile::write_opus(&samples, 44100).unwrap();
    std::fs::write("/tmp/test.opus", &opus).unwrap();
    println!("opus {} bytes magic {:?}", opus.len(), &opus[0..4]);
}
