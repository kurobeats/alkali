use alkali_midi::list_ports;

#[test]
fn list_ports_returns_two_vectors_without_panicking() {
    let (inputs, outputs): (Vec<String>, Vec<String>) = list_ports();

    for name in inputs.iter().chain(outputs.iter()) {
        let _ = name.len();
    }
}
