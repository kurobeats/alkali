fn main() {
    let path = std::path::PathBuf::from(std::env::args().nth(1).unwrap());
    let infos = alkali_plugins::describe_bundle(&path).unwrap();
    for i in &infos {
        println!("found: {} [{}] by {}", i.name, i.id, i.vendor);
    }
    let input = vec![0.25f32; 2048];
    let out = alkali_plugins::process_stereo(&path, &infos[0].id, &input, 44_100).unwrap();
    println!("in 0.25 -> out {}", out[100]);
    assert!((out[100] - 0.5).abs() < 0.001, "gain x2 expected");
    println!("CLAP hosting verified");
}
