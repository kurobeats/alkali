use alkali_midi::{parse_midi_message, route_events, MidiInputEvent, MidiInputListener};

#[test]
fn parses_channel_messages() {
    assert_eq!(
        parse_midi_message(&[0x90, 60, 100]),
        Some(MidiInputEvent::NoteOn {
            channel: 0,
            pitch: 60,
            velocity: 100
        })
    );
    // Velocity-0 note-on is a note-off; channel nibble preserved.
    assert_eq!(
        parse_midi_message(&[0x93, 60, 0]),
        Some(MidiInputEvent::NoteOff {
            channel: 3,
            pitch: 60,
            velocity: 0
        })
    );
    assert_eq!(
        parse_midi_message(&[0xb1, 1, 64]),
        Some(MidiInputEvent::ControlChange {
            channel: 1,
            controller: 1,
            value: 64
        })
    );
    assert_eq!(
        parse_midi_message(&[0xe0, 0x00, 0x40]),
        Some(MidiInputEvent::PitchBend {
            channel: 0,
            value: 8192
        })
    );
    assert_eq!(
        parse_midi_message(&[0xc2, 5]),
        Some(MidiInputEvent::ProgramChange {
            channel: 2,
            program: 5
        })
    );
}

#[test]
fn rejects_system_and_malformed() {
    assert_eq!(parse_midi_message(&[0xf8]), None); // clock
    assert_eq!(parse_midi_message(&[0xf0, 0x7e, 0xf7]), None); // sysex
    assert_eq!(parse_midi_message(&[]), None);
    assert_eq!(parse_midi_message(&[0x90, 60]), None); // truncated
    assert_eq!(parse_midi_message(&[0x90, 60, 0x80]), None); // status as data
}

#[test]
fn routing_matches_channel_then_omni() {
    let on = |channel| MidiInputEvent::NoteOn {
        channel,
        pitch: 60,
        velocity: 90,
    };
    // Track 0 = ch0, track 1 = omni, track 2 = ch0 again, track 3 = ch5.
    let tracks = [Some(0), None, Some(0), Some(5)];
    let routed = route_events(&[on(0), on(5), on(9)], &tracks);
    assert_eq!(routed, vec![(0, on(0)), (2, on(0)), (3, on(5)), (1, on(9))]);
    // No omni and no match: dropped.
    assert!(route_events(&[on(9)], &[Some(0)]).is_empty());
    assert!(route_events(&[on(0)], &[]).is_empty());
}

#[test]
fn listener_without_hardware_errors_cleanly() {
    // On a machine with a controller this opens it; either way no panic,
    // and a nonsense name filter never matches.
    assert!(MidiInputListener::open(Some("alkali-no-such-port-xyzzy")).is_err());
    if let Ok(listener) = MidiInputListener::open(None) {
        let _ = listener.port_name();
        let _ = listener.poll_events();
    }
}
